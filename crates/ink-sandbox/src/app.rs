//! `InkForge` desktop laboratory.

use egui::{Color32, Context, Mesh, Rect, RichText, Stroke, Ui};
use ink_brushes::{
    BrushEngine, BrushKind, HoldStillDetector, PolylineInkScene, RecognizedShape, ScribbleDetector,
    ScribbleMetrics,
};
use ink_eraser::{EraserConfig, EraserMode, LassoGeometryMode, LassoSelectionConfig};
use ink_math::{
    RawTouchSample, RecordedEvent, StrokeRecording, TouchPhase, RECORDING_FORMAT_VERSION,
};
use std::{
    io::Write,
    sync::Arc,
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crate::{
    canvas_widget::{brush_mesh, draw_mesh, render, CanvasCamera, Pointer, Scene},
    inspector_panel::{brush_selector, Inspector},
    overlays::DebugOverlayFlags,
    replay::{Engine, ReplayController},
    telemetry_panel::BenchMatrix,
};

const MINT: Color32 = Color32::from_rgb(92, 222, 195);
const INK: Color32 = Color32::from_rgb(27, 42, 57);
const PAPER: Color32 = Color32::from_rgb(249, 250, 247);
const FRAME: Duration = Duration::from_nanos(1_000_000_000 / 120);

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum SandboxTab {
    #[default]
    LiveDraw,
    Replay240Hz,
    AbCompare,
    ToolsLab,
    BenchMatrix,
}
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
enum Tool {
    #[default]
    Ink,
    Eraser,
    Lasso,
}

fn recording(samples: &[RawTouchSample]) -> StrokeRecording {
    let elapsed = samples.last().map_or(0., |s| s.timestamp_sec)
        - samples.first().map_or(0., |s| s.timestamp_sec);
    StrokeRecording {
        format_version: RECORDING_FORMAT_VERSION,
        name: "Live stroke".into(),
        sample_rate_hz: if elapsed > 0. {
            samples.len().saturating_sub(1) as f64 / elapsed
        } else {
            240.
        },
        device_label: "InkForge Sandbox / egui".into(),
        events: samples
            .iter()
            .map(|&sample| RecordedEvent::Touch { sample })
            .collect(),
    }
}

fn export(samples: &[RawTouchSample]) -> std::io::Result<String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let path = std::env::current_dir()?.join(format!("inkforge-{stamp}.json"));
    let data = ink_math::save_recording_json(&recording(samples));
    std::fs::File::create_new(&path)?.write_all(data.as_bytes())?;
    Ok(format!("Saved {}", path.display()))
}

#[derive(Default)]
struct FrozenPrefix {
    stroke: u64,
    start: usize,
    vertices: usize,
    indices: usize,
}

struct Lane {
    settings: Inspector,
    engine: Engine,
    revision: Option<u64>,
    mesh: Mesh,
    frozen: FrozenPrefix,
    tessellator: ink_math::RibbonTessellator,
    vertices: Vec<ink_contracts::InkRibbonVertex>,
    indices: Vec<u32>,
}

impl Lane {
    fn new(settings: Inspector) -> Self {
        Self {
            engine: Engine::new(&settings),
            frozen: FrozenPrefix::default(),
            tessellator: ink_math::RibbonTessellator::new(
                settings.options.centerline,
                settings.options.outline,
            ),
            vertices: Vec::new(),
            indices: Vec::new(),
            settings,
            revision: None,
            mesh: Mesh::default(),
        }
    }
    fn refresh(
        &mut self,
        brush: &mut BrushEngine,
        shape: Option<&RecognizedShape>,
    ) -> Result<(), String> {
        if self.revision == Some(self.engine.revision) {
            return Ok(());
        }
        let points = shape.map_or_else(|| self.engine.points(), |s| &s.snapped_points);
        let desc = &self.settings.brush;
        let whole = shape.is_some()
            || desc.horizontal_lock
            || desc.straight_line_snap
            || desc.kind == BrushKind::LaserPointer
            || (desc.kind == BrushKind::MaskingTape && desc.tape_mode != 0);
        if whole || self.frozen.stroke != self.engine.stroke_revision {
            self.frozen = FrozenPrefix {
                stroke: self.engine.stroke_revision,
                ..Default::default()
            };
        }
        self.mesh.vertices.truncate(self.frozen.vertices);
        self.mesh.indices.truncate(self.frozen.indices);
        // Use each pipeline's baked widths and outline options for ordinary vector pens.
        // Patterned pens, stamp and tape geometry use T-007 / T-008 renderers.
        let plain = matches!(
            desc.kind,
            BrushKind::Fountain
                | BrushKind::Flow
                | BrushKind::ItalicCalligraphy
                | BrushKind::Ballpoint
        ) && desc.underline_pattern == ink_brushes::UnderlinePattern::Single
            && !whole;
        let mut start = self.frozen.start;
        let chunk = ink_eraser::STROKE_CHUNK_SIZE;
        while start < points.len() {
            let end = if whole {
                points.len()
            } else {
                (start + chunk).min(points.len())
            };
            let batch = &points[start..end];
            if plain && batch.len() > 1 {
                let config = desc.to_brush_config_c();
                self.tessellator.tessellate_ribbon(
                    batch,
                    config.rgba_packed,
                    config.flags,
                    &mut self.vertices,
                    &mut self.indices,
                    None,
                );
                let color =
                    crate::canvas_widget::unpack(config.rgba_packed).gamma_multiply(config.opacity);
                crate::canvas_widget::append_ribbon_mesh_to_egui(
                    &self.vertices,
                    &self.indices,
                    &CanvasCamera::default(),
                    Rect::ZERO,
                    Some(color),
                    &mut self.mesh,
                );
            } else {
                self.mesh.append(render(brush, desc, batch, 1)?);
            }
            // The last anchor is shared by adjacent chunks. The uncommitted suffix
            // can be replaced by force reconciliation up to the next refresh.
            if !whole && batch.len() == chunk && end <= self.engine.kept_point_count() {
                self.frozen.start = end - 1;
                self.frozen.vertices = self.mesh.vertices.len();
                self.frozen.indices = self.mesh.indices.len();
            }
            if end == points.len() {
                break;
            }
            start = end - 1;
        }
        self.revision = Some(self.engine.revision);
        Ok(())
    }
}

