//! Precision vector polygon slicing (`i_overlay`), eraser capsule construction,
//! ribbon outline synthesis, and polyline capsule splitting.
//!
//! All boolean operations use `i_overlay 1.10.0` with `FillRule::NonZero`,
//! `FIXED_POINT_SCALE = 100.0` (`0.01 pt` resolution), and an overflow-safe
//! `i64` -> local-origin `IntPoint(i32)` projection bounded within
//! `[-500_000_000, +500_000_000]`.

use core::f64::consts::{FRAC_PI_2, PI, TAU};

use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay::{Overlay, ShapeType};
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::i_float::int::point::IntPoint;
use ink_contracts::StrokePoint;

/// Fixed-point coordinate scale (`0.01 pt` resolution, matching `CONTRACTS.md` & Spec 02).
pub const FIXED_POINT_SCALE: f64 = 100.0;

/// Minimum surviving polygon net area in `pt²`; smaller sliver artifacts are discarded.
pub const MIN_SLIVER_AREA_PT2: f64 = 0.05;

/// Minimum total area delta in `pt²` that flags an eraser intersection.
pub const INTERSECTION_AREA_EPS_PT2: f64 = 1.0e-3;

/// Squared segment length threshold (`pt²`) below which an eraser stroke segment is treated
/// as degenerate and converted to a 16-vertex circle centered at `p1`.
pub const DEGENERATE_SEGMENT_SQ_PT2: f64 = 1.0;

/// Safe local `IntPoint` coordinate bound so `i32` differences and `i64` cross products inside
/// `i_overlay` can never overflow (even with debug arithmetic checks enabled).
const MAX_LOCAL_COORD_I64: i64 = 500_000_000;

/// Maximum absolute scaled coordinate (`|x * FIXED_POINT_SCALE|`) accepted for exact `i64`
/// projection without overflow or loss of integer precision in `f64`.
const MAX_SAFE_SCALED_F64: f64 = 1.0e15;

/// Maximum absolute input coordinate in page points before fixed-point scaling.
const MAX_SAFE_COORD_PT: f64 = MAX_SAFE_SCALED_F64 / FIXED_POINT_SCALE;

/// Vertex count for a degenerate circular eraser capsule.
const CIRCLE_VERTICES: usize = 16;

/// Vertex count per semicircle for a stadium eraser capsule (`8 + 8 = 16` vertices).
const SEMICIRCLE_VERTICES: usize = 8;

/// Parameter epsilon for segment-capsule intersection intervals.
const PARAM_EPS: f64 = 1.0e-9;

/// A closed vector polygon shape with a CCW outer boundary and optional CW interior holes.
#[derive(Clone, Debug, PartialEq)]
pub struct SlicedPolygonShape {
    /// Outer boundary ring in counter-clockwise (CCW) winding order (positive signed area).
    pub outer: Vec<[f32; 2]>,
    /// Interior hole rings in clockwise (CW) winding order (negative signed area).
    pub holes: Vec<Vec<[f32; 2]>>,
}

/// Computes the signed shoelace area of a closed 2D ring in `pt²`.
///
/// Positive values indicate counter-clockwise (CCW) winding; negative values indicate
/// clockwise (CW) winding. Returns `0.0` for degenerate rings (`< 3` vertices) or rings
/// containing any non-finite coordinate.
#[must_use]
pub fn signed_area_ring(ring: &[[f32; 2]]) -> f64 {
    let Some((&[x0, y0], rest)) = ring.split_first() else {
        return 0.0;
    };
    if ring.len() < 3 || !x0.is_finite() || !y0.is_finite() {
        return 0.0;
    }

    let ox = f64::from(x0);
    let oy = f64::from(y0);
    let mut prev_x = 0.0_f64;
    let mut prev_y = 0.0_f64;
    let mut twice_area = 0.0_f64;

    for &[px, py] in rest {
        if !px.is_finite() || !py.is_finite() {
            return 0.0;
        }
        let cur_x = f64::from(px) - ox;
        let cur_y = f64::from(py) - oy;
        twice_area += prev_x * cur_y - cur_x * prev_y;
        prev_x = cur_x;
        prev_y = cur_y;
    }

    // Closing edge back to origin `(0.0, 0.0)` contributes `0.0`.
    let area = 0.5 * twice_area;
    if area.is_finite() {
        area
    } else {
        0.0
    }
}

impl SlicedPolygonShape {
    /// Computes the signed shoelace area of a closed 2D ring in `pt²`.
    #[must_use]
    pub fn signed_area_ring(ring: &[[f32; 2]]) -> f64 {
        signed_area_ring(ring)
    }

    /// Computes the non-negative net area of this shape (`|outer| - sum(|holes|)`), in `pt²`.
    #[must_use]
    pub fn net_area(&self) -> f64 {
        let outer_area = signed_area_ring(&self.outer).abs();
        let holes_area: f64 = self
            .holes
            .iter()
            .map(|hole| signed_area_ring(hole).abs())
            .sum();
        let net = outer_area - holes_area;
        if net.is_finite() && net > 0.0 {
            net
        } else {
            0.0
        }
    }

    /// Computes the axis-aligned bounding box `([min_x, min_y], [max_x, max_y])` of this shape.
    ///
    /// Returns `None` if `outer` is empty or any vertex contains a non-finite coordinate.
    #[must_use]
    pub fn aabb(&self) -> Option<([f32; 2], [f32; 2])> {
        let (mut min_pt, mut max_pt) = ring_aabb(&self.outer)?;
        for hole in &self.holes {
            if let Some((h_min, h_max)) = ring_aabb(hole) {
                min_pt = [min_pt[0].min(h_min[0]), min_pt[1].min(h_min[1])];
                max_pt = [max_pt[0].max(h_max[0]), max_pt[1].max(h_max[1])];
            } else if !hole.is_empty() {
                return None;
            }
        }
        Some((min_pt, max_pt))
    }

    /// Returns `true` if the outer ring and all holes are finite, non-degenerate, and yield a
    /// strictly positive net area.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        if self.outer.len() < 3 || !ring_all_finite(&self.outer) {
            return false;
        }
        if signed_area_ring(&self.outer).abs() <= 0.0 {
            return false;
        }
        for hole in &self.holes {
            if hole.len() < 3 || !ring_all_finite(hole) || signed_area_ring(hole).abs() <= 0.0 {
                return false;
            }
        }
        self.net_area() > 0.0
    }
}

