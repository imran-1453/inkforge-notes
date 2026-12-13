//! Adaptive Simpson arc-length quadrature and cubic Bézier resampling for `T-005`.
//!
//! All hot-path quadrature and subdivision routines use fixed-size stack buffers (zero heap
//! allocations) and never panic on degenerate or non-finite inputs.

use kurbo::{CubicBez, Point};

use crate::vec2::Vec2;

/// Maximum recursion/subdivision depth permitted for [`adaptive_simpson_arc_length`] (`Spec §4.B`).
pub const ADAPTIVE_SIMPSON_MAX_DEPTH: u32 = 10;

/// Default arc-length integration tolerance in PDF points (`Spec §4.B`).
pub const ADAPTIVE_SIMPSON_DEFAULT_TOL: f64 = 1e-4;

/// Fixed DFS stack capacity for iterative Adaptive Simpson quadrature (`depth <= 10` needs `<= 11`).
const SIMPSON_STACK_CAP: usize = 32;

/// Maximum binary subdivision depth per cubic span in [`sample_by_arclen_bounded`].
const SUBDIV_MAX_DEPTH: u32 = 12;

/// Fixed DFS stack capacity for iterative cubic Bézier subdivision (`depth <= 12` needs `<= 13`).
const SUBDIV_STACK_CAP: usize = 32;

/// Minimum curve length treated as non-degenerate when resampling a cubic Bézier span.
const MIN_NONZERO_ARC_LEN: f64 = 1e-9;

/// Default maximum subdivision step length fallback (PDF points) if caller passes non-positive input.
const DEFAULT_MAX_SEGMENT_PT: f64 = 1.0;

/// Default quadratic flatness tolerance fallback (PDF points) if caller passes non-positive input.
const DEFAULT_FLATNESS_TOL_PT: f64 = 0.15;

/// Resampled centerline point with unit tangent, monotonic half-width radius, and arc length.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct CenterlineSample {
    /// Position along the centerline in PDF points.
    pub pos: Vec2,
    /// Unit forward tangent vector along the centerline.
    pub tangent: Vec2,
    /// Half-width radius in PDF points (guaranteed finite and `>= 0.0`).
    pub radius: f64,
    /// Cumulative arc length from the start of the stroke in PDF points.
    pub arc_length: f64,
}

/// Evaluates the `L_inf` quadratic flatness criterion (`Spec §4.B`).
///
/// Computes `d = |0.5 * p1 - 0.25 * (p0 + p2)|` and returns `true` when
/// `max(d.x, d.y) > flatness_tol`. Returns `false` if any input is non-finite.
#[must_use]
pub fn quad_too_curvy(p0: Vec2, p1: Vec2, p2: Vec2, flatness_tol: f64) -> bool {
    if !p0.is_finite() || !p1.is_finite() || !p2.is_finite() || !flatness_tol.is_finite() {
        return false;
    }
    let tol = flatness_tol.max(0.0);
    let dev_x = (0.5 * p1.x - 0.25 * (p0.x + p2.x)).abs();
    let dev_y = (0.5 * p1.y - 0.25 * (p0.y + p2.y)).abs();
    dev_x.max(dev_y) > tol
}

/// Evaluates a [`kurbo::CubicBez`] at parameter `t` (typically in `[0.0, 1.0]`).
#[must_use]
pub fn cubic_eval(bez: CubicBez, t: f64) -> Vec2 {
    let mt = 1.0 - t;
    let mt2 = mt * mt;
    let t2 = t * t;
    let b0 = mt2 * mt;
    let b1 = 3.0 * mt2 * t;
    let b2 = 3.0 * mt * t2;
    let b3 = t2 * t;

    Vec2::new(
        b0 * bez.p0.x + b1 * bez.p1.x + b2 * bez.p2.x + b3 * bez.p3.x,
        b0 * bez.p0.y + b1 * bez.p1.y + b2 * bez.p2.y + b3 * bez.p3.y,
    )
}

