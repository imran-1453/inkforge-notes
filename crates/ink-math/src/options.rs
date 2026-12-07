//! Configuration options and canonical defaults for the `ink-math` 240 Hz stroke pipeline.
//!
//! All default parameters match `docs/specs/01_ink_math_signal_processing.md` (`T-001`..`T-005`).

use crate::InkError;

/// Position channel smoothing algorithm (`T-002`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PositionSmoothing {
    /// Disable position smoothing and pass merged coordinates through directly.
    Off,
    /// Isotropic 2D One-Euro filter scaled by screen-space velocity.
    OneEuro,
    /// Symmetric triangular weighted window (`±8.5 ms`).
    Window,
    /// Local quadratic weighted polynomial regression (`±30 ms`, zero phase lag).
    #[default]
    Fit,
}

/// Scalar channel (force / speed) smoothing algorithm (`T-002`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScalarSmoothing {
    /// Disable smoothing on this scalar channel.
    Off,
    /// Causal 1D One-Euro adaptive low-pass filter.
    OneEuro,
    /// Zero-phase symmetric triangular weighted window (`±20 ms`).
    #[default]
    Window,
}

/// Tuning parameters for 1D and isotropic 2D One-Euro filters (`T-002`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OneEuroParams {
    /// Minimum cutoff frequency in Hertz (`> 0.0`).
    pub min_cutoff_hz: f64,
    /// Speed coefficient controlling cutoff ramp (`>= 0.0`).
    pub beta: f64,
    /// Derivative low-pass cutoff frequency in Hertz (`> 0.0`).
    pub derivative_cutoff_hz: f64,
}

impl OneEuroParams {
    /// Validates that all One-Euro parameters are finite and strictly within valid domains.
    pub fn validate(&self) -> Result<(), InkError> {
        if !self.min_cutoff_hz.is_finite()
            || self.min_cutoff_hz <= 0.0
            || !self.beta.is_finite()
            || self.beta < 0.0
            || !self.derivative_cutoff_hz.is_finite()
            || self.derivative_cutoff_hz <= 0.0
        {
            return Err(InkError::InvalidInput);
        }
        Ok(())
    }
}

/// Configuration for the 3-channel signal cleaning and screen-space merging stage (`T-002`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CleanOptions {
    /// Smoothing algorithm for the `(x, y)` position channel.
    pub position_mode: PositionSmoothing,
    /// Half-window duration (seconds) for local quadratic position fit (default `0.030` s = `±30 ms`).
    pub position_fit_half_window_s: f64,
    /// Half-window duration (seconds) for symmetric position window (default `0.0085` s = `±8.5 ms`).
    pub position_window_half_window_s: f64,
    /// One-Euro parameters for position smoothing (`10.0 Hz`, `beta = 0.5`, `d_cutoff = 1.0 Hz`).
    pub position_one_euro: OneEuroParams,
    /// Smoothing algorithm for the force/pressure channel.
    pub pressure_mode: ScalarSmoothing,
    /// Half-window duration (seconds) for force smoothing (default `0.0205` s = `±20.5 ms`).
    pub pressure_window_half_window_s: f64,
    /// One-Euro parameters for force smoothing (`6.0 Hz`, `beta = 0.5`, `d_cutoff = 1.0 Hz`).
    pub pressure_one_euro: OneEuroParams,
    /// Smoothing algorithm for the speed channel.
    pub speed_mode: ScalarSmoothing,
    /// Half-window duration (seconds) for speed smoothing (default `0.020` s = `±20.0 ms`).
    pub speed_window_half_window_s: f64,
    /// One-Euro parameters for speed smoothing (`4.0 Hz`, `beta = 0.002`, `d_cutoff = 1.0 Hz`).
    pub speed_one_euro: OneEuroParams,
    /// Minimum screen-space distance (pt) below which adjacent samples are merged (default `0.2 pt`).
    pub merge_spacing_screen_pt: f64,
    /// Maximum dwell time (seconds) before flushing a merged cluster (default `0.100` s = `100 ms`).
    pub merge_time_limit_s: f64,
    /// Minimum timestamp delta clamp (seconds) to prevent division by zero (default `1e-6` s).
    pub min_dt_s: f64,
}

