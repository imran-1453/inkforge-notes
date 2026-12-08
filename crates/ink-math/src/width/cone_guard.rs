//! Spatial width rate limiter (`|dw/ds| <= 0.30 pt/pt`) and `85° / 75°` cone-angle guard (`T-003`).
//!
//! Prevents abrupt width stepping, ballooning at sharp turns, and degenerate circle-containment
//! artifacts during aggressive pen-lift tapering without heap allocation or panics.

use crate::vec2::{clamp, hypot};

/// Canonical maximum spatial width derivative (`|dw/ds| <= 0.30 pt/pt`).
pub const DEFAULT_MAX_WIDTH_DERIVATIVE: f64 = 0.30;

/// Canonical forward cone-angle pressure-gradient guard in degrees (`85.0°`).
pub const DEFAULT_CONE_FORWARD_DEG: f64 = 85.0;

/// Canonical backward pen-lift tail adjustment cone angle in degrees (`75.0°`).
pub const DEFAULT_CONE_BACKWARD_DEG: f64 = 75.0;

/// Canonical convergence epsilon (`2e-4 pt`) for early-exit in [`back_adjust_tail`].
pub const DEFAULT_BACK_ADJUST_EPS: f64 = 2e-4;

/// Minimum segment length (pt) below which normal/edge-length division is bypassed safely.
pub const CONE_MIN_DIST_EPS: f64 = 1e-6;

/// Computes the Euclidean distance between two 2D page-space points without overflow or `NaN`.
#[must_use]
pub fn segment_distance(p0: (f64, f64), p1: (f64, f64)) -> f64 {
    if !p0.0.is_finite() || !p0.1.is_finite() || !p1.0.is_finite() || !p1.1.is_finite() {
        return 0.0;
    }
    let d = hypot(p1.0 - p0.0, p1.1 - p0.1);
    if d.is_finite() {
        d.max(0.0)
    } else {
        0.0
    }
}

/// Clamps `target_w` relative to `prev_w` over arc-length step `ds` so `|dw/ds| <= max_width_derivative`,
/// and enforces `[w_floor, w_ceil]` bounds without panicking or emitting `NaN`.
#[must_use]
pub fn clamp_width_rate(
    prev_w: f64,
    target_w: f64,
    ds: f64,
    max_width_derivative: f64,
    w_floor: f64,
    w_ceil: f64,
) -> f64 {
    let lo = if w_floor.is_finite() {
        w_floor.max(0.0)
    } else {
        0.0
    };
    let hi = if w_ceil.is_finite() {
        w_ceil.max(lo)
    } else {
        lo
    };

    let prev = if prev_w.is_finite() {
        clamp(prev_w, lo, hi)
    } else {
        lo
    };
    let target = if target_w.is_finite() {
        clamp(target_w, lo, hi)
    } else {
        prev
    };
    let step_ds = if ds.is_finite() && ds > 0.0 { ds } else { 0.0 };
    let rate = if max_width_derivative.is_finite() && max_width_derivative > 0.0 {
        max_width_derivative
    } else {
        0.0
    };

    let max_delta = rate * step_ds;
    if !max_delta.is_finite() {
        return target;
    }

    let clamped = clamp(target, prev - max_delta, prev + max_delta);
    if clamped.is_finite() {
        clamp(clamped, lo, hi)
    } else {
        prev
    }
}

