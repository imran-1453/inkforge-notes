//! Parametric stroke centerline curve fitting for `T-005`.
//!
//! Supports Centripetal Catmull-Rom (`alpha = 0.5`), tangent-derived cubic Bézier (`reach = 1/3`),
//! and direct linear segments (`Spec §4.A`). Radius values are carried linearly per span so width
//! never exhibits Runge/Catmull-Rom negative overshoot.

use ink_contracts::StrokePoint;
use kurbo::{CubicBez, Point};

pub use crate::geometry::quadrature::CenterlineSample;

use crate::geometry::quadrature::sample_by_arclen_bounded;
use crate::options::{CentreLineCurve, CentreLineOptions};
use crate::vec2::{clamp, Vec2};

/// Minimum segment distance clamp before raising to `alpha` (`Spec §4.A`).
const CATMULL_MIN_DIST: f64 = 1e-6;

/// Minimum chord length below which a span is treated as coincident/degenerate.
const COINCIDENT_CHORD_EPS: f64 = 1e-9;

/// Minimum safe denominator when solving Centripetal Catmull-Rom control handles.
const MIN_DENOM_EPS: f64 = 1e-18;

/// Default Catmull-Rom exponent (centripetal `alpha = 0.5`).
const DEFAULT_CATMULL_ALPHA: f64 = 0.5;

/// Default tangent cubic handle reach (`1/3`).
const DEFAULT_CUBIC_REACH: f64 = 1.0 / 3.0;

/// Parametric cubic Bézier span paired with non-negative start and end half-width radii.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct CenterlineSpan {
    /// Cubic Bézier curve spanning from `P_1` (`t = 0`) to `P_2` (`t = 1`).
    pub bezier: CubicBez,
    /// Start half-width radius in PDF points (`>= 0.0`).
    pub r0: f64,
    /// End half-width radius in PDF points (`>= 0.0`).
    pub r1: f64,
}

/// Converts a [`Vec2`] into a [`kurbo::Point`].
#[inline]
fn vec2_to_point(vec: Vec2) -> Point {
    Point::new(vec.x, vec.y)
}

/// Sanitizes a single coordinate, replacing non-finite values with `0.0`.
#[inline]
fn sanitize_coord(val: f64) -> f64 {
    if val.is_finite() {
        val
    } else {
        0.0
    }
}

/// Sanitizes a 2D point so both coordinates are guaranteed finite.
#[inline]
fn sanitize_vec2(vec: Vec2) -> Vec2 {
    Vec2::new(sanitize_coord(vec.x), sanitize_coord(vec.y))
}

/// Extracts finite position and non-negative half-width radius from a [`StrokePoint`].
#[inline]
fn extract_point_and_radius(pt: &StrokePoint) -> (Vec2, f64) {
    let pos = Vec2::new(
        sanitize_coord(f64::from(pt.x)),
        sanitize_coord(f64::from(pt.y)),
    );
    let radius = if pt.width.is_finite() {
        0.5 * f64::from(pt.width).max(0.0)
    } else {
        0.0
    };
    (pos, radius)
}

/// Builds a linear cubic Bézier from `p1` to `p2` with constant-speed `1/3` and `2/3` handles.
#[inline]
fn linear_cubic_span(p1: Vec2, p2: Vec2) -> CubicBez {
    let c1 = p1.lerp(p2, 1.0 / 3.0);
    let c2 = p1.lerp(p2, 2.0 / 3.0);
    CubicBez::new(
        vec2_to_point(p1),
        vec2_to_point(c1),
        vec2_to_point(c2),
        vec2_to_point(p2),
    )
}