impl Default for CleanOptions {
    fn default() -> Self {
        Self {
            position_mode: PositionSmoothing::Fit,
            position_fit_half_window_s: 0.030,
            position_window_half_window_s: 0.0085,
            position_one_euro: OneEuroParams {
                min_cutoff_hz: 10.0,
                beta: 0.5,
                derivative_cutoff_hz: 1.0,
            },
            pressure_mode: ScalarSmoothing::Window,
            pressure_window_half_window_s: 0.0205,
            pressure_one_euro: OneEuroParams {
                min_cutoff_hz: 6.0,
                beta: 0.5,
                derivative_cutoff_hz: 1.0,
            },
            speed_mode: ScalarSmoothing::Window,
            speed_window_half_window_s: 0.020,
            speed_one_euro: OneEuroParams {
                min_cutoff_hz: 4.0,
                beta: 0.002,
                derivative_cutoff_hz: 1.0,
            },
            merge_spacing_screen_pt: 0.2,
            merge_time_limit_s: 0.100,
            min_dt_s: 1e-6,
        }
    }
}

impl CleanOptions {
    /// Validates all cleaning thresholds and window durations.
    pub fn validate(&self) -> Result<(), InkError> {
        self.position_one_euro.validate()?;
        self.pressure_one_euro.validate()?;
        self.speed_one_euro.validate()?;

        let strictly_positive = [
            self.position_fit_half_window_s,
            self.position_window_half_window_s,
            self.pressure_window_half_window_s,
            self.speed_window_half_window_s,
            self.merge_time_limit_s,
            self.min_dt_s,
        ];
        if strictly_positive
            .iter()
            .any(|&v| !v.is_finite() || v <= 0.0)
        {
            return Err(InkError::InvalidInput);
        }
        if !self.merge_spacing_screen_pt.is_finite() || self.merge_spacing_screen_pt < 0.0 {
            return Err(InkError::InvalidInput);
        }
        Ok(())
    }
}

/// Primary signal source driving dynamic stroke width (`T-003`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WidthSource {
    /// Modulate width strictly by stylus pressure.
    Force,
    /// Modulate width inversely by stroke speed (with `growIn` tapering).
    Speed,
    /// Combine stylus pressure curve with mild speed modulation (canonical default).
    #[default]
    ForceAndSpeed,
    /// Directional nib physics (`DownStroke` / `BroadEdge` + optional barrel roll).
    Nib,
}

/// Directional nib width transfer rule (`T-003`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NibRule {
    /// Classic fountain pen rule: `(1 + cos(theta - theta_nib)) / 2`.
    #[default]
    DownStroke,
    /// Chisel / calligraphy broad-edge rule: `|cos(theta - theta_nib)|`.
    BroadEdge,
}

/// Configuration for delayed force reconciliation, dynamic width, nib physics, and cone guard (`T-003`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WidthOptions {
    /// User-selected base pen thickness in PDF points (default `2.5 pt`).
    pub base_pen_width_pt: f64,
    /// Dynamic width modulation mode (default [`WidthSource::ForceAndSpeed`]).
    pub source: WidthSource,
    /// Lower width multiplier bound relative to `base_pen_width_pt` (default `0.40`).
    pub min_width_ratio: f64,
    /// Upper width multiplier bound relative to `base_pen_width_pt` (default `2.02`).
    pub max_width_ratio: f64,
    /// Median writing force mapping to `1.0x` width (default `0.25`).
    pub average_force: f64,
    /// Full pressure threshold mapping to `max_width_ratio` (default `1.00`).
    pub full_pressure: f64,
    /// Nominal writing speed mapping to `1.0x` width in `pt/s` (default `390.0`).
    pub average_speed_pts: f64,
    /// Fast stroke speed mapping to `min_width_ratio` in `pt/s` (default `1200.0`).
    pub fast_speed_pts: f64,
    /// Speed modulation weight in [`WidthSource::ForceAndSpeed`] mode (default `-0.30`).
    pub both_speed_change: f64,
    /// Directional nib transfer rule (default [`NibRule::DownStroke`]).
    pub nib_rule: NibRule,
    /// Base nib orientation angle in degrees (default `90.0`).
    pub nib_angle_deg: f64,
    /// Minimum cross-stroke thickness ratio for nib mode (default `0.60`).
    pub nib_thin_ratio: f64,
    /// Whether to add Apple Pencil Pro `roll_angle` to the nib orientation (default `true`).
    pub use_roll_angle: bool,
    /// Maximum spatial width derivative `|dw/ds|` in `pt/pt` (default `0.30`).
    pub max_width_derivative: f64,
    /// Initial width multiplier for `.speed` `growIn` tapering (default `0.45`).
    pub grow_in_start: f64,
    /// `growIn` ramp length as a multiple of `base_pen_width_pt` (default `1.20`).
    pub grow_in_length_mult: f64,
    /// Synthetic finger force at zero velocity (default `0.45`).
    pub finger_slow_force: f64,
    /// Synthetic finger force at fast velocity (default `0.15`).
    pub finger_fast_force: f64,
    /// Velocity threshold in `pt/s` for synthetic finger force ramp (default `1400.0`).
    pub finger_fast_speed_pts: f64,
    /// Whether to delay freezing samples awaiting Apple Pencil real force updates (default `true`).
    pub waits_for_real_force: bool,
    /// Maximum wait window (seconds) for delayed real force updates (default `0.120` s = `120 ms`).
    pub real_force_wait_s: f64,
    /// Forward cone-angle pressure gradient guard in degrees (default `85.0`).
    pub cone_forward_deg: f64,
    /// Backward pen-lift tail adjustment cone angle in degrees (default `75.0`).
    pub cone_backward_deg: f64,
    /// Early-exit convergence epsilon in PDF points for backward tail adjustment (default `2e-4`).
    pub back_adjust_eps: f64,
    /// Number of finalized points grouped per frozen GPU geometry chunk (default `48`).
    pub chunk_size: usize,
}

