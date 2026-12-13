//! Ephemeral laser pointer trail state and zero-allocation TTL renderer (Spec §4.E).
//!
//! Laser pointer strokes are strictly transient (`is_persistent() == false`,
//! `BrushCapabilities::EPHEMERAL_TTL`) and are NEVER committed to the document model or Undo stack.
//! Uses pure IEEE-754 deterministic math (zero platform-libm transcendental calls).

use ink_contracts::{pack_premul_rgba8, unpack_premul_rgba8, InkRibbonVertex};
use ink_math::FixedRing;

use crate::descriptor::{
    BrushDescriptor, BrushRenderOutput, MAX_BRUSH_WIDTH_PT, MIN_BRUSH_WIDTH_PT,
};
use crate::scatter::{det_hypot_f64, det_pow_unit_f64};

/// Fixed ring-buffer capacity for ephemeral laser trail samples (Spec §4.E).
pub const LASER_RING_CAPACITY: usize = 512;

/// Minimum allowed laser trail fade-out duration in milliseconds (`0.5 s`).
pub const LASER_MIN_DURATION_MS: u32 = 500;

/// Maximum allowed laser trail fade-out duration in milliseconds (`5.0 s`).
pub const LASER_MAX_DURATION_MS: u32 = 5000;

/// Vertex flag bit (`bit 3`) identifying laser trail geometry per `docs/CONTRACTS.md` §2.3.
const VERTEX_FLAG_LASER: u32 = 1 << 3;

/// Minimum spatial separation (pt) between consecutive emitted trail samples.
const MIN_TRAIL_SEGMENT_LEN: f64 = 1e-6;

/// Cosine threshold below which sharp reversals (`> 120°`, including `180°` U-turns) split the
/// laser trail into a fresh disconnected ribbon strip so normals never invert into CW bowties.
const HAIRPIN_DOT_THRESHOLD: f64 = -0.5;

/// Minimum positive 2D cross product (`2 * area`) required to emit a CCW triangle.
const MIN_CCW_CROSS: f64 = 1e-9;

/// Single timestamped laser pointer position stored inside [`EphemeralLaserState`].
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct LaserSample {
    /// Page-space X coordinate in PDF points.
    pub x: f32,
    /// Page-space Y coordinate in PDF points.
    pub y: f32,
    /// Monotonic birth timestamp in seconds.
    pub born_sec: f64,
}

/// Zero-allocation transient laser pointer state backed by a fixed 512-sample ring buffer.
///
/// Pre-allocates its ribbon vertex (`4 * CAPACITY` to accommodate hairpin strip splits) and
/// triangle index (`6 * CAPACITY`) scratch buffers once at construction so 120 Hz / 240 Hz `push`,
/// `tick`, and `render` calls perform zero heap allocations.
#[derive(Debug)]
pub struct EphemeralLaserState {
    samples: FixedRing<LaserSample, LASER_RING_CAPACITY>,
    vertices: Vec<InkRibbonVertex>,
    indices: Vec<u32>,
}

impl Default for EphemeralLaserState {
    fn default() -> Self {
        Self::new()
    }
}

