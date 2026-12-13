//! Deterministic 3-round Numerical Recipes LCG scatter, precomputed [`RandomAnglePool`], and
//! crate-internal zero-libm pure IEEE-754 transcendental helpers (`T-007`).
//!
//! Guarantees zero temporal shimmering across zoom/scroll/replay and bit-exact determinism across
//! iPadOS (Apple Silicon ARM64), macOS, Windows (`x86_64`), and Android without calling system RNGs
//! or platform `libm` transcendental routines.

use core::f64::consts::{FRAC_2_PI, FRAC_PI_2, FRAC_PI_6, PI, TAU};

/// Numerical Recipes LCG multiplier (`a = 3877.0`).
pub const LCG_A: f64 = 3877.0;

/// Numerical Recipes LCG increment (`c = 29573.0`).
pub const LCG_C: f64 = 29573.0;

/// Numerical Recipes LCG modulus (`m = 139_968.0`).
pub const LCG_M: f64 = 139_968.0;

/// Seed offset applied for the orthogonal second scatter axis (`s_0 + 17.31`).
pub const ORTHOGONAL_SEED_OFFSET: f64 = 17.31;

/// Fallback seed value substituted when `seed < 0.0` or `!seed.is_finite()`.
const NEGATIVE_SEED_FALLBACK: f64 = 0.1;

/// Fixed power-of-two capacity of [`RandomAnglePool`].
pub const RANDOM_ANGLE_POOL_LEN: usize = 256;

/// Upper bound on binary scaling shifts in [`reduce_trig_arg`] (`> 1024` exponent bits).
const MAX_TRIG_REDUCTION_SHIFTS: u32 = 1080;

// High-precision Cody-Waite split of `pi / 2` (> 100 bits total accuracy).
const PIO2_1: f64 = f64::from_bits(0x3FF9_21FB_5440_0000);
const PIO2_2: f64 = f64::from_bits(0x3DD0_B461_1A60_0000);
const PIO2_3: f64 = f64::from_bits(0x3BA3_198A_2E03_7073);

// Cody-Waite split of `ln(2)` (> 100 bits total accuracy).
const LN2_HI: f64 = f64::from_bits(0x3FE6_2E42_FEE0_0000);
const LN2_LO: f64 = f64::from_bits(0x3DEA_39EF_3579_3C76);
const INV_LN2: f64 = core::f64::consts::LOG2_E;

// Constants for `det_atan2_f64` octant reduction (`2 - sqrt(3)` and `sqrt(3)`).
const SQRT3: f64 = 1.732_050_807_568_877_2;
const TAN_PI_12: f64 = 0.267_949_192_431_122_7;

/// Evaluates the 3-round Numerical Recipes LCG positional scatter (`Spec 02` §4.A):
///
/// - `x_0 = 0.1` when `seed < 0.0 || !seed.is_finite()`, else `seed`
/// - `x_{n+1} = (3877.0 * x_n + 29573.0) % 139968.0` for `n = 0, 1, 2`
/// - Output: `(2.0 * x_3 / 139968.0 - 1.0) in [-1.0, +1.0]`
///
/// Only when the first multiplication `3877.0 * x_0 + 29573.0` overflows IEEE-754 `f64` to `+Inf`
/// (`seed > ~4.63e304`) is `x_0` reduced modulo `LCG_M` before round 1 to guarantee zero `NaN`.
#[must_use]
pub fn deterministic_lcg_scatter(seed: f64) -> f32 {
    let mut x = if seed < 0.0 || !seed.is_finite() {
        NEGATIVE_SEED_FALLBACK
    } else {
        seed
    };

    let round1 = LCG_A * x + LCG_C;
    x = if round1.is_finite() {
        round1 % LCG_M
    } else {
        (LCG_A * (x % LCG_M) + LCG_C) % LCG_M
    };
    x = (LCG_A * x + LCG_C) % LCG_M;
    x = (LCG_A * x + LCG_C) % LCG_M;

    (((2.0 * x) / LCG_M) - 1.0).clamp(-1.0, 1.0) as f32
}