/// Applies the `theta_min_deg` cone-angle pressure-gradient guard from `r0` to `r1` across segment
/// length `dist`, preventing circle-in-circle containment and ensuring `r1' >= r_floor`.
///
/// For consecutive samples `(P0, r0)` and `(P1, r1)` separated by `dist > 1e-6`:
/// - Exterior edge length `L_e = sqrt(dist^2 + (r1 - r0)^2)`.
/// - Edge angle `theta = acos(clamp((r1 - r0) / L_e, -1, 1))` in degrees.
/// - Maximum radius step `delta_r_max = dist / tan(theta_min_deg.to_radians())`.
/// - If `theta < theta_min_deg`, clamps upward to `r0 + delta_r_max`.
/// - If `180° - theta < theta_min_deg`, clamps downward to `max(r_floor, r0 - delta_r_max)`.
/// - Otherwise preserves `max(r_floor, r1)`.
#[must_use]
pub fn clamp_radius_cone(r0: f64, r1: f64, dist: f64, theta_min_deg: f64, r_floor: f64) -> f64 {
    let floor = if r_floor.is_finite() {
        r_floor.max(0.0)
    } else {
        0.0
    };
    let base_r0 = if r0.is_finite() { r0.max(floor) } else { floor };
    let target_r1 = if r1.is_finite() {
        r1.max(floor)
    } else {
        base_r0
    };

    if !theta_min_deg.is_finite() || theta_min_deg <= 0.0 {
        return target_r1;
    }
    if theta_min_deg >= 90.0 {
        return base_r0;
    }

    let d = if dist.is_finite() && dist > 0.0 {
        dist
    } else {
        0.0
    };
    let tan_theta = theta_min_deg.to_radians().tan();
    if !tan_theta.is_finite() || tan_theta <= 0.0 {
        return target_r1;
    }
    let delta_r_max = d / tan_theta;

    if d <= CONE_MIN_DIST_EPS {
        let clamped = clamp(target_r1, base_r0 - delta_r_max, base_r0 + delta_r_max);
        return if clamped.is_finite() {
            clamped.max(floor)
        } else {
            base_r0
        };
    }

    let dr = target_r1 - base_r0;
    let edge_len = hypot(d, dr);
    if !edge_len.is_finite() || edge_len <= 0.0 {
        return base_r0;
    }

    let cos_theta = clamp(dr / edge_len, -1.0, 1.0);
    let theta_deg = cos_theta.acos().to_degrees();

    let adjusted = if theta_deg < theta_min_deg {
        base_r0 + delta_r_max
    } else if 180.0 - theta_deg < theta_min_deg {
        (base_r0 - delta_r_max).max(floor)
    } else {
        target_r1
    };

    if adjusted.is_finite() {
        adjusted.max(floor)
    } else {
        base_r0
    }
}