/// Evaluates the first derivative `B'(t)` of a [`kurbo::CubicBez`] at parameter `t`.
#[must_use]
pub fn cubic_deriv(bez: CubicBez, t: f64) -> Vec2 {
    let mt = 1.0 - t;
    let w0 = 3.0 * mt * mt;
    let w1 = 6.0 * mt * t;
    let w2 = 3.0 * t * t;

    let seg01 = Vec2::new(bez.p1.x - bez.p0.x, bez.p1.y - bez.p0.y);
    let seg12 = Vec2::new(bez.p2.x - bez.p1.x, bez.p2.y - bez.p1.y);
    let seg23 = Vec2::new(bez.p3.x - bez.p2.x, bez.p3.y - bez.p2.y);

    Vec2::new(
        w0 * seg01.x + w1 * seg12.x + w2 * seg23.x,
        w0 * seg01.y + w1 * seg12.y + w2 * seg23.y,
    )
}

/// Stack frame for iterative Adaptive Simpson quadrature.
#[derive(Copy, Clone, Default)]
struct SimpsonFrame {
    t_start: f64,
    t_end: f64,
    f_start: f64,
    f_mid: f64,
    f_end: f64,
    whole: f64,
    tol: f64,
    depth: u32,
}

/// Computes the Euclidean speed `||B'(t)||_2`, returning `0.0` if non-finite.
#[inline]
fn cubic_speed(bez: CubicBez, t: f64) -> f64 {
    let speed = cubic_deriv(bez, t).length();
    if speed.is_finite() {
        speed
    } else {
        0.0
    }
}

/// Returns `true` when all four control points of `bez` have finite coordinates.
#[inline]
fn cubic_is_finite(bez: CubicBez) -> bool {
    bez.p0.x.is_finite()
        && bez.p0.y.is_finite()
        && bez.p1.x.is_finite()
        && bez.p1.y.is_finite()
        && bez.p2.x.is_finite()
        && bez.p2.y.is_finite()
        && bez.p3.x.is_finite()
        && bez.p3.y.is_finite()
}

