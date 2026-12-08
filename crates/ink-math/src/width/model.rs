//! Four-source dynamic width transfer curves, synthetic finger force, and `growIn` tapering.
//!
//! Implements Section `T-003` (`model.rs`) of `docs/specs/01_ink_math_signal_processing.md`.

use crate::options::{WidthOptions, WidthSource};
use crate::vec2::{clamp, smoothstep};
use crate::TouchInputKind;

use super::nib;

/// Named dynamic-width expressiveness preset mapping to `[min_width_ratio, max_width_ratio]`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct WidthPreset {
    /// Human-readable preset name.
    pub name: &'static str,
    /// Lower width multiplier bound relative to `base_pen_width_pt`.
    pub min_width_ratio: f64,
    /// Upper width multiplier bound relative to `base_pen_width_pt`.
    pub max_width_ratio: f64,
}

/// Subtle dynamic-width preset (`0.65x` .. `1.25x`).
pub const PRESET_CALM: WidthPreset = WidthPreset {
    name: "Calm",
    min_width_ratio: 0.65,
    max_width_ratio: 1.25,
};

/// Balanced dynamic-width preset (`0.30x` .. `1.60x`).
pub const PRESET_MEDIUM: WidthPreset = WidthPreset {
    name: "Medium",
    min_width_ratio: 0.30,
    max_width_ratio: 1.60,
};

/// Expressive calligraphic dynamic-width preset (`0.15x` .. `2.00x`).
pub const PRESET_EXPRESSIVE: WidthPreset = WidthPreset {
    name: "Expressive",
    min_width_ratio: 0.15,
    max_width_ratio: 2.00,
};

/// Per-sample physical signals evaluated by [`compute_target_width_pt`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct WidthEvalInput {
    /// Raw or smoothed stylus force (typically in `[0.0, max_force]`).
    pub raw_force: f64,
    /// Maximum reportable stylus force (`<= 0.0` when pressure sensing is unavailable).
    pub max_force: f64,
    /// Input device classification (`Stylus`, `Finger`, `Mouse`, or `Trackpad`).
    pub input_kind: TouchInputKind,
    /// Instantaneous or smoothed stroke speed in `pt/s`.
    pub speed_pts: f64,
    /// Cumulative arc length from stroke start in PDF points (used by `Speed` `growIn`).
    pub cum_arc_len_pt: f64,
    /// Instantaneous stroke travel direction in radians (`atan2(dy, dx)`).
    pub direction_rad: f64,
    /// Apple Pencil Pro barrel roll angle in radians.
    pub roll_angle_rad: f64,
    /// Whether `roll_angle_rad` carries a valid hardware roll reading.
    pub has_roll: bool,
}

impl Default for WidthEvalInput {
    fn default() -> Self {
        Self {
            raw_force: 0.25,
            max_force: 1.0,
            input_kind: TouchInputKind::Stylus,
            speed_pts: 390.0,
            cum_arc_len_pt: 0.0,
            direction_rad: 0.0,
            roll_angle_rad: 0.0,
            has_roll: false,
        }
    }
}

#[inline]
fn sanitize_unit(val: f64, fallback: f64) -> f64 {
    if val.is_nan() {
        fallback
    } else {
        clamp(val, 0.0, 1.0)
    }
}

#[inline]
fn normalized_speed(speed_pts: f64, fast_speed_pts: f64) -> f64 {
    if speed_pts.is_nan() {
        return 0.0;
    }
    if !fast_speed_pts.is_finite() || fast_speed_pts <= 0.0 {
        return if speed_pts > 0.0 { 1.0 } else { 0.0 };
    }
    clamp(speed_pts / fast_speed_pts, 0.0, 1.0)
}

#[inline]
fn power_curve_gamma(y_mid: f64, x_mid: f64) -> f64 {
    if y_mid > 0.0 && y_mid < 1.0 && x_mid > 0.0 && x_mid < 1.0 {
        let gamma = y_mid.ln() / x_mid.ln();
        if gamma.is_finite() && gamma > 0.0 {
            return gamma;
        }
    }
    1.0
}

