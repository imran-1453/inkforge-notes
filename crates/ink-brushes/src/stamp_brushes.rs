//! Hardware-instanced stamp brushes (`GraphitePencil`, `Watercolor`, `SoftBrush`).
//!
//! Implements Spec §4.B (graphite tilt shading + deterministic 3-round LCG scatter) and
//! Spec §4.C (watercolor / soft-brush 5 rotation modes + `NO_BUILDUP` dual-texture flag)
//! with fixed-capacity zero-reallocation scratch buffers, zero platform-libm transcendental
//! calls, zero panics, zero NaNs, and bit-exact cross-platform determinism.

use core::f32::consts::FRAC_PI_2;
use core::f64::consts::{PI as PI_F64, TAU as TAU_F64};

use ink_contracts::{StampInstance, StrokePoint};

use crate::descriptor::{
    resolve_stamp_spacing, BrushCapabilities, BrushDescriptor, BrushKind, BrushRenderError,
    BrushRenderOutput, StampRotationMode, MAX_BRUSH_WIDTH_PT, MIN_BRUSH_WIDTH_PT,
};
use crate::ribbon_brushes::decode_packed_tilt;
use crate::scatter::{
    det_atan2_f64, det_hypot_f64, det_pow_unit_f64, deterministic_lcg_scatter_2d, RandomAnglePool,
};

/// Default fixed stamp capacity pre-allocated inside [`StampBrushScratch`].
pub const DEFAULT_STAMP_CAPACITY: usize = 8192;

/// Minimum arc-length step (in PDF points) between consecutive stamp emissions (Spec §4.B).
const MIN_STEP_PT_F64: f64 = 0.45;

/// Relative tolerance for `f64` step-boundary comparisons so exact multiples (e.g. `45.0 / 0.45`)
/// never drop the endpoint stamp due to 1-ULP rounding.
const STEP_BOUNDARY_REL_EPS: f64 = 1e-9;

/// Minimum clamped stylus altitude angle in radians (Spec §4.B).
const MIN_ALTITUDE_RAD: f32 = 0.15;

/// Minimum segment length treated as having a valid tangent direction.
const MIN_SEGMENT_LEN_F64: f64 = 1e-6;

/// Fixed-capacity reusable scratch buffer and rotation state for stamp-instanced brushes.
///
/// Pre-allocates the output [`StampInstance`] vector and [`RandomAnglePool`] once so repeated
/// frames perform zero heap reallocations on the hot path. Exceeding `max_stamps` fails cleanly
/// with [`BrushRenderError::BufferTooSmall`] rather than reallocating or silently truncating.
#[derive(Debug)]
pub struct StampBrushScratch {
    instances: Vec<StampInstance>,
    max_stamps: usize,
    angle_pool: RandomAnglePool,
    fluid_angle_rad: f32,
    has_fluid_angle: bool,
}

impl Default for StampBrushScratch {
    fn default() -> Self {
        Self::new()
    }
}

impl StampBrushScratch {
    /// Creates a new stamp scratch buffer with [`DEFAULT_STAMP_CAPACITY`] pre-allocated instances.
    #[must_use]
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_STAMP_CAPACITY)
    }

    /// Creates a new stamp scratch buffer with an explicit fixed capacity of `max_stamps` instances.
    #[must_use]
    pub fn with_capacity(max_stamps: usize) -> Self {
        Self {
            instances: Vec::with_capacity(max_stamps),
            max_stamps,
            angle_pool: RandomAnglePool::new(),
            fluid_angle_rad: 0.0,
            has_fluid_angle: false,
        }
    }

    /// Returns the fixed maximum number of [`StampInstance`] records this scratch buffer can hold.
    #[must_use]
    pub const fn max_capacity(&self) -> usize {
        self.max_stamps
    }

    /// Clears emitted instances and resets transient fluid-rotation state while keeping capacity.
    pub fn clear(&mut self) {
        self.instances.clear();
        self.fluid_angle_rad = 0.0;
        self.has_fluid_angle = false;
    }

    /// Returns the currently buffered stamp instances.
    #[must_use]
    pub fn instances(&self) -> &[StampInstance] {
        &self.instances
    }

    fn try_push_instance(&mut self, instance: StampInstance) -> Result<(), BrushRenderError> {
        if self.instances.len() >= self.max_stamps {
            return Err(BrushRenderError::BufferTooSmall);
        }
        self.instances.push(instance);
        Ok(())
    }
}

