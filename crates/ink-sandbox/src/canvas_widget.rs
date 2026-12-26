//! Page-space geometry and pointer interaction.
use egui::{Color32, Mesh, Pos2, Rect};
use ink_contracts::InkRibbonVertex;

#[derive(Copy, Clone, Debug)]
pub struct CanvasCamera {
    pub pan_page: [f32; 2],
    pub zoom: f32,
}

impl Default for CanvasCamera {
    fn default() -> Self {
        Self {
            pan_page: [0.; 2],
            zoom: 1.,
        }
    }
}

impl CanvasCamera {
    #[must_use]
    pub fn screen_to_page(&self, screen: Pos2, rect: Rect) -> [f32; 2] {
        ((screen - rect.min) / self.zoom + egui::Vec2::from(self.pan_page)).into()
    }
    #[must_use]
    pub fn page_to_screen(&self, page: [f32; 2], rect: Rect) -> Pos2 {
        rect.min + (egui::Vec2::from(page) - egui::Vec2::from(self.pan_page)) * self.zoom
    }
    pub fn zoom_at(&mut self, cursor: Pos2, rect: Rect, factor: f32) {
        let anchor = egui::Vec2::from(self.screen_to_page(cursor, rect));
        self.zoom = (self.zoom * factor).clamp(0.25, 8.);
        self.pan_page = (anchor - (cursor - rect.min) / self.zoom).into();
    }
}

pub(crate) fn unpack(packed: u32) -> Color32 {
    let [r, g, b, a] = ink_contracts::unpack_premul_rgba8(packed);
    Color32::from_rgba_premultiplied(r, g, b, a)
}

pub fn append_ribbon_mesh_to_egui(
    verts: &[InkRibbonVertex],
    indices: &[u32],
    camera: &CanvasCamera,
    rect: Rect,
    override_color: Option<Color32>,
    out_mesh: &mut Mesh,
) {
    let base = out_mesh.vertices.len() as u32;
    out_mesh
        .vertices
        .extend(verts.iter().map(|v| egui::epaint::Vertex {
            pos: camera.page_to_screen(v.pos, rect),
            uv: egui::epaint::WHITE_UV,
            color: override_color.unwrap_or_else(|| unpack(v.rgba_packed)),
        }));
    for tri in indices.as_chunks::<3>().0 {
        if tri.iter().all(|i| (*i as usize) < verts.len()) {
            out_mesh.indices.extend(tri.iter().map(|i| i + base));
        }
    }
}
use egui::{Event, PointerButton, TouchId, Vec2};
use ink_brushes::{
    BrushDescriptor, BrushEngine, BrushKind, BrushRenderOutput, MaskingTapeEntity, RecognizedShape,
    ShapeKind, TapeDrawMode, TapeGeometry, TapeId, TapeStudyController, UnderlinePattern,
};
use ink_contracts::{RawTouchSample, StrokePoint};
use ink_eraser::{
    AffineTransform2D, EntityKind, EraserConfig, EraserMode, IndexedEntity, LassoEngine,
    LassoSelectionConfig, PageSpatialIndex,
};
use ink_math::{TouchInputKind, TouchPhase};
use std::{sync::Arc, time::Instant};

use crate::mesh_clip::{self, ConvexRing};

/// A contact stays captured by its original pane until release, even across the A/B divider.
#[derive(Debug, Default)]
pub struct Pointer {
    contact: Option<(Option<TouchId>, Rect, Instant)>,
    pan: Option<Pos2>,
    hover: Option<Pos2>,
    pub force: Option<f32>,
    last: RawTouchSample,
}

impl Pointer {
    /// Last mouse or hovering pen position in screen coordinates.
    #[must_use]
    pub fn hover(&self) -> Option<Pos2> {
        self.hover
    }

    pub fn cancel(&mut self, samples: &mut Vec<RawTouchSample>) {
        self.pan = None;
        if self.contact.take().is_some() {
            samples.push(RawTouchSample {
                phase: TouchPhase::Cancelled as u8,
                ..self.last
            });
        }
    }