/// Synthesizes normalized finger/mouse force in `[0.0, 1.0]` inversely from stroke speed:
/// `finger_slow_force + (finger_fast_force - finger_slow_force) * clamp(v / finger_fast_speed_pts, 0, 1)`.
#[must_use]
pub fn synthetic_finger_force(speed_pts: f64, opts: &WidthOptions) -> f64 {
    let slow = sanitize_unit(opts.finger_slow_force, 0.45);
    let fast = sanitize_unit(opts.finger_fast_force, 0.15);
    let t = normalized_speed(speed_pts, opts.finger_fast_speed_pts);
    clamp((fast - slow).mul_add(t, slow), 0.0, 1.0)
}

/// Resolves normalized force in `[0.0, 1.0]` from stylus pressure (`raw_force / max_force`)
/// when `input_kind == TouchInputKind::Stylus` and `max_force > 0.0`, otherwise falls back to
/// [`synthetic_finger_force`].
#[must_use]
pub fn effective_normalized_force(
    raw_force: f64,
    max_force: f64,
    input_kind: TouchInputKind,
    speed_pts: f64,
    opts: &WidthOptions,
) -> f64 {
    if matches!(input_kind, TouchInputKind::Stylus) && max_force.is_finite() && max_force > 0.0 {
        if raw_force.is_nan() {
            0.0
        } else {
            clamp(raw_force / max_force, 0.0, 1.0)
        }
    } else {
        synthetic_finger_force(speed_pts, opts)
    }
}

/// Evaluates the exact 3-point power curve passing through `(0, w_min)`, `(f_avg, 1.0)`, `(f_full, w_max)`.
///
/// With canonical defaults: `M_f(0.0) = 0.40`, `M_f(0.25) = 1.00`, `M_f(1.0) = 2.02`.
#[must_use]
pub fn force_multiplier(norm_force: f64, opts: &WidthOptions) -> f64 {
    let w_min = opts.min_width_ratio;
    let w_max = opts.max_width_ratio;
    if !w_min.is_finite() || !w_max.is_finite() {
        return 1.0;
    }
    if w_max <= w_min {
        return w_min;
    }
    if !opts.full_pressure.is_finite() || opts.full_pressure <= 0.0 {
        return clamp(1.0, w_min, w_max);
    }

    let u = if norm_force.is_nan() {
        0.0
    } else {
        clamp(norm_force / opts.full_pressure, 0.0, 1.0)
    };
    if u <= 0.0 {
        return w_min;
    }
    if u >= 1.0 {
        return w_max;
    }

    let span = w_max - w_min;
    let y_mid = (1.0 - w_min) / span;
    let x_mid = if opts.average_force.is_finite() {
        opts.average_force / opts.full_pressure
    } else {
        0.5
    };
    let gamma = power_curve_gamma(y_mid, x_mid);
    clamp(span.mul_add(u.powf(gamma), w_min), w_min, w_max)
}

/// Evaluates the inverse 3-point speed curve passing through `(0, w_max)`, `(v_avg, 1.0)`, `(v_fast, w_min)`.
///
/// With canonical defaults: `M_v(0.0) = 2.02`, `M_v(390.0) = 1.00`, `M_v(1200.0) = 0.40`.
#[must_use]
pub fn speed_multiplier(speed_pts: f64, opts: &WidthOptions) -> f64 {
    let w_min = opts.min_width_ratio;
    let w_max = opts.max_width_ratio;
    if !w_min.is_finite() || !w_max.is_finite() {
        return 1.0;
    }
    if w_max <= w_min {
        return w_min;
    }
    if !opts.fast_speed_pts.is_finite() || opts.fast_speed_pts <= 0.0 {
        return clamp(1.0, w_min, w_max);
    }

    let s = normalized_speed(speed_pts, opts.fast_speed_pts);
    if s <= 0.0 {
        return w_max;
    }
    if s >= 1.0 {
        return w_min;
    }

    let span = w_max - w_min;
    let y_mid = (w_max - 1.0) / span;
    let s_avg = if opts.average_speed_pts.is_finite() {
        clamp(opts.average_speed_pts / opts.fast_speed_pts, 0.0, 1.0)
    } else {
        0.5
    };
    let gamma = power_curve_gamma(y_mid, s_avg);
    clamp(w_max - span * s.powf(gamma), w_min, w_max)
}