/// Evaluates two orthogonal scatter coordinates in `[-1.0, +1.0]` using raw `seed` for X and
/// `seed + 17.31` for Y (`Spec 02` §4.A), normalizing each axis independently inside
/// [`deterministic_lcg_scatter`].
#[must_use]
pub fn deterministic_lcg_scatter_2d(seed: f64) -> [f32; 2] {
    [
        deterministic_lcg_scatter(seed),
        deterministic_lcg_scatter(seed + ORTHOGONAL_SEED_OFFSET),
    ]
}

/// Crate-internal pure IEEE-754 overflow/underflow-safe Euclidean norm `sqrt(x^2 + y^2)` using
/// only `+`, `-`, `*`, `/`, and exact IEEE-754 `sqrt` (zero platform `libm` calls, never `NaN`).
#[must_use]
pub(crate) fn det_hypot_f64(x: f64, y: f64) -> f64 {
    if !x.is_finite() || !y.is_finite() {
        return 0.0;
    }
    let ax = x.abs();
    let ay = y.abs();
    let (hi, lo) = if ax >= ay { (ax, ay) } else { (ay, ax) };
    if hi == 0.0 {
        return 0.0;
    }
    let ratio = lo / hi;
    let out = hi * (1.0 + ratio * ratio).sqrt();
    if out.is_finite() {
        out
    } else {
        f64::MAX
    }
}

/// Reduces any finite angle `x` into `(quadrant & 3, r)` with `|r| <= pi / 4` in guaranteed
/// `O(1024)` bounded steps using pure IEEE-754 arithmetic (zero platform `libm` calls).
fn reduce_trig_arg(x: f64) -> (i64, f64) {
    let reduced = if x.abs() <= 1.0e9 {
        x
    } else {
        let sign = if x.is_sign_negative() { -1.0 } else { 1.0 };
        let mut rem = x.abs();
        let mut chunk = TAU;
        let mut shifts = 0_u32;
        while chunk <= rem * 0.5 && shifts < MAX_TRIG_REDUCTION_SHIFTS {
            let next = chunk * 2.0;
            if !next.is_finite() {
                break;
            }
            chunk = next;
            shifts += 1;
        }
        for _ in 0..=shifts {
            if rem >= chunk {
                rem -= chunk;
            }
            chunk *= 0.5;
            if rem < TAU {
                break;
            }
        }
        if rem >= TAU {
            rem %= TAU;
        }
        sign * rem
    };

    let scaled = reduced * FRAC_2_PI;
    let k = if scaled >= 0.0 {
        (scaled + 0.5) as i64
    } else {
        (scaled - 0.5) as i64
    };
    let kf = k as f64;
    let r = ((reduced - kf * PIO2_1) - kf * PIO2_2) - kf * PIO2_3;
    (k & 3, r)
}

#[inline]
fn sin_kernel(r: f64) -> f64 {
    let r2 = r * r;
    let poly = -1.0 / 1_307_674_368_000.0;
    let poly = 1.0 / 6_227_020_800.0 + r2 * poly;
    let poly = -1.0 / 39_916_800.0 + r2 * poly;
    let poly = 1.0 / 362_880.0 + r2 * poly;
    let poly = -1.0 / 5_040.0 + r2 * poly;
    let poly = 1.0 / 120.0 + r2 * poly;
    let poly = -1.0 / 6.0 + r2 * poly;
    r + r * r2 * poly
}

#[inline]
fn cos_kernel(r: f64) -> f64 {
    let r2 = r * r;
    let poly = 1.0 / 20_922_789_888_000.0;
    let poly = -1.0 / 87_178_291_200.0 + r2 * poly;
    let poly = 1.0 / 479_001_600.0 + r2 * poly;
    let poly = -1.0 / 3_628_800.0 + r2 * poly;
    let poly = 1.0 / 40_320.0 + r2 * poly;
    let poly = -1.0 / 720.0 + r2 * poly;
    let poly = 1.0 / 24.0 + r2 * poly;
    1.0 - 0.5 * r2 + r2 * r2 * poly
}

