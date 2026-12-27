//! Canonical `INKS` v1 single-stroke header, `INKB` v1/v2 multi-stroke batch envelope header,
//! channel bitmasks, brush identifiers, `brush_blob` validation, and deterministic codec errors
//! (`CONTRACTS.md` §5.4–§5.5).

use ink_contracts::{
    decode_brush_blob, encode_brush_blob, BrushConfigC, InkCoreError, StrokePoint,
    BRUSH_BLOB_V1_LEN,
};
use serde::{Deserialize, Serialize};

use crate::codec::quantize::MAX_WIDTH_PT;
use crate::error::DocError;

/// Fixed 4-byte magic for a canonical single-stroke `INKS` v1 stream (`CONTRACTS.md` §5.4).
pub const INKS_MAGIC: [u8; 4] = *b"INKS";

/// Canonical `INKS` stream codec version (`0x01`).
pub const INKS_CODEC_VERSION: u8 = 0x01;

/// Fixed 4-byte magic for a multi-stroke `INKB` batch envelope (`CONTRACTS.md` §5.4).
pub const INKB_MAGIC: [u8; 4] = *b"INKB";

/// Legacy `INKB` batch envelope version (`0x01`, without per-stroke `brush_blob`).
pub const INKB_BATCH_VERSION_V1: u8 = 0x01;

/// Current `INKB` batch envelope version (`0x02`, with 49-byte canonical `brush_blob`).
pub const INKB_BATCH_VERSION_V2: u8 = 0x02;

/// Default `INKB` batch envelope version written by the encoder (`0x02`).
pub const INKB_BATCH_VERSION: u8 = INKB_BATCH_VERSION_V2;

/// Maximum number of strokes permitted in a single `INKB` blob (`OOM` `DoS` guard).
pub const MAX_STROKES_PER_BLOB: u32 = 250_000;

/// Maximum number of points permitted in a single `INKS` stroke (`OOM` `DoS` guard).
pub const MAX_POINTS_PER_STROKE: u32 = 262_144;

/// Maximum decompressed payload size (`64 MiB`) allowed when decoding a `Zstd` `INKB` blob.
pub const MAX_DECOMPRESSED_BLOB_BYTES: usize = 64 * 1024 * 1024;

/// Default `Zstd` compression level for persisted stroke blobs (`Spec 05` `T-025`).
pub const DEFAULT_ZSTD_LEVEL: i32 = 3;

/// Reserved bitmask for `BrushConfigC::flags` (`bits 13..=31` must be zero per `CONTRACTS.md` §2.5).
pub const BRUSH_FLAGS_RESERVED_MASK: u32 = !0x1FFF;

/// Exact byte length of an encoded [`InksStrokeHeader`].
pub const INKS_HEADER_LEN: usize = 6;

/// Exact byte length of an encoded [`InkbBatchHeader`].
pub const INKB_HEADER_LEN: usize = 10;

/// Persisted brush identifier stored in `INKB` stroke records (`Spec 05` §3).
///
/// Note: discriminant `8` (`Laser`) is ephemeral and intentionally excluded from persisted blobs.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BrushKind {
    Fountain = 0,
    Ballpoint = 1,
    Technical = 2,
    Calligraphy = 3,
    Pencil = 4,
    Highlighter = 5,
    Watercolor = 6,
    Dashed = 7,
    MaskingTape = 9,
}

impl TryFrom<u8> for BrushKind {
    type Error = CodecError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Fountain),
            1 => Ok(Self::Ballpoint),
            2 => Ok(Self::Technical),
            3 => Ok(Self::Calligraphy),
            4 => Ok(Self::Pencil),
            5 => Ok(Self::Highlighter),
            6 => Ok(Self::Watercolor),
            7 => Ok(Self::Dashed),
            9 => Ok(Self::MaskingTape),
            other => Err(CodecError::UnknownBrushKind(other)),
        }
    }
}

/// 8-bit channel bitmask governing which `SoA` columns are present in an `INKS` v1 stream
/// (`CONTRACTS.md` §5.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelMask(pub u8);