impl Default for WidthOptions {
    fn default() -> Self {
        Self {
            base_pen_width_pt: 2.5,
            source: WidthSource::ForceAndSpeed,
            min_width_ratio: 0.40,
            max_width_ratio: 2.02,
            average_force: 0.25,
            full_pressure: 1.00,
            average_speed_pts: 390.0,
            fast_speed_pts: 1200.0,
            both_speed_change: -0.30,
            nib_rule: NibRule::DownStroke,
            nib_angle_deg: 90.0,
            nib_thin_ratio: 0.60,
            use_roll_angle: true,
            max_width_derivative: 0.30,
            grow_in_start: 0.45,
            grow_in_length_mult: 1.20,
            finger_slow_force: 0.45,
            finger_fast_force: 0.15,
            finger_fast_speed_pts: 1400.0,
            waits_for_real_force: true,
            real_force_wait_s: 0.120,
            cone_forward_deg: 85.0,
            cone_backward_deg: 75.0,
            back_adjust_eps: 2e-4,
            chunk_size: 48,
        }
    }
}

impl WidthOptions {
    /// Validates all width model, reconciliation, and cone-guard parameters.
    pub fn validate(&self) -> Result<(), InkError> {
        let all_floats = [
            self.base_pen_width_pt,
            self.min_width_ratio,
            self.max_width_ratio,
            self.average_force,
            self.full_pressure,
            self.average_speed_pts,
            self.fast_speed_pts,
            self.both_speed_change,
            self.nib_angle_deg,
            self.nib_thin_ratio,
            self.max_width_derivative,
            self.grow_in_start,
            self.grow_in_length_mult,
            self.finger_slow_force,
            self.finger_fast_force,
            self.finger_fast_speed_pts,
            self.real_force_wait_s,
            self.cone_forward_deg,
            self.cone_backward_deg,
            self.back_adjust_eps,
        ];
        if all_floats.iter().any(|v| !v.is_finite()) {
            return Err(InkError::InvalidInput);
        }

        let valid = self.base_pen_width_pt > 0.0
            && self.min_width_ratio > 0.0
            && self.max_width_ratio >= self.min_width_ratio
            && self.average_force > 0.0
            && self.full_pressure > self.average_force
            && self.average_speed_pts > 0.0
            && self.fast_speed_pts > self.average_speed_pts
            && (-1.0..=1.0).contains(&self.both_speed_change)
            && self.nib_thin_ratio > 0.0
            && self.nib_thin_ratio <= 1.0
            && self.max_width_derivative > 0.0
            && self.grow_in_start > 0.0
            && self.grow_in_start <= 1.0
            && self.grow_in_length_mult >= 0.0
            && (0.0..=1.0).contains(&self.finger_slow_force)
            && (0.0..=1.0).contains(&self.finger_fast_force)
            && self.finger_fast_speed_pts > 0.0
            && self.real_force_wait_s >= 0.0
            && self.cone_forward_deg > 0.0
            && self.cone_forward_deg < 90.0
            && self.cone_backward_deg > 0.0
            && self.cone_backward_deg < 90.0
            && self.back_adjust_eps > 0.0
            && self.chunk_size > 0;

        if !valid {
            return Err(InkError::InvalidInput);
        }
        Ok(())
    }
}