/// Linearly interpolates between two angles (in radians) along the shortest signed arc.
///
/// Both inputs are normalized into `[-PI, PI)` in `f64` before differencing so extreme finite
/// values such as `(-f32::MAX, f32::MAX)` never overflow or produce `NaN`.
#[must_use]
pub fn lerp_angle(from_rad: f32, to_rad: f32, t: f32) -> f32 {
    if !from_rad.is_finite() || !to_rad.is_finite() || !t.is_finite() {
        return 0.0;
    }
    let from_norm = (f64::from(from_rad) + PI_F64).rem_euclid(TAU_F64) - PI_F64;
    let to_norm = (f64::from(to_rad) + PI_F64).rem_euclid(TAU_F64) - PI_F64;

    let mut delta = (to_norm - from_norm).rem_euclid(TAU_F64);
    if delta > PI_F64 {
        delta -= TAU_F64;
    }
    let next = from_norm + delta * f64::from(t.clamp(0.0, 1.0));
    let mut wrapped = (next + PI_F64).rem_euclid(TAU_F64) - PI_F64;
    if wrapped <= -PI_F64 {
        wrapped += TAU_F64;
    }
    let out = wrapped as f32;
    if out.is_finite() {
        out
    } else {
        0.0
    }
}

#[inline]
const fn mix_seed_u64(stroke_seed: u64, step_idx: u64, particle_idx: u64) -> u64 {
    let mut z = stroke_seed
        .wrapping_add(step_idx.wrapping_mul(0x9E37_79B9_7F4A_7C15))
        .wrapping_add(particle_idx.wrapping_mul(0xBF58_476D_1CE4_E5B9));
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[inline]
const fn canonical_seed_u16(seed_mix: u64) -> u16 {
    (seed_mix ^ (seed_mix >> 16)) as u16
}

#[inline]
const fn seed_to_usize(stroke_seed: u64) -> usize {
    (stroke_seed ^ (stroke_seed >> 32)) as usize
}

#[inline]
fn finite_or(val: f32, fallback: f32) -> f32 {
    if val.is_finite() {
        val
    } else {
        fallback
    }
}

#[inline]
fn finite_pos(val: f32, fallback: f32) -> f32 {
    if val.is_finite() && val > 0.0 {
        val
    } else {
        fallback
    }
}

#[inline]
fn is_finite_point(pt: &StrokePoint) -> bool {
    pt.x.is_finite() && pt.y.is_finite()
}

/// Interpolated sample evaluated along the polyline at a single stamp step.
#[derive(Copy, Clone, Debug)]
struct StampStepSample {
    x: f32,
    y: f32,
    width: f32,
    force: f32,
    altitude_rad: f32,
    tangent_rad: f32,
}

/// Evaluates the next stamp rotation angle according to Spec §4.A / §4.C.
fn resolve_rotation(
    kind: BrushKind,
    mode: StampRotationMode,
    stroke_seed: u64,
    stamp_idx: usize,
    tangent_rad: f32,
    scratch: &mut StampBrushScratch,
) -> f32 {
    let safe_tangent = finite_or(tangent_rad, 0.0);
    match mode {
        StampRotationMode::Fixed { angle_rad } => finite_or(angle_rad, 0.0),
        StampRotationMode::Random => {
            if kind == BrushKind::GraphitePencil {
                scratch
                    .angle_pool
                    .get(seed_to_usize(stroke_seed), stamp_idx)
            } else {
                scratch.angle_pool.get_wrapping_add(stroke_seed, stamp_idx)
            }
        }
        StampRotationMode::Ahead => safe_tangent,
        StampRotationMode::Period {
            period_steps,
            step_rad,
        } => {
            let period = period_steps.max(1) as usize;
            let phase = stamp_idx % period;
            let raw = (phase as f64) * f64::from(finite_or(step_rad, 0.0));
            let candidate = raw as f32;
            if candidate.is_finite() {
                candidate
            } else {
                let wrapped = raw.rem_euclid(TAU_F64) as f32;
                if wrapped.is_finite() {
                    wrapped
                } else {
                    0.0
                }
            }
        }
        StampRotationMode::Fluid { angular_damping } => {
            let damping = finite_or(angular_damping, 0.8).clamp(0.0, 1.0);
            let blend = 1.0 - damping;
            if scratch.has_fluid_angle {
                scratch.fluid_angle_rad = lerp_angle(scratch.fluid_angle_rad, safe_tangent, blend);
            } else {
                scratch.fluid_angle_rad = safe_tangent;
                scratch.has_fluid_angle = true;
            }
            scratch.fluid_angle_rad
        }
    }
}

/// Emits one or more [`StampInstance`] records at a single arc-length step.
fn emit_step_stamps(
    desc: &BrushDescriptor,
    sample: StampStepSample,
    step_idx: u64,
    stroke_seed: u64,
    w_base: f32,
    scratch: &mut StampBrushScratch,
) -> Result<(), BrushRenderError> {
    let force_c = finite_or(sample.force, 0.5).clamp(0.0, 1.0);
    let cell_opacity = finite_or(desc.cell_opacity, 0.35).clamp(0.0, 1.0);
    let desc_opacity = finite_or(desc.opacity, 1.0).clamp(0.0, 1.0);

    if desc.kind == BrushKind::GraphitePencil {
        let phi = finite_or(sample.altitude_rad, FRAC_PI_2).clamp(MIN_ALTITUDE_RAD, FRAC_PI_2);
        let tau_tilt =
            (1.0 - (phi - MIN_ALTITUDE_RAD) / (FRAC_PI_2 - MIN_ALTITUDE_RAD)).clamp(0.0, 1.0);
        let alt_sens = finite_or(desc.altitude_sensitivity, 0.85).clamp(0.0, 1.0);

        let tilt_pow = det_pow_unit_f64(f64::from(tau_tilt), 1.4) as f32;
        let w_tilt = w_base * (1.0 + 2.8 * alt_sens * tilt_pow);
        // `desc.opacity` is applied once here (default GraphitePencil preset uses `opacity = 1.0`,
        // matching Spec §4.B verbatim) and is never double-modulated into `rgba_packed`.
        let alpha_stamp = (cell_opacity
            * desc_opacity
            * (0.25 + 0.75 * force_c).clamp(0.15, 1.0)
            * (1.0 - 0.45 * tau_tilt))
            .clamp(0.0, 1.0);
        let scatter_radius = 0.35 * w_tilt * (0.35 + 0.65 * tau_tilt);
        let radius = (0.5 * w_tilt).max(0.05);

        let particle_count = 1usize + (2.0 * tau_tilt).floor().clamp(0.0, 2.0) as usize;
        if scratch.instances.len().saturating_add(particle_count) > scratch.max_stamps {
            return Err(BrushRenderError::BufferTooSmall);
        }

        for p in 0..particle_count {
            let seed_mix = mix_seed_u64(stroke_seed, step_idx, p as u64);
            let seed_u16 = canonical_seed_u16(seed_mix);
            let lcg_seed = f64::from(seed_u16) + 0.137;
            let [sx, sy] = deterministic_lcg_scatter_2d(lcg_seed);

            let offset_x = f64::from(sample.x) + f64::from(sx) * f64::from(scatter_radius);
            let offset_y = f64::from(sample.y) + f64::from(sy) * f64::from(scatter_radius);
            let center_x = offset_x.clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32;
            let center_y = offset_y.clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32;

            let stamp_idx = scratch.instances.len();
            let rotation_rad = resolve_rotation(
                desc.kind,
                desc.rotation_mode,
                stroke_seed,
                stamp_idx,
                sample.tangent_rad,
                scratch,
            );
            let texture_slot_and_seed =
                u32::from(desc.texture_atlas_id) | (u32::from(seed_u16) << 16);

            scratch.try_push_instance(StampInstance {
                center: [center_x, center_y],
                size: [radius, radius],
                rotation_rad,
                opacity: alpha_stamp,
                rgba_packed: desc.color_rgba8,
                texture_slot_and_seed,
            })?;
        }
    } else {
        // Watercolor / SoftBrush (Spec §4.C): honor C-ABI fixed vs dynamic width mode.
        let (is_dynamic_width, _, _, _) = desc.resolved_width_params();
        let local_width = if is_dynamic_width && sample.width.is_finite() && sample.width > 0.0 {
            sample.width.clamp(MIN_BRUSH_WIDTH_PT, MAX_BRUSH_WIDTH_PT)
        } else {
            w_base
        };
        let radius = (0.5 * local_width).max(0.05);
        let opacity = if desc.opacity_from_force {
            (cell_opacity * (0.25 + 0.75 * force_c).clamp(0.15, 1.0) * desc_opacity).clamp(0.0, 1.0)
        } else {
            (cell_opacity * desc_opacity).clamp(0.0, 1.0)
        };

        let stamp_idx = usize::try_from(step_idx).unwrap_or(usize::MAX);
        let rotation_rad = resolve_rotation(
            desc.kind,
            desc.rotation_mode,
            stroke_seed,
            stamp_idx,
            sample.tangent_rad,
            scratch,
        );
        let seed_mix = mix_seed_u64(stroke_seed, step_idx, 0);
        let seed_u16 = canonical_seed_u16(seed_mix);
        let texture_slot_and_seed = u32::from(desc.texture_atlas_id) | (u32::from(seed_u16) << 16);

        scratch.try_push_instance(StampInstance {
            center: [sample.x, sample.y],
            size: [radius, radius],
            rotation_rad,
            opacity,
            rgba_packed: desc.color_rgba8,
            texture_slot_and_seed,
        })?;
    }

    Ok(())
}

fn find_initial_tangent(points: &[StrokePoint], first_idx: usize, first_pt: StrokePoint) -> f32 {
    for pt in points.iter().skip(first_idx + 1) {
        if !is_finite_point(pt) {
            continue;
        }
        let dx = f64::from(pt.x) - f64::from(first_pt.x);
        let dy = f64::from(pt.y) - f64::from(first_pt.y);
        if det_hypot_f64(dx, dy) > MIN_SEGMENT_LEN_F64 {
            return det_atan2_f64(dy, dx) as f32;
        }
    }
    0.0
}

fn resolve_step_f64(desc: &BrushDescriptor, w_base: f32) -> f64 {
    let spacing_ratio = resolve_stamp_spacing(desc.stamp_spacing_ratio, desc.kind);
    (f64::from(spacing_ratio) * f64::from(w_base)).max(MIN_STEP_PT_F64)
}

#[derive(Copy, Clone)]
struct StampWalkParams {
    stroke_seed: u64,
    w_base: f32,
    step_f64: f64,
    boundary_eps: f64,
    needs_tangent: bool,
}

#[derive(Copy, Clone)]
struct StampWalkState {
    prev_pt: StrokePoint,
    prev_alt: f32,
    accum_dist: f64,
    step_idx: u64,
}

fn emit_segment_stamps(
    desc: &BrushDescriptor,
    params: StampWalkParams,
    state: &mut StampWalkState,
    cur_pt: StrokePoint,
    scratch: &mut StampBrushScratch,
) -> Result<(), BrushRenderError> {
    let cur_alt = decode_packed_tilt(cur_pt.tilt_packed).0;
    let dx = f64::from(cur_pt.x) - f64::from(state.prev_pt.x);
    let dy = f64::from(cur_pt.y) - f64::from(state.prev_pt.y);
    let seg_len = det_hypot_f64(dx, dy);

    if !seg_len.is_finite() || seg_len <= MIN_SEGMENT_LEN_F64 {
        state.prev_pt = cur_pt;
        state.prev_alt = cur_alt;
        return Ok(());
    }

    let tangent = if params.needs_tangent {
        det_atan2_f64(dy, dx) as f32
    } else {
        0.0
    };
    let seg_end = state.accum_dist + seg_len;
    if !seg_end.is_finite() {
        return Err(BrushRenderError::BufferTooSmall);
    }

    let remaining_slots = scratch.max_stamps.saturating_sub(scratch.instances.len()) as f64;
    let total_steps_est = ((seg_end + params.boundary_eps) / params.step_f64).floor();
    if !total_steps_est.is_finite()
        || total_steps_est - (state.step_idx.saturating_sub(1) as f64) > remaining_slots
    {
        return Err(BrushRenderError::BufferTooSmall);
    }

    let prev_force = f64::from(finite_or(state.prev_pt.force, 0.5).clamp(0.0, 1.0));
    let cur_force = f64::from(finite_or(cur_pt.force, 0.5).clamp(0.0, 1.0));
    let prev_w = f64::from(finite_pos(state.prev_pt.width, params.w_base));
    let cur_w = f64::from(finite_pos(cur_pt.width, params.w_base));

    loop {
        let next_step_dist = (state.step_idx as f64) * params.step_f64;
        if next_step_dist > seg_end + params.boundary_eps {
            break;
        }
        let t = ((next_step_dist - state.accum_dist) / seg_len).clamp(0.0, 1.0);
        let sample = StampStepSample {
            x: (f64::from(state.prev_pt.x) + dx * t) as f32,
            y: (f64::from(state.prev_pt.y) + dy * t) as f32,
            width: (prev_w + (cur_w - prev_w) * t) as f32,
            force: (prev_force + (cur_force - prev_force) * t) as f32,
            altitude_rad: (f64::from(state.prev_alt)
                + (f64::from(cur_alt) - f64::from(state.prev_alt)) * t)
                as f32,
            tangent_rad: tangent,
        };
        emit_step_stamps(
            desc,
            sample,
            state.step_idx,
            params.stroke_seed,
            params.w_base,
            scratch,
        )?;
        state.step_idx = state
            .step_idx
            .checked_add(1)
            .ok_or(BrushRenderError::BufferTooSmall)?;
    }

    state.accum_dist = seg_end;
    state.prev_pt = cur_pt;
    state.prev_alt = cur_alt;
    Ok(())
}

/// Renders a stamp-instanced brush (`GraphitePencil`, `Watercolor`, or `SoftBrush`) into `scratch`.
///
/// Guarantees fixed-capacity zero reallocation (returning [`BrushRenderError::BufferTooSmall`] on
/// overflow), zero platform-libm transcendental calls, bit-exact determinism for identical
/// `(desc, points, stroke_seed)` inputs, zero `NaN`/`Inf` outputs, and `no_buildup == true` for
/// [`BrushKind::Watercolor`].
pub fn render_stamp_brush<'a>(
    desc: &BrushDescriptor,
    points: &[StrokePoint],
    stroke_seed: u64,
    scratch: &'a mut StampBrushScratch,
) -> Result<BrushRenderOutput<'a>, BrushRenderError> {
    scratch.clear();

    let no_buildup = desc.kind == BrushKind::Watercolor
        || desc.capabilities.contains(BrushCapabilities::NO_BUILDUP);
    let atlas_id = desc.texture_atlas_id;

    let Some((first_idx, first_pt)) = points.iter().enumerate().find(|(_, p)| is_finite_point(p))
    else {
        return Ok(BrushRenderOutput::Stamps {
            instances: &scratch.instances,
            no_buildup,
            atlas_id,
        });
    };

    let w_base = finite_pos(desc.base_width_pt, 4.0).clamp(MIN_BRUSH_WIDTH_PT, MAX_BRUSH_WIDTH_PT);
    let step_f64 = resolve_step_f64(desc, w_base);
    let params = StampWalkParams {
        stroke_seed,
        w_base,
        step_f64,
        boundary_eps: step_f64 * STEP_BOUNDARY_REL_EPS,
        needs_tangent: matches!(
            desc.rotation_mode,
            StampRotationMode::Ahead | StampRotationMode::Fluid { .. }
        ),
    };
    let initial_tangent = if params.needs_tangent {
        find_initial_tangent(points, first_idx, *first_pt)
    } else {
        0.0
    };

    let first_alt = decode_packed_tilt(first_pt.tilt_packed).0;
    emit_step_stamps(
        desc,
        StampStepSample {
            x: first_pt.x,
            y: first_pt.y,
            width: first_pt.width,
            force: first_pt.force,
            altitude_rad: first_alt,
            tangent_rad: initial_tangent,
        },
        0,
        stroke_seed,
        w_base,
        scratch,
    )?;

    let mut state = StampWalkState {
        prev_pt: *first_pt,
        prev_alt: first_alt,
        accum_dist: 0.0,
        step_idx: 1,
    };

    for pt in points.iter().skip(first_idx + 1) {
        if !is_finite_point(pt) {
            continue;
        }
        emit_segment_stamps(desc, params, &mut state, *pt, scratch)?;
    }

    Ok(BrushRenderOutput::Stamps {
        instances: &scratch.instances,
        no_buildup,
        atlas_id,
    })
}

