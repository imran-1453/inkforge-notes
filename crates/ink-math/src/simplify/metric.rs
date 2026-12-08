//! 3D `(x, y, lambda * r)` point-to-segment distance metric and zoom-aware effective tolerance (`T-004`).
//!
//! Implements Spec §4.1 and §4.2 (`docs/specs/01_ink_math_signal_processing.md`) using `f64`
//! intermediate precision, zero heap allocations, and panic-free degenerate/non-finite guards.
//!
//! The combined L1 error metric `E(P; A, B) = d_pos + lambda * d_rad` directly bounds the
//! worst-case outer ribbon-edge Hausdorff deviation when the centerline deviates by `d_pos` and
//! the half-width deviates by `d_rad`.

use ink_contracts::StrokePoint;

use crate::options::ZoomRule;
use crate::vec2::hypot;

/// Minimum viewport zoom scale clamp for [`ZoomRule::Screen`] (`0.05`).
pub const MIN_SCREEN_ZOOM: f64 = 0.05;

/// Minimum squared 2D segment length (`1e-12 pt^2`) below which projection falls back to
/// time-proportional interpolation for stationary pressure ramps.
pub const MIN_SEGMENT_LEN_SQ: f64 = 1e-12;

/// Minimum segment duration clamp (`1e-9 s`) used in stationary time-proportional fallback to
/// prevent division by zero when timestamps coincide.
pub const MIN_TIME_SPAN_S: f64 = 1e-9;

/// Computes the zoom-aware effective simplification tolerance `eps_eff` (in PDF points) for
/// online 3D Ramer-Douglas-Peucker (`T-004`).
///
/// - [`ZoomRule::Page`] — `base_tolerance_pt`
/// - [`ZoomRule::Screen`] — `base_tolerance_pt / zoom_scale.max(MIN_SCREEN_ZOOM)`
/// - [`ZoomRule::ScreenWhenZoomedIn`] — `base_tolerance_pt / zoom_scale.max(1.0)`
///
/// Non-finite or non-positive `base_tolerance_pt` returns `0.0`. Non-finite `zoom_scale` falls
/// back safely to unit zoom (`1.0`), and non-positive finite `zoom_scale` is clamped by the rule's
/// lower bound (`MIN_SCREEN_ZOOM` or `1.0`). The returned value is always finite and `>= 0.0`.
#[must_use]
pub fn effective_tolerance(base_tolerance_pt: f64, zoom_scale: f64, rule: ZoomRule) -> f64 {
    if !base_tolerance_pt.is_finite() || base_tolerance_pt <= 0.0 {
        return 0.0;
    }

    let eff = match rule {
        ZoomRule::Page => base_tolerance_pt,
        ZoomRule::Screen => {
            let denom = if zoom_scale.is_finite() {
                zoom_scale.max(MIN_SCREEN_ZOOM)
            } else {
                1.0
            };
            base_tolerance_pt / denom
        }
        ZoomRule::ScreenWhenZoomedIn => {
            let denom = if zoom_scale.is_finite() {
                zoom_scale.max(1.0)
            } else {
                1.0
            };
            base_tolerance_pt / denom
        }
    };

    if eff.is_finite() && eff >= 0.0 {
        eff
    } else if eff.is_infinite() && eff.is_sign_positive() {
        f64::MAX
    } else {
        0.0
    }
}

/// Computes the 3D `(x, y, lambda * r)` point-to-segment deviation `E(P; A, B)` in `f64` precision.
///
/// Given segment endpoints `a` and `b` and interior candidate `p` (with radius `r = 0.5 * width`),
/// projects `p` onto the 2D segment `AB` whenever `||B_xy - A_xy||^2 > MIN_SEGMENT_LEN_SQ`. For
/// degenerate zero-length segments (stationary stylus pressure ramps), falls back to
/// time-proportional interpolation:
/// `t = clamp((t_p_s - t_a_s) / max(t_b_s - t_a_s, MIN_TIME_SPAN_S), 0.0, 1.0)`.
///
/// Returns `d_pos + lambda.max(0.0) * d_rad`, guaranteed finite and `>= 0.0` with zero heap
/// allocations and zero panics even on `NaN`, `±Inf`, equal timestamps, or negative `lambda`.
#[must_use]
#[allow(clippy::similar_names)]
pub fn point_to_segment_3d_distance(
    p: &StrokePoint,
    a: &StrokePoint,
    b: &StrokePoint,
    t_p_s: f64,
    t_a_s: f64,
    t_b_s: f64,
    radius_weight_lambda: f64,
) -> f64 {
    distance_3d_impl(
        p,
        a,
        b,
        || time_fraction(t_p_s, t_a_s, t_b_s),
        radius_weight_lambda,
    )
}