/// Integrates the arc length of `bez` over `[t0, t1]` via iterative Adaptive Simpson quadrature.
///
/// Uses a fixed stack bounded by `max_depth.min(ADAPTIVE_SIMPSON_MAX_DEPTH)` (`<= 10`), zero heap
/// allocations, and Richardson extrapolation `(S_l + S_r) + (S_l + S_r - S) / 15.0` once
/// `|S_l + S_r - S| <= 15 * tol` or `depth == 0` (`Spec §4.B`).
#[must_use]
pub fn adaptive_simpson_arc_length(
    bez: CubicBez,
    t0: f64,
    t1: f64,
    tol: f64,
    max_depth: u32,
) -> f64 {
    if !cubic_is_finite(bez) || !t0.is_finite() || !t1.is_finite() {
        return 0.0;
    }
    let (t_lo, t_hi) = if t0 <= t1 { (t0, t1) } else { (t1, t0) };
    let span = t_hi - t_lo;
    if !span.is_finite() || span <= 1e-15 {
        return 0.0;
    }

    let eff_tol = if tol.is_finite() && tol > 0.0 {
        tol
    } else {
        ADAPTIVE_SIMPSON_DEFAULT_TOL
    };
    let clamped_depth = max_depth.min(ADAPTIVE_SIMPSON_MAX_DEPTH);

    let t_mid0 = f64::midpoint(t_lo, t_hi);
    let f_start0 = cubic_speed(bez, t_lo);
    let f_mid0 = cubic_speed(bez, t_mid0);
    let f_end0 = cubic_speed(bez, t_hi);
    let whole0 = (span / 6.0) * (f_start0 + 4.0 * f_mid0 + f_end0);

    let mut stack = [SimpsonFrame::default(); SIMPSON_STACK_CAP];
    let mut sp: usize = 0;
    if let Some(slot) = stack.get_mut(sp) {
        *slot = SimpsonFrame {
            t_start: t_lo,
            t_end: t_hi,
            f_start: f_start0,
            f_mid: f_mid0,
            f_end: f_end0,
            whole: whole0,
            tol: eff_tol,
            depth: clamped_depth,
        };
        sp = 1;
    }

    let mut total = 0.0_f64;
    while sp > 0 {
        sp -= 1;
        let Some(&frame) = stack.get(sp) else {
            break;
        };

        let t_mid = f64::midpoint(frame.t_start, frame.t_end);
        let t_left_mid = f64::midpoint(frame.t_start, t_mid);
        let t_right_mid = f64::midpoint(t_mid, frame.t_end);
        let f_left_mid = cubic_speed(bez, t_left_mid);
        let f_right_mid = cubic_speed(bez, t_right_mid);

        let half_span = 0.5 * (frame.t_end - frame.t_start);
        let simpson_left = (half_span / 6.0) * (frame.f_start + 4.0 * f_left_mid + frame.f_mid);
        let simpson_right = (half_span / 6.0) * (frame.f_mid + 4.0 * f_right_mid + frame.f_end);
        let delta = simpson_left + simpson_right - frame.whole;

        if delta.abs() <= 15.0 * frame.tol || frame.depth == 0 || sp + 2 > SIMPSON_STACK_CAP {
            total += simpson_left + simpson_right + delta / 15.0;
        } else {
            let next_tol = frame.tol * 0.5;
            let next_depth = frame.depth - 1;
            if let Some(slot) = stack.get_mut(sp) {
                *slot = SimpsonFrame {
                    t_start: t_mid,
                    t_end: frame.t_end,
                    f_start: frame.f_mid,
                    f_mid: f_right_mid,
                    f_end: frame.f_end,
                    whole: simpson_right,
                    tol: next_tol,
                    depth: next_depth,
                };
                sp += 1;
            }
            if let Some(slot) = stack.get_mut(sp) {
                *slot = SimpsonFrame {
                    t_start: frame.t_start,
                    t_end: t_mid,
                    f_start: frame.f_start,
                    f_mid: f_left_mid,
                    f_end: frame.f_mid,
                    whole: simpson_left,
                    tol: next_tol,
                    depth: next_depth,
                };
                sp += 1;
            }
        }
    }

    if total.is_finite() {
        total.max(0.0)
    } else {
        0.0
    }
}

/// Converts a [`kurbo::Point`] to [`Vec2`].
#[inline]
fn point_to_vec2(pt: Point) -> Vec2 {
    Vec2::new(pt.x, pt.y)
}

/// Midpoint of two [`kurbo::Point`] values.
#[inline]
fn point_midpoint(first: Point, second: Point) -> Point {
    Point::new(
        f64::midpoint(first.x, second.x),
        f64::midpoint(first.y, second.y),
    )
}

/// Splits a cubic Bézier at `t = 0.5` using exact de Casteljau subdivision.
#[inline]
fn split_cubic_midpoint(bez: CubicBez) -> (CubicBez, CubicBez) {
    let left_ctrl = point_midpoint(bez.p0, bez.p1);
    let mid_ctrl = point_midpoint(bez.p1, bez.p2);
    let right_ctrl = point_midpoint(bez.p2, bez.p3);
    let left_inner = point_midpoint(left_ctrl, mid_ctrl);
    let right_inner = point_midpoint(mid_ctrl, right_ctrl);
    let split_pt = point_midpoint(left_inner, right_inner);
    (
        CubicBez::new(bez.p0, left_ctrl, left_inner, split_pt),
        CubicBez::new(split_pt, right_inner, right_ctrl, bez.p3),
    )
}

