//! Variable-width ribbon outline construction, sharp-turn splitting, fold repair, and CCW ring extraction (`T-005`).
//!
//! Implements Spec §4.C from `docs/specs/01_ink_math_signal_processing.md`:
//! - Sharp turn splitting at `split_angle_deg` (`45°` default) with round split caps and optional `TurnDisc`s (`50°`).
//! - Slope-compensated external-bitangent left/right offset edges (`|sigma| <= slope_limit`).
//! - Inner-edge fold/bowtie resolution via [`FoldRule::Trim`] and [`FoldRule::Patch`].
//! - Closed, strictly counter-clockwise (`signed_area > 0`), self-intersection-free outer polygon rings
//!   for `T-011` (`i_overlay` polygon eraser) and `T-032` (vector PDF export).

use core::f64::consts::{PI, TAU};

use crate::geometry::centerline::CenterlineSample;
use crate::options::{CapStyle, FoldRule, OutlineOptions};
use crate::vec2::{clamp, safe_normalize, Vec2};

/// Pre-allocated edge pair capacity for [`OutlineWorkspace`] (zero hot-path reallocation).
const DEFAULT_EDGE_CAPACITY: usize = 4096;

/// Pre-allocated auxiliary buffer capacity (sub-ribbons, splits, turn discs) for [`OutlineWorkspace`].
const DEFAULT_AUX_CAPACITY: usize = 512;

/// Minimum squared segment length below which [`intersect_segments`] treats a segment as degenerate.
const DEGENERATE_SEG_LEN_SQ: f64 = 1e-18;

/// Relative cross-product tolerance for parallel / collinear segment rejection.
const PARALLEL_CROSS_EPS: f64 = 1e-12;

/// Closed-interval parameter tolerance for 2D segment intersection.
const INTERSECT_PARAM_EPS: f64 = 1e-9;

/// Neighbor-disc burial multiplier specified by §4.C.3 (`||L_i - P_j|| < r_j * 0.995`).
const BURIAL_RADIUS_FACTOR: f64 = 0.995;

/// Minimum vertex separation when deduplicating closed polygon rings.
const RING_DEDUP_EPS_SQ: f64 = 1e-14;

/// Maximum loop-pinching iterations when untangling pathological closed polygon rings.
const MAX_RING_UNTANGLE_ITERS: usize = 64;

/// Left and right slope-compensated boundary positions for a single centerline sample.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct OutlineEdgePair {
    /// Centerline position `P_i`.
    pub center: Vec2,
    /// Unit average centerline tangent `T_i`.
    pub tangent: Vec2,
    /// Unit counter-clockwise left normal `N_i = (-T_i.y, T_i.x)`.
    pub normal: Vec2,
    /// Sanitized non-negative stroke radius `r_i`.
    pub radius: f64,
    /// Cumulative centerline arc length at this sample.
    pub arc_length: f64,
    /// Slope-compensated left boundary point `L_i`.
    pub left: Vec2,
    /// Slope-compensated right boundary point `R_i`.
    pub right: Vec2,
}

/// Contiguous slice range inside [`OutlineWorkspace::edges`] representing one independent sub-ribbon.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct SubRibbonRange {
    /// Inclusive start index in [`OutlineWorkspace::edges`].
    pub start: usize,
    /// Exclusive end index in [`OutlineWorkspace::edges`].
    pub end: usize,
    /// Whether the start boundary uses a round semicircular cap (`true` at sharp splits or [`CapStyle::Round`]).
    pub start_cap: bool,
    /// Whether the end boundary uses a round semicircular cap (`true` at sharp splits or [`CapStyle::Round`]).
    pub end_cap: bool,
}

/// Circular turn or capsule-patch disc emitted at sharp corners or high-slope fold regions.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct TurnDisc {
    /// Disc center point.
    pub center: Vec2,
    /// Disc radius.
    pub radius: f64,
    /// Cumulative arc length at the disc center.
    pub arc_length: f64,
}

/// Reusable pre-allocated workspace for zero-allocation ribbon outline generation.
#[derive(Clone, Debug)]
pub struct OutlineWorkspace {
    /// Slope-compensated edge pairs across all generated sub-ribbons.
    pub edges: Vec<OutlineEdgePair>,
    /// Independent sub-ribbon ranges into [`Self::edges`].
    pub sub_ribbons: Vec<SubRibbonRange>,
    /// Original input sample indices where sharp corners split the stroke.
    pub split_indices: Vec<usize>,
    /// Turn and capsule-patch discs emitted for tight bends or high radius slopes.
    pub turn_discs: Vec<TurnDisc>,
    /// Number of folded or buried edge vertices resolved under [`FoldRule::Trim`].
    pub trimmed_count: usize,
    /// Number of folded or high-slope vertices/regions resolved under [`FoldRule::Patch`].
    pub patched_count: usize,
    sub_starts: Vec<usize>,
    sub_ends: Vec<usize>,
    sub_start_caps: Vec<bool>,
    sub_end_caps: Vec<bool>,
    left_flags: Vec<bool>,
    right_flags: Vec<bool>,
    patch_marks: Vec<bool>,
}

impl Default for OutlineWorkspace {
    fn default() -> Self {
        Self::new()
    }
}

impl OutlineWorkspace {
    /// Allocates a new workspace with pre-reserved hot-path capacities (`>= 4096` edges, `>= 512` aux).
    #[must_use]
    pub fn new() -> Self {
        Self::with_capacities(DEFAULT_EDGE_CAPACITY, DEFAULT_AUX_CAPACITY)
    }

    /// Allocates a workspace for up to `edges` edge pairs and `corners` sharp turns.
    #[must_use]
    pub fn with_capacities(edges: usize, corners: usize) -> Self {
        Self {
            edges: Vec::with_capacity(edges),
            sub_ribbons: Vec::with_capacity(corners),
            split_indices: Vec::with_capacity(corners),
            turn_discs: Vec::with_capacity(corners),
            trimmed_count: 0,
            patched_count: 0,
            sub_starts: Vec::with_capacity(corners),
            sub_ends: Vec::with_capacity(corners),
            sub_start_caps: Vec::with_capacity(corners),
            sub_end_caps: Vec::with_capacity(corners),
            left_flags: Vec::with_capacity(edges),
            right_flags: Vec::with_capacity(edges),
            patch_marks: Vec::with_capacity(edges),
        }
    }

    /// Clears all output and scratch buffers while retaining all allocated heap capacities.
    pub fn clear(&mut self) {
        self.edges.clear();
        self.sub_ribbons.clear();
        self.split_indices.clear();
        self.turn_discs.clear();
        self.trimmed_count = 0;
        self.patched_count = 0;
        self.sub_starts.clear();
        self.sub_ends.clear();
        self.sub_start_caps.clear();
        self.sub_end_caps.clear();
        self.left_flags.clear();
        self.right_flags.clear();
        self.patch_marks.clear();
    }
}

