//! Numerically safe 2D vector and scalar math primitives for the `ink-math` hot path.
//!
//! All operations avoid `0.0 / 0.0` singularities, overflowing norms, and panicking clamps.

use core::ops::{Add, Sub};

use crate::InkError;

/// Minimum Euclidean norm below which [`safe_normalize`] returns [`None`].
pub const NORMALIZE_EPSILON: f64 = 1e-9;

/// Two-dimensional double-precision vector used throughout signal smoothing and ribbon geometry.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Vec2 {
    /// Horizontal coordinate.
    pub x: f64,
    /// Vertical coordinate.
    pub y: f64,
}

impl Vec2 {
    /// Constructs a new vector from `(x, y)` without validation.
    #[must_use]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    /// Constructs a vector only if both `x` and `y` are finite (`!is_nan()` and `!is_infinite()`).
    pub fn try_new(x: f64, y: f64) -> Result<Self, InkError> {
        if x.is_finite() && y.is_finite() {
            Ok(Self { x, y })
        } else {
            Err(InkError::InvalidInput)
        }
    }

    /// Widens single-precision coordinates `(x, y)` to double precision.
    #[must_use]
    pub fn from_f32(x: f32, y: f32) -> Self {
        Self {
            x: f64::from(x),
            y: f64::from(y),
        }
    }

    /// Narrow-converts the vector to a `[f32; 2]` GPU-ready pair.
    #[must_use]
    pub fn to_f32_array(self) -> [f32; 2] {
        [self.x as f32, self.y as f32]
    }

    /// Returns the vector components as `[f64; 2]`.
    #[must_use]
    pub const fn to_f64_array(self) -> [f64; 2] {
        [self.x, self.y]
    }

    /// Returns `true` if both `x` and `y` are finite.
    #[must_use]
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }

    /// Component-wise vector addition (`self + rhs`).
    #[must_use]
    #[allow(clippy::should_implement_trait)]
    pub fn add(self, rhs: Self) -> Self {
        Self {
            x: self.x + rhs.x,
            y: self.y + rhs.y,
        }
    }

    /// Component-wise vector subtraction (`self - rhs`).
    #[must_use]
    #[allow(clippy::should_implement_trait)]
    pub fn sub(self, rhs: Self) -> Self {
        Self {
            x: self.x - rhs.x,
            y: self.y - rhs.y,
        }
    }

    /// Scales both components by scalar `s`.
    #[must_use]
    pub fn scale(self, s: f64) -> Self {
        Self {
            x: self.x * s,
            y: self.y * s,
        }
    }

    /// Returns the 2D dot product `self.x * rhs.x + self.y * rhs.y`.
    #[must_use]
    pub fn dot(self, rhs: Self) -> f64 {
        self.x.mul_add(rhs.x, self.y * rhs.y)
    }

    /// Returns the 2D scalar cross product (signed parallelogram area) `self.x * rhs.y - self.y * rhs.x`.
    #[must_use]
    pub fn cross(self, rhs: Self) -> f64 {
        self.x.mul_add(rhs.y, -(self.y * rhs.x))
    }

    /// Returns the squared Euclidean norm `x^2 + y^2`.
    #[must_use]
    pub fn length_sq(self) -> f64 {
        self.x.mul_add(self.x, self.y * self.y)
    }

    /// Returns the overflow-safe Euclidean norm `hypot(x, y)`.
    #[must_use]
    pub fn length(self) -> f64 {
        hypot(self.x, self.y)
    }

    /// Returns the overflow-safe Euclidean distance to `other`.
    #[must_use]
    pub fn distance_to(self, other: Self) -> f64 {
        hypot(other.x - self.x, other.y - self.y)
    }

    /// Returns a unit vector in the direction of `self`, or `None` if `self` is non-finite or
    /// its norm is below [`NORMALIZE_EPSILON`] (`1e-9`).
    #[must_use]
    pub fn safe_normalize(self) -> Option<Self> {
        if !self.is_finite() {
            return None;
        }
        let len = self.length();
        if !len.is_finite() || len < NORMALIZE_EPSILON {
            return None;
        }
        let normalized = Self {
            x: self.x / len,
            y: self.y / len,
        };
        if normalized.is_finite() {
            Some(normalized)
        } else {
            None
        }
    }

    /// Returns the 90-degree counter-clockwise perpendicular vector `(-y, x)`.
    #[must_use]
    pub fn perp(self) -> Self {
        Self {
            x: -self.y,
            y: self.x,
        }
    }

    /// Linearly interpolates between `self` (`t = 0.0`) and `other` (`t = 1.0`).
    #[must_use]
    pub fn lerp(self, other: Self, t: f64) -> Self {
        Self {
            x: (other.x - self.x).mul_add(t, self.x),
            y: (other.y - self.y).mul_add(t, self.y),
        }
    }
}