impl EphemeralLaserState {
    /// Creates an empty laser state with pre-allocated ribbon buffers sized for [`LASER_RING_CAPACITY`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            samples: FixedRing::new(),
            vertices: Vec::with_capacity(LASER_RING_CAPACITY * 4),
            indices: Vec::with_capacity(LASER_RING_CAPACITY * 6),
        }
    }

    /// Removes all stored samples and clears output buffers while preserving allocated capacity.
    pub fn clear(&mut self) {
        self.samples.clear();
        self.vertices.clear();
        self.indices.clear();
    }

    /// Returns the number of live samples currently held in the ring buffer.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.samples.len()
    }

    /// Returns `true` when no live laser samples remain.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// Appends a new laser pointer sample at `(x, y)` born at `now_sec`.
    ///
    /// Silently ignores non-finite (`NaN` / `±Inf`) coordinates or timestamps, and rejects
    /// out-of-order decreasing timestamps (`now_sec < last.born_sec`) so the FIFO ring stays
    /// monotonically ordered for exact TTL pruning.
    ///
    /// When the fixed 512-sample ring is full, performs an in-place zero-allocation 2× decimation
    /// of the oldest 256 samples (preserving `index 0` and all newest 256 samples at full 240 Hz
    /// resolution) so continuous 240 Hz strokes retain their full `5000 ms` TTL tail without
    /// premature eviction.
    pub fn push(&mut self, x: f32, y: f32, now_sec: f64) {
        if !x.is_finite() || !y.is_finite() || !now_sec.is_finite() {
            return;
        }
        if let Some(last) = self.samples.last() {
            if now_sec < last.born_sec {
                return;
            }
        }
        if self.samples.is_full() {
            self.compact_oldest_half();
        }
        let _ = self.samples.push_overwrite(LaserSample {
            x,
            y,
            born_sec: now_sec,
        });
    }

    fn compact_oldest_half(&mut self) {
        const HALF: usize = LASER_RING_CAPACITY / 2;
        const DECIMATED_OLD: usize = HALF / 2;
        const COMPACTED_LEN: usize = DECIMATED_OLD + HALF;

        let mut kept = FixedRing::<LaserSample, COMPACTED_LEN>::new();
        for i in (0..HALF).step_by(2) {
            if let Some(sample) = self.samples.get(i).copied() {
                let _ = kept.push_overwrite(sample);
            }
        }
        for i in HALF..LASER_RING_CAPACITY {
            if let Some(sample) = self.samples.get(i).copied() {
                let _ = kept.push_overwrite(sample);
            }
        }
        self.samples.clear();
        while let Some(sample) = kept.pop_front() {
            let _ = self.samples.push_overwrite(sample);
        }
    }

    /// Prunes expired samples whose age (`now_sec - born_sec`) exceeds `duration_ms`
    /// clamped to `[LASER_MIN_DURATION_MS, LASER_MAX_DURATION_MS]`.
    pub fn tick(&mut self, now_sec: f64, duration_ms: u32) {
        if !now_sec.is_finite() {
            return;
        }
        let clamped_ms = duration_ms.clamp(LASER_MIN_DURATION_MS, LASER_MAX_DURATION_MS);
        let duration_sec = f64::from(clamped_ms) * 1e-3;
        while let Some(front) = self.samples.first() {
            if now_sec - front.born_sec > duration_sec {
                let _ = self.samples.pop_front();
            } else {
                break;
            }
        }
    }

    /// Advances TTL decay to `now_sec` and renders the current laser head and optional fading tail.
    ///
    /// - When `desc.laser_has_tail` is `true`, emits a tapered CCW ribbon with
    ///   `w(eta) = W * eta^0.8` and `alpha(eta) = eta^1.5`, splitting cleanly on sharp U-turns.
    /// - When `desc.laser_has_tail` is `false` (`NoTail` / Dot mode), emits an empty trail and
    ///   returns only the glowing `head_center`, `core_radius_pt = 0.45 * W`, and
    ///   `halo_radius_pt = 1.6 * W`.
    #[must_use]
    pub fn render<'a>(&'a mut self, desc: &BrushDescriptor, now_sec: f64) -> BrushRenderOutput<'a> {
        self.vertices.clear();
        self.indices.clear();

        if !now_sec.is_finite() {
            return BrushRenderOutput::EphemeralLaser {
                trail_vertices: &self.vertices,
                trail_indices: &self.indices,
                head_center: [0.0, 0.0],
                core_radius_pt: 0.0,
                halo_radius_pt: 0.0,
            };
        }

        self.tick(now_sec, desc.laser_duration_ms);

        let Some(head) = self.samples.last().copied() else {
            return BrushRenderOutput::EphemeralLaser {
                trail_vertices: &self.vertices,
                trail_indices: &self.indices,
                head_center: [0.0, 0.0],
                core_radius_pt: 0.0,
                halo_radius_pt: 0.0,
            };
        };

        let w_base = if desc.base_width_pt.is_finite() && desc.base_width_pt > 0.0 {
            desc.base_width_pt
                .clamp(MIN_BRUSH_WIDTH_PT, MAX_BRUSH_WIDTH_PT)
        } else {
            4.0
        };
        let head_center = [head.x, head.y];
        let core_radius_pt = 0.45 * w_base;
        let halo_radius_pt = 1.6 * w_base;

        if !desc.laser_has_tail || self.samples.len() < 2 {
            return BrushRenderOutput::EphemeralLaser {
                trail_vertices: &self.vertices,
                trail_indices: &self.indices,
                head_center,
                core_radius_pt,
                halo_radius_pt,
            };
        }

        self.build_trail_ribbon(desc, now_sec, w_base);

        BrushRenderOutput::EphemeralLaser {
            trail_vertices: &self.vertices,
            trail_indices: &self.indices,
            head_center,
            core_radius_pt,
            halo_radius_pt,
        }
    }

    fn build_trail_ribbon(&mut self, desc: &BrushDescriptor, now_sec: f64, w_base: f32) {
        let clamped_ms = desc
            .laser_duration_ms
            .clamp(LASER_MIN_DURATION_MS, LASER_MAX_DURATION_MS);
        let duration_sec = f64::from(clamped_ms) * 1e-3;
        let desc_opacity = if desc.opacity.is_finite() {
            desc.opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let base_rgba = unpack_premul_rgba8(desc.color_rgba8);

        let count = self.samples.len();
        let mut prev_pos: Option<[f32; 2]> = None;
        let mut prev_tangent = [1.0_f64, 0.0_f64];
        let mut prev_pair_base: Option<u32> = None;
        let mut arc_length_f64 = 0.0_f64;

        let mut idx = 0_usize;
        while idx < count {
            let Some(mut sample) = self.samples.get(idx).copied() else {
                break;
            };

            // Collapse consecutive stationary dwell samples at the same position, preserving the
            // newest `born_sec` so movement after a pause begins with fresh eta^0.8 / eta^1.5.
            let mut next_idx = idx + 1;
            while next_idx < count {
                let Some(cand) = self.samples.get(next_idx).copied() else {
                    break;
                };
                let dx = f64::from(cand.x) - f64::from(sample.x);
                let dy = f64::from(cand.y) - f64::from(sample.y);
                if det_hypot_f64(dx, dy) <= MIN_TRAIL_SEGMENT_LEN {
                    sample.born_sec = cand.born_sec;
                    next_idx += 1;
                } else {
                    break;
                }
            }

            let back_tangent = if let Some([px, py]) = prev_pos {
                let dx = f64::from(sample.x) - f64::from(px);
                let dy = f64::from(sample.y) - f64::from(py);
                let seg_len = det_hypot_f64(dx, dy);
                if !seg_len.is_finite() || seg_len <= MIN_TRAIL_SEGMENT_LEN {
                    idx = next_idx;
                    continue;
                }
                arc_length_f64 += seg_len;
                Some([dx / seg_len, dy / seg_len])
            } else {
                None
            };

            let fwd_tangent = self.forward_tangent(next_idx - 1, sample);
            prev_pos = Some([sample.x, sample.y]);

            let style = eval_sample_style(
                sample,
                now_sec,
                duration_sec,
                w_base,
                desc_opacity,
                base_rgba,
                arc_length_f64,
            );

            // Split the ribbon strip on sharp reversals (> 120°, including 180° U-turns) so
            // left/right normals never invert across a quad into CW bowtie triangles.
            if let (Some(tb), Some(tf)) = (back_tangent, fwd_tangent) {
                let [bx, by] = tb;
                let [fx, fy] = tf;
                if bx * fx + by * fy < HAIRPIN_DOT_THRESHOLD {
                    if let Some(end_base) = self.push_vertex_pair(sample, tb, style) {
                        if let Some(prev_base) = prev_pair_base {
                            self.push_ccw_quad(prev_base, end_base);
                        }
                    }
                    prev_pair_base = self.push_vertex_pair(sample, tf, style);
                    prev_tangent = tf;
                    idx = next_idx;
                    continue;
                }
            }

            let tangent = combine_tangents(back_tangent, fwd_tangent, prev_tangent);
            prev_tangent = tangent;

            if let Some(cur_base) = self.push_vertex_pair(sample, tangent, style) {
                if let Some(prev_base) = prev_pair_base {
                    self.push_ccw_quad(prev_base, cur_base);
                }
                prev_pair_base = Some(cur_base);
            } else {
                prev_pair_base = None;
            }
            idx = next_idx;
        }

        if self.indices.is_empty() {
            self.vertices.clear();
        }
    }

    fn push_vertex_pair(
        &mut self,
        sample: LaserSample,
        tangent: [f64; 2],
        style: TrailSampleStyle,
    ) -> Option<u32> {
        let [tx, ty] = tangent;
        let nx = -ty;
        let ny = tx;
        let half_w = f64::from(style.half_w);

        let lx = (f64::from(sample.x) + nx * half_w) as f32;
        let ly = (f64::from(sample.y) + ny * half_w) as f32;
        let rx = (f64::from(sample.x) - nx * half_w) as f32;
        let ry = (f64::from(sample.y) - ny * half_w) as f32;

        if !lx.is_finite() || !ly.is_finite() || !rx.is_finite() || !ry.is_finite() {
            return None;
        }
        let base = u32::try_from(self.vertices.len()).ok()?;
        self.vertices.push(InkRibbonVertex {
            pos: [lx, ly],
            rgba_packed: style.rgba_packed,
            edge_dist: -1.0,
            arc_length: style.arc_length,
            flags: VERTEX_FLAG_LASER,
        });
        self.vertices.push(InkRibbonVertex {
            pos: [rx, ry],
            rgba_packed: style.rgba_packed,
            edge_dist: 1.0,
            arc_length: style.arc_length,
            flags: VERTEX_FLAG_LASER,
        });
        Some(base)
    }

    fn push_ccw_quad(&mut self, prev_base: u32, cur_base: u32) {
        let p_left = prev_base as usize;
        let p_right = (prev_base + 1) as usize;
        let c_left = cur_base as usize;
        let c_right = (cur_base + 1) as usize;

        let (Some(vl0), Some(vr0), Some(vl1), Some(vr1)) = (
            self.vertices.get(p_left),
            self.vertices.get(p_right),
            self.vertices.get(c_left),
            self.vertices.get(c_right),
        ) else {
            return;
        };

        let a1 = vr0.pos;
        let b1 = vr1.pos;
        let c1 = vl1.pos;
        if tri_cross_f64(a1, b1, c1) > MIN_CCW_CROSS {
            self.indices.push(prev_base + 1);
            self.indices.push(cur_base + 1);
            self.indices.push(cur_base);
        }

        let a2 = vr0.pos;
        let b2 = vl1.pos;
        let c2 = vl0.pos;
        if tri_cross_f64(a2, b2, c2) > MIN_CCW_CROSS {
            self.indices.push(prev_base + 1);
            self.indices.push(cur_base);
            self.indices.push(prev_base);
        }
    }

    fn forward_tangent(&self, index: usize, sample: LaserSample) -> Option<[f64; 2]> {
        let count = self.samples.len();
        for j in (index + 1)..count {
            let next = self.samples.get(j).copied()?;
            let dx = f64::from(next.x) - f64::from(sample.x);
            let dy = f64::from(next.y) - f64::from(sample.y);
            let seg_len = det_hypot_f64(dx, dy);
            if seg_len.is_finite() && seg_len > MIN_TRAIL_SEGMENT_LEN {
                return Some([dx / seg_len, dy / seg_len]);
            }
        }
        None
    }
}