struct LabTools {
    tool: Tool,
    eraser: EraserConfig,
    lasso: LassoSelectionConfig,
    path: Vec<[f32; 2]>,
    hold: HoldStillDetector,
    snap: bool,
    shape: Option<RecognizedShape>,
    anchor: Option<(u64, u8)>,
    scribble: bool,
    metrics: ScribbleMetrics,
    ink: PolylineInkScene,
}
impl Default for LabTools {
    fn default() -> Self {
        Self {
            tool: Tool::Ink,
            eraser: EraserConfig {
                pressure_sensitive: false,
                ..Default::default()
            },
            lasso: LassoSelectionConfig {
                filter: ink_eraser::LassoFilterMask::all(),
                ..Default::default()
            },
            path: Vec::new(),
            hold: HoldStillDetector::new(ink_brushes::HoldDetectorConfig::default()),
            snap: true,
            shape: None,
            anchor: None,
            scribble: false,
            metrics: ScribbleMetrics::default(),
            ink: PolylineInkScene::new(),
        }
    }
}

pub struct SandboxApp {
    tab: SandboxTab,
    compare_replay: bool,
    a: Lane,
    b: Lane,
    inspect_b: bool,
    brush: BrushEngine,
    scene: Scene,
    edit: Option<JoinHandle<Scene>>,
    replay: ReplayController,
    bench: BenchMatrix,
    camera: CanvasCamera,
    pointer: Pointer,
    flags: DebugOverlayFlags,
    tools: LabTools,
    last: Vec<RawTouchSample>,
    saving: Option<JoinHandle<std::io::Result<String>>>,
    status: String,
    started: Instant,
    drawing: bool,
    fps: f32,
    frame_count: u32,
    frame_window: Instant,
}

impl SandboxApp {
    pub fn new(ctx: &Context) -> Self {
        let mut theme = egui::Visuals::dark();
        theme.panel_fill = Color32::from_rgb(23, 31, 42);
        theme.extreme_bg_color = Color32::from_rgb(13, 20, 30);
        theme.widgets.inactive.bg_fill = INK;
        theme.widgets.inactive.weak_bg_fill = Color32::from_rgb(37, 51, 68);
        theme.selection.bg_fill = Color32::from_rgb(22, 103, 103);
        theme.selection.stroke = Stroke::new(1_f32, MINT);
        ctx.set_visuals(theme);
        Self {
            tab: SandboxTab::default(),
            compare_replay: false,
            a: Lane::new(Inspector::default()),
            b: Lane::new(Inspector::engine_b()),
            inspect_b: false,
            brush: BrushEngine::new(),
            scene: Scene::default(),
            edit: None,
            replay: ReplayController::default(),
            bench: BenchMatrix::default(),
            camera: CanvasCamera::default(),
            pointer: Pointer::default(),
            flags: DebugOverlayFlags::default(),
            tools: LabTools::default(),
            last: Vec::new(),
            saving: None,
            status: String::new(),
            started: Instant::now(),
            drawing: false,
            fps: 0.,
            frame_count: 0,
            frame_window: Instant::now(),
        }
    }
    fn is_replay(&self) -> bool {
        self.tab == SandboxTab::Replay240Hz
            || (self.tab == SandboxTab::AbCompare && self.compare_replay)
    }
    fn is_page(&self) -> bool {
        matches!(self.tab, SandboxTab::LiveDraw | SandboxTab::ToolsLab)
    }