/// Zoom-scaling policy for online 3D Ramer–Douglas–Peucker simplification (`T-004`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ZoomRule {
    /// Fixed page-space tolerance regardless of viewport zoom.
    Page,
    /// Fixed screen-space tolerance (`tolerance_pt / max(zoom, 0.05)`).
    Screen,
    /// Tighten tolerance only when zoomed in (`tolerance_pt / max(zoom, 1.0)`).
    #[default]
    ScreenWhenZoomedIn,
}

/// Configuration for online 3D `(x, y, lambda * r)` RDP simplification (`T-004`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SimplifyOptions {
    /// Whether online 3D RDP simplification is enabled (default `true`).
    pub enabled: bool,
    /// Base simplification error tolerance in points (default `0.2 pt`).
    pub tolerance_pt: f64,
    /// Viewport zoom scaling rule (default [`ZoomRule::ScreenWhenZoomedIn`]).
    pub zoom_rule: ZoomRule,
    /// Radius weight `lambda` in `E = d_pos + lambda * d_rad` (default `1.0`).
    pub radius_weight_lambda: f64,
    /// Maximum open RDP window length before forcing a flush (default `64`, max `128`).
    pub window_limit: usize,
}

impl Default for SimplifyOptions {
    fn default() -> Self {
        Self {
            enabled: true,
            tolerance_pt: 0.2,
            zoom_rule: ZoomRule::ScreenWhenZoomedIn,
            radius_weight_lambda: 1.0,
            window_limit: 64,
        }
    }
}

impl SimplifyOptions {
    /// Validates simplification tolerance, radius weight, and window bounds.
    pub fn validate(&self) -> Result<(), InkError> {
        if !self.tolerance_pt.is_finite()
            || self.tolerance_pt <= 0.0
            || !self.radius_weight_lambda.is_finite()
            || self.radius_weight_lambda < 0.0
            || !(2..=128).contains(&self.window_limit)
        {
            return Err(InkError::InvalidInput);
        }
        Ok(())
    }
}

/// Parametric curve representation used to fit the stroke centerline (`T-005`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CentreLineCurve {
    /// Tangent-derived cubic Bézier spans (`reach = 1/3`).
    Cubic,
    /// Centripetal Catmull-Rom spline (`alpha = 0.5`), preventing cusps and loops.
    #[default]
    CatmullRom,
    /// Direct linear segments (lowest cost / far-zoom fallback).
    Lines,
}

/// Configuration for stroke centerline curve fitting and arc-length resampling (`T-005`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CentreLineOptions {
    /// Curve fitting mode (default [`CentreLineCurve::CatmullRom`]).
    pub curve: CentreLineCurve,
    /// Catmull-Rom parameterization exponent (`0.5` = centripetal).
    pub catmull_rom_alpha: f64,
    /// Cubic handle reach factor as a fraction of chord length (default `1.0 / 3.0`).
    pub cubic_reach: f64,
    /// Maximum centerline subdivision step length in PDF points (default `1.0 pt`).
    pub max_segment_pt: f64,
    /// Curve flattening / `quad_too_curvy` error tolerance in PDF points (default `0.15 pt`).
    pub flatness_tol_pt: f64,
}

impl Default for CentreLineOptions {
    fn default() -> Self {
        Self {
            curve: CentreLineCurve::CatmullRom,
            catmull_rom_alpha: 0.5,
            cubic_reach: 1.0 / 3.0,
            max_segment_pt: 1.0,
            flatness_tol_pt: 0.15,
        }
    }
}

impl CentreLineOptions {
    /// Validates centerline spline and flattening parameters.
    pub fn validate(&self) -> Result<(), InkError> {
        if !self.catmull_rom_alpha.is_finite()
            || !(0.0..=1.0).contains(&self.catmull_rom_alpha)
            || !self.cubic_reach.is_finite()
            || self.cubic_reach <= 0.0
            || self.cubic_reach > 1.0
            || !self.max_segment_pt.is_finite()
            || self.max_segment_pt <= 0.0
            || !self.flatness_tol_pt.is_finite()
            || self.flatness_tol_pt <= 0.0
        {
            return Err(InkError::InvalidInput);
        }
        Ok(())
    }
}

/// End-cap geometry style for variable-width stroke ribbons (`T-005`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CapStyle {
    /// Semicircular round end-caps.
    #[default]
    Round,
    /// Flush square / flat end-caps.
    Flat,
}

