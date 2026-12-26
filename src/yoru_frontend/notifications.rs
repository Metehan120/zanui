//! Session notification history and optional, independently dismissible toasts.
use std::{borrow::Cow, collections::VecDeque, rc::Rc, time::Duration};

use chrono::{DateTime, Local};
use yoru::{
    NodeId, Ui,
    layout::{Align, Padding, StackLayout},
    raw_elements::frame::Frame,
    states::SharedState,
    utils::{Area, Color, Icon, Size, Vec2},
    widgets::{ButtonStyle, Toast, ToastHandle},
};
use zanui::backend::settings::{NOTIFICATION_POPUP_SECONDS, Settings};

use crate::yoru_frontend::controls::{Button, compact_button};

use super::{
    catalog::{styled_text_block, wrapping},
    i18n::tr,
    modal, theme, welcome,
};

const HISTORY_LIMIT: usize = 100;
/// Popups on screen at once, and the characters of detail in each.
const TOAST_LIMIT: usize = 4;
const TOAST_DETAIL: usize = 140;
const TOAST_WIDTH: f32 = 340.0;
const TILE: f32 = 32.0;

/// What a notification is about, which picks its icon.
#[derive(Clone, Copy, Default)]
pub(super) enum Kind {
    #[default]
    Info,
    Done,
    Problem,
    Sync,
    Episode,
    Update,
}

impl Kind {
    fn look(self) -> (Icon, Color) {
        match self {
            Self::Info => (Icon::Info, theme::accent()),
            Self::Done => (Icon::CircleCheck, theme::accent()),
            Self::Problem => (Icon::TriangleAlert, theme::gold()),
            Self::Sync => (Icon::RefreshCw, theme::accent()),
            Self::Episode => (Icon::Play, theme::accent()),
            Self::Update => (Icon::Download, theme::accent()),
        }
    }
}

/// A button under the text.
#[derive(Clone)]
struct Action {
    label: &'static str,
    run: Rc<dyn Fn(&mut Ui)>,
}

type SetLabel = fn(&mut Ui, NodeId, usize);

#[derive(Clone)]
struct Entry {
    kind: Kind,
    title: String,
    detail: String,
    at: DateTime<Local>,
    read: bool,
    action: Option<Action>,
}

#[derive(Default)]
struct State {
    history: VecDeque<Entry>,
    label: Option<(NodeId, SetLabel)>,
    history_view: Option<modal::Dialog>,
    host: Option<modal::Host>,
    toasts: Option<ToastHandle>,
    /// The popups on screen, with their title and detail.
    shown: Vec<(NodeId, String, String)>,
}

impl State {
    fn push(&mut self, kind: Kind, title: &str, detail: String) {
        self.history.push_front(Entry {
            kind,
            title: title.into(),
            detail,
            at: Local::now(),
            read: false,
            action: None,
        });
        self.history.truncate(HISTORY_LIMIT);
    }

    fn unread(&self) -> usize {
        self.history.iter().filter(|entry| !entry.read).count()
    }

    fn mark_read(&mut self) {
        for entry in &mut self.history {
            entry.read = true;
        }
    }
}

/// Optional events. Use `Notifications::push` for essential failures and scheduling.

#[derive(Clone, Copy)]
pub(super) enum Event {
    EpisodeAired,
    BackgroundMetadataError,
}

impl Event {
    fn kind(self) -> Kind {
        match self {
            Self::EpisodeAired => Kind::Episode,
            Self::BackgroundMetadataError => Kind::Problem,
        }
    }

    fn enabled(self, settings: &Settings) -> bool {
        match self {
            Self::EpisodeAired => settings.notify_episode_aired,
            Self::BackgroundMetadataError => settings.notify_background_metadata_errors,
        }
    }
}

#[derive(Clone)]
pub(super) struct Notifications {
    settings: SharedState<Settings>,
    state: SharedState<State>,
}

impl Notifications {
    pub(super) fn new(ui: &mut Ui, settings: SharedState<Settings>) -> Self {
        Self {
            settings,
            state: ui.add_state(State::default()),
        }
    }

    #[allow(dead_code)] // Called by the optional event producers.
    pub(super) fn push_event(
        &self,
        ui: &mut Ui,
        event: Event,
        title: &str,
        detail: impl Into<String>,
    ) {
        let enabled = event.enabled(&self.settings.borrow());
        if enabled {
            self.push_as(ui, event.kind(), title, detail);
        }
    }

