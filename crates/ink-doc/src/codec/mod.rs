//! Compact binary stroke codec (`INKS` v1 & `INKB` v1 + `Zstd`, `T-025`).
//!
//! Encodes 24-byte `#[repr(C)]` [`StrokePoint`] sequences using Structure-of-Arrays (`SoA`)
//! columns, 2nd-order linear delta prediction, `ZigZag`/`LEB128` varints, vector-pen channel
//! elision, and `Zstd` level-3 framing with `xxHash64` content checksums.

pub mod header;
pub mod quantize;
pub mod stroke_codec;
pub mod varint;

pub use header::{
    BrushKind, ChannelMask, CodecError, InkbBatchHeader, InksStrokeHeader, StrokeRecord,
    DEFAULT_ZSTD_LEVEL, INKB_BATCH_VERSION, INKB_MAGIC, INKS_CODEC_VERSION, INKS_MAGIC,
    MAX_DECOMPRESSED_BLOB_BYTES, MAX_POINTS_PER_STROKE, MAX_STROKES_PER_BLOB,
};
pub use ink_contracts::StrokePoint;
pub use stroke_codec::{
    decode_stroke_points_inks, decode_strokes_zstd, encode_stroke_points_inks, encode_strokes_zstd,
};
