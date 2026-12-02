//! Request deadlines and a coalesced, dismissible timeout notification.

use std::{
    fmt::Display,
    future::Future,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

use eframe::egui::{self, RichText, vec2};

use super::i18n::tr;
use super::theme::{BORDER, MUTED, SURFACE, TEXT};

pub(super) const REQUEST_TIMEOUT: Duration = Duration::from_secs(70);
pub(super) const TIMEOUT_MESSAGE: &str =
    super::i18n::pack::the_request_timed_out_after_70_seconds!(en);

fn timeout_title() -> &'static str {
    tr!(request_timed_out)
}

fn timeout_message() -> &'static str {
    tr!(the_request_timed_out_after_70_seconds)
}

static TIMEOUT_EVENTS: AtomicU64 = AtomicU64::new(0);

pub(super) async fn run<T, E: Display>(
    future: impl Future<Output = Result<T, E>>,
) -> Result<T, String> {
    run_with_deadline(future, REQUEST_TIMEOUT, Some(&TIMEOUT_EVENTS)).await
}

/// Background callers decide whether to report an accepted timeout on the UI thread.
pub(super) async fn run_background<T, E: Display>(
    future: impl Future<Output = Result<T, E>>,
) -> Result<T, String> {
    run_with_deadline(future, REQUEST_TIMEOUT, None).await
}

pub(super) fn report_timeout() {
    TIMEOUT_EVENTS.fetch_add(1, Ordering::Release);
}

async fn run_with_deadline<T, E: Display>(
    future: impl Future<Output = Result<T, E>>,
    duration: Duration,
    events: Option<&AtomicU64>,
) -> Result<T, String> {
    match tokio::time::timeout(duration, future).await {
        Ok(result) => result.map_err(|error| error.to_string()),
        Err(_) => {
            if let Some(events) = events {
                events.fetch_add(1, Ordering::Release);
            }
            Err(TIMEOUT_MESSAGE.into())
        }
    }
}

pub(super) struct TimeoutNotice {
    observed: u64,
    forwarded: u64,
    open: bool,
    last_forwarded: Option<Instant>,
}

impl Default for TimeoutNotice {
    fn default() -> Self {
        let observed = TIMEOUT_EVENTS.load(Ordering::Acquire);
        Self {
            observed,
            forwarded: observed,
            open: false,
            last_forwarded: None,
        }
    }
}

impl TimeoutNotice {
    /// Forward timeouts independently of the dismissible popup.
    pub(super) fn take_error_notice(&mut self) -> Option<(&'static str, String)> {
        self.take_error_notice_at(TIMEOUT_EVENTS.load(Ordering::Acquire), Instant::now())
    }

    fn take_error_notice_at(
        &mut self,
        events: u64,
        now: Instant,
    ) -> Option<(&'static str, String)> {
        if events == self.forwarded {
            return None;
        }
        self.forwarded = events;
        if self
            .last_forwarded
            .is_some_and(|last| now.saturating_duration_since(last) < REQUEST_TIMEOUT)
        {
            return None;
        }
        self.last_forwarded = Some(now);
        Some((timeout_title(), timeout_message().into()))
    }

    pub(super) fn show(&mut self, ctx: &egui::Context) {
        let events = TIMEOUT_EVENTS.load(Ordering::Acquire);
        if events != self.observed {
            self.observed = events;
            self.open = true;
        }
        if !self.open {
            return;
        }
        let width = (ctx.content_rect().width() - 48.0).clamp(120.0, 340.0);
        let popup = egui::Window::new(timeout_title())
            .id(egui::Id::unique("request-timeout-notification"))
            .title_bar(false)
            .resizable(false)
            .collapsible(false)
            .movable(false)
            .anchor(egui::Align2::RIGHT_TOP, vec2(-16.0, 88.0))
            .constrain_to(ctx.content_rect().shrink(8.0))
            .default_width(width)
            .frame(
                egui::Frame::new()
                    .fill(SURFACE())
                    .stroke(egui::Stroke::new(1.0_f32, BORDER()))
                    .corner_radius(12)
                    .inner_margin(16),
            )
            .show(ctx, |ui| {
                ui.set_max_width(width);
                let close = ui
                    .horizontal(|ui| {
                        let close = ui
                            .scope(|ui| {
                                ui.spacing_mut().button_padding = egui::Vec2::ZERO;
                                ui.add_sized(
                                    [28.0, 28.0],
                                    egui::Button::new(
                                        RichText::new("×")
                                            .size(22.0)
                                            .color(egui::Color32::from_rgb(245, 115, 115)),
                                    )
                                    .fill(egui::Color32::from_rgba_unmultiplied(235, 105, 105, 12))
                                    .stroke(egui::Stroke::new(
                                        1.0_f32,
                                        egui::Color32::from_rgba_unmultiplied(235, 105, 105, 85),
                                    ))
                                    .corner_radius(7),
                                )
                                .on_hover_text(tr!(dismiss_notification))
                                .clicked()
                            })
                            .inner;
                        ui.label(RichText::new(timeout_title()).strong().color(TEXT()));
                        close
                    })
                    .inner;
                ui.add_space(10.0);
                ui.label(RichText::new(timeout_message()).color(MUTED()));
                ui.add_space(6.0);
                ui.label(
                    RichText::new(tr!(your_existing_data_has_been_kept))
                        .small()
                        .color(MUTED()),
                );
                close
            });
        if popup.is_some_and(|response| response.inner == Some(true)) {
            self.open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, atomic::AtomicBool};

    #[tokio::test]
    async fn deadline_cancels_waiting_future_and_reports_refresh_guidance() {
        struct Dropped(Arc<AtomicBool>);
        impl Drop for Dropped {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
            }
        }
        let dropped = Arc::new(AtomicBool::new(false));
        let guard = Dropped(Arc::clone(&dropped));
        let result = run_with_deadline(
            async move {
                let _guard = guard;
                std::future::pending::<Result<(), String>>().await
            },
            Duration::from_millis(1),
            None,
        )
        .await;
        assert_eq!(result.unwrap_err(), TIMEOUT_MESSAGE);
        assert!(dropped.load(Ordering::Acquire));
        assert_eq!(REQUEST_TIMEOUT, Duration::from_secs(70));
    }

