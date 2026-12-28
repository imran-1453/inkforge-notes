//! Shared binary, C-ABI, CRDT, and error contracts for `inkforge-notes`.
//!
//! Changes to this crate require review & approval from BOTH Dev A (Imran) and Dev B (Süleyman)
//! and MUST stay bit-for-bit synchronized with `docs/CONTRACTS.md`.

#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used)
)]

use core::mem::{align_of, size_of};

use serde::{Deserialize, Serialize};

pub mod render_backend;
pub use render_backend::{CanvasRenderBackend, CompositeMode, DrawBlendMode, ViewportCamera};

/// Current C-ABI contract version. Increment on any breaking `#[repr(C)]` layout change.
pub const ABI_VERSION: u32 = 1;

/// Canonical `brush_blob` binary schema version.
pub const BRUSH_BLOB_VERSION: u8 = 1;

/// Exact byte length of a v1 `brush_blob` payload (1 version byte + 48-byte LE `BrushConfigC`).
pub const BRUSH_BLOB_V1_LEN: usize = 49;

/// Bitmask flag on [`EraserSplitDescriptorC::flags`] indicating the entire stroke was removed.
pub const ERASER_FLAG_WHOLE_REMOVED: u32 = 1 << 0;

/// Bitmask flag on [`EraserSplitDescriptorC::flags`] indicating a split replacement sub-stroke.
pub const ERASER_FLAG_SPLIT_REPLACEMENT: u32 = 1 << 1;

/// 240 Hz raw stylus/touch sample (`Swift` / `Metal` <-> Rust C-ABI).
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
    /// Canonical little-endian premultiplied `RGBA8` (`0xAA_BB_GG_RR`).
    /// Construct via [`pack_premul_rgba8`].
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
    /// Canonical little-endian premultiplied `RGBA8` (`0xAA_BB_GG_RR`).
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
    /// Canonical little-endian premultiplied `RGBA8` (`0xAA_BB_GG_RR`).
    pub rgba_packed: u32,
    pub stamp_spacing: f32,
    pub flags: u32,
    pub reserved: u32,
}

/// Flat buffer descriptor for a single sub-stroke outcome emitted by precision polygon erasing.
/// Exact layout: 48 bytes, 8-byte aligned.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EraserSplitDescriptorC {
    pub removed_id_lo: u64,
    pub removed_id_hi: u64,
    /// Zero when the stroke was fully removed with no remaining sub-stroke.
    pub replacement_id_lo: u64,
    pub replacement_id_hi: u64,
    /// Start index in the flat output [`StrokePoint`] buffer.
    pub first_point_offset: u32,
    /// Number of [`StrokePoint`] elements belonging to this replacement sub-stroke.
    pub point_count: u32,
    /// Bitmask: [`ERASER_FLAG_WHOLE_REMOVED`] or [`ERASER_FLAG_SPLIT_REPLACEMENT`].
    pub flags: u32,
    pub reserved: u32,
}

// Compile-time ABI layout locks (guaranteed identical across Rust, C, Swift, and Kotlin JNI).
const _: () = assert!(size_of::<RawTouchSample>() == 48);
const _: () = assert!(align_of::<RawTouchSample>() == 8);
const _: () = assert!(size_of::<CleanSample>() == 40);
const _: () = assert!(align_of::<CleanSample>() == 4);
const _: () = assert!(size_of::<StrokePoint>() == 24);
const _: () = assert!(align_of::<StrokePoint>() == 4);
const _: () = assert!(size_of::<InkVertex>() == 56);
const _: () = assert!(align_of::<InkVertex>() == 4);
const _: () = assert!(size_of::<InkRibbonVertex>() == 24);
const _: () = assert!(align_of::<InkRibbonVertex>() == 4);
const _: () = assert!(size_of::<StampInstance>() == 32);
const _: () = assert!(align_of::<StampInstance>() == 4);
const _: () = assert!(size_of::<StrokePatchHeader>() == 48);
const _: () = assert!(align_of::<StrokePatchHeader>() == 8);
const _: () = assert!(size_of::<BrushConfigC>() == 48);
const _: () = assert!(align_of::<BrushConfigC>() == 4);
const _: () = assert!(size_of::<EraserSplitDescriptorC>() == 48);
const _: () = assert!(align_of::<EraserSplitDescriptorC>() == 8);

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

