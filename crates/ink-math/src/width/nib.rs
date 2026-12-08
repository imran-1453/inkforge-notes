//! Directional nib physics (`DownStroke` and `BroadEdge`) with Apple Pencil Pro barrel roll.
//!
//! Implements Section `T-003` (`nib.rs`) of `docs/specs/01_ink_math_signal_processing.md`.

use crate::options::{NibRule, WidthOptions};
use crate::vec2::clamp;

/// Squared displacement threshold (`1e-12 pt^2`) below which [`stroke_direction_rad`] falls back.
pub const DIRECTION_EPSILON_SQ: f64 = 1e-12;

/// Minimum strictly positive `thin_ratio` floor preventing division-by-zero or zero-width collapse.
const MIN_THIN_RATIO: f64 = 1e-6;

/// Computes the effective nib orientation angle in radians by combining `opts.nib_angle_deg`
/// with Apple Pencil Pro `roll_angle_rad` when `opts.use_roll_angle && has_roll`.
#[must_use]
pub fn effective_nib_angle_rad(opts: &WidthOptions, roll_angle_rad: f64, has_roll: bool) -> f64 {
    let base_rad = if opts.nib_angle_deg.is_finite() {
        opts.nib_angle_deg.to_radians()
    } else {
        0.0
    };
    let roll_rad = if opts.use_roll_angle && has_roll && roll_angle_rad.is_finite() {
        roll_angle_rad
    } else {
        0.0
    };
    base_rad + roll_rad
}

/// Evaluates the mean-normalized directional nib width multiplier (`1.0x` average across angles).
///
/// - [`NibRule::DownStroke`]: `k = 0.5 * (1.0 + cos(direction - effective_nib))`
/// - [`NibRule::BroadEdge`]: `k = |cos(direction - effective_nib)|`
/// - Normalized multiplier: `(thin_ratio + (1.0 - thin_ratio) * k) / (0.5 * (1.0 + thin_ratio))`
#[must_use]
pub fn nib_multiplier(
    direction_rad: f64,
    effective_nib_rad: f64,
    rule: NibRule,
    thin_ratio: f64,
) -> f64 {
    if !direction_rad.is_finite() || !effective_nib_rad.is_finite() {
        return 1.0;
    }
    let r_thin = if thin_ratio.is_nan() {
        1.0
    } else {
        clamp(thin_ratio, MIN_THIN_RATIO, 1.0)
    };
    let delta = direction_rad - effective_nib_rad;
    let k_raw = match rule {
        NibRule::DownStroke => f64::midpoint(1.0, delta.cos()),
        NibRule::BroadEdge => delta.cos().abs(),
    };
    let k = clamp(k_raw, 0.0, 1.0);
    let mean = f64::midpoint(1.0, r_thin);
    (1.0 - r_thin).mul_add(k, r_thin) / mean
}

/// Computes instantaneous stroke travel direction `atan2(dy, dx)`, returning `fallback_rad` when
/// displacement is non-finite or `dx * dx + dy * dy <= 1e-12`.
#[must_use]
pub fn stroke_direction_rad(dx: f64, dy: f64, fallback_rad: f64) -> f64 {
    let safe_fallback = if fallback_rad.is_finite() {
        fallback_rad
    } else {
        0.0
    };
    if !dx.is_finite() || !dy.is_finite() {
        return safe_fallback;
    }
    let dist_sq = dx.mul_add(dx, dy * dy);
    if dist_sq > DIRECTION_EPSILON_SQ {
        dy.atan2(dx)
    } else {
        safe_fallback
    }
}

#[cfg(test)]
mod tests {
    use core::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

    use super::*;

    #[test]
    fn effective_nib_angle_respects_roll_flags_and_finiteness() {
        let mut opts = WidthOptions {
            nib_angle_deg: 0.0,
            use_roll_angle: true,
            ..WidthOptions::default()
        };
        let angle = effective_nib_angle_rad(&opts, FRAC_PI_4, true);
        assert!((angle - FRAC_PI_4).abs() < 1e-12);

        // Hardware roll absent -> base angle only.
        assert!(effective_nib_angle_rad(&opts, FRAC_PI_4, false).abs() < 1e-12);

        // Option disables roll -> base angle only.
        opts.use_roll_angle = false;
        assert!(effective_nib_angle_rad(&opts, FRAC_PI_4, true).abs() < 1e-12);

        // Non-finite roll ignored safely.
        opts.use_roll_angle = true;
        opts.nib_angle_deg = 90.0;
        assert!((effective_nib_angle_rad(&opts, f64::NAN, true) - FRAC_PI_2).abs() < 1e-12);
        assert!((effective_nib_angle_rad(&opts, f64::INFINITY, true) - FRAC_PI_2).abs() < 1e-12);

        // Non-finite base angle sanitized safely.
        opts.nib_angle_deg = f64::NAN;
        assert!((effective_nib_angle_rad(&opts, 0.5, true) - 0.5).abs() < 1e-12);
    }