    pub fn collect(
        &mut self,
        events: &[Event],
        rects: &[Rect],
        space: bool,
        camera: &mut CanvasCamera,
        samples: &mut Vec<RawTouchSample>,
    ) {
        let pane = |pos| rects.iter().copied().find(|rect| rect.contains(pos));
        // winit sends a mouse emulation stream alongside Touch. Only Touch has pressure.
        let touch = events.iter().any(|e| matches!(e, Event::Touch { .. }))
            || matches!(self.contact, Some((Some(_), _, _)));
        for event in events {
            let (pos, phase, id, force) = match *event {
                Event::Touch {
                    pos,
                    id,
                    phase,
                    force,
                    ..
                } => {
                    let phase = match phase {
                        egui::TouchPhase::Start => TouchPhase::Began,
                        egui::TouchPhase::Move => TouchPhase::Moved,
                        egui::TouchPhase::End => TouchPhase::Ended,
                        egui::TouchPhase::Cancel => TouchPhase::Cancelled,
                    };
                    (pos, phase, Some(id), force)
                }
                Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    ..
                } if !touch => {
                    self.hover = Some(pos);
                    if self.pan.is_some() && !pressed {
                        self.pan = None;
                        continue;
                    }
                    if pressed
                        && self.contact.is_none()
                        && (button == PointerButton::Secondary || space)
                        && pane(pos).is_some()
                    {
                        self.pan = Some(pos);
                        continue;
                    }
                    if button != PointerButton::Primary {
                        continue;
                    }
                    (
                        pos,
                        if pressed {
                            TouchPhase::Began
                        } else {
                            TouchPhase::Ended
                        },
                        None,
                        self.force,
                    )
                }
                Event::PointerMoved(pos) if !touch => {
                    self.hover = Some(pos);
                    if let Some(prev) = self.pan {
                        self.pan = Some(pos);
                        camera.pan_page =
                            (Vec2::from(camera.pan_page) - (pos - prev) / camera.zoom).into();
                        continue;
                    }
                    (pos, TouchPhase::Moved, None, self.force)
                }
                Event::MouseWheel {
                    unit,
                    delta,
                    modifiers,
                } => {
                    if let Some((pos, rect)) = self.hover.and_then(|p| pane(p).map(|r| (p, r))) {
                        let dy = (delta.y + delta.x)
                            * match unit {
                                egui::MouseWheelUnit::Point => 1.,
                                egui::MouseWheelUnit::Line => 30.,
                                egui::MouseWheelUnit::Page => 120.,
                            };
                        if modifiers.shift {
                            self.force =
                                Some((self.force.unwrap_or(0.5) + dy / 600.).clamp(0., 1.));
                        } else if self.contact.is_none() {
                            camera.zoom_at(pos, rect, (dy / 300.).exp());
                        }
                    }
                    continue;
                }
                Event::WindowFocused(false) | Event::PointerGone => {
                    self.hover = None;
                    self.cancel(samples);
                    continue;
                }
                _ => continue,
            };
            if phase == TouchPhase::Began && self.contact.is_none() {
                self.contact = pane(pos).map(|rect| (id, rect, Instant::now()));
                self.last = RawTouchSample::default();
            }
            self.process_sample(pos, phase, id, force, camera, samples);
        }
    }

    fn process_sample(
        &mut self,
        pos: Pos2,
        phase: TouchPhase,
        id: Option<TouchId>,
        force: Option<f32>,
        camera: &CanvasCamera,
        samples: &mut Vec<RawTouchSample>,
    ) {
        let Some((source, rect, start)) = self.contact else {
            return;
        };
        if source != id {
            return;
        }
        let [x, y] = camera.screen_to_page(pos, rect);
        let kind = if force.is_some() {
            TouchInputKind::Stylus
        } else if id.is_some() {
            TouchInputKind::Finger
        } else {
            TouchInputKind::Mouse
        };
        self.last = RawTouchSample {
            x,
            y,
            input_kind: kind as u8,
            phase: phase as u8,
            force: force.unwrap_or(0.).clamp(0., 1.),
            zoom_scale: camera.zoom,
            altitude: std::f32::consts::FRAC_PI_2,
            timestamp_sec: start
                .elapsed()
                .as_secs_f64()
                .max(self.last.timestamp_sec + 1e-6),
            ..Default::default()
        };
        samples.push(self.last);
        if matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            self.contact = None;
        }
    }
}