#[derive(Copy, Clone, Debug)]
struct TrailSampleStyle {
    half_w: f32,
    rgba_packed: u32,
    arc_length: f32,
}

fn eval_sample_style(
    sample: LaserSample,
    now_sec: f64,
    duration_sec: f64,
    w_base: f32,
    desc_opacity: f32,
    base_rgba: [u8; 4],
    arc_length_f64: f64,
) -> TrailSampleStyle {
    let [base_r, base_g, base_b, base_a] = base_rgba;
    let age = (now_sec - sample.born_sec).clamp(0.0, duration_sec);
    let eta = (1.0 - age / duration_sec).clamp(0.0, 1.0);
    let half_w = (0.5 * f64::from(w_base) * det_pow_unit_f64(eta, 0.8)) as f32;
    let alpha = (eta * eta.sqrt() * f64::from(desc_opacity)).clamp(0.0, 1.0);
    let rgba_packed = pack_premul_rgba8(
        scale_channel(base_r, alpha),
        scale_channel(base_g, alpha),
        scale_channel(base_b, alpha),
        scale_channel(base_a, alpha),
    );
    let arc_length = arc_length_f64.clamp(0.0, f64::from(f32::MAX)) as f32;
    TrailSampleStyle {
        half_w,
        rgba_packed,
        arc_length,
    }
}