impl ChannelMask {
    /// `bit0`: baked per-point stroke widths (`0.01 pt` `ZigZag` 1st-order delta varints).
    pub const WIDTH: u8 = 1 << 0;
    /// `bit1`: stylus force (`u16` `[0..=65535]` 1st-order delta varints).
    pub const FORCE: u8 = 1 << 1;
    /// `bit2`: stylus tilt (`altitude_u10` and `azimuth_u11` 1st-order delta varints).
    pub const TILT_AZIMUTH: u8 = 1 << 2;
    /// `bit3`: Apple Pencil Pro barrel roll (`roll_u11` 1st-order delta varints).
    pub const ROLL: u8 = 1 << 3;
    /// `bit4`: per-point opacity (`u8` `[0..=255]` 1st-order delta varints).
    pub const OPACITY: u8 = 1 << 4;
    /// `bit5`: per-point relative microsecond delta (`dt_micros` for `T-037` audio sync).
    pub const AUDIO_OFFSET: u8 = 1 << 5;
    /// `bits 6..7`: reserved for future versions; must be zero in `INKS` v1.
    pub const RESERVED_BITS: u8 = 0b1100_0000;

    /// Returns the canonical channel mask for `brush` (`Spec 05` §3).
    ///
    /// Pure vector pens elide `FORCE`, `TILT_AZIMUTH`, `ROLL`, and `OPACITY` while keeping
    /// `WIDTH` and `AUDIO_OFFSET` (`0x21`).
    #[must_use]
    pub const fn for_brush(brush: BrushKind) -> Self {
        match brush {
            BrushKind::Ballpoint
            | BrushKind::Fountain
            | BrushKind::Technical
            | BrushKind::Highlighter
            | BrushKind::Dashed
            | BrushKind::MaskingTape => Self(Self::WIDTH | Self::AUDIO_OFFSET),
            BrushKind::Calligraphy => {
                Self(Self::WIDTH | Self::TILT_AZIMUTH | Self::ROLL | Self::AUDIO_OFFSET)
            }
            BrushKind::Pencil => Self(
                Self::WIDTH
                    | Self::FORCE
                    | Self::TILT_AZIMUTH
                    | Self::ROLL
                    | Self::OPACITY
                    | Self::AUDIO_OFFSET,
            ),
            BrushKind::Watercolor => {
                Self(Self::WIDTH | Self::FORCE | Self::OPACITY | Self::AUDIO_OFFSET)
            }
        }
    }

    /// Returns `true` if any bit in `bit` is set in this mask.
    #[must_use]
    pub const fn has(self, bit: u8) -> bool {
        (self.0 & bit) != 0
    }

    /// Returns the raw `u8` bitfield value.
    #[must_use]
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Validates that reserved bits (`bits 6..7`) are zero.
    pub fn validate(self) -> Result<Self, CodecError> {
        if (self.0 & Self::RESERVED_BITS) != 0 {
            return Err(CodecError::InvalidChannelMask(self.0));
        }
        Ok(self)
    }
}

/// Complete persisted stroke record serialized inside an `INKB` v1/v2 batch envelope (`Spec 05` §3).
#[derive(Debug, Clone, PartialEq)]
pub struct StrokeRecord {
    /// 128-bit raw `ULID`/`UUID` bytes in canonical big-endian order.
    pub id: [u8; 16],
    /// Brush kind governing channel selection and rendering.
    pub brush: BrushKind,
    /// Canonical little-endian premultiplied `RGBA8` (`0xAA_BB_GG_RR`).
    pub color_rgba8: u32,
    /// Base stroke width in PDF points.
    pub base_width_pt: f32,
    /// Absolute `UTC` creation timestamp in Unix milliseconds (audio sync base).
    pub created_at_ms: i64,
    /// `CRDT` / collaboration author replica identifier.
    pub author_replica: u64,
    /// Shape metadata flags (`bit0=is_outline_shape`, `bit1=is_filled_shape`, `bit2=closed_path`).
    pub shape_flags: u8,
    /// Canonical 49-byte `brush_blob` v1 payload (`CONTRACTS.md` §5.5).
    /// `None` when decoded from legacy `INKB` v1; required (`Some`) when writing `INKB` v2.
    pub brush_blob: Option<[u8; BRUSH_BLOB_V1_LEN]>,
    /// Persisted 24-byte `StrokePoint` samples.
    pub points: Vec<StrokePoint>,
    /// Optional per-point opacity values (`[0..=255]`), present when [`ChannelMask::OPACITY`] is set.
    pub point_opacities: Option<Vec<u8>>,
}

