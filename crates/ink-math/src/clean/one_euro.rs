//! Causal 1D and isotropic 2D One-Euro (`1€`) adaptive low-pass filters (`T-002`, Spec §4.E).
//!
//! [`OneEuro2D`] computes a single scalar cutoff from screen-space velocity magnitude
//! `zoom_scale * ||v_hat||_2` and applies the identical scalar `alpha(f_c, dt)` to both X and Y,
//! guaranteeing exact rotational isotropy without diagonal directional skew.

use core::f64::consts::TAU;

use crate::options::OneEuroParams;
use crate::vec2::Vec2;

/// Hard lower bound on timestamp deltas (seconds) preventing division by zero.
const ABS_MIN_DT_S: f64 = 1e-6;

/// Sanitizes One-Euro tuning parameters so cutoff frequencies remain strictly positive and finite.
fn sanitize_params(params: OneEuroParams) -> OneEuroParams {
    OneEuroParams {
        min_cutoff_hz: if params.min_cutoff_hz.is_finite() && params.min_cutoff_hz > 0.0 {
            params.min_cutoff_hz
        } else {
            1.0
        },
        beta: if params.beta.is_finite() && params.beta >= 0.0 {
            params.beta
        } else {
            0.0
        },
        derivative_cutoff_hz: if params.derivative_cutoff_hz.is_finite()
            && params.derivative_cutoff_hz > 0.0
        {
            params.derivative_cutoff_hz
        } else {
            1.0
        },
    }
}

/// Sanitizes `min_dt_s` so it is always finite and at least `1e-6` seconds.
fn sanitize_min_dt(min_dt_s: f64) -> f64 {
    if min_dt_s.is_finite() && min_dt_s > ABS_MIN_DT_S {
        min_dt_s
    } else {
        ABS_MIN_DT_S
    }
}

/// Computes `alpha(f_c, dt) = 1.0 / (1.0 + 1.0 / (2 * PI * f_c * dt))` safely in `(0.0, 1.0]`.
#[inline]
fn smoothing_factor(cutoff_hz: f64, dt: f64) -> f64 {
    let denom = TAU * cutoff_hz * dt;
    if denom.is_nan() || denom <= 0.0 {
        return f64::MIN_POSITIVE;
    }
    if !denom.is_finite() {
        return 1.0;
    }
    let alpha = 1.0 / (1.0 + 1.0 / denom);
    if alpha.is_finite() && alpha > 0.0 {
        alpha.min(1.0)
    } else {
        // Equivalent form denom / (1 + denom) handles extreme subnormal underflow cleanly.
        let alt = denom / (1.0 + denom);
        if alt.is_finite() && alt > 0.0 {
            alt.min(1.0)
        } else {
            f64::MIN_POSITIVE
        }
    }
}

/// Causal scalar 1D One-Euro adaptive low-pass filter for force and speed channels.
#[derive(Debug, Clone, Copy)]
pub struct OneEuro1D {
    params: OneEuroParams,
    min_dt_s: f64,
    initialized: bool,
    x_hat: f64,
    dx_hat: f64,
    last_timestamp_sec: f64,
}

impl OneEuro1D {
    /// Constructs a new 1D One-Euro filter with the given tuning parameters and minimum `dt` floor.
    #[must_use]
    pub fn new(params: OneEuroParams, min_dt_s: f64) -> Self {
        Self {
            params: sanitize_params(params),
            min_dt_s: sanitize_min_dt(min_dt_s),
            initialized: false,
            x_hat: 0.0,
            dx_hat: 0.0,
            last_timestamp_sec: 0.0,
        }
    }

    /// Resets filter memory so the next finite sample re-initializes the state directly.
    pub fn reset(&mut self) {
        self.initialized = false;
        self.x_hat = 0.0;
        self.dx_hat = 0.0;
        self.last_timestamp_sec = 0.0;
    }

    /// Filters a scalar observation `value` at `timestamp_sec`.
    ///
    /// Non-finite inputs (`NaN` / `±Inf`) never panic and leave internal state untouched,
    /// returning the previous filtered output (or `0.0` before initialization).
    #[must_use]
    pub fn filter(&mut self, value: f64, timestamp_sec: f64) -> f64 {
        if !value.is_finite() || !timestamp_sec.is_finite() {
            return if self.initialized { self.x_hat } else { 0.0 };
        }

        if !self.initialized {
            self.initialized = true;
            self.x_hat = value;
            self.dx_hat = 0.0;
            self.last_timestamp_sec = timestamp_sec;
            return value;
        }

        let dt = (timestamp_sec - self.last_timestamp_sec)
            .max(self.min_dt_s)
            .max(ABS_MIN_DT_S);
        let raw_dx = (value - self.x_hat) / dt;
        if !raw_dx.is_finite() {
            return self.x_hat;
        }

        let alpha_d = smoothing_factor(self.params.derivative_cutoff_hz, dt);
        let dx_hat = self.dx_hat + alpha_d * (raw_dx - self.dx_hat);
        let cutoff = self.params.min_cutoff_hz + self.params.beta * dx_hat.abs();
        let alpha = smoothing_factor(cutoff, dt);
        let x_hat = self.x_hat + alpha * (value - self.x_hat);

        if !dx_hat.is_finite() || !x_hat.is_finite() {
            return self.x_hat;
        }

        self.x_hat = x_hat;
        self.dx_hat = dx_hat;
        self.last_timestamp_sec = self.last_timestamp_sec.max(timestamp_sec);
        x_hat
    }
}