/// Crate-internal pure IEEE-754 deterministic `sin(x)` accurate to `< 1e-15` (returns `0.0` on
/// non-finite input, zero platform `libm` calls).
#[must_use]
pub(crate) fn det_sin_f64(x: f64) -> f64 {
    if !x.is_finite() {
        return 0.0;
    }
    if x == 0.0 {
        return x;
    }
    let (quad, r) = reduce_trig_arg(x);
    let out = match quad {
        0 => sin_kernel(r),
        1 => cos_kernel(r),
        2 => -sin_kernel(r),
        _ => -cos_kernel(r),
    };
    out.clamp(-1.0, 1.0)
}

/// Crate-internal pure IEEE-754 deterministic `cos(x)` accurate to `< 1e-15` (returns `0.0` on
/// non-finite input, zero platform `libm` calls).
#[must_use]
pub(crate) fn det_cos_f64(x: f64) -> f64 {
    if !x.is_finite() {
        return 0.0;
    }
    let (quad, r) = reduce_trig_arg(x);
    let out = match quad {
        0 => cos_kernel(r),
        1 => -sin_kernel(r),
        2 => -cos_kernel(r),
        _ => sin_kernel(r),
    };
    out.clamp(-1.0, 1.0)
}

#[inline]
fn atan_small(w: f64) -> f64 {
    // Degree-23 Taylor polynomial on `|w| <= 2 - sqrt(3) ≈ 0.26795` (error < 2.2e-16).
    let w2 = w * w;
    let poly = -1.0 / 23.0;
    let poly = 1.0 / 21.0 + w2 * poly;
    let poly = -1.0 / 19.0 + w2 * poly;
    let poly = 1.0 / 17.0 + w2 * poly;
    let poly = -1.0 / 15.0 + w2 * poly;
    let poly = 1.0 / 13.0 + w2 * poly;
    let poly = -1.0 / 11.0 + w2 * poly;
    let poly = 1.0 / 9.0 + w2 * poly;
    let poly = -1.0 / 7.0 + w2 * poly;
    let poly = 1.0 / 5.0 + w2 * poly;
    let poly = -1.0 / 3.0 + w2 * poly;
    w + w * w2 * poly
}

#[inline]
fn atan_unit(u: f64) -> f64 {
    if u <= TAN_PI_12 {
        atan_small(u)
    } else {
        let w = (u * SQRT3 - 1.0) / (SQRT3 + u);
        FRAC_PI_6 + atan_small(w)
    }
}

/// Crate-internal pure IEEE-754 deterministic `atan2(y, x)` accurate to `< 1e-15` (returns `0.0`
/// on non-finite input, zero platform `libm` calls).
#[must_use]
pub(crate) fn det_atan2_f64(y: f64, x: f64) -> f64 {
    if !y.is_finite() || !x.is_finite() {
        return 0.0;
    }
    let y_neg = y.is_sign_negative();
    let x_neg = x.is_sign_negative();
    let sign_y = if y_neg { -1.0 } else { 1.0 };

    if y == 0.0 {
        return if x_neg { sign_y * PI } else { y };
    }
    if x == 0.0 {
        return sign_y * FRAC_PI_2;
    }

    let ax = x.abs();
    let ay = y.abs();
    let base = if ax >= ay {
        atan_unit(ay / ax)
    } else {
        FRAC_PI_2 - atan_unit(ax / ay)
    };
    let angle = if x_neg { PI - base } else { base };
    sign_y * angle
}

