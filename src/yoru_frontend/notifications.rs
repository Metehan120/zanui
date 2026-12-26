//! Session notification history and optional, independently dismissible toasts.
use std::{collections::VecDeque, time::Duration};

use yoru::{
    NodeId, Ui,
    layout::{Align, StackLayout},
    raw_elements::frame::Frame,
    states::SharedState,
    utils::{Area, Size, Vec2},
    widgets::{Toast, ToastHandle, ToastStyle},
};
use zanui::backend::settings::{NOTIFICATION_POPUP_SECONDS, Settings};

use crate::yoru_frontend::controls::Button;

use super::{i18n::tr, modal, theme};

const HISTORY_LIMIT: usize = 100;
/// Popups on screen at once, and the characters of detail in each.
const TOAST_LIMIT: usize = 4;
const TOAST_DETAIL: usize = 140;

type SetLabel = fn(&mut Ui, NodeId, usize);

#[derive(Clone)]
struct Entry {
    title: String,
    detail: String,
    read: bool,
}

#[derive(Default)]
struct State {
    history: VecDeque<Entry>,
    label: Option<(NodeId, SetLabel)>,
    history_view: Option<modal::Dialog>,
    toast: Option<(Duration, ToastHandle)>,
}

impl State {
    fn push(&mut self, title: &str, detail: String) {
        self.history.push_front(Entry {
            title: title.into(),
            detail,
            read: false,
        });
        self.history.truncate(HISTORY_LIMIT);
    }

    fn unread(&self) -> usize {
        self.history.iter().filter(|entry| !entry.read).count()
    }

    fn mark_read(&mut self, index: Option<usize>) {
        if let Some(index) = index {
            if let Some(entry) = self.history.get_mut(index) {
                entry.read = true;
            }
        } else {
            for entry in &mut self.history {
                entry.read = true;
            }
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
            self.push(ui, title, detail);
        }
    }

    pub(super) fn dismiss_popup(&self, ui: &mut Ui) {
        self.remove_toasts(ui);
    }

    pub(super) fn push(&self, ui: &mut Ui, title: &str, detail: impl Into<String>) {
        self.state.borrow_mut().push(title, detail.into());
        self.update_label(ui);
        if let Some(dialog) = self.history_view(ui) {
            self.render_history(ui, &dialog);
        } else if let Some(duration) = toast_duration(&self.settings.borrow()) {
            self.show_toast(ui, duration);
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
        let dialog = host.popover(ui, anchor, tr("notifications"), Vec2::new(340.0, 360.0));
        self.state.borrow_mut().history_view = Some(dialog.clone());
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

    fn render_history(&self, ui: &mut Ui, dialog: &modal::Dialog) {
        let state = self.state.borrow();
        dialog.body.clear(ui);
        dialog.body.add(ui, |ui| {
            if state.history.is_empty() {
                theme::text(tr("no_notifications_yet"))
                    .color(theme::muted())
                    .selectable(false)
                    .build(ui);
            }
            for (index, entry) in state.history.iter().enumerate() {
                ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).gap(3.0),
                    |ui| {
                        ui.stack(
                            StackLayout::horizontal(Size::Fill, Size::Px(26.0))
                                .align(Align::Center)
                                .gap(6.0),
                            |ui| {
                                let title = theme::text(&entry.title)
                                    .width(Size::Fill)
                                    .max_lines(1)
                                    .ellipsis()
                                    .selectable(false);
                                if entry.read { title } else { title.bold() }.build(ui);
                                if !entry.read {
                                    let history = self.clone();
                                    Button::new(tr("mark_read"), 92.0, 25.0)
                                        .style(theme::button())
                                        .on_click(move |ui| {
                                            history.state.borrow_mut().mark_read(Some(index));
                                            history.refresh(ui);
                                        })
                                        .build(ui);
                                }
                            },
                        );
                        if !entry.detail.is_empty() {
                            theme::text(&entry.detail)
                                .width(Size::Fill)
                                .color(theme::muted())
                                .font_size(13.0)
                                .max_lines(3)
                                .ellipsis()
                                .selectable(false)
                                .build(ui);
                        }
                        ui.frame(Frame::new(Size::Fill, Size::Px(1.0), theme::border()));
                    },
                );
            }
        });
        ui.clear_children(dialog.footer);
        if !state.history.is_empty() {
            ui.child_of(dialog.footer, |ui| {
                ui.stack(
                    StackLayout::horizontal(Size::Fill, Size::Auto).gap(6.0),
                    |ui| {
                        if state.unread() != 0 {
                            let history = self.clone();
                            Button::new(tr("mark_all_read"), 132.0, 28.0)
                                .style(theme::button())
                                .on_click(move |ui| {
                                    history.state.borrow_mut().mark_read(None);
                                    history.refresh(ui);
                                })
                                .build(ui);
                        }
                        let history = self.clone();
                        Button::new(tr("notifications_clear_all"), 110.0, 28.0)
                            .style(theme::button())
                            .on_click(move |ui| history.clear(ui))
                            .build(ui);
                    },
                );
            });
        }
    }