/// Isotropic 2D One-Euro filter scaled by screen-space velocity magnitude (`zoom_scale * ||v||_2`).
///
/// Both X and Y share a single scalar cutoff and smoothing factor `alpha(f_c, dt)` so filtering
/// commutes with arbitrary 2D rotations.
#[derive(Debug, Clone, Copy)]
pub struct OneEuro2D {
    params: OneEuroParams,
    min_dt_s: f64,
    initialized: bool,
    pos_hat: Vec2,
    vel_hat: Vec2,
    last_timestamp_sec: f64,
}

impl OneEuro2D {
    /// Constructs a new isotropic 2D One-Euro filter with the given parameters and minimum `dt` floor.
    #[must_use]
    pub fn new(params: OneEuroParams, min_dt_s: f64) -> Self {
        Self {
            params: sanitize_params(params),
            min_dt_s: sanitize_min_dt(min_dt_s),
            initialized: false,
            pos_hat: Vec2::default(),
            vel_hat: Vec2::default(),
            last_timestamp_sec: 0.0,
        }
    }

    /// Resets filter memory so the next valid sample re-initializes the state directly.
    pub fn reset(&mut self) {
        self.initialized = false;
        self.pos_hat = Vec2::default();
        self.vel_hat = Vec2::default();
        self.last_timestamp_sec = 0.0;
    }

    /// Filters a 2D page-space position `pos` at `timestamp_sec` with viewport `zoom_scale`.
    ///
    /// Non-finite inputs (`NaN` / `±Inf`) or `zoom_scale <= 0.0` never panic and leave internal
    /// state untouched, returning the previous filtered position (or `(0.0, 0.0)` before initialization).
    #[must_use]
    pub fn filter(&mut self, pos: Vec2, timestamp_sec: f64, zoom_scale: f64) -> Vec2 {
        if !pos.is_finite()
            || !timestamp_sec.is_finite()
            || !zoom_scale.is_finite()
            || zoom_scale <= 0.0
        {
            return if self.initialized {
                self.pos_hat
            } else {
                Vec2::default()
            };
        }

        if !self.initialized {
            self.initialized = true;
            self.pos_hat = pos;
            self.vel_hat = Vec2::new(0.0, 0.0);
            self.last_timestamp_sec = timestamp_sec;
            return pos;
        }

        let dt = (timestamp_sec - self.last_timestamp_sec)
            .max(self.min_dt_s)
            .max(ABS_MIN_DT_S);
        let raw_vel = Vec2::new((pos.x - self.pos_hat.x) / dt, (pos.y - self.pos_hat.y) / dt);
        if !raw_vel.is_finite() {
            return self.pos_hat;
        }

        let alpha_d = smoothing_factor(self.params.derivative_cutoff_hz, dt);
        let vel_hat = Vec2::new(
            self.vel_hat.x + alpha_d * (raw_vel.x - self.vel_hat.x),
            self.vel_hat.y + alpha_d * (raw_vel.y - self.vel_hat.y),
        );
        let screen_speed = zoom_scale * vel_hat.length();
        let cutoff = self.params.min_cutoff_hz + self.params.beta * screen_speed;
        let alpha = smoothing_factor(cutoff, dt);
        let pos_hat = Vec2::new(
            self.pos_hat.x + alpha * (pos.x - self.pos_hat.x),
            self.pos_hat.y + alpha * (pos.y - self.pos_hat.y),
        );

        if !vel_hat.is_finite() || !pos_hat.is_finite() {
            return self.pos_hat;
        }

        self.pos_hat = pos_hat;
        self.vel_hat = vel_hat;
        self.last_timestamp_sec = self.last_timestamp_sec.max(timestamp_sec);
        pos_hat
    }
}

#[cfg(test)]
mod tests {
    use core::f64::consts::FRAC_PI_4;

    use super::*;

    fn rotate(v: Vec2, angle_rad: f64) -> Vec2 {
        let (sin_a, cos_a) = angle_rad.sin_cos();
        Vec2::new(v.x * cos_a - v.y * sin_a, v.x * sin_a + v.y * cos_a)
    }