    #[test]
    fn broad_edge_with_roll_angle_45_deg_matches_spec() {
        let opts = WidthOptions {
            nib_angle_deg: 0.0,
            use_roll_angle: true,
            nib_rule: NibRule::BroadEdge,
            nib_thin_ratio: 0.60,
            ..WidthOptions::default()
        };
        let eff_nib = effective_nib_angle_rad(&opts, 45.0_f64.to_radians(), true);
        let at_45 = nib_multiplier(45.0_f64.to_radians(), eff_nib, opts.nib_rule, 0.60);
        let at_225 = nib_multiplier(225.0_f64.to_radians(), eff_nib, opts.nib_rule, 0.60);
        let at_135 = nib_multiplier(135.0_f64.to_radians(), eff_nib, opts.nib_rule, 0.60);
        let at_315 = nib_multiplier(315.0_f64.to_radians(), eff_nib, opts.nib_rule, 0.60);

        assert!((at_45 - 1.25).abs() < 1e-12);
        assert!((at_225 - 1.25).abs() < 1e-12);
        assert!((at_135 - 0.75).abs() < 1e-12);
        assert!((at_315 - 0.75).abs() < 1e-12);
        assert!(((at_135 / at_45) - 0.60).abs() < 1e-12);
        assert!((f64::midpoint(at_45, at_135) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn down_stroke_rule_distinguishes_down_from_up() {
        let eff_nib = 90.0_f64.to_radians();
        let down = nib_multiplier(90.0_f64.to_radians(), eff_nib, NibRule::DownStroke, 0.60);
        let up = nib_multiplier(-90.0_f64.to_radians(), eff_nib, NibRule::DownStroke, 0.60);
        let horiz_r = nib_multiplier(0.0, eff_nib, NibRule::DownStroke, 0.60);
        let horiz_l = nib_multiplier(PI, eff_nib, NibRule::DownStroke, 0.60);

        assert!((down - 1.25).abs() < 1e-12);
        assert!((up - 0.75).abs() < 1e-12);
        assert!((horiz_r - 1.0).abs() < 1e-12);
        assert!((horiz_l - 1.0).abs() < 1e-12);
        assert!(((up / down) - 0.60).abs() < 1e-12);
    }

    #[test]
    fn nib_multiplier_handles_degenerate_and_non_finite_inputs() {
        for rule in [NibRule::DownStroke, NibRule::BroadEdge] {
            let uniform = nib_multiplier(0.3, 1.1, rule, 1.0);
            assert!((uniform - 1.0).abs() < 1e-12);

            for bad_thin in [0.0, -0.5, 2.5, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                let m = nib_multiplier(0.4, 0.9, rule, bad_thin);
                assert!(m.is_finite() && m > 0.0);
            }

            assert!((nib_multiplier(f64::NAN, 0.0, rule, 0.6) - 1.0).abs() < 1e-12);
            assert!((nib_multiplier(0.0, f64::INFINITY, rule, 0.6) - 1.0).abs() < 1e-12);
        }
    }

    #[test]
    fn stroke_direction_rad_handles_motion_and_degenerate_steps() {
        assert!(stroke_direction_rad(1.0, 0.0, 1.23).abs() < 1e-12);
        assert!((stroke_direction_rad(0.0, 1.0, 1.23) - FRAC_PI_2).abs() < 1e-12);
        assert!((stroke_direction_rad(-1.0, 1.0, 1.23) - (3.0 * FRAC_PI_4)).abs() < 1e-12);
        assert!((stroke_direction_rad(1e200, 1e200, 1.23) - FRAC_PI_4).abs() < 1e-12);

        // Degenerate or sub-epsilon steps preserve fallback.
        assert!((stroke_direction_rad(0.0, 0.0, 1.23) - 1.23).abs() < 1e-12);
        assert!((stroke_direction_rad(1e-7, 1e-7, 1.23) - 1.23).abs() < 1e-12);
        assert!((stroke_direction_rad(f64::NAN, 1.0, 1.23) - 1.23).abs() < 1e-12);
        assert!((stroke_direction_rad(f64::INFINITY, 1.0, 1.23) - 1.23).abs() < 1e-12);
        assert!(stroke_direction_rad(0.0, 0.0, f64::NAN).abs() < 1e-12);
    }
}