fn ribbon(verts: &[InkRibbonVertex], indices: &[u32]) -> Mesh {
    let mut mesh = Mesh::default();
    append_ribbon_mesh_to_egui(
        verts,
        indices,
        &CanvasCamera::default(),
        Rect::ZERO,
        None,
        &mut mesh,
    );
    mesh
}

// Elliptical radial fans approximate the Metal stamp atlas in the desktop preview.
fn dab(mesh: &mut Mesh, center: [f32; 2], size: [f32; 2], angle: f32, color: Color32) {
    let base = mesh.vertices.len() as u32;
    let center = Pos2::from(center);
    let rotation = egui::emath::Rot2::from_angle(angle);
    mesh.colored_vertex(center, color);
    for i in 0..10 {
        let delta = Vec2::angled(i as f32 * std::f32::consts::TAU / 10.) * Vec2::from(size);
        mesh.colored_vertex(center + rotation * delta, Color32::TRANSPARENT);
        mesh.add_triangle(base, base + 1 + i, base + 1 + (i + 1) % 10);
    }
}

#[must_use]
pub fn brush_mesh(output: &BrushRenderOutput<'_>) -> Mesh {
    match *output {
        BrushRenderOutput::Ribbon {
            vertices,
            indices,
            blend,
            ..
        } => {
            let mut mesh = ribbon(vertices, indices);
            // Screen is approximated with additive light on the white lab paper.
            if blend == ink_brushes::HighlighterBlendMode::Screen {
                for v in &mut mesh.vertices {
                    v.color = Color32::from_rgb_additive(v.color.r(), v.color.g(), v.color.b());
                }
            }
            mesh
        }
        BrushRenderOutput::Stamps { instances, .. } => {
            let mut mesh = Mesh::default();
            for stamp in instances {
                dab(
                    &mut mesh,
                    stamp.center,
                    stamp.size,
                    stamp.rotation_rad,
                    unpack(stamp.rgba_packed).gamma_multiply(stamp.opacity),
                );
            }
            mesh
        }
        BrushRenderOutput::EphemeralLaser {
            trail_vertices,
            trail_indices,
            head_center,
            core_radius_pt,
            halo_radius_pt,
        } => {
            let mut mesh = ribbon(trail_vertices, trail_indices);
            if core_radius_pt > 0. {
                dab(
                    &mut mesh,
                    head_center,
                    [halo_radius_pt; 2],
                    0.,
                    Color32::RED,
                );
                dab(
                    &mut mesh,
                    head_center,
                    [core_radius_pt; 2],
                    0.,
                    Color32::WHITE,
                );
            }
            mesh
        }
    }
}

pub fn draw_mesh(
    painter: &egui::Painter,
    rect: Rect,
    cam: &CanvasCamera,
    mesh: &Mesh,
    reveal: bool,
) {
    let mut mesh = mesh.clone();
    mesh.transform(egui::emath::TSTransform {
        scaling: cam.zoom,
        translation: rect.min.to_vec2() - Vec2::from(cam.pan_page) * cam.zoom,
    });
    if reveal {
        for v in &mut mesh.vertices {
            v.color = v
                .color
                .gamma_multiply(ink_brushes::DEFAULT_REVEALED_OPACITY);
        }
    }
    painter.add(mesh);
}

fn tape(desc: &BrushDescriptor, points: &[StrokePoint]) -> Option<MaskingTapeEntity> {
    let path: Vec<_> = points.iter().map(|p| [p.x, p.y]).collect();
    let mode = TapeDrawMode::from_c_tape_mode_bits(desc.tape_mode);
    Some(MaskingTapeEntity {
        id: TapeId(1),
        layer_id: 0,
        geometry: TapeGeometry::from_stroke_points(mode, &path, desc.base_width_pt)?,
        fill_rgba8: desc.color_rgba8,
        pattern: ink_brushes::TapePatternKind::Solid,
        pattern_accent_rgba8: 0,
        is_revealed: false,
        revealed_opacity: ink_brushes::DEFAULT_REVEALED_OPACITY,
    })
}