/// Checks cubic flatness against `flatness_tol` via degree-reduced quadratic control checks.
///
/// For any degree-elevated quadratic `(P0, P1, P2)`, both `q_left = 1.5*p1 - 0.5*p0` and
/// `q_right = 1.5*p2 - 0.5*p3` recover `P1` identically, while general cubics (including S-curves
/// with symmetric inflection) are tested without cancellation.
#[inline]
fn cubic_too_curvy(bez: CubicBez, flatness_tol: f64) -> bool {
    let p0 = point_to_vec2(bez.p0);
    let p1 = point_to_vec2(bez.p1);
    let p2 = point_to_vec2(bez.p2);
    let p3 = point_to_vec2(bez.p3);

    let q_left = p1.scale(1.5) - p0.scale(0.5);
    let q_right = p2.scale(1.5) - p3.scale(0.5);
    quad_too_curvy(p0, q_left, p3, flatness_tol) || quad_too_curvy(p0, q_right, p3, flatness_tol)
}

/// Computes a finite unit tangent along `bez` at `t`, falling back gracefully on zero derivatives.
fn safe_cubic_tangent(bez: CubicBez, t: f64, fallback: Vec2) -> Vec2 {
    if let Some(dir) = cubic_deriv(bez, t).safe_normalize() {
        return dir;
    }

    let nudged_t = if t < 0.5 {
        (t + 1e-4).min(1.0)
    } else {
        (t - 1e-4).max(0.0)
    };
    if let Some(dir) = cubic_deriv(bez, nudged_t).safe_normalize() {
        return dir;
    }

    let p0 = point_to_vec2(bez.p0);
    let p1 = point_to_vec2(bez.p1);
    let p2 = point_to_vec2(bez.p2);
    let p3 = point_to_vec2(bez.p3);

    for candidate in [p3 - p0, p2 - p0, p3 - p1, p1 - p0, p3 - p2] {
        if let Some(dir) = candidate.safe_normalize() {
            return dir;
        }
    }

    fallback.safe_normalize().unwrap_or(Vec2::new(1.0, 0.0))
}

/// Sanitizes a half-width radius so it is always finite and non-negative.
#[inline]
fn sanitize_radius(radius: f64) -> f64 {
    if radius.is_finite() {
        radius.max(0.0)
    } else {
        0.0
    }
}

/// Stack frame for iterative arc-length and flatness subdivision of a cubic Bézier span.
#[derive(Copy, Clone)]
struct SubdivFrame {
    t_start: f64,
    t_end: f64,
    sub: CubicBez,
    seg_len: f64,
    depth: u32,
}

impl Default for SubdivFrame {
    fn default() -> Self {
        Self {
            t_start: 0.0,
            t_end: 1.0,
            sub: CubicBez::new(Point::ZERO, Point::ZERO, Point::ZERO, Point::ZERO),
            seg_len: 0.0,
            depth: 0,
        }
    }
}

/// Resamples a [`kurbo::CubicBez`] by arc length and quadratic flatness, appending to `out`.
///
/// Every emitted step satisfies `delta_s <= max_segment_pt` and [`quad_too_curvy`] flatness
/// `<= flatness_tol_pt`. Radius is always interpolated linearly and monotonically as
/// `max(0.0, r0 + (r1 - r0) * t)` to prevent Catmull-Rom negative overshoot.
///
/// If `out` is empty, the initial sample at `t = 0.0` is emitted; otherwise only `t > 0.0..=1.0`
/// samples are appended so adjacent spans never duplicate boundary samples. Returns the updated
/// cumulative arc length.
pub fn sample_by_arclen(
    bez: CubicBez,
    r0: f64,
    r1: f64,
    start_arc_length: f64,
    max_segment_pt: f64,
    flatness_tol_pt: f64,
    out: &mut Vec<CenterlineSample>,
) -> f64 {
    sample_by_arclen_bounded(
        bez,
        r0,
        r1,
        start_arc_length,
        max_segment_pt,
        flatness_tol_pt,
        out,
        usize::MAX,
    )
}

