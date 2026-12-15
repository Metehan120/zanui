//! Session notification history and optional, independently dismissible toasts.
use std::{cell::RefCell, collections::VecDeque, rc::Rc, time::Duration};

use yoru::{
    NodeId, Ui,
    layout::{Align, StackLayout},
    raw_elements::frame::Frame,
    utils::{Area, Color, Size, Vec2},
};
use zanui::backend::settings::{NOTIFICATION_POPUP_SECONDS, Settings};

use crate::yoru_frontend::controls::Button;

use super::{i18n::tr, modal, theme};

const HISTORY_LIMIT: usize = 100;
const TOAST_HEIGHT: f32 = 106.0;
const TOAST_INSET: f32 = 12.0;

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
    toast: Option<NodeId>,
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
    root: NodeId,
    settings: Rc<RefCell<Settings>>,
    state: Rc<RefCell<State>>,
}

impl Notifications {
    pub(super) fn new(root: NodeId, settings: Rc<RefCell<Settings>>) -> Self {
        Self {
            root,
            settings,
            state: Rc::default(),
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
        self.remove_toast(ui);
    }

    pub(super) fn push(&self, ui: &mut Ui, title: &str, detail: impl Into<String>) {
        self.state.borrow_mut().push(title, detail.into());
        self.remove_toast(ui);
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
        self.remove_toast(ui);
        let dialog = host.popover(ui, anchor, tr("notifications"), Vec2::new(340.0, 360.0));
        self.state.borrow_mut().history_view = Some(dialog.clone());
        self.render_history(ui, &dialog);
    }

    fn refresh(&self, ui: &mut Ui) {
        self.remove_toast(ui);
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

    fn remove_toast(&self, ui: &mut Ui) {
        let node = self.state.borrow_mut().toast.take();
        if let Some(node) = node {
            ui.remove_element(node);
        }
    }

    fn show_toast(&self, ui: &mut Ui, duration: Duration) {
        let Some(entry) = self.state.borrow().history.front().cloned() else {
            return;
        };
        ui.child_of(self.root, |ui| {
            let mut last_window = ui.window_size();
            let area = toast_area(last_window);
            let mut frame = Frame::new(
                Size::Px(area.size.x()),
                Size::Px(area.size.y()),
                modal::opaque_surface(),
            )
            .at(area.pos)
            .radius(12)
            .border(1.0, theme::border())
            .shadow(Vec2::new(0.0, 6.0), 20.0, Color::rgba(0, 0, 0, 48))
            .block_input(true);
            // Between the page transition and modal backdrops.
            frame.geometry.layer = 80;
            let node = ui.frame(frame);
            ui.child_of(node, |ui| {
                ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Fill)
                        .padding(10.0)
                        .gap(4.0),
                    |ui| {
                        ui.stack(
                            StackLayout::horizontal(Size::Fill, Size::Px(32.0))
                                .align(Align::Center)
                                .gap(6.0),
                            |ui| {
                                theme::text(&entry.title)
                                    .color(theme::accent())
                                    .bold()
                                    .width(Size::Fill)
                                    .max_lines(2)
                                    .ellipsis()
                                    .selectable(false)
                                    .build(ui);
                                let history = self.clone();
                                Button::new("×", 27.0, 27.0)
                                    .style(modal::close_style())
                                    .on_click(move |ui| history.remove_toast(ui))
                                    .build(ui);
                            },
                        );
                        theme::text(&entry.detail)
                            .font_size(13.0)
                            .line_height(16.0)
                            .width(Size::Fill)
                            .max_lines(3)
                            .ellipsis()
                            .selectable(false)
                            .build(ui);
                    },
                );
            });
            self.state.borrow_mut().toast = Some(node);
            ui.on_update(node, move |ui, node| {
                let window = ui.window_size();
                if window != last_window {
                    last_window = window;
                    let area = toast_area(window);
                    if let Some(mut frame) = ui.frame_mut(node) {
                        frame.geometry.offset = area.pos;
                        frame.geometry.set_px(area.size.x(), area.size.y());
                    }
                }
            });
            let history = self.clone();
            ui.after(node, duration, move |ui, _| history.remove_toast(ui));
        });
    }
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

fn toast_area(window: Vec2) -> Area {
    let width = (window.x() - 2.0 * TOAST_INSET).clamp(1.0, 320.0);
    let height = (window.y() - 2.0 * TOAST_INSET).clamp(1.0, TOAST_HEIGHT);
    Area::new(
        Vec2::new((window.x() - TOAST_INSET - width).max(0.0), TOAST_INSET),
        Vec2::new(width, height),
    )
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
        let events = [
            Event::EpisodeAired,
            Event::BackgroundMetadataError,
        ];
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