/// Fits a Centripetal Catmull-Rom span between `p1` and `p2` as an exact [`kurbo::CubicBez`].
///
/// Implements `Spec §4.A`:
/// - `d_ij = max(||P_j - P_i||_2, 1e-6)^alpha` (default centripetal `alpha = 0.5`)
/// - `C_1 = (d_01^2 * P_2 - d_12^2 * P_0 + (2*d_01^2 + 3*d_01*d_12 + d_12^2) * P_1) / (3*d_01*(d_01 + d_12))`
/// - `C_2 = (d_23^2 * P_1 - d_12^2 * P_3 + (2*d_23^2 + 3*d_23*d_12 + d_12^2) * P_2) / (3*d_23*(d_23 + d_12))`
///
/// Safe on coincident and non-finite inputs: produces zero `NaN`s and never panics.
#[must_use]
pub fn catmull_rom_span(p0: Vec2, p1: Vec2, p2: Vec2, p3: Vec2, alpha: f64) -> CubicBez {
    let s0 = sanitize_vec2(p0);
    let s1 = sanitize_vec2(p1);
    let s2 = sanitize_vec2(p2);
    let s3 = sanitize_vec2(p3);

    if s1.distance_to(s2) <= COINCIDENT_CHORD_EPS {
        let pt1 = vec2_to_point(s1);
        let pt2 = vec2_to_point(s2);
        return CubicBez::new(pt1, pt1, pt2, pt2);
    }

    let eff_alpha = if alpha.is_finite() {
        clamp(alpha, 0.0, 1.0)
    } else {
        DEFAULT_CATMULL_ALPHA
    };

    let d01 = s0.distance_to(s1).max(CATMULL_MIN_DIST).powf(eff_alpha);
    let d12 = s1.distance_to(s2).max(CATMULL_MIN_DIST).powf(eff_alpha);
    let d23 = s2.distance_to(s3).max(CATMULL_MIN_DIST).powf(eff_alpha);

    let d01_sq = d01 * d01;
    let d12_sq = d12 * d12;
    let d23_sq = d23 * d23;

    let denom1 = 3.0 * d01 * (d01 + d12);
    let c1 = if denom1.is_finite() && denom1 > MIN_DENOM_EPS {
        let weight1 = 2.0 * d01_sq + 3.0 * d01 * d12 + d12_sq;
        let num = s2.scale(d01_sq) - s0.scale(d12_sq) + s1.scale(weight1);
        let candidate = num.scale(1.0 / denom1);
        if candidate.is_finite() {
            candidate
        } else {
            s1.lerp(s2, 1.0 / 3.0)
        }
    } else {
        s1.lerp(s2, 1.0 / 3.0)
    };

    let denom2 = 3.0 * d23 * (d23 + d12);
    let c2 = if denom2.is_finite() && denom2 > MIN_DENOM_EPS {
        let weight2 = 2.0 * d23_sq + 3.0 * d23 * d12 + d12_sq;
        let num = s1.scale(d23_sq) - s3.scale(d12_sq) + s2.scale(weight2);
        let candidate = num.scale(1.0 / denom2);
        if candidate.is_finite() {
            candidate
        } else {
            s1.lerp(s2, 2.0 / 3.0)
        }
    } else {
        s1.lerp(s2, 2.0 / 3.0)
    };

    CubicBez::new(
        vec2_to_point(s1),
        vec2_to_point(c1),
        vec2_to_point(c2),
        vec2_to_point(s2),
    )
}

/// Fits a tangent-derived cubic Bézier span between `p1` and `p2` (`Spec §4.A`).
///
/// Computes unit tangents `T_1 = norm(P_2 - P_0)`, `T_2 = norm(P_3 - P_1)`, chord length
/// `L = ||P_2 - P_1||_2`, and control handles `C_1 = P_1 + reach * L * T_1`,
/// `C_2 = P_2 - reach * L * T_2` (canonical `reach = 1/3`). Falls back to the chord direction
/// whenever a neighboring tangent degenerates.
#[must_use]
pub fn tangent_cubic_span(p0: Vec2, p1: Vec2, p2: Vec2, p3: Vec2, reach: f64) -> CubicBez {
    let s0 = sanitize_vec2(p0);
    let s1 = sanitize_vec2(p1);
    let s2 = sanitize_vec2(p2);
    let s3 = sanitize_vec2(p3);

    let chord = s2 - s1;
    let chord_len = chord.length();
    let Some(chord_dir) = chord.safe_normalize() else {
        let pt1 = vec2_to_point(s1);
        let pt2 = vec2_to_point(s2);
        return CubicBez::new(pt1, pt1, pt2, pt2);
    };

    let eff_reach = if reach.is_finite() {
        clamp(reach, 0.0, 1.0)
    } else {
        DEFAULT_CUBIC_REACH
    };
    let handle_len = eff_reach * chord_len;

    let tan1 = (s2 - s0).safe_normalize().unwrap_or(chord_dir);
    let tan2 = (s3 - s1).safe_normalize().unwrap_or(chord_dir);

    let c1 = s1 + tan1.scale(handle_len);
    let c2 = s2 - tan2.scale(handle_len);

    CubicBez::new(
        vec2_to_point(s1),
        vec2_to_point(c1),
        vec2_to_point(c2),
        vec2_to_point(s2),
    )
}

