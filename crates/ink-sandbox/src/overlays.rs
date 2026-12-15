//! Diagnostics in page coordinates. The renderer shares the viewport camera.

use crate::{canvas_widget::CanvasCamera, replay::Engine};
use egui::{Color32, Painter, Rect, Shape, Stroke};
use ink_math::{
    geometry::{
        centerline::sample_centerline_bounded,
        outline::{build_ribbon_outline, intersect_segments, OutlineEdgePair, OutlineWorkspace},
    },
    InkPipelineOptions, StrokePoint, Vec2,
};
use std::cell::OnceCell;

// Keep at most one outline job in flight per active stroke. A fresh stroke
// drops its predecessor's receiver, so stale results cannot cross a scrub.
#[derive(Debug)]
struct TraceWorker {
    tx: std::sync::mpsc::Sender<Vec<StrokePoint>>,
    rx: std::sync::mpsc::Receiver<Diagnostics>,
    pending: Option<u64>,
}

impl TraceWorker {
    fn new(options: &InkPipelineOptions) -> Self {
        let options = *options;
        let (tx, jobs) = std::sync::mpsc::channel::<Vec<StrokePoint>>();
        let (results, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for points in jobs {
                let trace = Diagnostics::new(&points, &options);
                trace.self_intersections();
                if results.send(trace).is_err() {
                    break;
                }
            }
        });
        Self {
            tx,
            rx,
            pending: None,
        }
    }
}

#[derive(Debug)]
pub(crate) struct TraceCache {
    revision: u64,
    trace: Diagnostics,
    worker: Option<TraceWorker>,
}

impl TraceCache {
    pub(crate) fn new(engine: &Engine) -> Self {
        Self {
            revision: engine.revision,
            trace: Diagnostics::new(engine.points(), engine.pipeline.options()),
            worker: None,
        }
    }

    pub(crate) fn read<'a>(
        cell: &'a std::cell::RefCell<Self>,
        engine: &Engine,
    ) -> std::cell::Ref<'a, Diagnostics> {
        if cell.borrow().revision != engine.revision {
            cell.borrow_mut().update(engine);
        }
        std::cell::Ref::map(cell.borrow(), |cache| &cache.trace)
    }

    fn update(&mut self, engine: &Engine) {
        // Short traces, the first visible snapshot and pen-up are exact now.
        // Long live traces are coalesced. Paused frames poll until up to date.
        if engine.pipeline.state() != ink_math::PipelineState::Active || engine.raw.len() <= 48 {
            *self = Self::new(engine);
            return;
        }
        let worker = self
            .worker
            .get_or_insert_with(|| TraceWorker::new(engine.pipeline.options()));
        if let Some(revision) = worker.pending {
            match worker.rx.try_recv() {
                Ok(trace) => {
                    self.trace = trace;
                    self.revision = revision;
                    worker.pending = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    *self = Self::new(engine);
                    return;
                }
            }
        }
        if self.revision != engine.revision {
            if worker.tx.send(engine.points().to_vec()).is_ok() {
                worker.pending = Some(engine.revision);
            } else {
                *self = Self::new(engine);
            }
        }
    }
}

/// Cached for the current stroke revision. Edge pairs include duplicated
/// sub-ribbon endpoints, so split indices must refer to centerline samples.
#[derive(Debug)]
pub(crate) struct Diagnostics {
    outline: OutlineWorkspace,
    at_limit: bool,
    splits: Vec<[f32; 2]>,
    crossings: OnceCell<usize>,
}

impl Diagnostics {
    pub(crate) fn new(points: &[StrokePoint], options: &InkPipelineOptions) -> Self {
        let mut samples = Vec::new();
        // Same limits as T-005's RibbonTessellator.
        sample_centerline_bounded(
            points,
            &options.centerline,
            &mut Vec::new(),
            &mut samples,
            1024,
            4096,
        );
        let mut outline = OutlineWorkspace::new();
        build_ribbon_outline(&samples, &options.outline, &mut outline);
        let splits = outline
            .split_indices
            .iter()
            .filter_map(|&i| samples.get(i).map(|s| s.pos.to_f32_array()))
            .collect();
        Self {
            outline,
            at_limit: points.len() > 1025 || samples.len() == 4096,
            splits,
            crossings: OnceCell::new(),
        }
    }