/// Evaluates smoothstep `growIn` start-of-stroke tapering factor in `[grow_in_start, 1.0]`.
///
/// Returns `1.0` when `opts.grow_in_length_mult <= 0.0` or `opts.base_pen_width_pt <= 0.0`.
#[must_use]
pub fn grow_in_factor(cum_arc_len_pt: f64, opts: &WidthOptions) -> f64 {
    if !opts.grow_in_length_mult.is_finite()
        || opts.grow_in_length_mult <= 0.0
        || !opts.base_pen_width_pt.is_finite()
        || opts.base_pen_width_pt <= 0.0
    {
        return 1.0;
    }
    let ramp_len = opts.grow_in_length_mult * opts.base_pen_width_pt;
    if !ramp_len.is_finite() || ramp_len <= 0.0 {
        return 1.0;
    }
    let start = sanitize_unit(opts.grow_in_start, 1.0);
    let u = if cum_arc_len_pt.is_nan() {
        0.0
    } else {
        clamp(cum_arc_len_pt / ramp_len, 0.0, 1.0)
    };
    let s = smoothstep(u);
    clamp((1.0 - start).mul_add(s, start), start, 1.0)
}

/// Evaluates combined force-and-speed width multiplier:
/// `M_f(norm_force) * (1.0 + both_speed_change * (s - s_avg))`.
#[must_use]
pub fn force_and_speed_multiplier(norm_force: f64, speed_pts: f64, opts: &WidthOptions) -> f64 {
    let mf = force_multiplier(norm_force, opts);
    if !opts.both_speed_change.is_finite()
        || !opts.fast_speed_pts.is_finite()
        || opts.fast_speed_pts <= 0.0
    {
        return mf;
    }
    let s = normalized_speed(speed_pts, opts.fast_speed_pts);
    let s_avg = if opts.average_speed_pts.is_finite() {
        clamp(opts.average_speed_pts / opts.fast_speed_pts, 0.0, 1.0)
    } else {
        0.0
    };
    let speed_mod = opts.both_speed_change.mul_add(s - s_avg, 1.0).max(0.0);
    mf * speed_mod
}

/// Evaluates target stroke width in PDF points across all four [`WidthSource`] modes, clamped to
/// `[min_width_ratio * base_pen_width_pt, max_width_ratio * base_pen_width_pt]`.
#[must_use]
pub fn compute_target_width_pt(input: &WidthEvalInput, opts: &WidthOptions) -> f64 {
    let base = if opts.base_pen_width_pt.is_finite() && opts.base_pen_width_pt > 0.0 {
        opts.base_pen_width_pt
    } else {
        return 0.0;
    };
    let w_min = if opts.min_width_ratio.is_finite() && opts.min_width_ratio > 0.0 {
        opts.min_width_ratio
    } else {
        0.0
    };
    let w_max = if opts.max_width_ratio.is_finite() && opts.max_width_ratio >= w_min {
        opts.max_width_ratio
    } else {
        w_min
    };

    let multiplier = match opts.source {
        WidthSource::Force => {
            let norm_force = effective_normalized_force(
                input.raw_force,
                input.max_force,
                input.input_kind,
                input.speed_pts,
                opts,
            );
            force_multiplier(norm_force, opts)
        }
        WidthSource::Speed => {
            speed_multiplier(input.speed_pts, opts) * grow_in_factor(input.cum_arc_len_pt, opts)
        }
        WidthSource::ForceAndSpeed => {
            let norm_force = effective_normalized_force(
                input.raw_force,
                input.max_force,
                input.input_kind,
                input.speed_pts,
                opts,
            );
            force_and_speed_multiplier(norm_force, input.speed_pts, opts)
        }
        WidthSource::Nib => {
            let eff_nib_rad =
                nib::effective_nib_angle_rad(opts, input.roll_angle_rad, input.has_roll);
            nib::nib_multiplier(
                input.direction_rad,
                eff_nib_rad,
                opts.nib_rule,
                opts.nib_thin_ratio,
            )
        }
    };

    let min_w = w_min * base;
    let max_w = w_max * base;
    let raw_w = if multiplier.is_finite() {
        base * multiplier
    } else {
        min_w
    };
    clamp(raw_w, min_w, max_w)
}

#[cfg(test)]
mod tests {
    use crate::options::NibRule;

    use super::*;

