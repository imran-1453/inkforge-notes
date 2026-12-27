//! Parametric pattern brushes (`TechnicalUnderline`, `DashedPen`, `DottedPen`, and pattern modes
//! for `Ballpoint` / `Highlighter`) (`T-007`).
//!
//! Implements Spec §4.D (`docs/specs/02_brushes_geometry_and_sandbox.md`):
//! - `apply_horizontal_lock` (`HORIZONTAL_LOCK`, `BrushConfigC::flags` bit 11)
//! - `Single`, `Dotted`, `Dashed`, `Wave`, `ZigZag`, and `Double` parametric underline/pen styles
//!   using corner-invariant arc-length phase accumulation, fixed-capacity zero-reallocation
//!   buffers, streaming chunked wave tessellation, pure IEEE-754 deterministic math for all
//!   own pattern formulas, and explicit [`BrushRenderError::BufferTooSmall`] reporting on overflow.

use core::f64::consts::{FRAC_PI_2, PI, TAU};

use ink_contracts::{InkRibbonVertex, StrokePoint};
use ink_math::options::{CapStyle, CentreLineCurve, CentreLineOptions, OutlineOptions};
use ink_math::RibbonVertexFrame;

use crate::descriptor::{
    BrushCapabilities, BrushDescriptor, BrushKind, BrushRenderError, BrushRenderOutput,
    HighlighterBlendMode, PredictedStrokeContinuation, UnderlinePattern,
};
use crate::ribbon_brushes::{
    apply_straight_line_snap_bounded, collect_with_anchor_bounded, modulate_premul_rgba8,
    push_bounded, sanitize_base_width, sanitize_points_constant_width_bounded, sanitize_prior_arc,
    sanitize_unit, tap_dot, RibbonBrushScratch, VERTEX_FLAG_HIGHLIGHTER,
};
use crate::scatter::{det_cos_f64, det_hypot_f64, det_sin_f64};

/// Minimum segment length below which two consecutive points are treated as coincident.
const SEG_EPS: f64 = 1e-9;

/// Minimum total arc length required before treating a stroke as a curve rather than a tap dot.
const MIN_CURVE_LEN: f64 = 1e-4;

/// Maximum points streamed per overlapping chunk in `Wave`/`ZigZag` mode so fine high-density
/// waves stay well within `RibbonTessellator`'s internal span/sample budgets.
const WAVE_CHUNK_POINTS: usize = 512;

/// Minimum polygon segments per circular dot disc.
const DOT_SEGMENTS_MIN: u32 = 12;

/// Fewest segments per dot of a stroke with too many dots for round ones. Its flat sides cut 13 %
/// of the radius off the circle at most.
const DOT_SEGMENTS_CROWDED: u32 = 6;

/// Maximum polygon segments per circular dot disc.
const DOT_SEGMENTS_MAX: u32 = 32;

/// Locks every finite stroke point's `y` coordinate to the first fully finite point's `y0`
/// (`HORIZONTAL_LOCK`, `BrushConfigC::flags` bit 11) into caller-owned pre-allocated `out`
/// with zero heap reallocation.
///
/// Drops any point where `x` or `y` is non-finite so live and baked paths agree bit-for-bit.
/// Returns [`BrushRenderError::BufferTooSmall`] if `out.capacity()` cannot hold all output points.
pub fn apply_horizontal_lock(
    points: &[StrokePoint],
    out: &mut Vec<StrokePoint>,
) -> Result<(), BrushRenderError> {
    let limit = out.capacity();
    apply_horizontal_lock_bounded(points, limit, out)
}

/// Bounded zero-allocation horizontal lock writing into a pre-allocated buffer `out`.
pub(crate) fn apply_horizontal_lock_bounded(
    points: &[StrokePoint],
    limit: usize,
    out: &mut Vec<StrokePoint>,
) -> Result<(), BrushRenderError> {
    out.clear();
    let Some(y0) = points
        .iter()
        .find_map(|p| (p.x.is_finite() && p.y.is_finite()).then_some(p.y))
    else {
        return Ok(());
    };

    for pt in points {
        if !pt.x.is_finite() || !pt.y.is_finite() {
            continue;
        }
        let width = if pt.width.is_finite() && pt.width >= 0.0 {
            pt.width
        } else {
            0.0
        };
        let locked = StrokePoint {
            x: pt.x,
            y: y0,
            width,
            force: sanitize_unit(pt.force, 0.5),
            tilt_packed: pt.tilt_packed,
            dt_micros: pt.dt_micros,
        };
        push_bounded(out, limit, locked)?;
    }
    Ok(())
}

/// Renders parametric pattern brushes (`TechnicalUnderline`, `DashedPen`, `DottedPen`, and
/// `Dotted` / `Dashed` modes of `Ballpoint` / `Highlighter`) into compact 24-byte
/// [`InkRibbonVertex`] triangles inside `scratch`.
///
/// Never reallocates `scratch` buffers and never silently truncates geometry; returns
/// [`BrushRenderError::BufferTooSmall`] if any scratch capacity is exceeded.
pub fn render_pattern_brush<'a>(
    desc: &BrushDescriptor,
    points: &[StrokePoint],
    scratch: &'a mut RibbonBrushScratch,
) -> Result<BrushRenderOutput<'a>, BrushRenderError> {
    if let Some(dot) = tap_dot(desc, points) {
        return render_pattern_brush_impl(desc, &[dot], scratch, true, None);
    }
    render_pattern_brush_impl(desc, points, scratch, false, None)
}

/// Renders persisted/pre-baked parametric pattern strokes without re-applying `horizontal_lock`
/// or `straight_line_snap` to already-projected coordinates.
///
/// Guarantees bit-exact replay parity with live strokes baked via
/// [`crate::ribbon_brushes::bake_ribbon_widths`].
pub fn render_pattern_brush_baked<'a>(
    desc: &BrushDescriptor,
    points: &[StrokePoint],
    scratch: &'a mut RibbonBrushScratch,
) -> Result<BrushRenderOutput<'a>, BrushRenderError> {
    render_pattern_brush_impl(desc, points, scratch, true, None)
}

/// Renders a temporary predicted tail for parametric pattern brushes continuing phase seamlessly
/// from `continuation.prior_arc_length_pt` and `continuation.anchor_point`.
pub fn render_pattern_brush_predicted<'a>(
    desc: &BrushDescriptor,
    points: &[StrokePoint],
    continuation: PredictedStrokeContinuation,
    scratch: &'a mut RibbonBrushScratch,
) -> Result<BrushRenderOutput<'a>, BrushRenderError> {
    render_pattern_brush_impl(desc, points, scratch, false, Some(continuation))
}

fn render_pattern_brush_impl<'a>(
    desc: &BrushDescriptor,
    points: &[StrokePoint],
    scratch: &'a mut RibbonBrushScratch,
    prebaked: bool,
    continuation: Option<PredictedStrokeContinuation>,
) -> Result<BrushRenderOutput<'a>, BrushRenderError> {
    scratch.clear();

    let is_highlighter = desc.kind == BrushKind::Highlighter;
    let no_buildup = is_highlighter || desc.capabilities.contains(BrushCapabilities::NO_BUILDUP);
    let blend = if is_highlighter {
        desc.highlighter_blend
    } else {
        HighlighterBlendMode::Normal
    };

    if points.is_empty() {
        return Ok(BrushRenderOutput::Ribbon {
            vertices: &scratch.vertices,
            frames: &scratch.frames,
            indices: &scratch.indices,
            no_buildup,
            blend,
        });
    }

    let base_w = sanitize_base_width(desc.base_width_pt, 2.5);
    let rgba_packed = modulate_premul_rgba8(desc.color_rgba8, desc.opacity);
    let vertex_flags = if is_highlighter {
        VERTEX_FLAG_HIGHLIGHTER
    } else {
        0
    };
    let prior_s = continuation.map_or(0.0, |c| sanitize_prior_arc(c.prior_arc_length_pt));
    let anchor = continuation.and_then(|c| c.anchor_point);

    prepare_base_polyline(desc, points, base_w, prebaked, anchor, scratch)?;
    if scratch.points_buf.is_empty() {
        return Ok(BrushRenderOutput::Ribbon {
            vertices: &scratch.vertices,
            frames: &scratch.frames,
            indices: &scratch.indices,
            no_buildup,
            blend,
        });
    }

    let pattern = resolve_pattern(desc);
    let amp = f64::from(sanitize_unit(desc.pattern_amplitude, 0.5));
    let spacing = f64::from(sanitize_unit(desc.pattern_spacing, 0.5));
    let cap_style = if is_highlighter {
        CapStyle::Flat
    } else {
        CapStyle::Round
    };

    dispatch_pattern(
        desc,
        pattern,
        f64::from(base_w),
        amp,
        spacing,
        prior_s,
        rgba_packed,
        vertex_flags,
        cap_style,
        scratch,
    )?;

    Ok(BrushRenderOutput::Ribbon {
        vertices: &scratch.vertices,
        frames: &scratch.frames,
        indices: &scratch.indices,
        no_buildup,
        blend,
    })
}