impl Add for Vec2 {
    type Output = Self;

    fn add(self, rhs: Self) -> Self::Output {
        Self::add(self, rhs)
    }
}

impl Sub for Vec2 {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self::Output {
        Self::sub(self, rhs)
    }
}

/// Computes `sqrt(x^2 + y^2)` without intermediate overflow or underflow.
#[must_use]
pub fn hypot(x: f64, y: f64) -> f64 {
    x.hypot(y)
}

/// Panic-free scalar clamp to `[min, max]`.
///
/// Unlike `f64::clamp`, this function never panics when `min > max` (bounds are swapped) or when
/// any argument is `NaN` (returns `f64::NAN`).
#[must_use]
pub fn clamp(val: f64, min: f64, max: f64) -> f64 {
    if val.is_nan() || min.is_nan() || max.is_nan() {
        return f64::NAN;
    }
    let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
    if val < lo {
        lo
    } else if val > hi {
        hi
    } else {
        val
    }
}

/// Returns a unit vector in the direction of `v`, or `None` if `v` is non-finite or
/// `||v||_2 < 1e-9`.
#[must_use]
pub fn safe_normalize(v: Vec2) -> Option<Vec2> {
    v.safe_normalize()
}

/// Cubic Hermite smoothstep `u^2 * (3 - 2u)` with `u = clamp(t, 0.0, 1.0)`.
#[must_use]
pub fn smoothstep(t: f64) -> f64 {
    let u = clamp(t, 0.0, 1.0);
    u * u * (-2.0_f64).mul_add(u, 3.0)
}

/// Validates that a single-precision floating-point value is finite.
pub fn validate_finite_f32(v: f32) -> Result<f32, InkError> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(InkError::InvalidInput)
    }
}

