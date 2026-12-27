//! `InkForge` signal processing, smoothing, dynamic width, 3D RDP, and ribbon tessellation.
//!
//! Owned by Dev A (Imran). See `docs/specs/01_ink_math_signal_processing.md` (`T-001`..`T-006`).

#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used)
)]
#![deny(clippy::panic)]
#![warn(missing_docs)]

use core::fmt;
use core::mem::{align_of, offset_of, size_of};

pub mod arena;
pub mod clean;
pub mod geometry;
pub mod options;
pub mod pipeline;
pub mod recording;
pub mod simplify;
pub mod vec2;
pub mod width;

pub use arena::{ChunkBuffer, FixedRing, HotPathScratch, ScratchSlab};
pub use clean::{CleanOutputSlice, CleanStage};
pub use geometry::{OutlineDebugTrace, RibbonTessellator, RibbonVertexFrame, StrokeMeshCounts};
pub use ink_contracts::{
    BrushConfigC, CleanSample, EraserSplitDescriptorC, InkRibbonVertex, InkVertex, RawTouchSample,
    StampInstance, StrokePatchHeader, StrokePoint,
};
pub use options::{
    CapStyle, CentreLineCurve, CentreLineOptions, CleanOptions, FoldRule, InkPipelineOptions,
    OneEuroParams, OutlineOptions, PositionSmoothing, ScalarSmoothing, SimplifyOptions,
    WidthOptions, ZoomRule,
};
pub use pipeline::{LiveStrokePipeline, PipelineState, SamplePushResult};
pub use recording::{
    ablation_scenarios, generate_synthetic_suite, load_recording_csv, load_recording_json,
    replay_recording, report_to_json, run_ablation_matrix, run_ablation_matrix_detailed,
    save_recording_csv, save_recording_json, AblationScenario, CsvStrokeRow, PipelineBenchReport,
    RecordedEvent, ReplayOutput, StrokeRecording, DEFAULT_SYNTHETIC_SEED, RECORDING_FORMAT_VERSION,
};
pub use simplify::{OnlineRdp3D, SimplifyStats};
pub use vec2::{clamp, hypot, safe_normalize, smoothstep, Vec2};
pub use width::{
    FrozenChunkSlice, NibRule, ReconcileMetrics, WidthFinishResult, WidthPreset, WidthSampleMeta,
    WidthSource, WidthStage, WidthUpdateOutcome, PRESET_CALM, PRESET_EXPRESSIVE, PRESET_MEDIUM,
};

use ink_contracts::pack_premul_rgba8;

/// Error variants returned by `ink-math` hot-path and configuration APIs without panicking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InkError {
    /// Caller supplied a `NaN`, `±Inf`, non-positive `zoom_scale`, or out-of-range option value.
    InvalidInput,
    /// Operation requires an active stroke started via [`LiveStrokePipeline::begin_stroke`].
    StrokeNotActive,
    /// [`LiveStrokePipeline::begin_stroke`] was called while another stroke is still active.
    StrokeAlreadyActive,
    /// Caller-supplied output slice is too small to hold the requested elements.
    BufferTooSmall,
    /// Fixed-capacity arena or scratch buffer reached capacity without reallocating.
    CapacityExceeded,
}

impl fmt::Display for InkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput => f.write_str("invalid or non-finite ink-math input"),
            Self::StrokeNotActive => f.write_str("no active stroke in pipeline"),
            Self::StrokeAlreadyActive => f.write_str("a stroke is already active in pipeline"),
            Self::BufferTooSmall => f.write_str("caller output buffer is too small"),
            Self::CapacityExceeded => f.write_str("fixed hot-path buffer capacity exceeded"),
        }
    }
}

impl std::error::Error for InkError {}

/// Bit-flag constants for [`RawTouchSample::flags`].
pub mod touch_flags {
    /// No special touch flags set.
    pub const NONE: u16 = 0;
    /// Stylus force is estimated and may be reconciled later via [`crate::ForceUpdate`].
    pub const ESTIMATED_FORCE: u16 = 1 << 0;
    /// Stylus altitude angle is estimated and may be updated later.
    pub const ESTIMATED_ALTITUDE: u16 = 1 << 1;
    /// Sample carries a valid Apple Pencil Pro barrel `roll_angle`.
    pub const HAS_ROLL: u16 = 1 << 2;
    /// Sample originated from stylus hover rather than surface contact.
    pub const HOVER: u16 = 1 << 3;
    /// Sample was constrained by the on-screen ruler guide.
    pub const RULER_GUIDED: u16 = 1 << 4;
}