    #[test]
    fn presets_match_spec_constants() {
        assert_eq!(PRESET_CALM.name, "Calm");
        assert!((PRESET_CALM.min_width_ratio - 0.65).abs() < 1e-12);
        assert!((PRESET_CALM.max_width_ratio - 1.25).abs() < 1e-12);

        assert_eq!(PRESET_MEDIUM.name, "Medium");
        assert!((PRESET_MEDIUM.min_width_ratio - 0.30).abs() < 1e-12);
        assert!((PRESET_MEDIUM.max_width_ratio - 1.60).abs() < 1e-12);

        assert_eq!(PRESET_EXPRESSIVE.name, "Expressive");
        assert!((PRESET_EXPRESSIVE.min_width_ratio - 0.15).abs() < 1e-12);
        assert!((PRESET_EXPRESSIVE.max_width_ratio - 2.00).abs() < 1e-12);
    }

    #[test]
    fn three_point_force_curve_exact() {
        let opts = WidthOptions::default();
        assert!((force_multiplier(0.0, &opts) - 0.40).abs() < 1e-12);
        assert!((force_multiplier(0.25, &opts) - 1.00).abs() < 1e-9);
        assert!((force_multiplier(1.0, &opts) - 2.02).abs() < 1e-12);
        assert!((force_multiplier(-0.5, &opts) - 0.40).abs() < 1e-12);
        assert!((force_multiplier(2.5, &opts) - 2.02).abs() < 1e-12);

        // Strictly monotonic across [0, 1].
        let mut prev = force_multiplier(0.0, &opts);
        for i in 1..=20 {
            let f = f64::from(i) / 20.0;
            let cur = force_multiplier(f, &opts);
            assert!(cur > prev);
            prev = cur;
        }

        // All named presets also satisfy exact 3-point interpolation.
        for preset in [PRESET_CALM, PRESET_MEDIUM, PRESET_EXPRESSIVE] {
            let p_opts = WidthOptions {
                min_width_ratio: preset.min_width_ratio,
                max_width_ratio: preset.max_width_ratio,
                ..WidthOptions::default()
            };
            assert!((force_multiplier(0.0, &p_opts) - preset.min_width_ratio).abs() < 1e-12);
            assert!((force_multiplier(0.25, &p_opts) - 1.00).abs() < 1e-9);
            assert!((force_multiplier(1.0, &p_opts) - preset.max_width_ratio).abs() < 1e-12);
        }
    }

    #[test]
    fn force_multiplier_guards_degenerate_options_and_nan() {
        let equal_bounds = WidthOptions {
            min_width_ratio: 1.0,
            max_width_ratio: 1.0,
            ..WidthOptions::default()
        };
        assert!((force_multiplier(0.5, &equal_bounds) - 1.0).abs() < 1e-12);

        let inverted_bounds = WidthOptions {
            min_width_ratio: 1.5,
            max_width_ratio: 0.5,
            ..WidthOptions::default()
        };
        assert!(force_multiplier(0.5, &inverted_bounds).is_finite());

        let zero_avg = WidthOptions {
            average_force: 0.0,
            ..WidthOptions::default()
        };
        let m_zero_avg = force_multiplier(0.5, &zero_avg);
        assert!(m_zero_avg.is_finite() && (0.40..=2.02).contains(&m_zero_avg));

        let above_one_min = WidthOptions {
            min_width_ratio: 1.2,
            max_width_ratio: 2.0,
            ..WidthOptions::default()
        };
        assert!((force_multiplier(0.5, &above_one_min) - 1.6).abs() < 1e-12);

        let bad_full = WidthOptions {
            full_pressure: 0.0,
            ..WidthOptions::default()
        };
        assert!(force_multiplier(0.5, &bad_full).is_finite());

        let opts = WidthOptions::default();
        assert!(force_multiplier(f64::NAN, &opts).is_finite());
        assert!((force_multiplier(f64::INFINITY, &opts) - 2.02).abs() < 1e-12);
        assert!((force_multiplier(f64::NEG_INFINITY, &opts) - 0.40).abs() < 1e-12);
    }

