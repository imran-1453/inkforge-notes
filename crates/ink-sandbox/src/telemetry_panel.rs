//! Bounded event and signal histories, with the T-006 suite on a separate worker.

use std::{collections::VecDeque, thread, time::Duration};

use egui::{pos2, vec2, Color32, Rect, Sense, Shape, Stroke, Ui};
use ink_math::{
    generate_synthetic_suite, run_ablation_matrix, PipelineBenchReport, StrokeRecording,
    DEFAULT_SYNTHETIC_SEED,
};

const LATENCY_WINDOW: usize = 1024;
const SIGNAL_WINDOW: usize = 240;
const BUCKETS: usize = 64;
const BUCKET_US: f64 = 5.0;

#[derive(Debug, Clone)]
pub struct Telemetry {
    latency: VecDeque<f64>,
    bins: [usize; BUCKETS],
    signals: VecDeque<[f32; 3]>,
}

impl Default for Telemetry {
    fn default() -> Self {
        Self {
            latency: VecDeque::with_capacity(LATENCY_WINDOW),
            bins: [0; BUCKETS],
            signals: VecDeque::with_capacity(SIGNAL_WINDOW),
        }
    }
}

fn bucket(us: f64) -> usize {
    ((us / BUCKET_US) as usize).min(BUCKETS - 1)
}

impl Telemetry {
    /// Include delayed force events, keeping actual durations even in the overflow bin.
    pub fn record_us(&mut self, us: f64) {
        if !us.is_finite() || us < 0.0 {
            return;
        }
        if self.latency.len() == LATENCY_WINDOW {
            if let Some(old) = self.latency.pop_front() {
                self.bins[bucket(old)] -= 1;
            }
        }
        self.bins[bucket(us)] += 1;
        self.latency.push_back(us);
    }

    pub fn record_signal(&mut self, width: f32, force: f32, speed: f32) {
        let signal = [width, force, speed];
        if signal.iter().all(|v| v.is_finite()) {
            if self.signals.len() == SIGNAL_WINDOW {
                self.signals.pop_front();
            }
            self.signals.push_back(signal);
        }
    }

    #[must_use]
    pub fn mean_us(&self) -> f64 {
        self.latency.iter().sum::<f64>() / self.latency.len().max(1) as f64
    }

    /// Nearest-rank p50, p99 and maximum, computed only when the HUD is visible.
    #[must_use]
    pub fn percentiles(&self) -> [f64; 3] {
        let mut scratch = [0.0; LATENCY_WINDOW];
        let sorted = &mut scratch[..self.latency.len()];
        if sorted.is_empty() {
            return [0.0; 3];
        }
        let (first, last) = self.latency.as_slices();
        sorted[..first.len()].copy_from_slice(first);
        sorted[first.len()..].copy_from_slice(last);
        sorted.sort_unstable_by(f64::total_cmp);
        [50, 99, 100].map(|p| sorted[(p * sorted.len()).div_ceil(100) - 1])
    }