/// Computes the 2D intersection of closed line segments `[a0, a1]` and `[b0, b1]`.
///
/// Returns `None` safely (without panicking) if any endpoint is non-finite, either segment is
/// degenerate, or the segments are parallel/collinear or disjoint.
#[must_use]
pub fn intersect_segments(a0: Vec2, a1: Vec2, b0: Vec2, b1: Vec2) -> Option<Vec2> {
    if !a0.is_finite() || !a1.is_finite() || !b0.is_finite() || !b1.is_finite() {
        return None;
    }

    let dir_a = a1 - a0;
    let dir_b = b1 - b0;
    let first_len_sq = dir_a.length_sq();
    let second_len_sq = dir_b.length_sq();
    if !first_len_sq.is_finite()
        || !second_len_sq.is_finite()
        || first_len_sq <= DEGENERATE_SEG_LEN_SQ
        || second_len_sq <= DEGENERATE_SEG_LEN_SQ
    {
        return None;
    }

    let denom = dir_a.cross(dir_b);
    let scale = (first_len_sq * second_len_sq).sqrt();
    if !denom.is_finite()
        || !scale.is_finite()
        || denom.abs() <= PARALLEL_CROSS_EPS * scale.max(1.0)
    {
        return None;
    }

    let delta = b0 - a0;
    let param_t = delta.cross(dir_b) / denom;
    let param_u = delta.cross(dir_a) / denom;
    if !param_t.is_finite() || !param_u.is_finite() {
        return None;
    }

    let closed_range = -INTERSECT_PARAM_EPS..=1.0 + INTERSECT_PARAM_EPS;
    if closed_range.contains(&param_t) && closed_range.contains(&param_u) {
        let clamped_t = clamp(param_t, 0.0, 1.0);
        let point = a0 + dir_a.scale(clamped_t);
        if point.is_finite() {
            return Some(point);
        }
    }

    None
}

/// Builds slope-compensated left/right ribbon outlines, sharp-turn sub-ribbon splits, turn discs,
/// and fold repairs into `ws` with zero heap reallocations on the hot path.
pub fn build_ribbon_outline(
    samples: &[CenterlineSample],
    opts: &OutlineOptions,
    ws: &mut OutlineWorkspace,
) {
    ws.clear();

    if samples.is_empty() {
        return;
    }

    let round_ends = matches!(opts.cap_style, CapStyle::Round);

    if samples.len() == 1 {
        if let Some(sample) = samples.first() {
            if sample.pos.is_finite() {
                let radius = sanitize_radius(sample.radius);
                let arc_length = sanitize_finite(sample.arc_length);
                let tangent = match safe_normalize(sample.tangent) {
                    Some(unit) => unit,
                    None => Vec2::new(1.0, 0.0),
                };
                let normal = tangent.perp();
                let pair = OutlineEdgePair {
                    center: sample.pos,
                    tangent,
                    normal,
                    radius,
                    arc_length,
                    left: sample.pos + normal.scale(radius),
                    right: sample.pos - normal.scale(radius),
                };
                if push_bounded(&mut ws.edges, pair) {
                    let _ = push_bounded(
                        &mut ws.sub_ribbons,
                        SubRibbonRange {
                            start: 0,
                            end: 1,
                            start_cap: round_ends,
                            end_cap: round_ends,
                        },
                    );
                }
            }
        }
        return;
    }

    plan_sub_ribbons_and_turns(samples, opts, ws);

    let slope_limit = if opts.slope_limit.is_finite() {
        clamp(opts.slope_limit, 0.0, 0.999)
    } else {
        0.5
    };
    let sub_count = ws
        .sub_starts
        .len()
        .min(ws.sub_ends.len())
        .min(ws.sub_start_caps.len())
        .min(ws.sub_end_caps.len());

    for sub_idx in 0..sub_count {
        let (Some(&src_start), Some(&src_end), Some(&start_cap), Some(&end_cap)) = (
            ws.sub_starts.get(sub_idx),
            ws.sub_ends.get(sub_idx),
            ws.sub_start_caps.get(sub_idx),
            ws.sub_end_caps.get(sub_idx),
        ) else {
            break;
        };

        let edge_start = ws.edges.len();
        emit_sub_ribbon_edges(samples, src_start, src_end, slope_limit, ws);
        let edge_end = ws.edges.len();

        if edge_end > edge_start {
            repair_sub_ribbon_folds(edge_start, edge_end, opts, ws);
            let _ = push_bounded(
                &mut ws.sub_ribbons,
                SubRibbonRange {
                    start: edge_start,
                    end: edge_end,
                    start_cap,
                    end_cap,
                },
            );
        }
    }
}

/// Extracts one closed, strictly counter-clockwise (`signed_area > 0`), self-intersection-free
/// outer polygon ring per sub-ribbon in `ws` (including start/end cap arcs).
///
/// Output rings follow the `i_overlay` simple-contour convention (no duplicated closing vertex).
pub fn extract_closed_ccw_rings(
    ws: &OutlineWorkspace,
    opts: &OutlineOptions,
    out_rings: &mut Vec<Vec<[f64; 2]>>,
) {
    out_rings.clear();

    for sub in &ws.sub_ribbons {
        let Some(edges) = ws.edges.get(sub.start..sub.end) else {
            continue;
        };
        if edges.is_empty() {
            continue;
        }

        if edges.len() == 1 {
            if let Some(ring) = build_single_point_ccw_ring(edges, opts) {
                out_rings.push(ring);
            }
            continue;
        }

        if let Some(ring) = build_sub_ribbon_ccw_ring(edges, *sub, opts) {
            out_rings.push(ring);
        }
    }
}

#[inline]
fn push_bounded<T>(buf: &mut Vec<T>, item: T) -> bool {
    if buf.len() < buf.capacity() {
        buf.push(item);
        true
    } else {
        false
    }
}

#[inline]
fn reset_bool_buf(buf: &mut Vec<bool>, len: usize) {
    buf.clear();
    let capped = len.min(buf.capacity());
    buf.resize(capped, false);
}

#[inline]
fn sanitize_radius(radius: f64) -> f64 {
    if radius.is_finite() {
        radius.max(0.0)
    } else {
        0.0
    }
}

#[inline]
fn sanitize_finite(val: f64) -> f64 {
    if val.is_finite() {
        val
    } else {
        0.0
    }
}

fn incoming_unit_dir(samples: &[CenterlineSample], idx: usize, floor_idx: usize) -> Option<Vec2> {
    let curr = samples.get(idx)?;
    if !curr.pos.is_finite() {
        return None;
    }
    let mut back = idx;
    while back > floor_idx {
        back -= 1;
        let Some(prev) = samples.get(back) else {
            break;
        };
        if !prev.pos.is_finite() {
            break;
        }
        if let Some(dir) = safe_normalize(curr.pos - prev.pos) {
            return Some(dir);
        }
    }
    None
}