/// Computes the 3D `(x, y, lambda * r)` point-to-segment deviation `E(P; A, B)` using an explicit
/// `fallback_t` parameter (clamped to `[0.0, 1.0]`) when `||B_xy - A_xy||^2 <= MIN_SEGMENT_LEN_SQ`.
///
/// All intermediate arithmetic runs in `f64` with `r = 0.5 * f64::from(pt.width)`. Non-finite
/// point coordinates/widths return `0.0`, and non-finite or negative `radius_weight_lambda` is
/// clamped to `0.0`. The returned value is always finite and `>= 0.0`.
#[must_use]
pub fn point_to_segment_3d_distance_with_t(
    p: &StrokePoint,
    a: &StrokePoint,
    b: &StrokePoint,
    fallback_t: f64,
    radius_weight_lambda: f64,
) -> f64 {
    distance_3d_impl(p, a, b, || fallback_t, radius_weight_lambda)
}

#[inline]
fn distance_3d_impl<F>(
    p: &StrokePoint,
    a: &StrokePoint,
    b: &StrokePoint,
    fallback_t: F,
    radius_weight_lambda: f64,
) -> f64
where
    F: FnOnce() -> f64,
{
    let px = f64::from(p.x);
    let py = f64::from(p.y);
    let ax = f64::from(a.x);
    let ay = f64::from(a.y);
    let bx = f64::from(b.x);
    let by = f64::from(b.y);
    let rp = 0.5 * f64::from(p.width);
    let ra = 0.5 * f64::from(a.width);
    let rb = 0.5 * f64::from(b.width);

    if !(px.is_finite()
        && py.is_finite()
        && ax.is_finite()
        && ay.is_finite()
        && bx.is_finite()
        && by.is_finite()
        && rp.is_finite()
        && ra.is_finite()
        && rb.is_finite())
    {
        return 0.0;
    }

    let lambda = if radius_weight_lambda.is_finite() {
        radius_weight_lambda.max(0.0)
    } else {
        0.0
    };

    let dx = bx - ax;
    let dy = by - ay;
    let len_sq = dx.mul_add(dx, dy * dy);

    let t = if len_sq.is_finite() && len_sq > MIN_SEGMENT_LEN_SQ {
        let dot = (px - ax).mul_add(dx, (py - ay) * dy);
        clamp_unit(dot / len_sq)
    } else {
        clamp_unit(fallback_t())
    };

    let proj_x = t.mul_add(dx, ax);
    let proj_y = t.mul_add(dy, ay);
    let d_pos = hypot(px - proj_x, py - proj_y);

    let proj_r = t.mul_add(rb - ra, ra);
    let d_rad = (rp - proj_r).abs();

    let error = lambda.mul_add(d_rad, d_pos);
    if error.is_finite() && error >= 0.0 {
        error
    } else if error.is_infinite() && error.is_sign_positive() {
        f64::MAX
    } else {
        0.0
    }
}

/// Computes `clamp((point_time_s - start_time_s) / max(end_time_s - start_time_s, MIN_TIME_SPAN_S), 0.0, 1.0)` safely.
#[inline]
fn time_fraction(point_time_s: f64, start_time_s: f64, end_time_s: f64) -> f64 {
    if !(point_time_s.is_finite() && start_time_s.is_finite() && end_time_s.is_finite()) {
        return 0.0;
    }
    let span = (end_time_s - start_time_s).max(MIN_TIME_SPAN_S);
    if !span.is_finite() || span <= 0.0 {
        return 0.0;
    }
    clamp_unit((point_time_s - start_time_s) / span)
}