impl StrokeRecord {
    /// Atomically updates `color_rgba8`, `base_width_pt`, and (when present) the embedded
    /// `brush_blob`'s `rgba_packed` and `base_width` fields.
    ///
    /// Rejects non-finite or out-of-range widths (`0.0..=512.0`) and invalid `brush_blob`
    /// payloads BEFORE mutating `self`.
    pub fn set_color_and_width(
        &mut self,
        color_rgba8: u32,
        base_width_pt: f32,
    ) -> Result<(), CodecError> {
        if !base_width_pt.is_finite() || !(0.0..=MAX_WIDTH_PT).contains(&base_width_pt) {
            return Err(CodecError::InvalidBrushInput(format!(
                "base_width_pt must be finite and within 0.0..={MAX_WIDTH_PT}, got {base_width_pt}"
            )));
        }

        let updated_blob = if let Some(blob) = self.brush_blob {
            let mut cfg = decode_brush_blob(&blob)
                .map_err(|err| CodecError::InvalidBrushInput(err.to_string()))?;
            validate_brush_config(&cfg).map_err(CodecError::InvalidBrushInput)?;
            cfg.rgba_packed = color_rgba8;
            cfg.base_width = base_width_pt;
            Some(encode_brush_blob(&cfg))
        } else {
            None
        };

        self.color_rgba8 = color_rgba8;
        self.base_width_pt = base_width_pt;
        if let Some(blob) = updated_blob {
            self.brush_blob = Some(blob);
        }
        Ok(())
    }
}

/// Validates all enum discriminants, finiteness, and numeric invariants of a decoded
/// [`BrushConfigC`] per `CONTRACTS.md` §5.4 and §5.5.
pub(crate) fn validate_brush_config(cfg: &BrushConfigC) -> Result<BrushKind, String> {
    if cfg.reserved != 0 {
        return Err(format!(
            "non-zero reserved bytes in brush config: {:#010x}",
            cfg.reserved
        ));
    }
    if (cfg.flags & BRUSH_FLAGS_RESERVED_MASK) != 0 {
        return Err(format!(
            "non-zero reserved flags bits in brush config: {:#010x}",
            cfg.flags & BRUSH_FLAGS_RESERVED_MASK
        ));
    }
    let brush = BrushKind::try_from(cfg.brush_kind).map_err(|err| err.to_string())?;
    if cfg.width_source > 4 {
        return Err(format!("invalid width_source: {}", cfg.width_source));
    }
    if cfg.nib_rule > 2 {
        return Err(format!("invalid nib_rule: {}", cfg.nib_rule));
    }
    if cfg.rotation_mode > 4 {
        return Err(format!("invalid rotation_mode: {}", cfg.rotation_mode));
    }

    let float_fields = [
        ("base_width", cfg.base_width),
        ("min_width_mul", cfg.min_width_mul),
        ("max_width_mul", cfg.max_width_mul),
        ("nib_angle_rad", cfg.nib_angle_rad),
        ("nib_thin", cfg.nib_thin),
        ("streamline", cfg.streamline),
        ("opacity", cfg.opacity),
        ("stamp_spacing", cfg.stamp_spacing),
    ];
    for (name, val) in float_fields {
        if !val.is_finite() {
            return Err(format!("non-finite brush field {name}: {val}"));
        }
    }

    if !(0.0..=MAX_WIDTH_PT).contains(&cfg.base_width) {
        return Err(format!(
            "base_width {} out of range 0.0..={MAX_WIDTH_PT}",
            cfg.base_width
        ));
    }
    if cfg.min_width_mul < 0.0 {
        return Err(format!(
            "min_width_mul {} must be >= 0.0",
            cfg.min_width_mul
        ));
    }
    if cfg.max_width_mul < cfg.min_width_mul {
        return Err(format!(
            "max_width_mul {} < min_width_mul {}",
            cfg.max_width_mul, cfg.min_width_mul
        ));
    }
    if !(0.0..=1.0).contains(&cfg.nib_thin) {
        return Err(format!("nib_thin {} out of range 0.0..=1.0", cfg.nib_thin));
    }
    if !(0.0..=1.0).contains(&cfg.streamline) {
        return Err(format!(
            "streamline {} out of range 0.0..=1.0",
            cfg.streamline
        ));
    }
    if !(0.0..=1.0).contains(&cfg.opacity) {
        return Err(format!("opacity {} out of range 0.0..=1.0", cfg.opacity));
    }
    if cfg.stamp_spacing < 0.0 {
        return Err(format!(
            "stamp_spacing {} must be >= 0.0",
            cfg.stamp_spacing
        ));
    }

    Ok(brush)
}