fn outgoing_unit_dir(samples: &[CenterlineSample], idx: usize, ceil_idx: usize) -> Option<Vec2> {
    let curr = samples.get(idx)?;
    if !curr.pos.is_finite() {
        return None;
    }
    let mut fwd = idx;
    while fwd < ceil_idx {
        fwd += 1;
        let Some(next) = samples.get(fwd) else {
            break;
        };
        if !next.pos.is_finite() {
            break;
        }
        if let Some(dir) = safe_normalize(next.pos - curr.pos) {
            return Some(dir);
        }
    }
    None
}

fn push_turn_disc_dedup(ws: &mut OutlineWorkspace, disc: TurnDisc) {
    if !disc.center.is_finite() || !disc.radius.is_finite() || disc.radius <= 0.0 {
        return;
    }
    if let Some(last) = ws.turn_discs.last() {
        if (last.center - disc.center).length_sq() <= 1e-12
            && (last.radius - disc.radius).abs() <= 1e-9
        {
            return;
        }
    }
    let _ = push_bounded(&mut ws.turn_discs, disc);
}

fn plan_sub_ribbons_and_turns(
    samples: &[CenterlineSample],
    opts: &OutlineOptions,
    ws: &mut OutlineWorkspace,
) {
    let split_thresh_rad = if opts.split_angle_deg.is_finite() {
        clamp(opts.split_angle_deg, 0.0, 180.0).to_radians()
    } else {
        45.0_f64.to_radians()
    };
    let turn_thresh_rad = if opts.turn_angle_deg.is_finite() {
        clamp(opts.turn_angle_deg, 0.0, 180.0).to_radians()
    } else {
        50.0_f64.to_radians()
    };
    let round_ends = matches!(opts.cap_style, CapStyle::Round);

    let last_idx = samples.len().saturating_sub(1);
    let mut seg_start: Option<usize> = None;
    let mut seg_start_cap = round_ends;

    for (idx, sample) in samples.iter().enumerate() {
        if !sample.pos.is_finite() {
            if let Some(start) = seg_start.take() {
                if idx > start {
                    push_planned_sub_ribbon(ws, start, idx - 1, seg_start_cap, round_ends);
                }
            }
            seg_start_cap = round_ends;
            continue;
        }

        let start = if let Some(existing) = seg_start {
            existing
        } else {
            seg_start = Some(idx);
            idx
        };

        if idx > start && idx < last_idx {
            let t_in = incoming_unit_dir(samples, idx, start);
            let t_out = outgoing_unit_dir(samples, idx, last_idx);
            if let (Some(dir_in), Some(dir_out)) = (t_in, t_out) {
                let cos_val = clamp(dir_in.dot(dir_out), -1.0, 1.0);
                let delta_theta = cos_val.acos();

                if opts.turn_discs && delta_theta >= turn_thresh_rad {
                    push_turn_disc_dedup(
                        ws,
                        TurnDisc {
                            center: sample.pos,
                            radius: sanitize_radius(sample.radius),
                            arc_length: sanitize_finite(sample.arc_length),
                        },
                    );
                }

                if opts.splits_turns && delta_theta >= split_thresh_rad {
                    let _ = push_bounded(&mut ws.split_indices, idx);
                    push_planned_sub_ribbon(ws, start, idx, seg_start_cap, true);
                    seg_start = Some(idx);
                    seg_start_cap = true;
                }
            }
        }
    }

    if let Some(start) = seg_start {
        push_planned_sub_ribbon(ws, start, last_idx, seg_start_cap, round_ends);
    }
}

fn push_planned_sub_ribbon(
    ws: &mut OutlineWorkspace,
    start: usize,
    end: usize,
    start_cap: bool,
    end_cap: bool,
) {
    let ok = push_bounded(&mut ws.sub_starts, start)
        && push_bounded(&mut ws.sub_ends, end)
        && push_bounded(&mut ws.sub_start_caps, start_cap)
        && push_bounded(&mut ws.sub_end_caps, end_cap);
    if !ok {
        let min_len = ws
            .sub_starts
            .len()
            .min(ws.sub_ends.len())
            .min(ws.sub_start_caps.len())
            .min(ws.sub_end_caps.len());
        ws.sub_starts.truncate(min_len);
        ws.sub_ends.truncate(min_len);
        ws.sub_start_caps.truncate(min_len);
        ws.sub_end_caps.truncate(min_len);
    }
}

fn emit_sub_ribbon_edges(
    samples: &[CenterlineSample],
    src_start: usize,
    src_end: usize,
    slope_limit: f64,
    ws: &mut OutlineWorkspace,
) {
    if src_start > src_end {
        return;
    }

    let mut fallback_tangent = Vec2::new(1.0, 0.0);

    for idx in src_start..=src_end {
        let Some(curr) = samples.get(idx) else {
            break;
        };
        if !curr.pos.is_finite() {
            continue;
        }

        let t_in = if idx > src_start {
            incoming_unit_dir(samples, idx, src_start)
        } else {
            None
        };
        let t_out = if idx < src_end {
            outgoing_unit_dir(samples, idx, src_end)
        } else {
            None
        };

        let tangent = match (t_in, t_out) {
            (Some(dir_in), Some(dir_out)) => match safe_normalize(dir_in + dir_out) {
                Some(avg) => avg,
                None => dir_in,
            },
            (Some(dir_in), None) => dir_in,
            (None, Some(dir_out)) => dir_out,
            (None, None) => match safe_normalize(curr.tangent) {
                Some(unit) => unit,
                None => fallback_tangent,
            },
        };
        fallback_tangent = tangent;

        let normal = tangent.perp();
        let radius = sanitize_radius(curr.radius);
        let arc_length = sanitize_finite(curr.arc_length);

        let dr_ds = compute_radius_slope(samples, idx, src_start, src_end, radius);
        let sigma = clamp(dr_ds, -slope_limit, slope_limit);
        let cos_alpha = (1.0 - sigma * sigma).max(0.0).sqrt();

        let left_dir = tangent.scale(-sigma) + normal.scale(cos_alpha);
        let right_dir = tangent.scale(-sigma) - normal.scale(cos_alpha);
        let left = curr.pos + left_dir.scale(radius);
        let right = curr.pos + right_dir.scale(radius);

        let pair = OutlineEdgePair {
            center: curr.pos,
            tangent,
            normal,
            radius,
            arc_length,
            left,
            right,
        };
        if !push_bounded(&mut ws.edges, pair) {
            break;
        }
    }
}

fn compute_radius_slope(
    samples: &[CenterlineSample],
    idx: usize,
    src_start: usize,
    src_end: usize,
    curr_radius: f64,
) -> f64 {
    if src_start == src_end {
        return 0.0;
    }

    let Some(curr) = samples.get(idx) else {
        return 0.0;
    };

    if idx > src_start && idx < src_end {
        if let (Some(prev), Some(next)) = (samples.get(idx - 1), samples.get(idx + 1)) {
            if prev.pos.is_finite() && next.pos.is_finite() {
                let ds_prev = prev.pos.distance_to(curr.pos);
                let ds_next = curr.pos.distance_to(next.pos);
                let denom = (ds_prev + ds_next).max(1e-6);
                let dr = sanitize_radius(next.radius) - sanitize_radius(prev.radius);
                return dr / denom;
            }
        }
    } else if idx == src_start {
        if let Some(next) = samples.get(idx + 1) {
            if next.pos.is_finite() {
                let ds = curr.pos.distance_to(next.pos).max(1e-6);
                return (sanitize_radius(next.radius) - curr_radius) / ds;
            }
        }
    } else if let Some(prev) = samples.get(idx - 1) {
        if prev.pos.is_finite() {
            let ds = prev.pos.distance_to(curr.pos).max(1e-6);
            return (curr_radius - sanitize_radius(prev.radius)) / ds;
        }
    }

    0.0
}