    fn rebuild(&mut self) -> Result<(), String> {
        self.a = Lane::new(self.a.settings.clone());
        self.b = Lane::new(self.b.settings.clone());
        self.drawing = false;
        self.pointer.cancel(&mut Vec::new());
        self.tools.path.clear();
        self.tools.anchor = None;
        self.tools.shape = None;
        if self.is_replay() {
            self.replay.rebuild(&mut self.a.engine, &mut self.b.engine)
        } else {
            for &sample in &self.last {
                let event = RecordedEvent::Touch { sample };
                self.a.engine.feed(&event)?;
                self.b.engine.feed(&event)?;
            }
            Ok(())
        }
    }

    fn poll(&mut self) {
        if self.edit.as_ref().is_some_and(JoinHandle::is_finished) {
            if let Some(job) = self.edit.take() {
                match job.join() {
                    Ok(scene) => self.scene = scene,
                    Err(_) => self.status = "Geometry edit failed. Page preserved.".into(),
                }
            }
        }
        if self.saving.as_ref().is_some_and(JoinHandle::is_finished) {
            if let Some(job) = self.saving.take() {
                self.status = match job.join() {
                    Ok(Ok(message)) => message,
                    Ok(Err(e)) => format!("Export failed: {e}"),
                    Err(_) => "Export failed".into(),
                };
            }
        }
    }

