//! Zero-phase symmetric triangular (Bartlett) window filter (`T-002`).
//!
//! Implements Spec §4.D (`docs/specs/01_ink_math_signal_processing.md`) for position (`±8.5 ms`),
//! pressure/force (`±20.5 ms`), and speed (`±20.0 ms`) channels with zero heap allocations and
//! safe degenerate fallbacks.

use crate::clean::poly_fit::TimedPoint2D;
use crate::Vec2;

/// Minimum accumulated Bartlett kernel weight below which the filter returns `fallback`.
const WEIGHT_EPSILON: f64 = 1e-12;

/// Timestamped scalar sample (`f64`) used for force and speed window smoothing.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct TimedScalar {
    /// Sample timestamp in seconds.
    pub t: f64,
    /// Scalar channel value (e.g., stylus force or screen-space speed).
    pub value: f64,
}

/// Zero-phase symmetric triangular (Bartlett) window smoother (`w_k = max(0, 1 - |u_k| / h)`).
#[derive(Debug, Clone, Copy)]
pub struct SymmetricWindowFilter {
    half_window_s: f64,
}

impl SymmetricWindowFilter {
    /// Creates a new symmetric Bartlett window filter with half-window duration `half_window_s`
    /// in seconds (`0.0085` for position, `0.0205` for force, `0.020` for speed).
    #[must_use]
    pub fn new(half_window_s: f64) -> Self {
        Self { half_window_s }
    }

    /// Returns the configured symmetric half-window duration in seconds.
    #[must_use]
    pub const fn half_window_s(&self) -> f64 {
        self.half_window_s
    }

    /// Smooths a scalar signal around `center_t` over an arbitrary sample iterator with zero heap
    /// allocations.
    ///
    /// Non-finite samples are skipped; if `half_window_s <= 0.0`, `center_t` is non-finite, or
    /// the total kernel weight is `< 1e-12`, `fallback` is returned unchanged.
    #[must_use]
    pub fn smooth_scalar_iter<I>(&self, center_t: f64, fallback: f64, samples: I) -> f64
    where
        I: IntoIterator<Item = TimedScalar>,
    {
        let half_win = self.half_window_s;
        if !half_win.is_finite() || half_win <= 0.0 || !center_t.is_finite() {
            return fallback;
        }

        let mut weight_sum = 0.0;
        let mut weighted_value = 0.0;

        for sample in samples {
            if !sample.t.is_finite() || !sample.value.is_finite() {
                continue;
            }
            let dt = sample.t - center_t;
            if !dt.is_finite() {
                continue;
            }
            let weight = (1.0 - dt.abs() / half_win).max(0.0);
            if !weight.is_finite() || weight <= 0.0 {
                continue;
            }
            weight_sum += weight;
            weighted_value += weight * sample.value;
        }

        if !weight_sum.is_finite() || weight_sum < WEIGHT_EPSILON {
            return fallback;
        }

        let smoothed = weighted_value / weight_sum;
        if smoothed.is_finite() {
            smoothed
        } else {
            fallback
        }
    }