/// Walks backward from `n - 2` down to `frozen_count` applying the backward cone-angle guard
/// (typically `75.0°`) so pen-lift tapering smoothly propagates without violating circle-containment.
///
/// Guarantees:
/// - Strictly NEVER mutates any index `< frozen_count`.
/// - Early-exits as soon as `|r_k - r_new| <= eps` (default `2e-4 pt`).
/// - Always enforces `r_k >= r_floor` for every mutated element.
/// - Returns `dirty_from`, the lowest index whose radius changed (or `n - 1` / `n` when no
///   earlier sample changed, matching `dirty_from = k + 1` on early exit).
pub fn back_adjust_tail(
    radii: &mut [f64],
    positions: &[(f64, f64)],
    frozen_count: usize,
    theta_min_deg: f64,
    eps: f64,
    r_floor: f64,
) -> usize {
    let n = radii.len().min(positions.len());
    if n < 2 || frozen_count >= n.saturating_sub(1) {
        return n;
    }

    let conv_eps = if eps.is_finite() && eps > 0.0 {
        eps
    } else {
        DEFAULT_BACK_ADJUST_EPS
    };

    let mut dirty_from = n - 1;
    for k in (frozen_count..=(n - 2)).rev() {
        let Some(&r_next) = radii.get(k + 1) else {
            break;
        };
        let Some(&r_cur) = radii.get(k) else {
            break;
        };
        let Some(&p_cur) = positions.get(k) else {
            break;
        };
        let Some(&p_next) = positions.get(k + 1) else {
            break;
        };

        let dist = segment_distance(p_cur, p_next);
        let r_new = clamp_radius_cone(r_next, r_cur, dist, theta_min_deg, r_floor);

        if (r_cur - r_new).abs() <= conv_eps {
            dirty_from = k + 1;
            break;
        }

        if let Some(slot) = radii.get_mut(k) {
            *slot = r_new;
            dirty_from = k;
        }
    }

    dirty_from
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_rate_limiter_enforces_bound_and_handles_edge_cases() {
        // |dw/ds| <= 0.30 pt/pt across ds = 2.0 -> max delta = 0.60 pt
        let up = clamp_width_rate(2.0, 5.0, 2.0, DEFAULT_MAX_WIDTH_DERIVATIVE, 1.0, 6.0);
        assert!((up - 2.6).abs() < 1e-12);

        let down = clamp_width_rate(2.0, 0.5, 2.0, DEFAULT_MAX_WIDTH_DERIVATIVE, 1.0, 6.0);
        assert!((down - 1.4).abs() < 1e-12);

        // Zero arc-length step keeps previous width (clamped to bounds).
        let zero_ds = clamp_width_rate(2.5, 5.0, 0.0, DEFAULT_MAX_WIDTH_DERIVATIVE, 1.0, 6.0);
        assert!((zero_ds - 2.5).abs() < 1e-12);

        // Floor / ceiling enforced even for non-finite inputs.
        let nan_target =
            clamp_width_rate(2.5, f64::NAN, 10.0, DEFAULT_MAX_WIDTH_DERIVATIVE, 1.0, 6.0);
        assert!((nan_target - 2.5).abs() < 1e-12);

        let nan_prev = clamp_width_rate(f64::NAN, 3.0, 1.0, DEFAULT_MAX_WIDTH_DERIVATIVE, 1.0, 6.0);
        assert!((nan_prev - 1.3).abs() < 1e-12);
    }

    #[test]
    fn forward_cone_guard_85_prevents_circle_containment() {
        let d = 1.0;
        let cot85 = 1.0 / DEFAULT_CONE_FORWARD_DEG.to_radians().tan();

        // Sudden upward jump r0 = 0.5 -> r1 = 5.0
        let r1_up = clamp_radius_cone(0.5, 5.0, d, DEFAULT_CONE_FORWARD_DEG, 0.2);
        assert!((r1_up - (0.5 + d * cot85)).abs() < 1e-10);
        assert!((r1_up - 0.5).abs() <= d * cot85 + 1e-5);

        // Sudden downward drop r0 = 5.0 -> r1 = 0.0 with r_floor = 0.5
        let r1_down = clamp_radius_cone(5.0, 0.0, d, DEFAULT_CONE_FORWARD_DEG, 0.5);
        assert!((r1_down - (5.0 - d * cot85)).abs() < 1e-10);
        assert!(r1_down >= 0.5);

        // Floor prevents dropping to 0 or negative
        let r1_floor = clamp_radius_cone(0.51, 0.0, 10.0, DEFAULT_CONE_FORWARD_DEG, 0.5);
        assert!((r1_floor - 0.5).abs() < 1e-12);

        // Gentle slope within 85° cone passes unchanged
        let r1_ok = clamp_radius_cone(1.0, 1.05, 1.0, DEFAULT_CONE_FORWARD_DEG, 0.2);
        assert!((r1_ok - 1.05).abs() < 1e-12);

        // Coincident points (dist == 0) clamp to r0 without NaN
        let r1_zero = clamp_radius_cone(1.2, 4.0, 0.0, DEFAULT_CONE_FORWARD_DEG, 0.2);
        assert!((r1_zero - 1.2).abs() < 1e-12);
    }

    #[test]
    fn back_adjust_tail_respects_frozen_frontier_and_early_exits() {
        let cot75 = 1.0 / DEFAULT_CONE_BACKWARD_DEG.to_radians().tan();
        let r_floor = 0.25;
        let frozen_count = 3;

        // 10 samples spaced 1.0 pt apart, all radius 2.5 except final pen-lift at 0.25.
        let positions: Vec<(f64, f64)> = (0..10).map(|i| (f64::from(i), 0.0)).collect();
        let mut radii = vec![2.5; 10];
        radii[9] = r_floor;

        let dirty_from = back_adjust_tail(
            &mut radii,
            &positions,
            frozen_count,
            DEFAULT_CONE_BACKWARD_DEG,
            DEFAULT_BACK_ADJUST_EPS,
            r_floor,
        );

        // Frozen prefix [0..3] must be strictly untouched.
        for &r in &radii[..frozen_count] {
            assert!((r - 2.5).abs() < 1e-12);
        }
        assert!(dirty_from >= frozen_count);

        // Every pair inside the unfrozen tail must satisfy |r_k - r_{k+1}| <= d_k * cot(75°) + eps.
        for k in frozen_count..(radii.len() - 1) {
            let d = segment_distance(positions[k], positions[k + 1]);
            assert!(
                (radii[k] - radii[k + 1]).abs() <= d * cot75 + DEFAULT_BACK_ADJUST_EPS,
                "pair ({k}, {}) violated 75° cone guard: r_k={}, r_next={}",
                k + 1,
                radii[k],
                radii[k + 1]
            );
            assert!(radii[k] >= r_floor);
        }

        // Calling back_adjust_tail again on an already-valid tail must early-exit immediately.
        let second_dirty = back_adjust_tail(
            &mut radii,
            &positions,
            frozen_count,
            DEFAULT_CONE_BACKWARD_DEG,
            DEFAULT_BACK_ADJUST_EPS,
            r_floor,
        );
        assert_eq!(second_dirty, radii.len() - 1);
    }
}