    #[test]
    fn finger_synthetic_force_curve_exact() {
        let opts = WidthOptions::default();
        assert!((synthetic_finger_force(0.0, &opts) - 0.45).abs() < 1e-12);
        assert!((synthetic_finger_force(700.0, &opts) - 0.30).abs() < 1e-12);
        assert!((synthetic_finger_force(1400.0, &opts) - 0.15).abs() < 1e-12);
        assert!((synthetic_finger_force(5000.0, &opts) - 0.15).abs() < 1e-12);
        assert!((synthetic_finger_force(-100.0, &opts) - 0.45).abs() < 1e-12);
        assert!((synthetic_finger_force(f64::NAN, &opts) - 0.45).abs() < 1e-12);
        assert!((synthetic_finger_force(f64::INFINITY, &opts) - 0.15).abs() < 1e-12);
        assert!((synthetic_finger_force(f64::NEG_INFINITY, &opts) - 0.45).abs() < 1e-12);
    }

    #[test]
    fn effective_normalized_force_routes_stylus_vs_non_stylus() {
        let opts = WidthOptions::default();
        let stylus_f =
            effective_normalized_force(2.5, 4.1667, TouchInputKind::Stylus, 700.0, &opts);
        assert!((stylus_f - (2.5 / 4.1667)).abs() < 1e-12);

        // Stylus with max_force <= 0 falls back to synthetic finger force.
        let no_max = effective_normalized_force(0.8, 0.0, TouchInputKind::Stylus, 700.0, &opts);
        assert!((no_max - 0.30).abs() < 1e-12);

        // Finger, Mouse, Trackpad always use synthetic speed-force mapping.
        for kind in [
            TouchInputKind::Finger,
            TouchInputKind::Mouse,
            TouchInputKind::Trackpad,
        ] {
            let synth = effective_normalized_force(0.9, 1.0, kind, 700.0, &opts);
            assert!((synth - 0.30).abs() < 1e-12);
        }

        // Non-finite stylus force stays finite within [0, 1].
        let nan_f = effective_normalized_force(f64::NAN, 1.0, TouchInputKind::Stylus, 0.0, &opts);
        assert!(nan_f.is_finite() && (0.0..=1.0).contains(&nan_f));
        assert!(
            (effective_normalized_force(f64::INFINITY, 1.0, TouchInputKind::Stylus, 0.0, &opts)
                - 1.0)
                .abs()
                < 1e-12
        );
    }

    #[test]
    fn speed_multiplier_inverse_curve_exact() {
        let opts = WidthOptions::default();
        assert!((speed_multiplier(0.0, &opts) - 2.02).abs() < 1e-12);
        assert!((speed_multiplier(390.0, &opts) - 1.00).abs() < 1e-9);
        assert!((speed_multiplier(1200.0, &opts) - 0.40).abs() < 1e-12);
        assert!((speed_multiplier(5000.0, &opts) - 0.40).abs() < 1e-12);
        assert!((speed_multiplier(-10.0, &opts) - 2.02).abs() < 1e-12);

        // Strictly decreasing across [0, fast_speed_pts].
        let mut prev = speed_multiplier(0.0, &opts);
        for i in 1..=20 {
            let v = f64::from(i) * 60.0;
            let cur = speed_multiplier(v, &opts);
            assert!(cur < prev);
            prev = cur;
        }

        assert!(speed_multiplier(f64::NAN, &opts).is_finite());
        assert!((speed_multiplier(f64::INFINITY, &opts) - 0.40).abs() < 1e-12);
    }