#[cfg(test)]
mod tests {
    use core::f32::consts::PI;

    use super::*;

    #[test]
    fn lerp_angle_takes_shortest_arc_and_handles_extreme_f32() {
        let mid_pos = lerp_angle(3.0, -3.0, 0.5);
        assert!(
            (mid_pos.abs() - PI).abs() < 1e-4,
            "expected shortest arc through +/-PI, got {mid_pos}"
        );

        let mid_neg = lerp_angle(-3.0, 3.0, 0.5);
        assert!(
            (mid_neg.abs() - PI).abs() < 1e-4,
            "expected shortest arc through +/-PI, got {mid_neg}"
        );

        let quarter = lerp_angle(0.0, FRAC_PI_2, 0.25);
        assert!((quarter - FRAC_PI_2 * 0.25).abs() < 1e-5);

        assert!(lerp_angle(f32::NAN, 1.0, 0.5).abs() < 1e-6);

        let extreme = lerp_angle(-f32::MAX, f32::MAX, 0.5);
        assert!(extreme.is_finite());
        assert!((-PI..=PI).contains(&extreme));
    }

    #[test]
    fn empty_and_nan_points_are_panic_and_nan_free() {
        let desc = BrushDescriptor::preset(BrushKind::GraphitePencil);
        let mut scratch = StampBrushScratch::new();

        let mut empty_matched = false;
        if let Ok(BrushRenderOutput::Stamps { instances, .. }) =
            render_stamp_brush(&desc, &[], 1, &mut scratch)
        {
            empty_matched = true;
            assert_eq!(instances, []);
        }
        assert!(empty_matched, "expected Stamps for empty input");

        let bad_points = [
            StrokePoint {
                x: f32::NAN,
                y: 0.0,
                ..StrokePoint::default()
            },
            StrokePoint {
                x: 10.0,
                y: 20.0,
                width: f32::NAN,
                force: f32::INFINITY,
                tilt_packed: 0,
                dt_micros: 0,
            },
        ];
        let mut bad_matched = false;
        if let Ok(BrushRenderOutput::Stamps { instances, .. }) =
            render_stamp_brush(&desc, &bad_points, 9, &mut scratch)
        {
            bad_matched = true;
            assert_ne!(instances, []);
            for s in instances {
                assert!(s.center[0].is_finite() && s.center[1].is_finite());
                assert!(s.size[0].is_finite() && s.size[1].is_finite());
                assert!(s.rotation_rad.is_finite());
                assert!(s.opacity.is_finite());
            }
        }
        assert!(bad_matched, "expected Stamps for bad input");
    }