/// Converts a sequence of [`StrokePoint`]s into parametric [`CenterlineSpan`]s.
///
/// Clears `out_spans` before populating. Uses reflected ghost endpoints
/// `P_{-1} = 2 * P_0 - P_1` and `P_n = 2 * P_{n-1} - P_{n-2}`, and half-width radii
/// `r = 0.5 * f64::from(pt.width).max(0.0)`.
pub fn build_centerline_spans(
    points: &[StrokePoint],
    opts: &CentreLineOptions,
    out_spans: &mut Vec<CenterlineSpan>,
) {
    build_centerline_spans_bounded(points, opts, out_spans, usize::MAX);
}

/// Capacity-bounded variant of [`build_centerline_spans`] that writes at most `max_cap` spans.
///
/// Passing `max_cap <= out_spans.capacity()` guarantees zero heap reallocations on the hot path.
pub fn build_centerline_spans_bounded(
    points: &[StrokePoint],
    opts: &CentreLineOptions,
    out_spans: &mut Vec<CenterlineSpan>,
    max_cap: usize,
) {
    out_spans.clear();
    let len = points.len();
    if len < 2 || max_cap == 0 {
        return;
    }

    let span_count = (len - 1).min(max_cap);
    for idx in 0..span_count {
        let (Some(pt1), Some(pt2)) = (points.get(idx), points.get(idx + 1)) else {
            break;
        };
        let (p1, r0) = extract_point_and_radius(pt1);
        let (p2, r1) = extract_point_and_radius(pt2);

        let p0 = if idx == 0 {
            p1.scale(2.0) - p2
        } else if let Some(prev) = points.get(idx - 1) {
            extract_point_and_radius(prev).0
        } else {
            p1.scale(2.0) - p2
        };

        let p3 = if let Some(next) = points.get(idx + 2) {
            extract_point_and_radius(next).0
        } else {
            p2.scale(2.0) - p1
        };

        let bezier = match opts.curve {
            CentreLineCurve::CatmullRom => catmull_rom_span(p0, p1, p2, p3, opts.catmull_rom_alpha),
            CentreLineCurve::Cubic => tangent_cubic_span(p0, p1, p2, p3, opts.cubic_reach),
            CentreLineCurve::Lines => linear_cubic_span(p1, p2),
        };

        out_spans.push(CenterlineSpan { bezier, r0, r1 });
    }
}

/// Fits centerline spans from `points` and resamples them by arc length into `out_samples`.
///
/// Safe for `0` points (produces an empty `out_samples`) and `1` point (emits a single sample at
/// `arc_length = 0.0` so downstream tessellators can emit a tap dot).
pub fn sample_centerline(
    points: &[StrokePoint],
    opts: &CentreLineOptions,
    scratch_spans: &mut Vec<CenterlineSpan>,
    out_samples: &mut Vec<CenterlineSample>,
) {
    sample_centerline_bounded(
        points,
        opts,
        scratch_spans,
        out_samples,
        usize::MAX,
        usize::MAX,
    );
}