/// Canonical 6-byte `INKS` v1 single-stroke header (`CONTRACTS.md` §5.4).
///
/// Byte layout:
/// - `0..4`: `magic` (`b"INKS"`)
/// - `4`: `codec_version` (`0x01`)
/// - `5`: `channel_mask` (`bits 6..7 == 0`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InksStrokeHeader {
    pub magic: [u8; 4],
    pub codec_version: u8,
    pub channel_mask: u8,
}

impl InksStrokeHeader {
    /// Constructs a validated `INKS` v1 header for `mask`.
    pub fn new(mask: ChannelMask) -> Result<Self, CodecError> {
        let validated = mask.validate()?;
        Ok(Self {
            magic: INKS_MAGIC,
            codec_version: INKS_CODEC_VERSION,
            channel_mask: validated.bits(),
        })
    }

    /// Appends the 6-byte canonical `INKS` v1 header to `out`.
    #[allow(clippy::trivially_copy_pass_by_ref)]
    pub fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.magic);
        out.push(self.codec_version);
        out.push(self.channel_mask);
    }

    /// Decodes and validates a 6-byte `INKS` v1 header, returning the header and remaining payload slice.
    pub fn decode(input: &[u8]) -> Result<(Self, &[u8]), CodecError> {
        let Some((header_bytes, rest)) = input.split_first_chunk::<INKS_HEADER_LEN>() else {
            return Err(CodecError::UnexpectedEof {
                context: "INKS header",
            });
        };
        let [m0, m1, m2, m3, codec_version, raw_mask] = *header_bytes;
        let magic = [m0, m1, m2, m3];
        if magic != INKS_MAGIC {
            return Err(CodecError::InvalidMagic);
        }
        if codec_version != INKS_CODEC_VERSION {
            return Err(CodecError::UnsupportedVersion(codec_version));
        }
        let channel_mask = ChannelMask(raw_mask).validate()?.bits();
        Ok((
            Self {
                magic,
                codec_version,
                channel_mask,
            },
            rest,
        ))
    }
}

/// Canonical 10-byte `INKB` v1/v2 multi-stroke batch envelope header (`CONTRACTS.md` §5.4).
///
/// Byte layout:
/// - `0..4`: `magic` (`b"INKB"`)
/// - `4`: `batch_version` (`0x01` or `0x02`)
/// - `5`: `reserved` (`0x00`; non-zero rejected with [`CodecError::UnsupportedVersion`])
/// - `6..10`: `stroke_count` (`u32` little-endian, `<= MAX_STROKES_PER_BLOB`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InkbBatchHeader {
    pub magic: [u8; 4],
    pub batch_version: u8,
    pub reserved: u8,
    pub stroke_count: u32,
}