    #[test]
    fn buffer_too_small_and_f64_step_boundary_work() {
        let mut desc = BrushDescriptor::preset(BrushKind::GraphitePencil);
        desc.base_width_pt = 2.0;
        desc.stamp_spacing_ratio = 0.18;
        desc.altitude_sensitivity = f32::MAX;

        let pts = [
            StrokePoint {
                x: 0.0,
                y: 0.0,
                width: 2.0,
                force: 0.5,
                tilt_packed: ink_math::width::pack_tilt(FRAC_PI_2, 0.0, 0.0),
                dt_micros: 0,
            },
            StrokePoint {
                x: 45.0,
                y: 0.0,
                width: 2.0,
                force: 0.5,
                tilt_packed: ink_math::width::pack_tilt(FRAC_PI_2, 0.0, 0.0),
                dt_micros: 4_166,
            },
        ];

        let mut small = StampBrushScratch::with_capacity(50);
        let err = render_stamp_brush(&desc, &pts, 7, &mut small);
        assert_eq!(err.err(), Some(BrushRenderError::BufferTooSmall));

        let mut fit = StampBrushScratch::with_capacity(128);
        let ok = render_stamp_brush(&desc, &pts, 7, &mut fit);
        let mut count = 0usize;
        if let Ok(BrushRenderOutput::Stamps { instances, .. }) = ok {
            count = instances.len();
            for s in instances {
                assert!(s.size[0].is_finite() && s.size[1].is_finite());
            }
        }
        assert_eq!(count, 101);
    }
}
