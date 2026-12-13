//! Masking tape study overlay geometry, hit-testing, reveal controller, eraser isolation,
//! CCW ribbon tessellation, and zero-dependency deterministic binary codec (`T-008`).
//!
//! Matches `docs/specs/02_brushes_geometry_and_sandbox.md` (`T-008`) and `docs/CONTRACTS.md`
//! (§2.3 `InkRibbonVertex`, §2.5 `BrushConfigC::flags` `TAPE_MODE` bits `8..=9`, §8.3
//! `EraserPreferences`, and §8.5 `all_masking_tapes_hidden`).

use core::fmt;
use std::collections::HashSet;

use ink_contracts::{pack_premul_rgba8, unpack_premul_rgba8, InkRibbonVertex};

use crate::descriptor::c_flags;
use crate::scatter::det_hypot_f64;

/// Default translucent opacity (`0.15`) applied when a masking tape is revealed
/// (`Spec 02` `T-008` §4.3).
pub const DEFAULT_REVEALED_OPACITY: f32 = 0.15;

/// Minimum permitted translucent opacity (`0.05`) for a revealed masking tape so it never
/// becomes invisible (`alpha == 0.0` is forbidden by `Spec 02` `T-008` §6).
pub const MIN_REVEALED_OPACITY: f32 = 0.05;

/// Maximum permitted translucent opacity (`0.95`) for a revealed masking tape so it remains
/// visually distinct from an opaque hidden tape (`1.0`).
pub const MAX_REVEALED_OPACITY: f32 = 0.95;

/// Default screen-space tap hit-test slop in PDF points (`hit_slop_pt = 6.0 / zoom`).
pub const DEFAULT_HIT_SLOP_SCREEN_PT: f32 = 6.0;

/// Minimum tape stroke width (pt) enforced by [`TapeGeometry::from_stroke_points`].
pub const MIN_TAPE_WIDTH_PT: f32 = 8.0;

/// Maximum tape stroke width (pt) enforced by [`TapeGeometry::from_stroke_points`].
pub const MAX_TAPE_WIDTH_PT: f32 = 64.0;

/// Binary serialization format version byte for [`MaskingTapeEntity`] and [`TapeStudyController`].
pub const TAPE_CODEC_VERSION: u8 = 0x01;

/// Defined bitmask (`bits 0..=12`) for `BrushConfigC::flags` (`docs/CONTRACTS.md` §2.5);
/// reserved upper bits `13..=31` must always remain zero.
const DEFINED_C_FLAGS_MASK: u32 = (1_u32 << 13) - 1;

/// Vertex flag bit `2` identifying masking tape geometry (`docs/CONTRACTS.md` §2.3).
const VERTEX_FLAG_TAPE: u32 = 1 << 2;

/// Vertex flag bit `4` indicating the tape is currently revealed (`is_revealed == true`),
/// signaling shaders to draw the translucent peek fill and dashed outline.
const VERTEX_FLAG_TAPE_REVEALED: u32 = 1 << 4;

/// Bit shift for encoding the 3-bit [`TapePatternKind`] discriminant inside
/// `InkRibbonVertex::flags`.
const VERTEX_FLAG_PATTERN_SHIFT: u32 = 5;

/// Bit shift for encoding a `TextureSlot(u16)` ID inside `InkRibbonVertex::flags`.
const VERTEX_FLAG_TEXTURE_SLOT_SHIFT: u32 = 16;

/// Minimum finite dimension/segment length (pt) treated as non-degenerate during tessellation.
const MIN_GEOMETRY_EPS: f64 = 1e-6;

/// Cosine threshold below which sharp polyline reversals (`> 120°`, including `180°` hairpins)
/// split the ribbon into an independent CCW segment quad.
const HAIRPIN_DOT_THRESHOLD: f64 = -0.5;

/// Minimum positive 2D cross product (`2 * area`) required to emit a CCW triangle.
const MIN_CCW_CROSS: f64 = 1e-9;

/// Upper bound on decoded centerline points per `FreeRibbon` (OOM `DoS` guard).
const MAX_DECODED_CENTERLINE_POINTS: u32 = 65_536;

/// Upper bound on cumulative decoded `FreeRibbon` centerline points across an entire
/// [`TapeStudyController`] payload (OOM `DoS` guard).
const MAX_DECODED_TOTAL_POINTS: u32 = 262_144;

/// Upper bound on decoded tapes per [`TapeStudyController`] (OOM `DoS` guard).
const MAX_DECODED_TAPES: u32 = 100_000;

/// Maximum miter extension factor at interior `FreeRibbon` joints (`<= 120°` bends).
const MAX_MITER_SCALE: f64 = 2.0;

/// Minimum serialized byte size of one `MaskingTapeEntity` body (excluding version byte):
/// `id(8) + layer_id(4) + fill(4) + pattern_tag(1) + accent(4) + revealed(1) + opacity(4)`
/// plus `geom_tag(1) + min_geom(8)` = `35` bytes.
const MIN_ENCODED_ENTITY_BODY_BYTES: usize = 35;

/// Unique monotonically allocated identifier for a [`MaskingTapeEntity`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TapeId(pub u64);

/// Geometric drawing mode for a masking tape stroke, synchronized with `BrushConfigC::flags`
/// `TAPE_MODE` bits `8..=9` (`docs/CONTRACTS.md` §2.5).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum TapeDrawMode {
    /// Freehand thick ribbon following the stylus centerline (`TAPE_MODE = 0`).
    #[default]
    Freehand = 0,
    /// Constant-width straight strip between start and end points (`TAPE_MODE = 1`).
    Line = 1,
    /// Axis-aligned rectangular mask block (`TAPE_MODE = 2`).
    Rect = 2,
}

impl TapeDrawMode {
    /// Returns the canonical 2-bit `TAPE_MODE` value (`0`, `1`, or `2`) for `BrushConfigC::flags`.
    #[must_use]
    pub const fn to_c_tape_mode_bits(self) -> u8 {
        self as u8
    }

    /// Decodes a raw `TAPE_MODE` value into [`TapeDrawMode`], falling back to
    /// [`TapeDrawMode::Freehand`] for reserved value `3` or any out-of-range input.
    #[must_use]
    pub const fn from_c_tape_mode_bits(raw: u8) -> Self {
        match raw {
            1 => Self::Line,
            2 => Self::Rect,
            _ => Self::Freehand,
        }
    }

    /// Encodes this mode into `BrushConfigC::flags` bits `8..=9` (`c_flags::TAPE_MODE_MASK`),
    /// preserving defined bits `0..=7` and `10..=12` while zeroing reserved upper bits `13..=31`.
    #[must_use]
    pub const fn encode_in_c_flags(self, base_flags: u32) -> u32 {
        let preserved = (base_flags & DEFINED_C_FLAGS_MASK) & !c_flags::TAPE_MODE_MASK;
        let mode_bits = ((self as u32) & 0b11) << c_flags::TAPE_MODE_SHIFT;
        preserved | mode_bits
    }

    /// Decodes [`TapeDrawMode`] from `BrushConfigC::flags` bits `8..=9`, ignoring reserved upper
    /// bits `13..=31` and mapping reserved value `3` to [`TapeDrawMode::Freehand`].
    #[must_use]
    pub const fn decode_from_c_flags(flags: u32) -> Self {
        let raw = ((flags & c_flags::TAPE_MODE_MASK) >> c_flags::TAPE_MODE_SHIFT) as u8;
        Self::from_c_tape_mode_bits(raw)
    }
}

/// Procedural surface pattern or custom hardware texture atlas slot for a masking tape body.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum TapePatternKind {
    /// Solid fill without pattern overlay.
    #[default]
    Solid,
    /// Procedural diagonal stripes.
    DiagonalStripes,
    /// Procedural polka dots.
    PolkaDots,
    /// Procedural cross-hatch pattern.
    CrossHatch,
    /// Procedural paper grain texture.
    PaperGrain,
    /// Custom hardware texture atlas slot identifier.
    TextureSlot(u16),
}

impl TapePatternKind {
    #[must_use]
    const fn to_tag(self) -> u8 {
        match self {
            Self::Solid => 0,
            Self::DiagonalStripes => 1,
            Self::PolkaDots => 2,
            Self::CrossHatch => 3,
            Self::PaperGrain => 4,
            Self::TextureSlot(_) => 5,
        }
    }
}

/// Page-space geometric payload of a [`MaskingTapeEntity`] in PDF points.
#[derive(Clone, Debug, PartialEq)]
pub enum TapeGeometry {
    /// Freehand constant-width ribbon along a polyline centerline.
    FreeRibbon {
        /// Ordered page-space centerline points `(x, y)` in PDF points.
        centerline: Vec<[f32; 2]>,
        /// Ribbon width in PDF points.
        width_pt: f32,
    },
    /// Constant-width straight strip between `start` and `end`.
    StraightStrip {
        /// Strip start point `(x, y)` in PDF points.
        start: [f32; 2],
        /// Strip end point `(x, y)` in PDF points.
        end: [f32; 2],
        /// Strip width in PDF points.
        width_pt: f32,
    },
    /// Axis-aligned rectangular mask block.
    Rect {
        /// Minimum X coordinate in PDF points.
        min_x: f32,
        /// Minimum Y coordinate in PDF points.
        min_y: f32,
        /// Maximum X coordinate in PDF points.
        max_x: f32,
        /// Maximum Y coordinate in PDF points.
        max_y: f32,
    },
}

impl TapeGeometry {
    /// Returns the [`TapeDrawMode`] corresponding to this geometry variant.
    #[must_use]
    pub const fn draw_mode(&self) -> TapeDrawMode {
        match self {
            Self::FreeRibbon { .. } => TapeDrawMode::Freehand,
            Self::StraightStrip { .. } => TapeDrawMode::Line,
            Self::Rect { .. } => TapeDrawMode::Rect,
        }
    }

    /// Constructs normalized [`TapeGeometry`] from raw stylus points in the requested `mode`.
    ///
    /// - Filters out any non-finite (`NaN` / `±Inf`) input points and returns `None` if no finite
    ///   points remain.
    /// - For [`TapeDrawMode::Freehand`] and [`TapeDrawMode::Line`], requires a positive finite
    ///   `width_pt` and clamps it into `[MIN_TAPE_WIDTH_PT, MAX_TAPE_WIDTH_PT]` (`[8.0, 64.0]`).
    /// - For [`TapeDrawMode::Rect`], computes the normalized bounding box (`min_x <= max_x`,
    ///   `min_y <= max_y`) across all finite input points.
    #[must_use]
    pub fn from_stroke_points(
        mode: TapeDrawMode,
        points: &[[f32; 2]],
        width_pt: f32,
    ) -> Option<Self> {
        let mut finite_iter = points
            .iter()
            .copied()
            .filter(|&[x, y]| x.is_finite() && y.is_finite());

        match mode {
            TapeDrawMode::Freehand => {
                let sanitized_w = sanitize_stroke_width(width_pt)?;
                let centerline: Vec<[f32; 2]> = finite_iter.collect();
                if centerline.is_empty() {
                    return None;
                }
                Some(Self::FreeRibbon {
                    centerline,
                    width_pt: sanitized_w,
                })
            }
            TapeDrawMode::Line => {
                let sanitized_w = sanitize_stroke_width(width_pt)?;
                let first = finite_iter.next()?;
                let last = finite_iter.next_back().unwrap_or(first);
                Some(Self::StraightStrip {
                    start: first,
                    end: last,
                    width_pt: sanitized_w,
                })
            }
            TapeDrawMode::Rect => {
                let [fx, fy] = finite_iter.next()?;
                let mut min_x = fx;
                let mut min_y = fy;
                let mut max_x = fx;
                let mut max_y = fy;
                for [x, y] in finite_iter {
                    if x < min_x {
                        min_x = x;
                    }
                    if x > max_x {
                        max_x = x;
                    }
                    if y < min_y {
                        min_y = y;
                    }
                    if y > max_y {
                        max_y = y;
                    }
                }
                Some(Self::Rect {
                    min_x,
                    min_y,
                    max_x,
                    max_y,
                })
            }
        }
    }
}