    pub fn ui(&self, ui: &mut Ui) {
        let [p50, p99, max] = self.percentiles();
        ui.strong(format!(
            "Latency  ·  µs/sample  ·  n = {}",
            self.latency.len()
        ));
        ui.monospace(format!(
            "p50  {p50:7.2}   p99  {p99:7.2}\nmean {:7.2}   max  {max:7.2}",
            self.mean_us()
        ));
        self.histogram(ui);

        let Some(last) = self.signals.back() else {
            return;
        };
        let colors = [Color32::LIGHT_BLUE, Color32::LIGHT_GREEN, Color32::GOLD];
        let (plot, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
        ui.painter()
            .rect_filled(plot, 3.0, ui.visuals().extreme_bg_color);
        let area = plot.shrink(3.0);
        for (channel, color) in colors.into_iter().enumerate() {
            let peak = self.signals.iter().map(|s| s[channel]).fold(1.0, f32::max);
            let dx = area.width() / (self.signals.len().max(2) - 1) as f32;
            let points = self
                .signals
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    pos2(
                        area.left() + i as f32 * dx,
                        area.bottom() - (s[channel] / peak).max(0.0) * area.height(),
                    )
                })
                .collect();
            ui.painter()
                .add(Shape::line(points, Stroke::new(1.4_f32, color)));
        }
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(colors[0], format!("Width {:.2} pt", last[0]));
            ui.colored_label(colors[1], format!("Force {:.2}", last[1]));
            ui.colored_label(colors[2], format!("Speed {:.0} pt/s", last[2]));
        });
        ui.small(format!(
            "{} samples  ·  Independent scales",
            self.signals.len()
        ));
    }

    fn histogram(&self, ui: &mut Ui) {
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::hover());
        ui.painter()
            .rect_filled(rect, 3.0, ui.visuals().extreme_bg_color);
        let peak = self.bins.iter().copied().max().unwrap_or(0).max(1) as f32;
        let w = rect.width() / BUCKETS as f32;
        for (i, &count) in self.bins.iter().enumerate().filter(|(_, n)| **n > 0) {
            let x = rect.left() + i as f32 * w;
            let y = rect.bottom() - (rect.height() * count as f32 / peak).max(1.0);
            let bar = Rect::from_min_max(pos2(x, y), pos2(x + w * 0.85, rect.bottom()));
            ui.painter()
                .rect_filled(bar, 0.0, ui.visuals().selection.stroke.color);
        }
        if let Some(pos) = response.hover_pos() {
            let i = (((pos.x - rect.left()) / w) as usize).min(BUCKETS - 1);
            let lo = i as f64 * BUCKET_US;
            let range = if i == BUCKETS - 1 {
                format!("≥ {lo}")
            } else {
                format!("{lo} to < {}", lo + BUCKET_US)
            };
            response.on_hover_text(format!("{range} µs  ·  {} events", self.bins[i]));
        }
        ui.small("0–320 µs  ·  5 µs bins  ·  last includes overflow");
    }
}

#[derive(Default, Debug)]
pub struct BenchMatrix {
    worker: Option<thread::JoinHandle<Vec<PipelineBenchReport>>>,
    reports: Vec<PipelineBenchReport>,
    error: Option<String>,
}

