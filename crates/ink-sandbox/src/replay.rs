//! Shared live and replay processing, with timestamp-driven A/B transport.

use ink_math::{
    generate_synthetic_suite, load_recording_csv, load_recording_json, BrushConfigC, InkError,
    InkRibbonVertex, LiveStrokePipeline, PipelineState, RawTouchSample, RecordedEvent, StrokePoint,
    StrokeRecording, TouchPhase, DEFAULT_SYNTHETIC_SEED,
};
use std::{
    cell::{OnceCell, Ref, RefCell},
    io::Read,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::Instant,
};

use crate::{
    inspector_panel::Inspector,
    overlays::{Diagnostics, TraceCache},
    telemetry_panel::Telemetry,
};

// Replacing an engine on a settings change must also invalidate the canvas cache.
fn revision() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// An independent T-002..005 pipeline. Only the unfrozen suffix of each view is rewritten.
#[derive(Debug)]
pub struct Engine {
    pub revision: u64,
    /// Identity of this stroke, stable across updates to its preview tail.
    pub stroke_revision: u64,
    pub pipeline: Box<LiveStrokePipeline>,
    pub telemetry: Telemetry,
    pub raw: Vec<RawTouchSample>,
    pub(crate) predicted: Vec<RawTouchSample>,
    pub(crate) smoothed: Vec<StrokePoint>,
    brush: BrushConfigC,
    points: Vec<StrokePoint>,
    kept: usize,
    committed: usize,
    vertices: usize,
    chunk_verts: Vec<InkRibbonVertex>,
    chunk_indices: Vec<u32>,
    pub(crate) diagnostics: OnceCell<RefCell<TraceCache>>,
}

impl Engine {
    #[must_use]
    pub fn new(settings: &Inspector) -> Self {
        let id = revision();
        Self {
            revision: id,
            stroke_revision: id,
            pipeline: Box::new(
                LiveStrokePipeline::new(settings.options).expect("validated inspector options"),
            ),
            telemetry: Telemetry::default(),
            brush: settings.brush.to_brush_config_c(),
            raw: Vec::new(),
            predicted: Vec::new(),
            smoothed: Vec::new(),
            points: Vec::new(),
            kept: 0,
            committed: 0,
            vertices: 0,
            chunk_verts: Vec::with_capacity(8192),
            chunk_indices: Vec::with_capacity(24576),
            diagnostics: OnceCell::new(),
        }
    }

    fn reset(&mut self) {
        self.revision = revision();
        self.stroke_revision = self.revision;
        self.pipeline.cancel_stroke();
        self.raw.clear();
        self.predicted.clear();
        self.smoothed.clear();
        self.points.clear();
        self.diagnostics.take();
        self.kept = 0;
        self.committed = 0;
        self.vertices = 0;
    }

    #[must_use]
    pub fn points(&self) -> &[StrokePoint] {
        &self.points
    }

    #[must_use]
    pub fn kept_point_count(&self) -> usize {
        self.kept
    }

    #[must_use]
    pub fn vertex_count(&self) -> usize {
        self.vertices
    }