/// Error returned when decoding a binary [`MaskingTapeEntity`] or [`TapeStudyController`] payload.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TapeCodecError {
    /// Input byte slice ended before all expected fields could be read.
    UnexpectedEof,
    /// Unrecognized binary format version byte (expected [`TAPE_CODEC_VERSION`]).
    UnsupportedVersion(u8),
    /// Unrecognized [`TapeGeometry`] discriminant tag.
    InvalidGeometryTag(u8),
    /// Unrecognized [`TapePatternKind`] discriminant tag.
    InvalidPatternTag(u8),
    /// Invalid boolean byte (expected `0` or `1`).
    InvalidBoolByte(u8),
    /// Non-finite (`NaN` / `±Inf`) floating-point value encountered in payload.
    NonFiniteFloat,
    /// Negative or invalid width value encountered for ribbon or strip geometry.
    InvalidWidth,
    /// Decoded collection count exceeds the safety ceiling (OOM `DoS` protection).
    CountLimitExceeded {
        /// Count claimed by the untrusted payload.
        count: u32,
        /// Maximum permitted count.
        max: u32,
    },
    /// Invalid reserved [`TapeId`] (`TapeId(0)`) encountered inside a [`TapeStudyController`]
    /// payload.
    InvalidTapeId,
    /// Duplicate [`TapeId`] encountered inside a [`TapeStudyController`] payload.
    DuplicateTapeId(u64),
    /// Unexpected trailing bytes remained after decoding the payload.
    TrailingBytes(usize),
}

impl fmt::Display for TapeCodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedEof => f.write_str("unexpected end of masking tape binary payload"),
            Self::UnsupportedVersion(v) => {
                write!(
                    f,
                    "unsupported masking tape codec version {v:#04x} (expected {TAPE_CODEC_VERSION:#04x})"
                )
            }
            Self::InvalidGeometryTag(tag) => {
                write!(f, "invalid masking tape geometry tag {tag}")
            }
            Self::InvalidPatternTag(tag) => {
                write!(f, "invalid masking tape pattern tag {tag}")
            }
            Self::InvalidBoolByte(b) => {
                write!(f, "invalid boolean byte {b:#04x} in masking tape payload")
            }
            Self::NonFiniteFloat => {
                f.write_str("non-finite floating-point value in masking tape payload")
            }
            Self::InvalidWidth => f.write_str("invalid negative width in masking tape payload"),
            Self::CountLimitExceeded { count, max } => {
                write!(
                    f,
                    "masking tape payload count {count} exceeds safety ceiling {max}"
                )
            }
            Self::InvalidTapeId => {
                f.write_str("invalid reserved TapeId(0) in masking tape controller payload")
            }
            Self::DuplicateTapeId(id) => {
                write!(
                    f,
                    "duplicate TapeId({id}) in masking tape controller payload"
                )
            }
            Self::TrailingBytes(rem) => {
                write!(f, "{rem} unexpected trailing bytes in masking tape payload")
            }
        }
    }
}

impl std::error::Error for TapeCodecError {}

/// Study masking tape overlay entity isolated from normal handwriting strokes (`Spec 02` `T-008`).
#[derive(Clone, Debug, PartialEq)]
pub struct MaskingTapeEntity {
    /// Unique identifier within a page or [`TapeStudyController`].
    pub id: TapeId,
    /// Owning page layer identifier (`T-011` `ClearLayer` isolation parity).
    pub layer_id: u32,
    /// Page-space geometry (`FreeRibbon`, `StraightStrip`, or `Rect`).
    pub geometry: TapeGeometry,
    /// Base fill color in canonical little-endian premultiplied `RGBA8` (`0xAA_BB_GG_RR`).
    pub fill_rgba8: u32,
    /// Procedural surface pattern or custom hardware texture atlas slot.
    pub pattern: TapePatternKind,
    /// Pattern accent color in canonical little-endian premultiplied `RGBA8` (`0xAA_BB_GG_RR`).
    pub pattern_accent_rgba8: u32,
    /// Reveal state: `false` = opaque hidden cover (`1.0`), `true` = translucent peek (`~0.15`).
    pub is_revealed: bool,
    /// Configured translucent opacity when `is_revealed == true` (clamped to `[0.05, 0.95]`).
    pub revealed_opacity: f32,
}

impl MaskingTapeEntity {
    /// Returns the effective opacity for rendering this tape:
    /// - `1.0` when `is_revealed == false` (fully opaque cover)
    /// - `revealed_opacity.clamp(MIN_REVEALED_OPACITY, MAX_REVEALED_OPACITY)` (`[0.05, 0.95]`)
    ///   when `is_revealed == true` (or [`DEFAULT_REVEALED_OPACITY`] if `revealed_opacity` is
    ///   non-finite). Never returns `0.0`.
    #[must_use]
    pub fn effective_opacity(&self) -> f32 {
        if self.is_revealed {
            if self.revealed_opacity.is_finite() {
                self.revealed_opacity
                    .clamp(MIN_REVEALED_OPACITY, MAX_REVEALED_OPACITY)
            } else {
                DEFAULT_REVEALED_OPACITY
            }
        } else {
            1.0
        }
    }

    /// Returns the effective premultiplied `RGBA8` (`0xAA_BB_GG_RR`) fill color after applying
    /// [`Self::effective_opacity`].
    ///
    /// Un-premultiplies `self.fill_rgba8` to recover base RGB so that:
    /// - Hidden tapes (`is_revealed == false`) are always fully opaque (`alpha == 255`), even if
    ///   `self.fill_rgba8` carried a low or zero alpha byte (`Spec 02` `T-008` §4.3).
    /// - Revealed tapes (`is_revealed == true`) always carry a non-zero alpha byte scaled by
    ///   [`Self::effective_opacity`] (`>= 13` at `MIN_REVEALED_OPACITY = 0.05`, `38` at `0.15`),
    ///   never `0` (`Spec 02` `T-008` §6), while preserving premultiplied invariants
    ///   (`r, g, b <= a`).
    #[must_use]
    pub fn effective_fill_rgba8(&self) -> u32 {
        let [base_r, base_g, base_b] = unpremul_rgb8(self.fill_rgba8);
        if !self.is_revealed {
            return pack_premul_rgba8(base_r, base_g, base_b, 255);
        }
        let opacity = f64::from(self.effective_opacity());
        let out_a = scale_channel_u8(255, opacity).max(1);
        let out_r = scale_channel_u8(base_r, opacity).min(out_a);
        let out_g = scale_channel_u8(base_g, opacity).min(out_a);
        let out_b = scale_channel_u8(base_b, opacity).min(out_a);
        pack_premul_rgba8(out_r, out_g, out_b, out_a)
    }

    /// Evaluates the `docs/CONTRACTS.md` §8.3 `EraserPreferences` isolation contract:
    /// - Normal eraser (`erase_masking_tapes == false`) returns `false` (tapes are protected).
    /// - Highlighter-only eraser (`erase_highlighter_only == true`) returns `false`.
    /// - Returns `true` exclusively when `!erase_highlighter_only && erase_masking_tapes`.
    #[must_use]
    pub const fn is_erasable_by_eraser(
        &self,
        erase_highlighter_only: bool,
        erase_masking_tapes: bool,
    ) -> bool {
        let _ = self;
        !erase_highlighter_only && erase_masking_tapes
    }

    /// Serializes this entity into a deterministic zero-dependency versioned (`0x01`)
    /// little-endian IEEE-754 binary byte vector.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64);
        out.push(TAPE_CODEC_VERSION);
        encode_entity_body(self, &mut out);
        out
    }

    /// Deserializes a [`MaskingTapeEntity`] from a deterministic versioned (`0x01`) binary
    /// payload, validating format version, tags, finiteness, bounds, and exact byte length.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, TapeCodecError> {
        let mut cursor = bytes;
        let version = read_u8(&mut cursor)?;
        if version != TAPE_CODEC_VERSION {
            return Err(TapeCodecError::UnsupportedVersion(version));
        }
        let mut total_points = 0_u32;
        let entity = decode_entity_body(&mut cursor, &mut total_points)?;
        if !cursor.is_empty() {
            return Err(TapeCodecError::TrailingBytes(cursor.len()));
        }
        Ok(entity)
    }
}

/// Page-scoped controller managing masking tape overlays, z-order hit-testing, individual and
/// bulk reveal states, eraser/layer isolation, tessellation, and binary persistence (`T-008`).
#[derive(Clone, Debug, PartialEq)]
pub struct TapeStudyController {
    tapes: Vec<MaskingTapeEntity>,
    next_id: u64,
    /// Whether masking tapes are included during PDF/image export (`true` by default).
    pub export_include_tape: bool,
}

impl Default for TapeStudyController {
    fn default() -> Self {
        Self::new()
    }
}