    #[test]
    fn one_euro_2d_isotropic_rotation_invariance() {
        let params = OneEuroParams {
            min_cutoff_hz: 10.0,
            beta: 0.5,
            derivative_cutoff_hz: 1.0,
        };
        let mut filter_orig = OneEuro2D::new(params, 1e-6);
        let mut filter_rot = OneEuro2D::new(params, 1e-6);

        let dt = 1.0 / 240.0;
        let zoom = 2.25;
        let mut max_err = 0.0_f64;

        for step in 0..240 {
            let t = f64::from(step) * dt;
            // Curved trajectory with deterministic high-frequency jitter.
            let jitter_x = 0.35 * (t * 95.0).sin();
            let jitter_y = 0.25 * (t * 140.0).cos();
            let p = Vec2::new(
                120.0 * t + jitter_x,
                180.0 * (t - 0.5) * (t - 0.5) + jitter_y,
            );
            let p_rot = rotate(p, FRAC_PI_4);

            let out_orig = filter_orig.filter(p, t, zoom);
            let out_orig_then_rot = rotate(out_orig, FRAC_PI_4);
            let out_rot = filter_rot.filter(p_rot, t, zoom);

            let err = out_orig_then_rot.distance_to(out_rot);
            assert!(err.is_finite());
            max_err = max_err.max(err);
        }

        assert!(
            max_err < 1e-5,
            "OneEuro2D must be rotation-invariant (< 1e-5), got max_err={max_err}"
        );
    }

    #[test]
    fn one_euro_1d_and_2d_zero_dt_safety() {
        let params_1d = OneEuroParams {
            min_cutoff_hz: 6.0,
            beta: 0.5,
            derivative_cutoff_hz: 1.0,
        };
        let mut f1 = OneEuro1D::new(params_1d, 1e-6);
        let a0 = f1.filter(0.25, 1.0);
        assert!((a0 - 0.25).abs() < 1e-12);
        // Zero dt and backwards dt must remain finite and panic-free.
        let a1 = f1.filter(0.75, 1.0);
        let a2 = f1.filter(0.50, 0.5);
        assert!(a1.is_finite());
        assert!(a2.is_finite());

        // Non-finite input must not corrupt internal state.
        let before_nan = a2;
        assert!((f1.filter(f64::NAN, 1.004) - before_nan).abs() < 1e-12);
        assert!((f1.filter(0.6, f64::INFINITY) - before_nan).abs() < 1e-12);
        let after_nan = f1.filter(0.6, 1.008);
        assert!(after_nan.is_finite());

        // Reset restores clean initial state.
        f1.reset();
        assert!((f1.filter(0.9, 2.0) - 0.9).abs() < 1e-12);

        let params_2d = OneEuroParams {
            min_cutoff_hz: 10.0,
            beta: 0.5,
            derivative_cutoff_hz: 1.0,
        };
        let mut f2 = OneEuro2D::new(params_2d, 1e-6);
        let p0 = f2.filter(Vec2::new(10.0, 20.0), 1.0, 1.5);
        assert_eq!(p0, Vec2::new(10.0, 20.0));
        // Zero dt and backwards dt stay finite.
        let p1 = f2.filter(Vec2::new(15.0, 25.0), 1.0, 1.5);
        let p2 = f2.filter(Vec2::new(12.0, 22.0), 0.2, 1.5);
        assert!(p1.is_finite());
        assert!(p2.is_finite());

        // Non-finite coords / timestamp / invalid zoom leave state untouched.
        assert_eq!(f2.filter(Vec2::new(f64::NAN, 1.0), 1.01, 1.5), p2);
        assert_eq!(f2.filter(Vec2::new(1.0, 2.0), f64::NEG_INFINITY, 1.5), p2);
        assert_eq!(f2.filter(Vec2::new(1.0, 2.0), 1.01, 0.0), p2);
        assert_eq!(f2.filter(Vec2::new(1.0, 2.0), 1.01, -1.0), p2);
        assert!(f2.filter(Vec2::new(14.0, 24.0), 1.01, 1.5).is_finite());

        f2.reset();
        assert_eq!(
            f2.filter(Vec2::new(3.0, 4.0), 5.0, 1.0),
            Vec2::new(3.0, 4.0)
        );
    }

    #[test]
    fn smoothing_factor_stays_in_unit_interval() {
        for fc in [1e-6, 1.0, 10.0, 1e6, 1e12] {
            for dt in [1e-6, 1.0 / 240.0, 0.1, 10.0] {
                let a = smoothing_factor(fc, dt);
                assert!(a.is_finite() && a > 0.0 && a <= 1.0);
            }
        }
        assert!(smoothing_factor(f64::INFINITY, 1e-3).is_finite());
    }
}