fn det_ln_positive(x: f64) -> f64 {
    let mut val = x;
    let mut exp_adjust: i32 = 0;
    let bits = val.to_bits();
    let raw_exp = ((bits >> 52) & 0x7FF) as i32;
    if raw_exp == 0 {
        // Normalize subnormals by multiplying by 2^54.
        val *= f64::from_bits((1023 + 54) << 52);
        exp_adjust -= 54;
    }
    let norm_bits = val.to_bits();
    let mut e = (((norm_bits >> 52) & 0x7FF) as i32) - 1023 + exp_adjust;
    let mut m = f64::from_bits((norm_bits & 0x000F_FFFF_FFFF_FFFF) | (1023_u64 << 52));
    if m > core::f64::consts::SQRT_2 {
        m *= 0.5;
        e += 1;
    }

    // Hyperbolic reduction `t = (m - 1) / (m + 1)` gives `|t| <= 0.171573`.
    let t = (m - 1.0) / (m + 1.0);
    let t2 = t * t;
    let poly = 1.0 / 19.0;
    let poly = 1.0 / 17.0 + t2 * poly;
    let poly = 1.0 / 15.0 + t2 * poly;
    let poly = 1.0 / 13.0 + t2 * poly;
    let poly = 1.0 / 11.0 + t2 * poly;
    let poly = 1.0 / 9.0 + t2 * poly;
    let poly = 1.0 / 7.0 + t2 * poly;
    let poly = 1.0 / 5.0 + t2 * poly;
    let poly = 1.0 / 3.0 + t2 * poly;
    let poly = 1.0 + t2 * poly;
    let ln_m = 2.0 * t * poly;

    let ef = f64::from(e);
    ef * LN2_HI + (ef * LN2_LO + ln_m)
}

fn scale_pow2(val: f64, k: i32) -> f64 {
    if k > 1023 {
        return f64::INFINITY;
    }
    if k < -1074 {
        return 0.0;
    }
    if k >= -1022 {
        let factor = f64::from_bits(((k + 1023) as u64) << 52);
        val * factor
    } else {
        // Split subnormal scaling into two exact powers of two.
        let first = f64::from_bits(1_u64 << 52); // 2^-1022
        let rem = k + 1022;
        let second = f64::from_bits(((rem + 1023) as u64) << 52);
        (val * first) * second
    }
}

fn det_exp_f64(z: f64) -> f64 {
    if !z.is_finite() {
        return 0.0;
    }
    if z <= -746.0 {
        return 0.0;
    }
    if z >= 710.0 {
        return f64::INFINITY;
    }
    let scaled = z * INV_LN2;
    let k = if scaled >= 0.0 {
        (scaled + 0.5) as i32
    } else {
        (scaled - 0.5) as i32
    };
    let kf = f64::from(k);
    let r = (z - kf * LN2_HI) - kf * LN2_LO;

    // Degree-13 Taylor polynomial on `|r| <= ln(2)/2 ≈ 0.3466` (error < 4e-18).
    let poly = 1.0 / 6_227_020_800.0;
    let poly = 1.0 / 479_001_600.0 + r * poly;
    let poly = 1.0 / 39_916_800.0 + r * poly;
    let poly = 1.0 / 3_628_800.0 + r * poly;
    let poly = 1.0 / 362_880.0 + r * poly;
    let poly = 1.0 / 40_320.0 + r * poly;
    let poly = 1.0 / 5_040.0 + r * poly;
    let poly = 1.0 / 720.0 + r * poly;
    let poly = 1.0 / 120.0 + r * poly;
    let poly = 1.0 / 24.0 + r * poly;
    let poly = 1.0 / 6.0 + r * poly;
    let poly = 0.5 + r * poly;
    let poly = 1.0 + r * poly;
    let exp_r = 1.0 + r * poly;
    scale_pow2(exp_r, k)
}

/// Crate-internal pure IEEE-754 deterministic `base.powf(exp)` for unit-interval inputs
/// `base in [0.0, 1.0]` and non-negative finite exponents (`< 1e-14` accuracy, never `NaN`, zero
/// platform `libm` calls).
#[must_use]
pub(crate) fn det_pow_unit_f64(base: f64, exp: f64) -> f64 {
    if !base.is_finite() || !exp.is_finite() || exp < 0.0 {
        return 0.0;
    }
    if exp == 0.0 {
        return 1.0;
    }
    if base <= 0.0 {
        return 0.0;
    }
    if base >= 1.0 {
        return 1.0;
    }
    det_exp_f64(exp * det_ln_positive(base)).clamp(0.0, 1.0)
}