/// Emits linearly spaced parameter samples along a long flat leaf segment.
#[allow(clippy::too_many_arguments)]
fn emit_linear_substeps(
    bez: CubicBez,
    frame: SubdivFrame,
    r0_safe: f64,
    r1_safe: f64,
    eff_max_seg: f64,
    cum_arc: &mut f64,
    last_tangent: &mut Vec2,
    out: &mut Vec<CenterlineSample>,
    max_total_len: usize,
) -> bool {
    let remaining_cap = max_total_len.saturating_sub(out.len());
    let desired_steps = (frame.seg_len / eff_max_seg).ceil().max(1.0) as usize;
    let steps = desired_steps.min(remaining_cap.max(1));
    let dt = (frame.t_end - frame.t_start) / (steps as f64);
    let ds = frame.seg_len / (steps as f64);

    for step in 1..=steps {
        if out.len() >= max_total_len {
            return true;
        }
        let t_val = if step == steps {
            frame.t_end
        } else {
            (step as f64).mul_add(dt, frame.t_start)
        };
        *cum_arc += ds;
        let tangent = safe_cubic_tangent(bez, t_val, *last_tangent);
        let radius = (r1_safe - r0_safe).mul_add(t_val, r0_safe).max(0.0);
        out.push(CenterlineSample {
            pos: cubic_eval(bez, t_val),
            tangent,
            radius,
            arc_length: *cum_arc,
        });
        *last_tangent = tangent;
    }
    false
}

/// Pushes the right and left de Casteljau halves of `frame` onto the iterative subdivision stack.
fn push_subdivided_children(
    frame: SubdivFrame,
    stack: &mut [SubdivFrame; SUBDIV_STACK_CAP],
    sp: &mut usize,
) {
    let t_mid = f64::midpoint(frame.t_start, frame.t_end);
    let (left_bez, right_bez) = split_cubic_midpoint(frame.sub);
    let left_len = adaptive_simpson_arc_length(left_bez, 0.0, 1.0, ADAPTIVE_SIMPSON_DEFAULT_TOL, 8)
        .min(frame.seg_len);
    let right_len = (frame.seg_len - left_len).max(0.0);
    let next_depth = frame.depth + 1;

    if let Some(slot) = stack.get_mut(*sp) {
        *slot = SubdivFrame {
            t_start: t_mid,
            t_end: frame.t_end,
            sub: right_bez,
            seg_len: right_len,
            depth: next_depth,
        };
        *sp += 1;
    }
    if let Some(slot) = stack.get_mut(*sp) {
        *slot = SubdivFrame {
            t_start: frame.t_start,
            t_end: t_mid,
            sub: left_bez,
            seg_len: left_len,
            depth: next_depth,
        };
        *sp += 1;
    }
}

