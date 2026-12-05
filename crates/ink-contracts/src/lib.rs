//! Shared binary, C-ABI, CRDT, and error contracts for `inkforge-notes`.
//!
//! Changes to this crate require review & approval from BOTH Dev A (İmran) and Dev B (Süleyman)
//! and MUST stay bit-for-bit synchronized with `docs/CONTRACTS.md`.

use serde::{Deserialize, Serialize};

/// Current C-ABI contract version. Increment on any breaking `#[repr(C)]` layout change.
pub const ABI_VERSION: u32 = 1;

/// 240 Hz raw stylus/touch sample (Swift/Metal <-> Rust C-ABI).
/// Exact layout: 48 bytes, 8-byte aligned.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RawTouchSample {
    pub x: f32,
    pub y: f32,
    pub force: f32,
    pub altitude: f32,
    pub azimuth: f32,
    pub roll_angle: f32,
    pub timestamp_sec: f64,
    pub estimation_update_index: u64,
    pub phase: u8,
    pub input_kind: u8,
    pub flags: u16,
    pub zoom_scale: f32,
}

/// Cleaned sample emitted by the 3-channel smoothing pipeline (`ink-math`).
/// Exact layout: 40 bytes, 4-byte aligned.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CleanSample {
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub force: f32,
    pub radius: f32,
    pub altitude: f32,
    pub azimuth: f32,
    pub roll_angle: f32,
    pub flags: u32,
}

/// Compact persisted in-memory stroke point (post-3D RDP, SIMD-friendly).
/// Exact layout: 24 bytes, 4-byte aligned.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StrokePoint {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub force: f32,
    pub tilt_packed: u32,
    pub dt_micros: u32,
}

/// Full-featured GPU stroke vertex written directly into `.storageModeShared` `MTLBuffer`.
/// Exact layout: 56 bytes, 4-byte aligned.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct InkVertex {
    pub pos: [f32; 2],
    pub normal: [f32; 2],
    pub uv: [f32; 2],
    pub color: [f32; 4],
    pub width: f32,
    pub arc_length: f32,
    pub edge_aa: f32,
    pub brush_flags: u32,
}

/// Lightweight 24-byte vector ribbon vertex for pure vector pens (2.3x lower bandwidth).
/// Exact layout: 24 bytes, 4-byte aligned.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct InkRibbonVertex {
    pub pos: [f32; 2],
    pub rgba_packed: u32,
    pub edge_dist: f32,
    pub arc_length: f32,
    pub flags: u32,
}

/// Hardware-instanced stamp descriptor (`[[instance_id]]`) for pencil/watercolor brushes.
/// Exact layout: 32 bytes, 4-byte aligned.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StampInstance {
    pub center: [f32; 2],
    pub size: [f32; 2],
    pub rotation_rad: f32,
    pub opacity: f32,
    pub rgba_packed: u32,
    pub texture_slot_and_seed: u32,
}

/// Incremental delta patch header written alongside triple-buffered `MTLBuffer` vertices.
/// Exact layout: 48 bytes, 8-byte aligned.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StrokePatchHeader {
    pub stroke_id_lo: u64,
    pub stroke_id_hi: u64,
    pub first_vertex_offset: u32,
    pub vertex_count: u32,
    pub frozen_vertex_count: u32,
    pub stamp_count: u32,
    pub dirty_min: [f32; 2],
    pub dirty_max: [f32; 2],
}

/// Hot-path active brush parameter block.
/// Exact layout: 48 bytes, 4-byte aligned.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BrushConfigC {
    pub brush_kind: u8,
    pub width_source: u8,
    pub nib_rule: u8,
    pub rotation_mode: u8,
    pub base_width: f32,
    pub min_width_mul: f32,
    pub max_width_mul: f32,
    pub nib_angle_rad: f32,
    pub nib_thin: f32,
    pub streamline: f32,
    pub opacity: f32,
    pub rgba_packed: u32,
    pub stamp_spacing: f32,
    pub flags: u32,
    pub reserved: u32,
}

/// Hot-path C-ABI status codes.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InkFfiStatus {
    Ok = 0,
    NullPointer = -1,
    BufferTooSmall = -2,
    InvalidHandle = -3,
    InvalidArgument = -4,
    OutOfMemory = -5,
    StrokeNotActive = -6,
    InternalPanic = -99,
}

/// Content-addressed pointer to a single page of an imported PDF (zero duplication).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PdfPagePointer {
    pub pdf_hash: String,
    pub page_index: u32,
}