#[inline]
fn tri_cross_f64(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f64 {
    let [ax, ay] = a;
    let [bx, by] = b;
    let [cx, cy] = c;
    (f64::from(bx) - f64::from(ax)) * (f64::from(cy) - f64::from(ay))
        - (f64::from(by) - f64::from(ay)) * (f64::from(cx) - f64::from(ax))
}

#[inline]
fn combine_tangents(
    back_tangent: Option<[f64; 2]>,
    fwd_tangent: Option<[f64; 2]>,
    fallback: [f64; 2],
) -> [f64; 2] {
    match (back_tangent, fwd_tangent) {
        (Some([bx, by]), Some([fx, fy])) => {
            let sx = bx + fx;
            let sy = by + fy;
            let len = det_hypot_f64(sx, sy);
            if len > MIN_TRAIL_SEGMENT_LEN {
                [sx / len, sy / len]
            } else {
                [fx, fy]
            }
        }
        (None, Some(tf)) => tf,
        (Some(tb), None) => tb,
        (None, None) => fallback,
    }
}

#[inline]
fn scale_channel(channel: u8, alpha: f64) -> u8 {
    (f64::from(channel) * alpha + 0.5).clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::descriptor::BrushKind;

    #[test]
    fn laser_tail_winding_is_ccw_and_tapers_with_age() {
        let mut desc = BrushDescriptor::preset(BrushKind::LaserPointer);
        desc.base_width_pt = 8.0;
        desc.laser_has_tail = true;
        desc.laser_duration_ms = 1000;
        desc.opacity = 1.0;

        let mut state = EphemeralLaserState::new();
        state.push(0.0, 0.0, 10.0);
        state.push(20.0, 0.0, 10.4);
        state.push(40.0, 0.0, 10.8);

        let mut matched = false;
        if let BrushRenderOutput::EphemeralLaser {
            trail_vertices,
            trail_indices,
            ..
        } = state.render(&desc, 10.9)
        {
            matched = true;
            assert_eq!(trail_vertices.len(), 6);
            assert_eq!(trail_indices.len(), 12);

            let old_w = (trail_vertices[0].pos[1] - trail_vertices[1].pos[1]).abs();
            let new_w = (trail_vertices[4].pos[1] - trail_vertices[5].pos[1]).abs();
            assert!(
                new_w > old_w,
                "newer width {new_w} must exceed older {old_w}"
            );

            let old_a = unpack_premul_rgba8(trail_vertices[0].rgba_packed)[3];
            let new_a = unpack_premul_rgba8(trail_vertices[4].rgba_packed)[3];
            assert!(
                new_a > old_a,
                "newer alpha {new_a} must exceed older {old_a}"
            );

            let (tris, rem) = trail_indices.as_chunks::<3>();
            assert_eq!(rem, []);
            for tri in tris {
                let a = trail_vertices[tri[0] as usize].pos;
                let b = trail_vertices[tri[1] as usize].pos;
                let c = trail_vertices[tri[2] as usize].pos;
                assert!(tri_cross_f64(a, b, c) > 0.0);
            }
        }
        assert!(matched, "expected EphemeralLaser output");
    }

    #[test]
    fn stationary_laser_emits_dot_without_degenerate_trail() {
        let mut desc = BrushDescriptor::preset(BrushKind::LaserPointer);
        desc.base_width_pt = 5.0;
        desc.laser_has_tail = true;

        let mut state = EphemeralLaserState::new();
        state.push(12.0, 34.0, 1.0);
        state.push(12.0, 34.0, 1.1);
        state.push(12.0, 34.0, 1.2);

        let mut matched = false;
        if let BrushRenderOutput::EphemeralLaser {
            trail_vertices,
            trail_indices,
            head_center,
            core_radius_pt,
            halo_radius_pt,
        } = state.render(&desc, 1.25)
        {
            matched = true;
            assert_eq!(trail_vertices, []);
            assert_eq!(trail_indices, []);
            assert_eq!(head_center, [12.0, 34.0]);
            assert!((core_radius_pt - 2.25).abs() < 1e-5);
            assert!((halo_radius_pt - 8.0).abs() < 1e-5);
        }
        assert!(matched, "expected EphemeralLaser output");
    }

    #[test]
    fn laser_rejects_decreasing_timestamps_and_splits_u_turn_ccw() {
        let mut desc = BrushDescriptor::preset(BrushKind::LaserPointer);
        desc.base_width_pt = 6.0;
        desc.laser_has_tail = true;
        desc.laser_duration_ms = 1000;

        let mut state = EphemeralLaserState::new();
        state.push(0.0, 0.0, 10.0);
        state.push(999.0, 999.0, 8.0);
        state.push(20.0, 0.0, 10.1);
        state.push(0.0, 0.0, 10.2);
        assert_eq!(state.len(), 3);

        let mut matched = false;
        if let BrushRenderOutput::EphemeralLaser {
            trail_vertices,
            trail_indices,
            ..
        } = state.render(&desc, 10.3)
        {
            matched = true;
            assert_eq!(trail_indices.len(), 12);
            let (tris, rem) = trail_indices.as_chunks::<3>();
            assert_eq!(rem, []);
            for tri in tris {
                let a = trail_vertices[tri[0] as usize].pos;
                let b = trail_vertices[tri[1] as usize].pos;
                let c = trail_vertices[tri[2] as usize].pos;
                assert!(
                    tri_cross_f64(a, b, c) > 0.0,
                    "U-turn triangle must remain strictly CCW"
                );
            }
        }
        assert!(matched);
    }

    #[test]
    fn laser_5s_240hz_compacts_oldest_half_and_preserves_full_ttl_tail() {
        let mut state = EphemeralLaserState::new();
        for i in 0..1200_u32 {
            let t = f64::from(i) / 240.0;
            state.push(i as f32 * 0.5, 10.0, t);
        }
        assert!(state.len() <= LASER_RING_CAPACITY);
        assert!(state.len() >= LASER_RING_CAPACITY / 2);

        // Oldest sample t=0.0 must survive compaction over the full 5s (1200-sample) stream.
        let mut desc = BrushDescriptor::preset(BrushKind::LaserPointer);
        desc.base_width_pt = 6.0;
        desc.laser_has_tail = true;
        desc.laser_duration_ms = 5000;

        let mut start_x = f32::INFINITY;
        if let BrushRenderOutput::EphemeralLaser {
            trail_vertices,
            trail_indices,
            ..
        } = state.render(&desc, 4.996)
        {
            assert_ne!(trail_vertices, []);
            assert_ne!(trail_indices, []);
            start_x = trail_vertices[0].pos[0];
        }
        assert!(
            start_x.abs() < 1.0,
            "t=0.0 tail origin should be preserved across 5s 240Hz compaction (start_x={start_x})"
        );

        // At t = 5.1 s, oldest samples (born < 0.1 s) are pruned cleanly.
        state.tick(5.1, 5000);
        assert!(!state.is_empty());
        // At t = 10.1 s (t_last + 5.1 s), all samples are pruned completely.
        state.tick(10.1, 5000);
        assert!(state.is_empty());
    }
}