/// Crate-internal pure IEEE-754 deterministic `base.powf(exp)` for positive finite `base > 0.0`
/// and finite `exp` (`< 1e-13` accuracy, returns `0.0` on invalid/non-finite/overflowing inputs,
/// zero platform `libm` calls).
#[must_use]
pub(crate) fn det_pow_pos_f64(base: f64, exp: f64) -> f64 {
    if !base.is_finite() || !exp.is_finite() || base <= 0.0 {
        return 0.0;
    }
    if exp == 0.0 || (base - 1.0).abs() == 0.0 {
        return 1.0;
    }
    let out = det_exp_f64(exp * det_ln_positive(base));
    if out.is_finite() {
        out
    } else {
        0.0
    }
}

/// Precomputed 256-entry deterministic angle table in `[0, 2π)` for zero-cost hot-path stamp
/// rotation (`StampRotationMode::Random`).
#[derive(Clone, Debug, PartialEq)]
pub struct RandomAnglePool {
    angles: [f32; RANDOM_ANGLE_POOL_LEN],
}

impl RandomAnglePool {
    /// Builds the deterministic 256-angle table once using [`deterministic_lcg_scatter`].
    #[must_use]
    pub fn new() -> Self {
        let mut angles = [0.0_f32; RANDOM_ANGLE_POOL_LEN];
        for (idx, slot) in angles.iter_mut().enumerate() {
            let scatter = f64::from(deterministic_lcg_scatter((idx as f64) + 1.0));
            let unit = f64::midpoint(scatter, 1.0).clamp(0.0, 1.0);
            let angle = (unit * TAU) as f32;
            *slot = if angle >= core::f32::consts::TAU {
                0.0
            } else {
                angle.max(0.0)
            };
        }
        Self { angles }
    }

    /// Reads a deterministic angle in `[0, 2π)` indexed by `(stroke_hash ^ stamp_idx) & 0xFF`
    /// (`Spec 02` §4.A) without panicking or allocating.
    #[must_use]
    pub fn get(&self, stroke_hash: usize, stamp_idx: usize) -> f32 {
        let idx = (stroke_hash ^ stamp_idx) & (RANDOM_ANGLE_POOL_LEN - 1);
        self.angles.get(idx).copied().unwrap_or(0.0)
    }

    /// Reads a deterministic angle in `[0, 2π)` indexed by `(stroke_seed + stamp_idx) & 0xFF`
    /// (`Spec 02` §4.C for `Watercolor` / `SoftBrush`) without panicking or allocating.
    #[must_use]
    pub fn get_wrapping_add(&self, stroke_seed: u64, stamp_idx: usize) -> f32 {
        let idx = (stroke_seed as usize).wrapping_add(stamp_idx) & (RANDOM_ANGLE_POOL_LEN - 1);
        self.angles.get(idx).copied().unwrap_or(0.0)
    }
}

impl Default for RandomAnglePool {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference_direct_three_round(seed: f64) -> f32 {
        let mut x = if seed < 0.0 || !seed.is_finite() {
            0.1
        } else {
            seed
        };
        for _ in 0..3 {
            x = (3877.0 * x + 29573.0) % 139_968.0;
        }
        ((2.0 * x) / 139_968.0 - 1.0) as f32
    }

    #[test]
    fn scatter_is_bounded_and_bit_exact_across_10000_seeds() {
        for i in 0..10_000u32 {
            let seed = f64::from(i) * 0.37;
            let a = deterministic_lcg_scatter(seed);
            let b = deterministic_lcg_scatter(seed);
            assert!(a.is_finite(), "scatter produced non-finite output");
            assert!((-1.0..=1.0).contains(&a), "out of bounds: {a}");
            assert_eq!(a.to_bits(), b.to_bits(), "must be bit-exact deterministic");
        }
    }