/// Strategy for resolving inner-edge self-folds on tight turns (`T-005`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FoldRule {
    /// Trim inner edge vertices buried inside adjacent stroke discs (default).
    #[default]
    Trim,
    /// Untangle folded edges across `untangle_reach` and emit a capsule patch.
    Patch,
}

/// Configuration for variable-width ribbon outline generation and tessellation (`T-005`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutlineOptions {
    /// Start/end cap style (default [`CapStyle::Round`]).
    pub cap_style: CapStyle,
    /// Inner-edge fold resolution rule (default [`FoldRule::Trim`]).
    pub fold_rule: FoldRule,
    /// Slope compensation clamp `|dr/ds| <= slope_limit` (default `0.5`).
    pub slope_limit: f64,
    /// Maximum neighbor lookback/lookahead span for [`FoldRule::Patch`] (default `8`).
    pub untangle_reach: usize,
    /// Radius slope threshold triggering fold detection (default `0.7`).
    pub fold_slope: f64,
    /// Number of neighbor segments covered by a capsule patch (default `1`).
    pub patch_span: usize,
    /// Whether to split the ribbon into capped sub-ribbons at sharp turns (default `true`).
    pub splits_turns: bool,
    /// Turn angle threshold in degrees for sharp corner splitting (default `45.0`).
    pub split_angle_deg: f64,
    /// Whether to insert turn discs on tight unsplit corners (default `true`).
    pub turn_discs: bool,
    /// Turn angle threshold in degrees for turn disc insertion (default `50.0`).
    pub turn_angle_deg: f64,
    /// Minimum triangle-fan segments per round cap (default `6`).
    pub cap_segments_min: u32,
    /// Maximum triangle-fan segments per round cap (default `24`).
    pub cap_segments_max: u32,
}

impl Default for OutlineOptions {
    fn default() -> Self {
        Self {
            cap_style: CapStyle::Round,
            fold_rule: FoldRule::Trim,
            slope_limit: 0.5,
            untangle_reach: 8,
            fold_slope: 0.7,
            patch_span: 1,
            splits_turns: true,
            split_angle_deg: 45.0,
            turn_discs: true,
            turn_angle_deg: 50.0,
            cap_segments_min: 6,
            cap_segments_max: 24,
        }
    }
}

impl OutlineOptions {
    /// Validates all ribbon outline, sharp-corner split, and cap parameters.
    pub fn validate(&self) -> Result<(), InkError> {
        let valid = self.slope_limit.is_finite()
            && self.slope_limit > 0.0
            && self.slope_limit < 1.0
            && self.fold_slope.is_finite()
            && self.fold_slope > 0.0
            && self.fold_slope <= 1.0
            && self.split_angle_deg.is_finite()
            && self.split_angle_deg > 0.0
            && self.split_angle_deg <= 180.0
            && self.turn_angle_deg.is_finite()
            && self.turn_angle_deg > 0.0
            && self.turn_angle_deg <= 180.0
            && self.cap_segments_min >= 2
            && self.cap_segments_max >= self.cap_segments_min;

        if !valid {
            return Err(InkError::InvalidInput);
        }
        Ok(())
    }
}

/// Top-level configuration aggregate for [`crate::LiveStrokePipeline`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InkPipelineOptions {
    /// Stage 1: sample merging and 3-channel signal smoothing (`T-002`).
    pub clean: CleanOptions,
    /// Stage 2: delayed force reconciliation, dynamic width, nib physics, and cone guard (`T-003`).
    pub width: WidthOptions,
    /// Stage 3: online 3D `(x, y, lambda * r)` RDP simplification (`T-004`).
    pub simplify: SimplifyOptions,
    /// Stage 4a: centerline curve fitting and arc-length quadrature (`T-005`).
    pub centerline: CentreLineOptions,
    /// Stage 4b: variable-width ribbon outline and fold handling (`T-005`).
    pub outline: OutlineOptions,
    /// Number of finalized points per frozen geometry chunk (default `48`).
    pub chunk_size: usize,
}

impl Default for InkPipelineOptions {
    fn default() -> Self {
        Self {
            clean: CleanOptions::default(),
            width: WidthOptions::default(),
            simplify: SimplifyOptions::default(),
            centerline: CentreLineOptions::default(),
            outline: OutlineOptions::default(),
            chunk_size: 48,
        }
    }
}