#[inline]
fn edge_side_point(edge: &OutlineEdgePair, is_left: bool) -> Vec2 {
    if is_left {
        edge.left
    } else {
        edge.right
    }
}

#[inline]
fn set_edge_side_point(edge: &mut OutlineEdgePair, is_left: bool, point: Vec2) {
    if is_left {
        edge.left = point;
    } else {
        edge.right = point;
    }
}

fn repair_sub_ribbon_folds(
    edge_start: usize,
    edge_end: usize,
    opts: &OutlineOptions,
    ws: &mut OutlineWorkspace,
) {
    let sub_len = edge_end.saturating_sub(edge_start);
    if sub_len < 2 {
        return;
    }

    let reach = opts.untangle_reach.max(1);
    let patch_span = opts.patch_span;

    reset_bool_buf(&mut ws.left_flags, sub_len);
    reset_bool_buf(&mut ws.right_flags, sub_len);
    reset_bool_buf(&mut ws.patch_marks, sub_len);

    repair_single_side(edge_start, edge_end, true, reach, opts, ws);
    repair_single_side(edge_start, edge_end, false, reach, opts, ws);

    if matches!(opts.fold_rule, FoldRule::Patch) {
        let fold_slope = if opts.fold_slope.is_finite() {
            opts.fold_slope.max(1e-6)
        } else {
            0.7
        };

        for local_i in 0..sub_len.saturating_sub(1) {
            let (Some(e0), Some(e1)) = (
                ws.edges.get(edge_start + local_i),
                ws.edges.get(edge_start + local_i + 1),
            ) else {
                break;
            };
            let ds = e0.center.distance_to(e1.center).max(1e-6);
            let dr_ds = (e1.radius - e0.radius).abs() / ds;
            if dr_ds > fold_slope {
                let mark_lo = local_i.saturating_sub(patch_span);
                let mark_hi = (local_i + 1 + patch_span).min(sub_len - 1);
                mark_patch_range(&mut ws.patch_marks, mark_lo, mark_hi);
            }
        }

        let mut emitted_patch_discs = 0_usize;
        let mark_len = ws.patch_marks.len().min(sub_len);
        for local_i in 0..mark_len {
            let is_marked = ws.patch_marks.get(local_i).copied().unwrap_or(false);
            if !is_marked {
                continue;
            }
            if let Some(edge) = ws.edges.get(edge_start + local_i).copied() {
                push_turn_disc_dedup(
                    ws,
                    TurnDisc {
                        center: edge.center,
                        radius: edge.radius,
                        arc_length: edge.arc_length,
                    },
                );
                emitted_patch_discs += 1;
            }
        }
        ws.patched_count += emitted_patch_discs;
    }
}

fn mark_patch_range(marks: &mut [bool], lo: usize, hi: usize) {
    if marks.is_empty() {
        return;
    }
    let clamped_hi = hi.min(marks.len() - 1);
    for slot in marks.iter_mut().take(clamped_hi + 1).skip(lo) {
        *slot = true;
    }
}

fn untangle_side_intersections(
    edges: &mut [OutlineEdgePair],
    is_left: bool,
    reach: usize,
) -> usize {
    let sub_len = edges.len();
    if sub_len < 4 {
        return 0;
    }

    let mut resolved = 0_usize;
    let mut idx = 0_usize;

    while idx + 3 < sub_len {
        let (Some(e_i0), Some(e_i1)) = (edges.get(idx), edges.get(idx + 1)) else {
            break;
        };
        let a0 = edge_side_point(e_i0, is_left);
        let a1 = edge_side_point(e_i1, is_left);

        let max_j = (idx + reach).min(sub_len - 2);
        let mut found: Option<(usize, Vec2)> = None;

        let mut cand_j = max_j;
        while cand_j >= idx + 2 {
            if let (Some(e_j0), Some(e_j1)) = (edges.get(cand_j), edges.get(cand_j + 1)) {
                let b0 = edge_side_point(e_j0, is_left);
                let b1 = edge_side_point(e_j1, is_left);
                if let Some(hit) = intersect_segments(a0, a1, b0, b1) {
                    found = Some((cand_j, hit));
                    break;
                }
            }
            cand_j -= 1;
        }

        if let Some((hit_j, hit_pt)) = found {
            for edge in edges.iter_mut().take(hit_j + 1).skip(idx + 1) {
                set_edge_side_point(edge, is_left, hit_pt);
            }
            resolved += hit_j - idx;
            idx = hit_j + 1;
        } else {
            idx += 1;
        }
    }

    resolved
}

fn flag_folded_and_buried_vertices(
    edges: &[OutlineEdgePair],
    is_left: bool,
    reach: usize,
    check_buried: bool,
    flags: &mut [bool],
) {
    let sub_len = edges.len().min(flags.len());
    for slot in flags.iter_mut().take(sub_len) {
        *slot = false;
    }
    if sub_len < 2 {
        return;
    }

    // 1. Backward progression check: (E_{i+1} - E_i) . T_i < 0
    for idx in 0..sub_len - 1 {
        let (Some(e0), Some(e1)) = (edges.get(idx), edges.get(idx + 1)) else {
            break;
        };
        let p0 = edge_side_point(e0, is_left);
        let p1 = edge_side_point(e1, is_left);
        let seg = p1 - p0;
        if seg.length_sq() <= 1e-14 {
            continue;
        }
        let avg_t = match safe_normalize(e0.tangent + e1.tangent) {
            Some(unit) => unit,
            None => e0.tangent,
        };
        if seg.dot(e0.tangent) < -1e-9 || seg.dot(avg_t) < -1e-9 {
            if idx > 0 {
                if let Some(slot) = flags.get_mut(idx) {
                    *slot = true;
                }
            }
            if idx + 1 < sub_len - 1 {
                if let Some(slot) = flags.get_mut(idx + 1) {
                    *slot = true;
                }
            } else if idx == 0 {
                if let Some(slot) = flags.get_mut(1) {
                    *slot = true;
                }
            }
        }
    }

    if !check_buried || sub_len < 3 {
        return;
    }

    // 2. Disc burial check: ||E_i - P_j|| < r_j * 0.995 for j in [i-reach, i+reach] \ {i}
    for idx in 1..sub_len - 1 {
        let Some(curr) = edges.get(idx) else {
            break;
        };
        let side_pt = edge_side_point(curr, is_left);
        let lo = idx.saturating_sub(reach);
        let hi = (idx + reach).min(sub_len - 1);

        for neighbor_idx in lo..=hi {
            if neighbor_idx == idx {
                continue;
            }
            let Some(neighbor) = edges.get(neighbor_idx) else {
                break;
            };
            if neighbor.radius <= 1e-9 {
                continue;
            }
            let thresh = neighbor.radius * BURIAL_RADIUS_FACTOR;
            if (side_pt - neighbor.center).length_sq() < thresh * thresh {
                if let Some(slot) = flags.get_mut(idx) {
                    *slot = true;
                }
                break;
            }
        }
    }
}