#[allow(clippy::too_many_arguments)]
fn dispatch_pattern(
    desc: &BrushDescriptor,
    pattern: UnderlinePattern,
    base_w: f64,
    amp: f64,
    spacing: f64,
    prior_s: f64,
    rgba_packed: u32,
    vertex_flags: u32,
    cap_style: CapStyle,
    scratch: &mut RibbonBrushScratch,
) -> Result<(), BrushRenderError> {
    match pattern {
        UnderlinePattern::Single => {
            render_single(desc, prior_s, rgba_packed, vertex_flags, cap_style, scratch)
        }
        UnderlinePattern::Dotted => {
            render_dotted(base_w, spacing, prior_s, rgba_packed, vertex_flags, scratch)
        }
        UnderlinePattern::Dashed => render_dashed(
            base_w,
            amp,
            spacing,
            prior_s,
            rgba_packed,
            vertex_flags,
            cap_style,
            scratch,
        ),
        UnderlinePattern::Wave => render_periodic_wave(
            base_w,
            amp,
            spacing,
            prior_s,
            false,
            rgba_packed,
            vertex_flags,
            cap_style,
            scratch,
        ),
        UnderlinePattern::ZigZag => render_periodic_wave(
            base_w,
            amp,
            spacing,
            prior_s,
            true,
            rgba_packed,
            vertex_flags,
            cap_style,
            scratch,
        ),
        UnderlinePattern::Double => {
            render_double(base_w, amp, prior_s, rgba_packed, vertex_flags, scratch)
        }
    }
}

#[inline]
fn resolve_pattern(desc: &BrushDescriptor) -> UnderlinePattern {
    match desc.kind {
        BrushKind::DashedPen => UnderlinePattern::Dashed,
        BrushKind::DottedPen => UnderlinePattern::Dotted,
        _ => desc.underline_pattern,
    }
}

fn prepare_base_polyline(
    desc: &BrushDescriptor,
    points: &[StrokePoint],
    base_w: f32,
    prebaked: bool,
    anchor: Option<StrokePoint>,
    scratch: &mut RibbonBrushScratch,
) -> Result<(), BrushRenderError> {
    if anchor.is_some() {
        collect_with_anchor_bounded(points, anchor, scratch.max_points, &mut scratch.seg_buf)?;
        if !prebaked && desc.kind == BrushKind::TechnicalUnderline && desc.horizontal_lock {
            apply_horizontal_lock_bounded(
                &scratch.seg_buf,
                scratch.max_points,
                &mut scratch.aux_buf,
            )?;
            sanitize_points_constant_width_bounded(
                &scratch.aux_buf,
                base_w,
                scratch.max_points,
                &mut scratch.points_buf,
            )
        } else if !prebaked
            && desc.straight_line_snap
            && matches!(
                desc.kind,
                BrushKind::Highlighter
                    | BrushKind::Ballpoint
                    | BrushKind::TechnicalUnderline
                    | BrushKind::DashedPen
                    | BrushKind::DottedPen
            )
        {
            apply_straight_line_snap_bounded(
                &scratch.seg_buf,
                scratch.max_points,
                &mut scratch.aux_buf,
            )?;
            sanitize_points_constant_width_bounded(
                &scratch.aux_buf,
                base_w,
                scratch.max_points,
                &mut scratch.points_buf,
            )
        } else {
            sanitize_points_constant_width_bounded(
                &scratch.seg_buf,
                base_w,
                scratch.max_points,
                &mut scratch.points_buf,
            )
        }
    } else if !prebaked && desc.kind == BrushKind::TechnicalUnderline && desc.horizontal_lock {
        apply_horizontal_lock_bounded(points, scratch.max_points, &mut scratch.aux_buf)?;
        sanitize_points_constant_width_bounded(
            &scratch.aux_buf,
            base_w,
            scratch.max_points,
            &mut scratch.points_buf,
        )
    } else if !prebaked
        && desc.straight_line_snap
        && matches!(
            desc.kind,
            BrushKind::Highlighter
                | BrushKind::Ballpoint
                | BrushKind::TechnicalUnderline
                | BrushKind::DashedPen
                | BrushKind::DottedPen
        )
    {
        apply_straight_line_snap_bounded(points, scratch.max_points, &mut scratch.aux_buf)?;
        sanitize_points_constant_width_bounded(
            &scratch.aux_buf,
            base_w,
            scratch.max_points,
            &mut scratch.points_buf,
        )
    } else {
        sanitize_points_constant_width_bounded(
            points,
            base_w,
            scratch.max_points,
            &mut scratch.points_buf,
        )
    }
}

fn render_single(
    desc: &BrushDescriptor,
    prior_s: f64,
    rgba_packed: u32,
    vertex_flags: u32,
    cap_style: CapStyle,
    scratch: &mut RibbonBrushScratch,
) -> Result<(), BrushRenderError> {
    let use_lines = (desc.kind == BrushKind::TechnicalUnderline && desc.horizontal_lock)
        || desc.straight_line_snap;
    let cl_opts = if use_lines {
        CentreLineOptions {
            curve: CentreLineCurve::Lines,
            ..CentreLineOptions::default()
        }
    } else {
        CentreLineOptions::default()
    };
    let out_opts = OutlineOptions {
        cap_style,
        ..OutlineOptions::default()
    };
    scratch.tessellator.reconfigure(cl_opts, out_opts);
    scratch.tessellate_points_buf_append(rgba_packed, vertex_flags, prior_s as f32)
}