/// Converts a canonical 128-bit UUID/ULID byte array (RFC 4122 / ULID big-endian network order)
/// into the C-ABI `(stroke_id_lo, stroke_id_hi)` pair where `bytes[0..8]` is `hi` (MSB)
/// and `bytes[8..16]` is `lo` (LSB).
#[must_use]
pub const fn stroke_id_to_u64_pair(id: [u8; 16]) -> (u64, u64) {
    let value = u128::from_be_bytes(id);
    let lo = value as u64;
    let hi = (value >> 64) as u64;
    (lo, hi)
}

/// Reconstructs a canonical 128-bit RFC 4122 / ULID byte array from `(stroke_id_lo, stroke_id_hi)`.
#[must_use]
#[allow(clippy::cast_lossless)]
pub const fn stroke_id_from_u64_pair(lo: u64, hi: u64) -> [u8; 16] {
    let value = ((hi as u128) << 64) | (lo as u128);
    value.to_be_bytes()
}

/// Packs premultiplied `RGBA8` channels into the canonical little-endian `u32` wire/GPU format
/// (`0xAA_BB_GG_RR` = `u32::from_le_bytes([r, g, b, a])`).
///
/// Matches Metal `unpackPremulRGBA8` (`packed & 0xFF = R`, `>> 8 = G`, `>> 16 = B`, `>> 24 = A`).
#[must_use]
pub const fn pack_premul_rgba8(r: u8, g: u8, b: u8, a: u8) -> u32 {
    u32::from_le_bytes([r, g, b, a])
}

/// Unpacks a canonical little-endian premultiplied `RGBA8` `u32` (`0xAA_BB_GG_RR`) into
/// `[r, g, b, a]`.
#[must_use]
pub const fn unpack_premul_rgba8(packed: u32) -> [u8; 4] {
    packed.to_le_bytes()
}

fn write_chunk<const N: usize>(cursor: &mut [u8], src: [u8; N]) -> &mut [u8] {
    if let Some((head, tail)) = cursor.split_first_chunk_mut::<N>() {
        *head = src;
        tail
    } else {
        &mut []
    }
}

fn read_chunk<const N: usize>(cursor: &mut &[u8]) -> Option<[u8; N]> {
    let (head, tail) = cursor.split_first_chunk::<N>()?;
    *cursor = tail;
    Some(*head)
}

/// Encodes [`BrushConfigC`] into the deterministic 49-byte v1 `brush_blob` format
/// (`[BRUSH_BLOB_VERSION]` followed by all fields in little-endian order with `reserved = 0`).
#[must_use]
pub fn encode_brush_blob(cfg: &BrushConfigC) -> [u8; BRUSH_BLOB_V1_LEN] {
    let mut out = [0u8; BRUSH_BLOB_V1_LEN];
    let mut cursor: &mut [u8] = &mut out;
    cursor = write_chunk(cursor, [BRUSH_BLOB_VERSION]);
    cursor = write_chunk(cursor, [cfg.brush_kind]);
    cursor = write_chunk(cursor, [cfg.width_source]);
    cursor = write_chunk(cursor, [cfg.nib_rule]);
    cursor = write_chunk(cursor, [cfg.rotation_mode]);
    cursor = write_chunk(cursor, cfg.base_width.to_le_bytes());
    cursor = write_chunk(cursor, cfg.min_width_mul.to_le_bytes());
    cursor = write_chunk(cursor, cfg.max_width_mul.to_le_bytes());
    cursor = write_chunk(cursor, cfg.nib_angle_rad.to_le_bytes());
    cursor = write_chunk(cursor, cfg.nib_thin.to_le_bytes());
    cursor = write_chunk(cursor, cfg.streamline.to_le_bytes());
    cursor = write_chunk(cursor, cfg.opacity.to_le_bytes());
    cursor = write_chunk(cursor, cfg.rgba_packed.to_le_bytes());
    cursor = write_chunk(cursor, cfg.stamp_spacing.to_le_bytes());
    cursor = write_chunk(cursor, cfg.flags.to_le_bytes());
    let _ = write_chunk(cursor, 0u32.to_le_bytes());
    out
}

