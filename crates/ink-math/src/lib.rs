//! `InkForge` signal processing, smoothing, dynamic width, 3D RDP, and ribbon tessellation.
//!
//! Owned by Dev A (Imran). See `docs/specs/01_ink_math_signal_processing.md` (`T-001`..`T-006`).

#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used)
)]

use ink_contracts::{pack_premul_rgba8, InkRibbonVertex, InkVertex, RawTouchSample};

/// Maximum permitted spatial width derivative (`|dw/ds| <= 0.3 pt/pt`).
pub const MAX_WIDTH_DERIVATIVE: f32 = 0.3;

/// Clamps the next stroke width based on arc-length step `ds` to prevent abrupt thickness spikes.
#[must_use]
pub fn clamp_width_derivative(prev_width: f32, target_width: f32, ds: f32) -> f32 {
    let max_delta = (ds.max(0.0)) * MAX_WIDTH_DERIVATIVE;
    let delta = (target_width - prev_width).clamp(-max_delta, max_delta);
    prev_width + delta
}

/// Minimal Day-1 placeholder pipeline proving end-to-end sample -> 56 B `InkVertex` flow.
/// Replaced by full 3-channel `fit`/`window` + 3D RDP + Bézier ribbon in `T-002`..`T-005`.
pub fn passthrough_tessellate(samples: &[RawTouchSample], out: &mut [InkVertex]) -> usize {
    let count = samples.len().min(out.len());
    for (sample, vertex) in samples.iter().zip(out.iter_mut()).take(count) {
        *vertex = InkVertex {
            pos: [sample.x, sample.y],
            normal: [0.0, 1.0],
            uv: [0.0, 0.0],
            color: [0.0, 0.0, 0.0, 1.0],
            width: 2.0,
            arc_length: 0.0,
            edge_aa: 0.0,
            brush_flags: 0,
        };
    }
    count
}

/// Minimal Day-1 placeholder pipeline proving sample -> lightweight 24 B `InkRibbonVertex` flow.
pub fn passthrough_tessellate_ribbon(
    samples: &[RawTouchSample],
    out: &mut [InkRibbonVertex],
) -> usize {
    let count = samples.len().min(out.len());
    for (sample, vertex) in samples.iter().zip(out.iter_mut()).take(count) {
        *vertex = InkRibbonVertex {
            pos: [sample.x, sample.y],
            rgba_packed: pack_premul_rgba8(0, 0, 0, 255),
            edge_dist: 0.0,
            arc_length: 0.0,
            flags: 0,
        };
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_derivative_respects_bound() {
        let clamped = clamp_width_derivative(2.0, 10.0, 10.0);
        assert!((clamped - 5.0).abs() < 1e-5);
    }

    #[test]
    fn passthrough_writes_bounded_vertices() {
        let samples = [
            RawTouchSample {
                x: 1.0,
                y: 2.0,
                ..RawTouchSample::default()
            },
            RawTouchSample {
                x: 3.0,
                y: 4.0,
                ..RawTouchSample::default()
            },
        ];
        let mut out = [InkVertex::default(); 1];
        let written = passthrough_tessellate(&samples, &mut out);
        assert_eq!(written, 1);
        assert_eq!(out[0].pos, [1.0, 2.0]);
    }
}
