//! Local quadratic weighted polynomial regression (`PositionSmoothing::Fit`, `T-002`).
//!
//! Implements Spec §4.C (`docs/specs/01_ink_math_signal_processing.md`):
//! - Tricube kernel `w_k = (1 - min(|u_k| / h, 1)^3)^3`
//! - Dimensionless time normalization `u_tilde = (t_k - center_t) / h` in `[-1.0, +1.0]`
//!   in `f64` so `u_tilde^4` never suffers from `h^4` ill-conditioning
//! - Shared 3×3 symmetric normal matrix for X and Y with Tikhonov regularization
//!   `diag(0.0, 1e-9, 1e-9)` and closed-form cofactor/Cramer evaluation at `u_tilde = 0`
//! - Degenerate fallbacks (`M < 2` -> `center_pos`, `M == 2` -> 1st-degree weighted linear fit,
//!   singular matrix -> weighted average -> `center_pos`) with zero heap allocations and zero panics.

use crate::Vec2;

/// Tikhonov regularization added to linear and quadratic diagonal entries (`diag(0, 1e-9, 1e-9)`).
const TIKHONOV_LAMBDA: f64 = 1e-9;

/// Minimum absolute determinant required to accept a closed-form normal-equation solution.
const DET_EPSILON: f64 = 1e-12;

/// Minimum accumulated kernel weight required to compute a weighted average fallback.
const WEIGHT_EPSILON: f64 = 1e-12;

/// Threshold below which `center_pos` is used as a local coordinate origin to improve
/// floating-point conditioning without risking subtraction overflow near `f64::MAX`.
const ORIGIN_SHIFT_LIMIT: f64 = 1e150;

/// Timestamped 2D sample in page-space coordinates (`f64`).
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct TimedPoint2D {
    /// Sample timestamp in seconds.
    pub t: f64,
    /// Page-space horizontal coordinate.
    pub x: f64,
    /// Page-space vertical coordinate.
    pub y: f64,
}

/// Non-causal local quadratic weighted least-squares smoother (`PositionSmoothing::Fit`).
#[derive(Debug, Clone, Copy)]
pub struct LocalQuadraticFit {
    half_window_s: f64,
}

/// Accumulated normal-equation moments for a single centered window.
struct NormalMoments {
    count: usize,
    s0: f64,
    s1: f64,
    s2: f64,
    s3: f64,
    s4: f64,
    bx0: f64,
    bx1: f64,
    bx2: f64,
    by0: f64,
    by1: f64,
    by2: f64,
}

impl LocalQuadraticFit {
    /// Creates a new local quadratic fitter with symmetric half-window duration `half_window_s`
    /// (in seconds, canonical default `0.030` s = `±30 ms`).
    #[must_use]
    pub fn new(half_window_s: f64) -> Self {
        Self { half_window_s }
    }

    /// Returns the configured symmetric half-window duration in seconds.
    #[must_use]
    pub const fn half_window_s(&self) -> f64 {
        self.half_window_s
    }

    /// Evaluates the local quadratic polynomial fit at `center_t` over an arbitrary sample
    /// iterator with zero heap allocations.
    ///
    /// Falls back safely to `center_pos` when `half_window_s <= 0.0`, non-finite inputs prevent a
    /// valid window, or fewer than 2 positively weighted samples fall inside `[center_t - h, center_t + h]`.
    #[must_use]
    pub fn evaluate_iter<I>(&self, center_t: f64, center_pos: Vec2, samples: I) -> Vec2
    where
        I: IntoIterator<Item = TimedPoint2D>,
    {
        let half_win = self.half_window_s;
        if !half_win.is_finite() || half_win <= 0.0 || !center_t.is_finite() {
            return center_pos;
        }

        let origin_x = if center_pos.x.is_finite() && center_pos.x.abs() < ORIGIN_SHIFT_LIMIT {
            center_pos.x
        } else {
            0.0
        };
        let origin_y = if center_pos.y.is_finite() && center_pos.y.abs() < ORIGIN_SHIFT_LIMIT {
            center_pos.y
        } else {
            0.0
        };

        let moments = accumulate_moments(center_t, half_win, origin_x, origin_y, samples);

        if moments.count < 2 {
            return center_pos;
        }

        if moments.count == 2 {
            return solve_linear(&moments, origin_x, origin_y, center_pos);
        }

        solve_quadratic(&moments, origin_x, origin_y, center_pos)
    }