impl InkPipelineOptions {
    /// Validates every stage configuration and rejects any `NaN`, `±Inf`, or out-of-range threshold.
    pub fn validate(&self) -> Result<(), InkError> {
        if self.chunk_size == 0 {
            return Err(InkError::InvalidInput);
        }
        self.clean.validate()?;
        self.width.validate()?;
        self.simplify.validate()?;
        self.centerline.validate()?;
        self.outline.validate()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_defaults_match_spec_and_validate() {
        let opts = InkPipelineOptions::default();
        assert_eq!(opts.validate(), Ok(()));

        // T-002 canonical clean defaults
        assert!((opts.clean.merge_spacing_screen_pt - 0.2).abs() < 1e-12);
        assert!((opts.clean.merge_time_limit_s - 0.100).abs() < 1e-12);
        assert!((opts.clean.position_fit_half_window_s - 0.030).abs() < 1e-12);
        assert!((opts.clean.pressure_window_half_window_s - 0.0205).abs() < 1e-12);
        assert!((opts.clean.speed_window_half_window_s - 0.020).abs() < 1e-12);

        // T-003 canonical width defaults
        assert!((opts.width.real_force_wait_s - 0.120).abs() < 1e-12);
        assert!((opts.width.max_width_derivative - 0.30).abs() < 1e-12);
        assert_eq!(opts.width.chunk_size, 48);

        // T-004 canonical simplify defaults
        assert!((opts.simplify.tolerance_pt - 0.2).abs() < 1e-12);
        assert_eq!(opts.simplify.window_limit, 64);

        // T-005 canonical centerline & outline defaults
        assert!((opts.centerline.catmull_rom_alpha - 0.5).abs() < 1e-12);
        assert!((opts.outline.split_angle_deg - 45.0).abs() < 1e-12);
        assert_eq!(opts.chunk_size, 48);
    }

    #[test]
    fn options_validate_rejects_nan_inf_and_invalid_thresholds() {
        let mut bad_clean = InkPipelineOptions::default();
        bad_clean.clean.position_fit_half_window_s = f64::NAN;
        assert_eq!(bad_clean.validate(), Err(InkError::InvalidInput));

        let mut bad_merge = InkPipelineOptions::default();
        bad_merge.clean.merge_spacing_screen_pt = -0.1;
        assert_eq!(bad_merge.validate(), Err(InkError::InvalidInput));

        let mut bad_width = InkPipelineOptions::default();
        bad_width.width.max_width_derivative = f64::INFINITY;
        assert_eq!(bad_width.validate(), Err(InkError::InvalidInput));

        let mut bad_force_bounds = InkPipelineOptions::default();
        bad_force_bounds.width.average_force = 1.0;
        bad_force_bounds.width.full_pressure = 0.5;
        assert_eq!(bad_force_bounds.validate(), Err(InkError::InvalidInput));

        let mut bad_cone = InkPipelineOptions::default();
        bad_cone.width.cone_forward_deg = 90.0;
        assert_eq!(bad_cone.validate(), Err(InkError::InvalidInput));

        let mut bad_rdp_tol = InkPipelineOptions::default();
        bad_rdp_tol.simplify.tolerance_pt = 0.0;
        assert_eq!(bad_rdp_tol.validate(), Err(InkError::InvalidInput));

        let mut bad_rdp_win = InkPipelineOptions::default();
        bad_rdp_win.simplify.window_limit = 1;
        assert_eq!(bad_rdp_win.validate(), Err(InkError::InvalidInput));

        let mut bad_rdp_win_hi = InkPipelineOptions::default();
        bad_rdp_win_hi.simplify.window_limit = 256;
        assert_eq!(bad_rdp_win_hi.validate(), Err(InkError::InvalidInput));

        let mut bad_alpha = InkPipelineOptions::default();
        bad_alpha.centerline.catmull_rom_alpha = 1.5;
        assert_eq!(bad_alpha.validate(), Err(InkError::InvalidInput));

        let mut bad_angle = InkPipelineOptions::default();
        bad_angle.outline.split_angle_deg = f64::NEG_INFINITY;
        assert_eq!(bad_angle.validate(), Err(InkError::InvalidInput));

        let mut bad_caps = InkPipelineOptions::default();
        bad_caps.outline.cap_segments_min = 16;
        bad_caps.outline.cap_segments_max = 8;
        assert_eq!(bad_caps.validate(), Err(InkError::InvalidInput));

        let bad_chunk = InkPipelineOptions {
            chunk_size: 0,
            ..InkPipelineOptions::default()
        };
        assert_eq!(bad_chunk.validate(), Err(InkError::InvalidInput));
    }
}