/// Validates that a double-precision floating-point value is finite.
pub fn validate_finite_f64(v: f64) -> Result<f64, InkError> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(InkError::InvalidInput)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vec2_safe_normalize_handles_degenerate_and_non_finite() {
        assert_eq!(safe_normalize(Vec2::new(0.0, 0.0)), None);
        assert_eq!(safe_normalize(Vec2::new(1e-10, -1e-10)), None);
        assert_eq!(safe_normalize(Vec2::new(f64::NAN, 1.0)), None);
        assert_eq!(safe_normalize(Vec2::new(1.0, f64::NAN)), None);
        assert_eq!(safe_normalize(Vec2::new(f64::INFINITY, 0.0)), None);
        assert_eq!(safe_normalize(Vec2::new(0.0, f64::NEG_INFINITY)), None);

        let unit = safe_normalize(Vec2::new(3.0, 4.0));
        assert!(unit.is_some());
        if let Some(u) = unit {
            assert!((u.x - 0.6).abs() < 1e-12);
            assert!((u.y - 0.8).abs() < 1e-12);
            assert!((u.length() - 1.0).abs() < 1e-12);
        }

        // Large magnitude must not overflow during normalization.
        let large = safe_normalize(Vec2::new(3e200, 4e200));
        assert!(large.is_some());
        if let Some(u) = large {
            assert!((u.x - 0.6).abs() < 1e-12);
            assert!((u.y - 0.8).abs() < 1e-12);
        }
    }

    #[test]
    fn vec2_basic_algebra_and_conversions() {
        let a = Vec2::from_f32(1.5, -2.5);
        let b = Vec2::new(4.0, 6.0);
        assert!(a.is_finite());
        assert_eq!(Vec2::try_new(1.0, 2.0), Ok(Vec2::new(1.0, 2.0)));
        assert_eq!(Vec2::try_new(f64::NAN, 2.0), Err(InkError::InvalidInput));
        assert_eq!(
            Vec2::try_new(1.0, f64::INFINITY),
            Err(InkError::InvalidInput)
        );

        let sum = a.add(b);
        assert!((sum.x - 5.5).abs() < 1e-12);
        assert!((sum.y - 3.5).abs() < 1e-12);
        assert_eq!(a + b, sum);

        let diff = b.sub(a);
        assert!((diff.x - 2.5).abs() < 1e-12);
        assert!((diff.y - 8.5).abs() < 1e-12);
        assert_eq!(b - a, diff);

        let scaled = b.scale(0.5);
        assert!((scaled.x - 2.0).abs() < 1e-12);
        assert!((scaled.y - 3.0).abs() < 1e-12);

        assert!((Vec2::new(2.0, 3.0).dot(Vec2::new(4.0, -5.0)) - (-7.0)).abs() < 1e-12);
        assert!((Vec2::new(2.0, 3.0).cross(Vec2::new(4.0, 5.0)) - (-2.0)).abs() < 1e-12);
        assert!((Vec2::new(3.0, 4.0).length_sq() - 25.0).abs() < 1e-12);
        assert!((Vec2::new(3.0, 4.0).length() - 5.0).abs() < 1e-12);
        assert!((Vec2::new(1.0, 2.0).distance_to(Vec2::new(4.0, 6.0)) - 5.0).abs() < 1e-12);

        let p = Vec2::new(3.0, 4.0).perp();
        assert!((p.x - (-4.0)).abs() < 1e-12);
        assert!((p.y - 3.0).abs() < 1e-12);
        assert!(Vec2::new(3.0, 4.0).dot(p).abs() < 1e-12);

        let mid = Vec2::new(0.0, 10.0).lerp(Vec2::new(10.0, 20.0), 0.25);
        assert!((mid.x - 2.5).abs() < 1e-12);
        assert!((mid.y - 12.5).abs() < 1e-12);

        assert_eq!(Vec2::new(1.25, -3.5).to_f64_array(), [1.25, -3.5]);
        assert_eq!(Vec2::new(1.25, -3.5).to_f32_array(), [1.25_f32, -3.5_f32]);
    }

    #[test]
    fn scalar_hypot_clamp_smoothstep_and_validators() {
        assert!((hypot(3.0, 4.0) - 5.0).abs() < 1e-12);
        assert!(hypot(1e200, 1e200).is_finite());

        assert!((clamp(5.0, 0.0, 10.0) - 5.0).abs() < 1e-12);
        assert!((clamp(-3.0, 0.0, 10.0) - 0.0).abs() < 1e-12);
        assert!((clamp(15.0, 0.0, 10.0) - 10.0).abs() < 1e-12);
        // Reversed bounds do not panic.
        assert!((clamp(5.0, 10.0, 0.0) - 5.0).abs() < 1e-12);
        assert!((clamp(-1.0, 10.0, 0.0) - 0.0).abs() < 1e-12);
        assert!(clamp(f64::NAN, 0.0, 1.0).is_nan());
        assert!(clamp(0.5, f64::NAN, 1.0).is_nan());

        assert!((smoothstep(-1.0) - 0.0).abs() < 1e-12);
        assert!((smoothstep(0.0) - 0.0).abs() < 1e-12);
        assert!((smoothstep(0.25) - 0.15625).abs() < 1e-12);
        assert!((smoothstep(0.5) - 0.5).abs() < 1e-12);
        assert!((smoothstep(0.75) - 0.84375).abs() < 1e-12);
        assert!((smoothstep(1.0) - 1.0).abs() < 1e-12);
        assert!((smoothstep(2.0) - 1.0).abs() < 1e-12);
        assert!(smoothstep(f64::NAN).is_nan());

        assert_eq!(validate_finite_f32(1.0_f32), Ok(1.0_f32));
        assert_eq!(validate_finite_f32(f32::NAN), Err(InkError::InvalidInput));
        assert_eq!(
            validate_finite_f32(f32::INFINITY),
            Err(InkError::InvalidInput)
        );
        assert_eq!(validate_finite_f64(-42.5_f64), Ok(-42.5_f64));
        assert_eq!(validate_finite_f64(f64::NAN), Err(InkError::InvalidInput));
        assert_eq!(
            validate_finite_f64(f64::NEG_INFINITY),
            Err(InkError::InvalidInput)
        );
    }
}