/// Decodes a canonical 49-byte v1 `brush_blob` payload back into [`BrushConfigC`].
pub fn decode_brush_blob(blob: &[u8]) -> Result<BrushConfigC, InkCoreError> {
    if blob.len() != BRUSH_BLOB_V1_LEN {
        return Err(InkCoreError::InvalidArgument {
            detail: format!(
                "invalid brush_blob length: expected {BRUSH_BLOB_V1_LEN}, got {}",
                blob.len()
            ),
        });
    }

    let mut cursor = blob;
    let err = || InkCoreError::InvalidArgument {
        detail: "truncated brush_blob payload".to_string(),
    };

    let [version] = read_chunk::<1>(&mut cursor).ok_or_else(err)?;
    if version != BRUSH_BLOB_VERSION {
        return Err(InkCoreError::InvalidArgument {
            detail: format!(
                "unsupported brush_blob version {version} (expected {BRUSH_BLOB_VERSION})"
            ),
        });
    }

    let [brush_kind] = read_chunk::<1>(&mut cursor).ok_or_else(err)?;
    let [width_source] = read_chunk::<1>(&mut cursor).ok_or_else(err)?;
    let [nib_rule] = read_chunk::<1>(&mut cursor).ok_or_else(err)?;
    let [rotation_mode] = read_chunk::<1>(&mut cursor).ok_or_else(err)?;
    let base_width = f32::from_le_bytes(read_chunk::<4>(&mut cursor).ok_or_else(err)?);
    let min_width_mul = f32::from_le_bytes(read_chunk::<4>(&mut cursor).ok_or_else(err)?);
    let max_width_mul = f32::from_le_bytes(read_chunk::<4>(&mut cursor).ok_or_else(err)?);
    let nib_angle_rad = f32::from_le_bytes(read_chunk::<4>(&mut cursor).ok_or_else(err)?);
    let nib_thin = f32::from_le_bytes(read_chunk::<4>(&mut cursor).ok_or_else(err)?);
    let streamline = f32::from_le_bytes(read_chunk::<4>(&mut cursor).ok_or_else(err)?);
    let opacity = f32::from_le_bytes(read_chunk::<4>(&mut cursor).ok_or_else(err)?);
    let rgba_packed = u32::from_le_bytes(read_chunk::<4>(&mut cursor).ok_or_else(err)?);
    let stamp_spacing = f32::from_le_bytes(read_chunk::<4>(&mut cursor).ok_or_else(err)?);
    let flags = u32::from_le_bytes(read_chunk::<4>(&mut cursor).ok_or_else(err)?);
    let reserved = u32::from_le_bytes(read_chunk::<4>(&mut cursor).ok_or_else(err)?);

    if reserved != 0 {
        return Err(InkCoreError::InvalidArgument {
            detail: format!("non-zero reserved bytes in brush_blob v1: {reserved:#010x}"),
        });
    }

    Ok(BrushConfigC {
        brush_kind,
        width_source,
        nib_rule,
        rotation_mode,
        base_width,
        min_width_mul,
        max_width_mul,
        nib_angle_rad,
        nib_thin,
        streamline,
        opacity,
        rgba_packed,
        stamp_spacing,
        flags,
        reserved,
    })
}

/// Content-addressed pointer to a single page of an imported PDF (zero duplication).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PdfPagePointer {
    pub pdf_hash: String,
    pub page_index: u32,
}