    pub(super) fn dismiss_popup(&self, ui: &mut Ui) {
        self.remove_toasts(ui);
    }

    pub(super) fn push(&self, ui: &mut Ui, title: &str, detail: impl Into<String>) {
        self.push_as(ui, Kind::Info, title, detail);
    }

    pub(super) fn push_as(&self, ui: &mut Ui, kind: Kind, title: &str, detail: impl Into<String>) {
        self.state.borrow_mut().push(kind, title, detail.into());
        let popup = self.settings.borrow().show_notification_popups;
        self.present_latest(ui, popup);
    }

    /// For something rare that people should not miss. It pops up even if popups are off.
    pub(super) fn push_with_action(
        &self,
        ui: &mut Ui,
        kind: Kind,
        title: &str,
        detail: String,
        label: &'static str,
        run: impl Fn(&mut Ui) + 'static,
    ) {
        {
            let mut state = self.state.borrow_mut();
            state.push(kind, title, detail);
            state.history[0].action = Some(Action {
                label,
                run: Rc::new(run),
            });
        }
        self.present_latest(ui, true);
    }

    fn present_latest(&self, ui: &mut Ui, popup: bool) {
        self.update_label(ui);
        if let Some(dialog) = self.history_view(ui) {
            self.render_history(ui, &dialog);
        } else if popup {
            self.show_toast(ui);
        }
    }

    pub(super) fn clear(&self, ui: &mut Ui) {
        self.state.borrow_mut().history.clear();
        self.refresh(ui);
    }

    pub(super) fn attach_label(&self, ui: &mut Ui, label: NodeId, set: SetLabel) {
        self.state.borrow_mut().label = Some((label, set));
        self.update_label(ui);
    }

    pub(super) fn show_history(&self, ui: &mut Ui, host: &modal::Host, anchor: Area) {
        self.remove_toasts(ui);
        let dialog = host.panel(ui, anchor, Vec2::new(380.0, 460.0));
        self.state.borrow_mut().history_view = Some(dialog.clone());
        self.state.borrow_mut().host = Some(host.clone());
        self.render_history(ui, &dialog);
    }

    fn refresh(&self, ui: &mut Ui) {
        self.remove_toasts(ui);
        self.update_label(ui);
        if let Some(dialog) = self.history_view(ui) {
            self.render_history(ui, &dialog);
        }
    }

    fn update_label(&self, ui: &mut Ui) {
        let state = self.state.borrow();
        if let Some((label, set)) = state.label {
            set(ui, label, state.unread());
        }
    }

    fn history_view(&self, ui: &Ui) -> Option<modal::Dialog> {
        let mut state = self.state.borrow_mut();
        if let Some(dialog) = &state.history_view
            && ui.root_of(dialog.body.root).is_some()
        {
            return Some(dialog.clone());
        }
        state.history_view = None;
        None
    }