/// Builds a closed CCW eraser capsule polygon sweeping from `p0` to `p1` with radius `radius_pt`.
///
/// - When `‖p1 - p0‖² <= DEGENERATE_SEGMENT_SQ_PT2` (`1.0 pt²`), returns a 16-vertex regular CCW
///   circle centered at `p1`.
/// - Otherwise returns a 16-vertex CCW stadium capsule (8 vertices on each end semicircle).
/// - Returns an empty vector if any input coordinate is non-finite or `radius_pt <= 0.0`.
#[must_use]
pub fn build_eraser_capsule(p0: [f32; 2], p1: [f32; 2], radius_pt: f32) -> Vec<[f32; 2]> {
    let [x0, y0] = p0;
    let [x1, y1] = p1;
    if !x0.is_finite()
        || !y0.is_finite()
        || !x1.is_finite()
        || !y1.is_finite()
        || !radius_pt.is_finite()
        || radius_pt <= 0.0
    {
        return Vec::new();
    }

    let dx = f64::from(x1) - f64::from(x0);
    let dy = f64::from(y1) - f64::from(y0);
    let dist_sq = dx * dx + dy * dy;
    if !dist_sq.is_finite() {
        return Vec::new();
    }

    let radius = f64::from(radius_pt);
    if dist_sq <= DEGENERATE_SEGMENT_SQ_PT2 {
        return build_ccw_circle(f64::from(x1), f64::from(y1), radius, CIRCLE_VERTICES);
    }

    let base_angle = dy.atan2(dx);
    let mut ring = Vec::with_capacity(SEMICIRCLE_VERTICES * 2);
    let denom = (SEMICIRCLE_VERTICES.saturating_sub(1)) as f64;

    // Front semicircle centered at p1 sweeping CCW from (base - pi/2) to (base + pi/2).
    let cx1 = f64::from(x1);
    let cy1 = f64::from(y1);
    for idx in 0..SEMICIRCLE_VERTICES {
        let frac = (idx as f64) / denom;
        let angle = base_angle - FRAC_PI_2 + PI * frac;
        let vx = (cx1 + radius * angle.cos()) as f32;
        let vy = (cy1 + radius * angle.sin()) as f32;
        if !vx.is_finite() || !vy.is_finite() {
            return Vec::new();
        }
        ring.push([vx, vy]);
    }

    // Back semicircle centered at p0 sweeping CCW from (base + pi/2) to (base + 3*pi/2).
    let cx0 = f64::from(x0);
    let cy0 = f64::from(y0);
    for idx in 0..SEMICIRCLE_VERTICES {
        let frac = (idx as f64) / denom;
        let angle = base_angle + FRAC_PI_2 + PI * frac;
        let vx = (cx0 + radius * angle.cos()) as f32;
        let vy = (cy0 + radius * angle.sin()) as f32;
        if !vx.is_finite() || !vy.is_finite() {
            return Vec::new();
        }
        ring.push([vx, vy]);
    }

    ring
}

/// Converts a sequence of [`StrokePoint`] samples into a closed CCW ribbon outer polygon.
///
/// - A single valid point (or points collapsing to one location) produces a 16-vertex CCW circle
///   with radius `width * 0.5`.
/// - Two or more distinct valid points produce a closed CCW offset ribbon polygon.
/// - Non-finite points or points with `width <= 0.0` are skipped. Returns `None` if no valid
///   non-degenerate polygon can be formed.
#[must_use]
pub fn stroke_points_to_ribbon_polygon(points: &[StrokePoint]) -> Option<SlicedPolygonShape> {
    let mut cleaned: Vec<([f64; 2], f64)> = Vec::with_capacity(points.len());
    for pt in points {
        if !pt.x.is_finite() || !pt.y.is_finite() || !pt.width.is_finite() || pt.width <= 0.0 {
            continue;
        }
        let pos = [f64::from(pt.x), f64::from(pt.y)];
        let half_w = f64::from(pt.width) * 0.5;
        if let Some(last) = cleaned.last_mut() {
            let dx = pos[0] - last.0[0];
            let dy = pos[1] - last.0[1];
            if dx * dx + dy * dy <= 1.0e-6 {
                if half_w > last.1 {
                    last.1 = half_w;
                }
                continue;
            }
        }
        cleaned.push((pos, half_w));
    }

    let (&([cx, cy], first_r), rest) = cleaned.split_first()?;
    if rest.is_empty() {
        let outer = build_ccw_circle(cx, cy, first_r, CIRCLE_VERTICES);
        let shape = SlicedPolygonShape {
            outer,
            holes: Vec::new(),
        };
        return shape.is_valid().then_some(shape);
    }

    let n = cleaned.len();
    let mut right_side: Vec<[f32; 2]> = Vec::with_capacity(n);
    let mut left_side: Vec<[f32; 2]> = Vec::with_capacity(n);

    // Compute per-segment unit tangents first using windows (zero direct indexing).
    let mut seg_tangents: Vec<[f64; 2]> = Vec::with_capacity(n.saturating_sub(1));
    for pair in cleaned.windows(2) {
        if let [(p0, _), (p1, _)] = pair {
            let dx = p1[0] - p0[0];
            let dy = p1[1] - p0[1];
            let len = dx.hypot(dy);
            if len > 0.0 && len.is_finite() {
                seg_tangents.push([dx / len, dy / len]);
            } else {
                seg_tangents.push([1.0, 0.0]);
            }
        }
    }

    let first_tan = seg_tangents.first().copied().unwrap_or([1.0, 0.0]);
    let last_tan = seg_tangents.last().copied().unwrap_or(first_tan);

    for (idx, &(pos, half_w)) in cleaned.iter().enumerate() {
        let tangent = if idx == 0 {
            first_tan
        } else if idx + 1 == n {
            last_tan
        } else {
            let t_prev = seg_tangents
                .get(idx.saturating_sub(1))
                .copied()
                .unwrap_or(first_tan);
            let t_next = seg_tangents.get(idx).copied().unwrap_or(last_tan);
            let sum_x = t_prev[0] + t_next[0];
            let sum_y = t_prev[1] + t_next[1];
            let sum_len = sum_x.hypot(sum_y);
            if sum_len > 1.0e-6 && sum_len.is_finite() {
                [sum_x / sum_len, sum_y / sum_len]
            } else {
                t_next
            }
        };

        // Left unit normal is (-ty, tx).
        let nx = -tangent[1];
        let ny = tangent[0];

        let rx = (pos[0] - nx * half_w) as f32;
        let ry = (pos[1] - ny * half_w) as f32;
        let lx = (pos[0] + nx * half_w) as f32;
        let ly = (pos[1] + ny * half_w) as f32;
        if !rx.is_finite() || !ry.is_finite() || !lx.is_finite() || !ly.is_finite() {
            return None;
        }
        right_side.push([rx, ry]);
        left_side.push([lx, ly]);
    }

    let mut outer = Vec::with_capacity(n * 2);
    outer.extend_from_slice(&right_side);
    outer.extend(left_side.into_iter().rev());

    let area = signed_area_ring(&outer);
    if !area.is_finite() || area.abs() <= 0.0 {
        return None;
    }
    if area < 0.0 {
        outer.reverse();
    }

    let shape = SlicedPolygonShape {
        outer,
        holes: Vec::new(),
    };
    shape.is_valid().then_some(shape)
}