/// Panic-free clamp to `[0.0, 1.0]` that maps `NaN` to `0.0`.
#[inline]
fn clamp_unit(value: f64) -> f64 {
    if value.is_nan() || value <= 0.0 {
        0.0
    } else if value >= 1.0 {
        1.0
    } else {
        value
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
            ..StrokePoint::default()
        }
    }

    #[test]
    fn rdp_effective_tolerance_zoom_rules() {
        // ScreenWhenZoomedIn: 0.2 / max(zoom, 1.0)
        assert!((effective_tolerance(0.2, 5.0, ZoomRule::ScreenWhenZoomedIn) - 0.04).abs() < 1e-12);
        assert!((effective_tolerance(0.2, 0.5, ZoomRule::ScreenWhenZoomedIn) - 0.20).abs() < 1e-12);
        assert!((effective_tolerance(0.2, 1.0, ZoomRule::ScreenWhenZoomedIn) - 0.20).abs() < 1e-12);

        // Page: always base tolerance regardless of zoom
        assert!((effective_tolerance(0.2, 5.0, ZoomRule::Page) - 0.20).abs() < 1e-12);
        assert!((effective_tolerance(0.2, 0.25, ZoomRule::Page) - 0.20).abs() < 1e-12);

        // Screen: base / max(zoom, MIN_SCREEN_ZOOM = 0.05)
        assert!((effective_tolerance(0.2, 2.0, ZoomRule::Screen) - 0.10).abs() < 1e-12);
        assert!(
            (effective_tolerance(0.2, 0.01, ZoomRule::Screen) - (0.2 / MIN_SCREEN_ZOOM)).abs()
                < 1e-12
        );
        assert!(
            (effective_tolerance(0.2, 0.05, ZoomRule::Screen) - (0.2 / MIN_SCREEN_ZOOM)).abs()
                < 1e-12
        );

        // Non-finite and non-positive guards must never panic or return NaN/Inf/negative.
        for rule in [
            ZoomRule::Page,
            ZoomRule::Screen,
            ZoomRule::ScreenWhenZoomedIn,
        ] {
            for bad_base in [0.0, -0.2, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                let tol = effective_tolerance(bad_base, 2.0, rule);
                assert!(tol.is_finite() && tol.abs() < 1e-12);
            }
            for bad_zoom in [0.0, -3.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                let tol = effective_tolerance(0.2, bad_zoom, rule);
                assert!(tol.is_finite() && tol >= 0.0);
            }
        }
    }

    #[test]
    fn rdp_metric_zero_length_stationary_pressure_ramp() {
        // Stationary stylus at (10.0, 20.0): radius ramps linearly from 1.0 (w=2.0) to 3.0 (w=6.0)
        // between t = 1.0 s and t = 2.0 s.
        let a = pt(10.0, 20.0, 2.0);
        let b = pt(10.0, 20.0, 6.0);

        // Exact linear ramp point at t = 1.25 s -> expected t = 0.25, r = 1.5 (width = 3.0).
        let linear_p = pt(10.0, 20.0, 3.0);
        let err_linear = point_to_segment_3d_distance(&linear_p, &a, &b, 1.25, 1.0, 2.0, 1.0);
        assert!(err_linear.is_finite());
        assert!(err_linear.abs() < 1e-12);

        // Pressure inflection peak at t = 1.5 s -> expected linear r = 2.0, actual r = 4.0 (w = 8.0).
        let peak_p = pt(10.0, 20.0, 8.0);
        let err_peak = point_to_segment_3d_distance(&peak_p, &a, &b, 1.5, 1.0, 2.0, 1.0);
        assert!((err_peak - 2.0).abs() < 1e-12);

        let err_peak_weighted = point_to_segment_3d_distance(&peak_p, &a, &b, 1.5, 1.0, 2.0, 1.5);
        assert!((err_peak_weighted - 3.0).abs() < 1e-12);

        // Stationary endpoints with a displaced candidate P at (13.0, 24.0): d_pos = 5.0, d_rad = 2.0.
        let offset_p = pt(13.0, 24.0, 8.0);
        let err_offset = point_to_segment_3d_distance(&offset_p, &a, &b, 1.5, 1.0, 2.0, 1.0);
        assert!((err_offset - 7.0).abs() < 1e-12);

        // Direct fallback_t helper matches time-proportional result.
        let err_with_t = point_to_segment_3d_distance_with_t(&peak_p, &a, &b, 0.5, 1.0);
        assert!((err_with_t - 2.0).abs() < 1e-12);
    }

    #[test]
    fn rdp_metric_l1_position_plus_lambda_radius() {
        let a = pt(0.0, 0.0, 2.0); // r_a = 1.0
        let b = pt(10.0, 0.0, 6.0); // r_b = 3.0

        // 1. Pure position deviation (r_p matches linear interpolation r(0.5) = 2.0 -> width = 4.0).
        let pos_only = pt(5.0, 3.0, 4.0);
        let err_pos = point_to_segment_3d_distance(&pos_only, &a, &b, 0.5, 0.0, 1.0, 1.0);
        assert!((err_pos - 3.0).abs() < 1e-12);

        // 2. Pure radius deviation on centerline (d_pos = 0.0, r_p = 5.0 vs r(0.5) = 2.0 -> d_rad = 3.0).
        let rad_only = pt(5.0, 0.0, 10.0);
        assert!(
            (point_to_segment_3d_distance(&rad_only, &a, &b, 0.5, 0.0, 1.0, 1.0) - 3.0).abs()
                < 1e-12
        );
        assert!(
            (point_to_segment_3d_distance(&rad_only, &a, &b, 0.5, 0.0, 1.0, 0.5) - 1.5).abs()
                < 1e-12
        );
        assert!(point_to_segment_3d_distance(&rad_only, &a, &b, 0.5, 0.0, 1.0, 0.0).abs() < 1e-12);

        // 3. Combined L1 metric E = d_pos + lambda * d_rad (d_pos = 4.0, d_rad = 3.0).
        let combined = pt(5.0, 4.0, 10.0);
        assert!(
            (point_to_segment_3d_distance(&combined, &a, &b, 0.5, 0.0, 1.0, 1.0) - 7.0).abs()
                < 1e-12
        );
        assert!(
            (point_to_segment_3d_distance(&combined, &a, &b, 0.5, 0.0, 1.0, 2.0) - 10.0).abs()
                < 1e-12
        );

        // 4. Endpoint clamping when projection falls outside [0, 1].
        let before_a = pt(-3.0, 4.0, 2.0); // t clamps to 0.0 -> d_pos = 5.0, d_rad = 0.0
        assert!(
            (point_to_segment_3d_distance(&before_a, &a, &b, 0.0, 0.0, 1.0, 1.0) - 5.0).abs()
                < 1e-12
        );
        let beyond_b = pt(13.0, 4.0, 8.0); // t clamps to 1.0 -> d_pos = 5.0, d_rad = |4.0 - 3.0| = 1.0
        assert!(
            (point_to_segment_3d_distance(&beyond_b, &a, &b, 1.0, 0.0, 1.0, 1.0) - 6.0).abs()
                < 1e-12
        );
    }

    #[test]
    fn rdp_metric_degenerate_and_non_finite_guards() {
        let a = pt(4.0, 5.0, 2.0);
        let b = pt(4.0, 5.0, 6.0);
        let p = pt(4.0, 5.0, 4.0);

        // Equal timestamps on a stationary segment must not divide by zero or return NaN.
        let equal_t = point_to_segment_3d_distance(&p, &a, &b, 1.0, 1.0, 1.0, 1.0);
        assert!(equal_t.is_finite() && equal_t >= 0.0);

        // Reversed timestamps on a stationary segment remain finite and non-negative.
        let reversed_t = point_to_segment_3d_distance(&p, &a, &b, 1.5, 2.0, 1.0, 1.0);
        assert!(reversed_t.is_finite() && reversed_t >= 0.0);

        // Non-finite timestamps fall back cleanly.
        for bad_t in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let err = point_to_segment_3d_distance(&p, &a, &b, bad_t, 1.0, 2.0, 1.0);
            assert!(err.is_finite() && err >= 0.0);
            let err_direct = point_to_segment_3d_distance_with_t(&p, &a, &b, bad_t, 1.0);
            assert!(err_direct.is_finite() && err_direct >= 0.0);
        }

        // Negative or non-finite lambda is clamped to 0.0 (reducing to pure position distance).
        let seg_a = pt(0.0, 0.0, 2.0);
        let seg_b = pt(10.0, 0.0, 2.0);
        let mid = pt(5.0, 3.0, 12.0);
        for bad_lambda in [-2.5, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let err = point_to_segment_3d_distance(&mid, &seg_a, &seg_b, 0.5, 0.0, 1.0, bad_lambda);
            assert!((err - 3.0).abs() < 1e-12);
        }

        // Non-finite point coordinates or widths return 0.0 without panicking.
        let non_finite_points = [
            pt(f32::NAN, 0.0, 2.0),
            pt(0.0, f32::INFINITY, 2.0),
            pt(0.0, 0.0, f32::NAN),
            pt(0.0, 0.0, f32::NEG_INFINITY),
        ];
        for bad_pt in non_finite_points {
            let err_p = point_to_segment_3d_distance(&bad_pt, &seg_a, &seg_b, 0.5, 0.0, 1.0, 1.0);
            let err_a = point_to_segment_3d_distance(&mid, &bad_pt, &seg_b, 0.5, 0.0, 1.0, 1.0);
            let err_b = point_to_segment_3d_distance(&mid, &seg_a, &bad_pt, 0.5, 0.0, 1.0, 1.0);
            assert!(err_p.is_finite() && err_p.abs() < 1e-12);
            assert!(err_a.is_finite() && err_a.abs() < 1e-12);
            assert!(err_b.is_finite() && err_b.abs() < 1e-12);
        }
    }
}