fn repair_single_side(
    edge_start: usize,
    edge_end: usize,
    is_left: bool,
    reach: usize,
    opts: &OutlineOptions,
    ws: &mut OutlineWorkspace,
) {
    let sub_len = edge_end.saturating_sub(edge_start);
    if sub_len < 2 {
        return;
    }

    // Pass 1: resolve direct segment self-intersections within `reach`.
    let untangled_1 = match ws.edges.get_mut(edge_start..edge_end) {
        Some(slice) => untangle_side_intersections(slice, is_left, reach),
        None => 0,
    };
    record_fold_count(ws, opts.fold_rule, untangled_1);

    // Pass 2: flag backward-folding and (for Trim/Patch) disc-buried vertices and collapse runs.
    let check_buried = true;
    {
        let flags_slice = if is_left {
            &mut ws.left_flags
        } else {
            &mut ws.right_flags
        };
        if let Some(edges) = ws.edges.get(edge_start..edge_end) {
            flag_folded_and_buried_vertices(edges, is_left, reach, check_buried, flags_slice);
        }
    }

    let patch_span = opts.patch_span;
    let is_patch = matches!(opts.fold_rule, FoldRule::Patch);
    let flag_len = if is_left {
        ws.left_flags.len().min(sub_len)
    } else {
        ws.right_flags.len().min(sub_len)
    };

    let mut run_idx = 0_usize;
    let mut collapsed_total = 0_usize;
    while run_idx < flag_len {
        let flagged = if is_left {
            ws.left_flags.get(run_idx).copied().unwrap_or(false)
        } else {
            ws.right_flags.get(run_idx).copied().unwrap_or(false)
        };
        if !flagged {
            run_idx += 1;
            continue;
        }

        let run_start = run_idx;
        while run_idx + 1 < flag_len {
            let next_flagged = if is_left {
                ws.left_flags.get(run_idx + 1).copied().unwrap_or(false)
            } else {
                ws.right_flags.get(run_idx + 1).copied().unwrap_or(false)
            };
            if next_flagged {
                run_idx += 1;
            } else {
                break;
            }
        }
        let run_end = run_idx;

        let resolved_by_hit = collapse_flagged_run(
            ws.edges.get_mut(edge_start..edge_end),
            is_left,
            run_start,
            run_end,
        );
        collapsed_total += run_end - run_start + 1;

        if is_patch && !resolved_by_hit {
            let mark_lo = run_start.saturating_sub(patch_span);
            let mark_hi = (run_end + patch_span).min(sub_len - 1);
            mark_patch_range(&mut ws.patch_marks, mark_lo, mark_hi);
        }

        run_idx = run_end + 1;
    }

    record_fold_count(ws, opts.fold_rule, collapsed_total);

    // Pass 3: second local untangle pass in case collapsing a buried run exposed an adjacent crossing.
    let untangled_2 = match ws.edges.get_mut(edge_start..edge_end) {
        Some(slice) => untangle_side_intersections(slice, is_left, reach),
        None => 0,
    };
    record_fold_count(ws, opts.fold_rule, untangled_2);
}

fn record_fold_count(ws: &mut OutlineWorkspace, rule: FoldRule, count: usize) {
    match rule {
        FoldRule::Trim => ws.trimmed_count += count,
        FoldRule::Patch => ws.patched_count += count,
    }
}

fn collapse_flagged_run(
    edges_opt: Option<&mut [OutlineEdgePair]>,
    is_left: bool,
    run_start: usize,
    run_end: usize,
) -> bool {
    let Some(edges) = edges_opt else {
        return false;
    };
    let sub_len = edges.len();
    if sub_len < 2 || run_start > run_end || run_end >= sub_len {
        return false;
    }

    let prev_idx = run_start.saturating_sub(1);
    let next_idx = (run_end + 1).min(sub_len - 1);

    let (Some(prev_edge), Some(next_edge)) = (edges.get(prev_idx), edges.get(next_idx)) else {
        return false;
    };
    let prev_pt = edge_side_point(prev_edge, is_left);
    let next_pt = edge_side_point(next_edge, is_left);

    let mut target = prev_pt.lerp(next_pt, 0.5);
    let mut exact_hit = false;

    if prev_idx > 0 && next_idx + 1 < sub_len {
        if let (Some(prev_prev), Some(next_next)) =
            (edges.get(prev_idx - 1), edges.get(next_idx + 1))
        {
            let a0 = edge_side_point(prev_prev, is_left);
            let b1 = edge_side_point(next_next, is_left);
            if let Some(hit) = intersect_segments(a0, prev_pt, next_pt, b1) {
                target = hit;
                exact_hit = true;
            }
        }
    }

    if !exact_hit {
        if let (Some(e_rs), Some(e_re)) = (edges.get(run_start), edges.get(run_end)) {
            let run_first_pt = edge_side_point(e_rs, is_left);
            let run_last_pt = edge_side_point(e_re, is_left);
            if let Some(hit) = intersect_segments(prev_pt, run_first_pt, run_last_pt, next_pt) {
                target = hit;
                exact_hit = true;
            }
        }
    }

    for edge in edges.iter_mut().take(run_end + 1).skip(run_start) {
        set_edge_side_point(edge, is_left, target);
    }

    exact_hit
}

fn cap_segment_count(radius: f64, opts: &OutlineOptions) -> usize {
    let min_seg = opts.cap_segments_min.max(2);
    let max_seg = opts.cap_segments_max.max(min_seg);
    let est = if radius.is_finite() && radius > 0.0 {
        (PI * radius / 1.5).ceil()
    } else {
        f64::from(min_seg)
    };
    let clamped = clamp(est, f64::from(min_seg), f64::from(max_seg));
    if clamped.is_finite() && clamped >= 2.0 {
        clamped as usize
    } else {
        min_seg as usize
    }
}

fn build_single_point_ccw_ring(
    edges: &[OutlineEdgePair],
    opts: &OutlineOptions,
) -> Option<Vec<[f64; 2]>> {
    let edge = edges.first()?;
    if !edge.center.is_finite() || !edge.radius.is_finite() || edge.radius <= 1e-9 {
        return None;
    }

    let min_full = (opts.cap_segments_min.saturating_mul(2)).max(12);
    let max_full = (opts.cap_segments_max.saturating_mul(2)).clamp(min_full, 48);
    let est = (PI * edge.radius / 1.5).ceil();
    let clamped = clamp(est, f64::from(min_full), f64::from(max_full));
    let seg_count = if clamped.is_finite() && clamped >= 12.0 {
        clamped as usize
    } else {
        min_full as usize
    };

    let mut ring = Vec::with_capacity(seg_count);
    let inv_n = 1.0 / (seg_count as f64);
    for step in 0..seg_count {
        let theta = TAU * (step as f64) * inv_n;
        let (sin_t, cos_t) = theta.sin_cos();
        ring.push([
            edge.radius.mul_add(cos_t, edge.center.x),
            edge.radius.mul_add(sin_t, edge.center.y),
        ]);
    }
    Some(ring)
}