/// Subtracts `eraser_capsule` from `subject_shapes` using `i_overlay` `OverlayRule::Difference`
/// and `FillRule::NonZero`.
///
/// - Fast-exits with `(false, sanitized_subjects)` when AABBs are disjoint or inputs are
///   degenerate/empty.
/// - Discards surviving sliver artifacts with net area `< MIN_SLIVER_AREA_PT2` (`0.05 pt²`).
/// - Returns `did_intersect = true` when shape count, hole count, total vertex count, or total
///   area (`|A_after - A_before| > INTERSECTION_AREA_EPS_PT2`) changed.
/// - All returned shapes are normalized to `outer` = CCW (positive area) and `holes` = CW
///   (negative area).
#[must_use]
pub fn slice_stroke_polygon(
    subject_shapes: &[SlicedPolygonShape],
    eraser_capsule: &[[f32; 2]],
) -> (bool, Vec<SlicedPolygonShape>) {
    let clean_subjects = sanitize_shapes(subject_shapes);
    if clean_subjects.is_empty() {
        return (false, Vec::new());
    }

    let Some(clean_clip) = sanitize_ring(eraser_capsule, true) else {
        return (false, clean_subjects);
    };

    if !aabbs_overlap_shapes_and_ring(&clean_subjects, &clean_clip) {
        return (false, clean_subjects);
    }

    let Some(proj) = ProjectedOverlay::build(&clean_subjects, &clean_clip) else {
        return (false, clean_subjects);
    };

    let mut overlay = Overlay::new(proj.total_vertex_count());
    for contour in &proj.subject_contours {
        overlay.add_contour(contour, ShapeType::Subject);
    }
    overlay.add_contour(&proj.clip_contour, ShapeType::Clip);

    let graph = overlay.into_graph(FillRule::NonZero);
    let intersect_raw = graph.extract_shapes(OverlayRule::Intersect);
    let intersect_area = proj.raw_shapes_net_area(&intersect_raw);
    if intersect_raw.is_empty() || intersect_area <= INTERSECTION_AREA_EPS_PT2 {
        return (false, clean_subjects);
    }

    let raw_shapes = graph.extract_shapes(OverlayRule::Difference);
    let out_shapes = proj.decode_and_filter_shapes(&raw_shapes);
    (true, out_shapes)
}

/// Partitions `subject_shapes` against `clip_poly` into `(inside_intersect, outside_difference)`
/// for partial lasso clipping.
///
/// Both outputs are normalized (`outer` = CCW, `holes` = CW) and filtered against
/// `MIN_SLIVER_AREA_PT2`.
#[must_use]
pub fn clip_stroke_polygon(
    subject_shapes: &[SlicedPolygonShape],
    clip_poly: &[[f32; 2]],
) -> (Vec<SlicedPolygonShape>, Vec<SlicedPolygonShape>) {
    let clean_subjects = sanitize_shapes(subject_shapes);
    if clean_subjects.is_empty() {
        return (Vec::new(), Vec::new());
    }

    let Some(clean_clip) = sanitize_ring(clip_poly, true) else {
        return (Vec::new(), clean_subjects);
    };

    if !aabbs_overlap_shapes_and_ring(&clean_subjects, &clean_clip) {
        return (Vec::new(), clean_subjects);
    }

    let Some(proj) = ProjectedOverlay::build(&clean_subjects, &clean_clip) else {
        return (Vec::new(), clean_subjects);
    };

    let mut overlay = Overlay::new(proj.total_vertex_count());
    for contour in &proj.subject_contours {
        overlay.add_contour(contour, ShapeType::Subject);
    }
    overlay.add_contour(&proj.clip_contour, ShapeType::Clip);

    let graph = overlay.into_graph(FillRule::NonZero);
    let inside_raw = graph.extract_shapes(OverlayRule::Intersect);
    let outside_raw = graph.extract_shapes(OverlayRule::Difference);

    let inside = proj.decode_and_filter_shapes(&inside_raw);
    let outside = proj.decode_and_filter_shapes(&outside_raw);
    (inside, outside)
}

/// Removes portions of a stroke polyline intersecting the eraser capsule `(p0, p1, radius_pt)`
/// and returns `(did_intersect, surviving_sub_strokes)`.
///
/// Handles single-point strokes, multi-point polylines, and long segments whose endpoints lie
/// outside the capsule while their interior passes through the capsule.
#[must_use]
pub fn slice_stroke_points_by_capsule(
    points: &[StrokePoint],
    p0: [f32; 2],
    p1: [f32; 2],
    radius_pt: f32,
) -> (bool, Vec<Vec<StrokePoint>>) {
    if points.is_empty() {
        return (false, Vec::new());
    }
    let [x0, y0] = p0;
    let [x1, y1] = p1;
    if !x0.is_finite()
        || !y0.is_finite()
        || !x1.is_finite()
        || !y1.is_finite()
        || !radius_pt.is_finite()
        || radius_pt <= 0.0
    {
        return (false, vec![points.to_vec()]);
    }

    let capsule = CapsuleMetric::new(p0, p1, radius_pt);

    if let Some((&first, rest)) = points.split_first() {
        if rest.is_empty() {
            if !first.x.is_finite() || !first.y.is_finite() {
                return (false, Vec::new());
            }
            return if capsule.contains_point(f64::from(first.x), f64::from(first.y)) {
                (true, Vec::new())
            } else {
                (false, vec![vec![first]])
            };
        }
    }

    let mut did_intersect = false;
    let mut pieces: Vec<Vec<StrokePoint>> = Vec::new();
    let mut current: Vec<StrokePoint> = Vec::new();

    for seg in points.windows(2) {
        let [a, b] = match seg {
            [a, b] => [*a, *b],
            _ => continue,
        };
        if !a.x.is_finite() || !a.y.is_finite() || !b.x.is_finite() || !b.y.is_finite() {
            flush_piece(&mut current, &mut pieces);
            continue;
        }

        let hit_interval = capsule.segment_intersection_interval(
            [f64::from(a.x), f64::from(a.y)],
            [f64::from(b.x), f64::from(b.y)],
        );

        match hit_interval {
            None => {
                push_unique_stroke_point(&mut current, a);
                push_unique_stroke_point(&mut current, b);
            }
            Some((t_enter, t_exit)) => {
                // Ignore pure zero-length boundary grazing touches on non-degenerate segments.
                let dx = f64::from(b.x) - f64::from(a.x);
                let dy = f64::from(b.y) - f64::from(a.y);
                let is_zero_len = dx * dx + dy * dy <= 1.0e-12;
                if !is_zero_len && (t_exit - t_enter) <= PARAM_EPS {
                    push_unique_stroke_point(&mut current, a);
                    push_unique_stroke_point(&mut current, b);
                    continue;
                }

                did_intersect = true;

                // Surviving prefix before t_enter.
                if t_enter > PARAM_EPS {
                    push_unique_stroke_point(&mut current, a);
                    let enter_pt = lerp_stroke_point(a, b, t_enter);
                    push_unique_stroke_point(&mut current, enter_pt);
                    flush_piece(&mut current, &mut pieces);
                } else {
                    flush_piece(&mut current, &mut pieces);
                }

                // Surviving suffix after t_exit.
                if t_exit < 1.0 - PARAM_EPS {
                    let mut exit_pt = lerp_stroke_point(a, b, t_exit);
                    exit_pt.dt_micros = 0;
                    let mut tail_b = b;
                    tail_b.dt_micros = (f64::from(b.dt_micros) * (1.0 - t_exit).clamp(0.0, 1.0))
                        .round()
                        .max(0.0) as u32;
                    push_unique_stroke_point(&mut current, exit_pt);
                    push_unique_stroke_point(&mut current, tail_b);
                }
            }
        }
    }

    flush_piece(&mut current, &mut pieces);

    if did_intersect {
        (true, pieces)
    } else {
        (false, vec![points.to_vec()])
    }
}

