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
    TapeDrawMode, TapeGeometry, TapeId, TapeStudyController,
};
use ink_contracts::{RawTouchSample, StrokePoint};
use ink_eraser::{
    AffineTransform2D, EntityKind, EraserConfig, EraserEngine, EraserMode, IndexedEntity,
    LassoEngine, LassoSelectionConfig, PageSpatialIndex, SlicedPolygonShape,
};
use ink_math::{TouchInputKind, TouchPhase};
use std::{sync::Arc, time::Instant};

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
    let mut mesh = match brush.render_stroke(desc, points, seed) {
        Ok(output) => brush_mesh(&output),
        Err(ink_brushes::BrushRenderError::BufferTooSmall) if points.len() > 2 => {
            let mid = points.len() / 2;
            let mut left = render(brush, desc, &points[..=mid], seed)?;
            left.append(render(brush, desc, &points[mid..], seed)?);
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

// i_overlay returns simple outer/inner rings. Each horizontal slab between two
// consecutive vertex heights contains only linear, non-crossing boundary segments.
// Pairing sorted edges implements even-odd fill, including holes and concavities.
fn polygon_mesh(shapes: &[SlicedPolygonShape], color: Color32) -> Mesh {
    let mut mesh = Mesh::default();
    for shape in shapes {
        let mut edges = Vec::new();
        let mut rows = Vec::new();
        for ring in std::iter::once(&shape.outer).chain(&shape.holes) {
            for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                rows.push(a[1]);
                if a[1].total_cmp(&b[1]).is_ne() {
                    edges.push((a, b));
                }
            }
        }
        rows.sort_by(f32::total_cmp);
        rows.dedup();
        let mut spans = Vec::new();
        for pair in rows.windows(2) {
            let (top, bottom) = (pair[0], pair[1]);
            spans.clear();
            for &(a, b) in &edges {
                if a[1].min(b[1]) > top || a[1].max(b[1]) < bottom {
                    continue;
                }
                let x = |y| a[0] + (b[0] - a[0]) * ((y - a[1]) / (b[1] - a[1]));
                spans.push([x(top), x(bottom)]);
            }
            spans.sort_by(|a, b| (a[0] + a[1]).total_cmp(&(b[0] + b[1])));
            for span in spans.as_chunks::<2>().0 {
                let base = mesh.vertices.len() as u32;
                for edge in span {
                    mesh.colored_vertex(egui::pos2(edge[0], top), color);
                    mesh.colored_vertex(egui::pos2(edge[1], bottom), color);
                }
                mesh.add_triangle(base, base + 1, base + 2);
                mesh.add_triangle(base + 1, base + 2, base + 3);
            }
        }
    }
    mesh
}

/// Finished meshes remain in page coordinates. Background edits share unchanged strokes.
#[derive(Debug, Clone)]
pub struct Mark {
    pub id: u64,
    pub mesh: Mesh,
    pub points: Vec<StrokePoint>,
    pub desc: BrushDescriptor,
    pub shape: Option<RecognizedShape>,
    pub revealed: bool,
    cut: Option<Vec<SlicedPolygonShape>>,
}

impl Mark {
    fn kind(&self) -> EntityKind {
        match self.desc.kind {
            BrushKind::Highlighter => EntityKind::Highlighter,
            BrushKind::MaskingTape => EntityKind::Tape,
            _ => EntityKind::Handwriting,
        }
    }
    fn polygons(&self) -> Vec<SlicedPolygonShape> {
        if let Some(shapes) = &self.cut {
            return shapes.clone();
        }
        if self.kind() == EntityKind::Tape && self.desc.tape_mode == 2 {
            let r = self.mesh.calc_bounds();
            return vec![SlicedPolygonShape {
                outer: ink_eraser::boxed_rect_to_polygon(r.min.into(), r.max.into()).to_vec(),
                holes: vec![],
            }];
        }
        ink_eraser::stroke_points_to_ribbon_polygon(&self.points)
            .into_iter()
            .collect()
    }

    fn index(&self, index: &mut PageSpatialIndex) {
        if self.cut.is_some() || self.kind() == EntityKind::Tape {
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
    ) {
        if mesh.indices.is_empty() {
            return;
        }
        self.next += 1;
        let mut points = points.to_vec();
        if desc.kind == BrushKind::MaskingTape {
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
            cut: None,
        };
        mark.index(&mut self.index);
        self.marks.push(Arc::new(mark));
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
                .find(|m| m.id == id && m.kind() != EntityKind::Tape && m.cut.is_none())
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
            for shape in m.cut.iter_mut().flatten() {
                for pt in shape
                    .outer
                    .iter_mut()
                    .chain(shape.holes.iter_mut().flatten())
                {
                    *pt = transform(*pt);
                }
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
                mark.mesh = render(brush, &mark.desc, &next.snapped_points, id)?;
                mark.points.clone_from(&next.snapped_points);
                mark.shape = Some(next);
                self.index.remove_by_id(id);
                mark.index(&mut self.index);
            }
        }
        Ok(())
    }

    /// Must run off the UI thread. Each pass clips the previous result, never the original ribbon.
    pub fn erase(&mut self, cfg: EraserConfig, path: &[[f32; 2]]) {
        let eraser = EraserEngine::new(cfg);
        for pair in path.windows(2) {
            let lookup = |id| self.marks.iter().find(|m| m.id == id).map(|m| m.polygons());
            let hits = if cfg.mode == EraserMode::Lasso {
                eraser.erase_lasso_area(&self.index, path, lookup)
            } else {
                eraser.erase_precision_capsule(&self.index, pair[0], pair[1], cfg.radius_pt, lookup)
            };
            for hit in hits {
                let id = hit.stroke_id;
                if cfg.mode == EraserMode::Stroke || hit.remaining_shapes.is_empty() {
                    self.remove(&[id]);
                } else if let Some(m) = self.marks.iter_mut().find(|m| m.id == id) {
                    let m = Arc::make_mut(m);
                    let color = unpack(m.desc.color_rgba8).gamma_multiply(m.desc.opacity);
                    m.mesh = polygon_mesh(&hit.remaining_shapes, color);
                    m.cut = Some(hit.remaining_shapes);
                    m.shape = None;
                    self.index.remove_by_id(id);
                    m.index(&mut self.index);
                }
            }
            if cfg.mode == EraserMode::Lasso {
                break;
            }
        }
    }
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
    #[test]
    fn polygon_eraser_removes_center_and_preserves_sides_and_tape_filter() {
        let mut scene = Scene::default();
        let points = [0., 50., 100.].map(|x| StrokePoint {
            x,
            y: 20.,
            width: 8.,
            force: 0.65,
            ..Default::default()
        });
        for kind in [BrushKind::Ballpoint, BrushKind::MaskingTape] {
            let desc = BrushDescriptor::preset(kind);
            let mesh = render(&mut BrushEngine::new(), &desc, &points, 1).unwrap();
            scene.add(mesh, desc, &points, None);
        }
        scene.erase(EraserConfig::default(), &[[50., 0.], [50., 40.]]);
        assert_eq!(scene.marks.len(), 2);
        assert_eq!(scene.marks[0].cut.as_ref().unwrap().len(), 2);
        assert!(scene.marks[0].mesh.is_valid());
        assert!(scene.marks[1].cut.is_none());
    }
    #[test]
    fn polygon_mesh_excludes_holes() {
        let square = |a, b| vec![[a, a], [b, a], [b, b], [a, b]];
        let cut = SlicedPolygonShape {
            outer: square(0., 10.),
            holes: vec![square(3., 7.)],
        };
        let mesh = polygon_mesh(&[cut], Color32::RED);
        let area: f32 = mesh
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|tri| {
                let p = |i: usize| mesh.vertices[tri[i] as usize].pos;
                let a = p(1) - p(0);
                let b = p(2) - p(0);
                (a.x * b.y - a.y * b.x).abs() * 0.5
            })
            .sum();
        assert_eq!(area, 84.);
    }
}