fn push_ccw_cap_arc(
    ring: &mut Vec<Vec2>,
    center: Vec2,
    radius: f64,
    from_pt: Vec2,
    to_pt: Vec2,
    opts: &OutlineOptions,
) {
    if !center.is_finite() || !radius.is_finite() || radius <= 1e-9 {
        return;
    }
    let v_from = from_pt - center;
    let v_to = to_pt - center;
    if v_from.length_sq() <= 1e-18 || v_to.length_sq() <= 1e-18 {
        return;
    }

    let start_angle = v_from.y.atan2(v_from.x);
    let end_angle = v_to.y.atan2(v_to.x);
    let sweep = (end_angle - start_angle).rem_euclid(TAU);
    if !sweep.is_finite() || sweep <= 1e-4 || sweep >= TAU - 1e-4 {
        return;
    }

    let segs = cap_segment_count(radius, opts);
    let inv_segs = 1.0 / (segs as f64);
    for step in 1..segs {
        let angle = start_angle + sweep * (step as f64) * inv_segs;
        let (sin_a, cos_a) = angle.sin_cos();
        let pt = Vec2::new(
            radius.mul_add(cos_a, center.x),
            radius.mul_add(sin_a, center.y),
        );
        if pt.is_finite() {
            ring.push(pt);
        }
    }
}

fn build_sub_ribbon_ccw_ring(
    edges: &[OutlineEdgePair],
    sub: SubRibbonRange,
    opts: &OutlineOptions,
) -> Option<Vec<[f64; 2]>> {
    let first = edges.first()?;
    let last = edges.last()?;

    let mut raw = Vec::with_capacity(edges.len() * 2 + (opts.cap_segments_max as usize) * 2);

    // 1. Right edge forward (CCW bottom/right boundary)
    for edge in edges {
        if edge.right.is_finite() {
            raw.push(edge.right);
        }
    }

    // 2. End cap CCW arc from R_{m-1} through +T_{m-1} to L_{m-1}
    if sub.end_cap {
        push_ccw_cap_arc(
            &mut raw,
            last.center,
            last.radius,
            last.right,
            last.left,
            opts,
        );
    }

    // 3. Left edge backward (CCW top/left boundary)
    for edge in edges.iter().rev() {
        if edge.left.is_finite() {
            raw.push(edge.left);
        }
    }

    // 4. Start cap CCW arc from L_0 through -T_0 to R_0
    if sub.start_cap {
        push_ccw_cap_arc(
            &mut raw,
            first.center,
            first.radius,
            first.left,
            first.right,
            opts,
        );
    }

    let mut clean = dedup_ring(&raw);
    clean = untangle_closed_ring(clean);
    clean = dedup_ring(&clean);

    if clean.len() < 3 {
        return None;
    }

    let area = ring_signed_area(&clean);
    if !area.is_finite() || area.abs() <= 1e-9 {
        return None;
    }
    if area < 0.0 {
        clean.reverse();
    }

    let mut out = Vec::with_capacity(clean.len());
    for pt in clean {
        out.push(pt.to_f64_array());
    }
    Some(out)
}

fn dedup_ring(points: &[Vec2]) -> Vec<Vec2> {
    let mut out = Vec::with_capacity(points.len());
    for &pt in points {
        if !pt.is_finite() {
            continue;
        }
        let is_dup = match out.last() {
            Some(&prev) => (pt - prev).length_sq() <= RING_DEDUP_EPS_SQ,
            None => false,
        };
        if !is_dup {
            out.push(pt);
        }
    }

    while out.len() >= 2 {
        let same_ends = match (out.first(), out.last()) {
            (Some(&first), Some(&last)) => (last - first).length_sq() <= RING_DEDUP_EPS_SQ,
            _ => false,
        };
        if same_ends {
            out.pop();
        } else {
            break;
        }
    }

    // Remove zero-width 180-degree foldback spikes (A -> B -> A).
    let mut changed = true;
    while changed && out.len() >= 3 {
        changed = false;
        let len = out.len();
        let mut idx = 0_usize;
        while idx < len {
            let prev_idx = if idx == 0 { len - 1 } else { idx - 1 };
            let next_idx = if idx + 1 == len { 0 } else { idx + 1 };
            if let (Some(&prev), Some(&curr), Some(&next)) =
                (out.get(prev_idx), out.get(idx), out.get(next_idx))
            {
                let v_in = curr - prev;
                let v_out = next - curr;
                let cross = v_in.cross(v_out).abs();
                let scale = (v_in.length_sq() * v_out.length_sq()).sqrt();
                if cross <= 1e-12 * scale.max(1.0) && v_in.dot(v_out) < 0.0 {
                    out.remove(idx);
                    changed = true;
                    break;
                }
            }
            idx += 1;
        }
    }

    out
}

fn ring_signed_area(ring: &[Vec2]) -> f64 {
    let len = ring.len();
    if len < 3 {
        return 0.0;
    }
    let mut doubled = 0.0;
    for idx in 0..len {
        let next_idx = if idx + 1 == len { 0 } else { idx + 1 };
        if let (Some(&curr), Some(&next)) = (ring.get(idx), ring.get(next_idx)) {
            doubled += curr.cross(next);
        }
    }
    0.5 * doubled
}

fn find_first_ring_crossing(ring: &[Vec2]) -> Option<(usize, usize, Vec2)> {
    let len = ring.len();
    if len < 4 {
        return None;
    }

    for i_idx in 0..len {
        let i_next = if i_idx + 1 == len { 0 } else { i_idx + 1 };
        let (Some(&a0), Some(&a1)) = (ring.get(i_idx), ring.get(i_next)) else {
            break;
        };

        for j_idx in (i_idx + 2)..len {
            if i_idx == 0 && j_idx + 1 == len {
                continue;
            }
            let j_next = if j_idx + 1 == len { 0 } else { j_idx + 1 };
            let (Some(&b0), Some(&b1)) = (ring.get(j_idx), ring.get(j_next)) else {
                break;
            };
            if let Some(hit) = intersect_segments(a0, a1, b0, b1) {
                return Some((i_idx, j_idx, hit));
            }
        }
    }

    None
}