    /// Evaluates the local quadratic fit centered at `samples[center_idx]`, returning `None` if
    /// `center_idx` is out of bounds.
    #[must_use]
    pub fn evaluate_slice(&self, samples: &[TimedPoint2D], center_idx: usize) -> Option<Vec2> {
        let center = *samples.get(center_idx)?;
        Some(self.evaluate_iter(
            center.t,
            Vec2::new(center.x, center.y),
            samples.iter().copied(),
        ))
    }
}

fn accumulate_moments<I>(
    center_t: f64,
    half_win: f64,
    origin_x: f64,
    origin_y: f64,
    samples: I,
) -> NormalMoments
where
    I: IntoIterator<Item = TimedPoint2D>,
{
    let mut moments = NormalMoments {
        count: 0,
        s0: 0.0,
        s1: 0.0,
        s2: 0.0,
        s3: 0.0,
        s4: 0.0,
        bx0: 0.0,
        bx1: 0.0,
        bx2: 0.0,
        by0: 0.0,
        by1: 0.0,
        by2: 0.0,
    };

    for sample in samples {
        if !sample.t.is_finite() || !sample.x.is_finite() || !sample.y.is_finite() {
            continue;
        }
        let dt = sample.t - center_t;
        if !dt.is_finite() || dt.abs() > half_win {
            continue;
        }

        // Dimensionless time u_tilde in [-1.0, +1.0] prevents h^4 ill-conditioning.
        let u_norm = dt / half_win;
        let q = u_norm.abs().min(1.0);
        let one_minus_q3 = 1.0 - q.powi(3);
        let weight = one_minus_q3.powi(3);
        if !weight.is_finite() || weight <= 0.0 {
            continue;
        }

        let dx = sample.x - origin_x;
        let dy = sample.y - origin_y;
        if !dx.is_finite() || !dy.is_finite() {
            continue;
        }

        let u2 = u_norm * u_norm;
        let u3 = u2 * u_norm;
        let u4 = u2 * u2;
        let wu1 = weight * u_norm;
        let wu2 = weight * u2;

        moments.count += 1;
        moments.s0 += weight;
        moments.s1 += wu1;
        moments.s2 += wu2;
        moments.s3 += weight * u3;
        moments.s4 += weight * u4;

        moments.bx0 += weight * dx;
        moments.bx1 += wu1 * dx;
        moments.bx2 += wu2 * dx;

        moments.by0 += weight * dy;
        moments.by1 += wu1 * dy;
        moments.by2 += wu2 * dy;
    }

    moments
}

fn weighted_average_fallback(
    moments: &NormalMoments,
    origin_x: f64,
    origin_y: f64,
    center_pos: Vec2,
) -> Vec2 {
    if !moments.s0.is_finite() || moments.s0 < WEIGHT_EPSILON {
        return center_pos;
    }
    let avg = Vec2::new(
        origin_x + moments.bx0 / moments.s0,
        origin_y + moments.by0 / moments.s0,
    );
    if avg.is_finite() {
        avg
    } else {
        center_pos
    }
}

fn solve_linear(moments: &NormalMoments, origin_x: f64, origin_y: f64, center_pos: Vec2) -> Vec2 {
    let m00 = moments.s0;
    let m01 = moments.s1;
    let m11 = moments.s2 + TIKHONOV_LAMBDA;
    let det = m00 * m11 - m01 * m01;

    if det.is_finite() && det.abs() >= DET_EPSILON {
        let a0x = (moments.bx0 * m11 - moments.bx1 * m01) / det;
        let a0y = (moments.by0 * m11 - moments.by1 * m01) / det;
        let fitted = Vec2::new(origin_x + a0x, origin_y + a0y);
        if fitted.is_finite() {
            return fitted;
        }
    }

    weighted_average_fallback(moments, origin_x, origin_y, center_pos)
}