fn render_dotted(
    base_w: f64,
    spacing: f64,
    prior_s: f64,
    rgba_packed: u32,
    vertex_flags: u32,
    scratch: &mut RibbonBrushScratch,
) -> Result<(), BrushRenderError> {
    // Spec §4.D: D_step = W * (1.8 + 3.0 * pattern_spacing)
    let d_step = (base_w * 3.0_f64.mul_add(spacing, 1.8)).max(0.2);
    let radius = 0.5 * base_w;

    let Some(first) = scratch.points_buf.first().copied() else {
        return Ok(());
    };
    // Counted ahead, so that all dots of a stroke look the same. Moving them further apart instead
    // would shift the whole pattern while the user is still drawing.
    let dots = (compute_polyline_length(&scratch.points_buf)? / d_step).ceil() + 1.0;
    let room = (scratch.max_vertices as f64 / dots - 1.0)
        .min(scratch.max_indices as f64 / (3.0 * dots))
        .floor();
    if room < f64::from(DOT_SEGMENTS_CROWDED) {
        return Err(BrushRenderError::BufferTooSmall);
    }
    let segments = dot_segments(radius).min(room as u32);

    let mut cum_s = prior_s;
    let mut next_dot_s = if prior_s <= SEG_EPS {
        emit_dot_disc(
            [f64::from(first.x), f64::from(first.y)],
            radius,
            segments,
            0.0,
            rgba_packed,
            vertex_flags,
            scratch.max_vertices,
            scratch.max_indices,
            &mut scratch.vertices,
            &mut scratch.frames,
            &mut scratch.indices,
        )?;
        d_step
    } else {
        let next_idx = ((prior_s + SEG_EPS) / d_step).floor() + 1.0;
        let target = next_idx * d_step;
        if !target.is_finite() {
            return Err(BrushRenderError::BufferTooSmall);
        }
        target
    };

    for idx in 1..scratch.points_buf.len() {
        let (Some(p0), Some(p1)) = (
            scratch.points_buf.get(idx - 1).copied(),
            scratch.points_buf.get(idx).copied(),
        ) else {
            break;
        };
        let x0 = f64::from(p0.x);
        let y0 = f64::from(p0.y);
        let dx = f64::from(p1.x) - x0;
        let dy = f64::from(p1.y) - y0;
        let seg_len = det_hypot_f64(dx, dy);
        if !seg_len.is_finite() {
            return Err(BrushRenderError::BufferTooSmall);
        }
        if seg_len <= SEG_EPS {
            continue;
        }

        let seg_end_s = cum_s + seg_len;
        if !seg_end_s.is_finite() {
            return Err(BrushRenderError::BufferTooSmall);
        }
        while next_dot_s <= seg_end_s + SEG_EPS {
            let t = ((next_dot_s - cum_s) / seg_len).clamp(0.0, 1.0);
            let cx = dx.mul_add(t, x0);
            let cy = dy.mul_add(t, y0);
            emit_dot_disc(
                [cx, cy],
                radius,
                segments,
                next_dot_s as f32,
                rgba_packed,
                vertex_flags,
                scratch.max_vertices,
                scratch.max_indices,
                &mut scratch.vertices,
                &mut scratch.frames,
                &mut scratch.indices,
            )?;
            let next = next_dot_s + d_step;
            if !next.is_finite() || next <= next_dot_s {
                return Err(BrushRenderError::BufferTooSmall);
            }
            next_dot_s = next;
        }
        cum_s = seg_end_s;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn render_dashed(
    base_w: f64,
    amp: f64,
    spacing: f64,
    prior_s: f64,
    rgba_packed: u32,
    vertex_flags: u32,
    cap_style: CapStyle,
    scratch: &mut RibbonBrushScratch,
) -> Result<(), BrushRenderError> {
    // Spec §4.D: L_on = W * (1.5 + 8.0 * pattern_amplitude), L_off = W * (1.0 + 6.0 * pattern_spacing)
    let l_on = (base_w * 8.0_f64.mul_add(amp, 1.5)).max(0.2);
    let l_off = (base_w * 6.0_f64.mul_add(spacing, 1.0)).max(0.2);
    let period = l_on + l_off;

    let cl_opts = CentreLineOptions {
        curve: CentreLineCurve::Lines,
        ..CentreLineOptions::default()
    };
    let out_opts = OutlineOptions {
        cap_style,
        ..OutlineOptions::default()
    };
    scratch.tessellator.reconfigure(cl_opts, out_opts);

    let Some(first) = scratch.points_buf.first().copied() else {
        return Ok(());
    };

    let init_phase = if prior_s > 0.0 {
        prior_s.rem_euclid(period)
    } else {
        0.0
    };
    let max_pts = scratch.max_points;
    scratch.seg_buf.clear();
    let (dash_start_s, emitted_dashes) = if init_phase < l_on - SEG_EPS {
        push_bounded(&mut scratch.seg_buf, max_pts, first)?;
        (prior_s, usize::from(prior_s > SEG_EPS))
    } else {
        (prior_s, 1_usize)
    };

    let mut state = DashCursor {
        dash_start_s,
        cum_s: prior_s,
        phase: init_phase,
        emitted_dashes,
    };

    let pt_count = scratch.points_buf.len();
    for idx in 1..pt_count {
        let (Some(p0), Some(p1)) = (
            scratch.points_buf.get(idx - 1).copied(),
            scratch.points_buf.get(idx).copied(),
        ) else {
            break;
        };
        advance_dashed_segment(
            p0,
            p1,
            l_on,
            period,
            rgba_packed,
            vertex_flags,
            &mut state,
            scratch,
        )?;
    }

    if scratch.seg_buf.len() >= 2 || (state.emitted_dashes == 0 && !scratch.seg_buf.is_empty()) {
        scratch.tessellate_seg_buf_append(rgba_packed, vertex_flags, state.dash_start_s as f32)?;
        scratch.seg_buf.clear();
    }
    Ok(())
}

struct DashCursor {
    dash_start_s: f64,
    cum_s: f64,
    phase: f64,
    emitted_dashes: usize,
}

#[allow(clippy::too_many_arguments)]
fn advance_dashed_segment(
    p0: StrokePoint,
    p1: StrokePoint,
    l_on: f64,
    period: f64,
    rgba_packed: u32,
    vertex_flags: u32,
    state: &mut DashCursor,
    scratch: &mut RibbonBrushScratch,
) -> Result<(), BrushRenderError> {
    let dx = f64::from(p1.x) - f64::from(p0.x);
    let dy = f64::from(p1.y) - f64::from(p0.y);
    let seg_len = det_hypot_f64(dx, dy);
    if !seg_len.is_finite() {
        return Err(BrushRenderError::BufferTooSmall);
    }
    if seg_len <= SEG_EPS {
        return Ok(());
    }

    // Upfront O(1) capacity check against remaining vertex/index budget (guards extreme lengths
    // such as `(2^60, 2^60) -> (2^61, 2^60)` from looping or losing ULP precision).
    let rem_v = scratch.max_vertices.saturating_sub(scratch.vertices.len());
    let rem_i = scratch.max_indices.saturating_sub(scratch.indices.len());
    let max_dashes = (rem_v / 4).min(rem_i / 6).saturating_add(1);
    let est_dashes = (seg_len / period).ceil();
    if !est_dashes.is_finite() || est_dashes > (max_dashes as f64) {
        return Err(BrushRenderError::BufferTooSmall);
    }

    let max_pts = scratch.max_points;
    let max_iters = max_dashes.saturating_mul(2).saturating_add(4);
    let mut iters = 0_usize;
    let mut rem = seg_len;
    let mut t_cur = 0.0_f64;

    while rem > SEG_EPS {
        iters += 1;
        if iters > max_iters {
            return Err(BrushRenderError::BufferTooSmall);
        }

        if state.phase < l_on - SEG_EPS {
            let avail = l_on - state.phase;
            if rem < avail - SEG_EPS {
                push_bounded(&mut scratch.seg_buf, max_pts, p1)?;
                state.cum_s += rem;
                state.phase += rem;
                rem = 0.0;
            } else if rem <= avail + SEG_EPS {
                // Exact ON->OFF phase boundary: push endpoint and flush immediately so the
                // completed dash is never lost when entering the OFF gap.
                push_bounded(&mut scratch.seg_buf, max_pts, p1)?;
                scratch.tessellate_seg_buf_append(
                    rgba_packed,
                    vertex_flags,
                    state.dash_start_s as f32,
                )?;
                state.emitted_dashes += 1;
                scratch.seg_buf.clear();
                state.cum_s += rem;
                state.phase = l_on;
                rem = 0.0;
            } else {
                let next_rem = rem - avail;
                if !next_rem.is_finite() || next_rem >= rem {
                    return Err(BrushRenderError::BufferTooSmall);
                }
                let t_end = (t_cur + avail / seg_len).clamp(0.0, 1.0);
                let end_pt = lerp_stroke_point(p0, p1, t_end);
                push_bounded(&mut scratch.seg_buf, max_pts, end_pt)?;
                scratch.tessellate_seg_buf_append(
                    rgba_packed,
                    vertex_flags,
                    state.dash_start_s as f32,
                )?;
                state.emitted_dashes += 1;
                scratch.seg_buf.clear();
                state.cum_s += avail;
                state.phase = l_on;
                t_cur = t_end;
                rem = next_rem;
            }
        } else {
            let avail = (period - state.phase).max(0.0);
            if avail <= SEG_EPS {
                state.phase = 0.0;
                state.dash_start_s = state.cum_s;
                let start_pt = lerp_stroke_point(p0, p1, t_cur);
                scratch.seg_buf.clear();
                push_bounded(&mut scratch.seg_buf, max_pts, start_pt)?;
                continue;
            }
            if rem < avail - SEG_EPS {
                state.cum_s += rem;
                state.phase += rem;
                rem = 0.0;
            } else {
                let step = avail.min(rem);
                let next_rem = (rem - step).max(0.0);
                if !next_rem.is_finite() || next_rem >= rem {
                    return Err(BrushRenderError::BufferTooSmall);
                }
                let t_start = (t_cur + step / seg_len).clamp(0.0, 1.0);
                let start_pt = lerp_stroke_point(p0, p1, t_start);
                state.cum_s += step;
                state.dash_start_s = state.cum_s;
                scratch.seg_buf.clear();
                push_bounded(&mut scratch.seg_buf, max_pts, start_pt)?;
                state.phase = 0.0;
                t_cur = t_start;
                rem = next_rem;
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn render_periodic_wave(
    base_w: f64,
    amp: f64,
    spacing: f64,
    prior_s: f64,
    is_zigzag: bool,
    rgba_packed: u32,
    vertex_flags: u32,
    cap_style: CapStyle,
    scratch: &mut RibbonBrushScratch,
) -> Result<(), BrushRenderError> {
    // Spec §4.D:
    //   A = W * (0.6 + 3.0 * pattern_amplitude)
    //   Q = W * (1.0 + 4.0 * pattern_spacing)
    //   Wave:   P'(s) = P(s) + A * sin(PI * s / (2 * Q)) * N(s)
    //   ZigZag: P'(s) = P(s) + A * T(s / Q) * N(s)  (pure algebraic piecewise-linear triangle)
    let amplitude = base_w * 3.0_f64.mul_add(amp, 0.6);
    let quarter_period = (base_w * 4.0_f64.mul_add(spacing, 1.0)).max(0.2);

    let total_len = compute_polyline_length(&scratch.points_buf)?;
    if total_len < MIN_CURVE_LEN {
        scratch.tessellator.reconfigure(
            CentreLineOptions::default(),
            OutlineOptions {
                cap_style,
                ..OutlineOptions::default()
            },
        );
        return scratch.tessellate_points_buf_append(rgba_packed, vertex_flags, prior_s as f32);
    }

    compute_vertex_normals(
        &scratch.points_buf,
        scratch.max_points,
        false,
        &mut scratch.normals_buf,
    )?;

    // Preserve exact Nyquist sampling even for tiny W/Q (never force a coarse lower floor that
    // could land on sine zero-crossings); stream overlapping chunks as `aux_buf` fills so fine
    // waves (`W = 0.2, spacing = 0.0`) succeed with zero reallocation whenever vertices fit.
    let sample_step = if is_zigzag {
        quarter_period.max(1e-3)
    } else {
        (quarter_period * 0.25).clamp(1e-3, 4.0)
    };

    let est_samples = (total_len / sample_step).ceil();
    let max_samples_by_verts = (scratch.max_vertices / 2).min(scratch.max_indices / 6);
    if !est_samples.is_finite() || est_samples > (max_samples_by_verts as f64) {
        return Err(BrushRenderError::BufferTooSmall);
    }

    let cl_opts = CentreLineOptions {
        curve: CentreLineCurve::Lines,
        ..CentreLineOptions::default()
    };
    let out_opts = OutlineOptions {
        cap_style,
        ..OutlineOptions::default()
    };
    scratch.tessellator.reconfigure(cl_opts, out_opts);

    let chunk_cap = WAVE_CHUNK_POINTS.min(scratch.max_points);
    if chunk_cap < 2 {
        return Err(BrushRenderError::BufferTooSmall);
    }

    scratch.aux_buf.clear();
    let Some(first) = scratch.points_buf.first().copied() else {
        return Ok(());
    };
    let first_n = scratch.normals_buf.first().copied().unwrap_or([0.0, 1.0]);
    push_bounded(
        &mut scratch.aux_buf,
        chunk_cap,
        displace_point(
            first,
            first_n,
            wave_offset(prior_s, amplitude, quarter_period, is_zigzag),
            base_w as f32,
        ),
    )?;

    let first_next = if prior_s <= SEG_EPS {
        sample_step
    } else {
        (((prior_s + SEG_EPS) / sample_step).floor() + 1.0) * sample_step
    };
    let mut cursor = WaveStreamCursor {
        arc_len: prior_s,
        next_sample: first_next,
        last_emitted: prior_s,
        chunk_arc_offset: prior_s,
        emitted_chunks: 0,
    };
    stream_periodic_wave_segments(
        base_w as f32,
        amplitude,
        quarter_period,
        sample_step,
        is_zigzag,
        chunk_cap,
        prior_s + total_len,
        rgba_packed,
        vertex_flags,
        &mut cursor,
        scratch,
    )
}

#[allow(clippy::too_many_arguments)]
fn stream_periodic_wave_segments(
    width: f32,
    amplitude: f64,
    quarter_period: f64,
    sample_step: f64,
    is_zigzag: bool,
    chunk_cap: usize,
    end_s: f64,
    rgba_packed: u32,
    vertex_flags: u32,
    cursor: &mut WaveStreamCursor,
    scratch: &mut RibbonBrushScratch,
) -> Result<(), BrushRenderError> {
    let pt_count = scratch.points_buf.len();

    for idx in 1..pt_count {
        let (Some(p0), Some(p1)) = (
            scratch.points_buf.get(idx - 1).copied(),
            scratch.points_buf.get(idx).copied(),
        ) else {
            break;
        };
        let n0 = scratch
            .normals_buf
            .get(idx - 1)
            .copied()
            .unwrap_or([0.0, 1.0]);
        let n1 = scratch.normals_buf.get(idx).copied().unwrap_or(n0);

        sample_periodic_wave_segment(
            p0,
            p1,
            n0,
            n1,
            idx + 1 < pt_count,
            width,
            amplitude,
            quarter_period,
            sample_step,
            is_zigzag,
            chunk_cap,
            rgba_packed,
            vertex_flags,
            cursor,
            scratch,
        )?;
    }

    if let Some(last) = scratch.points_buf.last().copied() {
        if end_s - cursor.last_emitted > SEG_EPS {
            let last_n = scratch.normals_buf.last().copied().unwrap_or([0.0, 1.0]);
            let offset = wave_offset(end_s, amplitude, quarter_period, is_zigzag);
            push_wave_point_streaming(
                displace_point(last, last_n, offset, width),
                chunk_cap,
                rgba_packed,
                vertex_flags,
                cursor,
                scratch,
            )?;
        }
    }

    if scratch.aux_buf.len() >= 2 || (cursor.emitted_chunks == 0 && !scratch.aux_buf.is_empty()) {
        scratch.tessellate_aux_buf_append(
            rgba_packed,
            vertex_flags,
            cursor.chunk_arc_offset as f32,
        )?;
        scratch.aux_buf.clear();
    }
    Ok(())
}

struct WaveStreamCursor {
    arc_len: f64,
    next_sample: f64,
    last_emitted: f64,
    chunk_arc_offset: f64,
    emitted_chunks: usize,
}

fn push_wave_point_streaming(
    pt: StrokePoint,
    chunk_cap: usize,
    rgba_packed: u32,
    vertex_flags: u32,
    cursor: &mut WaveStreamCursor,
    scratch: &mut RibbonBrushScratch,
) -> Result<(), BrushRenderError> {
    if scratch.aux_buf.len() >= chunk_cap {
        let chunk_len = compute_polyline_length(&scratch.aux_buf)?;
        scratch.tessellate_aux_buf_append(
            rgba_packed,
            vertex_flags,
            cursor.chunk_arc_offset as f32,
        )?;
        cursor.chunk_arc_offset += chunk_len;
        cursor.emitted_chunks += 1;
        let overlap = scratch.aux_buf.last().copied();
        scratch.aux_buf.clear();
        if let Some(prev) = overlap {
            push_bounded(&mut scratch.aux_buf, chunk_cap, prev)?;
        }
    }
    push_bounded(&mut scratch.aux_buf, chunk_cap, pt)
}

#[allow(clippy::too_many_arguments)]
fn sample_periodic_wave_segment(
    p0: StrokePoint,
    p1: StrokePoint,
    n0: [f64; 2],
    n1: [f64; 2],
    emit_corner: bool,
    width: f32,
    amplitude: f64,
    quarter_period: f64,
    sample_step: f64,
    is_zigzag: bool,
    chunk_cap: usize,
    rgba_packed: u32,
    vertex_flags: u32,
    cursor: &mut WaveStreamCursor,
    scratch: &mut RibbonBrushScratch,
) -> Result<(), BrushRenderError> {
    let dx = f64::from(p1.x) - f64::from(p0.x);
    let dy = f64::from(p1.y) - f64::from(p0.y);
    let seg_len = det_hypot_f64(dx, dy);
    if !seg_len.is_finite() {
        return Err(BrushRenderError::BufferTooSmall);
    }
    if seg_len <= SEG_EPS {
        return Ok(());
    }
    let seg_end_s = cursor.arc_len + seg_len;
    if !seg_end_s.is_finite() {
        return Err(BrushRenderError::BufferTooSmall);
    }
    let fallback_n = [-dy / seg_len, dx / seg_len];

    while cursor.next_sample < seg_end_s - SEG_EPS {
        let t = ((cursor.next_sample - cursor.arc_len) / seg_len).clamp(0.0, 1.0);
        let interp_pt = lerp_stroke_point(p0, p1, t);
        let n = lerp_unit_normal(n0, n1, t, fallback_n);
        let offset = wave_offset(cursor.next_sample, amplitude, quarter_period, is_zigzag);
        push_wave_point_streaming(
            displace_point(interp_pt, n, offset, width),
            chunk_cap,
            rgba_packed,
            vertex_flags,
            cursor,
            scratch,
        )?;
        cursor.last_emitted = cursor.next_sample;
        let advanced = cursor.next_sample + sample_step;
        if !advanced.is_finite() || advanced <= cursor.next_sample {
            return Err(BrushRenderError::BufferTooSmall);
        }
        cursor.next_sample = advanced;
    }

    // Preserve every interior polyline corner in strict arc-length order (fixes L-turn clipping).
    if emit_corner && seg_end_s - cursor.last_emitted > SEG_EPS {
        let offset = wave_offset(seg_end_s, amplitude, quarter_period, is_zigzag);
        push_wave_point_streaming(
            displace_point(p1, n1, offset, width),
            chunk_cap,
            rgba_packed,
            vertex_flags,
            cursor,
            scratch,
        )?;
        cursor.last_emitted = seg_end_s;
        while cursor.next_sample <= seg_end_s + SEG_EPS {
            let advanced = cursor.next_sample + sample_step;
            if !advanced.is_finite() || advanced <= cursor.next_sample {
                return Err(BrushRenderError::BufferTooSmall);
            }
            cursor.next_sample = advanced;
        }
    }

    cursor.arc_len = seg_end_s;
    Ok(())
}

fn render_double(
    base_w: f64,
    amp: f64,
    prior_s: f64,
    rgba_packed: u32,
    vertex_flags: u32,
    scratch: &mut RibbonBrushScratch,
) -> Result<(), BrushRenderError> {
    // Spec §4.D: H = W * (0.8 + 2.5 * pattern_amplitude), strips at P + H*N and P - H*N.
    // Continuous normal orientation across 180° U-turns keeps both strips strictly on opposite
    // sides of the baseline and connected as exactly 2 topological components (1 per strip).
    let half_gap = base_w * 2.5_f64.mul_add(amp, 0.8);
    let half_w = 0.5 * base_w;
    compute_vertex_normals(
        &scratch.points_buf,
        scratch.max_points,
        true,
        &mut scratch.normals_buf,
    )?;

    let total_len = compute_polyline_length(&scratch.points_buf)?;
    if total_len < MIN_CURVE_LEN {
        let Some(first) = scratch.points_buf.first().copied() else {
            return Ok(());
        };
        let [nx, ny] = scratch.normals_buf.first().copied().unwrap_or([0.0, 1.0]);
        for sign in [1.0_f64, -1.0_f64] {
            let cx = (sign * half_gap).mul_add(nx, f64::from(first.x));
            let cy = (sign * half_gap).mul_add(ny, f64::from(first.y));
            emit_dot_disc(
                [cx, cy],
                half_w,
                dot_segments(half_w),
                prior_s as f32,
                rgba_packed,
                vertex_flags,
                scratch.max_vertices,
                scratch.max_indices,
                &mut scratch.vertices,
                &mut scratch.frames,
                &mut scratch.indices,
            )?;
        }
        return Ok(());
    }

    for sign in [1.0_f64, -1.0_f64] {
        emit_connected_offset_strip(
            &scratch.points_buf,
            &scratch.normals_buf,
            sign * half_gap,
            half_w,
            prior_s,
            rgba_packed,
            vertex_flags,
            scratch.max_vertices,
            scratch.max_indices,
            &mut scratch.vertices,
            &mut scratch.frames,
            &mut scratch.indices,
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn emit_connected_offset_strip(
    points: &[StrokePoint],
    normals: &[[f64; 2]],
    offset: f64,
    half_w: f64,
    prior_s: f64,
    rgba_packed: u32,
    vertex_flags: u32,
    max_vertices: usize,
    max_indices: usize,
    out_verts: &mut Vec<InkRibbonVertex>,
    out_frames: &mut Vec<RibbonVertexFrame>,
    out_indices: &mut Vec<u32>,
) -> Result<(), BrushRenderError> {
    let count = points.len();
    if count < 2 {
        return Ok(());
    }

    let vert_cap = max_vertices
        .min(out_verts.capacity())
        .min(out_frames.capacity());
    let idx_cap = max_indices.min(out_indices.capacity());
    let vert_needed = count.saturating_mul(2);
    let idx_needed = count.saturating_sub(1).saturating_mul(6);
    if out_verts
        .len()
        .checked_add(vert_needed)
        .is_none_or(|n| n > vert_cap)
        || out_indices
            .len()
            .checked_add(idx_needed)
            .is_none_or(|n| n > idx_cap)
    {
        return Err(BrushRenderError::BufferTooSmall);
    }

    let Ok(base) = u32::try_from(out_verts.len()) else {
        return Err(BrushRenderError::BufferTooSmall);
    };
    let Ok(vert_needed_u32) = u32::try_from(vert_needed) else {
        return Err(BrushRenderError::BufferTooSmall);
    };
    if base.checked_add(vert_needed_u32).is_none() {
        return Err(BrushRenderError::BufferTooSmall);
    }

    let mut cum_s = prior_s;
    let mut emitted_pairs: u32 = 0;
    let mut prev_center: Option<[f64; 2]> = None;

    for idx in 0..count {
        let Some(&pt) = points.get(idx) else {
            break;
        };
        let [nx, ny] = normals.get(idx).copied().unwrap_or([0.0, 1.0]);
        let cx = offset.mul_add(nx, f64::from(pt.x));
        let cy = offset.mul_add(ny, f64::from(pt.y));

        if let Some([pcx, pcy]) = prev_center {
            let step = det_hypot_f64(cx - pcx, cy - pcy);
            if !step.is_finite() {
                return Err(BrushRenderError::BufferTooSmall);
            }
            if step <= SEG_EPS {
                continue;
            }
            cum_s += step;
        }
        prev_center = Some([cx, cy]);

        let lx = half_w.mul_add(nx, cx) as f32;
        let ly = half_w.mul_add(ny, cy) as f32;
        let rx = (-half_w).mul_add(nx, cx) as f32;
        let ry = (-half_w).mul_add(ny, cy) as f32;
        if !lx.is_finite() || !ly.is_finite() || !rx.is_finite() || !ry.is_finite() {
            return Err(BrushRenderError::BufferTooSmall);
        }

        let arc = cum_s as f32;
        out_verts.push(InkRibbonVertex {
            pos: [lx, ly],
            rgba_packed,
            edge_dist: 1.0,
            arc_length: arc,
            flags: vertex_flags,
        });
        out_verts.push(InkRibbonVertex {
            pos: [rx, ry],
            rgba_packed,
            edge_dist: -1.0,
            arc_length: arc,
            flags: vertex_flags,
        });
        let normal = [nx as f32, ny as f32];
        let width = (2.0 * half_w) as f32;
        out_frames.push(RibbonVertexFrame { normal, width });
        out_frames.push(RibbonVertexFrame {
            normal: normal.map(|n| -n),
            width,
        });

        if emitted_pairs > 0 {
            let prev_l = base + (emitted_pairs - 1) * 2;
            let prev_r = prev_l + 1;
            let cur_l = base + emitted_pairs * 2;
            let cur_r = cur_l + 1;
            push_ccw_strip_quad(out_verts, out_indices, prev_l, prev_r, cur_l, cur_r);
        }
        emitted_pairs += 1;
    }

    Ok(())
}

#[inline]
fn tri_cross_2x(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f64 {
    let [ax, ay] = a;
    let [bx, by] = b;
    let [cx, cy] = c;
    (f64::from(bx) - f64::from(ax)).mul_add(
        f64::from(cy) - f64::from(ay),
        -((f64::from(by) - f64::from(ay)) * (f64::from(cx) - f64::from(ax))),
    )
}

fn push_ccw_strip_quad(
    verts: &[InkRibbonVertex],
    out_indices: &mut Vec<u32>,
    l0: u32,
    r0: u32,
    l1: u32,
    r1: u32,
) {
    let (Some(pl0), Some(pr0), Some(pl1), Some(pr1)) = (
        verts.get(l0 as usize).map(|v| v.pos),
        verts.get(r0 as usize).map(|v| v.pos),
        verts.get(l1 as usize).map(|v| v.pos),
        verts.get(r1 as usize).map(|v| v.pos),
    ) else {
        return;
    };

    for (i0, i1, i2, p0, p1, p2) in [(r0, r1, l1, pr0, pr1, pl1), (r0, l1, l0, pr0, pl1, pl0)] {
        let cross = tri_cross_2x(p0, p1, p2);
        if cross > 1e-9 {
            out_indices.push(i0);
            out_indices.push(i1);
            out_indices.push(i2);
        } else if cross < -1e-9 {
            out_indices.push(i0);
            out_indices.push(i2);
            out_indices.push(i1);
        }
    }
}

#[inline]
fn wave_offset(s: f64, amplitude: f64, quarter_period: f64, is_zigzag: bool) -> f64 {
    if is_zigzag {
        // Pure algebraic piecewise-linear triangle wave equivalent to `(2/PI) * asin(sin(PI*s/(2Q)))`.
        let p = (s / quarter_period).rem_euclid(4.0);
        let tri = if p <= 1.0 {
            p
        } else if p <= 3.0 {
            2.0 - p
        } else {
            p - 4.0
        };
        amplitude * tri
    } else {
        let u = (FRAC_PI_2 * s) / quarter_period;
        amplitude * det_sin_f64(u)
    }
}

#[inline]
fn displace_point(pt: StrokePoint, normal: [f64; 2], offset: f64, width: f32) -> StrokePoint {
    let [nx, ny] = normal;
    let x = offset.mul_add(nx, f64::from(pt.x)) as f32;
    let y = offset.mul_add(ny, f64::from(pt.y)) as f32;
    StrokePoint {
        x: if x.is_finite() { x } else { pt.x },
        y: if y.is_finite() { y } else { pt.y },
        width,
        force: pt.force,
        tilt_packed: pt.tilt_packed,
        dt_micros: pt.dt_micros,
    }
}

#[inline]
fn lerp_stroke_point(start: StrokePoint, end: StrokePoint, ratio: f64) -> StrokePoint {
    let clamped = ratio.clamp(0.0, 1.0);
    let px = (f64::from(end.x) - f64::from(start.x)).mul_add(clamped, f64::from(start.x)) as f32;
    let py = (f64::from(end.y) - f64::from(start.y)).mul_add(clamped, f64::from(start.y)) as f32;
    let width = (f64::from(end.width) - f64::from(start.width))
        .mul_add(clamped, f64::from(start.width)) as f32;
    let force = (f64::from(end.force) - f64::from(start.force))
        .mul_add(clamped, f64::from(start.force)) as f32;
    StrokePoint {
        x: px,
        y: py,
        width,
        force: sanitize_unit(force, start.force),
        tilt_packed: start.tilt_packed,
        dt_micros: 0,
    }
}

fn compute_polyline_length(points: &[StrokePoint]) -> Result<f64, BrushRenderError> {
    let mut total = 0.0_f64;
    for pair in points.windows(2) {
        let (Some(a), Some(b)) = (pair.first(), pair.get(1)) else {
            continue;
        };
        let dx = f64::from(b.x) - f64::from(a.x);
        let dy = f64::from(b.y) - f64::from(a.y);
        let len = det_hypot_f64(dx, dy);
        if !len.is_finite() {
            return Err(BrushRenderError::BufferTooSmall);
        }
        total += len;
        if !total.is_finite() {
            return Err(BrushRenderError::BufferTooSmall);
        }
    }
    Ok(total)
}

#[inline]
fn orient_normal(raw: [f64; 2], reference: [f64; 2], keep_continuous: bool) -> [f64; 2] {
    if !keep_continuous {
        return raw;
    }
    let [rx, ry] = raw;
    let [px, py] = reference;
    if rx.mul_add(px, ry * py) < -0.5 {
        [-rx, -ry]
    } else {
        raw
    }
}

fn compute_vertex_normals(
    points: &[StrokePoint],
    limit: usize,
    keep_continuous: bool,
    out: &mut Vec<[f64; 2]>,
) -> Result<(), BrushRenderError> {
    out.clear();
    let count = points.len();
    if count == 0 {
        return Ok(());
    }
    if count == 1 {
        return push_bounded(out, limit, [0.0, 1.0]);
    }

    let mut has_valid = false;
    let mut last_valid = [0.0_f64, 1.0_f64];
    for idx in 0..count {
        let mut sx = 0.0_f64;
        let mut sy = 0.0_f64;

        if idx > 0 {
            if let (Some(prev), Some(cur)) = (points.get(idx - 1), points.get(idx)) {
                let dx = f64::from(cur.x) - f64::from(prev.x);
                let dy = f64::from(cur.y) - f64::from(prev.y);
                let len = det_hypot_f64(dx, dy);
                if len > SEG_EPS && len.is_finite() {
                    let raw = [-dy / len, dx / len];
                    let oriented = if has_valid {
                        orient_normal(raw, last_valid, keep_continuous)
                    } else {
                        raw
                    };
                    sx += oriented[0];
                    sy += oriented[1];
                }
            }
        }
        if idx + 1 < count {
            if let (Some(cur), Some(next)) = (points.get(idx), points.get(idx + 1)) {
                let dx = f64::from(next.x) - f64::from(cur.x);
                let dy = f64::from(next.y) - f64::from(cur.y);
                let len = det_hypot_f64(dx, dy);
                if len > SEG_EPS && len.is_finite() {
                    let raw = [-dy / len, dx / len];
                    let oriented = if has_valid {
                        orient_normal(raw, last_valid, keep_continuous)
                    } else {
                        raw
                    };
                    sx += oriented[0];
                    sy += oriented[1];
                }
            }
        }

        let norm_len = det_hypot_f64(sx, sy);
        let unit = if norm_len > SEG_EPS && norm_len.is_finite() {
            let n = [sx / norm_len, sy / norm_len];
            let final_n = if has_valid {
                orient_normal(n, last_valid, keep_continuous)
            } else {
                n
            };
            last_valid = final_n;
            has_valid = true;
            final_n
        } else {
            last_valid
        };
        push_bounded(out, limit, unit)?;
    }
    Ok(())
}

#[inline]
fn lerp_unit_normal(n0: [f64; 2], n1: [f64; 2], t: f64, fallback: [f64; 2]) -> [f64; 2] {
    let [n0x, n0y] = n0;
    let [n1x, n1y] = n1;
    let nx = (n1x - n0x).mul_add(t, n0x);
    let ny = (n1y - n0y).mul_add(t, n0y);
    let len = det_hypot_f64(nx, ny);
    if len > SEG_EPS && len.is_finite() {
        [nx / len, ny / len]
    } else {
        fallback
    }
}

/// Polygon segments of a round dot.
fn dot_segments(radius: f64) -> u32 {
    let raw = (PI * radius / 1.5).ceil();
    if raw.is_finite() {
        raw.clamp(f64::from(DOT_SEGMENTS_MIN), f64::from(DOT_SEGMENTS_MAX)) as u32
    } else {
        DOT_SEGMENTS_MIN
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_dot_disc(
    center: [f64; 2],
    radius: f64,
    n_seg: u32,
    arc_length: f32,
    rgba_packed: u32,
    vertex_flags: u32,
    max_vertices: usize,
    max_indices: usize,
    out_verts: &mut Vec<InkRibbonVertex>,
    out_frames: &mut Vec<RibbonVertexFrame>,
    out_indices: &mut Vec<u32>,
) -> Result<(), BrushRenderError> {
    let [cx, cy] = center;
    if !cx.is_finite() || !cy.is_finite() || !radius.is_finite() || radius <= 1e-6 {
        return Ok(());
    }

    let vert_needed = (n_seg as usize).saturating_add(1);
    let idx_needed = (n_seg as usize).saturating_mul(3);
    let vert_cap = max_vertices
        .min(out_verts.capacity())
        .min(out_frames.capacity());
    let idx_cap = max_indices.min(out_indices.capacity());
    if out_verts
        .len()
        .checked_add(vert_needed)
        .is_none_or(|n| n > vert_cap)
        || out_indices
            .len()
            .checked_add(idx_needed)
            .is_none_or(|n| n > idx_cap)
    {
        return Err(BrushRenderError::BufferTooSmall);
    }

    let Ok(center_idx) = u32::try_from(out_verts.len()) else {
        return Err(BrushRenderError::BufferTooSmall);
    };
    let Some(needed_u32) = n_seg.checked_add(1) else {
        return Err(BrushRenderError::BufferTooSmall);
    };
    if center_idx.checked_add(needed_u32).is_none() {
        return Err(BrushRenderError::BufferTooSmall);
    }

    let safe_arc = if arc_length.is_finite() {
        arc_length
    } else {
        0.0
    };

    out_verts.push(InkRibbonVertex {
        pos: [cx as f32, cy as f32],
        rgba_packed,
        edge_dist: 0.0,
        arc_length: safe_arc,
        flags: vertex_flags,
    });
    let width = (2.0 * radius) as f32;
    out_frames.push(RibbonVertexFrame {
        normal: [1.0, 0.0],
        width,
    });

    let rim_start = center_idx + 1;
    for k in 0..n_seg {
        let theta = TAU * (f64::from(k) / f64::from(n_seg));
        let (nx, ny) = (det_cos_f64(theta), det_sin_f64(theta));
        let px = radius.mul_add(nx, cx) as f32;
        let py = radius.mul_add(ny, cy) as f32;
        out_verts.push(InkRibbonVertex {
            pos: [px, py],
            rgba_packed,
            edge_dist: 1.0,
            arc_length: safe_arc,
            flags: vertex_flags,
        });
        out_frames.push(RibbonVertexFrame {
            normal: [nx as f32, ny as f32],
            width,
        });
    }

    for k in 0..n_seg {
        let next_k = if k + 1 == n_seg { 0 } else { k + 1 };
        out_indices.push(center_idx);
        out_indices.push(rim_start + k);
        out_indices.push(rim_start + next_k);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line_points(count: usize, dx: f32, y_fn: impl Fn(usize) -> f32) -> Vec<StrokePoint> {
        (0..count)
            .map(|i| StrokePoint {
                x: i as f32 * dx,
                y: y_fn(i),
                width: 2.0,
                force: 0.5,
                tilt_packed: 0,
                dt_micros: 4_167,
            })
            .collect()
    }

    fn find_root(parent: &mut [usize], mut node: usize) -> usize {
        while parent[node] != node {
            parent[node] = parent[parent[node]];
            node = parent[node];
        }
        node
    }

    fn union_nodes(parent: &mut [usize], lhs: usize, rhs: usize) {
        let ra = find_root(parent, lhs);
        let rb = find_root(parent, rhs);
        if ra != rb {
            parent[ra] = rb;
        }
    }

    fn count_connected_components(vertex_count: usize, indices: &[u32]) -> usize {
        if vertex_count == 0 || indices.is_empty() {
            return 0;
        }
        let mut parent: Vec<usize> = (0..vertex_count).collect();
        let mut used = vec![false; vertex_count];

        for &[i0, i1, i2] in indices.as_chunks::<3>().0 {
            let a = i0 as usize;
            let b = i1 as usize;
            let c = i2 as usize;
            used[a] = true;
            used[b] = true;
            used[c] = true;
            union_nodes(&mut parent, a, b);
            union_nodes(&mut parent, b, c);
        }

        let mut roots = Vec::new();
        for (i, &is_used) in used.iter().enumerate() {
            if is_used {
                let r = find_root(&mut parent, i);
                if !roots.contains(&r) {
                    roots.push(r);
                }
            }
        }
        roots.len()
    }

    #[test]
    fn horizontal_lock_fixes_all_y_to_y0_skips_nan_prefix_and_enforces_cap() {
        let mut pts = line_points(15, 8.0, |i| 42.5 + (i as f32) * 3.0);
        pts.insert(
            0,
            StrokePoint {
                x: f32::NAN,
                y: 999.0,
                width: 2.0,
                force: 0.5,
                tilt_packed: 0,
                dt_micros: 0,
            },
        );
        let mut out = Vec::with_capacity(20);
        assert_eq!(apply_horizontal_lock(&pts, &mut out), Ok(()));
        assert_eq!(out.len(), 15);
        for p in &out {
            assert_eq!(p.y.to_bits(), 42.5_f32.to_bits());
        }

        let mut tiny = Vec::with_capacity(4);
        assert_eq!(
            apply_horizontal_lock(&pts, &mut tiny),
            Err(BrushRenderError::BufferTooSmall)
        );
        assert_eq!(tiny.capacity(), 4);

        // Regression for BLOCKER 3: non-finite Y points must also be filtered identically to bake.
        let with_nan_y = vec![
            StrokePoint {
                x: 0.0,
                y: 10.0,
                width: 2.0,
                force: 0.5,
                tilt_packed: 0,
                dt_micros: 0,
            },
            StrokePoint {
                x: 100.0,
                y: f32::NAN,
                width: 2.0,
                force: 0.5,
                tilt_packed: 0,
                dt_micros: 4_167,
            },
            StrokePoint {
                x: 10.0,
                y: 10.0,
                width: 2.0,
                force: 0.5,
                tilt_packed: 0,
                dt_micros: 4_167,
            },
        ];
        assert_eq!(apply_horizontal_lock(&with_nan_y, &mut out), Ok(()));
        assert_eq!(out.len(), 2);
        assert!((out[0].x - 0.0).abs() < 1e-6);
        assert!((out[1].x - 10.0).abs() < 1e-6);
    }

    #[test]
    fn fine_wave_preview_succeeds_via_streaming_chunks_even_at_zero_spacing() {
        let mut desc = BrushDescriptor::preset(BrushKind::TechnicalUnderline);
        desc.base_width_pt = 0.2;
        desc.underline_pattern = UnderlinePattern::Wave;
        desc.pattern_spacing = 0.0;
        desc.pattern_amplitude = 0.5;
        desc.horizontal_lock = false;

        let mut preview = Vec::with_capacity(64);
        assert_eq!(
            crate::ribbon_brushes::build_preview_stroke_points(&desc, 250.0, 66.0, &mut preview),
            Ok(())
        );
        let mut scratch = RibbonBrushScratch::new();
        let res = render_pattern_brush(&desc, &preview, &mut scratch);
        assert!(res.is_ok(), "fine wave preview failed: {:?}", res.err());
        if let Ok(BrushRenderOutput::Ribbon {
            vertices, indices, ..
        }) = res
        {
            assert_ne!(vertices.len(), 0);
            assert_ne!(indices.len(), 0);
        }
    }

    #[test]
    fn double_pattern_emits_two_disconnected_components_and_stays_separated_on_u_turn() {
        let mut desc = BrushDescriptor::preset(BrushKind::TechnicalUnderline);
        desc.base_width_pt = 2.0;
        desc.underline_pattern = UnderlinePattern::Double;
        desc.pattern_amplitude = 0.5;
        desc.horizontal_lock = true;

        let pts = line_points(10, 10.0, |_| 100.0);
        let mut scratch = RibbonBrushScratch::new();
        let out = render_pattern_brush(&desc, &pts, &mut scratch);
        let ribbon = match out {
            Ok(BrushRenderOutput::Ribbon {
                vertices, indices, ..
            }) => Some((vertices, indices)),
            _ => None,
        };
        assert!(ribbon.is_some());
        if let Some((vertices, indices)) = ribbon {
            assert_ne!(vertices.len(), 0);
            assert_eq!(indices.len() % 3, 0);
            assert_eq!(count_connected_components(vertices.len(), indices), 2);
        }

        // Regression for M09: 180° U-turn (0,0)->(10,0)->(0,0) keeps strips strictly on opposite sides.
        desc.horizontal_lock = false;
        let u_turn = vec![
            StrokePoint {
                x: 0.0,
                y: 0.0,
                width: 2.0,
                force: 0.5,
                tilt_packed: 0,
                dt_micros: 0,
            },
            StrokePoint {
                x: 10.0,
                y: 0.0,
                width: 2.0,
                force: 0.5,
                tilt_packed: 0,
                dt_micros: 4_167,
            },
            StrokePoint {
                x: 0.0,
                y: 0.0,
                width: 2.0,
                force: 0.5,
                tilt_packed: 0,
                dt_micros: 4_167,
            },
        ];
        let u_res = render_pattern_brush(&desc, &u_turn, &mut scratch);
        assert!(u_res.is_ok());
        if let Ok(BrushRenderOutput::Ribbon { vertices, .. }) = u_res {
            // H = 2.0 * (0.8 + 1.25) = 4.1, half_w = 1.0 -> no vertex crosses y == 0.
            assert!(
                vertices.iter().all(|v| v.pos[1].abs() > 2.5),
                "Double strips crossed baseline y=0 on U-turn"
            );
        }
    }

    #[test]
    fn wave_and_zigzag_preserve_l_turn_corner_and_small_width_oscillation() {
        let pts = line_points(20, 6.0, |_| 50.0);
        let mut scratch = RibbonBrushScratch::new();

        for pattern in [UnderlinePattern::Wave, UnderlinePattern::ZigZag] {
            let mut desc = BrushDescriptor::preset(BrushKind::TechnicalUnderline);
            desc.base_width_pt = 2.0;
            desc.underline_pattern = pattern;
            desc.pattern_amplitude = 0.5;
            desc.pattern_spacing = 0.5;

            let out = render_pattern_brush(&desc, &pts, &mut scratch);
            let ribbon = match out {
                Ok(BrushRenderOutput::Ribbon {
                    vertices, indices, ..
                }) => Some((vertices, indices)),
                _ => None,
            };
            assert!(ribbon.is_some());
            if let Some((vertices, indices)) = ribbon {
                assert_ne!(vertices.len(), 0);
                assert_ne!(indices.len(), 0);
                assert!(vertices
                    .iter()
                    .all(|v| v.pos[0].is_finite() && v.pos[1].is_finite()));

                let max_dev = vertices
                    .iter()
                    .map(|v| (v.pos[1] - 50.0).abs())
                    .fold(0.0_f32, f32::max);
                assert!(max_dev > 4.0 && max_dev < 6.0, "max_dev={max_dev}");
            }
        }

        // Regression for MAJOR 15: tiny W=0.25, spacing=0 -> Q=0.25 must still oscillate.
        let mut tiny_wave = BrushDescriptor::preset(BrushKind::TechnicalUnderline);
        tiny_wave.base_width_pt = 0.25;
        tiny_wave.underline_pattern = UnderlinePattern::Wave;
        tiny_wave.pattern_amplitude = 0.5;
        tiny_wave.pattern_spacing = 0.0;
        let short_pts = line_points(2, 4.0, |_| 10.0);
        let res = render_pattern_brush(&tiny_wave, &short_pts, &mut scratch);
        assert!(res.is_ok());
        if let Ok(BrushRenderOutput::Ribbon { vertices, .. }) = res {
            let max_dev = vertices
                .iter()
                .map(|v| (v.pos[1] - 10.0).abs())
                .fold(0.0_f32, f32::max);
            assert!(
                max_dev > 0.45,
                "tiny W=0.25 wave must oscillate, got max_dev={max_dev}"
            );
        }
    }

    #[test]
    fn wave_and_zigzag_preserve_l_turn_corner() {
        let mut scratch = RibbonBrushScratch::new();
        let l_turn = vec![
            StrokePoint {
                x: 0.0,
                y: 0.0,
                width: 2.0,
                force: 0.5,
                tilt_packed: 0,
                dt_micros: 0,
            },
            StrokePoint {
                x: 5.0,
                y: 0.0,
                width: 2.0,
                force: 0.5,
                tilt_packed: 0,
                dt_micros: 4_167,
            },
            StrokePoint {
                x: 5.0,
                y: 5.0,
                width: 2.0,
                force: 0.5,
                tilt_packed: 0,
                dt_micros: 4_167,
            },
        ];
        for pattern in [UnderlinePattern::Wave, UnderlinePattern::ZigZag] {
            let mut desc = BrushDescriptor::preset(BrushKind::TechnicalUnderline);
            desc.base_width_pt = 1.0;
            desc.underline_pattern = pattern;
            desc.pattern_amplitude = 0.0;
            desc.pattern_spacing = 1.0;
            let res = render_pattern_brush(&desc, &l_turn, &mut scratch);
            assert!(res.is_ok());
            if let Ok(BrushRenderOutput::Ribbon { vertices, .. }) = res {
                let near_corner = vertices
                    .iter()
                    .any(|v| det_hypot_f64(f64::from(v.pos[0]) - 5.0, f64::from(v.pos[1])) < 1.8);
                assert!(near_corner, "{pattern:?} lost L-turn corner (5, 0)");
            }
        }
    }

    #[test]
    fn dashed_exact_boundary_predicted_continuation_and_extreme_coords() {
        // Regression for BLOCKER 5: W=2, amp=0, spacing=0 -> L_on=3.0, L_off=2.0; x=[0,3,5,8]
        let mut desc = BrushDescriptor::preset(BrushKind::DashedPen);
        desc.base_width_pt = 2.0;
        desc.pattern_amplitude = 0.0;
        desc.pattern_spacing = 0.0;

        let pts: Vec<StrokePoint> = [0.0_f32, 3.0, 5.0, 8.0]
            .into_iter()
            .map(|x| StrokePoint {
                x,
                y: 25.0,
                width: 2.0,
                force: 0.5,
                tilt_packed: 0,
                dt_micros: 4_167,
            })
            .collect();

        let mut scratch = RibbonBrushScratch::new();
        let res = render_pattern_brush(&desc, &pts, &mut scratch);
        assert!(res.is_ok());
        if let Ok(BrushRenderOutput::Ribbon { vertices, .. }) = res {
            let has_first_dash = vertices.iter().any(|v| v.pos[0] >= 0.0 && v.pos[0] <= 3.0);
            let has_second_dash = vertices.iter().any(|v| v.pos[0] >= 5.0 && v.pos[0] <= 8.0);
            assert!(has_first_dash);
            assert!(has_second_dash);
        }

        // Regression for M06: predicted tail starting at s=3.0 (exact end of dash 1) skips [3..5]
        // gap and draws dash 2 on [5..8].
        let cont = PredictedStrokeContinuation {
            anchor_point: Some(pts[1]),
            prior_arc_length_pt: 3.0,
            prior_width_pt: 2.0,
        };
        let pred_res = render_pattern_brush_predicted(&desc, &pts[2..], cont, &mut scratch);
        assert!(pred_res.is_ok());
        if let Ok(BrushRenderOutput::Ribbon { vertices, .. }) = pred_res {
            assert_ne!(vertices.len(), 0);
            assert!(
                vertices.iter().all(|v| v.pos[0] >= 3.9),
                "predicted dashed tail must stay in OFF gap on [3..5] before dash 2 at x=5"
            );
        }

        // Regression for BLOCKER 02: extreme coordinates (2^60 -> 2^61) return BufferTooSmall immediately.
        let extreme = vec![
            StrokePoint {
                x: 2.0_f32.powi(60),
                y: 2.0_f32.powi(60),
                width: 2.0,
                force: 0.5,
                tilt_packed: 0,
                dt_micros: 0,
            },
            StrokePoint {
                x: 2.0_f32.powi(61),
                y: 2.0_f32.powi(60),
                width: 2.0,
                force: 0.5,
                tilt_packed: 0,
                dt_micros: 4_167,
            },
        ];
        assert_eq!(
            render_pattern_brush(&desc, &extreme, &mut scratch).err(),
            Some(BrushRenderError::BufferTooSmall)
        );
    }

    #[test]
    fn dashed_and_dotted_emit_multiple_disconnected_components_and_honor_straight_snap() {
        let pts = line_points(30, 5.0, |i| 20.0 + 18.0 * (i as f32 * 0.3).sin());
        let mut scratch = RibbonBrushScratch::new();

        for (kind, pattern) in [
            (BrushKind::DashedPen, UnderlinePattern::Dashed),
            (BrushKind::DottedPen, UnderlinePattern::Dotted),
        ] {
            let mut desc = BrushDescriptor::preset(kind);
            desc.base_width_pt = 2.0;
            desc.underline_pattern = pattern;
            desc.pattern_amplitude = 0.2;
            desc.pattern_spacing = 0.2;
            desc.straight_line_snap = true;

            let out = render_pattern_brush(&desc, &pts, &mut scratch);
            let ribbon = match out {
                Ok(BrushRenderOutput::Ribbon {
                    vertices, indices, ..
                }) => Some((vertices, indices)),
                _ => None,
            };
            assert!(ribbon.is_some());
            if let Some((vertices, indices)) = ribbon {
                let comps = count_connected_components(vertices.len(), indices);
                assert!(
                    comps >= 3,
                    "expected multiple disconnected components for {pattern:?}, got {comps}"
                );
                let y_start = pts[0].y;
                let y_end = pts[pts.len() - 1].y;
                let y_lo = y_start.min(y_end) - 2.0;
                let y_hi = y_start.max(y_end) + 2.0;
                assert!(
                    vertices
                        .iter()
                        .all(|v| v.pos[1] >= y_lo && v.pos[1] <= y_hi),
                    "{kind:?} with straight_line_snap must stay along start-end line"
                );
            }
        }
    }

    #[test]
    fn highlighter_pattern_preserves_no_buildup_and_blend() {
        let mut desc = BrushDescriptor::preset(BrushKind::Highlighter);
        desc.underline_pattern = UnderlinePattern::Dashed;
        desc.highlighter_blend = HighlighterBlendMode::Multiply;
        desc.straight_line_snap = true;

        let pts = line_points(15, 10.0, |i| 30.0 + 15.0 * (i as f32 * 0.5).sin());
        let mut scratch = RibbonBrushScratch::new();
        let out = render_pattern_brush(&desc, &pts, &mut scratch);
        let ribbon = match out {
            Ok(BrushRenderOutput::Ribbon {
                vertices,
                no_buildup,
                blend,
                ..
            }) => Some((vertices, no_buildup, blend)),
            _ => None,
        };
        assert!(ribbon.is_some());
        if let Some((vertices, no_buildup, blend)) = ribbon {
            assert!(no_buildup);
            assert_eq!(blend, HighlighterBlendMode::Multiply);
            assert_ne!(vertices.len(), 0);
        }
    }

    #[test]
    fn pattern_overflow_returns_buffer_too_small_without_truncation() {
        let mut desc = BrushDescriptor::preset(BrushKind::DottedPen);
        desc.base_width_pt = 2.0;
        desc.pattern_spacing = 0.0;

        let pts = line_points(40, 5.0, |_| 10.0);
        let mut tiny = RibbonBrushScratch::with_capacities(64, 32, 64);
        let res = render_pattern_brush(&desc, &pts, &mut tiny);
        assert_eq!(res.err(), Some(BrushRenderError::BufferTooSmall));
    }
}