    /// Showing the list also marks it as read. What was new stands out until it is drawn again.
    fn render_history(&self, ui: &mut Ui, dialog: &modal::Dialog) {
        let entries = self.state.borrow().history.clone();
        if let Some(header) = dialog.leading {
            ui.clear_children(header);
            ui.child_of(header, |ui| self.render_header(ui, !entries.is_empty()));
        }
        dialog.body.clear(ui);
        dialog.body.add(ui, |ui| {
            if entries.is_empty() {
                return empty(ui);
            }
            ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto)
                    .gap(16.0)
                    .padding(Padding {
                        top: 6.0,
                        bottom: 6.0,
                        ..Padding::ZERO
                    }),
                |ui| {
                    for entry in &entries {
                        ui.stack(
                            StackLayout::horizontal(Size::Fill, Size::Auto).gap(12.0),
                            |ui| {
                                icon(ui, entry);
                                ui.stack(
                                    StackLayout::vertical(Size::Fill, Size::Auto).gap(3.0),
                                    |ui| history_text(ui, entry),
                                );
                            },
                        );
                    }
                },
            );
        });
        self.state.borrow_mut().mark_read();
        self.update_label(ui);
    }

    fn render_header(&self, ui: &mut Ui, any: bool) {
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto)
                .gap(4.0)
                .align(Align::Center),
            |ui| {
                theme::text(tr("notifications"))
                    .font_size(16.0)
                    .bold()
                    .max_lines(1)
                    .ellipsis()
                    .selectable(false)
                    .build(ui);
                if any {
                    let history = self.clone();
                    let style = ButtonStyle {
                        font_size: 13.0,
                        ..modal::close_style()
                    };
                    compact_button(ui, tr("notifications_clear_all"), style, move |ui| {
                        history.clear(ui)
                    });
                }
                let history = self.clone();
                Button::new("", 28.0, 28.0)
                    .icon(Icon::X)
                    .style(modal::close_style())
                    .on_click(move |ui| {
                        let host = history.state.borrow().host.clone();
                        if let Some(host) = host {
                            host.cancel(ui);
                        }
                    })
                    .build(ui);
            },
        );
    }

    fn remove_toasts(&self, ui: &mut Ui) {
        self.state.borrow_mut().shown.clear();
        let toasts = self.state.borrow().toasts;
        if let Some(toasts) = toasts {
            toasts.clear(ui);
        }
    }

    fn show_toast(&self, ui: &mut Ui) {
        let Some(entry) = self.state.borrow().history.front().cloned() else {
            return;
        };
        let toasts = self.state.borrow().toasts;
        // Yoru's toasts hold one plain text, so only their place in the window is used.
        let toasts = toasts.unwrap_or_else(|| {
            let toasts = Toast::new().top(true).build(ui);
            self.state.borrow_mut().toasts = Some(toasts);
            toasts
        });
        let mut shown = std::mem::take(&mut self.state.borrow_mut().shown);
        let present = ui.children(toasts.root).to_vec();
        shown.retain(|(card, title, detail)| {
            // Several requests can fail the same way at once; show that message only once.
            let same = *title == entry.title && *detail == entry.detail;
            if same && present.contains(card) {
                ui.remove_element(*card);
            }
            !same && present.contains(card)
        });
        if shown.len() >= TOAST_LIMIT {
            ui.remove_element(shown.remove(0).0);
        }
        let duration = toast_duration(&self.settings.borrow());
        let card = toast_card(ui, toasts.root, &entry);
        ui.after(card, duration, |ui, card| {
            ui.remove_element(card);
        });
        shown.push((card, entry.title, entry.detail));
        self.state.borrow_mut().shown = shown;
    }
}

fn icon(ui: &mut Ui, entry: &Entry) {
    let (icon, color) = entry.kind.look();
    welcome::tile(ui, icon, TILE, color);
}

fn empty(ui: &mut Ui) {
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto)
            .gap(10.0)
            .padding(Padding {
                top: 28.0,
                bottom: 28.0,
                ..Padding::ZERO
            })
            .align(Align::Center),
        |ui| {
            theme::icon(Icon::BellOff, 24.0, theme::muted()).build(ui);
            theme::text(tr("no_notifications_yet"))
                .width(Size::Auto)
                .font_size(13.0)
                .color(theme::muted())
                .selectable(false)
                .build(ui);
        },
    );
}

fn history_text(ui: &mut Ui, entry: &Entry) {
    ui.stack(
        StackLayout::horizontal(Size::Fill, Size::Auto)
            .gap(8.0)
            .align(Align::Center),
        |ui| {
            let title = theme::text(&entry.title)
                .font_size(14.0)
                .max_lines(2)
                .ellipsis()
                .selectable(false);
            wrapping(ui, if entry.read { title } else { title.bold() });
            if !entry.read {
                ui.frame(Frame::new(Size::Px(6.0), Size::Px(6.0), theme::accent()).radius(3));
            }
            theme::text(&entry.at.format("%H:%M").to_string())
                .width(Size::Auto)
                .font_size(12.0)
                .color(theme::muted())
                .selectable(false)
                .build(ui);
        },
    );
    detail(ui, &entry.detail);
    action(ui, entry, None);
}

fn detail(ui: &mut Ui, text: &str) {
    if !text.trim().is_empty() {
        let text = theme::text(text.trim())
            .font_size(13.0)
            .color(theme::muted())
            .max_lines(4)
            .ellipsis()
            .selectable(false);
        wrapping(ui, text);
    }
}

/// The entry's button, which also takes away the popup it is in.
fn action(ui: &mut Ui, entry: &Entry, card: Option<NodeId>) {
    let Some(action) = entry.action.clone() else {
        return;
    };
    let style = ButtonStyle {
        font_size: 13.0,
        ..modal::primary_style()
    };
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).padding(Padding {
            top: 5.0,
            bottom: 5.0,
            ..Padding::ZERO
        }),
        |ui| {
            compact_button(ui, action.label, style, move |ui| {
                (action.run)(ui);
                if let Some(card) = card {
                    ui.remove_element(card);
                }
            });
        },
    );
}