    #[test]
    fn large_finite_and_orthogonal_seeds_match_exact_spec_order() {
        for seed in [0.0, 0.1, 42.5, 1.0e12 + 0.25, 1.0e13, 1.0e100] {
            let actual = deterministic_lcg_scatter(seed);
            let expected = reference_direct_three_round(seed);
            assert_eq!(actual.to_bits(), expected.to_bits());
        }

        // Negative seed applies +17.31 to raw seed before per-axis normalization.
        let neg1_pair = deterministic_lcg_scatter_2d(-1.0);
        assert_eq!(
            neg1_pair[0].to_bits(),
            deterministic_lcg_scatter(0.1).to_bits()
        );
        assert_eq!(
            neg1_pair[1].to_bits(),
            deterministic_lcg_scatter(16.31).to_bits()
        );

        let neg42_pair = deterministic_lcg_scatter_2d(-42.0);
        assert_eq!(
            neg42_pair[0].to_bits(),
            deterministic_lcg_scatter(0.1).to_bits()
        );
        assert_eq!(
            neg42_pair[1].to_bits(),
            deterministic_lcg_scatter(0.1).to_bits()
        );
    }

    #[test]
    fn negative_non_finite_and_overflow_seeds_never_produce_nan() {
        let expected = deterministic_lcg_scatter(0.1);
        assert_eq!(
            deterministic_lcg_scatter(-0.001).to_bits(),
            expected.to_bits()
        );
        assert_eq!(
            deterministic_lcg_scatter(-999.0).to_bits(),
            expected.to_bits()
        );
        assert_eq!(
            deterministic_lcg_scatter(f64::NAN).to_bits(),
            expected.to_bits()
        );
        assert_eq!(
            deterministic_lcg_scatter(f64::INFINITY).to_bits(),
            expected.to_bits()
        );
        assert_eq!(
            deterministic_lcg_scatter(f64::NEG_INFINITY).to_bits(),
            expected.to_bits()
        );

        let huge = deterministic_lcg_scatter(f64::MAX);
        assert!(huge.is_finite() && (-1.0..=1.0).contains(&huge));

        let [hx, hy] = deterministic_lcg_scatter_2d(f64::MAX);
        assert!(hx.is_finite() && hy.is_finite());
    }

    #[test]
    fn random_angle_pool_is_deterministic_within_tau_and_all_unique() {
        let p1 = RandomAnglePool::new();
        let p2 = RandomAnglePool::default();
        assert_eq!(p1, p2);

        let mut bits = Vec::with_capacity(RANDOM_ANGLE_POOL_LEN);
        for i in 0..RANDOM_ANGLE_POOL_LEN {
            let angle = p1.get(0x5A5A, i);
            assert!(angle.is_finite());
            assert!(
                (0.0..core::f32::consts::TAU).contains(&angle),
                "angle out of [0, 2pi): {angle}"
            );
            bits.push(angle.to_bits());
        }
        bits.sort_unstable();
        bits.dedup();
        assert_eq!(
            bits.len(),
            RANDOM_ANGLE_POOL_LEN,
            "all 256 pool angles should be bit-distinct"
        );

        // Verify Spec §4.C `(stroke_seed + k) & 255` wrapping-add indexing and overflow safety.
        for k in 0..RANDOM_ANGLE_POOL_LEN {
            let expected_idx = (17_usize + k) & 255;
            assert_eq!(
                p1.get_wrapping_add(17, k).to_bits(),
                p1.get(0, expected_idx).to_bits()
            );
        }
        assert_eq!(
            p1.get_wrapping_add(u64::MAX, 1).to_bits(),
            p1.get(0, 0).to_bits()
        );
        assert!(p1.get_wrapping_add(u64::MAX, usize::MAX).is_finite());
    }