/// Bit-flag constants for [`ForceUpdate::update_flags`].
pub mod force_update_flags {
    /// Reconciled force value is final (`bit 0`).
    pub const FORCE_FINAL: u32 = 1 << 0;
    /// Reconciled altitude angle is final (`bit 1`).
    pub const ALTITUDE_FINAL: u32 = 1 << 1;
    /// Reconciled azimuth angle is final (`bit 2`).
    pub const AZIMUTH_FINAL: u32 = 1 << 2;
}

/// Lifecycle phase encoded in [`RawTouchSample::phase`].
#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TouchPhase {
    /// Initial stylus or finger touch-down (`0`).
    Began = 0,
    /// Coalesced in-flight touch sample (`1`).
    Moved = 1,
    /// Stylus or finger lift-off (`2`).
    Ended = 2,
    /// System-cancelled touch sequence (`3`).
    Cancelled = 3,
    /// OS-predicted transient sample (`4`; never persisted into committed buffers).
    Predicted = 4,
}

impl TouchPhase {
    /// Decodes a raw `u8` ABI value into [`TouchPhase`], returning `None` if out of range.
    #[must_use]
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Began),
            1 => Some(Self::Moved),
            2 => Some(Self::Ended),
            3 => Some(Self::Cancelled),
            4 => Some(Self::Predicted),
            _ => None,
        }
    }
}

/// Input device classification encoded in [`RawTouchSample::input_kind`].
#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TouchInputKind {
    /// Active stylus such as Apple Pencil (`0`).
    Stylus = 0,
    /// Direct finger touch (`1`).
    Finger = 1,
    /// Pointer mouse (`2`).
    Mouse = 2,
    /// Indirect trackpad (`3`).
    Trackpad = 3,
}

impl TouchInputKind {
    /// Decodes a raw `u8` ABI value into [`TouchInputKind`], returning `None` if out of range.
    #[must_use]
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Stylus),
            1 => Some(Self::Finger),
            2 => Some(Self::Mouse),
            3 => Some(Self::Trackpad),
            _ => None,
        }
    }
}

/// Delayed real force/tilt reconciliation update (`ink_update_force` -> `ForceReconciler`).
///
/// Exact layout: 24 bytes, 8-byte aligned, zero implicit padding.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct ForceUpdate {
    /// Matching [`RawTouchSample::estimation_update_index`] (`+0x00`, 8 B).
    pub estimation_update_index: u64,
    /// Reconciled real stylus force in `[0.0, 1.0]` (`+0x08`, 4 B).
    pub real_force: f32,
    /// Reconciled stylus altitude angle in radians (`+0x0C`, 4 B).
    pub real_altitude: f32,
    /// Reconciled stylus azimuth angle in radians (`+0x10`, 4 B).
    pub real_azimuth: f32,
    /// Bitmask (`bit0`: `force_final`, `bit1`: `altitude_final`, `bit2`: `azimuth_final`) (`+0x14`, 4 B).
    pub update_flags: u32,
}