/// Capacity-bounded variant of [`sample_centerline`] that never grows `scratch_spans` beyond
/// `max_spans` or `out_samples` beyond `max_samples`.
///
/// Passing buffer capacities as `max_spans` and `max_samples` guarantees zero heap reallocations
/// on the hot path.
pub fn sample_centerline_bounded(
    points: &[StrokePoint],
    opts: &CentreLineOptions,
    scratch_spans: &mut Vec<CenterlineSpan>,
    out_samples: &mut Vec<CenterlineSample>,
    max_spans: usize,
    max_samples: usize,
) {
    scratch_spans.clear();
    out_samples.clear();

    if points.is_empty() || max_samples == 0 {
        return;
    }

    if points.len() == 1 {
        if let Some(first) = points.first() {
            let (pos, radius) = extract_point_and_radius(first);
            out_samples.push(CenterlineSample {
                pos,
                tangent: Vec2::new(1.0, 0.0),
                radius,
                arc_length: 0.0,
            });
        }
        return;
    }

    build_centerline_spans_bounded(points, opts, scratch_spans, max_spans);

    let mut cumulative_arc = 0.0_f64;
    for span in scratch_spans.iter() {
        if out_samples.len() >= max_samples {
            break;
        }
        cumulative_arc = sample_by_arclen_bounded(
            span.bezier,
            span.r0,
            span.r1,
            cumulative_arc,
            opts.max_segment_pt,
            opts.flatness_tol_pt,
            out_samples,
            max_samples,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::quadrature::cubic_eval;

    fn make_stroke_point(x: f32, y: f32, width: f32) -> StrokePoint {
        StrokePoint {
            x,
            y,
            width,
            force: 0.5,
            tilt_packed: 0,
            dt_micros: 4166,
        }
    }

    fn segments_strictly_intersect(a0: Vec2, a1: Vec2, b0: Vec2, b1: Vec2) -> bool {
        let ab = a1 - a0;
        let cd = b1 - b0;
        let denom = ab.cross(cd);
        if denom.abs() <= 1e-12 {
            return false;
        }
        let diff = b0 - a0;
        let t = diff.cross(cd) / denom;
        let u = diff.cross(ab) / denom;
        t > 1e-9 && t < 1.0 - 1e-9 && u > 1e-9 && u < 1.0 - 1e-9
    }

    #[test]
    fn catmull_rom_centripetal_no_cusp() {
        // Spec §5 test 1: short-long-short [(0,0), (1,0), (1,100), (2,100)] with alpha = 0.5.
        let p0 = Vec2::new(0.0, 0.0);
        let p1 = Vec2::new(1.0, 0.0);
        let p2 = Vec2::new(1.0, 100.0);
        let p3 = Vec2::new(2.0, 100.0);

        let span = catmull_rom_span(p0, p1, p2, p3, 0.5);
        let steps = 200;
        let mut pts = Vec::with_capacity(steps + 1);
        let mut prev_y = -1.0_f64;

        for step in 0..=steps {
            let t = (step as f64) / (steps as f64);
            let pt = cubic_eval(span, t);
            assert!(pt.is_finite());
            assert!(
                pt.x >= 0.0 - 1e-6 && pt.x <= 2.0 + 1e-6,
                "x out of bounding box: {}",
                pt.x
            );
            assert!(
                pt.y >= 0.0 - 1e-6 && pt.y <= 100.0 + 1e-6,
                "y out of bounding box: {}",
                pt.y
            );
            // Strictly monotonic in y guarantees zero cusp and zero loop on the long span.
            assert!(pt.y >= prev_y - 1e-9);
            prev_y = pt.y;
            pts.push(pt);
        }

        // Verify no self-intersections between non-adjacent sampled segments.
        for i in 0..pts.len().saturating_sub(1) {
            for j in (i + 2)..pts.len().saturating_sub(1) {
                assert!(
                    !segments_strictly_intersect(pts[i], pts[i + 1], pts[j], pts[j + 1]),
                    "self-intersection detected between segments {i} and {j}"
                );
            }
        }
    }

    #[test]
    fn tangent_cubic_and_lines_spans() {
        let pts = [
            make_stroke_point(0.0, 0.0, 2.0),
            make_stroke_point(10.0, 0.0, 4.0),
            make_stroke_point(20.0, 10.0, 6.0),
        ];

        // Tangent Cubic with reach = 1/3.
        let cubic_opts = CentreLineOptions {
            curve: CentreLineCurve::Cubic,
            cubic_reach: 1.0 / 3.0,
            ..CentreLineOptions::default()
        };
        let mut spans = Vec::new();
        build_centerline_spans(&pts, &cubic_opts, &mut spans);
        assert_eq!(spans.len(), 2);
        assert!((spans[0].r0 - 1.0).abs() < 1e-12);
        assert!((spans[0].r1 - 2.0).abs() < 1e-12);
        assert!((spans[1].r0 - 2.0).abs() < 1e-12);
        assert!((spans[1].r1 - 3.0).abs() < 1e-12);

        // First span p0 = ghost (-10, 0), p1 = (0, 0), p2 = (10, 0), p3 = (20, 10).
        // T1 = (1, 0), L = 10 -> C1 = (10/3, 0).
        assert!((spans[0].bezier.p1.x - (10.0 / 3.0)).abs() < 1e-9);
        assert!(spans[0].bezier.p1.y.abs() < 1e-9);

        // Lines mode places control handles strictly on the chord at 1/3 and 2/3.
        let line_opts = CentreLineOptions {
            curve: CentreLineCurve::Lines,
            ..CentreLineOptions::default()
        };
        build_centerline_spans(&pts, &line_opts, &mut spans);
        assert_eq!(spans.len(), 2);
        assert!((spans[1].bezier.p0.x - 10.0).abs() < 1e-12);
        assert!((spans[1].bezier.p3.x - 20.0).abs() < 1e-12);
        assert!((spans[1].bezier.p1.x - (10.0 + 10.0 / 3.0)).abs() < 1e-9);
        assert!((spans[1].bezier.p1.y - (10.0 / 3.0)).abs() < 1e-9);
        assert!((spans[1].bezier.p2.x - (10.0 + 20.0 / 3.0)).abs() < 1e-9);
        assert!((spans[1].bezier.p2.y - (20.0 / 3.0)).abs() < 1e-9);
    }

    #[test]
    fn coincident_points_no_nan() {
        let same = Vec2::new(42.0, -7.5);
        let cr = catmull_rom_span(same, same, same, same, 0.5);
        assert!(
            cr.p0.x.is_finite()
                && cr.p1.x.is_finite()
                && cr.p2.x.is_finite()
                && cr.p3.x.is_finite()
        );

        let tc = tangent_cubic_span(same, same, same, same, 1.0 / 3.0);
        assert!(
            tc.p0.x.is_finite()
                && tc.p1.x.is_finite()
                && tc.p2.x.is_finite()
                && tc.p3.x.is_finite()
        );

        // 0 points, 1 point, coincident points, negative width, and NaN inputs all stay finite.
        let opts = CentreLineOptions::default();
        let mut spans = Vec::with_capacity(16);
        let mut samples = Vec::with_capacity(64);

        sample_centerline(&[], &opts, &mut spans, &mut samples);
        assert_eq!(samples.len(), 0);

        let single = [make_stroke_point(5.0, 6.0, 4.0)];
        sample_centerline(&single, &opts, &mut spans, &mut samples);
        assert_eq!(samples.len(), 1);
        assert_eq!(samples[0].pos, Vec2::new(5.0, 6.0));
        assert!((samples[0].radius - 2.0).abs() < 1e-12);
        assert!((samples[0].tangent.length() - 1.0).abs() < 1e-9);

        let degenerate = [
            make_stroke_point(10.0, 10.0, -5.0),
            make_stroke_point(10.0, 10.0, f32::NAN),
            make_stroke_point(10.0, 10.0, 3.0),
            make_stroke_point(f32::NAN, f32::INFINITY, 2.0),
        ];
        sample_centerline(&degenerate, &opts, &mut spans, &mut samples);
        assert_ne!(samples.len(), 0);
        for sample in &samples {
            assert!(sample.pos.is_finite());
            assert!(sample.tangent.is_finite());
            assert!((sample.tangent.length() - 1.0).abs() < 1e-9);
            assert!(sample.radius.is_finite() && sample.radius >= 0.0);
            assert!(sample.arc_length.is_finite() && sample.arc_length >= 0.0);
        }
    }

    #[test]
    fn sample_centerline_bounded_respects_capacities_without_realloc() {
        let pts = [
            make_stroke_point(0.0, 0.0, 2.0),
            make_stroke_point(20.0, 0.0, 6.0),
            make_stroke_point(40.0, 20.0, 1.0),
            make_stroke_point(60.0, 20.0, 8.0),
        ];
        let opts = CentreLineOptions::default();

        let mut spans = Vec::with_capacity(2);
        let mut samples = Vec::with_capacity(16);
        let span_cap = spans.capacity();
        let sample_cap = samples.capacity();

        sample_centerline_bounded(&pts, &opts, &mut spans, &mut samples, span_cap, sample_cap);
        assert!(spans.len() <= span_cap);
        assert_eq!(spans.capacity(), span_cap);
        assert!(samples.len() <= sample_cap);
        assert_eq!(samples.capacity(), sample_cap);
    }
}