/// Capacity-bounded variant of [`sample_by_arclen`] that never grows `out` beyond `max_total_len`.
///
/// Passing `max_total_len <= out.capacity()` guarantees zero heap reallocations on the hot path.
#[allow(clippy::too_many_arguments)]
pub fn sample_by_arclen_bounded(
    bez: CubicBez,
    r0: f64,
    r1: f64,
    start_arc_length: f64,
    max_segment_pt: f64,
    flatness_tol_pt: f64,
    out: &mut Vec<CenterlineSample>,
    max_total_len: usize,
) -> f64 {
    let base_arc = if start_arc_length.is_finite() {
        start_arc_length.max(0.0)
    } else {
        0.0
    };
    if !cubic_is_finite(bez) {
        return base_arc;
    }

    let r0_safe = sanitize_radius(r0);
    let r1_safe = sanitize_radius(r1);
    let eff_max_seg = if max_segment_pt.is_finite() && max_segment_pt > 0.0 {
        max_segment_pt.max(1e-4)
    } else {
        DEFAULT_MAX_SEGMENT_PT
    };
    let eff_flatness = if flatness_tol_pt.is_finite() && flatness_tol_pt > 0.0 {
        flatness_tol_pt.max(1e-6)
    } else {
        DEFAULT_FLATNESS_TOL_PT
    };

    let mut last_tangent = out
        .last()
        .map_or(Vec2::new(1.0, 0.0), |sample| sample.tangent);

    if out.is_empty() && out.len() < max_total_len {
        let start_tangent = safe_cubic_tangent(bez, 0.0, last_tangent);
        out.push(CenterlineSample {
            pos: point_to_vec2(bez.p0),
            tangent: start_tangent,
            radius: r0_safe,
            arc_length: base_arc,
        });
        last_tangent = start_tangent;
    }

    let total_len = adaptive_simpson_arc_length(
        bez,
        0.0,
        1.0,
        ADAPTIVE_SIMPSON_DEFAULT_TOL,
        ADAPTIVE_SIMPSON_MAX_DEPTH,
    );
    if total_len <= MIN_NONZERO_ARC_LEN {
        return base_arc;
    }
    if out.len() >= max_total_len {
        return base_arc + total_len;
    }

    let mut stack = [SubdivFrame::default(); SUBDIV_STACK_CAP];
    let mut sp: usize = 0;
    if let Some(slot) = stack.get_mut(sp) {
        *slot = SubdivFrame {
            t_start: 0.0,
            t_end: 1.0,
            sub: bez,
            seg_len: total_len,
            depth: 0,
        };
        sp = 1;
    }

    let mut cum_arc = base_arc;
    while sp > 0 {
        if out.len() >= max_total_len {
            return base_arc + total_len;
        }
        sp -= 1;
        let Some(&frame) = stack.get(sp) else {
            break;
        };

        let too_long = frame.seg_len > eff_max_seg;
        let too_curvy = cubic_too_curvy(frame.sub, eff_flatness);

        if (too_long || too_curvy) && frame.depth < SUBDIV_MAX_DEPTH && sp + 2 <= SUBDIV_STACK_CAP {
            push_subdivided_children(frame, &mut stack, &mut sp);
        } else if too_long {
            if emit_linear_substeps(
                bez,
                frame,
                r0_safe,
                r1_safe,
                eff_max_seg,
                &mut cum_arc,
                &mut last_tangent,
                out,
                max_total_len,
            ) {
                return base_arc + total_len;
            }
        } else {
            cum_arc += frame.seg_len;
            let t_val = frame.t_end;
            let tangent = safe_cubic_tangent(bez, t_val, last_tangent);
            let radius = (r1_safe - r0_safe).mul_add(t_val, r0_safe).max(0.0);
            out.push(CenterlineSample {
                pos: cubic_eval(bez, t_val),
                tangent,
                radius,
                arc_length: cum_arc,
            });
            last_tangent = tangent;
        }
    }

    cum_arc
}

#[cfg(test)]
mod tests {
    use core::f64::consts::PI;

    use super::*;

    #[test]
    fn adaptive_simpson_circle_quarter_arc() {
        // Spec §5 test 2: R = 100 pt quarter circle cubic Bezier with k = 0.55228475.
        let radius = 100.0_f64;
        let kappa = 0.552_284_75_f64 * radius;
        let bez = CubicBez::new(
            Point::new(radius, 0.0),
            Point::new(radius, kappa),
            Point::new(kappa, radius),
            Point::new(0.0, radius),
        );

        let arc = adaptive_simpson_arc_length(
            bez,
            0.0,
            1.0,
            ADAPTIVE_SIMPSON_DEFAULT_TOL,
            ADAPTIVE_SIMPSON_MAX_DEPTH,
        );
        let expected = 50.0 * PI;
        let err = (arc - expected).abs();
        assert!(
            err < 0.05,
            "quarter-arc length {arc:.6} deviated from 50*PI ({expected:.6}) by {err:.6} pt"
        );

        // Reversed interval bounds still produce positive arc length without panicking.
        let rev = adaptive_simpson_arc_length(
            bez,
            1.0,
            0.0,
            ADAPTIVE_SIMPSON_DEFAULT_TOL,
            ADAPTIVE_SIMPSON_MAX_DEPTH,
        );
        assert!((rev - arc).abs() < 1e-9);
    }

