//! Compact binary stroke codec (`INKS` v1 & `INKB` v1/v2 + `Zstd`, `T-025` / `T-043`).
//!
//! Encodes 24-byte `#[repr(C)]` [`StrokePoint`] sequences using Structure-of-Arrays (`SoA`)
//! columns, 2nd-order linear delta prediction, `ZigZag`/`LEB128` varints, vector-pen channel
//! elision, canonical 49-byte `brush_blob` payloads, and `Zstd` level-3 framing with `xxHash64`
//! content checksums.

pub mod header;
pub mod quantize;
pub mod stroke_codec;
pub mod varint;

pub use header::{
    BrushKind, ChannelMask, CodecError, InkbBatchHeader, InksStrokeHeader, StrokeRecord,
    BRUSH_FLAGS_RESERVED_MASK, DEFAULT_ZSTD_LEVEL, INKB_BATCH_VERSION, INKB_BATCH_VERSION_V1,
    INKB_BATCH_VERSION_V2, INKB_MAGIC, INKS_CODEC_VERSION, INKS_MAGIC, MAX_DECOMPRESSED_BLOB_BYTES,
    MAX_POINTS_PER_STROKE, MAX_STROKES_PER_BLOB,
};
pub use ink_contracts::StrokePoint;
pub use stroke_codec::{
    decode_stroke_points_inks, decode_strokes_inkb, decode_strokes_zstd, encode_stroke_points_inks,
    encode_strokes_inkb, encode_strokes_zstd,
};