    pub(crate) fn diagnostics(&self) -> Ref<'_, Diagnostics> {
        let cache = self
            .diagnostics
            .get_or_init(|| RefCell::new(TraceCache::new(self)));
        TraceCache::read(cache, self)
    }

    #[must_use]
    pub fn self_intersections(&self) -> usize {
        self.diagnostics().self_intersections()
    }

    pub fn feed(&mut self, event: &RecordedEvent) -> Result<(), String> {
        let start = Instant::now();
        let result = self.process(event);
        self.telemetry
            .record_us(start.elapsed().as_secs_f64() * 1e6);
        result.map_err(|e| e.to_string())
    }

    fn process(&mut self, event: &RecordedEvent) -> Result<(), InkError> {
        let old_frozen = self.pipeline.rdp_fed_count();
        match event {
            RecordedEvent::EstimatedForce { update, .. } => {
                if self.pipeline.state() == PipelineState::Active {
                    self.pipeline.apply_force_update(*update)?;
                    self.refresh(old_frozen, false);
                }
            }
            RecordedEvent::Touch { sample } => {
                LiveStrokePipeline::validate_raw_sample(sample)?;
                // Predictions use a future clock. A late prediction sorted after
                // pen-up must never start a new stroke or erase the prior mesh.
                if sample.flags & ink_math::touch_flags::HOVER != 0
                    || (sample.phase == TouchPhase::Predicted as u8
                        && self.pipeline.state() != PipelineState::Active)
                {
                    return Ok(());
                }
                if sample.phase == TouchPhase::Cancelled as u8 {
                    self.reset();
                    return Ok(());
                }
                if sample.phase == TouchPhase::Began as u8
                    || self.pipeline.state() != PipelineState::Active
                {
                    self.reset();
                    self.pipeline.begin_stroke(1, 0, self.brush)?;
                }
                self.pipeline.push_sample(*sample)?;
                if sample.phase == TouchPhase::Predicted as u8 {
                    self.predicted.push(*sample);
                    return Ok(());
                }
                self.predicted.clear();
                self.raw.push(*sample);
                if sample.phase == TouchPhase::Ended as u8 {
                    self.pipeline.end_stroke()?;
                }
                self.refresh(old_frozen, true);
                if let Some(s) = self.pipeline.width_stage().clean_samples().last() {
                    self.telemetry
                        .record_signal(s.radius * 2.0, s.force, s.vx.hypot(s.vy));
                }
            }
        }
        Ok(())
    }

    pub fn finish(&mut self) -> Result<(), String> {
        if self.pipeline.state() == PipelineState::Active {
            let old_frozen = self.pipeline.rdp_fed_count();
            self.pipeline.end_stroke().map_err(|e| e.to_string())?;
            self.predicted.clear();
            self.refresh(old_frozen, true);
        }
        Ok(())
    }

    fn refresh(&mut self, old_frozen: usize, flush: bool) {
        self.revision = revision();
        self.points.truncate(self.kept);
        while let Some(p) = self.pipeline.scratch_mut().rdp_window.pop_front() {
            self.points.push(p);
        }
        self.kept = self.points.len();
        if flush {
            self.flush_chunks();
        }
        let width = self.pipeline.width_stage();
        self.smoothed.truncate(old_frozen.max(width.base_seq()));
        let offset = self.smoothed.len().saturating_sub(width.base_seq());
        self.smoothed
            .extend_from_slice(&width.stroke_points()[offset..]);

        // Open RDP window starts with the last committed anchor. Preview it once,
        // followed by the unfrozen width tail (including pending force samples).
        self.points
            .extend(self.pipeline.rdp_preview_tail().iter().skip(1));
        self.points
            .extend_from_slice(&self.smoothed[self.pipeline.rdp_fed_count()..]);
    }

    // Mirror T-006 ReplayWorkspace's *mesh* flush granularity. T-003's 48-point
    // width chunks are independent of these short, overlapping ribbon batches.
    fn flush_chunks(&mut self) {
        let ended = self.pipeline.state() == PipelineState::Ended;
        while self.committed < self.kept {
            let start = self.committed.saturating_sub(1);
            let end = (self.committed + 4).min(self.kept);
            let batch = &self.points[start..end];
            if !ended && end - self.committed < 4 {
                let arc = batch
                    .windows(2)
                    .map(|pair| {
                        (f64::from(pair[1].x) - f64::from(pair[0].x))
                            .hypot(f64::from(pair[1].y) - f64::from(pair[0].y))
                    })
                    .sum::<f64>();
                if end - self.committed < 2 || arc < 24.0 {
                    break;
                }
            }
            self.pipeline.tessellator_mut().tessellate_ribbon(
                batch,
                self.brush.rgba_packed,
                self.brush.flags,
                &mut self.chunk_verts,
                &mut self.chunk_indices,
                None,
            );
            self.vertices += self.chunk_verts.len();
            self.committed = end;
            if !ended {
                break;
            }
        }
    }
}