impl BenchMatrix {
    fn start(&mut self, recordings: fn() -> Vec<StrokeRecording>) {
        self.error = None;
        match thread::Builder::new()
            .name("ink-ablation".into())
            .spawn(move || run_ablation_matrix(&recordings()))
        {
            Ok(worker) => self.worker = Some(worker),
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        if self
            .worker
            .as_ref()
            .is_some_and(thread::JoinHandle::is_finished)
        {
            if let Some(worker) = self.worker.take() {
                match worker.join() {
                    Ok(reports) => self.reports = reports,
                    Err(_) => self.error = Some("Benchmark worker stopped unexpectedly.".into()),
                }
            }
        }
        ui.heading("Pipeline ablation");
        ui.label("12 scenarios on the five T-006 synthetic recordings at 240 Hz.");
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    self.worker.is_none(),
                    egui::Button::new("Run all 12 scenarios"),
                )
                .clicked()
            {
                self.start(|| generate_synthetic_suite(DEFAULT_SYNTHETIC_SEED));
            }
            if self.worker.is_some() {
                ui.spinner();
                ui.label("Running…");
                ui.ctx().request_repaint_after(Duration::from_millis(50));
            }
        });
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.add_space(10.0);
        ui.label("µs/sample  ·  Weighted mean, average p50 and worst p99 across recordings.");
        egui::ScrollArea::both().show(ui, |ui| self.table(ui));
    }

    fn table(&self, ui: &mut Ui) {
        const HEADINGS: [&str; 12] = [
            "Scenario",
            "Mean",
            "p50",
            "p99",
            "Max",
            "Pen-up µs",
            "Raw",
            "Kept",
            "Vertices",
            "Indices",
            "Crossings",
            "Late force",
        ];
        egui::Grid::new("ablation")
            .striped(true)
            .spacing([16.0, 10.0])
            .show(ui, |ui| {
                for title in HEADINGS {
                    ui.strong(title);
                }
                ui.end_row();
                for (i, scenario) in ink_math::ablation_scenarios().iter().enumerate() {
                    ui.label(scenario.name);
                    let Some(r) = self.reports.get(i) else {
                        for _ in 1..HEADINGS.len() {
                            ui.weak("—");
                        }
                        ui.end_row();
                        continue;
                    };
                    for us in [
                        r.mean_us_per_sample,
                        r.p50_us_per_sample,
                        r.p99_us_per_sample,
                        r.max_us_per_sample,
                        r.pen_up_us,
                    ] {
                        ui.monospace(format!("{us:.2}"));
                    }
                    for count in [
                        r.raw_sample_count,
                        r.kept_point_count,
                        r.vertex_count,
                        r.index_count,
                        r.self_intersection_count,
                        r.late_force_updates as usize,
                    ] {
                        ui.monospace(count.to_string());
                    }
                    ui.end_row();
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_benchmark_lists_scenarios_without_starting_a_worker() {
        let mut bench = BenchMatrix::default();
        let ctx = egui::Context::default();
        let render = |bench: &mut BenchMatrix| {
            ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| bench.ui(ui));
            })
        };
        // First frame measures the grid. The second paints with resolved column widths.
        render(&mut bench);
        let output = render(&mut bench);
        assert!(bench.worker.is_none());
        assert_eq!(bench.reports, []);
        for scenario in ink_math::ablation_scenarios() {
            assert!(
                output.shapes.iter().any(|s| {
                    matches!(&s.shape, Shape::Text(t) if t.galley.text() == scenario.name)
                }),
                "missing {}",
                scenario.name
            );
        }
    }

    #[test]
    fn histogram_tracks_exact_five_us_edges_and_saturates_overflow() {
        let mut t = Telemetry::default();
        for us in [
            0.0,
            4.99,
            5.0,
            314.99,
            315.0,
            320.0,
            400.0,
            -1.0,
            f64::NAN,
            f64::INFINITY,
        ] {
            t.record_us(us);
        }
        assert_eq!(t.bins.len(), 64);
        assert_eq!(t.bins.iter().sum::<usize>(), 7);
        assert_eq!((t.bins[0], t.bins[1], t.bins[62], t.bins[63]), (2, 1, 1, 3));
        assert_eq!(t.percentiles(), [314.99, 400.0, 400.0]);
    }

    #[test]
    fn latency_uses_nearest_rank_and_evicts_expired_values() {
        let mut t = Telemetry::default();
        assert_eq!(t.percentiles(), [0.0; 3]);
        assert!(t.mean_us().abs() < f64::EPSILON);
        for i in (1..=100).rev() {
            t.record_us(f64::from(i));
        }
        assert_eq!(t.percentiles(), [50.0, 99.0, 100.0]);
        assert!((t.mean_us() - 50.5).abs() < f64::EPSILON);
        for _ in 0..LATENCY_WINDOW {
            t.record_us(0.5);
        }
        assert_eq!(t.percentiles(), [0.5; 3]);
        assert_eq!(t.bins[0], LATENCY_WINDOW);
        assert_eq!(t.bins.iter().sum::<usize>(), LATENCY_WINDOW);
        assert!((t.mean_us() - 0.5).abs() < f64::EPSILON);
    }

    #[test]
    fn signal_history_stays_aligned_and_bounded() {
        let mut t = Telemetry::default();
        for i in 0..=SIGNAL_WINDOW {
            t.record_signal(i as f32, 0.5, 300.0);
        }
        t.record_signal(1.0, f32::NAN, 400.0);
        assert_eq!(t.signals.len(), SIGNAL_WINDOW);
        assert_eq!(t.signals.front(), Some(&[1.0, 0.5, 300.0]));
    }

    #[test]
    fn benchmark_worker_reports_every_t006_scenario() {
        let mut bench = BenchMatrix::default();
        bench.start(|| {
            // Run every production scenario on a short prefix for fast headless CI.
            let mut recording = generate_synthetic_suite(DEFAULT_SYNTHETIC_SEED).remove(0);
            recording.events.truncate(24);
            vec![recording]
        });
        let reports = bench.worker.take().unwrap().join().unwrap();
        assert_eq!(reports.len(), 12);
        for (report, scenario) in reports.iter().zip(ink_math::ablation_scenarios()) {
            assert_eq!(report.scenario_name, scenario.name);
            assert_eq!(report.raw_sample_count, 24);
            assert!(report.vertex_count > 0);
        }
    }
}