impl TapeStudyController {
    /// Creates an empty [`TapeStudyController`] with monotonic IDs starting at `1` and
    /// `export_include_tape = true`.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            tapes: Vec::new(),
            next_id: 1,
            export_include_tape: true,
        }
    }

    /// Allocates the next unique monotonic non-zero [`TapeId`] (`1..`) in O(N) worst-case time.
    pub fn allocate_id(&mut self) -> TapeId {
        let mut candidate = if self.next_id == 0 { 1 } else { self.next_id };
        if self.tapes.iter().any(|t| t.id.0 == candidate) {
            let max_existing = self.tapes.iter().map(|t| t.id.0).max().unwrap_or(0);
            candidate = max_existing.checked_add(1).unwrap_or_else(|| {
                // Pigeonhole principle: with N tapes, at least one ID in 1..=(N + 1) is free.
                let mut used = vec![false; self.tapes.len().saturating_add(2)];
                for tape in &self.tapes {
                    if let Ok(idx) = usize::try_from(tape.id.0) {
                        if let Some(slot) = used.get_mut(idx) {
                            *slot = true;
                        }
                    }
                }
                used.iter()
                    .enumerate()
                    .skip(1)
                    .find_map(|(idx, &is_used)| (!is_used).then_some(idx as u64))
                    .unwrap_or(1)
            });
        }
        self.next_id = candidate.saturating_add(1);
        TapeId(candidate)
    }

    /// Appends a masking tape to the top of the z-order stack and returns its assigned [`TapeId`].
    ///
    /// If `tape.id.0 == 0` or collides with an existing tape, allocates a fresh unique ID;
    /// otherwise preserves `tape.id` and advances `next_id` past it.
    pub fn add_tape(&mut self, mut tape: MaskingTapeEntity) -> TapeId {
        let collides = tape.id.0 == 0 || self.tapes.iter().any(|existing| existing.id == tape.id);
        if collides {
            tape.id = self.allocate_id();
        } else {
            let advanced = tape.id.0.saturating_add(1);
            if advanced > self.next_id {
                self.next_id = advanced;
            }
        }
        let id = tape.id;
        self.tapes.push(tape);
        id
    }

    /// Removes and returns the tape matching `id`, preserving z-order of all remaining tapes.
    pub fn remove_tape(&mut self, id: TapeId) -> Option<MaskingTapeEntity> {
        let idx = self.tapes.iter().position(|t| t.id == id)?;
        Some(self.tapes.remove(idx))
    }

    /// Returns a shared reference to the tape with `id`, if present.
    #[must_use]
    pub fn get(&self, id: TapeId) -> Option<&MaskingTapeEntity> {
        self.tapes.iter().find(|t| t.id == id)
    }

    /// Returns a mutable reference to the tape with `id`, if present.
    pub fn get_mut(&mut self, id: TapeId) -> Option<&mut MaskingTapeEntity> {
        self.tapes.iter_mut().find(|t| t.id == id)
    }

    /// Returns all managed masking tapes ordered bottom-to-top by z-order.
    #[must_use]
    pub fn tapes(&self) -> &[MaskingTapeEntity] {
        &self.tapes
    }

    /// Returns the number of managed masking tapes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.tapes.len()
    }

    /// Returns `true` when no masking tapes are present.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tapes.is_empty()
    }

    /// Performs exact hit-testing in page coordinates with tap tolerance `hit_slop_pt`.
    ///
    /// Evaluates tapes top-to-bottom (`iter().rev()`) so the topmost (most recently added)
    /// overlapping tape wins. Returns `None` on non-finite (`NaN` / `±Inf`) coordinates or slop.
    #[must_use]
    pub fn hit_test(&self, page_pt: [f32; 2], hit_slop_pt: f32) -> Option<TapeId> {
        let [px, py] = page_pt;
        if !px.is_finite() || !py.is_finite() || !hit_slop_pt.is_finite() {
            return None;
        }
        let slop = f64::from(hit_slop_pt.max(0.0));
        self.tapes
            .iter()
            .rev()
            .find(|tape| hit_test_geometry(&tape.geometry, page_pt, slop, HitSlopShape::Box))
            .map(|tape| tape.id)
    }

    /// Performs zoom-compensated hit-testing using `hit_slop_pt = 6.0 / zoom.max(0.1)`
    /// (`DEFAULT_HIT_SLOP_SCREEN_PT`). Returns `None` if `zoom` or `page_pt` is non-finite.
    #[must_use]
    pub fn hit_test_at_zoom(&self, page_pt: [f32; 2], zoom: f32) -> Option<TapeId> {
        if !zoom.is_finite() {
            return None;
        }
        let hit_slop_pt = DEFAULT_HIT_SLOP_SCREEN_PT / zoom.max(0.1);
        self.hit_test(page_pt, hit_slop_pt)
    }

    /// Toggles `is_revealed` on the tape matching `id`, returning the new reveal state.
    pub fn toggle_reveal(&mut self, id: TapeId) -> Option<bool> {
        let tape = self.get_mut(id)?;
        tape.is_revealed = !tape.is_revealed;
        Some(tape.is_revealed)
    }

    /// Sets `is_revealed = false` on all managed tapes (global `"All Hidden"` study mode).
    pub fn hide_all_tapes(&mut self) {
        self.set_all_revealed(false);
    }

    /// Sets `is_revealed = true` on all managed tapes (global `"All Display"` study mode).
    pub fn reveal_all_tapes(&mut self) {
        self.set_all_revealed(true);
    }

    /// Bulk-sets `is_revealed` on every managed masking tape.
    pub fn set_all_revealed(&mut self, revealed: bool) {
        for tape in &mut self.tapes {
            tape.is_revealed = revealed;
        }
    }

    /// Returns `true` when no managed tape is currently revealed (`is_revealed == false` for all).
    #[must_use]
    pub fn all_hidden(&self) -> bool {
        self.tapes.iter().all(|t| !t.is_revealed)
    }

    /// Returns `true` when at least one tape exists and every managed tape is revealed.
    #[must_use]
    pub fn all_revealed(&self) -> bool {
        !self.tapes.is_empty() && self.tapes.iter().all(|t| t.is_revealed)
    }

    /// Attempts to erase the topmost masking tape intersecting `(page_pt, radius_pt)` subject to
    /// `docs/CONTRACTS.md` §8.3 `EraserPreferences` isolation rules.
    ///
    /// Always returns `None` (protecting all tapes) when `erase_masking_tapes == false` (normal
    /// eraser) or `erase_highlighter_only == true`, or when `page_pt` / `radius_pt` is invalid.
    pub fn erase_at_point(
        &mut self,
        page_pt: [f32; 2],
        radius_pt: f32,
        erase_highlighter_only: bool,
        erase_masking_tapes: bool,
    ) -> Option<MaskingTapeEntity> {
        if erase_highlighter_only || !erase_masking_tapes {
            return None;
        }
        let [px, py] = page_pt;
        if !px.is_finite() || !py.is_finite() || !radius_pt.is_finite() || radius_pt < 0.0 {
            return None;
        }
        let slop = f64::from(radius_pt);
        let idx = self.tapes.iter().rposition(|tape| {
            tape.is_erasable_by_eraser(erase_highlighter_only, erase_masking_tapes)
                && hit_test_geometry(&tape.geometry, page_pt, slop, HitSlopShape::Circle)
        })?;
        Some(self.tapes.remove(idx))
    }

    /// Removes all masking tapes on `layer_id` only when `include_tapes == true` (`T-011`
    /// `ClearLayer` parity), returning the removed [`TapeId`]s.
    ///
    /// When `include_tapes == false`, leaves all masking tapes untouched and returns an empty
    /// vector so `"Clear Handwriting"` never destroys study tapes.
    pub fn remove_layer_tapes(&mut self, layer_id: u32, include_tapes: bool) -> Vec<TapeId> {
        if !include_tapes {
            return Vec::new();
        }
        let mut removed = Vec::new();
        self.tapes.retain(|tape| {
            if tape.layer_id == layer_id {
                removed.push(tape.id);
                false
            } else {
                true
            }
        });
        removed
    }

    /// Computes the finite normalized page-space axis-aligned bounding box
    /// `([min_x, min_y], [max_x, max_y])` of `tape` for R*-Tree spatial indexing (`T-011`).
    ///
    /// Returns `([0.0, 0.0], [0.0, 0.0])` if `tape.geometry` contains no finite coordinates.
    #[must_use]
    pub fn aabb_of(tape: &MaskingTapeEntity) -> ([f32; 2], [f32; 2]) {
        match &tape.geometry {
            TapeGeometry::Rect {
                min_x,
                min_y,
                max_x,
                max_y,
            } => {
                if min_x.is_finite() && min_y.is_finite() && max_x.is_finite() && max_y.is_finite()
                {
                    (
                        [min_x.min(*max_x), min_y.min(*max_y)],
                        [min_x.max(*max_x), min_y.max(*max_y)],
                    )
                } else {
                    ([0.0, 0.0], [0.0, 0.0])
                }
            }
            TapeGeometry::StraightStrip {
                start: [sx, sy],
                end: [ex, ey],
                width_pt,
            } => {
                if !sx.is_finite() || !sy.is_finite() || !ex.is_finite() || !ey.is_finite() {
                    return ([0.0, 0.0], [0.0, 0.0]);
                }
                let half_w = sanitize_positive_half_width(*width_pt);
                let x0 = clamp_f64_to_f32(f64::from(sx.min(*ex)) - half_w);
                let y0 = clamp_f64_to_f32(f64::from(sy.min(*ey)) - half_w);
                let x1 = clamp_f64_to_f32(f64::from(sx.max(*ex)) + half_w);
                let y1 = clamp_f64_to_f32(f64::from(sy.max(*ey)) + half_w);
                ([x0, y0], [x1, y1])
            }
            TapeGeometry::FreeRibbon {
                centerline,
                width_pt,
            } => {
                let Some((min_x, min_y, max_x, max_y)) = finite_points_bounds_f64(centerline)
                else {
                    return ([0.0, 0.0], [0.0, 0.0]);
                };
                let half_w = sanitize_positive_half_width(*width_pt);
                (
                    [
                        clamp_f64_to_f32(min_x - half_w),
                        clamp_f64_to_f32(min_y - half_w),
                    ],
                    [
                        clamp_f64_to_f32(max_x + half_w),
                        clamp_f64_to_f32(max_y + half_w),
                    ],
                )
            }
        }
    }

    /// Appends valid CCW triangle geometry for `tape` into `out_verts` and `out_indices`.
    ///
    /// Applies [`MaskingTapeEntity::effective_fill_rgba8`] (full opacity when hidden; clamped
    /// `[0.05, 0.95]` translucent premultiplied `RGBA8`, default `0.15`, when revealed), sets
    /// `InkRibbonVertex::flags` bit `2` (`TAPE`) along with pattern and reveal metadata, emits
    /// zero `NaN` values, and maintains `out_indices.len() % 3 == 0`.
    pub fn tessellate_tape(
        tape: &MaskingTapeEntity,
        out_verts: &mut Vec<InkRibbonVertex>,
        out_indices: &mut Vec<u32>,
    ) {
        let rgba_packed = tape.effective_fill_rgba8();
        let flags = encode_tape_vertex_flags(tape.pattern, tape.is_revealed);

        match &tape.geometry {
            TapeGeometry::Rect {
                min_x,
                min_y,
                max_x,
                max_y,
            } => tessellate_rect(
                *min_x,
                *min_y,
                *max_x,
                *max_y,
                rgba_packed,
                flags,
                out_verts,
                out_indices,
            ),
            TapeGeometry::StraightStrip {
                start,
                end,
                width_pt,
            } => tessellate_straight_strip(
                *start,
                *end,
                *width_pt,
                rgba_packed,
                flags,
                out_verts,
                out_indices,
            ),
            TapeGeometry::FreeRibbon {
                centerline,
                width_pt,
            } => tessellate_free_ribbon(
                centerline,
                *width_pt,
                rgba_packed,
                flags,
                out_verts,
                out_indices,
            ),
        }
    }

    /// Clears `out_verts` and `out_indices` and tessellates all visible masking tapes in z-order.
    ///
    /// When `for_export == true` and `self.export_include_tape == false`, leaves both buffers
    /// empty so exported PDFs/images omit study tapes.
    pub fn tessellate_visible_tapes(
        &self,
        for_export: bool,
        out_verts: &mut Vec<InkRibbonVertex>,
        out_indices: &mut Vec<u32>,
    ) {
        out_verts.clear();
        out_indices.clear();
        if for_export && !self.export_include_tape {
            return;
        }
        for tape in &self.tapes {
            Self::tessellate_tape(tape, out_verts, out_indices);
        }
    }

    /// Serializes the full controller state (`tapes`, `next_id`, `export_include_tape`) into a
    /// deterministic zero-dependency versioned (`0x01`) little-endian binary byte vector.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(14 + self.tapes.len().saturating_mul(48));
        out.push(TAPE_CODEC_VERSION);
        out.extend_from_slice(&self.next_id.to_le_bytes());
        out.push(u8::from(self.export_include_tape));
        let count = u32::try_from(self.tapes.len()).unwrap_or(u32::MAX);
        out.extend_from_slice(&count.to_le_bytes());
        for tape in self.tapes.iter().take(count as usize) {
            encode_entity_body(tape, &mut out);
        }
        out
    }

    /// Deserializes a [`TapeStudyController`] from a deterministic versioned (`0x01`) binary
    /// payload, enforcing OOM `DoS` ceilings, tag/version checks, and exact byte length.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, TapeCodecError> {
        let mut cursor = bytes;
        let version = read_u8(&mut cursor)?;
        if version != TAPE_CODEC_VERSION {
            return Err(TapeCodecError::UnsupportedVersion(version));
        }
        let next_id = read_u64(&mut cursor)?;
        let export_include_tape = read_bool(&mut cursor)?;
        let count = read_u32(&mut cursor)?;
        if count > MAX_DECODED_TAPES {
            return Err(TapeCodecError::CountLimitExceeded {
                count,
                max: MAX_DECODED_TAPES,
            });
        }
        let count_usize = count as usize;
        let min_needed = count_usize
            .checked_mul(MIN_ENCODED_ENTITY_BODY_BYTES)
            .ok_or(TapeCodecError::UnexpectedEof)?;
        if cursor.len() < min_needed {
            return Err(TapeCodecError::UnexpectedEof);
        }
        let mut tapes = Vec::with_capacity(count_usize);
        let mut seen_ids = HashSet::with_capacity(count_usize);
        let mut total_points = 0_u32;
        for _ in 0..count_usize {
            let tape = decode_entity_body(&mut cursor, &mut total_points)?;
            if tape.id.0 == 0 {
                return Err(TapeCodecError::InvalidTapeId);
            }
            if !seen_ids.insert(tape.id.0) {
                return Err(TapeCodecError::DuplicateTapeId(tape.id.0));
            }
            tapes.push(tape);
        }
        if !cursor.is_empty() {
            return Err(TapeCodecError::TrailingBytes(cursor.len()));
        }
        Ok(Self {
            tapes,
            next_id,
            export_include_tape,
        })
    }
}

