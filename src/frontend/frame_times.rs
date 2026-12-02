use std::{
    cmp::Reverse,
    collections::{HashMap, VecDeque},
    time::Instant,
};

use eframe::egui::{self, RichText};

use super::{MUTED, TEXT, i18n::tr, widgets::panel};

const SAMPLE_LIMIT: usize = 240;
const IDLE_GAP_MS: f64 = 250.0;
const REPAINT_PASS_LIMIT: usize = 120;
const REPAINT_TOP_SITES: usize = 5;

type RepaintSite = (&'static str, u32);

#[derive(Default)]
struct RepaintHistory {
    last_sample: Option<(u64, u64)>,
    passes: VecDeque<(Vec<egui::RepaintCause>, u64)>,
    counts: HashMap<RepaintSite, usize>,
    total: usize,
    redraws: u64,
}

impl RepaintHistory {
    fn record(&mut self, ctx: &egui::Context) {
        let pass = ctx.cumulative_pass_nr();
        let frame = ctx.cumulative_frame_nr();
        // Causes are from the previous pass, so skip the first pass after enabling.
        let Some((last_pass, last_frame)) = self.last_sample.replace((pass, frame)) else {
            return;
        };
        if last_pass == pass {
            return;
        }
        let redraws = frame.saturating_sub(last_frame);
        let causes = ctx.repaint_causes();
        if self.passes.len() == REPAINT_PASS_LIMIT {
            let (oldest, oldest_redraws) = self.passes.pop_front().unwrap();
            self.redraws -= oldest_redraws;
            self.total -= oldest.len();
            for cause in oldest {
                let site = (cause.file, cause.line);
                let count = self.counts.get_mut(&site).unwrap();
                *count -= 1;
                if *count == 0 {
                    self.counts.remove(&site);
                }
            }
        }
        self.total += causes.len();
        for cause in &causes {
            *self.counts.entry((cause.file, cause.line)).or_default() += 1;
        }
        self.redraws += redraws;
        self.passes.push_back((causes, redraws));
    }

    fn top_sites(&self) -> Vec<(RepaintSite, usize)> {
        let mut sites: Vec<_> = self
            .counts
            .iter()
            .map(|(&site, &count)| (site, count))
            .collect();
        sites.sort_unstable_by_key(|&(site, count)| (Reverse(count), site));
        sites.truncate(REPAINT_TOP_SITES);
        sites
    }

    fn show(&self, ui: &mut egui::Ui) {
        ui.monospace(format!("{} ({})", tr!(profiler_ui_redraws), self.redraws));
        let heading = format!("{} ({})", tr!(profiler_repaint_requests), self.total);
        egui::CollapsingHeader::new(heading)
            .id_salt("profiler-repaint-requests")
            .show(ui, |ui| {
                ui.label(
                    RichText::new(tr!(profiler_repaint_sample; passes = self.passes.len()))
                        .small()
                        .color(MUTED()),
                );
                for ((file, line), count) in self.top_sites() {
                    let name = file.strip_prefix("src/frontend/").unwrap_or_else(|| {
                        file.rsplit_once("/src/").map_or(file, |(_, path)| path)
                    });
                    let label = egui::Label::new(
                        RichText::new(format!("{count:>4}  {name}:{line}")).monospace(),
                    )
                    .truncate();
                    ui.add(label).on_hover_text(format!("{file}:{line}"));
                }
            });
    }
}

struct Sample {
    interval_ms: f64,
    cpu_ms: Option<f64>,
    draw_ms: f64,
}

#[derive(Default)]
pub(super) struct FrameTimes {
    samples: VecDeque<Sample>,
    pending: Option<(Instant, f64)>,
    last_frame: Option<u64>,
    repaints: RepaintHistory,
}

impl FrameTimes {
    pub fn clear(&mut self) {
        self.samples.clear();
        self.pending = None;
        self.last_frame = None;
        self.repaints = RepaintHistory::default();
    }

    pub fn record_repaints(&mut self, ctx: &egui::Context) {
        self.repaints.record(ctx);
    }

    pub fn record_pass(
        &mut self,
        frame: u64,
        started: Instant,
        draw_ms: f64,
        cpu_seconds: Option<f32>,
    ) {
        if self.last_frame.replace(frame) == Some(frame) {
            // Extra layout passes add draw time, but don't start another frame interval.
            if let Some((_, pending_draw_ms)) = &mut self.pending {
                *pending_draw_ms += draw_ms;
            }
            return;
        }
        self.record(started, draw_ms, cpu_seconds);
    }

    fn record(&mut self, started: Instant, draw_ms: f64, cpu_seconds: Option<f32>) {
        // eframe reports the previous frame's CPU time. Pair it with that
        // frame's draw time and the interval from its start to this redraw.
        let Some((previous, previous_draw_ms)) = self.pending.replace((started, draw_ms)) else {
            return;
        };
        let interval_ms = started.saturating_duration_since(previous).as_secs_f64() * 1000.0;
        if interval_ms <= 0.0 || interval_ms > IDLE_GAP_MS {
            return;
        }
        let cpu_ms = cpu_seconds
            .filter(|value| value.is_finite() && *value >= 0.0)
            .map(|value| f64::from(value) * 1000.0);

        if self.samples.len() == SAMPLE_LIMIT {
            self.samples.pop_front();
        }
        self.samples.push_back(Sample {
            interval_ms,
            cpu_ms,
            draw_ms: previous_draw_ms,
        });
    }

    /// Returns true when the profiler's close button is clicked.
    pub fn show(&self, ctx: &egui::Context) -> bool {
        self.show_snapshots(
            ctx,
            zanui::backend::timing::snapshot(),
            zanui::backend::timing::cache_snapshot(),
        )
    }

    fn show_snapshots(
        &self,
        ctx: &egui::Context,
        backend: zanui::backend::timing::Snapshot,
        cache: zanui::backend::timing::Snapshot,
    ) -> bool {
        let latest = self.samples.back();
        if latest.is_none() && self.pending.is_none() {
            return false;
        }
        let mut scratch = [0.0; SAMPLE_LIMIT];
        let cpu = summarize(
            self.samples.iter().filter_map(|sample| sample.cpu_ms),
            &mut scratch,
        );
        let draw = summarize(
            self.samples.iter().map(|sample| sample.draw_ms),
            &mut scratch,
        );
        let interval = latest.map(|sample| sample.interval_ms);
        let (average_fps, low_fps) = summarize_fps(&self.samples, &mut scratch);

        let formatted = |value: Option<f64>, decimals| {
            value.map_or_else(|| "—".into(), |value| format!("{value:.decimals$}"))
        };
        let mut close = false;

        egui::Area::new(egui::Id::unique("frame-time-overlay"))
            .pivot(egui::Align2::RIGHT_BOTTOM)
            .default_pos(ctx.content_rect().right_bottom() - egui::vec2(16.0, 16.0))
            .order(egui::Order::Foreground)
            .movable(true)
            .show(ctx, |ui| {
                panel().inner_margin(12).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        close = ui
                            .add(
                                egui::Button::new(
                                    RichText::new("×")
                                        .size(16.0)
                                        .color(egui::Color32::LIGHT_RED),
                                )
                                .small()
                                .min_size(egui::vec2(22.0, 22.0))
                                .corner_radius(5),
                            )
                            .on_hover_text("Close profiler")
                            .clicked();
                        ui.add(
                            egui::Label::new(RichText::new("Frame timing").strong().color(TEXT()))
                                .selectable(false),
                        )
                        .on_hover_text("Drag to move");
                    });
                    ui.monospace(format!("Frame interval  {} ms", formatted(interval, 2)))
                        .on_hover_text("Time between draw starts for the last active sample. Gaps over 250 ms are ignored; this is not a GPU presentation timestamp.");
                    ui.monospace(format!(
                        "CPU frame       {} ms",
                        formatted(latest.and_then(|sample| sample.cpu_ms), 2),
                    ));
                    ui.monospace(format!(
                        "App draw        {} ms",
                        formatted(latest.map(|sample| sample.draw_ms), 2),
                    ));
                    ui.monospace(tr!(profiler_average_fps; fps = formatted(average_fps, 1)));
                    ui.monospace(tr!(profiler_low_fps; fps = formatted(low_fps, 1)))
                        .on_hover_text(tr!(profiler_low_fps_hint));

                    ui.monospace(format!(
                        "Cache hit last {} µs",
                        formatted(
                            cache
                                .last
                                .map(|duration| duration.as_secs_f64() * 1_000_000.0),
                            2
                        )
                    ));

                    ui.label(
                        RichText::new(format!(
                            "{} profiled fresh hits · memory/disk",
                            cache.completed
                        ))
                        .size(10.0)
                        .color(MUTED()),
                    );
                    ui.monospace(format!(
                        "Backend last {} ms",
                        formatted(
                            backend.last.map(|duration| duration.as_secs_f64() * 1000.0),
                            2
                        )
                    ));
                    ui.monospace(format!("Backend in flight {} spans", backend.active));
                    for category in zanui::backend::timing::Category::ALL {
                        ui.monospace(format!(
                            "  {}: {}",
                            category.label(),
                            backend.categories[category as usize]
                        ));
                    }
                    ui.label(
                        RichText::new(format!("{} timed API/cache samples", backend.completed))
                            .size(10.0)
                            .color(MUTED()),
                    );
                    ui.label(
                        RichText::new(
                            "Live spans include nested work and waits; not unique requests",
                        )
                        .size(10.0)
                        .color(MUTED()),
                    );
                    ui.label(
                        RichText::new("Work started while disabled is not counted retroactively")
                            .size(10.0)
                            .color(MUTED()),
                    );
                    ui.monospace("p50 / p95 / p99 / max");
                    for (label, [p50, p95, p99, max]) in [("CPU frame", cpu), ("App draw ", draw)] {
                        ui.monospace(format!(
                            "{label}  {} / {} / {} / {} ms",
                            formatted(p50, 2),
                            formatted(p95, 2),
                            formatted(p99, 2),
                            formatted(max, 2),
                        ));
                    }
                    ui.label(
                        RichText::new(format!(
                            "Last {} active frames · not GPU timing",
                            self.samples.len()
                        ))
                        .size(10.0)
                        .color(MUTED()),
                    );
                    self.repaints.show(ui);
                });
            });

        close
    }
}