fn toast_card(ui: &mut Ui, parent: NodeId, entry: &Entry) -> NodeId {
    let width = (ui.window_size().x() - 64.0).clamp(1.0, TOAST_WIDTH);
    let mut card = parent;
    ui.child_of(parent, |ui| {
        card = ui.frame(
            Frame::new(Size::Px(width), Size::Auto, modal::opaque_surface())
                .radius(theme::radius(12))
                .border(1.0, theme::border())
                .shadow(Vec2::new(0.0, 6.0), 18.0, Color::rgba(0, 0, 0, 90))
                .block_input(true),
        );
        ui.child_of(card, |ui| {
            ui.stack(
                StackLayout::horizontal(Size::Fill, Size::Auto)
                    .padding(12.0)
                    .gap(12.0),
                |ui| {
                    icon(ui, entry);
                    ui.stack(
                        StackLayout::vertical(Size::Fill, Size::Auto).gap(3.0),
                        |ui| {
                            styled_text_block(ui, &entry.title, 14.0, |text| {
                                text.bold().selectable(false)
                            });
                            detail(ui, &shortened(&entry.detail));
                            action(ui, entry, Some(card));
                        },
                    );
                    Button::new("", 26.0, 26.0)
                        .icon(Icon::X)
                        .style(modal::close_style())
                        .on_click(move |ui| {
                            ui.remove_element(card);
                        })
                        .build(ui);
                },
            );
        });
        // Clicking anywhere dismisses it, unless there is a button to miss.
        if entry.action.is_none()
            && let Some(mut frame) = ui.frame_mut(card)
        {
            frame.set_on_click(move |ui, _| {
                ui.remove_element(card);
            });
        }
    });
    card
}

/// A detail short enough for a popup. The history keeps all of it.
fn shortened(detail: &str) -> Cow<'_, str> {
    let detail = detail.trim();
    match detail.char_indices().nth(TOAST_DETAIL) {
        Some((end, _)) => format!("{}…", &detail[..end]).into(),
        None => detail.into(),
    }
}

fn toast_duration(settings: &Settings) -> Duration {
    Duration::from_secs(settings.notification_popup_seconds.clamp(
        *NOTIFICATION_POPUP_SECONDS.start(),
        *NOTIFICATION_POPUP_SECONDS.end(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_keeps_the_latest_hundred_and_tracks_read_entries() {
        let mut state = State::default();
        for index in 0..=HISTORY_LIMIT {
            state.push(Kind::Info, "Notice", index.to_string());
        }
        assert_eq!(state.history.len(), HISTORY_LIMIT);
        assert_eq!(state.history.front().unwrap().detail, "100");
        assert_eq!(state.history.back().unwrap().detail, "1");
        state.mark_read();
        assert_eq!(state.unread(), 0);
        state.push(Kind::Info, "Notice", String::new());
        assert_eq!(state.unread(), 1);
        assert_eq!(state.history.len(), HISTORY_LIMIT);
    }

    #[test]
    fn optional_events_are_independent_of_each_other() {
        let events = [Event::EpisodeAired, Event::BackgroundMetadataError];
        let mut settings = Settings::default();
        assert!(events.iter().all(|event| event.enabled(&settings)));
        let disable: [fn(&mut Settings); 2] = [
            |s| s.notify_episode_aired = false,
            |s| s.notify_background_metadata_errors = false,
        ];
        for (index, disable) in disable.into_iter().enumerate() {
            settings = Settings::default();
            disable(&mut settings);
            assert_eq!(
                events.map(|event| event.enabled(&settings)),
                std::array::from_fn(|event| event != index)
            );
        }
    }

    #[test]
    fn toasts_shorten_long_details_on_character_boundaries() {
        assert_eq!(shortened(""), "");
        assert_eq!(shortened(" done\n"), "done");
        let exact = "語".repeat(TOAST_DETAIL);
        assert_eq!(shortened(&exact), exact);
        assert_eq!(shortened(&format!("{exact}語")), format!("{exact}…"));
    }

    #[test]
    fn toast_preferences_use_shared_defaults_and_clamp_duration() {
        let mut settings = Settings::default();
        assert_eq!(toast_duration(&settings), Duration::from_secs(10));
        settings.notification_popup_seconds = 4;
        assert_eq!(toast_duration(&settings), Duration::from_secs(4));
        settings.notification_popup_seconds = u64::MAX;
        assert_eq!(toast_duration(&settings), Duration::from_secs(15));
    }
}