fn solve_quadratic(
    moments: &NormalMoments,
    origin_x: f64,
    origin_y: f64,
    center_pos: Vec2,
) -> Vec2 {
    let m00 = moments.s0;
    let m01 = moments.s1;
    let m02 = moments.s2;
    let m11 = moments.s2 + TIKHONOV_LAMBDA;
    let m12 = moments.s3;
    let m22 = moments.s4 + TIKHONOV_LAMBDA;

    // First-row cofactors of symmetric 3x3 normal matrix M (shared by X and Y).
    let c0 = m11 * m22 - m12 * m12;
    let c1 = m02 * m12 - m01 * m22;
    let c2 = m01 * m12 - m02 * m11;
    let det = m00 * c0 + m01 * c1 + m02 * c2;

    if det.is_finite() && det.abs() >= DET_EPSILON {
        let a0x = (moments.bx0 * c0 + moments.bx1 * c1 + moments.bx2 * c2) / det;
        let a0y = (moments.by0 * c0 + moments.by1 * c1 + moments.by2 * c2) / det;
        let fitted = Vec2::new(origin_x + a0x, origin_y + a0y);
        if fitted.is_finite() {
            return fitted;
        }
    }

    weighted_average_fallback(moments, origin_x, origin_y, center_pos)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval_poly_x(t: f64) -> f64 {
        3.0 + 50.0 * t - 120.0 * t * t
    }

    fn pt(t: f64, x: f64, y: f64) -> TimedPoint2D {
        TimedPoint2D { t, x, y }
    }

    fn eval_poly_y(t: f64) -> f64 {
        -7.0 + 25.0 * t + 80.0 * t * t
    }

    #[test]
    fn fit_exact_quadratic_recovery() {
        let fitter = LocalQuadraticFit::new(0.030);
        assert!((fitter.half_window_s() - 0.030).abs() < 1e-15);

        let dt = 1.0 / 240.0;
        let samples: Vec<TimedPoint2D> = (0..120)
            .map(|i| {
                let t = f64::from(i) * dt;
                pt(t, eval_poly_x(t), eval_poly_y(t))
            })
            .collect();

        // Check both interior symmetric windows and near-edge asymmetric windows (M >= 3).
        for (idx, sample) in samples.iter().enumerate() {
            let result = fitter.evaluate_slice(&samples, idx);
            assert!(result.is_some());
            if let Some(pos) = result {
                let err_x = (pos.x - sample.x).abs();
                let err_y = (pos.y - sample.y).abs();
                assert!(
                    err_x < 1e-6,
                    "x error too large at idx={idx}: err_x={err_x} (got {}, expected {})",
                    pos.x,
                    sample.x
                );
                assert!(
                    err_y < 1e-6,
                    "y error too large at idx={idx}: err_y={err_y} (got {}, expected {})",
                    pos.y,
                    sample.y
                );
            }
        }

        // Out-of-bounds index returns None without panicking.
        assert_eq!(fitter.evaluate_slice(&samples, samples.len()), None);
    }

    #[test]
    fn fit_handles_singular_coincident_timestamps_without_nan() {
        let fitter = LocalQuadraticFit::new(0.030);
        let fallback = Vec2::new(10.0, 20.0);

        // 1. All timestamps strictly coincident at center_t -> falls back to weighted average.
        let coincident = [
            pt(0.5, 10.0, 20.0),
            pt(0.5, 14.0, 26.0),
            pt(0.5, 18.0, 32.0),
            pt(0.5, 22.0, 38.0),
        ];
        let res = fitter.evaluate_iter(0.5, fallback, coincident);
        assert!(res.is_finite());
        assert!((res.x - 16.0).abs() < 1e-9);
        assert!((res.y - 29.0).abs() < 1e-9);

        // 2. All timestamps coincident at a non-zero offset within window.
        let shifted_coincident = [pt(0.51, 4.0, 8.0), pt(0.51, 6.0, 12.0), pt(0.51, 8.0, 16.0)];
        let res_shifted = fitter.evaluate_iter(0.5, fallback, shifted_coincident);
        assert!(res_shifted.is_finite());
        assert!((res_shifted.x - 6.0).abs() < 1e-9);
        assert!((res_shifted.y - 12.0).abs() < 1e-9);

        // 3. Only two distinct timestamps among 4 samples (rank-2 3x3 normal matrix).
        let rank2 = [
            pt(0.50, 10.0, 20.0),
            pt(0.50, 12.0, 22.0),
            pt(0.515, 30.0, 40.0),
            pt(0.515, 32.0, 42.0),
        ];
        let res_rank2 = fitter.evaluate_iter(0.50, fallback, rank2);
        assert!(res_rank2.is_finite());
        assert!((res_rank2.x - 11.0).abs() < 1e-5);
        assert!((res_rank2.y - 21.0).abs() < 1e-5);

        // 4. Non-finite samples and degenerate half-windows never produce NaN/Inf.
        let polluted = [
            pt(f64::NAN, 1.0, 2.0),
            pt(0.5, f64::INFINITY, 2.0),
            pt(0.5, 1.0, f64::NEG_INFINITY),
        ];
        assert_eq!(fitter.evaluate_iter(0.5, fallback, polluted), fallback);

        for bad_h in [0.0, -0.03, f64::NAN, f64::INFINITY] {
            assert_eq!(
                LocalQuadraticFit::new(bad_h).evaluate_iter(0.5, fallback, coincident),
                fallback
            );
        }
        assert_eq!(
            fitter.evaluate_iter(f64::NAN, fallback, coincident),
            fallback
        );
    }

    #[test]
    fn fit_falls_back_cleanly_for_one_and_two_points() {
        let fitter = LocalQuadraticFit::new(0.030);
        let center_pos = Vec2::new(42.0, -17.5);

        // M == 0: empty window returns center_pos.
        let empty: [TimedPoint2D; 0] = [];
        assert_eq!(fitter.evaluate_iter(1.0, center_pos, empty), center_pos);

        // M == 1: single sample (plus one outside window and one at exact boundary w == 0).
        let one_in_window = [
            TimedPoint2D {
                t: 0.90,
                x: 0.0,
                y: 0.0,
            },
            TimedPoint2D {
                t: 0.97,
                x: 5.0,
                y: 5.0,
            },
            TimedPoint2D {
                t: 1.0,
                x: 42.0,
                y: -17.5,
            },
        ];
        assert_eq!(
            fitter.evaluate_iter(1.0, center_pos, one_in_window),
            center_pos
        );

        // M == 2: exact 1st-degree linear fit recovery at center_t.
        let two_linear = [
            TimedPoint2D {
                t: 0.99,
                x: 10.0 + 100.0 * (-0.01),
                y: 50.0 - 200.0 * (-0.01),
            },
            TimedPoint2D {
                t: 1.02,
                x: 10.0 + 100.0 * 0.02,
                y: 50.0 - 200.0 * 0.02,
            },
        ];
        let fitted_linear = fitter.evaluate_iter(1.0, center_pos, two_linear);
        assert!(fitted_linear.is_finite());
        assert!((fitted_linear.x - 10.0).abs() < 1e-6);
        assert!((fitted_linear.y - 50.0).abs() < 1e-6);

        // M == 2 with coincident timestamps falls back to weighted average cleanly.
        let two_coincident = [
            TimedPoint2D {
                t: 1.0,
                x: 20.0,
                y: 40.0,
            },
            TimedPoint2D {
                t: 1.0,
                x: 30.0,
                y: 60.0,
            },
        ];
        let fitted_coincident = fitter.evaluate_iter(1.0, center_pos, two_coincident);
        assert!(fitted_coincident.is_finite());
        assert!((fitted_coincident.x - 25.0).abs() < 1e-9);
        assert!((fitted_coincident.y - 50.0).abs() < 1e-9);
    }
}