    fn toolbar(&mut self, ui: &mut Ui) -> bool {
        let old = (self.tab, self.compare_replay);
        ui.spacing_mut().interact_size.y = 30.;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("INKFORGE").strong().size(17.).color(MINT));
            ui.separator();
            for (tab, label) in [
                (SandboxTab::LiveDraw, "Live draw"),
                (SandboxTab::Replay240Hz, "Replay 240 Hz"),
                (SandboxTab::AbCompare, "A/B compare"),
                (SandboxTab::ToolsLab, "Tools lab"),
                (SandboxTab::BenchMatrix, "Bench"),
            ] {
                ui.selectable_value(&mut self.tab, tab, label);
            }
            if self.tab == SandboxTab::AbCompare {
                ui.separator();
                ui.selectable_value(&mut self.compare_replay, false, "Live");
                ui.selectable_value(&mut self.compare_replay, true, "Replay");
            }
        });
        let mut reset = old != (self.tab, self.compare_replay);
        if self.tab == SandboxTab::BenchMatrix {
            return reset;
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if self.is_page() {
                ui.selectable_value(&mut self.tools.tool, Tool::Ink, "Pen");
                ui.selectable_value(&mut self.tools.tool, Tool::Eraser, "Eraser");
                ui.selectable_value(&mut self.tools.tool, Tool::Lasso, "Lasso");
                ui.separator();
            }
            let selected = if self.tab == SandboxTab::AbCompare && self.inspect_b {
                &mut self.b
            } else {
                &mut self.a
            };
            if brush_selector(ui, &mut selected.settings) {
                self.tools.tool = Tool::Ink;
                reset = true;
            }
            ui.separator();
            if ui
                .button(format!("{:.0}%  Reset", self.camera.zoom * 100.))
                .clicked()
            {
                self.camera = CanvasCamera::default();
            }
            if self.is_page() {
                ui.add_enabled_ui(self.edit.is_none(), |ui| {
                    if ui.button("Clear").clicked() {
                        self.scene = Scene::default();
                        self.last.clear();
                        self.brush.reset();
                        reset = true;
                    }
                    if self
                        .scene
                        .marks
                        .iter()
                        .any(|m| m.desc.kind == BrushKind::MaskingTape)
                    {
                        for (label, reveal) in [("All hidden", false), ("All display", true)] {
                            if ui.button(label).clicked() {
                                for mark in self
                                    .scene
                                    .marks
                                    .iter_mut()
                                    .filter(|m| m.desc.kind == BrushKind::MaskingTape)
                                {
                                    Arc::make_mut(mark).revealed = reveal;
                                }
                            }
                        }
                    }
                });
            }
            if !self.is_replay()
                && ui
                    .add_enabled(
                        !self.last.is_empty() && self.saving.is_none(),
                        egui::Button::new("Export stroke"),
                    )
                    .on_hover_text("Save last live stroke as a new T-006 JSON file")
                    .clicked()
            {
                let samples = self.last.clone();
                self.saving = Some(std::thread::spawn(move || export(&samples)));
            }
        });
        reset
    }

    fn tools_ui(&mut self, ui: &mut Ui) {
        let t = &mut self.tools;
        match t.tool {
            Tool::Ink => {
                ui.checkbox(&mut t.snap, "Hold to snap  ·  450 ms");
                ui.checkbox(&mut t.scribble, "Scribble to erase");
            }
            Tool::Eraser => {
                ui.horizontal(|ui| {
                    for (mode, label) in [
                        (EraserMode::Stroke, "Stroke"),
                        (EraserMode::Precision, "Precision"),
                        (EraserMode::Lasso, "Lasso"),
                    ] {
                        ui.selectable_value(&mut t.eraser.mode, mode, label);
                    }
                });
                ui.add(egui::Slider::new(&mut t.eraser.radius_pt, 4.0..=120.).text("Radius"));
                ui.checkbox(
                    &mut t.eraser.filter.erase_highlighter_only,
                    "Highlighter only",
                );
                ui.checkbox(
                    &mut t.eraser.filter.erase_masking_tapes,
                    "Erase masking tapes",
                );
                ui.checkbox(&mut t.eraser.auto_deselect_after_use, "Return to pen");
            }
            Tool::Lasso => {
                ui.horizontal(|ui| {
                    ui.selectable_value(
                        &mut t.lasso.geometry,
                        LassoGeometryMode::Freehand,
                        "Freehand",
                    );
                    ui.selectable_value(&mut t.lasso.geometry, LassoGeometryMode::Boxed, "Boxed");
                });
                let mask = &mut t.lasso.filter;
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut mask.handwriting, "Writing");
                    ui.checkbox(&mut mask.highlighter, "Highlights");
                    ui.checkbox(&mut mask.images, "Images");
                    ui.checkbox(&mut mask.text_boxes, "Text");
                    ui.checkbox(&mut mask.masking_tapes, "Tape");
                });
                ui.add_enabled_ui(
                    !self.scene.selection.is_empty() && self.edit.is_none(),
                    |ui| {
                        ui.horizontal(|ui| {
                            for (label, angle, scale) in [
                                ("−15°", -15_f32, 1.),
                                ("+15°", 15., 1.),
                                ("−10%", 0., 0.9),
                                ("+10%", 0., 1.1),
                            ] {
                                if ui.button(label).clicked() {
                                    self.scene.transform(angle.to_radians(), scale);
                                }
                            }
                        });
                    },
                );
            }
        }
        let shape = t
            .shape
            .as_ref()
            .map_or_else(|| "Freehand".to_owned(), |s| format!("{:?}", s.kind));
        ui.small(format!(
            "{shape}   ·   {} turns   ·   {:.0}% hit",
            t.metrics.turns,
            t.metrics.ink_hit_ratio * 100.
        ));
    }

    fn inspector(&mut self, ui: &mut Ui) -> bool {
        ui.spacing_mut().item_spacing.y = 7.;
        if self.is_page() {
            ui.strong("Tools");
            self.tools_ui(ui);
            ui.separator();
        }
        if self.tab == SandboxTab::AbCompare {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.inspect_b, false, "Engine A");
                ui.selectable_value(&mut self.inspect_b, true, "Engine B");
            });
        }
        let lane = if self.tab == SandboxTab::AbCompare && self.inspect_b {
            &mut self.b
        } else {
            &mut self.a
        };
        let changed = ui.push_id("inspector", |ui| lane.settings.ui(ui)).inner;
        ui.separator();
        egui::CollapsingHeader::new("Debug layers")
            .default_open(true)
            .show(ui, |ui| self.flags.ui(ui));
        ui.separator();
        lane.engine.telemetry.ui(ui);
        changed
    }

    fn begin(&mut self, pos: [f32; 2]) {
        self.status.clear();
        self.tools.path.clear();
        self.tools.hold.reset();
        self.tools.shape = None;
        self.tools.metrics = ScribbleMetrics::default();
        if self.is_page() && self.tools.tool == Tool::Ink {
            self.tools.anchor = self.scene.marks.iter().rev().find_map(|mark| {
                mark.shape
                    .as_ref()?
                    .anchors
                    .iter()
                    .find(|a| egui::Pos2::from(a.pos).distance(pos.into()) * self.camera.zoom < 9.)
                    .map(|a| (mark.id, a.id))
            });
            if self.tools.anchor.is_some() {
                return;
            }
            self.tools.ink.clear();
            for mark in &self.scene.marks {
                self.tools
                    .ink
                    .add_stroke_for_brush(mark.id, &mark.desc, &mark.points);
            }
        }
        self.drawing = true;
    }

    fn finish_edit(&mut self) {
        let mut scene = self.scene.clone();
        let t = &mut self.tools;
        let erase = t.tool == Tool::Eraser;
        let (eraser, lasso, path) = (t.eraser, t.lasso, std::mem::take(&mut t.path));
        self.edit = Some(std::thread::spawn(move || {
            if erase {
                scene.erase(eraser, &path);
            } else {
                scene.select(lasso, &path);
            }
            scene
        }));
        if erase && eraser.auto_deselect_after_use {
            t.tool = Tool::Ink;
        }
    }

    fn diagnose(&mut self, finish: bool) -> bool {
        let desc = &self.a.settings.brush;
        if !self.is_page() || !ScribbleDetector::is_brush_eligible(desc) {
            return false;
        }
        let decision = ScribbleDetector::with_defaults().evaluate_for_brush(
            &self.a.engine.smoothed,
            desc,
            &self.tools.ink,
        );
        self.tools.metrics = decision.metrics;
        if finish && self.tools.scribble && decision.is_scribble {
            self.scene.remove(&decision.target_stroke_ids);
            self.status = format!(
                "Scribble erased {} strokes",
                decision.target_stroke_ids.len()
            );
            true
        } else {
            false
        }
    }

    fn commit_ink(&mut self) -> Result<(), String> {
        self.last.clone_from(&self.a.engine.raw);
        if !self.is_page()
            || self.a.settings.brush.kind == BrushKind::LaserPointer
            || self.diagnose(true)
        {
            return Ok(());
        }
        self.a.refresh(&mut self.brush, self.tools.shape.as_ref())?;
        let points = self
            .tools
            .shape
            .as_ref()
            .map_or_else(|| self.a.engine.points(), |s| &s.snapped_points);
        self.scene.add(
            std::mem::take(&mut self.a.mesh),
            self.a.settings.brush.clone(),
            points,
            self.tools.shape.clone(),
        );
        self.a.frozen = FrozenPrefix::default();
        self.a.revision = None;
        Ok(())
    }

    fn sample(&mut self, sample: RawTouchSample) -> Result<(), String> {
        let pos = [sample.x, sample.y];
        let end = sample.phase == TouchPhase::Ended as u8;
        if self.edit.is_some() {
            return Ok(());
        }
        if sample.phase == TouchPhase::Cancelled as u8 {
            let event = RecordedEvent::Touch { sample };
            self.a.engine.feed(&event)?;
            self.b.engine.feed(&event)?;
            self.tools.shape = None;
            self.brush.reset();
            self.tools.path.clear();
            self.tools.anchor = None;
            self.drawing = false;
            return Ok(());
        }
        if sample.phase == TouchPhase::Began as u8 {
            self.begin(pos);
        }
        if let Some((id, anchor)) = self.tools.anchor {
            if end {
                self.tools.anchor = None;
            }
            return self.scene.drag_anchor(id, anchor, pos, &mut self.brush);
        }
        if !self.drawing {
            return Ok(());
        }
        if self.is_page() && self.tools.tool != Tool::Ink {
            self.tools.path.push(pos);
            if end {
                self.drawing = false;
                self.finish_edit();
            }
            return Ok(());
        }
        let event = RecordedEvent::Touch { sample };
        self.a.engine.feed(&event)?;
        if self.tab == SandboxTab::AbCompare {
            self.b.engine.feed(&event)?;
        }
        if self.is_page() && self.a.settings.brush.kind == BrushKind::LaserPointer {
            self.brush
                .push_laser_sample(sample.x, sample.y, self.started.elapsed().as_secs_f64());
        }
        if end {
            self.drawing = false;
            self.commit_ink()?;
        }
        Ok(())
    }

    fn hold_tick(&mut self) {
        if !self.tools.snap
            || self.tools.shape.is_some()
            || !self.is_page()
            || self.tools.tool != Tool::Ink
            || !self.drawing
        {
            return;
        }
        let points = &self.a.engine.smoothed;
        let Some(p) = points.last() else {
            return;
        };
        let length: f64 = points
            .windows(2)
            .map(|pair| f64::from((pair[1].x - pair[0].x).hypot(pair[1].y - pair[0].y)))
            .sum();
        let pos = [p.x, p.y].map(|c| f64::from(c * self.camera.zoom));
        if self
            .tools
            .hold
            .update(pos, 0., self.started.elapsed().as_secs_f64(), length)
        {
            self.tools.shape = ink_brushes::recognize_shape(
                points,
                ink_brushes::ShapeRecognizerOptions::default(),
            );
            self.a.revision = None;
        }
    }

    fn input(&mut self, ui: &mut Ui, rects: &[Rect]) -> Result<(), String> {
        let mut samples = Vec::new();
        let blocked = ui.ctx().memory(egui::Memory::any_popup_open);
        ui.input(|i| {
            self.pointer.collect(
                &i.events,
                if blocked { &[] } else { rects },
                i.key_down(egui::Key::Space),
                &mut self.camera,
                &mut samples,
            );
        });
        if self.is_replay() {
            return Ok(());
        }
        let changed = !samples.is_empty();
        for sample in samples {
            self.sample(sample)?;
        }
        if self.drawing && self.tools.tool == Tool::Ink && changed {
            self.diagnose(false);
        }
        self.hold_tick();
        Ok(())
    }

    fn paint_page(&self, p: &egui::Painter, rect: Rect) {
        let project = |pos| self.camera.page_to_screen(pos, rect);
        for m in &self.scene.marks {
            draw_mesh(p, rect, &self.camera, &m.mesh, m.revealed);
            if self.scene.selection.contains(&m.id) {
                let r = m.mesh.calc_bounds().expand(4.);
                p.rect_stroke(
                    Rect::from_two_pos(project(r.min.into()), project(r.max.into())),
                    3.,
                    Stroke::new(1.5_f32, Color32::from_rgb(21, 140, 161)),
                );
            }
            if let Some(shape) = &m.shape {
                for anchor in &shape.anchors {
                    p.circle(
                        project(anchor.pos),
                        4.,
                        Color32::WHITE,
                        Stroke::new(1.5_f32, INK),
                    );
                }
            }
        }
        if self.flags.show_rtree_aabbs {
            for entity in self.scene.index.iter() {
                p.rect_stroke(
                    Rect::from_two_pos(project(entity.min), project(entity.max)),
                    0.,
                    Stroke::new(1_f32, Color32::from_rgb(191, 88, 24)),
                );
            }
        }
        let t = &self.tools;
        if !t.path.is_empty() {
            let mut path: Vec<_> = t.path.iter().copied().map(project).collect();
            let stroke = Stroke::new(1.5_f32, INK);
            if t.tool == Tool::Lasso && t.lasso.geometry == LassoGeometryMode::Boxed {
                p.rect_stroke(Rect::from_points(&path), 0., stroke);
            } else if t.tool == Tool::Lasso || t.eraser.mode == EraserMode::Lasso {
                path.push(path[0]);
                p.add(egui::Shape::line(path, stroke));
            } else {
                let r = t.eraser.radius_pt * self.camera.zoom;
                p.circle_stroke(path[path.len() - 1], r, stroke);
                p.add(egui::Shape::line(
                    path,
                    Stroke::new(r * 2., Color32::from_black_alpha(48)),
                ));
            }
        }
    }

    fn paint_lane(&self, p: &egui::Painter, rect: Rect, lane: &Lane, name: &str) {
        let cam = &self.camera;
        p.rect_filled(rect, 5., PAPER);
        let spacing = 24. * cam.zoom.max(0.5);
        let origin = cam.page_to_screen([0.; 2], rect);
        let mut x = rect.min.x + (origin.x - rect.min.x).rem_euclid(spacing);
        let mut grid = Mesh::default();
        while x < rect.max.x {
            let mut y = rect.min.y + (origin.y - rect.min.y).rem_euclid(spacing);
            while y < rect.max.y {
                grid.add_colored_rect(
                    Rect::from_center_size(egui::pos2(x, y), egui::Vec2::splat(1.3)),
                    Color32::from_rgb(194, 204, 208),
                );
                y += spacing;
            }
            x += spacing;
        }
        p.add(grid);
        if self.is_page() {
            self.paint_page(p, rect);
        }
        if !self.is_page()
            || (self.drawing && self.tools.tool == Tool::Ink)
            || lane.settings.brush.kind == BrushKind::LaserPointer
        {
            draw_mesh(p, rect, cam, &lane.mesh, false);
        }
        let mut flags = self.flags;
        // The page index already contains committed strokes.
        flags.show_rtree_aabbs &= !self.is_page() || (self.drawing && self.tools.tool == Tool::Ink);
        flags.paint(p, cam, rect, &lane.engine);
        let hud = if self.flags.show_latency_hud {
            format!(
                "{name}  ·  {:.1} µs/sample",
                lane.engine.telemetry.mean_us()
            )
        } else {
            name.to_owned()
        };
        p.text(
            rect.left_top() + egui::vec2(14., 12.),
            egui::Align2::LEFT_TOP,
            hud,
            egui::FontId::monospace(12.),
            INK,
        );
    }

    fn canvas(&mut self, ui: &mut Ui) -> Result<(), String> {
        if self.is_replay() {
            self.replay.ui(ui, &mut self.a.engine, &mut self.b.engine)?;
        }
        let compare = self.tab == SandboxTab::AbCompare;
        let (area, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::drag());
        let mut rects = vec![area];
        if compare {
            rects[0].max.x = area.center().x - 4.;
            rects.push(Rect::from_min_max(
                egui::pos2(area.center().x + 4., area.min.y),
                area.max,
            ));
        }
        self.input(ui, &rects)?;
        if self.is_page() && self.a.settings.brush.kind == BrushKind::LaserPointer {
            self.a.mesh = brush_mesh(&self.brush.tick_and_render_laser(
                &self.a.settings.brush,
                self.started.elapsed().as_secs_f64(),
            ));
        } else if !self.is_page() || self.drawing {
            self.a.refresh(&mut self.brush, self.tools.shape.as_ref())?;
        }
        let label = if compare {
            "A"
        } else if self.is_replay() {
            "REPLAY"
        } else {
            "LIVE"
        };
        self.paint_lane(&ui.painter_at(rects[0]), rects[0], &self.a, label);
        if compare {
            self.b.refresh(&mut self.brush, None)?;
            self.paint_lane(&ui.painter_at(rects[1]), rects[1], &self.b, "B");
        }
        Ok(())
    }

    fn footer(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!("{:.0} FPS", self.fps))
                    .monospace()
                    .color(MINT),
            );
            if self.tab == SandboxTab::AbCompare {
                let (a, b) = (&self.a.engine, &self.b.engine);
                let delta = |a: usize, b: usize| b as i128 - a as i128;
                ui.monospace(format!(
                    "Δ B−A   kept {:+}   time {:+.1} µs   vertices {:+}   crossings {:+}",
                    delta(a.kept_point_count(), b.kept_point_count()),
                    b.telemetry.mean_us() - a.telemetry.mean_us(),
                    delta(a.vertex_count(), b.vertex_count()),
                    delta(a.self_intersections(), b.self_intersections())
                ));
            } else {
                ui.label("Wheel zoom   /   Right drag or Space pan   /   Shift + wheel pressure");
            }
            if let Some(force) = self.pointer.force {
                if ui.button(format!("Force {force:.2} ×")).clicked() {
                    self.pointer.force = None;
                }
            }
            if self.edit.is_some() {
                ui.label("Applying geometry…");
            }
            if !self.status.is_empty() {
                ui.label(&self.status);
            }
        });
    }

    fn frame(&mut self, ctx: &Context) {
        self.poll();
        self.frame_count += 1;
        let elapsed = self.frame_window.elapsed().as_secs_f32();
        if elapsed >= 0.5 {
            self.fps = self.frame_count as f32 / elapsed;
            self.frame_count = 0;
            self.frame_window = Instant::now();
        }
        let mut changed = egui::TopBottomPanel::top("tabs")
            .show(ctx, |ui| self.toolbar(ui))
            .inner;
        if self.tab == SandboxTab::BenchMatrix {
            egui::CentralPanel::default().show(ctx, |ui| {
                egui::ScrollArea::both().show(ui, |ui| self.bench.ui(ui));
            });
        } else {
            egui::TopBottomPanel::bottom("status").show(ctx, |ui| self.footer(ui));
            egui::SidePanel::right("controls")
                .default_width(310.)
                .min_width(284.)
                .show(ctx, |ui| {
                    changed |= egui::ScrollArea::vertical()
                        .show(ui, |ui| self.inspector(ui))
                        .inner;
                });
            if changed {
                if let Err(e) = self.rebuild() {
                    self.status = e;
                }
            }
            if let Err(e) = egui::CentralPanel::default()
                .show(ctx, |ui| self.canvas(ui))
                .inner
            {
                self.drawing = false;
                self.status = e;
            }
        }
        // Input invalidates immediately. Timed repaint also drives holds and laser decay.
        ctx.request_repaint_after(FRAME);
    }
}