    #[tokio::test]
    async fn background_timeout_does_not_report_but_foreground_timeout_does() {
        let events = AtomicU64::new(0);
        let pending = || std::future::pending::<Result<(), String>>();
        assert_eq!(
            run_with_deadline(pending(), Duration::from_millis(1), None)
                .await
                .unwrap_err(),
            TIMEOUT_MESSAGE
        );
        assert_eq!(events.load(Ordering::Acquire), 0);
        assert_eq!(
            run_with_deadline(pending(), Duration::from_millis(1), Some(&events))
                .await
                .unwrap_err(),
            TIMEOUT_MESSAGE
        );
        assert_eq!(events.load(Ordering::Acquire), 1);
        let mut notice = TimeoutNotice {
            observed: 0,
            forwarded: 0,
            open: false,
            last_forwarded: None,
        };
        assert!(
            notice
                .take_error_notice_at(events.load(Ordering::Acquire), Instant::now())
                .is_some()
        );
    }

    #[tokio::test]
    async fn normal_results_and_errors_are_unchanged() {
        assert_eq!(run(async { Ok::<_, String>(42) }).await.unwrap(), 42);
        assert_eq!(
            run(async { Err::<(), _>("offline") }).await.unwrap_err(),
            "offline"
        );
    }

    #[test]
    fn forwarded_timeouts_are_coalesced_and_rate_limited() {
        let mut notice = TimeoutNotice::default();
        let start = Instant::now();
        let events = notice.forwarded.wrapping_add(2);
        notice.open = true;
        assert_eq!(
            notice.take_error_notice_at(events, start),
            Some(("Request timed out", TIMEOUT_MESSAGE.into()))
        );
        assert!(notice.open);
        assert_ne!(notice.observed, events);
        assert!(notice.take_error_notice_at(events, start).is_none());
        assert!(
            notice
                .take_error_notice_at(events.wrapping_add(1), start + Duration::from_secs(1))
                .is_none()
        );
        assert!(
            notice
                .take_error_notice_at(events.wrapping_add(1), start + REQUEST_TIMEOUT)
                .is_none()
        );
        assert!(
            notice
                .take_error_notice_at(events.wrapping_add(2), start + REQUEST_TIMEOUT)
                .is_some()
        );
    }

    #[test]
    fn timeout_popup_has_top_left_close_button_and_can_be_dismissed() {
        let ctx = egui::Context::default();
        super::super::configure_style(&ctx);
        let mut notice = TimeoutNotice::default();
        TIMEOUT_EVENTS.fetch_add(1, Ordering::Release);
        let render = |notice: &mut TimeoutNotice, events| {
            crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(1000.0, 700.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| notice.show(ctx),
            )
        };
        render(&mut notice, vec![]);
        assert!(notice.take_error_notice().is_some());
        let output = render(&mut notice, vec![]);
        let position = |label: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == label => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing {label}"))
        };
        let close = position("×");
        let title = position("Request timed out");
        assert!(close.x < title.x);
        assert!(close.x > 500.0, "notification must be on the right");
        assert!((close.y - title.y).abs() < 4.0);
        assert!(notice.open);
        for pressed in [true, false] {
            render(
                &mut notice,
                vec![
                    egui::Event::PointerMoved(close),
                    egui::Event::PointerButton {
                        pos: close,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        assert!(!notice.open);
    }
}