    // Inspect each offset contour before export's costly loop-removal pass.
    // Measuring the repaired polygon would also hide the crossings of interest.
    pub(crate) fn self_intersections(&self) -> usize {
        *self.crossings.get_or_init(|| {
            let mut ring = Vec::new();
            self.outline
                .sub_ribbons
                .iter()
                .map(|sub| {
                    let edges = &self.outline.edges[sub.start..sub.end];
                    ring.clear();
                    ring.extend(edges.iter().map(|e| e.left.to_f64_array()));
                    ring.extend(edges.iter().rev().map(|e| e.right.to_f64_array()));
                    ring.dedup();
                    intersections(&ring)
                })
                .sum()
        })
    }
}

fn intersections(ring: &[[f64; 2]]) -> usize {
    // Sweep along the longer axis, so vertical lines also stay inexpensive.
    // Omit adjacent edges (including the wraparound pair).
    let extent = |axis: usize| {
        ring.iter()
            .map(|p| p[axis])
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), value| {
                (lo.min(value), hi.max(value))
            })
    };
    let (x0, x1) = extent(0);
    let (y0, y1) = extent(1);
    let axis = usize::from(y1 - y0 > x1 - x0);
    let mut edges: Vec<_> = ring
        .iter()
        .zip(ring.iter().cycle().skip(1))
        .enumerate()
        .map(|(i, (a, b))| {
            (
                a[axis].min(b[axis]),
                a[axis].max(b[axis]),
                a[1 - axis].min(b[1 - axis]),
                a[1 - axis].max(b[1 - axis]),
                i,
                Vec2::new(a[0], a[1]),
                Vec2::new(b[0], b[1]),
            )
        })
        .collect();
    edges.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut total = 0;
    for (k, &(_, hi, low_a, high_a, i, a, b)) in edges.iter().enumerate() {
        for &(lo, _, low_b, high_b, j, c, d) in &edges[k + 1..] {
            if lo > hi + 1e-9 {
                break;
            }
            if high_a + 1e-9 < low_b || high_b + 1e-9 < low_a {
                continue;
            }
            let gap = i.abs_diff(j);
            if gap > 1 && gap + 1 < ring.len() && intersect_segments(a, b, c, d).is_some() {
                total += 1;
            }
        }
    }
    total
}

// Before fold repair both slope-compensated offsets lie on the local disc.
// A collapsed/trimmed edge departs from that circle, even for nonconstant widths.
fn repaired(edge: &OutlineEdgePair) -> bool {
    [edge.left, edge.right]
        .iter()
        .any(|&p| (p.distance_to(edge.center) - edge.radius).abs() > 1e-6)
}

// T-004 rolls dropped samples' time into the next kept point. Match position
// AND elapsed time, stopping before the still-undecided live RDP window.
fn kept_mask(smoothed: &[StrokePoint], kept: &[StrokePoint]) -> Vec<bool> {
    let mut mask = Vec::new();
    let mut dt = 0_u32;
    let mut anchors = kept.iter().peekable();
    for point in smoothed {
        let Some(&next) = anchors.peek() else { break };
        dt = dt.saturating_add(point.dt_micros);
        let keep = *next
            == StrokePoint {
                dt_micros: dt,
                ..*point
            };
        if keep {
            anchors.next();
            dt = 0;
        }
        mask.push(keep);
    }
    mask
}