#[cfg(feature = "gui")]
impl eframe::App for SandboxApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.frame(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_ab_stroke_clears_both_lanes() {
        let mut app = SandboxApp::new(&egui::Context::default());
        app.tab = SandboxTab::AbCompare;
        for phase in [TouchPhase::Began, TouchPhase::Moved, TouchPhase::Cancelled] {
            app.sample(RawTouchSample {
                phase: phase as u8,
                zoom_scale: 1.,
                timestamp_sec: f64::from(phase as u8) / 240.,
                ..Default::default()
            })
            .unwrap();
        }
        assert_eq!(app.a.engine.raw.len(), 0);
        assert_eq!(app.b.engine.raw.len(), 0);
    }

    #[test]
    fn long_stroke_is_committed_past_brush_scratch_limit() {
        let mut app = SandboxApp::new(&egui::Context::default());
        app.a.settings.options.simplify.enabled = false;
        app.a.settings.options.clean.position_mode = ink_math::PositionSmoothing::Off;
        app.rebuild().unwrap();
        for i in 0_u16..1200 {
            app.sample(RawTouchSample {
                x: f32::from(i) * 2.,
                y: f32::from(i % 17) * 0.15,
                force: 0.5,
                phase: match i {
                    0 => 0,
                    1199 => 2,
                    _ => 1,
                },
                zoom_scale: 1.,
                timestamp_sec: f64::from(i) / 240.,
                ..Default::default()
            })
            .unwrap();
            if i % 150 == 0 {
                app.a.refresh(&mut app.brush, None).unwrap();
            }
        }
        assert_eq!(app.scene.marks.len(), 1);
        assert!(app.scene.marks[0].mesh.is_valid());
        assert!(app.scene.marks[0].mesh.calc_bounds().right() > 2300.);
    }

    fn line(app: &mut SandboxApp, phase: TouchPhase, i: u16) {
        app.sample(RawTouchSample {
            x: 40. + f32::from(i) * 4.,
            y: 70. + f32::from(i) * 2.,
            force: 0.5,
            phase: phase as u8,
            zoom_scale: 1.,
            timestamp_sec: f64::from(i) / 240.,
            ..Default::default()
        })
        .unwrap();
    }

    #[test]
    fn hold_snap_then_edit_anchor_and_transform_selection() {
        let mut app = SandboxApp::new(&egui::Context::default());
        app.tools.hold = HoldStillDetector::new(ink_brushes::HoldDetectorConfig {
            hold_duration_s: 0.,
            ..Default::default()
        });
        line(&mut app, TouchPhase::Began, 0);
        for i in 1..30 {
            line(&mut app, TouchPhase::Moved, i);
        }
        app.hold_tick();
        line(&mut app, TouchPhase::Ended, 30);
        let mark = &app.scene.marks[0];
        let id = mark.id;
        let anchor = mark.shape.as_ref().unwrap().anchors[0].id;
        let before = mark.mesh.calc_bounds();
        app.scene
            .drag_anchor(id, anchor, [5., 5.], &mut app.brush)
            .unwrap();
        assert_ne!(before, app.scene.marks[0].mesh.calc_bounds());
        app.tools.lasso.geometry = LassoGeometryMode::Boxed;
        app.scene.select(app.tools.lasso, &[[0., 0.], [200., 200.]]);
        assert_eq!(app.scene.selection, [id]);
        let before = app.scene.index.stroke_aabb(id).unwrap();
        app.scene.transform(0.25, 1.1);
        assert_ne!(before, app.scene.index.stroke_aabb(id).unwrap());
    }

    #[test]
    fn all_brush_families_draw_and_laser_stays_ephemeral() {
        let mut app = SandboxApp::new(&egui::Context::default());
        for kind in [
            BrushKind::Fountain,
            BrushKind::Ballpoint,
            BrushKind::Flow,
            BrushKind::ItalicCalligraphy,
            BrushKind::GraphitePencil,
            BrushKind::SoftBrush,
            BrushKind::Watercolor,
            BrushKind::Highlighter,
            BrushKind::MaskingTape,
            BrushKind::TechnicalUnderline,
            BrushKind::DashedPen,
            BrushKind::DottedPen,
            BrushKind::LaserPointer,
        ] {
            app.a.settings.select_brush(kind);
            app.rebuild().unwrap();
            let n = app.scene.marks.len();
            line(&mut app, TouchPhase::Began, 0);
            for i in 1..30 {
                line(&mut app, TouchPhase::Moved, i);
            }
            app.a.refresh(&mut app.brush, None).unwrap();
            assert_ne!(app.a.mesh.indices.len(), 0, "{kind:?}");
            assert!(app.a.mesh.is_valid());
            line(&mut app, TouchPhase::Ended, 30);
            assert_eq!(
                app.scene.marks.len(),
                n + usize::from(kind.is_persistent()),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn egui_frame_draws_and_exports_one_stroke_then_switches_tabs() {
        let ctx = egui::Context::default();
        let mut app = SandboxApp::new(&ctx);
        let frame = |app: &mut SandboxApp, events| {
            let out = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1280., 820.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| app.frame(ctx),
            );
            assert_ne!(out.shapes.len(), 0);
        };
        frame(&mut app, vec![]);
        let button = |x, pressed| egui::Event::PointerButton {
            pos: egui::pos2(x, 360.),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        frame(
            &mut app,
            vec![
                button(90., true),
                egui::Event::PointerMoved(egui::pos2(120., 367.)),
            ],
        );
        frame(&mut app, vec![button(190., false)]);
        assert_eq!(app.scene.marks.len(), 1, "{}", app.status);
        let json = ink_math::save_recording_json(&recording(&app.last));
        let parsed = ink_math::load_recording_json(&json).unwrap();
        assert_eq!(parsed.events.len(), 3);
        for tab in [
            SandboxTab::AbCompare,
            SandboxTab::Replay240Hz,
            SandboxTab::ToolsLab,
            SandboxTab::BenchMatrix,
        ] {
            app.tab = tab;
            frame(&mut app, vec![]);
        }
    }
}