#[inline]
fn sanitize_stroke_width(width_pt: f32) -> Option<f32> {
    if width_pt.is_finite() && width_pt > 0.0 {
        Some(width_pt.clamp(MIN_TAPE_WIDTH_PT, MAX_TAPE_WIDTH_PT))
    } else {
        None
    }
}

#[inline]
fn sanitize_positive_half_width(width_pt: f32) -> f64 {
    if width_pt.is_finite() && width_pt > 0.0 {
        0.5 * f64::from(width_pt)
    } else {
        0.0
    }
}

#[inline]
fn clamp_f64_to_f32(val: f64) -> f32 {
    val.clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32
}

#[inline]
fn unpremul_rgb8(packed: u32) -> [u8; 3] {
    let [r, g, b, a] = unpack_premul_rgba8(packed);
    if a == 255 || a == 0 {
        return [r, g, b];
    }
    let a32 = u32::from(a);
    let half = a32 / 2;
    let ur = ((u32::from(r) * 255 + half) / a32).min(255) as u8;
    let ug = ((u32::from(g) * 255 + half) / a32).min(255) as u8;
    let ub = ((u32::from(b) * 255 + half) / a32).min(255) as u8;
    [ur, ug, ub]
}

#[inline]
fn scale_channel_u8(channel: u8, alpha: f64) -> u8 {
    f64::from(channel).mul_add(alpha, 0.5).clamp(0.0, 255.0) as u8
}

#[inline]
fn encode_tape_vertex_flags(pattern: TapePatternKind, is_revealed: bool) -> u32 {
    let mut flags = VERTEX_FLAG_TAPE;
    if is_revealed {
        flags |= VERTEX_FLAG_TAPE_REVEALED;
    }
    flags |= (u32::from(pattern.to_tag()) & 0b111) << VERTEX_FLAG_PATTERN_SHIFT;
    if let TapePatternKind::TextureSlot(slot) = pattern {
        flags |= u32::from(slot) << VERTEX_FLAG_TEXTURE_SLOT_SHIFT;
    }
    flags
}

fn finite_points_bounds_f64(points: &[[f32; 2]]) -> Option<(f64, f64, f64, f64)> {
    let mut iter = points
        .iter()
        .copied()
        .filter(|&[x, y]| x.is_finite() && y.is_finite());
    let [fx, fy] = iter.next()?;
    let mut min_x = f64::from(fx);
    let mut min_y = f64::from(fy);
    let mut max_x = min_x;
    let mut max_y = min_y;
    for [x, y] in iter {
        let xf = f64::from(x);
        let yf = f64::from(y);
        if xf < min_x {
            min_x = xf;
        }
        if xf > max_x {
            max_x = xf;
        }
        if yf < min_y {
            min_y = yf;
        }
        if yf > max_y {
            max_y = yf;
        }
    }
    Some((min_x, min_y, max_x, max_y))
}