fn summarize_fps(
    samples: &VecDeque<Sample>,
    scratch: &mut [f64; SAMPLE_LIMIT],
) -> (Option<f64>, Option<f64>) {
    let count = samples.len();
    if count == 0 {
        return (None, None);
    }
    let mut total_ms = 0.0;
    for (slot, sample) in scratch.iter_mut().zip(samples) {
        *slot = sample.interval_ms;
        total_ms += *slot;
    }
    let average = 1000.0 * count as f64 / total_ms;
    let low = (count >= 100).then(|| {
        let tail = count.div_ceil(100);
        let (_, cutoff, slower) =
            scratch[..count].select_nth_unstable_by(count - tail, f64::total_cmp);
        let slow_ms = *cutoff + slower.iter().sum::<f64>();
        1000.0 * tail as f64 / slow_ms
    });
    (Some(average), low)
}

fn summarize(
    values: impl Iterator<Item = f64>,
    scratch: &mut [f64; SAMPLE_LIMIT],
) -> [Option<f64>; 4] {
    let mut count = 0;
    for value in values {
        scratch[count] = value;
        count += 1;
    }
    let values = &mut scratch[..count];
    values.sort_unstable_by(f64::total_cmp);
    [
        percentile(values, 0.5),
        percentile(values, 0.95),
        percentile(values, 0.99),
        values.last().copied(),
    ]
}