    #[test]
    fn grow_in_factor_smoothstep_ramp_and_zero_length() {
        let opts = WidthOptions::default(); // base=2.5, start=0.45, mult=1.20 -> ramp=3.0 pt
        assert!((grow_in_factor(0.0, &opts) - 0.45).abs() < 1e-12);
        assert!((grow_in_factor(1.5, &opts) - 0.725).abs() < 1e-12);
        assert!((grow_in_factor(3.0, &opts) - 1.00).abs() < 1e-12);
        assert!((grow_in_factor(10.0, &opts) - 1.00).abs() < 1e-12);
        assert!((grow_in_factor(-2.0, &opts) - 0.45).abs() < 1e-12);
        assert!(grow_in_factor(f64::NAN, &opts).is_finite());

        let disabled = WidthOptions {
            grow_in_length_mult: 0.0,
            ..opts
        };
        assert!((grow_in_factor(0.0, &disabled) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn force_and_speed_multiplier_modulates_around_average_speed() {
        let opts = WidthOptions::default();
        assert!((force_and_speed_multiplier(0.25, 390.0, &opts) - 1.0).abs() < 1e-9);
        assert!((force_and_speed_multiplier(0.25, 1200.0, &opts) - 0.7975).abs() < 1e-9);
        assert!((force_and_speed_multiplier(0.25, 0.0, &opts) - 1.0975).abs() < 1e-9);
        assert!(force_and_speed_multiplier(f64::NAN, f64::INFINITY, &opts).is_finite());
    }

    #[test]
    fn compute_target_width_pt_dispatches_all_sources_and_clamps() {
        let base_opts = WidthOptions::default(); // base = 2.5 pt, [1.0, 5.05]

        // 1. Force
        let force_opts = WidthOptions {
            source: WidthSource::Force,
            ..base_opts
        };
        let w_force = compute_target_width_pt(&WidthEvalInput::default(), &force_opts);
        assert!((w_force - 2.5).abs() < 1e-9);

        // 2. Speed with growIn
        let speed_opts = WidthOptions {
            source: WidthSource::Speed,
            ..base_opts
        };
        let start_input = WidthEvalInput {
            speed_pts: 390.0,
            cum_arc_len_pt: 0.0,
            ..WidthEvalInput::default()
        };
        assert!((compute_target_width_pt(&start_input, &speed_opts) - 1.125).abs() < 1e-9);

        let full_input = WidthEvalInput {
            speed_pts: 390.0,
            cum_arc_len_pt: 3.0,
            ..WidthEvalInput::default()
        };
        assert!((compute_target_width_pt(&full_input, &speed_opts) - 2.5).abs() < 1e-9);

        // Fast start clamped to min_width_ratio * base_pen_width_pt (= 1.0 pt).
        let fast_start = WidthEvalInput {
            speed_pts: 1200.0,
            cum_arc_len_pt: 0.0,
            ..WidthEvalInput::default()
        };
        assert!((compute_target_width_pt(&fast_start, &speed_opts) - 1.0).abs() < 1e-9);

        // 3. ForceAndSpeed clamped at upper bound (2.02 * 2.5 = 5.05 pt).
        let slow_heavy = WidthEvalInput {
            raw_force: 1.0,
            speed_pts: 0.0,
            ..WidthEvalInput::default()
        };
        assert!((compute_target_width_pt(&slow_heavy, &base_opts) - 5.05).abs() < 1e-9);

        // 4. Nib (BroadEdge + roll 45 deg)
        let nib_opts = WidthOptions {
            source: WidthSource::Nib,
            nib_rule: NibRule::BroadEdge,
            nib_angle_deg: 0.0,
            nib_thin_ratio: 0.60,
            use_roll_angle: true,
            ..base_opts
        };
        let nib_45 = WidthEvalInput {
            direction_rad: 45.0_f64.to_radians(),
            roll_angle_rad: 45.0_f64.to_radians(),
            has_roll: true,
            ..WidthEvalInput::default()
        };
        let nib_225 = WidthEvalInput {
            direction_rad: 225.0_f64.to_radians(),
            ..nib_45
        };
        let nib_135 = WidthEvalInput {
            direction_rad: 135.0_f64.to_radians(),
            ..nib_45
        };
        let w45 = compute_target_width_pt(&nib_45, &nib_opts);
        let w225 = compute_target_width_pt(&nib_225, &nib_opts);
        let w135 = compute_target_width_pt(&nib_135, &nib_opts);
        assert!((w45 - 3.125).abs() < 1e-9);
        assert!((w225 - 3.125).abs() < 1e-9);
        assert!((w135 - 1.875).abs() < 1e-9);
        assert!(((w135 / w45) - 0.60).abs() < 1e-9);

        // NaN / extreme resilience across every source.
        let chaos = WidthEvalInput {
            raw_force: f64::NAN,
            max_force: f64::INFINITY,
            input_kind: TouchInputKind::Stylus,
            speed_pts: f64::NAN,
            cum_arc_len_pt: f64::NAN,
            direction_rad: f64::NAN,
            roll_angle_rad: f64::NEG_INFINITY,
            has_roll: true,
        };
        for source in [
            WidthSource::Force,
            WidthSource::Speed,
            WidthSource::ForceAndSpeed,
            WidthSource::Nib,
        ] {
            let opts = WidthOptions {
                source,
                ..base_opts
            };
            let w = compute_target_width_pt(&chaos, &opts);
            assert!(w.is_finite() && (1.0..=5.05).contains(&w));
        }
    }
}