#[derive(Clone, Copy, Debug, Default)]
#[allow(clippy::struct_excessive_bools)] // Independent visibility toggles, per T-012.
pub struct DebugOverlayFlags {
    pub show_raw_samples: bool,
    pub show_centerline: bool,
    pub show_normals_and_edges: bool,
    pub show_folds_and_splits: bool,
    pub show_rdp_kept_vs_dropped: bool,
    pub show_chunk_boundaries: bool,
    pub show_rtree_aabbs: bool,
    pub show_latency_hud: bool,
}

const LEFT: Color32 = Color32::from_rgb(13, 184, 98);
const RIGHT: Color32 = Color32::from_rgb(245, 137, 34);
const VIOLET: Color32 = Color32::from_rgb(177, 70, 244);
const CYAN: Color32 = Color32::from_rgb(32, 195, 228);

impl DebugOverlayFlags {
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        ui.checkbox(&mut self.show_raw_samples, "Raw touches · red");
        ui.checkbox(&mut self.show_centerline, "Smoothed · blue");
        ui.checkbox(
            &mut self.show_normals_and_edges,
            "Edges · left green / right orange",
        );
        ui.checkbox(
            &mut self.show_folds_and_splits,
            "Folds · rings / splits · diamonds",
        );
        ui.checkbox(
            &mut self.show_rdp_kept_vs_dropped,
            "RDP · kept green / dropped gray",
        );
        ui.checkbox(
            &mut self.show_chunk_boundaries,
            "Chunks (48) · live cyan / predicted pink",
        );
        ui.checkbox(&mut self.show_rtree_aabbs, "R-tree bounds");
        ui.checkbox(&mut self.show_latency_hud, "Latency HUD");
    }

    pub fn paint(&self, painter: &Painter, camera: &CanvasCamera, rect: Rect, engine: &Engine) {
        let painter = painter.with_clip_rect(rect);
        let screen = |xy| camera.page_to_screen(xy, rect);
        let point = |pt: &StrokePoint| screen([pt.x, pt.y]);
        if self.show_rtree_aabbs {
            for chunk in ink_eraser::index_stroke_chunks(
                1,
                0,
                ink_eraser::EntityKind::Handwriting,
                engine.points(),
            ) {
                painter.rect_stroke(
                    Rect::from_two_pos(screen(chunk.min), screen(chunk.max)),
                    0.,
                    Stroke::new(1_f32, Color32::from_rgb(191, 88, 24)),
                );
            }
        }
        if self.show_chunk_boundaries {
            let frozen = engine.pipeline.width_stage().frozen_point_count();
            let count = engine.pipeline.options().width.chunk_size;
            for i in (0..frozen).step_by(count) {
                let color = if (i / count).is_multiple_of(2) {
                    LEFT
                } else {
                    RIGHT
                };
                let segment = &engine.smoothed[i..(i + count + 1).min(frozen)];
                painter.add(Shape::line(
                    segment.iter().map(point).collect(),
                    Stroke::new(4.0_f32, color),
                ));
                painter.circle_stroke(point(&segment[0]), 5., Stroke::new(2.0_f32, color));
            }
            if frozen < engine.smoothed.len() {
                let live = &engine.smoothed[frozen.saturating_sub(1)..];
                painter.add(Shape::line(
                    live.iter().map(point).collect(),
                    Stroke::new(4.0_f32, CYAN),
                ));
            }
            let mut prev = engine.points().last().map(point);
            for prediction in &engine.predicted {
                let p = screen([prediction.x, prediction.y]);
                if let Some(anchor) = prev {
                    painter.line_segment([anchor, p], Stroke::new(1.5_f32, Color32::LIGHT_RED));
                }
                painter.circle_stroke(p, 3., Stroke::new(1.5_f32, Color32::LIGHT_RED));
                prev = Some(p);
            }
        }
        if self.show_centerline {
            painter.add(Shape::line(
                engine.smoothed.iter().map(point).collect(),
                Stroke::new(1.8_f32, Color32::from_rgb(55, 133, 250)),
            ));
        }
        if self.show_raw_samples {
            for s in &engine.raw {
                painter.circle_filled(screen([s.x, s.y]), 2.0, Color32::RED);
            }
        }
        if self.show_rdp_kept_vs_dropped {
            let kept = &engine.points()[..engine.kept_point_count()];
            painter.add(Shape::line(
                kept.iter().map(point).collect(),
                Stroke::new(1.2_f32, LEFT),
            ));
            for (pt, keep) in engine
                .smoothed
                .iter()
                .zip(kept_mask(&engine.smoothed, kept))
            {
                if keep {
                    painter.circle_filled(point(pt), 3.0, LEFT);
                } else {
                    painter.circle_stroke(point(pt), 2.3, Stroke::new(1.3_f32, Color32::GRAY));
                }
            }
        }
        if self.show_normals_and_edges || self.show_folds_and_splits {
            self.paint_outline(&painter, camera, rect, engine);
        }
    }

    fn paint_outline(self, painter: &Painter, camera: &CanvasCamera, rect: Rect, engine: &Engine) {
        let screen = |xy| camera.page_to_screen(xy, rect);
        let trace = engine.diagnostics();
        if trace.at_limit {
            painter.text(
                rect.right_top() + egui::vec2(-8., 10.),
                egui::Align2::RIGHT_TOP,
                "Outline preview at capacity",
                egui::FontId::monospace(12.),
                VIOLET,
            );
        }
        // Keep paired nodes legible at low zoom. Only the displayed normals
        // are thinned, never the geometry, split locations or fold detection.
        let span = trace
            .outline
            .edges
            .last()
            .map_or(0., |edge| edge.arc_length);
        let spacing = (10.0 / f64::from(camera.zoom)).max(span / 240.);
        let mut next_arc = 0.0;
        for edge in &trace.outline.edges {
            let center = screen(edge.center.to_f32_array());
            if !rect
                .expand(edge.radius as f32 * camera.zoom + 4.)
                .contains(center)
            {
                continue;
            }
            if self.show_normals_and_edges && edge.arc_length >= next_arc {
                next_arc = edge.arc_length + spacing;
                for (node, color) in [(edge.left, LEFT), (edge.right, RIGHT)] {
                    let p = screen(node.to_f32_array());
                    painter.line_segment([center, p], Stroke::new(1.0_f32, color));
                    painter.circle_filled(p, 1.5, color);
                }
            }
            if self.show_folds_and_splits && repaired(edge) {
                painter.circle_stroke(center, 4., Stroke::new(1.3_f32, VIOLET));
            }
        }
        if self.show_folds_and_splits {
            for disc in &trace.outline.turn_discs {
                painter.circle_stroke(
                    screen(disc.center.to_f32_array()),
                    (disc.radius as f32 * camera.zoom).max(3.),
                    Stroke::new(1.0_f32, VIOLET),
                );
            }
            for &split in &trace.splits {
                let center = screen(split);
                let diamond = [[0., -6.], [6., 0.], [0., 6.], [-6., 0.]]
                    .map(|d| center + egui::Vec2::from(d));
                painter.add(Shape::convex_polygon(
                    diamond.to_vec(),
                    VIOLET,
                    Stroke::new(1.0_f32, Color32::WHITE),
                ));
            }
            painter.text(
                rect.left_bottom() + egui::vec2(10., -10.),
                egui::Align2::LEFT_BOTTOM,
                format!(
                    "Trim {}   Patch {}   Splits ({:.0}°) {}",
                    trace.outline.trimmed_count,
                    trace.outline.patched_count,
                    engine.pipeline.options().outline.split_angle_deg,
                    trace.splits.len()
                ),
                egui::FontId::monospace(12.),
                VIOLET,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replay_aabbs_follow_the_engine_without_requiring_a_page() {
        let mut engine = Engine::new(&crate::inspector_panel::Inspector::default());
        let recording =
            ink_math::generate_synthetic_suite(ink_math::DEFAULT_SYNTHETIC_SEED).remove(0);
        for event in &recording.events {
            engine.feed(event).unwrap();
        }
        let ctx = egui::Context::default();
        let flags = DebugOverlayFlags {
            show_rtree_aabbs: true,
            ..Default::default()
        };
        let out = ctx.run(egui::RawInput::default(), |ctx| {
            flags.paint(
                &ctx.layer_painter(egui::LayerId::background()),
                &CanvasCamera::default(),
                ctx.screen_rect(),
                &engine,
            );
        });
        let expected = ink_eraser::index_stroke_chunks(
            1,
            0,
            ink_eraser::EntityKind::Handwriting,
            engine.points(),
        );
        assert_eq!(out.shapes.len(), expected.len());
    }

    #[test]
    fn live_diagnostics_finish_on_the_exact_latest_revision() {
        let mut engine = Engine::new(&crate::inspector_panel::Inspector::default());
        let recording =
            ink_math::generate_synthetic_suite(ink_math::DEFAULT_SYNTHETIC_SEED).remove(0);
        for batch in recording.events.chunks(12) {
            for event in batch {
                engine.feed(event).unwrap();
            }
            let _ = engine.self_intersections();
            if engine.pipeline.state() == ink_math::PipelineState::Active
                && engine.points().len() > 64
            {
                assert!(engine.diagnostics.get().unwrap().borrow().worker.is_some());
            }
        }
        engine.finish().unwrap();
        let reference = Diagnostics::new(engine.points(), engine.pipeline.options());
        assert_eq!(engine.self_intersections(), reference.self_intersections());
        assert_eq!(engine.diagnostics().splits, reference.splits);
        assert_eq!(
            engine.diagnostics.get().unwrap().borrow().revision,
            engine.revision
        );
    }

    use ink_math::InkPipelineOptions;

    #[test]
    fn dense_normals_remain_bounded_in_screen_space() {
        let engine = {
            let mut engine = Engine::new(&crate::inspector_panel::Inspector::engine_b());
            let stroke =
                ink_math::generate_synthetic_suite(ink_math::DEFAULT_SYNTHETIC_SEED).remove(0);
            for event in &stroke.events {
                engine.feed(event).unwrap();
            }
            engine.finish().unwrap();
            engine
        };
        let flags = DebugOverlayFlags {
            show_normals_and_edges: true,
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let clip = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600., 1000.));
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(clip),
                ..Default::default()
            },
            |ctx| {
                let painter = ctx.layer_painter(egui::LayerId::background());
                flags.paint(&painter, &CanvasCamera::default(), clip, &engine);
            },
        );
        assert!(
            (4..=1024).contains(&output.shapes.len()),
            "{} shapes",
            output.shapes.len()
        );
    }

    #[test]
    fn ribbon_diagnostics_are_derived_from_geometry() {
        let mut options = InkPipelineOptions::default();
        let points = [(0., 0.), (10., 0.), (10., 2.), (0., 2.)].map(|(x, y)| StrokePoint {
            x,
            y,
            width: 14.,
            ..StrokePoint::default()
        });
        options.centerline.curve = ink_math::CentreLineCurve::Lines;
        let sharp = Diagnostics::new(&points, &options);
        assert_eq!(sharp.splits, [[10., 0.], [10., 2.]]);
        options.centerline.curve = ink_math::CentreLineCurve::CatmullRom;
        options.outline.splits_turns = false;
        let trace = Diagnostics::new(&points, &options);
        assert!(trace.outline.trimmed_count > 0);
        assert!(trace.outline.edges.iter().any(repaired));
        assert_eq!(intersections(&[[0., 0.], [2., 2.], [2., 0.], [0., 2.]]), 1);
    }

    #[test]
    fn kept_mask_uses_accumulated_time_and_distinguishes_pending() {
        let pt = StrokePoint {
            dt_micros: 10,
            ..StrokePoint::default()
        };
        let second_kept = StrokePoint {
            dt_micros: 20,
            ..pt
        };
        let mask = kept_mask(&[pt; 4], &[pt, second_kept]);
        assert_eq!(mask, vec![true, false, true]);
    }
}