    #[test]
    fn det_ieee754_math_helpers_meet_1e12_accuracy_and_edge_cases() {
        // 1. det_hypot_f64
        for (x, y) in [
            (0.0, 0.0),
            (3.0, 4.0),
            (-12.5, 37.25),
            (1.0e-300, 1.0e-300),
            (1.0e200, 1.0e200),
            (1.0e308, 1.0e200),
        ] {
            let actual = det_hypot_f64(x, y);
            let expected = x.hypot(y);
            let rel = if expected == 0.0 {
                actual.abs()
            } else {
                (actual - expected).abs() / expected
            };
            assert!(
                rel < 1.0e-12,
                "det_hypot_f64({x}, {y}) = {actual} vs {expected} (rel={rel})"
            );
        }
        assert_eq!(det_hypot_f64(f64::INFINITY, f64::NAN).to_bits(), 0);
        assert_eq!(det_hypot_f64(f64::NAN, 1.0).to_bits(), 0);

        // 2. det_sin_f64 & det_cos_f64 across [-100, 100], large angles, and ±f64::MAX
        for i in -400..=400_i32 {
            let a = f64::from(i) * 0.25;
            let err_s = (det_sin_f64(a) - a.sin()).abs();
            let err_c = (det_cos_f64(a) - a.cos()).abs();
            assert!(err_s < 1.0e-12, "sin({a}) err={err_s}");
            assert!(err_c < 1.0e-12, "cos({a}) err={err_c}");
        }
        for extreme in [1.0e12, -1.0e12, f64::MAX, -f64::MAX] {
            let sv = det_sin_f64(extreme);
            let cv = det_cos_f64(extreme);
            assert!(sv.is_finite() && (-1.0..=1.0).contains(&sv));
            assert!(cv.is_finite() && (-1.0..=1.0).contains(&cv));
        }
        assert_eq!(det_sin_f64(f64::NAN).to_bits(), 0);
        assert_eq!(det_cos_f64(f64::INFINITY).to_bits(), 0);

        // 3. det_atan2_f64 across all quadrants + axes + non-finite safety
        let coords = [-10.0, -1.0, -0.25, -0.0, 0.0, 0.25, 1.0, 10.0];
        for &y in &coords {
            for &x in &coords {
                let actual = det_atan2_f64(y, x);
                let expected = y.atan2(x);
                let err = (actual - expected).abs();
                assert!(
                    err < 1.0e-12,
                    "atan2({y}, {x}) = {actual} vs {expected} (err={err})"
                );
            }
        }
        assert_eq!(det_atan2_f64(f64::INFINITY, 1.0).to_bits(), 0);
        assert_eq!(det_atan2_f64(1.0, f64::NEG_INFINITY).to_bits(), 0);
        assert_eq!(det_atan2_f64(f64::NAN, 1.0).to_bits(), 0);

        // 4. det_pow_unit_f64 & det_pow_pos_f64
        for i in 0..=200_u32 {
            let base = f64::from(i) / 200.0;
            for exp in [0.0, 0.5, 0.8, 1.0, 1.4, 2.5] {
                let actual = det_pow_unit_f64(base, exp);
                let expected = base.powf(exp);
                let err = (actual - expected).abs();
                assert!(
                    err < 1.0e-12,
                    "pow_unit({base}, {exp}) = {actual} vs {expected} (err={err})"
                );
            }
        }
        assert!((det_pow_unit_f64(1.0e-310, 0.8) - 1.0e-310_f64.powf(0.8)).abs() < 1.0e-12);
        for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let actual = det_pow_pos_f64(300.0, t);
            let expected = 300.0_f64.powf(t);
            let rel = (actual - expected).abs() / expected.max(1.0);
            assert!(rel < 1.0e-12, "det_pow_pos_f64(300, {t}) rel={rel}");
        }
        assert_eq!(det_pow_pos_f64(-1.0, 0.5).to_bits(), 0);
        assert_eq!(det_pow_pos_f64(f64::NAN, 0.5).to_bits(), 0);

        // 5. Golden bit-exact cross-platform IEEE-754 vectors (independent of host libm).
        assert_eq!(det_hypot_f64(3.0, 4.0).to_bits(), 0x4014_0000_0000_0000);
        assert_eq!(det_sin_f64(0.5).to_bits(), 0x3FDE_AEE8_744B_05F0);
        assert_eq!(det_cos_f64(0.5).to_bits(), 0x3FEC_1528_065B_7D50);
        assert_eq!(det_atan2_f64(1.0, 2.0).to_bits(), 0x3FDD_AC67_0561_BB50);
        assert_eq!(det_pow_unit_f64(0.5, 0.8).to_bits(), 0x3FE2_6111_86BA_E675);
        assert_eq!(det_pow_unit_f64(0.5, 1.4).to_bits(), 0x3FD8_4060_03B2_AE5D);
    }
}