impl InkbBatchHeader {
    /// Constructs a validated default (`INKB` v2) batch header for `stroke_count`.
    pub fn new(stroke_count: u32) -> Result<Self, CodecError> {
        Self::new_v2(stroke_count)
    }

    /// Constructs a validated legacy `INKB` v1 batch header for `stroke_count`.
    pub fn new_v1(stroke_count: u32) -> Result<Self, CodecError> {
        Self::with_version(INKB_BATCH_VERSION_V1, stroke_count)
    }

    /// Constructs a validated `INKB` v2 batch header for `stroke_count`.
    pub fn new_v2(stroke_count: u32) -> Result<Self, CodecError> {
        Self::with_version(INKB_BATCH_VERSION_V2, stroke_count)
    }

    fn with_version(batch_version: u8, stroke_count: u32) -> Result<Self, CodecError> {
        if stroke_count > MAX_STROKES_PER_BLOB {
            return Err(CodecError::LimitExceeded(
                "stroke_count exceeds MAX_STROKES_PER_BLOB",
            ));
        }
        Ok(Self {
            magic: INKB_MAGIC,
            batch_version,
            reserved: 0x00,
            stroke_count,
        })
    }

    /// Appends the 10-byte canonical `INKB` header to `out`.
    #[allow(clippy::trivially_copy_pass_by_ref)]
    pub fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.magic);
        out.push(self.batch_version);
        out.push(self.reserved);
        out.extend_from_slice(&self.stroke_count.to_le_bytes());
    }

    /// Decodes and validates a 10-byte `INKB` v1 or v2 header, returning the header and remaining slice.
    pub fn decode(input: &[u8]) -> Result<(Self, &[u8]), CodecError> {
        let Some((header_bytes, rest)) = input.split_first_chunk::<INKB_HEADER_LEN>() else {
            return Err(CodecError::UnexpectedEof {
                context: "INKB header",
            });
        };
        let [m0, m1, m2, m3, batch_version, reserved, c0, c1, c2, c3] = *header_bytes;
        let magic = [m0, m1, m2, m3];
        if magic != INKB_MAGIC {
            return Err(CodecError::InvalidMagic);
        }
        if batch_version != INKB_BATCH_VERSION_V1 && batch_version != INKB_BATCH_VERSION_V2 {
            return Err(CodecError::UnsupportedVersion(batch_version));
        }
        if reserved != 0x00 {
            return Err(CodecError::UnsupportedVersion(reserved));
        }
        let stroke_count = u32::from_le_bytes([c0, c1, c2, c3]);
        if stroke_count > MAX_STROKES_PER_BLOB {
            return Err(CodecError::LimitExceeded(
                "stroke_count exceeds MAX_STROKES_PER_BLOB",
            ));
        }
        Ok((
            Self {
                magic,
                batch_version,
                reserved,
                stroke_count,
            },
            rest,
        ))
    }
}