pub fn render(
    brush: &mut BrushEngine,
    desc: &BrushDescriptor,
    points: &[StrokePoint],
    seed: u64,
) -> Result<Mesh, String> {
    render_points(brush, desc, points, seed, false)
}

/// Renders an ideal shape with straight edges, sharp corners and one constant width.
pub fn render_shape(
    brush: &mut BrushEngine,
    desc: &BrushDescriptor,
    shape: &RecognizedShape,
    seed: u64,
) -> Result<Mesh, String> {
    let mesh = render_points(brush, desc, &shape.render_points(), seed, true)?;
    let has_corners = !matches!(
        shape.kind,
        ShapeKind::Arc | ShapeKind::Circle | ShapeKind::Ellipse | ShapeKind::Heart
    );
    // Ribbon joins overlap, which shows up as dark dots in translucent ink.
    if has_corners
        && desc.kind == BrushKind::Highlighter
        && desc.underline_pattern == UnderlinePattern::Single
    {
        if let (Some(vertex), Some(first)) = (mesh.vertices.first(), shape.snapped_points.first()) {
            let corners: Vec<_> = shape
                .snapped_points
                .iter()
                .map(|p| egui::pos2(p.x, p.y))
                .collect();
            return Ok(mesh_clip::flat_polyline(
                &corners,
                first.width,
                vertex.color,
            ));
        }
    }
    Ok(mesh)
}

fn render_points(
    brush: &mut BrushEngine,
    desc: &BrushDescriptor,
    points: &[StrokePoint],
    seed: u64,
    baked: bool,
) -> Result<Mesh, String> {
    if points.is_empty() {
        return Ok(Mesh::default());
    }
    if desc.kind == BrushKind::MaskingTape {
        let mut v = Vec::new();
        let mut i = Vec::new();
        if let Some(entity) = tape(desc, points) {
            TapeStudyController::tessellate_tape(&entity, &mut v, &mut i);
        }
        return Ok(ribbon(&v, &i));
    }
    let output = if baked {
        brush.render_persisted_stroke(desc, points, seed)
    } else {
        brush.render_stroke(desc, points, seed)
    };
    let mut mesh = match output {
        Ok(output) => brush_mesh(&output),
        Err(ink_brushes::BrushRenderError::BufferTooSmall) if points.len() > 2 => {
            let mid = points.len() / 2;
            let mut left = render_points(brush, desc, &points[..=mid], seed, baked)?;
            left.append(render_points(brush, desc, &points[mid..], seed, baked)?);
            left
        }
        Err(e) => return Err(format!("Brush: {e:?}")),
    };
    if mesh.indices.is_empty() && points.len() == 1 {
        dab(
            &mut mesh,
            [points[0].x, points[0].y],
            [desc.base_width_pt; 2],
            0.,
            unpack(desc.color_rgba8),
        );
    }
    Ok(mesh)
}

/// Specks smaller than this are erased together with the ink around them.
const MIN_PIECE_AREA_PT2: f32 = 0.25;

/// Finished meshes remain in page coordinates. Undo snapshots share unchanged strokes.
#[derive(Debug, Clone)]
pub struct Mark {
    pub id: u64,
    pub mesh: Mesh,
    pub points: Vec<StrokePoint>,
    pub desc: BrushDescriptor,
    pub shape: Option<RecognizedShape>,
    pub revealed: bool,
}

impl Mark {
    fn kind(&self) -> EntityKind {
        match self.desc.kind {
            BrushKind::Highlighter => EntityKind::Highlighter,
            BrushKind::MaskingTape => EntityKind::Tape,
            _ => EntityKind::Handwriting,
        }
    }
    /// Distributes the erased `mesh` over the surviving centerline pieces.
    fn split(
        &self,
        mesh: Mesh,
        radius: f32,
        (hit, mut pieces): (bool, Vec<Vec<StrokePoint>>),
    ) -> Vec<Self> {
        let is_box = self.kind() == EntityKind::Tape && self.desc.tape_mode == 2;
        let half_width = self.points.iter().fold(0_f32, |w, p| w.max(p.width)) * 0.5;
        // A box has no centerline. An eraser thinner than the stroke can swallow the centerline
        // and still leave ink on both sides.
        if is_box || !hit || (pieces.is_empty() && radius < half_width) {
            pieces = vec![self.points.clone()];
        }
        let meshes = if pieces.len() == 1 {
            vec![mesh]
        } else {
            mesh_clip::partition(&mesh, &pieces)
        };
        meshes
            .into_iter()
            .zip(pieces)
            .filter(|(mesh, _)| mesh_clip::ink_area(mesh) >= MIN_PIECE_AREA_PT2)
            .map(|(mesh, points)| Self {
                id: 0,
                mesh,
                points,
                desc: self.desc.clone(),
                shape: None,
                revealed: self.revealed,
            })
            .collect()
    }