/// Hybrid Logical Clock timestamp with strict total ordering for deterministic CRDT convergence.
///
/// `replica_id` identifies the physical device/session instance and acts strictly as a
/// deterministic tie-breaker for concurrent operations. For user-level authorship and
/// `ScopedUndoManager` attribution, see [`OpId::actor_id`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct HlcTimestamp {
    pub wall_ms: u64,
    pub logical: u16,
    /// Per-device / per-session tie-breaker identifier (distinct from [`OpId::actor_id`]).
    pub replica_id: u64,
}

/// Globally unique identifier for each atomic CRDT operation.
///
/// `actor_id` identifies the human user/author across all of their devices so `ScopedUndoManager`
/// undoes only the local user's edits without affecting collaborators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct OpId {
    pub timestamp: HlcTimestamp,
    /// Per-user author identity used by `ScopedUndoManager` (distinct from `replica_id`).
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
        /// Canonical v1 49-byte encoded [`BrushConfigC`] (see [`encode_brush_blob`]).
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
        /// Canonical little-endian premultiplied `RGBA8` (`0xAA_BB_GG_RR`).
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

/// Central cold-path error contract shared across Rust crates and `Swift` / `Kotlin` shells.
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
        assert_eq!(size_of::<EraserSplitDescriptorC>(), 48);
        assert_eq!(align_of::<EraserSplitDescriptorC>(), 8);
    }

    #[test]
    fn stroke_id_u64_pair_roundtrip_big_endian() {
        let raw = 0x0123_4567_89AB_CDEF_FEDC_BA98_7654_3210_u128.to_be_bytes();
        let (lo, hi) = stroke_id_to_u64_pair(raw);
        assert_eq!(hi, 0x0123_4567_89AB_CDEF);
        assert_eq!(lo, 0xFEDC_BA98_7654_3210);
        assert_eq!(stroke_id_from_u64_pair(lo, hi), raw);
    }

    #[test]
    fn premul_rgba8_pack_unpack_canonical_le() {
        let opaque_black = pack_premul_rgba8(0, 0, 0, 255);
        assert_eq!(opaque_black, 0xFF00_0000);
        assert_eq!(unpack_premul_rgba8(opaque_black), [0, 0, 0, 255]);

        let premul_red = pack_premul_rgba8(128, 16, 32, 128);
        assert_eq!(premul_red & 0xFF, 128);
        assert_eq!((premul_red >> 8) & 0xFF, 16);
        assert_eq!((premul_red >> 16) & 0xFF, 32);
        assert_eq!((premul_red >> 24) & 0xFF, 128);
        assert_eq!(unpack_premul_rgba8(premul_red), [128, 16, 32, 128]);
    }

    #[test]
    fn brush_blob_v1_roundtrip_and_validation() {
        let cfg = BrushConfigC {
            brush_kind: 3,
            width_source: 1,
            nib_rule: 2,
            rotation_mode: 1,
            base_width: 4.25,
            min_width_mul: 0.4,
            max_width_mul: 1.6,
            nib_angle_rad: core::f32::consts::FRAC_PI_6,
            nib_thin: 0.35,
            streamline: 0.25,
            opacity: 0.9,
            rgba_packed: pack_premul_rgba8(10, 20, 30, 255),
            stamp_spacing: 0.15,
            flags: 0x05,
            reserved: 0,
        };

        let blob = encode_brush_blob(&cfg);
        assert_eq!(blob.len(), BRUSH_BLOB_V1_LEN);
        assert_eq!(blob[0], BRUSH_BLOB_VERSION);

        let decoded = decode_brush_blob(&blob).expect("valid v1 brush_blob should decode");
        assert_eq!(decoded, cfg);

        let mut bad_version = blob;
        bad_version[0] = 99;
        assert!(matches!(
            decode_brush_blob(&bad_version),
            Err(InkCoreError::InvalidArgument { .. })
        ));

        let mut bad_reserved = blob;
        bad_reserved[48] = 1;
        assert!(matches!(
            decode_brush_blob(&bad_reserved),
            Err(InkCoreError::InvalidArgument { .. })
        ));

        assert!(matches!(
            decode_brush_blob(&blob[..10]),
            Err(InkCoreError::InvalidArgument { .. })
        ));
    }
}