fn event_time(e: &RecordedEvent) -> f64 {
    match e {
        RecordedEvent::Touch { sample } => sample.timestamp_sec,
        RecordedEvent::EstimatedForce { deliver_at_s, .. } => *deliver_at_s,
    }
}

fn read_recording(file: impl Read, max_force: f32) -> Result<StrokeRecording, String> {
    const MAX_BYTES: u64 = 4 * 1024 * 1024;
    let mut text = String::new();
    file.take(MAX_BYTES + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() as u64 > MAX_BYTES {
        return Err("Recording exceeds 4 MiB".into());
    }
    parse_recording(&text, max_force)
}

fn parse_recording(text: &str, max_force: f32) -> Result<StrokeRecording, String> {
    let text = text.trim_start_matches('\u{feff}').trim();
    let recording = if text.starts_with('{') {
        load_recording_json(text)?
    } else {
        load_recording_csv(text, max_force)?
    };
    if recording.events.len() > 8192 {
        return Err("Recording exceeds 8192 events".into());
    }
    if !recording
        .events
        .iter()
        .any(|e| matches!(e, RecordedEvent::Touch { .. }))
    {
        return Err("No touch samples in recording".into());
    }
    Ok(recording)
}

/// The cursor is a prefix length, even when multiple events share one timestamp.
#[derive(Debug)]
pub struct ReplayController {
    recording: StrokeRecording,
    cursor: usize,
    target: Option<usize>,
    clock: f64,
    speed: f64,
    playing: bool,
    path: String,
    max_force: f32,
    loading: Option<mpsc::Receiver<Result<StrokeRecording, String>>>,
}

impl Default for ReplayController {
    fn default() -> Self {
        Self::new(generate_synthetic_suite(DEFAULT_SYNTHETIC_SEED).remove(3))
    }
}

impl ReplayController {
    #[must_use]
    pub fn new(mut recording: StrokeRecording) -> Self {
        // Stable order for ties within each kind, touch before reconciliation.
        recording.events.sort_by(|a, b| {
            event_time(a).total_cmp(&event_time(b)).then_with(|| {
                matches!(a, RecordedEvent::EstimatedForce { .. })
                    .cmp(&matches!(b, RecordedEvent::EstimatedForce { .. }))
            })
        });
        Self {
            recording,
            cursor: 0,
            target: None,
            clock: 0.,
            speed: 1.,
            playing: false,
            path: String::new(),
            max_force: 4.1667,
            loading: None,
        }
    }

    fn origin(&self) -> f64 {
        self.recording.events.first().map_or(0., event_time)
    }

    fn advance(&mut self, dt: f64, a: &mut Engine, b: &mut Engine) -> Result<(), String> {
        let time = self.clock + dt.max(0.) * self.speed.clamp(0.1, 2.);
        let origin = self.origin();
        let cursor = self
            .recording
            .events
            .partition_point(|e| event_time(e) - origin <= time);
        self.seek(cursor, a, b)?;
        if self.cursor < self.recording.events.len() {
            self.clock = time;
        } else {
            self.playing = false;
        }
        Ok(())
    }

    pub fn rebuild(&mut self, a: &mut Engine, b: &mut Engine) -> Result<(), String> {
        let cursor = self.target.unwrap_or(self.cursor);
        self.cursor = 0;
        self.scrub(cursor, a, b).map(|_| ())
    }

    // Rebuild a bounded prefix per UI frame on backwards seeks or large jumps.
    fn scrub(&mut self, target: usize, a: &mut Engine, b: &mut Engine) -> Result<bool, String> {
        let from = if target < self.cursor { 0 } else { self.cursor };
        let next = target.min(from + 64);
        self.seek(next, a, b)?;
        self.target = (next < target).then_some(target);
        Ok(self.target.is_none())
    }

    fn seek(&mut self, target: usize, a: &mut Engine, b: &mut Engine) -> Result<(), String> {
        let target = target.min(self.recording.events.len());
        if target < self.cursor || self.cursor == 0 {
            self.cursor = 0;
            for engine in [&mut *a, &mut *b] {
                engine.reset();
                engine.telemetry = Telemetry::default();
            }
        }
        while self.cursor < target {
            let event = &self.recording.events[self.cursor];
            a.feed(event)?;
            b.feed(event)?;
            self.cursor += 1;
        }
        self.clock = if target == 0 {
            0.
        } else {
            event_time(&self.recording.events[target - 1]) - self.origin()
        };
        if target == self.recording.events.len() {
            a.finish()?;
            b.finish()?;
        }
        Ok(())
    }
}

impl ReplayController {
    pub fn ui(&mut self, ui: &mut egui::Ui, a: &mut Engine, b: &mut Engine) -> Result<(), String> {
        self.source_ui(ui, a, b)?;
        let mut target = self.target.unwrap_or(self.cursor);
        let count = self.recording.events.len();
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(if self.playing { "Pause" } else { "Play" })
                .clicked()
            {
                if target == count {
                    target = 0;
                }
                self.playing = !self.playing;
            }
            if ui.button("−1").clicked() {
                target = target.saturating_sub(1);
                self.playing = false;
            }
            if ui.button("+1").clicked() {
                target = target.saturating_add(1).min(count);
                self.playing = false;
            }
            if ui
                .add(egui::Slider::new(&mut target, 0..=count).show_value(false))
                .changed()
            {
                self.playing = false;
            }
            ui.monospace(format!("{target}/{count} · {:.3}s", self.clock));
            for speed in [0.25, 1.] {
                if ui.small_button(format!("{speed}×")).clicked() {
                    self.speed = speed;
                }
            }
            ui.add(
                egui::Slider::new(&mut self.speed, 0.1..=2.)
                    .suffix("×")
                    .fixed_decimals(2),
            );
        });
        if (target != self.cursor || self.target.is_some()) && !self.scrub(target, a, b)? {
            ui.ctx().request_repaint();
            return Ok(());
        }
        if self.playing {
            self.advance(ui.input(|i| f64::from(i.stable_dt)), a, b)?;
            ui.ctx().request_repaint();
        }
        Ok(())
    }

    fn source_ui(
        &mut self,
        ui: &mut egui::Ui,
        a: &mut Engine,
        b: &mut Engine,
    ) -> Result<(), String> {
        let mut selected = None;
        let mut path = ui.input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone()));
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("replay_source")
                .selected_text(&self.recording.name)
                .show_ui(ui, |ui| {
                    for fixture in generate_synthetic_suite(DEFAULT_SYNTHETIC_SEED) {
                        if ui
                            .selectable_label(self.recording.name == fixture.name, &fixture.name)
                            .clicked()
                        {
                            selected = Some(fixture);
                        }
                    }
                });
            ui.small(format!("{:.0} Hz", self.recording.sample_rate_hz));
            ui.add(
                egui::TextEdit::singleline(&mut self.path)
                    .hint_text("Drop CSV/JSON or enter path")
                    .desired_width(185.),
            );
            ui.add(
                egui::DragValue::new(&mut self.max_force)
                    .prefix("CSV max ")
                    .range(0.001..=100.)
                    .speed(0.01),
            );
            if ui.button("Load").clicked() {
                path = Some(self.path.trim().trim_matches('"').into());
            }
            if self.loading.is_some() {
                ui.spinner();
            }
        });
        if let Some(path) = path {
            self.path = path.display().to_string();
            let (tx, rx) = mpsc::channel();
            let scale = self.max_force;
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let result = std::fs::File::open(path)
                    .map_err(|e| e.to_string())
                    .and_then(|file| read_recording(file, scale));
                let _ = tx.send(result);
                ctx.request_repaint();
            });
            self.loading = Some(rx);
        }
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok(result) => {
                    self.loading = None;
                    selected = Some(result?);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.loading = None;
                    return Err("Recording loader stopped".into());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(recording) = selected {
            *self = Self {
                max_force: self.max_force,
                path: std::mem::take(&mut self.path),
                speed: self.speed,
                ..Self::new(recording)
            };
            self.seek(0, a, b)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ink_math::{replay_recording, AblationScenario};

    #[test]
    fn import_limits_do_not_replace_playback() {
        assert!(parse_recording(&"1,0.0,0.1,0,0\n".repeat(8193), 1.0).is_err());
        let large = vec![b' '; 4 * 1024 * 1024 + 1];
        assert!(read_recording(&large[..], 1.0).unwrap_err().contains("MiB"));
    }

    #[test]
    fn all_t006_fixtures_match_after_chunked_scrub() {
        let config = Inspector::default();
        let mut a = Engine::new(&config);
        let mut b = Engine::new(&config);
        for recording in generate_synthetic_suite(DEFAULT_SYNTHETIC_SEED) {
            let reference = replay_recording(
                &recording,
                &AblationScenario {
                    name: "sandbox",
                    options: config.options,
                    brush: config.brush.to_brush_config_c(),
                    zoom_override: None,
                },
            );
            let mut replay = ReplayController::new(recording);
            let end = replay.recording.events.len();
            let revision = a.revision;
            while !replay.scrub(end, &mut a, &mut b).unwrap() {
                assert!(replay.cursor < end);
            }
            assert!(a.revision > revision);
            assert_eq!(a.points(), reference.kept_points);
            assert_eq!(a.vertex_count(), reference.report.vertex_count);
            assert_eq!(b.smoothed.len(), b.pipeline.rdp_fed_count());
            let complete = a.revision;
            replay.seek(end, &mut a, &mut b).unwrap();
            assert_eq!(a.revision, complete);
        }
    }

    #[test]
    fn equal_timestamps_order_touch_before_update_without_losing_predictions() {
        let mut recording = delayed();
        let touch = |phase: TouchPhase, x| RecordedEvent::Touch {
            sample: RawTouchSample {
                phase: phase as u8,
                zoom_scale: 1.,
                x,
                ..RawTouchSample::default()
            },
        };
        recording.events = vec![
            RecordedEvent::EstimatedForce {
                deliver_at_s: 0.,
                update: ink_math::ForceUpdate::default(),
            },
            touch(TouchPhase::Began, 1.),
            touch(TouchPhase::Moved, 5.),
            touch(TouchPhase::Predicted, 9.),
        ];
        let mut replay = ReplayController::new(recording);
        let mut a = Engine::new(&Inspector::default());
        let mut b = Engine::new(&Inspector::engine_b());
        replay.seek(3, &mut a, &mut b).unwrap();
        assert_eq!(a.predicted.len(), 1);
        assert_eq!(a.raw.len(), 2);
        assert_eq!(a.raw[0].x.to_bits(), 1_f32.to_bits());
        assert_eq!(a.raw[1].x.to_bits(), 5_f32.to_bits());
        a.feed(&touch(TouchPhase::Ended, 6.)).unwrap();
        assert_eq!(a.predicted.len(), 0);
        a.feed(&touch(TouchPhase::Predicted, 10.)).unwrap();
        assert_eq!(a.pipeline.state(), PipelineState::Ended);
        assert_eq!(a.raw.len(), 3);
        a.feed(&touch(TouchPhase::Began, 20.)).unwrap();
        assert_eq!(a.raw.len(), 1);
    }

    #[test]
    fn width_history_stays_aligned_when_duplicate_timestamps_force_compaction() {
        let mut engine = Engine::new(&Inspector::engine_b());
        for x in 0..1030 {
            engine
                .feed(&RecordedEvent::Touch {
                    sample: RawTouchSample {
                        x: x as f32 * 4.,
                        zoom_scale: 1.,
                        phase: TouchPhase::Moved as u8,
                        ..RawTouchSample::default()
                    },
                })
                .unwrap();
        }
        engine.finish().unwrap();
        assert_eq!(
            engine.smoothed.len(),
            engine.pipeline.width_stage().total_points()
        );
    }

    #[test]
    fn engine_keeps_preallocated_pipeline_off_the_ui_stack() {
        assert!(std::mem::size_of::<Engine>() < 32 * 1024);
    }

    fn delayed() -> StrokeRecording {
        load_recording_json(include_str!(
            "../../ink-math/fixtures/delayed_force_jitter_240hz.json"
        ))
        .unwrap()
    }

    #[test]
    fn replay_controller_exact_event_ordering() {
        let config = Inspector::default();
        let mut recording = delayed();
        let reference = replay_recording(
            &recording,
            &AblationScenario {
                name: "sandbox",
                options: config.options,
                brush: config.brush.to_brush_config_c(),
                zoom_override: None,
            },
        );
        let mut a = Engine::new(&config);
        let mut b = Engine::new(&config);
        // Force updates can arrive in a separate block of the file.
        recording
            .events
            .sort_by_key(|event| matches!(event, RecordedEvent::Touch { .. }));
        let mut replay = ReplayController::new(recording);
        while replay.cursor < replay.recording.events.len() {
            replay.advance(1.0 / 60.0, &mut a, &mut b).unwrap();
        }
        for engine in [&a, &b] {
            assert_eq!(engine.kept_point_count(), reference.report.kept_point_count);
            assert_eq!(engine.points(), reference.kept_points);
            assert_eq!(engine.vertex_count(), reference.report.vertex_count);
            assert_eq!(
                engine.pipeline.width_stage().metrics().resolved_updates,
                reference.reconciled_force_updates
            );
            assert!(reference.reconciled_force_updates > 0);
        }
    }

    #[test]
    fn ab_compare_runs_two_independent_pipelines() {
        let mut a = Engine::new(&Inspector::default());
        let mut b = Engine::new(&Inspector::engine_b());
        let mut replay = ReplayController::new(delayed());
        replay.advance(60.0, &mut a, &mut b).unwrap();
        assert_eq!(a.raw, b.raw);
        assert_ne!(a.kept_point_count(), b.kept_point_count());
        assert!(a.telemetry.mean_us() > 0.0 && b.telemetry.mean_us() > 0.0);
        let mean_b = b.telemetry.mean_us();
        a.telemetry.record_us(1e6);
        assert_eq!(mean_b.to_bits(), b.telemetry.mean_us().to_bits());
        assert_ne!(
            a.telemetry.mean_us().to_bits(),
            b.telemetry.mean_us().to_bits()
        );
    }

    #[test]
    fn scrub_rebuilds_exact_prefix_and_step_visits_one_event() {
        let mut a = Engine::new(&Inspector::default());
        let mut b = Engine::new(&Inspector::engine_b());
        let mut replay = ReplayController::new(delayed());
        replay.speed = 0.25;
        replay.advance(0.5, &mut a, &mut b).unwrap();
        assert_eq!(
            replay.cursor,
            replay
                .recording
                .events
                .iter()
                .take_while(|e| event_time(e) <= 0.125)
                .count()
        );
        let prefix = a.points().to_vec();
        let cursor = replay.cursor;
        let stroke = a.stroke_revision;
        replay.advance(10.0, &mut a, &mut b).unwrap();
        assert_eq!(a.stroke_revision, stroke);
        replay.seek(cursor - 1, &mut a, &mut b).unwrap();
        assert_ne!(a.stroke_revision, stroke);
        replay.seek(cursor, &mut a, &mut b).unwrap();
        assert_eq!(a.points(), prefix);
        replay.seek(0, &mut a, &mut b).unwrap();
        assert!(a.raw.is_empty() && b.points().is_empty());
    }

    #[test]
    fn csv_time_is_relative_to_device_clock() {
        let csv =
            "phase,timestamp,force,location_x,location_y\n0,1279.5,0.5,2,4\n2,1279.504167,0.5,7,8";
        let mut replay = ReplayController::new(parse_recording(csv, 1.0).unwrap());
        let mut a = Engine::new(&Inspector::default());
        let mut b = Engine::new(&Inspector::engine_b());
        replay.advance(0.004, &mut a, &mut b).unwrap();
        assert_eq!(a.raw.len(), 1);
        replay.advance(0.001, &mut a, &mut b).unwrap();
        assert_eq!(b.raw.len(), 2);
        assert!(parse_recording("wrong", 1.0).is_err());
    }
}