    /// Smooths a 2D position signal around `center_t` over an arbitrary sample iterator with zero
    /// heap allocations.
    ///
    /// Non-finite samples are skipped; if `half_window_s <= 0.0`, `center_t` is non-finite, or
    /// the total kernel weight is `< 1e-12`, `fallback` is returned unchanged.
    #[must_use]
    pub fn smooth_vec2_iter<I>(&self, center_t: f64, fallback: Vec2, samples: I) -> Vec2
    where
        I: IntoIterator<Item = TimedPoint2D>,
    {
        let half_win = self.half_window_s;
        if !half_win.is_finite() || half_win <= 0.0 || !center_t.is_finite() {
            return fallback;
        }

        let mut weight_sum = 0.0;
        let mut weighted_x = 0.0;
        let mut weighted_y = 0.0;

        for sample in samples {
            if !sample.t.is_finite() || !sample.x.is_finite() || !sample.y.is_finite() {
                continue;
            }
            let dt = sample.t - center_t;
            if !dt.is_finite() {
                continue;
            }
            let weight = (1.0 - dt.abs() / half_win).max(0.0);
            if !weight.is_finite() || weight <= 0.0 {
                continue;
            }
            weight_sum += weight;
            weighted_x += weight * sample.x;
            weighted_y += weight * sample.y;
        }

        if !weight_sum.is_finite() || weight_sum < WEIGHT_EPSILON {
            return fallback;
        }

        let smoothed = Vec2::new(weighted_x / weight_sum, weighted_y / weight_sum);
        if smoothed.is_finite() {
            smoothed
        } else {
            fallback
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_bartlett_zero_phase_and_degenerate_fallback() {
        let filter = SymmetricWindowFilter::new(0.020);
        assert!((filter.half_window_s() - 0.020).abs() < 1e-15);

        // 1. Zero-phase preservation on a symmetric linear ramp (scalar & 2D).
        let center_t = 0.500;
        let dt = 0.004;
        let scalar_ramp: Vec<TimedScalar> = (-5..=5)
            .map(|k| {
                let t = center_t + f64::from(k) * dt;
                TimedScalar {
                    t,
                    value: 10.0 + 40.0 * t,
                }
            })
            .collect();
        let expected_scalar = 10.0 + 40.0 * center_t;
        let smoothed_scalar = filter.smooth_scalar_iter(center_t, -1.0, scalar_ramp);
        assert!((smoothed_scalar - expected_scalar).abs() < 1e-12);

        let vec_ramp: Vec<TimedPoint2D> = (-5..=5)
            .map(|k| {
                let t = center_t + f64::from(k) * dt;
                TimedPoint2D {
                    t,
                    x: 5.0 + 100.0 * t,
                    y: -3.0 - 50.0 * t,
                }
            })
            .collect();
        let smoothed_vec = filter.smooth_vec2_iter(center_t, Vec2::default(), vec_ramp);
        assert!((smoothed_vec.x - (5.0 + 100.0 * center_t)).abs() < 1e-12);
        assert!((smoothed_vec.y - (-3.0 - 50.0 * center_t)).abs() < 1e-12);

        // 2. Exact Bartlett weights check: u = -0.010 (w=0.5), u = 0 (w=1.0), u = +0.020 (w=0.0).
        let tri_samples = [
            TimedScalar {
                t: 0.490,
                value: 2.0,
            },
            TimedScalar {
                t: 0.500,
                value: 8.0,
            },
            TimedScalar {
                t: 0.520,
                value: 1000.0, // exact boundary => weight 0.0
            },
        ];
        // Expected: (0.5 * 2.0 + 1.0 * 8.0) / (0.5 + 1.0) = 9.0 / 1.5 = 6.0
        let tri_res = filter.smooth_scalar_iter(0.500, -1.0, tri_samples);
        assert!((tri_res - 6.0).abs() < 1e-12);

        // 3. Degenerate cases and non-finite inputs return fallback safely.
        let fallback_s = 0.42;
        let fallback_v = Vec2::new(7.0, -9.0);
        let outside_and_nan = [
            TimedScalar {
                t: 0.480, // boundary: w == 0
                value: 1.0,
            },
            TimedScalar {
                t: 0.500,
                value: f64::NAN,
            },
            TimedScalar {
                t: f64::INFINITY,
                value: 3.0,
            },
        ];
        assert!(
            (filter.smooth_scalar_iter(0.500, fallback_s, outside_and_nan) - fallback_s).abs()
                < 1e-15
        );
        assert!(
            (SymmetricWindowFilter::new(0.0).smooth_scalar_iter(0.5, fallback_s, tri_samples)
                - fallback_s)
                .abs()
                < 1e-15
        );
        assert!(
            (SymmetricWindowFilter::new(-0.02).smooth_scalar_iter(0.5, fallback_s, tri_samples)
                - fallback_s)
                .abs()
                < 1e-15
        );
        assert!(
            (SymmetricWindowFilter::new(f64::NAN).smooth_scalar_iter(0.5, fallback_s, tri_samples)
                - fallback_s)
                .abs()
                < 1e-15
        );
        assert!(
            (filter.smooth_scalar_iter(f64::NAN, fallback_s, tri_samples) - fallback_s).abs()
                < 1e-15
        );

        let empty_v: [TimedPoint2D; 0] = [];
        assert_eq!(
            filter.smooth_vec2_iter(0.5, fallback_v, empty_v),
            fallback_v
        );
        assert_eq!(
            SymmetricWindowFilter::new(f64::INFINITY).smooth_vec2_iter(0.5, fallback_v, empty_v),
            fallback_v
        );
    }

    #[test]
    fn window_supports_position_pressure_and_speed_half_windows() {
        // Canonical Spec §4.D half-windows: position ±8.5 ms, force ±20.5 ms, speed ±20.0 ms.
        let pos_filter = SymmetricWindowFilter::new(0.0085);
        let force_filter = SymmetricWindowFilter::new(0.0205);
        let speed_filter = SymmetricWindowFilter::new(0.0200);

        assert!((pos_filter.half_window_s() - 0.0085).abs() < 1e-15);
        assert!((force_filter.half_window_s() - 0.0205).abs() < 1e-15);
        assert!((speed_filter.half_window_s() - 0.0200).abs() < 1e-15);

        let center_t = 1.000;

        // Position ±8.5 ms: point at +0.00425 has w = 0.5; point at +0.010 is outside (w = 0).
        let pos_samples = [
            TimedPoint2D {
                t: 1.000,
                x: 10.0,
                y: 20.0,
            },
            TimedPoint2D {
                t: 1.00425,
                x: 16.0,
                y: 26.0,
            },
            TimedPoint2D {
                t: 1.010,
                x: 999.0,
                y: 999.0,
            },
        ];
        let pos_out = pos_filter.smooth_vec2_iter(center_t, Vec2::default(), pos_samples);
        // (1.0 * 10 + 0.5 * 16) / 1.5 = 18 / 1.5 = 12.0; y = (20 + 13) / 1.5 = 22.0
        assert!((pos_out.x - 12.0).abs() < 1e-12);
        assert!((pos_out.y - 22.0).abs() < 1e-12);

        // Force ±20.5 ms vs Speed ±20.0 ms: sample at +0.02025 s is inside force window (w > 0)
        // but strictly outside speed window (w == 0).
        let boundary_samples = [
            TimedScalar {
                t: 1.000,
                value: 0.5,
            },
            TimedScalar {
                t: 1.02025,
                value: 1.0,
            },
        ];
        let force_out = force_filter.smooth_scalar_iter(center_t, 0.0, boundary_samples);
        let speed_out = speed_filter.smooth_scalar_iter(center_t, 0.0, boundary_samples);

        assert!(
            force_out > 0.5,
            "±20.5 ms force window must include +20.25 ms sample, got {force_out}"
        );
        assert!(
            (speed_out - 0.5).abs() < 1e-12,
            "±20.0 ms speed window must exclude +20.25 ms sample, got {speed_out}"
        );
    }
}