    fn index(&self, index: &mut PageSpatialIndex) {
        if self.kind() == EntityKind::Tape {
            let r = self.mesh.calc_bounds();
            index.insert(IndexedEntity::new(
                self.id,
                0,
                0,
                self.kind(),
                r.min.into(),
                r.max.into(),
            ));
        } else {
            for chunk in ink_eraser::index_stroke_chunks(self.id, 0, self.kind(), &self.points) {
                index.insert(chunk);
            }
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct Scene {
    pub marks: Vec<Arc<Mark>>,
    pub index: PageSpatialIndex,
    pub selection: Vec<u64>,
    next: u64,
}

impl Scene {
    pub fn add(
        &mut self,
        mesh: Mesh,
        desc: BrushDescriptor,
        points: &[StrokePoint],
        shape: Option<RecognizedShape>,
    ) -> Option<u64> {
        if mesh.indices.is_empty() {
            return None;
        }
        self.next += 1;
        let mut points = points.to_vec();
        if shape.is_some() {
            // Shape points are already final.
        } else if desc.kind == BrushKind::MaskingTape {
            if desc.tape_mode == 1 && points.len() > 2 {
                let end = points[points.len() - 1];
                points.truncate(1);
                points.push(end);
            }
            for p in &mut points {
                p.width = desc.base_width_pt;
            }
        } else if desc.horizontal_lock || desc.straight_line_snap {
            if desc.straight_line_snap && points.len() > 2 {
                let end = points[points.len() - 1];
                points.truncate(1);
                points.push(end);
            }
            if desc.horizontal_lock {
                let y = points[0].y;
                for p in &mut points {
                    p.y = y;
                }
            }
        }
        let mark = Mark {
            id: self.next,
            mesh,
            points,
            desc,
            shape,
            revealed: false,
        };
        mark.index(&mut self.index);
        self.marks.push(Arc::new(mark));
        self.selection.clear();
        Some(self.next)
    }

    /// Replaces the page content, for undo, redo and clear. IDs are never reused.
    pub fn restore(&mut self, marks: Vec<Arc<Mark>>) {
        self.index = PageSpatialIndex::default();
        for mark in &marks {
            mark.index(&mut self.index);
        }
        self.marks = marks;
        self.selection.clear();
    }
    pub fn remove(&mut self, ids: &[u64]) {
        self.marks.retain(|m| !ids.contains(&m.id));
        self.selection.retain(|id| !ids.contains(id));
        for id in ids {
            self.index.remove_by_id(*id);
        }
    }
    pub fn select(&mut self, cfg: LassoSelectionConfig, path: &[[f32; 2]]) {
        self.selection = LassoEngine::select_entities(&self.index, path, cfg, |id| {
            self.marks
                .iter()
                .find(|m| m.id == id && m.kind() != EntityKind::Tape)
                .map(|m| m.points.as_slice())
        })
        .selected_ids;
    }
    pub fn transform(&mut self, angle_rad: f32, scale: f32) {
        let mut bounds = Rect::NOTHING;
        for m in self.marks.iter().filter(|m| self.selection.contains(&m.id)) {
            bounds = bounds.union(m.mesh.calc_bounds());
        }
        if !bounds.is_finite() {
            return;
        }
        let tf = AffineTransform2D {
            pivot: bounds.center().into(),
            angle_rad,
            scale: [scale; 2],
            ..AffineTransform2D::identity()
        };
        let t = tf.to_contract_affine2d();
        let transform = |[x, y]: [f32; 2]| [t.a * x + t.b * y + t.tx, t.c * x + t.d * y + t.ty];
        for m in &mut self.marks {
            if !self.selection.contains(&m.id) {
                continue;
            }
            let m = Arc::make_mut(m);
            ink_eraser::apply_affine_to_stroke_points(&mut m.points, tf);
            m.shape = None;
            for v in &mut m.mesh.vertices {
                v.pos = transform(v.pos.into()).into();
            }
            self.index.remove_by_id(m.id);
            m.index(&mut self.index);
        }
    }
    pub fn drag_anchor(
        &mut self,
        id: u64,
        anchor: u8,
        page: [f32; 2],
        brush: &mut BrushEngine,
    ) -> Result<(), String> {
        if let Some(mark) = self.marks.iter_mut().find(|m| m.id == id) {
            let mark = Arc::make_mut(mark);
            if let Some(shape) = &mark.shape {
                let next = ink_brushes::rebuild_shape_from_anchor(shape, anchor, page);
                mark.mesh = render_shape(brush, &mark.desc, &next, id)?;
                mark.points = next.render_points();
                mark.shape = Some(next);
                self.index.remove_by_id(id);
                mark.index(&mut self.index);
            }
        }
        Ok(())
    }

    /// Erases along one pointer movement. Called for every movement, so ink disappears live.
    pub fn erase_segment(&mut self, cfg: EraserConfig, from: [f32; 2], to: [f32; 2]) {
        let radius = cfg.radius_pt;
        let capsule = ink_eraser::build_eraser_capsule(from, to, radius);
        let Some(ring) = ConvexRing::new(&capsule) else {
            return;
        };
        let hits = self.index.query_capsule(from, to, radius);
        self.erase_region(cfg, &hits, &[ring], radius, |points| {
            ink_eraser::slice_stroke_points_by_capsule(points, from, to, radius)
        });
    }

    /// Erases everything inside a freehand loop.
    pub fn erase_loop(&mut self, cfg: EraserConfig, path: &[[f32; 2]]) {
        let region = mesh_clip::loop_region(path);
        let bounds = Rect::from_points(&path.iter().copied().map(Pos2::from).collect::<Vec<_>>());
        if region.is_empty() || !bounds.is_finite() {
            return;
        }
        let hits = self.index.query_aabb(bounds.min.into(), bounds.max.into());
        self.erase_region(cfg, &hits, &region, f32::INFINITY, |points| {
            split_points_by_loop(points, path)
        });
    }

    fn erase_region(
        &mut self,
        cfg: EraserConfig,
        hits: &[IndexedEntity],
        region: &[ConvexRing],
        radius: f32,
        split: impl Fn(&[StrokePoint]) -> (bool, Vec<Vec<StrokePoint>>),
    ) {
        let mut ids: Vec<u64> = hits
            .iter()
            .filter(|e| cfg.filter.allows(e.kind))
            .map(|e| e.id)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        for id in ids {
            let Some(at) = self.marks.iter().position(|m| m.id == id) else {
                continue;
            };
            let mark = &self.marks[at];
            let Some(mesh) = mesh_clip::subtract(&mark.mesh, region) else {
                continue;
            };
            let rest = if cfg.mode == EraserMode::Stroke {
                Vec::new()
            } else {
                mark.split(mesh, radius, split(&mark.points))
            };
            self.index.remove_by_id(id);
            self.selection.retain(|&s| s != id);
            let mut rest = rest;
            for piece in &mut rest {
                self.next += 1;
                piece.id = self.next;
                piece.index(&mut self.index);
            }
            // Pieces keep the original stacking position.
            self.marks.splice(at..=at, rest.into_iter().map(Arc::new));
        }
    }
}

/// Keeps the parts of a centerline outside a freehand loop.
fn split_points_by_loop(
    points: &[StrokePoint],
    path: &[[f32; 2]],
) -> (bool, Vec<Vec<StrokePoint>>) {
    const STEP_PT: f32 = 1.;
    let mut pieces = vec![Vec::new()];
    let mut hit = false;
    let mut visit = |point: StrokePoint| {
        if ink_eraser::point_in_polygon_even_odd([point.x, point.y], path) {
            hit = true;
            pieces.push(Vec::new());
        } else if let Some(piece) = pieces.last_mut() {
            piece.push(point);
        }
    };
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let steps = ((b.x - a.x).hypot(b.y - a.y) / STEP_PT).ceil().max(1.);
        for i in 0..steps as u32 {
            let t = i as f32 / steps;
            visit(StrokePoint {
                x: a.x + (b.x - a.x) * t,
                y: a.y + (b.y - a.y) * t,
                width: a.width + (b.width - a.width) * t,
                ..a
            });
        }
    }
    if let Some(&last) = points.last() {
        visit(last);
    }
    pieces.retain(|p| !p.is_empty());
    (hit, pieces)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn camera_screen_page_roundtrip() {
        let rect = Rect::from_min_size(egui::pos2(64.5, 33.0), egui::vec2(600., 500.));
        for zoom in [0.25, 1., 4., 8.] {
            for i in 0..128 {
                let t = (i as f32 * 1.618).sin() * 32.;
                let mut cam = CanvasCamera {
                    zoom,
                    pan_page: [t, -t],
                };
                let p = egui::pos2(247.7, 327.5);
                let page = cam.screen_to_page(p, rect);
                assert!(cam.page_to_screen(page, rect).distance(p) < 1e-4);
                cam.zoom_at(p, rect, 0.5);
                assert!(cam.page_to_screen(page, rect).distance(p) < 1e-4);
                assert!(cam.zoom >= 0.25 && cam.zoom <= 8.);
            }
        }
    }
    #[test]
    fn ribbon_mesh_to_egui_conversion() {
        let mut mesh = Mesh::default();
        let verts = [[1., 1.], [2., 1.], [1., 2.]].map(|pos| InkRibbonVertex {
            pos,
            rgba_packed: 0x8040_2010,
            ..Default::default()
        });
        for color in [None, Some(Color32::BLUE)] {
            append_ribbon_mesh_to_egui(
                &verts,
                &[0, 1, 2],
                &CanvasCamera::default(),
                Rect::ZERO,
                color,
                &mut mesh,
            );
        }
        assert!(mesh.is_valid());
        assert_eq!(mesh.vertices[1].color.to_array(), [16, 32, 64, 128]);
        assert_eq!(mesh.vertices[5].color, Color32::BLUE);
        assert_eq!(mesh.indices, [0, 1, 2, 3, 4, 5]);
    }
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    #[test]
    fn pointer_batch_uses_pressure_once_and_captures_outside_release() {
        let mut pointer = Pointer::default();
        let mut camera = CanvasCamera::default();
        let mut samples = vec![];
        let pos = egui::pos2(25., 25.);
        let touch = |phase, pos| egui::Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(1),
            phase,
            pos,
            force: Some(0.72),
        };
        let events = [
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::default(),
            },
            touch(egui::TouchPhase::Start, pos),
            touch(egui::TouchPhase::Move, egui::pos2(28., 30.)),
            touch(egui::TouchPhase::End, egui::pos2(110., 30.)),
        ];
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(100., 100.));
        pointer.collect(&events, &[rect], false, &mut camera, &mut samples);
        assert_eq!(samples.len(), 3);
        assert_eq!(samples[1].force, 0.72);
        assert_eq!(samples[2].phase, ink_math::TouchPhase::Ended as u8);
        assert!(samples[2].timestamp_sec > samples[1].timestamp_sec);
    }

    fn scene_with(kind: BrushKind, points: &[StrokePoint]) -> Scene {
        let mut scene = Scene::default();
        let desc = BrushDescriptor::preset(kind);
        let mesh = render(&mut BrushEngine::new(), &desc, points, 1).unwrap();
        scene.add(mesh, desc, points, None);
        scene
    }
    fn horizontal(width: f32) -> [StrokePoint; 3] {
        [0., 50., 100.].map(|x| StrokePoint {
            x,
            y: 20.,
            width,
            force: 0.65,
            ..Default::default()
        })
    }
    fn eraser(mode: EraserMode) -> EraserConfig {
        EraserConfig {
            mode,
            ..Default::default()
        }
    }

    #[test]
    fn precision_eraser_splits_a_stroke_into_independent_pieces() {
        for kind in [
            BrushKind::Ballpoint,
            BrushKind::GraphitePencil,
            BrushKind::Highlighter,
        ] {
            let mut scene = scene_with(kind, &horizontal(8.));
            let color = scene.marks[0].mesh.vertices[0].color;
            scene.erase_segment(eraser(EraserMode::Precision), [50., 0.], [50., 40.]);
            assert_eq!(scene.marks.len(), 2, "{kind:?}");
            let [left, right] = [0, 1].map(|i| scene.marks[i].mesh.calc_bounds());
            assert!(left.right() <= 38.1 && right.left() >= 61.9, "{kind:?}");
            assert_eq!(scene.marks[0].mesh.vertices[0].color, color, "{kind:?}");
            // Each half reacts on its own.
            scene.erase_segment(eraser(EraserMode::Stroke), [80., 0.], [80., 40.]);
            assert_eq!(scene.marks.len(), 1, "{kind:?}");
            assert!(scene.marks[0].mesh.calc_bounds().right() <= 38.1);
        }
    }
    #[test]
    fn stroke_eraser_needs_contact_and_tapes_are_protected() {
        let diagonal = [0., 50., 100.].map(|x| StrokePoint {
            x,
            y: x,
            width: 4.,
            force: 0.65,
            ..Default::default()
        });
        let mut scene = scene_with(BrushKind::Ballpoint, &diagonal);
        // Inside the bounding box, but away from the ink.
        scene.erase_segment(eraser(EraserMode::Stroke), [80., 20.], [90., 20.]);
        assert_eq!(scene.marks.len(), 1);
        scene.erase_segment(eraser(EraserMode::Stroke), [50., 50.], [50., 50.]);
        assert!(scene.marks.is_empty());
        assert_eq!(scene.index.iter().count(), 0);

        let mut scene = scene_with(BrushKind::MaskingTape, &horizontal(8.));
        let mut cfg = eraser(EraserMode::Precision);
        scene.erase_segment(cfg, [50., 0.], [50., 40.]);
        assert_eq!(scene.marks.len(), 1);
        cfg.filter.erase_masking_tapes = true;
        scene.erase_segment(cfg, [50., 0.], [50., 40.]);
        assert_eq!(scene.marks.len(), 2);
    }
    #[test]
    fn loop_eraser_cuts_only_the_enclosed_ink() {
        let mut scene = scene_with(BrushKind::Ballpoint, &horizontal(8.));
        let path = [[30., 0.], [60., 0.], [60., 40.], [30., 40.]];
        scene.erase_loop(eraser(EraserMode::Lasso), &path);
        assert_eq!(scene.marks.len(), 2);
        assert!(scene.marks[0].mesh.calc_bounds().right() <= 30.1);
        assert!(scene.marks[1].mesh.calc_bounds().left() >= 59.9);
    }
    #[test]
    fn thin_eraser_leaves_both_sides_of_a_wide_stroke() {
        let mut scene = scene_with(BrushKind::Highlighter, &horizontal(40.));
        let mut cfg = eraser(EraserMode::Precision);
        cfg.radius_pt = 4.;
        scene.erase_segment(cfg, [-30., 20.], [130., 20.]);
        assert_eq!(scene.marks.len(), 1);
        let bounds = scene.marks[0].mesh.calc_bounds();
        assert!(bounds.top() < 15. && bounds.bottom() > 25.);
    }
    #[test]
    fn rendered_square_keeps_straight_edges() {
        let square = ink_brushes::shape_from_drag(
            ink_brushes::ShapeKind::Square,
            [10., 10.],
            [110., 110.],
            2.,
            false,
        )
        .unwrap();
        for kind in [
            BrushKind::Fountain,
            BrushKind::Ballpoint,
            BrushKind::Highlighter,
            BrushKind::DashedPen,
        ] {
            let desc = BrushDescriptor::preset(kind);
            let mesh = render_shape(&mut BrushEngine::new(), &desc, &square, 1).unwrap();
            let bounds = mesh.calc_bounds();
            let outside = Rect::from_min_max(egui::pos2(8.5, 8.5), egui::pos2(111.5, 111.5));
            assert!(outside.contains_rect(bounds), "{kind:?}: {bounds:?}");
        }
    }
}