/// Deterministic error catalog for `INKS` v1 and `INKB` v1/v2 binary stroke codec operations
/// (`Spec 05` §3, `CONTRACTS.md` §5.4–§5.5).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CodecError {
    #[error("invalid magic header")]
    InvalidMagic,
    #[error("unsupported codec version: {0}")]
    UnsupportedVersion(u8),
    #[error("invalid channel_mask reserved bits: {0:#04x}")]
    InvalidChannelMask(u8),
    #[error("unexpected EOF while decoding {context}")]
    UnexpectedEof { context: &'static str },
    #[error("varint overflow")]
    VarintOverflow,
    #[error("limit exceeded: {0}")]
    LimitExceeded(&'static str),
    #[error("unknown brush kind: {0}")]
    UnknownBrushKind(u8),
    #[error("missing required brush_blob for INKB v2 stroke")]
    MissingBrushBlob,
    #[error("invalid brush input: {0}")]
    InvalidBrushInput(String),
    #[error("invalid codec input: {0}")]
    InvalidInput(&'static str),
    #[error("invalid or inconsistent brush_blob in INKB v2 payload: {0}")]
    InvalidBrushBlob(String),
    #[error("zstd error: {0}")]
    Zstd(String),
}

impl From<CodecError> for DocError {
    fn from(err: CodecError) -> Self {
        let kind = match err {
            CodecError::MissingBrushBlob
            | CodecError::InvalidBrushInput(_)
            | CodecError::InvalidInput(_) => std::io::ErrorKind::InvalidInput,
            _ => std::io::ErrorKind::InvalidData,
        };
        Self::Io(std::io::Error::new(kind, err.to_string()))
    }
}

impl From<CodecError> for InkCoreError {
    fn from(err: CodecError) -> Self {
        match err {
            CodecError::MissingBrushBlob
            | CodecError::InvalidBrushInput(_)
            | CodecError::InvalidInput(_) => Self::InvalidArgument {
                detail: err.to_string(),
            },
            _ => Self::CorruptPackage {
                detail: err.to_string(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_mask_for_brush_matches_spec_05_verbatim() {
        let vector_mask = ChannelMask::WIDTH | ChannelMask::AUDIO_OFFSET;
        assert_eq!(vector_mask, 0x21);

        for brush in [
            BrushKind::Ballpoint,
            BrushKind::Fountain,
            BrushKind::Technical,
            BrushKind::Highlighter,
            BrushKind::Dashed,
            BrushKind::MaskingTape,
        ] {
            let mask = ChannelMask::for_brush(brush);
            assert_eq!(mask.bits(), vector_mask);
            assert!(mask.has(ChannelMask::WIDTH));
            assert!(mask.has(ChannelMask::AUDIO_OFFSET));
            assert!(!mask.has(ChannelMask::FORCE));
            assert!(!mask.has(ChannelMask::TILT_AZIMUTH));
            assert!(!mask.has(ChannelMask::ROLL));
            assert!(!mask.has(ChannelMask::OPACITY));
            assert_eq!(mask.validate(), Ok(mask));
        }

        let calligraphy = ChannelMask::for_brush(BrushKind::Calligraphy);
        assert_eq!(
            calligraphy.bits(),
            ChannelMask::WIDTH
                | ChannelMask::TILT_AZIMUTH
                | ChannelMask::ROLL
                | ChannelMask::AUDIO_OFFSET
        );
        assert!(!calligraphy.has(ChannelMask::FORCE));
        assert!(!calligraphy.has(ChannelMask::OPACITY));

        let pencil = ChannelMask::for_brush(BrushKind::Pencil);
        assert_eq!(
            pencil.bits(),
            ChannelMask::WIDTH
                | ChannelMask::FORCE
                | ChannelMask::TILT_AZIMUTH
                | ChannelMask::ROLL
                | ChannelMask::OPACITY
                | ChannelMask::AUDIO_OFFSET
        );
        assert_eq!(pencil.bits(), 0x3F);

        let watercolor = ChannelMask::for_brush(BrushKind::Watercolor);
        assert_eq!(
            watercolor.bits(),
            ChannelMask::WIDTH
                | ChannelMask::FORCE
                | ChannelMask::OPACITY
                | ChannelMask::AUDIO_OFFSET
        );
        assert!(!watercolor.has(ChannelMask::TILT_AZIMUTH));
        assert!(!watercolor.has(ChannelMask::ROLL));
    }

    #[test]
    fn channel_mask_rejects_reserved_bits() {
        assert_eq!(ChannelMask(0x00).validate(), Ok(ChannelMask(0x00)));
        assert_eq!(ChannelMask(0x3F).validate(), Ok(ChannelMask(0x3F)));
        assert_eq!(
            ChannelMask(0x40).validate(),
            Err(CodecError::InvalidChannelMask(0x40))
        );
        assert_eq!(
            ChannelMask(0x80).validate(),
            Err(CodecError::InvalidChannelMask(0x80))
        );
        assert_eq!(
            ChannelMask(0xC1).validate(),
            Err(CodecError::InvalidChannelMask(0xC1))
        );
    }

    #[test]
    fn brush_kind_try_from_roundtrips_and_rejects_unknown() {
        let valid = [
            (0, BrushKind::Fountain),
            (1, BrushKind::Ballpoint),
            (2, BrushKind::Technical),
            (3, BrushKind::Calligraphy),
            (4, BrushKind::Pencil),
            (5, BrushKind::Highlighter),
            (6, BrushKind::Watercolor),
            (7, BrushKind::Dashed),
            (9, BrushKind::MaskingTape),
        ];

        for (disc, expected) in valid {
            assert_eq!(expected as u8, disc);
            assert_eq!(BrushKind::try_from(disc), Ok(expected));
        }

        // Discriminant 8 (Laser) is ephemeral and must not be persisted.
        assert_eq!(BrushKind::try_from(8), Err(CodecError::UnknownBrushKind(8)));
        assert_eq!(
            BrushKind::try_from(10),
            Err(CodecError::UnknownBrushKind(10))
        );
        assert_eq!(
            BrushKind::try_from(u8::MAX),
            Err(CodecError::UnknownBrushKind(u8::MAX))
        );
    }

    #[test]
    fn inks_header_matches_golden_prefix_and_validates_fields() {
        let header =
            InksStrokeHeader::new(ChannelMask::for_brush(BrushKind::Fountain)).expect("valid mask");
        let mut buf = Vec::new();
        header.encode(&mut buf);
        assert_eq!(buf, [0x49, 0x4E, 0x4B, 0x53, 0x01, 0x21]);

        let mut with_tail = buf.clone();
        with_tail.extend_from_slice(&[0x01, 0xC8, 0x01]);
        let (decoded, rest) = InksStrokeHeader::decode(&with_tail).expect("decode valid header");
        assert_eq!(decoded, header);
        assert_eq!(rest, &[0x01, 0xC8, 0x01]);

        // Truncated input
        assert_eq!(
            InksStrokeHeader::decode(&buf[..5]),
            Err(CodecError::UnexpectedEof {
                context: "INKS header",
            })
        );
        assert_eq!(
            InksStrokeHeader::decode(&[]),
            Err(CodecError::UnexpectedEof {
                context: "INKS header",
            })
        );

        // Wrong magic
        let mut bad_magic = buf.clone();
        bad_magic[3] = b'B';
        assert_eq!(
            InksStrokeHeader::decode(&bad_magic),
            Err(CodecError::InvalidMagic)
        );

        // Unsupported version
        let mut bad_version = buf.clone();
        bad_version[4] = 0x02;
        assert_eq!(
            InksStrokeHeader::decode(&bad_version),
            Err(CodecError::UnsupportedVersion(0x02))
        );

        // Reserved channel_mask bits set
        let mut bad_mask = buf;
        bad_mask[5] = 0x61;
        assert_eq!(
            InksStrokeHeader::decode(&bad_mask),
            Err(CodecError::InvalidChannelMask(0x61))
        );
        assert_eq!(
            InksStrokeHeader::new(ChannelMask(0x80)),
            Err(CodecError::InvalidChannelMask(0x80))
        );
    }

    #[test]
    fn inkb_header_encodes_10_bytes_and_enforces_limits() {
        let header_v1 = InkbBatchHeader::new_v1(42).expect("valid v1 count");
        let mut buf_v1 = Vec::new();
        header_v1.encode(&mut buf_v1);
        assert_eq!(buf_v1.len(), INKB_HEADER_LEN);
        assert_eq!(
            buf_v1,
            [0x49, 0x4E, 0x4B, 0x42, 0x01, 0x00, 42, 0x00, 0x00, 0x00]
        );
        let (decoded_v1, rest_v1) =
            InkbBatchHeader::decode(&buf_v1).expect("decode valid v1 header");
        assert_eq!(decoded_v1, header_v1);
        assert_eq!(rest_v1, b"");

        let header = InkbBatchHeader::new(42).expect("valid v2 count");
        assert_eq!(header, InkbBatchHeader::new_v2(42).expect("v2"));
        let mut buf = Vec::new();
        header.encode(&mut buf);
        assert_eq!(buf.len(), INKB_HEADER_LEN);
        assert_eq!(
            buf,
            [0x49, 0x4E, 0x4B, 0x42, 0x02, 0x00, 42, 0x00, 0x00, 0x00]
        );

        let (decoded, rest) = InkbBatchHeader::decode(&buf).expect("decode valid v2 batch header");
        assert_eq!(decoded, header);
        assert_eq!(rest, b"");

        // Max allowed count succeeds
        let max_hdr = InkbBatchHeader::new(MAX_STROKES_PER_BLOB).expect("max strokes allowed");
        let mut max_buf = Vec::new();
        max_hdr.encode(&mut max_buf);
        let (decoded_max, _) = InkbBatchHeader::decode(&max_buf).expect("decode max strokes");
        assert_eq!(decoded_max.stroke_count, MAX_STROKES_PER_BLOB);

        // Over limit rejected on both encode constructor and decode
        assert!(matches!(
            InkbBatchHeader::new(MAX_STROKES_PER_BLOB + 1),
            Err(CodecError::LimitExceeded(_))
        ));
        let mut over_limit = buf.clone();
        over_limit[6..10].copy_from_slice(&(MAX_STROKES_PER_BLOB + 1).to_le_bytes());
        assert!(matches!(
            InkbBatchHeader::decode(&over_limit),
            Err(CodecError::LimitExceeded(_))
        ));

        // Non-zero reserved byte rejected as UnsupportedVersion
        let mut bad_reserved = buf.clone();
        bad_reserved[5] = 0x01;
        assert_eq!(
            InkbBatchHeader::decode(&bad_reserved),
            Err(CodecError::UnsupportedVersion(0x01))
        );

        // Wrong versions (0x00, 0x03, 0x09)
        for bad_v in [0x00_u8, 0x03, 0x09] {
            let mut bad_ver = buf.clone();
            bad_ver[4] = bad_v;
            assert_eq!(
                InkbBatchHeader::decode(&bad_ver),
                Err(CodecError::UnsupportedVersion(bad_v))
            );
        }

        // Wrong magic
        let mut bad_magic = buf.clone();
        bad_magic[3] = b'S';
        assert_eq!(
            InkbBatchHeader::decode(&bad_magic),
            Err(CodecError::InvalidMagic)
        );

        // Truncated
        assert_eq!(
            InkbBatchHeader::decode(&buf[..9]),
            Err(CodecError::UnexpectedEof {
                context: "INKB header",
            })
        );
    }

    #[test]
    fn codec_error_converts_to_doc_and_core_errors() {
        let err = CodecError::InvalidChannelMask(0x80);
        let doc_err = DocError::from(err.clone());
        assert!(matches!(doc_err, DocError::Io(_)));

        let core_err = InkCoreError::from(err.clone());
        assert_eq!(
            core_err,
            InkCoreError::CorruptPackage {
                detail: err.to_string(),
            }
        );

        assert!(matches!(
            InkCoreError::from(CodecError::MissingBrushBlob),
            InkCoreError::InvalidArgument { .. }
        ));
        assert!(matches!(
            InkCoreError::from(CodecError::InvalidBrushInput("bad".to_string())),
            InkCoreError::InvalidArgument { .. }
        ));
        assert!(matches!(
            InkCoreError::from(CodecError::InvalidInput("bad input")),
            InkCoreError::InvalidArgument { .. }
        ));
        assert!(matches!(
            DocError::from(CodecError::InvalidInput("bad input")),
            DocError::Io(ref io_err) if io_err.kind() == std::io::ErrorKind::InvalidInput
        ));
        assert!(matches!(
            InkCoreError::from(CodecError::InvalidBrushBlob("corrupt".to_string())),
            InkCoreError::CorruptPackage { .. }
        ));
    }
}