fn point_to_segment_dist_f64(pt: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f64 {
    let [px, py] = pt;
    let [ax, ay] = a;
    let [bx, by] = b;
    let px = f64::from(px);
    let py = f64::from(py);
    let ax = f64::from(ax);
    let ay = f64::from(ay);
    let bx = f64::from(bx);
    let by = f64::from(by);

    let dx = bx - ax;
    let dy = by - ay;
    let len_sq = dx.mul_add(dx, dy * dy);
    if !len_sq.is_finite() || len_sq <= 1e-18 {
        return det_hypot_f64(px - ax, py - ay);
    }
    let proj = (px - ax).mul_add(dx, (py - ay) * dy);
    let t = (proj / len_sq).clamp(0.0, 1.0);
    let cx = dx.mul_add(t, ax);
    let cy = dy.mul_add(t, ay);
    det_hypot_f64(px - cx, py - cy)
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum HitSlopShape {
    /// Box-expanded tolerance matching `Spec 02` `T-008` §4.1 tap hit-testing on `Rect`.
    Box,
    /// Circular Euclidean distance matching a round eraser brush radius.
    Circle,
}

fn hit_test_geometry(
    geometry: &TapeGeometry,
    page_pt: [f32; 2],
    slop: f64,
    rect_slop_shape: HitSlopShape,
) -> bool {
    let [pt_x, pt_y] = page_pt;
    let px = f64::from(pt_x);
    let py = f64::from(pt_y);

    match geometry {
        TapeGeometry::Rect {
            min_x,
            min_y,
            max_x,
            max_y,
        } => {
            if !min_x.is_finite() || !min_y.is_finite() || !max_x.is_finite() || !max_y.is_finite()
            {
                return false;
            }
            let x0 = f64::from(min_x.min(*max_x));
            let x1 = f64::from(min_x.max(*max_x));
            let y0 = f64::from(min_y.min(*max_y));
            let y1 = f64::from(min_y.max(*max_y));
            match rect_slop_shape {
                HitSlopShape::Box => {
                    px >= x0 - slop && px <= x1 + slop && py >= y0 - slop && py <= y1 + slop
                }
                HitSlopShape::Circle => {
                    let dx = px - px.clamp(x0, x1);
                    let dy = py - py.clamp(y0, y1);
                    det_hypot_f64(dx, dy) <= slop
                }
            }
        }
        TapeGeometry::StraightStrip {
            start: [sx, sy],
            end: [ex, ey],
            width_pt,
        } => {
            if !sx.is_finite()
                || !sy.is_finite()
                || !ex.is_finite()
                || !ey.is_finite()
                || !width_pt.is_finite()
                || *width_pt < 0.0
            {
                return false;
            }
            let threshold = 0.5_f64.mul_add(f64::from(*width_pt), slop);
            let min_x = f64::from(sx.min(*ex)) - threshold;
            let max_x = f64::from(sx.max(*ex)) + threshold;
            let min_y = f64::from(sy.min(*ey)) - threshold;
            let max_y = f64::from(sy.max(*ey)) + threshold;
            if px < min_x || px > max_x || py < min_y || py > max_y {
                return false;
            }
            point_to_segment_dist_f64(page_pt, [*sx, *sy], [*ex, *ey]) <= threshold
        }
        TapeGeometry::FreeRibbon {
            centerline,
            width_pt,
        } => {
            if centerline.is_empty() || !width_pt.is_finite() || *width_pt < 0.0 {
                return false;
            }
            let Some((min_x, min_y, max_x, max_y)) = finite_points_bounds_f64(centerline) else {
                return false;
            };
            let threshold = 0.5_f64.mul_add(f64::from(*width_pt), slop);
            if px < min_x - threshold
                || px > max_x + threshold
                || py < min_y - threshold
                || py > max_y + threshold
            {
                return false;
            }

            let mut prev_finite: Option<[f32; 2]> = None;
            for &[x, y] in centerline {
                if !x.is_finite() || !y.is_finite() {
                    prev_finite = None;
                    continue;
                }
                let pt = [x, y];
                if let Some(prev) = prev_finite {
                    if point_to_segment_dist_f64(page_pt, prev, pt) <= threshold {
                        return true;
                    }
                } else if det_hypot_f64(px - f64::from(x), py - f64::from(y)) <= threshold {
                    return true;
                }
                prev_finite = Some(pt);
            }
            false
        }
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

#[allow(clippy::too_many_arguments)]
fn tessellate_rect(
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    rgba_packed: u32,
    flags: u32,
    out_verts: &mut Vec<InkRibbonVertex>,
    out_indices: &mut Vec<u32>,
) {
    if !min_x.is_finite() || !min_y.is_finite() || !max_x.is_finite() || !max_y.is_finite() {
        return;
    }
    let x0 = min_x.min(max_x);
    let x1 = min_x.max(max_x);
    let y0 = min_y.min(max_y);
    let y1 = min_y.max(max_y);
    let span_x = f64::from(x1) - f64::from(x0);
    let span_y = f64::from(y1) - f64::from(y0);
    if !span_x.is_finite()
        || !span_y.is_finite()
        || span_x <= MIN_GEOMETRY_EPS
        || span_y <= MIN_GEOMETRY_EPS
    {
        return;
    }
    let Ok(base) = u32::try_from(out_verts.len()) else {
        return;
    };
    if base.checked_add(4).is_none() {
        return;
    }

    let arc_end = clamp_f64_to_f32(span_x);
    out_verts.push(InkRibbonVertex {
        pos: [x0, y0],
        rgba_packed,
        edge_dist: -1.0,
        arc_length: 0.0,
        flags,
    });
    out_verts.push(InkRibbonVertex {
        pos: [x1, y0],
        rgba_packed,
        edge_dist: -1.0,
        arc_length: arc_end,
        flags,
    });
    out_verts.push(InkRibbonVertex {
        pos: [x1, y1],
        rgba_packed,
        edge_dist: 1.0,
        arc_length: arc_end,
        flags,
    });
    out_verts.push(InkRibbonVertex {
        pos: [x0, y1],
        rgba_packed,
        edge_dist: 1.0,
        arc_length: 0.0,
        flags,
    });

    // Both triangles are strictly CCW: cross = (x1 - x0) * (y1 - y0) > 0.
    out_indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

fn tessellate_square_cap(
    center: [f32; 2],
    half_w: f64,
    rgba_packed: u32,
    flags: u32,
    out_verts: &mut Vec<InkRibbonVertex>,
    out_indices: &mut Vec<u32>,
) {
    let [cx, cy] = center;
    let x0 = (f64::from(cx) - half_w) as f32;
    let y0 = (f64::from(cy) - half_w) as f32;
    let x1 = (f64::from(cx) + half_w) as f32;
    let y1 = (f64::from(cy) + half_w) as f32;
    tessellate_rect(x0, y0, x1, y1, rgba_packed, flags, out_verts, out_indices);
}

#[allow(clippy::too_many_arguments)]
fn push_segment_ccw_quad(
    a: [f32; 2],
    b: [f32; 2],
    half_w: f64,
    arc_start: f32,
    arc_end: f32,
    rgba_packed: u32,
    flags: u32,
    out_verts: &mut Vec<InkRibbonVertex>,
    out_indices: &mut Vec<u32>,
) {
    let [ax, ay] = a;
    let [bx, by] = b;
    let dx = f64::from(bx) - f64::from(ax);
    let dy = f64::from(by) - f64::from(ay);
    let seg_len = det_hypot_f64(dx, dy);
    if !seg_len.is_finite() || seg_len <= MIN_GEOMETRY_EPS {
        return;
    }
    let nx = -dy / seg_len;
    let ny = dx / seg_len;

    let al = [
        nx.mul_add(half_w, f64::from(ax)) as f32,
        ny.mul_add(half_w, f64::from(ay)) as f32,
    ];
    let ar = [
        (-nx).mul_add(half_w, f64::from(ax)) as f32,
        (-ny).mul_add(half_w, f64::from(ay)) as f32,
    ];
    let bl = [
        nx.mul_add(half_w, f64::from(bx)) as f32,
        ny.mul_add(half_w, f64::from(by)) as f32,
    ];
    let br = [
        (-nx).mul_add(half_w, f64::from(bx)) as f32,
        (-ny).mul_add(half_w, f64::from(by)) as f32,
    ];

    if !al.iter().all(|v| v.is_finite())
        || !ar.iter().all(|v| v.is_finite())
        || !bl.iter().all(|v| v.is_finite())
        || !br.iter().all(|v| v.is_finite())
    {
        return;
    }

    let Ok(base) = u32::try_from(out_verts.len()) else {
        return;
    };
    if base.checked_add(4).is_none() {
        return;
    }

    if tri_cross_f64(ar, br, bl) <= MIN_CCW_CROSS || tri_cross_f64(ar, bl, al) <= MIN_CCW_CROSS {
        return;
    }

    out_verts.push(InkRibbonVertex {
        pos: al,
        rgba_packed,
        edge_dist: -1.0,
        arc_length: arc_start,
        flags,
    });
    out_verts.push(InkRibbonVertex {
        pos: ar,
        rgba_packed,
        edge_dist: 1.0,
        arc_length: arc_start,
        flags,
    });
    out_verts.push(InkRibbonVertex {
        pos: bl,
        rgba_packed,
        edge_dist: -1.0,
        arc_length: arc_end,
        flags,
    });
    out_verts.push(InkRibbonVertex {
        pos: br,
        rgba_packed,
        edge_dist: 1.0,
        arc_length: arc_end,
        flags,
    });

    out_indices.extend_from_slice(&[base + 1, base + 3, base + 2, base + 1, base + 2, base]);
}

fn tessellate_straight_strip(
    start: [f32; 2],
    end: [f32; 2],
    width_pt: f32,
    rgba_packed: u32,
    flags: u32,
    out_verts: &mut Vec<InkRibbonVertex>,
    out_indices: &mut Vec<u32>,
) {
    let [sx, sy] = start;
    let [ex, ey] = end;
    if !sx.is_finite()
        || !sy.is_finite()
        || !ex.is_finite()
        || !ey.is_finite()
        || !width_pt.is_finite()
        || width_pt <= 1e-6
    {
        return;
    }
    let half_w = 0.5 * f64::from(width_pt);
    let seg_len = det_hypot_f64(f64::from(ex) - f64::from(sx), f64::from(ey) - f64::from(sy));
    if !seg_len.is_finite() {
        return;
    }
    if seg_len <= MIN_GEOMETRY_EPS {
        tessellate_square_cap(start, half_w, rgba_packed, flags, out_verts, out_indices);
        return;
    }
    let arc_end = clamp_f64_to_f32(seg_len);
    push_segment_ccw_quad(
        start,
        end,
        half_w,
        0.0,
        arc_end,
        rgba_packed,
        flags,
        out_verts,
        out_indices,
    );
}

#[allow(clippy::too_many_arguments)]
fn push_ribbon_pair(
    pt: [f32; 2],
    tangent: [f64; 2],
    half_w: f64,
    arc_length: f32,
    rgba_packed: u32,
    flags: u32,
    out_verts: &mut Vec<InkRibbonVertex>,
) -> Option<u32> {
    let [px, py] = pt;
    let [tx, ty] = tangent;
    let nx = -ty;
    let ny = tx;
    let lx = nx.mul_add(half_w, f64::from(px)) as f32;
    let ly = ny.mul_add(half_w, f64::from(py)) as f32;
    let rx = (-nx).mul_add(half_w, f64::from(px)) as f32;
    let ry = (-ny).mul_add(half_w, f64::from(py)) as f32;
    if !lx.is_finite() || !ly.is_finite() || !rx.is_finite() || !ry.is_finite() {
        return None;
    }
    let base = u32::try_from(out_verts.len()).ok()?;
    base.checked_add(2)?;
    out_verts.push(InkRibbonVertex {
        pos: [lx, ly],
        rgba_packed,
        edge_dist: -1.0,
        arc_length,
        flags,
    });
    out_verts.push(InkRibbonVertex {
        pos: [rx, ry],
        rgba_packed,
        edge_dist: 1.0,
        arc_length,
        flags,
    });
    Some(base)
}

fn push_ccw_quad_between_pairs(
    prev_base: u32,
    cur_base: u32,
    out_verts: &[InkRibbonVertex],
    out_indices: &mut Vec<u32>,
) -> bool {
    let (Some(vl0), Some(vr0), Some(vl1), Some(vr1)) = (
        out_verts.get(prev_base as usize),
        out_verts.get((prev_base + 1) as usize),
        out_verts.get(cur_base as usize),
        out_verts.get((cur_base + 1) as usize),
    ) else {
        return false;
    };

    let c1 = tri_cross_f64(vr0.pos, vr1.pos, vl1.pos);
    let c2 = tri_cross_f64(vr0.pos, vl1.pos, vl0.pos);
    if c1 > MIN_CCW_CROSS && c2 > MIN_CCW_CROSS {
        out_indices.extend_from_slice(&[
            prev_base + 1,
            cur_base + 1,
            cur_base,
            prev_base + 1,
            cur_base,
            prev_base,
        ]);
        true
    } else {
        false
    }
}

fn segment_unit_tangent(a: [f32; 2], b: [f32; 2]) -> Option<([f64; 2], f64)> {
    let [ax, ay] = a;
    let [bx, by] = b;
    let dx = f64::from(bx) - f64::from(ax);
    let dy = f64::from(by) - f64::from(ay);
    let len = det_hypot_f64(dx, dy);
    if len.is_finite() && len > MIN_GEOMETRY_EPS {
        Some(([dx / len, dy / len], len))
    } else {
        None
    }
}

fn combine_unit_tangents(
    back: Option<[f64; 2]>,
    fwd: Option<[f64; 2]>,
    fallback: [f64; 2],
) -> [f64; 2] {
    match (back, fwd) {
        (Some([bx, by]), Some([fx, fy])) => {
            let sx = bx + fx;
            let sy = by + fy;
            let len = det_hypot_f64(sx, sy);
            if len.is_finite() && len > MIN_GEOMETRY_EPS {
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

fn collapse_coincident_run(run: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let mut clean = Vec::with_capacity(run.len());
    for &pt in run {
        if let Some(&last) = clean.last() {
            if segment_unit_tangent(last, pt).is_none() {
                continue;
            }
        }
        clean.push(pt);
    }
    clean
}

#[inline]
fn miter_half_width(back: Option<[f64; 2]>, fwd: Option<[f64; 2]>, half_w: f64) -> f64 {
    if let (Some(tb), Some(tf)) = (back, fwd) {
        let dot = tb[0].mul_add(tf[0], tb[1] * tf[1]);
        let cos_half = f64::midpoint(1.0, dot).clamp(0.0, 1.0).sqrt();
        if cos_half > MIN_GEOMETRY_EPS {
            (half_w / cos_half).min(half_w * MAX_MITER_SCALE)
        } else {
            half_w * MAX_MITER_SCALE
        }
    } else {
        half_w
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_hairpin_split(
    prev_pos: [f32; 2],
    pt: [f32; 2],
    tb: [f64; 2],
    tf: [f64; 2],
    half_w: f64,
    prev_arc_f32: f32,
    cur_arc_f32: f32,
    rgba_packed: u32,
    flags: u32,
    prev_pair_base: Option<u32>,
    out_verts: &mut Vec<InkRibbonVertex>,
    out_indices: &mut Vec<u32>,
) -> Option<u32> {
    if let Some(prev_base) = prev_pair_base {
        let end_base = push_ribbon_pair(pt, tb, half_w, cur_arc_f32, rgba_packed, flags, out_verts);
        let emitted = end_base
            .is_some_and(|eb| push_ccw_quad_between_pairs(prev_base, eb, out_verts, out_indices));
        if !emitted {
            push_segment_ccw_quad(
                prev_pos,
                pt,
                half_w,
                prev_arc_f32,
                cur_arc_f32,
                rgba_packed,
                flags,
                out_verts,
                out_indices,
            );
        }
    }
    push_ribbon_pair(pt, tf, half_w, cur_arc_f32, rgba_packed, flags, out_verts)
}

fn tessellate_finite_ribbon_run(
    run: &[[f32; 2]],
    half_w: f64,
    rgba_packed: u32,
    flags: u32,
    out_verts: &mut Vec<InkRibbonVertex>,
    out_indices: &mut Vec<u32>,
) {
    let clean = collapse_coincident_run(run);
    let Some(&first_pt) = clean.first() else {
        return;
    };
    if clean.len() == 1 {
        tessellate_square_cap(first_pt, half_w, rgba_packed, flags, out_verts, out_indices);
        return;
    }

    let start_verts = out_verts.len();
    let start_indices = out_indices.len();
    let mut prev_pos = first_pt;
    let mut prev_tangent = [1.0_f64, 0.0_f64];
    let mut prev_pair_base: Option<u32> = None;
    let mut prev_arc_f32 = 0.0_f32;
    let mut arc_f64 = 0.0_f64;

    for (idx, &pt) in clean.iter().enumerate() {
        let back_tangent = if idx > 0 {
            segment_unit_tangent(prev_pos, pt).map(|(dir, len)| {
                arc_f64 += len;
                dir
            })
        } else {
            None
        };
        let fwd_tangent = clean
            .get(idx + 1)
            .and_then(|&next| segment_unit_tangent(pt, next).map(|(dir, _)| dir));
        let cur_arc_f32 = clamp_f64_to_f32(arc_f64);

        if let (Some(tb), Some(tf)) = (back_tangent, fwd_tangent) {
            if tb[0].mul_add(tf[0], tb[1] * tf[1]) < HAIRPIN_DOT_THRESHOLD {
                prev_pair_base = emit_hairpin_split(
                    prev_pos,
                    pt,
                    tb,
                    tf,
                    half_w,
                    prev_arc_f32,
                    cur_arc_f32,
                    rgba_packed,
                    flags,
                    prev_pair_base,
                    out_verts,
                    out_indices,
                );
                prev_tangent = tf;
                prev_pos = pt;
                prev_arc_f32 = cur_arc_f32;
                continue;
            }
        }

        let tangent = combine_unit_tangents(back_tangent, fwd_tangent, prev_tangent);
        prev_tangent = tangent;
        let joint_half_w = miter_half_width(back_tangent, fwd_tangent, half_w);
        let cur_base = push_ribbon_pair(
            pt,
            tangent,
            joint_half_w,
            cur_arc_f32,
            rgba_packed,
            flags,
            out_verts,
        );
        if let (Some(pb), Some(cb)) = (prev_pair_base, cur_base) {
            if !push_ccw_quad_between_pairs(pb, cb, out_verts, out_indices) {
                push_segment_ccw_quad(
                    prev_pos,
                    pt,
                    half_w,
                    prev_arc_f32,
                    cur_arc_f32,
                    rgba_packed,
                    flags,
                    out_verts,
                    out_indices,
                );
            }
        }
        prev_pair_base = cur_base;
        prev_pos = pt;
        prev_arc_f32 = cur_arc_f32;
    }

    if out_indices.len() == start_indices {
        out_verts.truncate(start_verts);
    }
}

fn tessellate_free_ribbon(
    centerline: &[[f32; 2]],
    width_pt: f32,
    rgba_packed: u32,
    flags: u32,
    out_verts: &mut Vec<InkRibbonVertex>,
    out_indices: &mut Vec<u32>,
) {
    if centerline.is_empty() || !width_pt.is_finite() || width_pt <= 1e-6 {
        return;
    }
    let half_w = 0.5 * f64::from(width_pt);
    // Split on non-finite coordinates to match `hit_test_geometry` polyline breaks exactly.
    for run in centerline.split(|&[x, y]| !x.is_finite() || !y.is_finite()) {
        if !run.is_empty() {
            tessellate_finite_ribbon_run(run, half_w, rgba_packed, flags, out_verts, out_indices);
        }
    }
}

fn encode_entity_body(entity: &MaskingTapeEntity, out: &mut Vec<u8>) {
    out.extend_from_slice(&entity.id.0.to_le_bytes());
    out.extend_from_slice(&entity.layer_id.to_le_bytes());
    out.extend_from_slice(&entity.fill_rgba8.to_le_bytes());
    out.push(entity.pattern.to_tag());
    if let TapePatternKind::TextureSlot(slot) = entity.pattern {
        out.extend_from_slice(&slot.to_le_bytes());
    }
    out.extend_from_slice(&entity.pattern_accent_rgba8.to_le_bytes());
    out.push(u8::from(entity.is_revealed));
    out.extend_from_slice(&entity.revealed_opacity.to_le_bytes());

    match &entity.geometry {
        TapeGeometry::FreeRibbon {
            centerline,
            width_pt,
        } => {
            out.push(0);
            out.extend_from_slice(&width_pt.to_le_bytes());
            let count = u32::try_from(centerline.len()).unwrap_or(u32::MAX);
            out.extend_from_slice(&count.to_le_bytes());
            for &[x, y] in centerline.iter().take(count as usize) {
                out.extend_from_slice(&x.to_le_bytes());
                out.extend_from_slice(&y.to_le_bytes());
            }
        }
        TapeGeometry::StraightStrip {
            start: [sx, sy],
            end: [ex, ey],
            width_pt,
        } => {
            out.push(1);
            out.extend_from_slice(&sx.to_le_bytes());
            out.extend_from_slice(&sy.to_le_bytes());
            out.extend_from_slice(&ex.to_le_bytes());
            out.extend_from_slice(&ey.to_le_bytes());
            out.extend_from_slice(&width_pt.to_le_bytes());
        }
        TapeGeometry::Rect {
            min_x,
            min_y,
            max_x,
            max_y,
        } => {
            out.push(2);
            out.extend_from_slice(&min_x.to_le_bytes());
            out.extend_from_slice(&min_y.to_le_bytes());
            out.extend_from_slice(&max_x.to_le_bytes());
            out.extend_from_slice(&max_y.to_le_bytes());
        }
    }
}

fn decode_geometry(
    cursor: &mut &[u8],
    total_points: &mut u32,
) -> Result<TapeGeometry, TapeCodecError> {
    match read_u8(cursor)? {
        0 => {
            let width_pt = read_finite_f32(cursor)?;
            if width_pt < 0.0 {
                return Err(TapeCodecError::InvalidWidth);
            }
            let count = read_u32(cursor)?;
            if count > MAX_DECODED_CENTERLINE_POINTS {
                return Err(TapeCodecError::CountLimitExceeded {
                    count,
                    max: MAX_DECODED_CENTERLINE_POINTS,
                });
            }
            let next_total = total_points.saturating_add(count);
            if next_total > MAX_DECODED_TOTAL_POINTS {
                return Err(TapeCodecError::CountLimitExceeded {
                    count: next_total,
                    max: MAX_DECODED_TOTAL_POINTS,
                });
            }
            let count_usize = count as usize;
            let bytes_needed = count_usize
                .checked_mul(8)
                .ok_or(TapeCodecError::UnexpectedEof)?;
            if cursor.len() < bytes_needed {
                return Err(TapeCodecError::UnexpectedEof);
            }
            *total_points = next_total;
            let mut centerline = Vec::with_capacity(count_usize);
            for _ in 0..count_usize {
                let x = read_finite_f32(cursor)?;
                let y = read_finite_f32(cursor)?;
                centerline.push([x, y]);
            }
            Ok(TapeGeometry::FreeRibbon {
                centerline,
                width_pt,
            })
        }
        1 => {
            let sx = read_finite_f32(cursor)?;
            let sy = read_finite_f32(cursor)?;
            let ex = read_finite_f32(cursor)?;
            let ey = read_finite_f32(cursor)?;
            let width_pt = read_finite_f32(cursor)?;
            if width_pt < 0.0 {
                return Err(TapeCodecError::InvalidWidth);
            }
            Ok(TapeGeometry::StraightStrip {
                start: [sx, sy],
                end: [ex, ey],
                width_pt,
            })
        }
        2 => {
            let min_x = read_finite_f32(cursor)?;
            let min_y = read_finite_f32(cursor)?;
            let max_x = read_finite_f32(cursor)?;
            let max_y = read_finite_f32(cursor)?;
            Ok(TapeGeometry::Rect {
                min_x,
                min_y,
                max_x,
                max_y,
            })
        }
        other => Err(TapeCodecError::InvalidGeometryTag(other)),
    }
}

fn decode_entity_body(
    cursor: &mut &[u8],
    total_points: &mut u32,
) -> Result<MaskingTapeEntity, TapeCodecError> {
    let id = TapeId(read_u64(cursor)?);
    let layer_id = read_u32(cursor)?;
    let fill_rgba8 = read_u32(cursor)?;
    let pattern = match read_u8(cursor)? {
        0 => TapePatternKind::Solid,
        1 => TapePatternKind::DiagonalStripes,
        2 => TapePatternKind::PolkaDots,
        3 => TapePatternKind::CrossHatch,
        4 => TapePatternKind::PaperGrain,
        5 => TapePatternKind::TextureSlot(read_u16(cursor)?),
        other => return Err(TapeCodecError::InvalidPatternTag(other)),
    };
    let pattern_accent_rgba8 = read_u32(cursor)?;
    let is_revealed = read_bool(cursor)?;
    let revealed_opacity = read_finite_f32(cursor)?;
    let geometry = decode_geometry(cursor, total_points)?;

    Ok(MaskingTapeEntity {
        id,
        layer_id,
        geometry,
        fill_rgba8,
        pattern,
        pattern_accent_rgba8,
        is_revealed,
        revealed_opacity,
    })
}

fn read_chunk<const N: usize>(cursor: &mut &[u8]) -> Result<[u8; N], TapeCodecError> {
    let Some((head, tail)) = cursor.split_first_chunk::<N>() else {
        return Err(TapeCodecError::UnexpectedEof);
    };
    *cursor = tail;
    Ok(*head)
}

fn read_u8(cursor: &mut &[u8]) -> Result<u8, TapeCodecError> {
    let [b] = read_chunk::<1>(cursor)?;
    Ok(b)
}

fn read_bool(cursor: &mut &[u8]) -> Result<bool, TapeCodecError> {
    match read_u8(cursor)? {
        0 => Ok(false),
        1 => Ok(true),
        other => Err(TapeCodecError::InvalidBoolByte(other)),
    }
}

fn read_u16(cursor: &mut &[u8]) -> Result<u16, TapeCodecError> {
    Ok(u16::from_le_bytes(read_chunk::<2>(cursor)?))
}

fn read_u32(cursor: &mut &[u8]) -> Result<u32, TapeCodecError> {
    Ok(u32::from_le_bytes(read_chunk::<4>(cursor)?))
}

fn read_u64(cursor: &mut &[u8]) -> Result<u64, TapeCodecError> {
    Ok(u64::from_le_bytes(read_chunk::<8>(cursor)?))
}

fn read_finite_f32(cursor: &mut &[u8]) -> Result<f32, TapeCodecError> {
    let val = f32::from_le_bytes(read_chunk::<4>(cursor)?);
    if val.is_finite() {
        Ok(val)
    } else {
        Err(TapeCodecError::NonFiniteFloat)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entity(id: u64, layer_id: u32, geometry: TapeGeometry) -> MaskingTapeEntity {
        MaskingTapeEntity {
            id: TapeId(id),
            layer_id,
            geometry,
            fill_rgba8: pack_premul_rgba8(245, 200, 76, 255),
            pattern: TapePatternKind::DiagonalStripes,
            pattern_accent_rgba8: pack_premul_rgba8(180, 140, 40, 255),
            is_revealed: false,
            revealed_opacity: DEFAULT_REVEALED_OPACITY,
        }
    }

    #[test]
    fn tape_draw_mode_c_flags_bits_8_9_roundtrip_and_reserved_zero() {
        let base = c_flags::STRAIGHT_SNAP
            | c_flags::HORIZONTAL_LOCK
            | c_flags::AUTO_DESELECT_HINT
            | (0xFFFF_u32 << 16);

        for (mode, expected_bits) in [
            (TapeDrawMode::Freehand, 0_u8),
            (TapeDrawMode::Line, 1_u8),
            (TapeDrawMode::Rect, 2_u8),
        ] {
            assert_eq!(mode.to_c_tape_mode_bits(), expected_bits);
            assert_eq!(TapeDrawMode::from_c_tape_mode_bits(expected_bits), mode);

            let encoded = mode.encode_in_c_flags(base);
            assert_eq!(
                encoded & !DEFINED_C_FLAGS_MASK,
                0,
                "reserved upper bits 13..=31 must always be zero"
            );
            assert_ne!(encoded & c_flags::STRAIGHT_SNAP, 0);
            assert_ne!(encoded & c_flags::HORIZONTAL_LOCK, 0);
            assert_ne!(encoded & c_flags::AUTO_DESELECT_HINT, 0);
            assert_eq!(TapeDrawMode::decode_from_c_flags(encoded), mode);
        }

        let reserved_flags = 0b11_u32 << c_flags::TAPE_MODE_SHIFT;
        assert_eq!(
            TapeDrawMode::decode_from_c_flags(reserved_flags),
            TapeDrawMode::Freehand
        );
        assert_eq!(
            TapeDrawMode::from_c_tape_mode_bits(3),
            TapeDrawMode::Freehand
        );
    }

    #[test]
    fn from_stroke_points_filters_non_finite_and_normalizes_rect() {
        let rect = TapeGeometry::from_stroke_points(
            TapeDrawMode::Rect,
            &[
                [f32::NAN, 0.0],
                [120.0, 90.0],
                [20.0, 10.0],
                [f32::INFINITY, 5.0],
            ],
            18.0,
        );
        assert_eq!(
            rect,
            Some(TapeGeometry::Rect {
                min_x: 20.0,
                min_y: 10.0,
                max_x: 120.0,
                max_y: 90.0,
            })
        );
        if let Some(geom) = rect {
            assert_eq!(geom.draw_mode(), TapeDrawMode::Rect);
        }

        let strip = TapeGeometry::from_stroke_points(
            TapeDrawMode::Line,
            &[[0.0, 0.0], [50.0, 25.0], [100.0, 50.0]],
            4.0,
        );
        assert_eq!(
            strip,
            Some(TapeGeometry::StraightStrip {
                start: [0.0, 0.0],
                end: [100.0, 50.0],
                width_pt: MIN_TAPE_WIDTH_PT,
            })
        );

        let wide = TapeGeometry::from_stroke_points(
            TapeDrawMode::Freehand,
            &[[1.0, 2.0], [f32::NAN, 3.0], [10.0, 20.0]],
            120.0,
        );
        assert_eq!(
            wide,
            Some(TapeGeometry::FreeRibbon {
                centerline: vec![[1.0, 2.0], [10.0, 20.0]],
                width_pt: MAX_TAPE_WIDTH_PT,
            })
        );

        assert!(TapeGeometry::from_stroke_points(TapeDrawMode::Line, &[[0.0, 0.0]], 0.0).is_none());
        assert!(
            TapeGeometry::from_stroke_points(TapeDrawMode::Freehand, &[[f32::NAN, 1.0]], 18.0)
                .is_none()
        );
    }

    #[test]
    fn effective_opacity_never_reaches_zero_and_scales_premul_rgba8() {
        let mut tape = sample_entity(
            1,
            0,
            TapeGeometry::Rect {
                min_x: 0.0,
                min_y: 0.0,
                max_x: 50.0,
                max_y: 20.0,
            },
        );
        assert!((tape.effective_opacity() - 1.0).abs() < 1e-6);
        assert_eq!(tape.effective_fill_rgba8(), tape.fill_rgba8);

        tape.is_revealed = true;
        assert!((tape.effective_opacity() - DEFAULT_REVEALED_OPACITY).abs() < 1e-6);
        let [r, g, b, a] = unpack_premul_rgba8(tape.effective_fill_rgba8());
        assert!(a > 0 && a < 64);
        assert!(r <= a && g <= a && b <= a);

        tape.revealed_opacity = 0.0;
        assert!((tape.effective_opacity() - MIN_REVEALED_OPACITY).abs() < 1e-6);
        let [_, _, _, clamped_a] = unpack_premul_rgba8(tape.effective_fill_rgba8());
        assert!(clamped_a > 0);

        tape.revealed_opacity = f32::NAN;
        assert!((tape.effective_opacity() - DEFAULT_REVEALED_OPACITY).abs() < 1e-6);

        tape.revealed_opacity = 2.0;
        assert!((tape.effective_opacity() - MAX_REVEALED_OPACITY).abs() < 1e-6);
    }

    #[test]
    fn hit_test_z_order_and_degenerate_geometries() {
        let mut ctrl = TapeStudyController::new();
        let rect_id = ctrl.add_tape(sample_entity(
            0,
            0,
            TapeGeometry::Rect {
                min_x: 100.0,
                min_y: 50.0,
                max_x: 20.0,
                max_y: 10.0,
            },
        ));
        let strip_id = ctrl.add_tape(sample_entity(
            0,
            0,
            TapeGeometry::StraightStrip {
                start: [40.0, 20.0],
                end: [140.0, 120.0],
                width_pt: 20.0,
            },
        ));
        let zero_strip_id = ctrl.add_tape(sample_entity(
            0,
            0,
            TapeGeometry::StraightStrip {
                start: [300.0, 300.0],
                end: [300.0, 300.0],
                width_pt: 12.0,
            },
        ));
        let one_pt_ribbon_id = ctrl.add_tape(sample_entity(
            0,
            0,
            TapeGeometry::FreeRibbon {
                centerline: vec![[400.0, 400.0]],
                width_pt: 16.0,
            },
        ));
        let _empty_ribbon_id = ctrl.add_tape(sample_entity(
            0,
            0,
            TapeGeometry::FreeRibbon {
                centerline: Vec::new(),
                width_pt: 16.0,
            },
        ));

        assert_eq!(ctrl.hit_test([50.0, 30.0], 0.0), Some(strip_id));
        assert_eq!(ctrl.hit_test([25.0, 45.0], 0.0), Some(rect_id));
        assert_eq!(ctrl.hit_test_at_zoom([15.0, 45.0], 1.0), Some(rect_id));
        assert_eq!(ctrl.hit_test_at_zoom([15.0, 45.0], 2.0), None);
        assert_eq!(ctrl.hit_test([305.0, 300.0], 0.0), Some(zero_strip_id));
        assert_eq!(ctrl.hit_test([407.0, 400.0], 0.0), Some(one_pt_ribbon_id));
        assert_eq!(ctrl.hit_test([f32::NAN, 30.0], 6.0), None);
        assert_eq!(ctrl.hit_test([50.0, 30.0], f32::INFINITY), None);
        assert_eq!(ctrl.hit_test_at_zoom([50.0, 30.0], f32::NAN), None);
    }

    #[test]
    fn bulk_reveal_toggle_and_id_collision_semantics() {
        let mut ctrl = TapeStudyController::new();
        assert!(ctrl.all_hidden());
        assert!(!ctrl.all_revealed());

        let first = ctrl.add_tape(sample_entity(
            10,
            0,
            TapeGeometry::Rect {
                min_x: 0.0,
                min_y: 0.0,
                max_x: 10.0,
                max_y: 10.0,
            },
        ));
        assert_eq!(first, TapeId(10));
        let dup = ctrl.add_tape(sample_entity(
            10,
            0,
            TapeGeometry::Rect {
                min_x: 20.0,
                min_y: 0.0,
                max_x: 30.0,
                max_y: 10.0,
            },
        ));
        assert_eq!(dup, TapeId(11));

        assert_eq!(ctrl.toggle_reveal(first), Some(true));
        assert!(!ctrl.all_hidden());
        assert!(!ctrl.all_revealed());

        ctrl.reveal_all_tapes();
        assert!(ctrl.all_revealed());
        assert!(!ctrl.all_hidden());

        ctrl.hide_all_tapes();
        assert!(ctrl.all_hidden());
        assert!(!ctrl.all_revealed());
    }

    #[test]
    fn eraser_isolation_and_layer_clear_protect_tapes_by_default() {
        let mut ctrl = TapeStudyController::new();
        let id = ctrl.add_tape(sample_entity(
            0,
            7,
            TapeGeometry::Rect {
                min_x: 0.0,
                min_y: 0.0,
                max_x: 80.0,
                max_y: 40.0,
            },
        ));

        assert!(ctrl
            .erase_at_point([40.0, 20.0], 10.0, false, false)
            .is_none());
        assert!(ctrl
            .erase_at_point([40.0, 20.0], 10.0, true, false)
            .is_none());
        assert!(ctrl
            .erase_at_point([40.0, 20.0], 10.0, true, true)
            .is_none());
        assert_eq!(ctrl.len(), 1);

        assert_eq!(ctrl.remove_layer_tapes(7, false), Vec::<TapeId>::new());
        assert_eq!(ctrl.len(), 1);

        let removed = ctrl.erase_at_point([40.0, 20.0], 10.0, false, true);
        assert_eq!(removed.map(|t| t.id), Some(id));
        assert!(ctrl.is_empty());
    }

    #[test]
    fn tessellate_aabb_and_binary_codec_roundtrip_and_dos_guards() {
        let mut ctrl = TapeStudyController::new();
        let _ = ctrl.add_tape(sample_entity(
            0,
            1,
            TapeGeometry::Rect {
                min_x: 60.0,
                min_y: 35.0,
                max_x: 10.0,
                max_y: 10.0,
            },
        ));
        let mut strip = sample_entity(
            0,
            1,
            TapeGeometry::StraightStrip {
                start: [0.0, 0.0],
                end: [50.0, 50.0],
                width_pt: 18.0,
            },
        );
        strip.pattern = TapePatternKind::TextureSlot(42);
        strip.is_revealed = true;
        let _ = ctrl.add_tape(strip);

        let _ = ctrl.add_tape(sample_entity(
            0,
            2,
            TapeGeometry::FreeRibbon {
                centerline: vec![[0.0, 100.0], [40.0, 100.0], [40.0, 140.0], [10.0, 140.0]],
                width_pt: 20.0,
            },
        ));

        for tape in ctrl.tapes() {
            let ([x0, y0], [x1, y1]) = TapeStudyController::aabb_of(tape);
            assert!(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite());
            assert!(x0 <= x1 && y0 <= y1);
        }

        let mut verts = Vec::new();
        let mut indices = Vec::new();
        ctrl.tessellate_visible_tapes(true, &mut verts, &mut indices);
        assert_ne!(verts.len(), 0);
        assert_eq!(indices.len() % 3, 0);
        assert!(verts.iter().all(|v| v.pos[0].is_finite()
            && v.pos[1].is_finite()
            && (v.flags & VERTEX_FLAG_TAPE) != 0));
        let (tris, rem) = indices.as_chunks::<3>();
        assert_eq!(rem.len(), 0);
        for &[i0, i1, i2] in tris {
            let (Some(v0), Some(v1), Some(v2)) = (
                verts.get(i0 as usize),
                verts.get(i1 as usize),
                verts.get(i2 as usize),
            ) else {
                assert!((i0 as usize) < verts.len());
                return;
            };
            assert!(
                tri_cross_f64(v0.pos, v1.pos, v2.pos) > 0.0,
                "all tape triangles must be CCW"
            );
        }

        ctrl.export_include_tape = false;
        ctrl.tessellate_visible_tapes(true, &mut verts, &mut indices);
        assert_eq!(verts.len(), 0);
        assert_eq!(indices.len(), 0);

        let bytes = ctrl.to_bytes();
        let decoded = TapeStudyController::from_bytes(&bytes);
        assert_eq!(decoded, Ok(ctrl));

        assert_eq!(
            TapeStudyController::from_bytes(&[0xFF]),
            Err(TapeCodecError::UnsupportedVersion(0xFF))
        );
        assert_eq!(
            TapeStudyController::from_bytes(&[]),
            Err(TapeCodecError::UnexpectedEof)
        );

        // Forged huge tape count must fail with CountLimitExceeded without allocating.
        let mut forged = vec![TAPE_CODEC_VERSION];
        forged.extend_from_slice(&1_u64.to_le_bytes());
        forged.push(1_u8);
        forged.extend_from_slice(&(MAX_DECODED_TAPES + 1).to_le_bytes());
        assert_eq!(
            TapeStudyController::from_bytes(&forged),
            Err(TapeCodecError::CountLimitExceeded {
                count: MAX_DECODED_TAPES + 1,
                max: MAX_DECODED_TAPES,
            })
        );
    }

    #[test]
    fn effective_fill_enforces_opaque_hidden_and_nonzero_revealed_alpha_for_translucent_inputs() {
        for raw_fill in [
            pack_premul_rgba8(0, 0, 0, 0),
            pack_premul_rgba8(120, 100, 38, 128),
            pack_premul_rgba8(1, 1, 1, 2),
        ] {
            let mut tape = sample_entity(
                1,
                0,
                TapeGeometry::Rect {
                    min_x: 0.0,
                    min_y: 0.0,
                    max_x: 20.0,
                    max_y: 20.0,
                },
            );
            tape.fill_rgba8 = raw_fill;
            tape.is_revealed = false;
            let [_, _, _, hidden_a] = unpack_premul_rgba8(tape.effective_fill_rgba8());
            assert_eq!(hidden_a, 255, "hidden tape must always be opaque");

            tape.is_revealed = true;
            tape.revealed_opacity = DEFAULT_REVEALED_OPACITY;
            let [rr, rg, rb, rev_a] = unpack_premul_rgba8(tape.effective_fill_rgba8());
            assert_eq!(rev_a, 38);
            assert!(rr <= rev_a && rg <= rev_a && rb <= rev_a);

            tape.revealed_opacity = 0.0;
            let [mr, mg, mb, min_a] = unpack_premul_rgba8(tape.effective_fill_rgba8());
            assert!(min_a >= 13);
            assert!(mr <= min_a && mg <= min_a && mb <= min_a);
        }
    }

    #[test]
    fn controller_from_bytes_rejects_zero_id_duplicate_ids_and_total_point_overflow() {
        // 1. TapeId(0) rejected in controller payload
        let mut zero_id_payload = vec![TAPE_CODEC_VERSION];
        zero_id_payload.extend_from_slice(&2_u64.to_le_bytes());
        zero_id_payload.push(1);
        zero_id_payload.extend_from_slice(&1_u32.to_le_bytes());
        let zero_entity = sample_entity(
            0,
            0,
            TapeGeometry::Rect {
                min_x: 0.0,
                min_y: 0.0,
                max_x: 10.0,
                max_y: 10.0,
            },
        );
        encode_entity_body(&zero_entity, &mut zero_id_payload);
        assert_eq!(
            TapeStudyController::from_bytes(&zero_id_payload),
            Err(TapeCodecError::InvalidTapeId)
        );

        // 2. Duplicate TapeId rejected in controller payload
        let mut dup_payload = vec![TAPE_CODEC_VERSION];
        dup_payload.extend_from_slice(&10_u64.to_le_bytes());
        dup_payload.push(1);
        dup_payload.extend_from_slice(&2_u32.to_le_bytes());
        let dup_entity = sample_entity(
            5,
            0,
            TapeGeometry::Rect {
                min_x: 0.0,
                min_y: 0.0,
                max_x: 10.0,
                max_y: 10.0,
            },
        );
        encode_entity_body(&dup_entity, &mut dup_payload);
        encode_entity_body(&dup_entity, &mut dup_payload);
        assert_eq!(
            TapeStudyController::from_bytes(&dup_payload),
            Err(TapeCodecError::DuplicateTapeId(5))
        );

        // 3. Cumulative FreeRibbon point count exceeding MAX_DECODED_TOTAL_POINTS rejected
        let mut ctrl = TapeStudyController::new();
        let chunk_pts = 60_000_usize;
        for idx in 0..5_u64 {
            let mut centerline = Vec::with_capacity(chunk_pts);
            for j in 0..chunk_pts {
                centerline.push([j as f32, idx as f32]);
            }
            let _ = ctrl.add_tape(sample_entity(
                idx + 1,
                0,
                TapeGeometry::FreeRibbon {
                    centerline,
                    width_pt: 12.0,
                },
            ));
        }
        let oversized = ctrl.to_bytes();
        assert_eq!(
            TapeStudyController::from_bytes(&oversized),
            Err(TapeCodecError::CountLimitExceeded {
                count: 300_000,
                max: MAX_DECODED_TOTAL_POINTS,
            })
        );
    }

    #[test]
    fn allocate_id_handles_u64_max_in_linear_time_via_pigeonhole() {
        let mut ctrl = TapeStudyController::new();
        let _ = ctrl.add_tape(sample_entity(
            u64::MAX,
            0,
            TapeGeometry::Rect {
                min_x: 0.0,
                min_y: 0.0,
                max_x: 10.0,
                max_y: 10.0,
            },
        ));
        for id in 1..=64_u64 {
            let assigned = ctrl.add_tape(sample_entity(
                id,
                0,
                TapeGeometry::Rect {
                    min_x: 0.0,
                    min_y: 0.0,
                    max_x: 10.0,
                    max_y: 10.0,
                },
            ));
            assert_eq!(assigned, TapeId(id));
        }
        // next_id is saturated at u64::MAX; allocate_id must pick 65 in O(N).
        assert_eq!(ctrl.allocate_id(), TapeId(65));
    }

    #[test]
    fn nan_breaks_free_ribbon_in_both_hit_test_and_tessellation() {
        let mut ctrl = TapeStudyController::new();
        let id = ctrl.add_tape(sample_entity(
            0,
            0,
            TapeGeometry::FreeRibbon {
                centerline: vec![[0.0, 0.0], [f32::NAN, 0.0], [100.0, 0.0]],
                width_pt: 12.0,
            },
        ));
        assert_eq!(ctrl.hit_test([0.0, 0.0], 0.0), Some(id));
        assert_eq!(ctrl.hit_test([100.0, 0.0], 0.0), Some(id));
        assert_eq!(ctrl.hit_test([50.0, 0.0], 0.0), None);

        let Some(tape) = ctrl.get(id) else {
            assert!(ctrl.get(id).is_some());
            return;
        };
        let mut verts = Vec::new();
        let mut indices = Vec::new();
        TapeStudyController::tessellate_tape(tape, &mut verts, &mut indices);
        // Two isolated square caps of radius 6 around x=0 and x=100; no vertex in (10, 90).
        assert_eq!(verts.len(), 8);
        assert_eq!(indices.len(), 12);
        assert!(verts.iter().all(|v| v.pos[0] <= 7.0 || v.pos[0] >= 93.0));
    }

    #[test]
    fn erase_at_point_uses_circular_distance_for_rect_while_hit_test_keeps_box_slop() {
        let mut ctrl = TapeStudyController::new();
        let rect_id = ctrl.add_tape(sample_entity(
            0,
            0,
            TapeGeometry::Rect {
                min_x: 0.0,
                min_y: 0.0,
                max_x: 100.0,
                max_y: 100.0,
            },
        ));

        // (-8, -8) is 11.31 pt from corner (0, 0): inside box slop=10, outside circle radius=10.
        assert_eq!(ctrl.hit_test([-8.0, -8.0], 10.0), Some(rect_id));
        assert!(ctrl
            .erase_at_point([-8.0, -8.0], 10.0, false, true)
            .is_none());
        assert_eq!(ctrl.len(), 1);

        // (-7, -7) is 9.90 pt from corner (0, 0): inside circular radius=10.
        let erased = ctrl.erase_at_point([-7.0, -7.0], 10.0, false, true);
        assert_eq!(erased.map(|t| t.id), Some(rect_id));
        assert_eq!(ctrl.len(), 0);
    }

    #[test]
    fn free_ribbon_ninety_degree_corner_preserves_full_width_via_miter() {
        let tape = sample_entity(
            1,
            0,
            TapeGeometry::FreeRibbon {
                centerline: vec![[0.0, 0.0], [50.0, 0.0], [50.0, 50.0]],
                width_pt: 20.0,
            },
        );
        let mut verts = Vec::new();
        let mut indices = Vec::new();
        TapeStudyController::tessellate_tape(&tape, &mut verts, &mut indices);
        assert_eq!(verts.len(), 6);
        assert_eq!(indices.len(), 12);

        // Corner pair at index 2 (left/inner) and 3 (right/outer) must land at (40, 10) and (60, -10).
        if let (Some(inner), Some(outer)) = (verts.get(2), verts.get(3)) {
            assert!((inner.pos[0] - 40.0).abs() < 1e-4);
            assert!((inner.pos[1] - 10.0).abs() < 1e-4);
            assert!((outer.pos[0] - 60.0).abs() < 1e-4);
            assert!((outer.pos[1] - (-10.0)).abs() < 1e-4);
        } else {
            assert!(verts.len() >= 4);
        }

        let (tris, rem) = indices.as_chunks::<3>();
        assert_eq!(rem.len(), 0);
        for &[i0, i1, i2] in tris {
            if let (Some(v0), Some(v1), Some(v2)) = (
                verts.get(i0 as usize),
                verts.get(i1 as usize),
                verts.get(i2 as usize),
            ) {
                assert!(tri_cross_f64(v0.pos, v1.pos, v2.pos) > 0.0);
            }
        }
    }
}