fn untangle_closed_ring(mut ring: Vec<Vec2>) -> Vec<Vec2> {
    for _ in 0..MAX_RING_UNTANGLE_ITERS {
        let len = ring.len();
        if len < 4 {
            break;
        }

        let Some((i_idx, j_idx, hit)) = find_first_ring_crossing(&ring) else {
            break;
        };

        // Split ring at crossing into two strictly shorter sub-loops:
        // Loop A: [hit, ring[i+1], ..., ring[j]]
        // Loop B: [hit, ring[(j+1)%len], ..., ring[i]]
        let mut loop_a = Vec::with_capacity(j_idx - i_idx + 1);
        loop_a.push(hit);
        if let Some(slice_a) = ring.get((i_idx + 1)..=j_idx) {
            loop_a.extend_from_slice(slice_a);
        }

        let mut loop_b = Vec::with_capacity(len - (j_idx - i_idx) + 1);
        loop_b.push(hit);
        if j_idx + 1 < len {
            if let Some(tail) = ring.get((j_idx + 1)..len) {
                loop_b.extend_from_slice(tail);
            }
        }
        if let Some(head) = ring.get(0..=i_idx) {
            loop_b.extend_from_slice(head);
        }

        let clean_a = dedup_ring(&loop_a);
        let clean_b = dedup_ring(&loop_b);
        let area_a = ring_signed_area(&clean_a);
        let area_b = ring_signed_area(&clean_b);

        // Prefer the loop with the largest positive (CCW) signed area; fall back to larger |area|.
        let pick_a = if area_a > 0.0 && area_b <= 0.0 {
            true
        } else if area_b > 0.0 && area_a <= 0.0 {
            false
        } else {
            area_a.abs() >= area_b.abs()
        };

        ring = if pick_a { clean_a } else { clean_b };
    }

    ring
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_sample(
        x: f64,
        y: f64,
        tx: f64,
        ty: f64,
        radius: f64,
        arc_length: f64,
    ) -> CenterlineSample {
        CenterlineSample {
            pos: Vec2::new(x, y),
            tangent: Vec2::new(tx, ty),
            radius,
            arc_length,
        }
    }

    fn polyline_samples(pts: &[(f64, f64, f64)]) -> Vec<CenterlineSample> {
        let mut out = Vec::with_capacity(pts.len());
        let mut arc = 0.0;
        for idx in 0..pts.len() {
            let (x, y, r) = pts[idx];
            if idx > 0 {
                let (px, py, _) = pts[idx - 1];
                arc += Vec2::new(px, py).distance_to(Vec2::new(x, y));
            }
            let tangent = if idx + 1 < pts.len() {
                let (nx, ny, _) = pts[idx + 1];
                safe_normalize(Vec2::new(nx - x, ny - y)).unwrap_or(Vec2::new(1.0, 0.0))
            } else if idx > 0 {
                let (px, py, _) = pts[idx - 1];
                safe_normalize(Vec2::new(x - px, y - py)).unwrap_or(Vec2::new(1.0, 0.0))
            } else {
                Vec2::new(1.0, 0.0)
            };
            out.push(make_sample(x, y, tangent.x, tangent.y, r, arc));
        }
        out
    }

    fn count_ring_self_intersections(ring: &[[f64; 2]]) -> usize {
        let len = ring.len();
        if len < 4 {
            return 0;
        }
        let mut count = 0_usize;
        for i in 0..len {
            let i_next = (i + 1) % len;
            let a0 = Vec2::new(ring[i][0], ring[i][1]);
            let a1 = Vec2::new(ring[i_next][0], ring[i_next][1]);
            for j in (i + 2)..len {
                if i == 0 && j + 1 == len {
                    continue;
                }
                let j_next = (j + 1) % len;
                let b0 = Vec2::new(ring[j][0], ring[j][1]);
                let b1 = Vec2::new(ring[j_next][0], ring[j_next][1]);
                if intersect_segments(a0, a1, b0, b1).is_some() {
                    count += 1;
                }
            }
        }
        count
    }

    fn signed_area_f64(ring: &[[f64; 2]]) -> f64 {
        let pts: Vec<Vec2> = ring.iter().map(|p| Vec2::new(p[0], p[1])).collect();
        ring_signed_area(&pts)
    }

    #[test]
    fn intersect_segments_crossing_and_parallel() {
        // Proper X crossing at (5, 5)
        let hit = intersect_segments(
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(0.0, 10.0),
            Vec2::new(10.0, 0.0),
        );
        assert!(hit.is_some());
        if let Some(pt) = hit {
            assert!((pt.x - 5.0).abs() < 1e-9);
            assert!((pt.y - 5.0).abs() < 1e-9);
        }

        // Endpoint touch (closed segment) at (4, 0)
        let touch = intersect_segments(
            Vec2::new(0.0, 0.0),
            Vec2::new(4.0, 0.0),
            Vec2::new(4.0, 0.0),
            Vec2::new(4.0, 5.0),
        );
        assert!(touch.is_some());
        if let Some(pt) = touch {
            assert!((pt.x - 4.0).abs() < 1e-9);
            assert!(pt.y.abs() < 1e-9);
        }

        // Parallel disjoint
        assert_eq!(
            intersect_segments(
                Vec2::new(0.0, 0.0),
                Vec2::new(10.0, 0.0),
                Vec2::new(0.0, 2.0),
                Vec2::new(10.0, 2.0),
            ),
            None
        );

        // Collinear overlapping -> safely None
        assert_eq!(
            intersect_segments(
                Vec2::new(0.0, 0.0),
                Vec2::new(10.0, 0.0),
                Vec2::new(5.0, 0.0),
                Vec2::new(15.0, 0.0),
            ),
            None
        );

        // Degenerate zero-length & NaN -> safely None, zero panics
        assert_eq!(
            intersect_segments(
                Vec2::new(1.0, 1.0),
                Vec2::new(1.0, 1.0),
                Vec2::new(0.0, 0.0),
                Vec2::new(2.0, 2.0),
            ),
            None
        );
        assert_eq!(
            intersect_segments(
                Vec2::new(f64::NAN, 0.0),
                Vec2::new(1.0, 1.0),
                Vec2::new(0.0, 1.0),
                Vec2::new(1.0, 0.0),
            ),
            None
        );
    }

    #[test]
    fn sharp_turn_45deg_splits_sub_ribbons() {
        // 90-degree turn at sample index 1 (exceeds both 45 deg split and 50 deg turn disc).
        let samples = polyline_samples(&[(0.0, 0.0, 4.0), (20.0, 0.0, 4.0), (20.0, 20.0, 4.0)]);
        let opts = OutlineOptions::default();
        let mut ws = OutlineWorkspace::new();

        build_ribbon_outline(&samples, &opts, &mut ws);

        assert_eq!(ws.split_indices, vec![1]);
        assert_eq!(ws.sub_ribbons.len(), 2);
        assert_eq!(ws.turn_discs.len(), 1);
        assert!(ws.sub_ribbons[0].end_cap);
        assert!(ws.sub_ribbons[1].start_cap);

        // Gentle 20-degree bend must NOT split.
        let rad20 = 20.0_f64.to_radians();
        let gentle = polyline_samples(&[
            (0.0, 0.0, 4.0),
            (20.0, 0.0, 4.0),
            (20.0 + 20.0 * rad20.cos(), 20.0 * rad20.sin(), 4.0),
        ]);
        build_ribbon_outline(&gentle, &opts, &mut ws);
        assert_eq!(ws.split_indices.len(), 0);
        assert_eq!(ws.sub_ribbons.len(), 1);
        assert_eq!(ws.turn_discs.len(), 0);
    }

    #[test]
    fn fold_trim_and_patch_resolve_tight_turn_bowties() {
        // Tight smooth 150-degree bend with curvature radius 3.0 < stroke radius 8.0,
        // sampled in 25-degree increments so individual steps stay below 45 degrees.
        let mut pts = Vec::new();
        pts.push((-15.0, -3.0, 8.0));
        pts.push((-5.0, -3.0, 8.0));
        for step in 0..=6 {
            let theta = -PI * 0.5 + f64::from(step) * (25.0_f64.to_radians());
            pts.push((3.0 * theta.cos(), 3.0 * theta.sin(), 8.0));
        }
        pts.push((-10.0, 8.0, 8.0));
        let samples = polyline_samples(&pts);

        let mut ws_trim = OutlineWorkspace::new();
        let trim_opts = OutlineOptions {
            fold_rule: FoldRule::Trim,
            splits_turns: false,
            ..OutlineOptions::default()
        };
        build_ribbon_outline(&samples, &trim_opts, &mut ws_trim);
        assert!(ws_trim.trimmed_count > 0);

        let mut rings_trim = Vec::new();
        extract_closed_ccw_rings(&ws_trim, &trim_opts, &mut rings_trim);
        assert_ne!(rings_trim.len(), 0);
        for ring in &rings_trim {
            assert!(signed_area_f64(ring) > 0.0);
            assert_eq!(count_ring_self_intersections(ring), 0);
        }

        // Now test FoldRule::Patch with a steep radius jump (|dr/ds| > 0.7) + tight bend.
        let mut steep_pts = pts;
        if let Some(slot) = steep_pts.get_mut(3) {
            slot.2 = 14.0;
        }
        let steep_samples = polyline_samples(&steep_pts);
        let mut ws_patch = OutlineWorkspace::new();
        let patch_opts = OutlineOptions {
            fold_rule: FoldRule::Patch,
            splits_turns: false,
            ..OutlineOptions::default()
        };
        build_ribbon_outline(&steep_samples, &patch_opts, &mut ws_patch);
        assert!(ws_patch.patched_count > 0);
        assert_ne!(ws_patch.turn_discs.len(), 0);

        let mut rings_patch = Vec::new();
        extract_closed_ccw_rings(&ws_patch, &patch_opts, &mut rings_patch);
        assert_ne!(rings_patch.len(), 0);
        for ring in &rings_patch {
            assert!(signed_area_f64(ring) > 0.0);
            assert_eq!(count_ring_self_intersections(ring), 0);
        }
    }

    #[test]
    fn closed_ccw_ring_has_positive_signed_area_and_zero_self_intersections() {
        // 170-degree hairpin turn (radius = 8.0 pt) with canonical 45-deg split + FoldRule::Trim.
        let deg170 = 170.0_f64.to_radians();
        let turn_dir = Vec2::new(deg170.cos(), deg170.sin());
        let p0 = (0.0, 0.0, 8.0);
        let p1 = (40.0, 0.0, 8.0);
        let p2 = (40.0 + 40.0 * turn_dir.x, 40.0 * turn_dir.y, 8.0);
        let samples = polyline_samples(&[p0, p1, p2]);

        let opts = OutlineOptions::default();
        let mut ws = OutlineWorkspace::new();
        build_ribbon_outline(&samples, &opts, &mut ws);

        assert_eq!(ws.split_indices, vec![1]);
        assert_eq!(ws.sub_ribbons.len(), 2);

        let mut rings = Vec::new();
        extract_closed_ccw_rings(&ws, &opts, &mut rings);
        assert_eq!(rings.len(), 2);

        for ring in &rings {
            assert!(ring.len() >= 6);
            assert!(signed_area_f64(ring) > 100.0);
            assert_eq!(count_ring_self_intersections(ring), 0);
        }

        // Verify Flat cap mode also yields positive CCW area and 0 self-intersections.
        let flat_opts = OutlineOptions {
            cap_style: CapStyle::Flat,
            ..OutlineOptions::default()
        };
        build_ribbon_outline(&samples, &flat_opts, &mut ws);
        extract_closed_ccw_rings(&ws, &flat_opts, &mut rings);
        assert_eq!(rings.len(), 2);
        for ring in &rings {
            assert!(signed_area_f64(ring) > 100.0);
            assert_eq!(count_ring_self_intersections(ring), 0);
        }
    }

    #[test]
    fn workspace_preallocates_and_handles_edge_cases_without_realloc() {
        let mut ws = OutlineWorkspace::new();
        let cap_edges = ws.edges.capacity();
        let cap_subs = ws.sub_ribbons.capacity();
        let cap_splits = ws.split_indices.capacity();
        let cap_discs = ws.turn_discs.capacity();

        assert!(cap_edges >= 4096);
        assert!(cap_subs >= 512);
        assert!(cap_splits >= 512);
        assert!(cap_discs >= 512);

        let opts = OutlineOptions::default();

        // Empty input
        build_ribbon_outline(&[], &opts, &mut ws);
        assert_eq!(ws.edges.len(), 0);
        assert_eq!(ws.sub_ribbons.len(), 0);

        // Single-point tap dot
        let single = [make_sample(10.0, 20.0, 1.0, 0.0, 5.0, 0.0)];
        build_ribbon_outline(&single, &opts, &mut ws);
        assert_eq!(ws.edges.len(), 1);
        assert_eq!(ws.sub_ribbons.len(), 1);
        let mut rings = Vec::new();
        extract_closed_ccw_rings(&ws, &opts, &mut rings);
        assert_eq!(rings.len(), 1);
        assert!(signed_area_f64(&rings[0]) > 70.0);
        assert_eq!(count_ring_self_intersections(&rings[0]), 0);

        // Coincident + NaN resilience
        let bad = [
            make_sample(0.0, 0.0, 0.0, 0.0, -3.0, 0.0),
            make_sample(0.0, 0.0, 0.0, 0.0, f64::NAN, 0.0),
            make_sample(f64::NAN, 1.0, 1.0, 0.0, 4.0, 1.0),
            make_sample(10.0, 0.0, 1.0, 0.0, 4.0, 10.0),
        ];
        build_ribbon_outline(&bad, &opts, &mut ws);
        for edge in &ws.edges {
            assert!(edge.center.is_finite());
            assert!(edge.left.is_finite());
            assert!(edge.right.is_finite());
            assert!(edge.radius >= 0.0 && edge.radius.is_finite());
        }

        // Capacities must never have grown (0 reallocations).
        assert_eq!(ws.edges.capacity(), cap_edges);
        assert_eq!(ws.sub_ribbons.capacity(), cap_subs);
        assert_eq!(ws.split_indices.capacity(), cap_splits);
        assert_eq!(ws.turn_discs.capacity(), cap_discs);
    }
}