    fn remove_toasts(&self, ui: &mut Ui) {
        let toast = self.state.borrow().toast;
        if let Some((_, toast)) = toast {
            toast.clear(ui);
        }
    }

    fn show_toast(&self, ui: &mut Ui, duration: Duration) {
        let Some(text) = self.state.borrow().history.front().map(toast_text) else {
            return;
        };
        let current = self.state.borrow().toast;
        let toast = match current {
            Some((built, toast)) if built == duration => toast,
            // How long messages stay is fixed when the widget is built.
            old => {
                if let Some((_, old)) = old {
                    ui.remove_element(old.root);
                }
                let toast = Toast::new().top(true).duration(duration).build(ui);
                self.state.borrow_mut().toast = Some((duration, toast));
                toast
            }
        };
        // Several requests can fail the same way at once; show that message only once.
        for card in ui.children(toast.root).to_vec() {
            let label = ui.children(card).first().copied();
            if label
                .and_then(|label| ui.text_mut(label))
                .is_some_and(|label| label.text.as_str() == text)
            {
                ui.remove_element(card);
            }
        }
        let shown = ui.children(toast.root);
        if shown.len() >= TOAST_LIMIT {
            let oldest = shown[0];
            ui.remove_element(oldest);
        }
        let style = ToastStyle {
            background: modal::opaque_surface(),
            text: theme::foreground(),
            border_color: theme::border(),
            radius: theme::radius(12),
            font_size: 13.0,
            max_width: (ui.window_size().x() - 64.0).clamp(1.0, 290.0),
            ..ToastStyle::default()
        };
        toast.show_styled(ui, text, style);
    }
}

/// The title over a detail short enough for a popup. The history keeps all of it.
fn toast_text(entry: &Entry) -> String {
    let detail = entry.detail.trim();
    if detail.is_empty() {
        return entry.title.clone();
    }
    let mut text = format!("{}\n", entry.title);
    text.extend(detail.chars().take(TOAST_DETAIL));
    if detail.chars().nth(TOAST_DETAIL).is_some() {
        text.push('…');
    }
    text
}

fn toast_duration(settings: &Settings) -> Option<Duration> {
    let seconds = settings.notification_popup_seconds.clamp(
        *NOTIFICATION_POPUP_SECONDS.start(),
        *NOTIFICATION_POPUP_SECONDS.end(),
    );
    settings
        .show_notification_popups
        .then(|| Duration::from_secs(seconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_keeps_the_latest_hundred_and_tracks_read_entries() {
        let mut state = State::default();
        for index in 0..=HISTORY_LIMIT {
            state.push("Notice", index.to_string());
        }
        assert_eq!(state.history.len(), HISTORY_LIMIT);
        assert_eq!(state.history.front().unwrap().detail, "100");
        assert_eq!(state.history.back().unwrap().detail, "1");
        state.mark_read(Some(0));
        assert_eq!(state.unread(), HISTORY_LIMIT - 1);
        state.mark_read(None);
        assert_eq!(state.unread(), 0);
        assert_eq!(state.history.len(), HISTORY_LIMIT);
    }

    #[test]
    fn optional_events_are_independent_of_each_other_and_toasts() {
        let events = [Event::EpisodeAired, Event::BackgroundMetadataError];
        let mut settings = Settings::default();
        assert!(events.iter().all(|event| event.enabled(&settings)));
        assert_eq!(toast_duration(&settings), None);
        let disable: [fn(&mut Settings); 2] = [
            |s| s.notify_episode_aired = false,
            |s| s.notify_background_metadata_errors = false,
        ];
        for (index, disable) in disable.into_iter().enumerate() {
            settings = Settings {
                show_notification_popups: true,
                ..Settings::default()
            };
            disable(&mut settings);
            assert_eq!(
                events.map(|event| event.enabled(&settings)),
                std::array::from_fn(|event| event != index)
            );
            assert!(toast_duration(&settings).is_some());
        }
    }

    #[test]
    fn toasts_shorten_long_details_on_character_boundaries() {
        let entry = |detail: String| Entry {
            title: "Sync".into(),
            detail,
            read: false,
        };
        assert_eq!(toast_text(&entry(String::new())), "Sync");
        assert_eq!(toast_text(&entry("done".into())), "Sync\ndone");
        let exact = "語".repeat(TOAST_DETAIL);
        assert_eq!(toast_text(&entry(exact.clone())), format!("Sync\n{exact}"));
        assert_eq!(
            toast_text(&entry(format!("{exact}語"))),
            format!("Sync\n{exact}…")
        );
    }

    #[test]
    fn toast_preferences_use_shared_defaults_and_clamp_duration() {
        let settings = Settings::default();
        assert_eq!(toast_duration(&settings), None);
        let mut settings = Settings {
            show_notification_popups: true,
            ..settings
        };
        assert_eq!(toast_duration(&settings), Some(Duration::from_secs(10)));
        settings.notification_popup_seconds = 4;
        assert_eq!(toast_duration(&settings), Some(Duration::from_secs(4)));
        settings.notification_popup_seconds = u64::MAX;
        assert_eq!(toast_duration(&settings), Some(Duration::from_secs(15)));
    }
}