fn percentile(sorted: &[f64], fraction: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let index = ((sorted.len() as f64 * fraction).ceil() as usize)
        .saturating_sub(1)
        .min(sorted.len() - 1);
    Some(sorted[index])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn repaint_history_counts_call_sites_and_expires_old_passes() {
        let ctx = egui::Context::default();
        let mut timings = FrameTimes::default();
        let request_line = line!() + 4;
        crate::frontend::tests::run_pass(&ctx, Default::default(), |ctx| {
            timings.record_repaints(ctx);
            for _ in 0..3 {
                ctx.request_repaint();
            }
        });
        let site = (file!(), request_line);
        crate::frontend::tests::run_pass(&ctx, Default::default(), |ctx| {
            timings.record_repaints(ctx);
            timings.record_repaints(ctx);
            assert_eq!(timings.repaints.top_sites()[0], (site, 3));
            assert_eq!(timings.repaints.passes.len(), 1);
        });
        for _ in 0..REPAINT_PASS_LIMIT {
            crate::frontend::tests::run_pass(&ctx, Default::default(), |ctx| {
                timings.record_repaints(ctx);
            });
        }
        assert_eq!(timings.repaints.passes.len(), REPAINT_PASS_LIMIT);
        assert!(!timings.repaints.counts.contains_key(&site));
        timings.clear();
        assert_eq!(timings.repaints.total, 0);
        assert!(timings.repaints.top_sites().is_empty());
    }

    #[test]
    fn multiple_passes_in_one_frame_count_as_one_redraw() {
        let ctx = egui::Context::default();
        ctx.options_mut(|options| options.max_passes = 2.try_into().unwrap());
        let mut history = RepaintHistory::default();
        let mut passes = 0;
        crate::frontend::tests::run_pass(&ctx, Default::default(), |ctx| {
            history.record(ctx);
            passes += 1;
            if passes == 1 {
                ctx.request_discard("force a second layout pass");
            }
        });
        assert_eq!(passes, 2);
        assert_eq!(history.redraws, 0);
        crate::frontend::tests::run_pass(&ctx, Default::default(), |ctx| {
            history.record(ctx);
        });
        assert_eq!(history.passes.len(), 2);
        assert_eq!(history.redraws, 1);
    }

    #[test]
    fn samples_are_bounded_and_first_idle_frame_is_not_counted_as_cpu_time() {
        let mut timings = FrameTimes::default();
        let started = Instant::now();
        timings.record(started, 1.0, Some(99.0));
        assert!(timings.samples.is_empty());
        for index in 1..=300 {
            timings.record(
                started + Duration::from_millis(index * 10),
                1.0,
                Some(0.002),
            );
        }
        assert_eq!(timings.samples.len(), SAMPLE_LIMIT);
        assert_eq!(timings.samples.back().unwrap().interval_ms, 10.0);
        assert!((timings.samples.back().unwrap().cpu_ms.unwrap() - 2.0).abs() < 0.001);
        timings.clear();
        assert!(timings.samples.is_empty() && timings.pending.is_none());
    }

    #[test]
    fn idle_gaps_do_not_enter_any_frame_summary() {
        let mut timings = FrameTimes::default();
        let started = Instant::now();
        timings.record(started, 1.0, None);
        timings.record(started + Duration::from_millis(50), 8.0, Some(0.001));
        timings.record(started + Duration::from_secs(1), 0.5, Some(0.010));
        assert_eq!(timings.samples.len(), 1);
        assert_eq!(timings.samples[0].interval_ms, 50.0);

        timings.record(started + Duration::from_millis(1006), 1.0, Some(0.002));
        assert_eq!(timings.samples.len(), 2);
        let resumed = timings.samples.back().unwrap();
        assert_eq!(resumed.interval_ms, 6.0);
        assert_eq!(resumed.draw_ms, 0.5);
        assert!((resumed.cpu_ms.unwrap() - 2.0).abs() < 0.001);
    }

    #[test]
    fn fps_uses_elapsed_intervals_and_the_slowest_one_percent() {
        let mut timings = FrameTimes::default();
        let mut scratch = [0.0; SAMPLE_LIMIT];
        assert_eq!(summarize_fps(&timings.samples, &mut scratch), (None, None));
        let mut started = Instant::now();
        timings.record(started, 1.0, None);
        for _ in 0..99 {
            started += Duration::from_millis(5);
            timings.record(started, 1.0, None);
        }
        assert_eq!(
            summarize_fps(&timings.samples, &mut scratch),
            (Some(200.0), None)
        );
        for interval_ms in [10, 20] {
            started += Duration::from_millis(interval_ms);
            timings.record(started, 1.0, None);
        }
        assert_eq!(
            summarize_fps(&timings.samples, &mut scratch),
            (Some(101_000.0 / 525.0), Some(2_000.0 / 30.0))
        );
    }

    #[test]
    fn fps_counts_a_frame_with_two_passes_once() {
        let mut timings = FrameTimes::default();
        let started = Instant::now();
        timings.record_pass(0, started, 0.25, None);
        timings.record_pass(0, started + Duration::from_millis(1), 0.5, None);
        assert!(timings.samples.is_empty());
        timings.record_pass(1, started + Duration::from_millis(5), 1.0, Some(0.001));
        assert_eq!(timings.samples.len(), 1);
        assert_eq!(timings.samples[0].interval_ms, 5.0);
        assert_eq!(timings.samples[0].draw_ms, 0.75);
    }

    #[test]
    fn cpu_draw_and_interval_refer_to_the_same_frame() {
        let mut timings = FrameTimes::default();
        let started = Instant::now();
        timings.record(started, 0.4, None);
        timings.record(started + Duration::from_millis(6), 3.0, Some(0.001));
        timings.record(started + Duration::from_millis(17), 0.5, Some(0.004));

        let first = &timings.samples[0];
        assert_eq!(first.draw_ms, 0.4);
        assert_eq!(first.interval_ms, 6.0);
        assert!((first.cpu_ms.unwrap() - 1.0).abs() < 0.001);
        let second = &timings.samples[1];
        assert_eq!(second.draw_ms, 3.0);
        assert_eq!(second.interval_ms, 11.0);
        assert!((second.cpu_ms.unwrap() - 4.0).abs() < 0.001);
    }

    #[test]
    fn cpu_and_draw_have_separate_summaries() {
        let mut scratch = [0.0; SAMPLE_LIMIT];
        assert_eq!(
            summarize([4.0, 1.0, 2.0].into_iter(), &mut scratch),
            [Some(2.0), Some(4.0), Some(4.0), Some(4.0)]
        );
        assert_eq!(
            summarize([0.4, 0.2].into_iter(), &mut scratch),
            [Some(0.2), Some(0.4), Some(0.4), Some(0.4)]
        );
        assert_eq!(summarize(std::iter::empty(), &mut scratch), [None; 4]);
        assert_eq!(
            summarize((1..=100).rev().map(f64::from), &mut scratch),
            [Some(50.0), Some(95.0), Some(99.0), Some(100.0)]
        );
    }

    #[test]
    fn percentiles_and_missing_cpu_values_are_handled() {
        assert_eq!(percentile(&[], 0.95), None);
        assert_eq!(percentile(&[1.0, 2.0, 3.0, 4.0, 100.0], 0.5), Some(3.0));
        assert_eq!(percentile(&[1.0, 2.0, 3.0, 4.0, 100.0], 0.95), Some(100.0));
        let mut timings = FrameTimes::default();
        let started = Instant::now();
        timings.record(started, 1.0, None);
        timings.record(started + Duration::from_millis(16), 1.0, Some(f32::NAN));
        assert!(timings.samples.back().unwrap().cpu_ms.is_none());
    }

    #[test]
    fn compact_red_close_button_and_profiler_dragging() {
        fn render(
            timings: &FrameTimes,
            ctx: &egui::Context,
            events: Vec<egui::Event>,
        ) -> (egui::FullOutput, bool) {
            let mut closed = false;
            let output = crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 700.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    closed = timings.show(ctx);
                },
            );
            (output, closed)
        }
        let mut timings = FrameTimes::default();
        timings.record(Instant::now(), 0.5, None);
        let ctx = egui::Context::default();
        render(&timings, &ctx, vec![]);
        let (output, closed) = render(&timings, &ctx, vec![]);
        assert!(!closed);
        let text_center = |label: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == label => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap()
        };
        let pointer = text_center("×");
        assert!(pointer.x < text_center("Frame timing").x);
        assert!(!render(&timings, &ctx, vec![egui::Event::PointerMoved(pointer)]).1);
        let button = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect)
                    if rect.rect.contains(pointer)
                        && rect.rect.width() >= 22.0
                        && rect.rect.width() < 30.0 =>
                {
                    Some(rect.rect)
                }
                _ => None,
            })
            .expect("compact close button");
        assert!(button.height() >= 22.0 && button.height() < 30.0);
        for pressed in [true, false] {
            let (_, closed) = render(
                &timings,
                &ctx,
                vec![egui::Event::PointerButton {
                    pos: pointer,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            assert_eq!(closed, !pressed);
        }
        let start = text_center("Frame timing");
        let end = start - egui::vec2(100.0, 80.0);
        render(&timings, &ctx, vec![egui::Event::PointerMoved(start)]);
        render(
            &timings,
            &ctx,
            vec![egui::Event::PointerButton {
                pos: start,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        render(&timings, &ctx, vec![egui::Event::PointerMoved(end)]);
        render(
            &timings,
            &ctx,
            vec![egui::Event::PointerButton {
                pos: end,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        let (moved, closed) = render(&timings, &ctx, vec![]);
        assert!(!closed);
        let title = moved
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == "Frame timing" => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap();
        assert!(
            (title - end).length() < 2.0,
            "dragged title: {title:?}, expected {end:?}"
        );
    }

    #[test]
    fn overlay_renders_without_opening_windows_or_links() {
        let mut timings = FrameTimes::default();
        let started = Instant::now();
        timings.record(started, 0.5, None);
        timings.record(started + Duration::from_millis(16), 0.5, Some(0.001));
        let ctx = egui::Context::default();
        let mut rendered_counts = false;
        for _ in 0..2 {
            let output = crate::frontend::tests::run_pass(&ctx, Default::default(), |ctx| {
                use zanui::backend::timing::Snapshot;
                assert!(!timings.show_snapshots(
                    ctx,
                    Snapshot {
                        last: None,
                        completed: 0,
                        active: 10,
                        categories: [1, 2, 3, 4]
                    },
                    Snapshot {
                        last: None,
                        completed: 0,
                        active: 0,
                        categories: [0; 4]
                    },
                ));
            });
            assert!(!output.shapes.is_empty());
            assert!(output.platform_output.commands.is_empty());
            if !output.shapes.is_empty() {
                let labels: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| {
                        if let egui::Shape::Text(text) = &shape.shape {
                            Some(text.galley.job.text.as_str())
                        } else {
                            None
                        }
                    })
                    .collect();
                // The first sizing pass may not paint the area yet.
                if labels.iter().any(|text| *text == "Frame timing") {
                    assert!(
                        labels
                            .iter()
                            .any(|text| text.starts_with("Backend in flight "))
                    );
                    assert!(labels.contains(&"Backend in flight 10 spans"));
                    assert!(labels.contains(&"UI redraws (0)"));
                    assert!(labels.contains(&"Repaint requests (0)"));
                    for (index, category) in zanui::backend::timing::Category::ALL
                        .into_iter()
                        .enumerate()
                    {
                        let expected = format!("  {}: {}", category.label(), index + 1);
                        assert!(labels.contains(&expected.as_str()));
                    }
                    rendered_counts = true;
                    assert!(labels.iter().any(|text| text.contains("nested work")));
                }
            }
        }
        assert!(
            rendered_counts,
            "profiler category counts were painted offline"
        );
    }
}