const _: () = assert!(size_of::<ForceUpdate>() == 24);
const _: () = assert!(align_of::<ForceUpdate>() == 8);
const _: () = assert!(offset_of!(ForceUpdate, estimation_update_index) == 0x00);
const _: () = assert!(offset_of!(ForceUpdate, real_force) == 0x08);
const _: () = assert!(offset_of!(ForceUpdate, real_altitude) == 0x0C);
const _: () = assert!(offset_of!(ForceUpdate, real_azimuth) == 0x10);
const _: () = assert!(offset_of!(ForceUpdate, update_flags) == 0x14);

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
    use core::mem::{align_of, offset_of, size_of};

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

        let mut ribbon_out = [InkRibbonVertex::default(); 1];
        let ribbon_written = passthrough_tessellate_ribbon(&samples, &mut ribbon_out);
        assert_eq!(ribbon_written, 1);
        assert_eq!(ribbon_out[0].pos, [1.0, 2.0]);
    }

    fn assert_sample_and_vertex_layouts() {
        // 1. RawTouchSample (48 B, align 8)
        assert_eq!(size_of::<RawTouchSample>(), 48);
        assert_eq!(align_of::<RawTouchSample>(), 8);
        assert_eq!(offset_of!(RawTouchSample, x), 0x00);
        assert_eq!(offset_of!(RawTouchSample, y), 0x04);
        assert_eq!(offset_of!(RawTouchSample, force), 0x08);
        assert_eq!(offset_of!(RawTouchSample, altitude), 0x0C);
        assert_eq!(offset_of!(RawTouchSample, azimuth), 0x10);
        assert_eq!(offset_of!(RawTouchSample, roll_angle), 0x14);
        assert_eq!(offset_of!(RawTouchSample, timestamp_sec), 0x18);
        assert_eq!(offset_of!(RawTouchSample, estimation_update_index), 0x20);
        assert_eq!(offset_of!(RawTouchSample, phase), 0x28);
        assert_eq!(offset_of!(RawTouchSample, input_kind), 0x29);
        assert_eq!(offset_of!(RawTouchSample, flags), 0x2A);
        assert_eq!(offset_of!(RawTouchSample, zoom_scale), 0x2C);

        // 2. ForceUpdate (24 B, align 8)
        assert_eq!(size_of::<ForceUpdate>(), 24);
        assert_eq!(align_of::<ForceUpdate>(), 8);
        assert_eq!(offset_of!(ForceUpdate, estimation_update_index), 0x00);
        assert_eq!(offset_of!(ForceUpdate, real_force), 0x08);
        assert_eq!(offset_of!(ForceUpdate, real_altitude), 0x0C);
        assert_eq!(offset_of!(ForceUpdate, real_azimuth), 0x10);
        assert_eq!(offset_of!(ForceUpdate, update_flags), 0x14);

        // 3. CleanSample (40 B, align 4)
        assert_eq!(size_of::<CleanSample>(), 40);
        assert_eq!(align_of::<CleanSample>(), 4);
        assert_eq!(offset_of!(CleanSample, x), 0x00);
        assert_eq!(offset_of!(CleanSample, y), 0x04);
        assert_eq!(offset_of!(CleanSample, vx), 0x08);
        assert_eq!(offset_of!(CleanSample, vy), 0x0C);
        assert_eq!(offset_of!(CleanSample, force), 0x10);
        assert_eq!(offset_of!(CleanSample, radius), 0x14);
        assert_eq!(offset_of!(CleanSample, altitude), 0x18);
        assert_eq!(offset_of!(CleanSample, azimuth), 0x1C);
        assert_eq!(offset_of!(CleanSample, roll_angle), 0x20);
        assert_eq!(offset_of!(CleanSample, flags), 0x24);

        // 4. StrokePoint (24 B, align 4)
        assert_eq!(size_of::<StrokePoint>(), 24);
        assert_eq!(align_of::<StrokePoint>(), 4);
        assert_eq!(offset_of!(StrokePoint, x), 0x00);
        assert_eq!(offset_of!(StrokePoint, y), 0x04);
        assert_eq!(offset_of!(StrokePoint, width), 0x08);
        assert_eq!(offset_of!(StrokePoint, force), 0x0C);
        assert_eq!(offset_of!(StrokePoint, tilt_packed), 0x10);
        assert_eq!(offset_of!(StrokePoint, dt_micros), 0x14);

        // 5. InkVertex (56 B, align 4)
        assert_eq!(size_of::<InkVertex>(), 56);
        assert_eq!(align_of::<InkVertex>(), 4);
        assert_eq!(offset_of!(InkVertex, pos), 0x00);
        assert_eq!(offset_of!(InkVertex, normal), 0x08);
        assert_eq!(offset_of!(InkVertex, uv), 0x10);
        assert_eq!(offset_of!(InkVertex, color), 0x18);
        assert_eq!(offset_of!(InkVertex, width), 0x28);
        assert_eq!(offset_of!(InkVertex, arc_length), 0x2C);
        assert_eq!(offset_of!(InkVertex, edge_aa), 0x30);
        assert_eq!(offset_of!(InkVertex, brush_flags), 0x34);

        // 6. InkRibbonVertex (24 B, align 4)
        assert_eq!(size_of::<InkRibbonVertex>(), 24);
        assert_eq!(align_of::<InkRibbonVertex>(), 4);
        assert_eq!(offset_of!(InkRibbonVertex, pos), 0x00);
        assert_eq!(offset_of!(InkRibbonVertex, rgba_packed), 0x08);
        assert_eq!(offset_of!(InkRibbonVertex, edge_dist), 0x0C);
        assert_eq!(offset_of!(InkRibbonVertex, arc_length), 0x10);
        assert_eq!(offset_of!(InkRibbonVertex, flags), 0x14);
    }

    fn assert_header_brush_and_eraser_layouts() {
        // 7. StampInstance (32 B, align 4)
        assert_eq!(size_of::<StampInstance>(), 32);
        assert_eq!(align_of::<StampInstance>(), 4);
        assert_eq!(offset_of!(StampInstance, center), 0x00);
        assert_eq!(offset_of!(StampInstance, size), 0x08);
        assert_eq!(offset_of!(StampInstance, rotation_rad), 0x10);
        assert_eq!(offset_of!(StampInstance, opacity), 0x14);
        assert_eq!(offset_of!(StampInstance, rgba_packed), 0x18);
        assert_eq!(offset_of!(StampInstance, texture_slot_and_seed), 0x1C);

        // 8. StrokePatchHeader (48 B, align 8)
        assert_eq!(size_of::<StrokePatchHeader>(), 48);
        assert_eq!(align_of::<StrokePatchHeader>(), 8);
        assert_eq!(offset_of!(StrokePatchHeader, stroke_id_lo), 0x00);
        assert_eq!(offset_of!(StrokePatchHeader, stroke_id_hi), 0x08);
        assert_eq!(offset_of!(StrokePatchHeader, first_vertex_offset), 0x10);
        assert_eq!(offset_of!(StrokePatchHeader, vertex_count), 0x14);
        assert_eq!(offset_of!(StrokePatchHeader, frozen_vertex_count), 0x18);
        assert_eq!(offset_of!(StrokePatchHeader, stamp_count), 0x1C);
        assert_eq!(offset_of!(StrokePatchHeader, dirty_min), 0x20);
        assert_eq!(offset_of!(StrokePatchHeader, dirty_max), 0x28);

        // 9. BrushConfigC (48 B, align 4)
        assert_eq!(size_of::<BrushConfigC>(), 48);
        assert_eq!(align_of::<BrushConfigC>(), 4);
        assert_eq!(offset_of!(BrushConfigC, brush_kind), 0x00);
        assert_eq!(offset_of!(BrushConfigC, width_source), 0x01);
        assert_eq!(offset_of!(BrushConfigC, nib_rule), 0x02);
        assert_eq!(offset_of!(BrushConfigC, rotation_mode), 0x03);
        assert_eq!(offset_of!(BrushConfigC, base_width), 0x04);
        assert_eq!(offset_of!(BrushConfigC, min_width_mul), 0x08);
        assert_eq!(offset_of!(BrushConfigC, max_width_mul), 0x0C);
        assert_eq!(offset_of!(BrushConfigC, nib_angle_rad), 0x10);
        assert_eq!(offset_of!(BrushConfigC, nib_thin), 0x14);
        assert_eq!(offset_of!(BrushConfigC, streamline), 0x18);
        assert_eq!(offset_of!(BrushConfigC, opacity), 0x1C);
        assert_eq!(offset_of!(BrushConfigC, rgba_packed), 0x20);
        assert_eq!(offset_of!(BrushConfigC, stamp_spacing), 0x24);
        assert_eq!(offset_of!(BrushConfigC, flags), 0x28);
        assert_eq!(offset_of!(BrushConfigC, reserved), 0x2C);

        // 10. EraserSplitDescriptorC (48 B, align 8)
        assert_eq!(size_of::<EraserSplitDescriptorC>(), 48);
        assert_eq!(align_of::<EraserSplitDescriptorC>(), 8);
        assert_eq!(offset_of!(EraserSplitDescriptorC, removed_id_lo), 0x00);
        assert_eq!(offset_of!(EraserSplitDescriptorC, removed_id_hi), 0x08);
        assert_eq!(offset_of!(EraserSplitDescriptorC, replacement_id_lo), 0x10);
        assert_eq!(offset_of!(EraserSplitDescriptorC, replacement_id_hi), 0x18);
        assert_eq!(offset_of!(EraserSplitDescriptorC, first_point_offset), 0x20);
        assert_eq!(offset_of!(EraserSplitDescriptorC, point_count), 0x24);
        assert_eq!(offset_of!(EraserSplitDescriptorC, flags), 0x28);
        assert_eq!(offset_of!(EraserSplitDescriptorC, reserved), 0x2C);
    }

    #[test]
    fn contract_layout_and_offsets_match_spec() {
        assert_sample_and_vertex_layouts();
        assert_header_brush_and_eraser_layouts();
    }

    #[test]
    fn touch_enums_and_error_display_cover_all_variants() {
        assert_eq!(TouchPhase::from_u8(0), Some(TouchPhase::Began));
        assert_eq!(TouchPhase::from_u8(4), Some(TouchPhase::Predicted));
        assert_eq!(TouchPhase::from_u8(5), None);

        assert_eq!(TouchInputKind::from_u8(0), Some(TouchInputKind::Stylus));
        assert_eq!(TouchInputKind::from_u8(3), Some(TouchInputKind::Trackpad));
        assert_eq!(TouchInputKind::from_u8(4), None);

        let errors = [
            InkError::InvalidInput,
            InkError::StrokeNotActive,
            InkError::StrokeAlreadyActive,
            InkError::BufferTooSmall,
            InkError::CapacityExceeded,
        ];
        for err in errors {
            assert_ne!(err.to_string(), "");
        }
    }
}