    #[test]
    fn quad_too_curvy_threshold() {
        let p0 = Vec2::new(0.0, 0.0);
        let p2 = Vec2::new(10.0, 0.0);

        // Straight line: control point at midpoint -> deviation == 0.0 -> false.
        assert!(!quad_too_curvy(p0, Vec2::new(5.0, 0.0), p2, 0.15));

        // Deviation = |0.5 * 0.28 - 0| = 0.14 <= 0.15 -> false.
        assert!(!quad_too_curvy(p0, Vec2::new(5.0, 0.28), p2, 0.15));

        // Deviation = |0.5 * 0.32 - 0| = 0.16 > 0.15 -> true.
        assert!(quad_too_curvy(p0, Vec2::new(5.0, 0.32), p2, 0.15));

        // Non-finite inputs safely return false.
        assert!(!quad_too_curvy(
            Vec2::new(f64::NAN, 0.0),
            Vec2::new(5.0, 10.0),
            p2,
            0.15
        ));
        assert!(!quad_too_curvy(p0, Vec2::new(5.0, 10.0), p2, f64::NAN));
    }

    #[test]
    fn sample_by_arclen_monotonic_radius_and_step_bound() {
        let radius = 50.0_f64;
        let kappa = 0.552_284_75_f64 * radius;
        let bez = CubicBez::new(
            Point::new(radius, 0.0),
            Point::new(radius, kappa),
            Point::new(kappa, radius),
            Point::new(0.0, radius),
        );

        let mut samples = Vec::with_capacity(256);
        let max_seg = 1.0;
        let end_arc = sample_by_arclen(bez, 0.5, 12.0, 0.0, max_seg, 0.15, &mut samples);

        assert!(samples.len() >= 70);
        let expected_arc = 25.0 * PI;
        assert!((end_arc - expected_arc).abs() < 0.05);

        for pair in samples.windows(2) {
            let a = pair[0];
            let b = pair[1];
            let chord = a.pos.distance_to(b.pos);
            let ds = b.arc_length - a.arc_length;
            assert!(chord <= max_seg + 1e-6);
            assert!(ds >= 0.0 && ds <= max_seg + 1e-6);
            assert!(b.radius >= a.radius - 1e-12);
            assert!(b.radius >= 0.0 && b.radius <= 12.0 + 1e-12);
            assert!((b.tangent.length() - 1.0).abs() < 1e-9);
        }

        // Bounded sampling respects capacity without reallocating.
        let mut bounded = Vec::with_capacity(8);
        let cap_before = bounded.capacity();
        let _ = sample_by_arclen_bounded(bez, 1.0, 2.0, 0.0, 1.0, 0.15, &mut bounded, cap_before);
        assert_eq!(bounded.len(), cap_before);
        assert_eq!(bounded.capacity(), cap_before);
    }

    #[test]
    fn cubic_eval_and_deriv_endpoints_and_degenerate_inputs() {
        let line = CubicBez::new(
            Point::new(0.0, 0.0),
            Point::new(10.0, 0.0),
            Point::new(20.0, 0.0),
            Point::new(30.0, 0.0),
        );
        assert_eq!(cubic_eval(line, 0.0), Vec2::new(0.0, 0.0));
        assert_eq!(cubic_eval(line, 0.5), Vec2::new(15.0, 0.0));
        assert_eq!(cubic_eval(line, 1.0), Vec2::new(30.0, 0.0));
        assert_eq!(cubic_deriv(line, 0.0), Vec2::new(30.0, 0.0));
        assert_eq!(cubic_deriv(line, 0.5), Vec2::new(30.0, 0.0));
        assert_eq!(cubic_deriv(line, 1.0), Vec2::new(30.0, 0.0));

        let nan_bez = CubicBez::new(
            Point::new(f64::NAN, 0.0),
            Point::new(1.0, 0.0),
            Point::new(2.0, 0.0),
            Point::new(3.0, 0.0),
        );
        assert!((adaptive_simpson_arc_length(nan_bez, 0.0, 1.0, 1e-4, 10) - 0.0).abs() < 1e-12);
    }
}