// ---------------------------------------------------------------------------
// Internal geometry, projection, and normalization helpers
// ---------------------------------------------------------------------------

/// Builds a regular CCW circle with `vertex_count` points centered at `(cx, cy)`.
fn build_ccw_circle(cx: f64, cy: f64, radius: f64, vertex_count: usize) -> Vec<[f32; 2]> {
    if !cx.is_finite()
        || !cy.is_finite()
        || !radius.is_finite()
        || radius <= 0.0
        || vertex_count < 3
    {
        return Vec::new();
    }
    let mut ring = Vec::with_capacity(vertex_count);
    let step = TAU / (vertex_count as f64);
    for idx in 0..vertex_count {
        let theta = (idx as f64) * step;
        let vx = (cx + radius * theta.cos()) as f32;
        let vy = (cy + radius * theta.sin()) as f32;
        if !vx.is_finite() || !vy.is_finite() {
            return Vec::new();
        }
        ring.push([vx, vy]);
    }
    ring
}

fn ring_all_finite(ring: &[[f32; 2]]) -> bool {
    ring.iter().all(|&[x, y]| x.is_finite() && y.is_finite())
}

fn ring_aabb(ring: &[[f32; 2]]) -> Option<([f32; 2], [f32; 2])> {
    let (&[x0, y0], rest) = ring.split_first()?;
    if !x0.is_finite() || !y0.is_finite() {
        return None;
    }
    let mut min_x = x0;
    let mut min_y = y0;
    let mut max_x = x0;
    let mut max_y = y0;
    for &[x, y] in rest {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    Some(([min_x, min_y], [max_x, max_y]))
}

fn sanitize_ring(ring: &[[f32; 2]], want_ccw: bool) -> Option<Vec<[f32; 2]>> {
    if ring.len() < 3 {
        return None;
    }
    for &[x, y] in ring {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        if f64::from(x).abs() > MAX_SAFE_COORD_PT || f64::from(y).abs() > MAX_SAFE_COORD_PT {
            return None;
        }
    }
    let area = signed_area_ring(ring);
    if !area.is_finite() || area.abs() <= 0.0 {
        return None;
    }
    let mut out = ring.to_vec();
    if (want_ccw && area < 0.0) || (!want_ccw && area > 0.0) {
        out.reverse();
    }
    Some(out)
}

fn sanitize_shapes(shapes: &[SlicedPolygonShape]) -> Vec<SlicedPolygonShape> {
    let mut out = Vec::with_capacity(shapes.len());
    for shape in shapes {
        let Some(outer) = sanitize_ring(&shape.outer, true) else {
            continue;
        };
        let mut holes = Vec::with_capacity(shape.holes.len());
        for hole in &shape.holes {
            if let Some(clean_hole) = sanitize_ring(hole, false) {
                holes.push(clean_hole);
            }
        }
        let candidate = SlicedPolygonShape { outer, holes };
        if candidate.net_area() > 0.0 {
            out.push(candidate);
        }
    }
    out
}

fn aabbs_overlap_shapes_and_ring(shapes: &[SlicedPolygonShape], clip: &[[f32; 2]]) -> bool {
    let Some(([c_min_x, c_min_y], [c_max_x, c_max_y])) = ring_aabb(clip) else {
        return false;
    };
    let mut any_overlap = false;
    for shape in shapes {
        if let Some(([s_min_x, s_min_y], [s_max_x, s_max_y])) = shape.aabb() {
            if s_max_x >= c_min_x && c_max_x >= s_min_x && s_max_y >= c_min_y && c_max_y >= s_min_y
            {
                any_overlap = true;
                break;
            }
        }
    }
    any_overlap
}

/// Overflow-armored `i64` -> local-origin `IntPoint(i32)` projection for `i_overlay 1.10.0`.
struct ProjectedOverlay {
    origin_x: i64,
    origin_y: i64,
    divisor: i64,
    subject_contours: Vec<Vec<IntPoint>>,
    clip_contour: Vec<IntPoint>,
}

impl ProjectedOverlay {
    fn build(subjects: &[SlicedPolygonShape], clip: &[[f32; 2]]) -> Option<Self> {
        let mut subj_i64: Vec<(Vec<[i64; 2]>, bool)> = Vec::new();
        for shape in subjects {
            subj_i64.push((ring_to_i64(&shape.outer)?, true));
            for hole in &shape.holes {
                subj_i64.push((ring_to_i64(hole)?, false));
            }
        }
        let clip_i64 = ring_to_i64(clip)?;

        let mut min_x = i64::MAX;
        let mut max_x = i64::MIN;
        let mut min_y = i64::MAX;
        let mut max_y = i64::MIN;

        for ring in subj_i64
            .iter()
            .map(|(ring, _)| ring)
            .chain(core::iter::once(&clip_i64))
        {
            for &[x, y] in ring {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }

        if min_x > max_x || min_y > max_y {
            return None;
        }

        // Overflow-safe midpoint computation.
        let origin_x = min_x + (max_x - min_x) / 2;
        let origin_y = min_y + (max_y - min_y) / 2;

        let half_span_x = (max_x - origin_x).abs().max((origin_x - min_x).abs());
        let half_span_y = (max_y - origin_y).abs().max((origin_y - min_y).abs());
        let max_local_abs = half_span_x.max(half_span_y);

        let divisor = if max_local_abs > MAX_LOCAL_COORD_I64 {
            (max_local_abs / MAX_LOCAL_COORD_I64) + 1
        } else {
            1
        };

        let mut subject_contours = Vec::with_capacity(subj_i64.len());
        for (ring, is_outer) in &subj_i64 {
            let projected = project_ring_to_int(ring, origin_x, origin_y, divisor)?;
            if *is_outer && divisor > 1 && twice_signed_area_int_ring(&projected) == 0 {
                // Downscaling collapsed a thin wide-span outer contour to zero area; abort
                // safely so the caller preserves the original geometry without ink loss.
                return None;
            }
            if projected.len() >= 3 {
                subject_contours.push(projected);
            }
        }
        let clip_contour = project_ring_to_int(&clip_i64, origin_x, origin_y, divisor)?;
        if subject_contours.is_empty() || clip_contour.len() < 3 {
            return None;
        }

        Some(Self {
            origin_x,
            origin_y,
            divisor,
            subject_contours,
            clip_contour,
        })
    }

    fn total_vertex_count(&self) -> usize {
        self.subject_contours.iter().map(Vec::len).sum::<usize>() + self.clip_contour.len()
    }

    fn decode_point(&self, pt: IntPoint) -> Option<[f32; 2]> {
        let gx = self
            .origin_x
            .checked_add(i64::from(pt.x).checked_mul(self.divisor)?)?;
        let gy = self
            .origin_y
            .checked_add(i64::from(pt.y).checked_mul(self.divisor)?)?;
        let fx = (gx as f64 / FIXED_POINT_SCALE) as f32;
        let fy = (gy as f64 / FIXED_POINT_SCALE) as f32;
        if fx.is_finite() && fy.is_finite() {
            Some([fx, fy])
        } else {
            None
        }
    }

    fn decode_ring(&self, contour: &[IntPoint], want_ccw: bool) -> Option<Vec<[f32; 2]>> {
        if contour.len() < 3 {
            return None;
        }
        let mut pts = Vec::with_capacity(contour.len());
        for &pt in contour {
            pts.push(self.decode_point(pt)?);
        }
        let area = signed_area_ring(&pts);
        if !area.is_finite() || area.abs() <= 0.0 {
            return None;
        }
        if (want_ccw && area < 0.0) || (!want_ccw && area > 0.0) {
            pts.reverse();
        }
        Some(pts)
    }

    fn raw_shapes_net_area(&self, raw_shapes: &[Vec<Vec<IntPoint>>]) -> f64 {
        let mut total = 0.0_f64;
        for shape in raw_shapes {
            let Some((raw_outer, raw_holes)) = shape.split_first() else {
                continue;
            };
            let Some(outer) = self.decode_ring(raw_outer, true) else {
                continue;
            };
            let outer_area = signed_area_ring(&outer).abs();
            let holes_area: f64 = raw_holes
                .iter()
                .filter_map(|raw_hole| self.decode_ring(raw_hole, false))
                .map(|hole| signed_area_ring(&hole).abs())
                .sum();
            let net = (outer_area - holes_area).max(0.0);
            if net.is_finite() {
                total += net;
            }
        }
        total
    }

    fn decode_and_filter_shapes(
        &self,
        raw_shapes: &[Vec<Vec<IntPoint>>],
    ) -> Vec<SlicedPolygonShape> {
        let mut results = Vec::with_capacity(raw_shapes.len());
        for shape in raw_shapes {
            let Some((raw_outer, raw_holes)) = shape.split_first() else {
                continue;
            };
            let Some(outer) = self.decode_ring(raw_outer, true) else {
                continue;
            };
            let mut holes = Vec::with_capacity(raw_holes.len());
            for raw_hole in raw_holes {
                if let Some(hole) = self.decode_ring(raw_hole, false) {
                    if signed_area_ring(&hole).abs() >= MIN_SLIVER_AREA_PT2 {
                        holes.push(hole);
                    }
                }
            }
            let decoded = SlicedPolygonShape { outer, holes };
            if decoded.net_area() >= MIN_SLIVER_AREA_PT2 && decoded.is_valid() {
                results.push(decoded);
            }
        }
        results
    }
}

fn twice_signed_area_int_ring(ring: &[IntPoint]) -> i128 {
    let Some((&first, rest)) = ring.split_first() else {
        return 0;
    };
    if ring.len() < 3 {
        return 0;
    }
    let ox = i128::from(first.x);
    let oy = i128::from(first.y);
    let mut prev_x = 0_i128;
    let mut prev_y = 0_i128;
    let mut twice = 0_i128;
    for &pt in rest {
        let cur_x = i128::from(pt.x) - ox;
        let cur_y = i128::from(pt.y) - oy;
        twice += prev_x * cur_y - cur_x * prev_y;
        prev_x = cur_x;
        prev_y = cur_y;
    }
    twice
}

fn ring_to_i64(ring: &[[f32; 2]]) -> Option<Vec<[i64; 2]>> {
    let mut out = Vec::with_capacity(ring.len());
    for &[x, y] in ring {
        let sx = (f64::from(x) * FIXED_POINT_SCALE).round();
        let sy = (f64::from(y) * FIXED_POINT_SCALE).round();
        if !sx.is_finite()
            || !sy.is_finite()
            || sx.abs() > MAX_SAFE_SCALED_F64
            || sy.abs() > MAX_SAFE_SCALED_F64
        {
            return None;
        }
        out.push([sx as i64, sy as i64]);
    }
    Some(out)
}

fn project_ring_to_int(
    ring: &[[i64; 2]],
    origin_x: i64,
    origin_y: i64,
    divisor: i64,
) -> Option<Vec<IntPoint>> {
    let mut out = Vec::with_capacity(ring.len());
    for &[gx, gy] in ring {
        let lx = (gx - origin_x) / divisor;
        let ly = (gy - origin_y) / divisor;
        let clamped_x = lx.clamp(-MAX_LOCAL_COORD_I64, MAX_LOCAL_COORD_I64);
        let clamped_y = ly.clamp(-MAX_LOCAL_COORD_I64, MAX_LOCAL_COORD_I64);
        let ix = i32::try_from(clamped_x).ok()?;
        let iy = i32::try_from(clamped_y).ok()?;
        out.push(IntPoint::new(ix, iy));
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// Analytic 2D capsule-segment intersection for StrokePoint polyline slicing
// ---------------------------------------------------------------------------

struct CapsuleMetric {
    p0: [f64; 2],
    p1: [f64; 2],
    radius: f64,
    radius_sq: f64,
    degenerate_circle: bool,
    seg_len: f64,
    axis: [f64; 2],
    normal: [f64; 2],
}

impl CapsuleMetric {
    fn new(p0: [f32; 2], p1: [f32; 2], radius_pt: f32) -> Self {
        let a = [f64::from(p0[0]), f64::from(p0[1])];
        let b = [f64::from(p1[0]), f64::from(p1[1])];
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let dist_sq = dx * dx + dy * dy;
        let radius = f64::from(radius_pt);
        let radius_sq = radius * radius;
        let degenerate_circle = dist_sq <= DEGENERATE_SEGMENT_SQ_PT2;
        let seg_len = if degenerate_circle {
            0.0
        } else {
            dist_sq.sqrt()
        };
        let axis = if seg_len > 0.0 {
            [dx / seg_len, dy / seg_len]
        } else {
            [1.0, 0.0]
        };
        let normal = [-axis[1], axis[0]];
        Self {
            p0: a,
            p1: b,
            radius,
            radius_sq,
            degenerate_circle,
            seg_len,
            axis,
            normal,
        }
    }

    fn contains_point(&self, x: f64, y: f64) -> bool {
        if self.degenerate_circle {
            let dx = x - self.p1[0];
            let dy = y - self.p1[1];
            return dx * dx + dy * dy <= self.radius_sq;
        }
        let vx = x - self.p0[0];
        let vy = y - self.p0[1];
        let proj = (vx * self.axis[0] + vy * self.axis[1]).clamp(0.0, self.seg_len);
        let cx = self.p0[0] + self.axis[0] * proj;
        let cy = self.p0[1] + self.axis[1] * proj;
        let dx = x - cx;
        let dy = y - cy;
        dx * dx + dy * dy <= self.radius_sq
    }

    /// Returns the closed interval `[t_enter, t_exit] ⊆ [0.0, 1.0]` along segment `a -> b`
    /// where the segment lies inside or on the boundary of this capsule.
    fn segment_intersection_interval(&self, a: [f64; 2], b: [f64; 2]) -> Option<(f64, f64)> {
        if self.degenerate_circle {
            return segment_disk_interval(a, b, self.p1, self.radius_sq);
        }

        let mut merged: Option<(f64, f64)> = None;
        for interval in [
            segment_disk_interval(a, b, self.p0, self.radius_sq),
            segment_disk_interval(a, b, self.p1, self.radius_sq),
            self.segment_body_rect_interval(a, b),
        ]
        .into_iter()
        .flatten()
        {
            merged = Some(match merged {
                None => interval,
                Some((lo, hi)) => (lo.min(interval.0), hi.max(interval.1)),
            });
        }
        merged
    }

    fn segment_body_rect_interval(&self, a: [f64; 2], b: [f64; 2]) -> Option<(f64, f64)> {
        let rel_a = [a[0] - self.p0[0], a[1] - self.p0[1]];
        let rel_b = [b[0] - self.p0[0], b[1] - self.p0[1]];

        let u0 = rel_a[0] * self.axis[0] + rel_a[1] * self.axis[1];
        let u1 = rel_b[0] * self.axis[0] + rel_b[1] * self.axis[1];
        let v0 = rel_a[0] * self.normal[0] + rel_a[1] * self.normal[1];
        let v1 = rel_b[0] * self.normal[0] + rel_b[1] * self.normal[1];

        let (t0, t1) = clip_linear_slab(u0, u1 - u0, 0.0, self.seg_len, 0.0, 1.0)?;
        clip_linear_slab(v0, v1 - v0, -self.radius, self.radius, t0, t1)
    }
}

fn segment_disk_interval(
    a: [f64; 2],
    b: [f64; 2],
    center: [f64; 2],
    radius_sq: f64,
) -> Option<(f64, f64)> {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let fx = a[0] - center[0];
    let fy = a[1] - center[1];

    let qa = dx * dx + dy * dy;
    let qc = fx * fx + fy * fy - radius_sq;

    if qa <= 1.0e-18 {
        return (qc <= 0.0).then_some((0.0, 1.0));
    }

    let qb = 2.0 * (fx * dx + fy * dy);
    let disc = qb * qb - 4.0 * qa * qc;
    if disc < 0.0 || !disc.is_finite() {
        return None;
    }

    let sqrt_disc = disc.sqrt();
    let inv_2a = 0.5 / qa;
    let r0 = (-qb - sqrt_disc) * inv_2a;
    let r1 = (-qb + sqrt_disc) * inv_2a;
    let lo = r0.min(r1).max(0.0);
    let hi = r0.max(r1).min(1.0);
    (lo <= hi).then_some((lo, hi))
}

fn clip_linear_slab(
    val0: f64,
    delta: f64,
    slab_min: f64,
    slab_max: f64,
    t_min: f64,
    t_max: f64,
) -> Option<(f64, f64)> {
    if delta.abs() <= 1.0e-15 {
        return (val0 >= slab_min && val0 <= slab_max).then_some((t_min, t_max));
    }
    let inv_d = 1.0 / delta;
    let a = (slab_min - val0) * inv_d;
    let b = (slab_max - val0) * inv_d;
    let lo = t_min.max(a.min(b));
    let hi = t_max.min(a.max(b));
    (lo <= hi).then_some((lo, hi))
}

fn lerp_stroke_point(a: StrokePoint, b: StrokePoint, t: f64) -> StrokePoint {
    let clamped = t.clamp(0.0, 1.0);
    let inv = 1.0 - clamped;
    StrokePoint {
        x: (f64::from(a.x) * inv + f64::from(b.x) * clamped) as f32,
        y: (f64::from(a.y) * inv + f64::from(b.y) * clamped) as f32,
        width: (f64::from(a.width) * inv + f64::from(b.width) * clamped) as f32,
        force: (f64::from(a.force) * inv + f64::from(b.force) * clamped) as f32,
        tilt_packed: if clamped < 0.5 {
            a.tilt_packed
        } else {
            b.tilt_packed
        },
        dt_micros: (f64::from(b.dt_micros) * clamped).round().max(0.0) as u32,
    }
}

fn push_unique_stroke_point(dst: &mut Vec<StrokePoint>, pt: StrokePoint) {
    if let Some(last) = dst.last() {
        let dx = f64::from(pt.x) - f64::from(last.x);
        let dy = f64::from(pt.y) - f64::from(last.y);
        if dx * dx + dy * dy <= 1.0e-8 {
            return;
        }
    }
    dst.push(pt);
}

fn flush_piece(current: &mut Vec<StrokePoint>, pieces: &mut Vec<Vec<StrokePoint>>) {
    if current.len() >= 2 {
        pieces.push(core::mem::take(current));
    } else {
        current.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: f32, y: f32, width: f32) -> StrokePoint {
        StrokePoint {
            x,
            y,
            width,
            force: 0.5,
            tilt_packed: 0,
            dt_micros: 4_167,
        }
    }

    fn rect_ccw(x0: f32, y0: f32, x1: f32, y1: f32) -> SlicedPolygonShape {
        SlicedPolygonShape {
            outer: vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]],
            holes: Vec::new(),
        }
    }

    #[test]
    fn capsule_degenerate_segment_produces_16_vertex_ccw_circle() {
        let cap = build_eraser_capsule([50.0, 50.0], [50.5, 50.5], 10.0);
        assert_eq!(cap.len(), 16);
        let area = signed_area_ring(&cap);
        assert!(area > 0.0, "capsule must be CCW, got area={area}");
        let expected = core::f64::consts::PI * 100.0;
        assert!(
            (area - expected).abs() / expected < 0.05,
            "16-gon area {area} should approximate circle area {expected}"
        );
    }

    #[test]
    fn capsule_stadium_produces_ccw_polygon() {
        let cap = build_eraser_capsule([10.0, 20.0], [60.0, 20.0], 8.0);
        assert_eq!(cap.len(), 16);
        let area = signed_area_ring(&cap);
        let expected = 50.0 * 16.0 + core::f64::consts::PI * 64.0;
        assert!(area > 0.0);
        assert!(
            (area - expected).abs() / expected < 0.03,
            "stadium area {area} vs expected {expected}"
        );
    }

    #[test]
    fn capsule_invalid_inputs_return_empty() {
        assert_eq!(build_eraser_capsule([0.0, 0.0], [10.0, 0.0], 0.0).len(), 0);
        assert_eq!(build_eraser_capsule([0.0, 0.0], [10.0, 0.0], -5.0).len(), 0);
        assert_eq!(
            build_eraser_capsule([f32::NAN, 0.0], [10.0, 0.0], 5.0).len(),
            0
        );
        assert_eq!(
            build_eraser_capsule([0.0, 0.0], [f32::INFINITY, 0.0], 5.0).len(),
            0
        );
    }

    #[test]
    fn ribbon_polygon_horizontal_strip_and_single_point() {
        let strip = stroke_points_to_ribbon_polygon(&[pt(0.0, 50.0, 8.0), pt(100.0, 50.0, 8.0)])
            .expect("horizontal strip should produce valid ribbon");
        assert!(strip.is_valid());
        assert!(signed_area_ring(&strip.outer) > 0.0);
        assert!((strip.net_area() - 800.0).abs() < 1.0);

        let dot = stroke_points_to_ribbon_polygon(&[pt(25.0, 30.0, 12.0)])
            .expect("single point should produce circle");
        assert!(dot.is_valid());
        assert_eq!(dot.outer.len(), 16);
        assert!(signed_area_ring(&dot.outer) > 0.0);
    }

    #[test]
    fn precision_slice_splits_horizontal_strip_into_two_islands() {
        let strip = stroke_points_to_ribbon_polygon(&[pt(0.0, 50.0, 8.0), pt(100.0, 50.0, 8.0)])
            .expect("strip");
        let eraser = build_eraser_capsule([50.0, 0.0], [50.0, 100.0], 10.0);
        let (did_intersect, pieces) = slice_stroke_polygon(&[strip], &eraser);
        assert!(did_intersect);
        assert_eq!(pieces.len(), 2, "expected 2 islands, got {}", pieces.len());
        let total_area: f64 = pieces.iter().map(SlicedPolygonShape::net_area).sum();
        for shape in &pieces {
            assert!(shape.is_valid());
            assert!(signed_area_ring(&shape.outer) > 0.0);
            assert_eq!(shape.holes.len(), 0);
        }
        assert!(
            (total_area - 640.0).abs() / 640.0 < 0.01,
            "total_area={total_area}, expected ~640.0"
        );
    }

    #[test]
    fn precision_slice_punches_hole_in_wide_stroke() {
        let wide = stroke_points_to_ribbon_polygon(&[pt(0.0, 50.0, 40.0), pt(100.0, 50.0, 40.0)])
            .expect("wide strip");
        let eraser = build_eraser_capsule([50.0, 50.0], [50.0, 50.0], 6.0);
        let (did_intersect, pieces) = slice_stroke_polygon(&[wide], &eraser);
        assert!(did_intersect);
        assert_eq!(pieces.len(), 1);
        let shape = &pieces[0];
        assert!(shape.is_valid());
        assert!(signed_area_ring(&shape.outer) > 0.0, "outer must be CCW");
        assert_eq!(shape.holes.len(), 1, "expected exactly 1 hole");
        assert!(signed_area_ring(&shape.holes[0]) < 0.0, "hole must be CW");
    }

    #[test]
    fn precision_slice_preserves_existing_hole_and_punches_second_hole() {
        let wide = rect_ccw(0.0, 0.0, 200.0, 60.0);
        let eraser1 = build_eraser_capsule([50.0, 30.0], [50.0, 30.0], 6.0);
        let (hit1, after1) = slice_stroke_polygon(&[wide], &eraser1);
        assert!(hit1);
        assert_eq!(after1.len(), 1);
        assert_eq!(after1[0].holes.len(), 1);

        let eraser2 = build_eraser_capsule([150.0, 30.0], [150.0, 30.0], 6.0);
        let (hit2, after2) = slice_stroke_polygon(&after1, &eraser2);
        assert!(hit2);
        assert_eq!(after2.len(), 1);
        assert_eq!(after2[0].holes.len(), 2);
        for hole in &after2[0].holes {
            assert!(signed_area_ring(hole) < 0.0);
        }
    }

    #[test]
    fn precision_slice_disjoint_aabb_fast_exit() {
        let shape = rect_ccw(0.0, 0.0, 50.0, 20.0);
        let eraser = build_eraser_capsule([200.0, 200.0], [210.0, 200.0], 5.0);
        let (did_intersect, out) = slice_stroke_polygon(core::slice::from_ref(&shape), &eraser);
        assert!(!did_intersect);
        assert_eq!(out, vec![shape]);
    }

    #[test]
    fn precision_slice_overflow_armor_large_coordinates_and_huge_span() {
        let offset = 1.0e7_f32;
        let far_rect = rect_ccw(offset, offset, offset + 100.0, offset + 40.0);
        let far_eraser = build_eraser_capsule(
            [offset + 50.0, offset + 20.0],
            [offset + 50.0, offset + 20.0],
            6.0,
        );
        let (hit, out) = slice_stroke_polygon(&[far_rect], &far_eraser);
        assert!(hit);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].holes.len(), 1);

        let huge_rect = rect_ccw(-1.0e9, -1.0e9, 1.0e9, 1.0e9);
        let huge_clip = build_eraser_capsule([0.0, -5.0e8], [0.0, 5.0e8], 1.0e8);
        let (_, huge_out) = slice_stroke_polygon(&[huge_rect], &huge_clip);
        for s in &huge_out {
            assert!(s.is_valid());
            assert!(s.net_area().is_finite());
        }
    }

    #[test]
    fn clip_stroke_polygon_partitions_inside_and_outside() {
        let subject = rect_ccw(0.0, 0.0, 100.0, 20.0);
        let clip = vec![[30.0, -10.0], [70.0, -10.0], [70.0, 30.0], [30.0, 30.0]];
        let (inside, outside) = clip_stroke_polygon(&[subject], &clip);
        let in_area: f64 = inside.iter().map(SlicedPolygonShape::net_area).sum();
        let out_area: f64 = outside.iter().map(SlicedPolygonShape::net_area).sum();
        assert!((in_area - 800.0).abs() < 1.0, "inside={in_area}");
        assert!((out_area - 1200.0).abs() < 1.0, "outside={out_area}");
        assert_eq!(inside.len(), 1);
        assert_eq!(outside.len(), 2);
    }

    #[test]
    fn slice_stroke_points_splits_two_point_and_dense_strokes() {
        let two_pt = [
            StrokePoint {
                dt_micros: 0,
                ..pt(0.0, 50.0, 8.0)
            },
            StrokePoint {
                dt_micros: 10_000,
                ..pt(100.0, 50.0, 8.0)
            },
        ];
        let (hit, parts) =
            slice_stroke_points_by_capsule(&two_pt, [50.0, 0.0], [50.0, 100.0], 10.0);
        assert!(hit);
        assert_eq!(parts.len(), 2);
        assert!((parts[0][0].x - 0.0).abs() < 1e-3);
        assert!((parts[0][1].x - 40.0).abs() < 1e-3);
        assert_eq!(parts[0][0].dt_micros, 0);
        assert_eq!(parts[0][1].dt_micros, 4_000);
        assert!((parts[1][0].x - 60.0).abs() < 1e-3);
        assert!((parts[1][1].x - 100.0).abs() < 1e-3);
        assert_eq!(parts[1][0].dt_micros, 0);
        assert_eq!(parts[1][1].dt_micros, 4_000);

        let dense: Vec<StrokePoint> = (0..=10).map(|i| pt((i * 10) as f32, 50.0, 8.0)).collect();
        let (dense_hit, dense_parts) =
            slice_stroke_points_by_capsule(&dense, [50.0, 0.0], [50.0, 100.0], 10.0);
        assert!(dense_hit);
        assert_eq!(dense_parts.len(), 2);
        assert_eq!(dense_parts[0].len(), 5);
        assert_eq!(dense_parts[1].len(), 5);

        let (miss_hit, miss_parts) =
            slice_stroke_points_by_capsule(&two_pt, [50.0, 200.0], [60.0, 200.0], 10.0);
        assert!(!miss_hit);
        assert_eq!(miss_parts.len(), 1);
        assert_eq!(miss_parts[0].len(), 2);

        let (all_hit, all_parts) =
            slice_stroke_points_by_capsule(&two_pt, [50.0, 50.0], [50.0, 50.0], 100.0);
        assert!(all_hit);
        assert_eq!(all_parts.len(), 0);
    }

    #[test]
    fn precision_slice_normalizes_inverted_input_winding_and_filters_slivers() {
        // CW outer + CCW hole input should still behave identically under FillRule::NonZero.
        let cw_outer = vec![[0.0, 0.0], [0.0, 40.0], [100.0, 40.0], [100.0, 0.0]];
        let ccw_hole = vec![[20.0, 15.0], [30.0, 15.0], [30.0, 25.0], [20.0, 25.0]];
        let inverted = SlicedPolygonShape {
            outer: cw_outer,
            holes: vec![ccw_hole],
        };
        let eraser = build_eraser_capsule([70.0, 20.0], [70.0, 20.0], 5.0);
        let (hit, out) = slice_stroke_polygon(&[inverted], &eraser);
        assert!(hit);
        assert_eq!(out.len(), 1);
        assert!(signed_area_ring(&out[0].outer) > 0.0);
        assert_eq!(out[0].holes.len(), 2);
        for hole in &out[0].holes {
            assert!(signed_area_ring(hole) < 0.0);
        }

        // Leave a 0.02 pt² sliver (< MIN_SLIVER_AREA_PT2 = 0.05) -> should be removed.
        let tiny_target = rect_ccw(0.0, 0.0, 10.0, 1.0);
        let almost_all = vec![[0.02, -5.0], [15.0, -5.0], [15.0, 5.0], [0.02, 5.0]];
        let (sliver_hit, sliver_out) = slice_stroke_polygon(&[tiny_target], &almost_all);
        assert!(sliver_hit);
        assert!(sliver_out.is_empty(), "sliver < 0.05 pt² must be discarded");
    }

    #[test]
    fn precision_slice_and_clip_handle_nan_and_inf_without_panic() {
        let nan_shape = SlicedPolygonShape {
            outer: vec![[f32::NAN, 0.0], [10.0, 0.0], [10.0, 10.0]],
            holes: Vec::new(),
        };
        let valid = rect_ccw(0.0, 0.0, 20.0, 20.0);
        let nan_clip = vec![[f32::INFINITY, 0.0], [10.0, 0.0], [10.0, 10.0]];

        let (hit1, out1) =
            slice_stroke_polygon(&[nan_shape], &[[0.0, 0.0], [5.0, 0.0], [5.0, 5.0]]);
        assert!(!hit1);
        assert_eq!(out1.len(), 0);

        let (hit2, out2) = slice_stroke_polygon(core::slice::from_ref(&valid), &nan_clip);
        assert!(!hit2);
        assert_eq!(out2, vec![valid.clone()]);

        let (in_c, out_c) = clip_stroke_polygon(core::slice::from_ref(&valid), &nan_clip);
        assert_eq!(in_c.len(), 0);
        assert_eq!(out_c, vec![valid]);
    }

    #[test]
    fn precision_slice_thin_wide_span_preserves_ink_without_silent_collapse() {
        let thin_strip = rect_ccw(-1.0e9, -1.0, 1.0e9, 1.0);
        let eraser = build_eraser_capsule([0.0, 0.0], [0.0, 0.0], 10.0);
        let (did_intersect, out) =
            slice_stroke_polygon(core::slice::from_ref(&thin_strip), &eraser);
        assert!(!did_intersect);
        assert_eq!(out, vec![thin_strip]);
    }

    #[test]
    fn precision_slice_disjoint_overlapping_aabb_ignores_quantization_drift() {
        let triangle = SlicedPolygonShape {
            outer: vec![[0.0, 0.0], [100.0, 0.0], [0.0, 100.004]],
            holes: Vec::new(),
        };
        let disjoint_eraser = build_eraser_capsule([90.0, 90.0], [90.0, 90.0], 4.0);
        let (did_intersect, out) =
            slice_stroke_polygon(core::slice::from_ref(&triangle), &disjoint_eraser);
        assert!(
            !did_intersect,
            "disjoint eraser with overlapping AABB must not report intersection"
        );
        assert_eq!(out, vec![triangle]);
    }
}