/// Hybrid Logical Clock timestamp with strict total ordering for deterministic CRDT convergence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct HlcTimestamp {
    pub wall_ms: u64,
    pub logical: u16,
    pub replica_id: u64,
}

/// Globally unique identifier for each atomic CRDT operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct OpId {
    pub timestamp: HlcTimestamp,
    pub actor_id: u64,
    pub seq: u64,
}

/// 2x3 affine transform matrix for lasso move/scale/rotate operations.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Affine2D {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub tx: f32,
    pub ty: f32,
}

/// OR-Set + LWW-Map stroke and layer mutation kinds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StrokeOpKind {
    Add {
        page_id: String,
        layer_id: u32,
        stroke_id: [u8; 16],
        brush_blob: Vec<u8>,
        codec_points_zst: Vec<u8>,
        audio_track_id: Option<String>,
        audio_offset_ms: Option<u64>,
    },
    Tombstone {
        page_id: String,
        stroke_id: [u8; 16],
        observed_add_ops: Vec<OpId>,
    },
    SplitByEraser {
        page_id: String,
        removed_stroke_id: [u8; 16],
        observed_add_ops: Vec<OpId>,
        replacement_strokes: Vec<([u8; 16], Vec<u8>)>,
    },
    Transform {
        page_id: String,
        stroke_ids: Vec<[u8; 16]>,
        matrix: Affine2D,
    },
    Restyle {
        page_id: String,
        stroke_ids: Vec<[u8; 16]>,
        new_rgba: Option<u32>,
        new_layer_id: Option<u32>,
    },
}

/// Causal CRDT stroke operation supporting per-user collaborative Undo/Redo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StrokeOp {
    pub op_id: OpId,
    pub reverses_op: Option<OpId>,
    pub tx_group_id: Option<u64>,
    pub kind: StrokeOpKind,
}

/// Central cold-path error contract shared across Rust crates and Swift/Kotlin shells.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InkCoreError {
    #[error("Storage I/O failure: {detail}")]
    StorageIo { detail: String },

    #[error("Corrupt .lnote package or chunk checksum mismatch: {detail}")]
    CorruptPackage { detail: String },

    #[error("Document requires newer reader version {required} (current: {current})")]
    UnsupportedMinReader { required: u32, current: u32 },

    #[error(
        "Save integrity guard failed: expected {expected_strokes} strokes, found {actual_strokes}"
    )]
    IntegrityMismatch {
        expected_strokes: u64,
        actual_strokes: u64,
    },

    #[error("Vault authentication or AEAD decryption failed")]
    CryptoAuthFailed,

    #[error("CRDT causal merge failed: {detail}")]
    CrdtMergeError { detail: String },

    #[error("Irreducible cloud sync conflict on document {doc_id} (etag: {remote_etag})")]
    SyncConflict { doc_id: String, remote_etag: String },

    #[error("Memory budget exceeded: requested {requested_bytes} B > ceiling {ceiling_bytes} B")]
    OomBudgetExceeded {
        requested_bytes: u64,
        ceiling_bytes: u64,
    },

    #[error("Invalid argument: {detail}")]
    InvalidArgument { detail: String },
}

#[cfg(test)]
mod tests {
    use core::mem::{align_of, size_of};

    use super::*;

    #[test]
    fn repr_c_layouts_match_contracts_md_exactly() {
        assert_eq!(size_of::<RawTouchSample>(), 48);
        assert_eq!(align_of::<RawTouchSample>(), 8);
        assert_eq!(size_of::<CleanSample>(), 40);
        assert_eq!(align_of::<CleanSample>(), 4);
        assert_eq!(size_of::<StrokePoint>(), 24);
        assert_eq!(align_of::<StrokePoint>(), 4);
        assert_eq!(size_of::<InkVertex>(), 56);
        assert_eq!(align_of::<InkVertex>(), 4);
        assert_eq!(size_of::<InkRibbonVertex>(), 24);
        assert_eq!(align_of::<InkRibbonVertex>(), 4);
        assert_eq!(size_of::<StampInstance>(), 32);
        assert_eq!(align_of::<StampInstance>(), 4);
        assert_eq!(size_of::<StrokePatchHeader>(), 48);
        assert_eq!(align_of::<StrokePatchHeader>(), 8);
        assert_eq!(size_of::<BrushConfigC>(), 48);
        assert_eq!(align_of::<BrushConfigC>(), 4);
    }
}
