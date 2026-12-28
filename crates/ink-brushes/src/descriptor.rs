//! Unified brush descriptors, capabilities, `BrushConfigC` flag codecs, bipolar `tip_sharpness`
//! mapping, and `ink-math` option adapters (`T-007`).
//!
//! Zero external crate dependencies beyond `ink-contracts` and `ink-math`.

use core::fmt;
use core::ops::{BitAnd, BitOr, BitOrAssign};

use ink_contracts::{pack_premul_rgba8, BrushConfigC, InkRibbonVertex, StampInstance, StrokePoint};
use ink_math::options::{CleanOptions, NibRule, PositionSmoothing, WidthOptions, WidthSource};
use ink_math::RibbonVertexFrame;

/// Minimum valid stamp spacing ratio (`stamp_spacing_ratio` / `BrushConfigC::stamp_spacing`).
pub const MIN_STAMP_SPACING_RATIO: f32 = 0.02;

/// Maximum valid stamp spacing ratio (`stamp_spacing_ratio` / `BrushConfigC::stamp_spacing`).
pub const MAX_STAMP_SPACING_RATIO: f32 = 2.0;

/// Resolves a brush's stamp spacing ratio into the canonical `[0.02, 2.0]` ABI/renderer range,
/// substituting the per-kind canonical default (`Watercolor = 0.25`, `SoftBrush = 0.15`, others
/// `0.18`) when `ratio` is non-finite or non-positive.
#[must_use]
pub fn resolve_stamp_spacing(ratio: f32, kind: BrushKind) -> f32 {
    if ratio.is_finite() && ratio > 0.0 {
        ratio.clamp(MIN_STAMP_SPACING_RATIO, MAX_STAMP_SPACING_RATIO)
    } else {
        match kind {
            BrushKind::Watercolor => 0.25,
            BrushKind::SoftBrush => 0.15,
            _ => 0.18,
        }
    }
}

/// Cold-path preset/UI metadata not represented in the locked 48-byte [`BrushConfigC`] struct,
/// enabling lossless descriptor reconstruction via
/// [`BrushDescriptor::from_brush_config_c_with_metadata`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct BrushPresetMetadata {
    /// Original brush sub-kind (for example [`BrushKind::Flow`] or [`BrushKind::SoftBrush`]).
    pub kind: BrushKind,
    /// Flow/Fountain entry taper ramp length in PDF points.
    pub begin_grow_length_pt: f32,
    /// Flow body smoothness weight in `[0.0, 1.0]`.
    pub body_smoothness: f32,
    /// Base per-stamp cell opacity in `[0.0, 1.0]`.
    pub cell_opacity: f32,
    /// Graphite tilt-shading sensitivity in `[0.0, 1.0]`.
    pub altitude_sensitivity: f32,
    /// Whether stamp opacity scales with stylus force.
    pub opacity_from_force: bool,
    /// Full parametric [`StampRotationMode`] payload (`angle_rad`, `period_steps`, `step_rad`,
    /// `angular_damping`).
    pub rotation_mode: StampRotationMode,
    /// Hardware texture atlas slot identifier.
    pub texture_atlas_id: u16,
    /// Normalized line pattern amplitude / dash-length parameter in `[0.0, 1.0]`.
    pub pattern_amplitude: f32,
    /// Normalized line pattern spacing / quarter-period parameter in `[0.0, 1.0]`.
    pub pattern_spacing: f32,
    /// Laser pointer decay duration in milliseconds (`500..=5000 ms`).
    pub laser_duration_ms: u32,
    /// Global writing stability level in `0..=100`.
    pub stability_level: u8,
    /// Stylus pressure sensitivity in `[0.0, 1.0]`.
    pub pressure_sensitivity: f32,
    /// Whether handwriting prediction is enabled for this brush.
    pub handwriting_prediction: bool,
}

/// Continuation state carried from the committed stroke tail into transient predicted samples
/// (`UITouch.predictedTouches`) so width ramping and arc-length pattern phases stay seamless.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct PredictedStrokeContinuation {
    /// Last committed [`StrokePoint`] anchoring the predicted segment (when present).
    pub anchor_point: Option<StrokePoint>,
    /// Cumulative arc length (pt) already traveled by the committed stroke up to `anchor_point`.
    pub prior_arc_length_pt: f32,
    /// Final width (pt) at `anchor_point` (`<= 0.0` falls back to `desc.base_width_pt`).
    pub prior_width_pt: f32,
}

/// Error returned when a hot-path brush render or width-baking call exceeds pre-allocated
/// scratch or caller-supplied output capacity, or when an ephemeral brush is passed to a
/// persisted-stroke replay path.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BrushRenderError {
    /// Pre-allocated scratch or caller output buffer capacity was exceeded.
    BufferTooSmall,
    /// Ephemeral brush (such as [`BrushKind::LaserPointer`]) cannot be replayed as persisted ink.
    NonPersistentBrush,
}

impl fmt::Display for BrushRenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BufferTooSmall => {
                f.write_str("brush scratch or caller output buffer capacity exceeded")
            }
            Self::NonPersistentBrush => {
                f.write_str("ephemeral brush cannot be rendered through a persisted-stroke path")
            }
        }
    }
}

impl std::error::Error for BrushRenderError {}

/// Minimum stroke width mapped by [`slider_to_width_pt`] in PDF points (`0.2 pt`).
pub const MIN_BRUSH_WIDTH_PT: f32 = 0.2;

/// Maximum stroke width mapped by [`slider_to_width_pt`] in PDF points (`60.0 pt`).
pub const MAX_BRUSH_WIDTH_PT: f32 = 60.0;

/// Bit-flag masks and shifts for [`BrushConfigC::flags`] (`docs/CONTRACTS.md` §2.5).
pub mod c_flags {
    /// Bit `0`: Lock stroke to a straight line between endpoints (`0=Free, 1=Snap`).
    pub const STRAIGHT_SNAP: u32 = 1 << 0;
    /// Bit `1`: Dual-texture non-buildup compositing for translucent strokes (`Highlighter`/`Watercolor`).
    pub const NON_BUILDUP: u32 = 1 << 1;
    /// Bit `2`: `85°/75°` pressure-cone sharp-corner protection.
    pub const PRESSURE_CONE_85_75: u32 = 1 << 2;
    /// Bits `3..=4` mask: Highlighter blend mode (`0=Auto, 1=Normal, 2=Multiply, 3=Screen`).
    pub const HIGHLIGHTER_BLEND_MASK: u32 = 0b11 << 3;
    /// Bit shift for [`HIGHLIGHTER_BLEND_MASK`].
    pub const HIGHLIGHTER_BLEND_SHIFT: u32 = 3;
    /// Bits `5..=7` mask: Line/underline pattern (`0=Single..5=Double`, `6..=7` reserved).
    pub const LINE_PATTERN_MASK: u32 = 0b111 << 5;
    /// Bit shift for [`LINE_PATTERN_MASK`].
    pub const LINE_PATTERN_SHIFT: u32 = 5;
    /// Bits `8..=9` mask: Masking tape geometry mode (`0=Freehand, 1=Line, 2=Rect`, `3` reserved).
    pub const TAPE_MODE_MASK: u32 = 0b11 << 8;
    /// Bit shift for [`TAPE_MODE_MASK`].
    pub const TAPE_MODE_SHIFT: u32 = 8;
    /// Bit `10`: Laser pointer tail mode (`0=Dot/NoTail, 1=Tail`).
    pub const LASER_TAIL: u32 = 1 << 10;
    /// Bit `11`: Horizontal axis lock for technical underline strokes.
    pub const HORIZONTAL_LOCK: u32 = 1 << 11;
    /// Bit `12`: UI hint to auto-deselect back to the previous writing tool after one stroke.
    pub const AUTO_DESELECT_HINT: u32 = 1 << 12;
}

/// Zero-dependency capability bitflags describing features supported by a brush family.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct BrushCapabilities(u32);

impl BrushCapabilities {
    /// Dynamic width or opacity responds to stylus pressure.
    pub const PRESSURE: Self = Self(1 << 0);
    /// Graphite-style altitude tilt shading widens and softens strokes when tilted.
    pub const TILT_SHADING: Self = Self(1 << 1);
    /// Supports Apple Pencil Pro hardware `roll_angle` live nib rotation.
    pub const ROLL_ANGLE: Self = Self(1 << 2);
    /// Directional flat/chisel nib transfer (`DownStroke` or `BroadEdge`).
    pub const FLAT_NIB: Self = Self(1 << 3);
    /// Renders via hardware-instanced [`StampInstance`] quads rather than a triangle ribbon.
    pub const STAMP_INSTANCED: Self = Self(1 << 4);
    /// Uses dual-texture Porter-Duff compositing (`texBase + texActiveStroke`) to prevent alpha buildup.
    pub const NO_BUILDUP: Self = Self(1 << 5);
    /// Supports snapping a stroke into a straight line between endpoints.
    pub const STRAIGHT_SNAP: Self = Self(1 << 6);
    /// Supports locking stroke geometry onto a horizontal axis (`y == y0`).
    pub const HORIZONTAL_LOCK: Self = Self(1 << 7);
    /// Supports parametric line patterns (`pattern_amplitude`, `pattern_spacing`, `underline_pattern`).
    pub const PATTERN_PARAMS: Self = Self(1 << 8);
    /// Ephemeral TTL-decayed tool output that is never persisted into documents or Undo history.
    pub const EPHEMERAL_TTL: Self = Self(1 << 9);
    /// Eligible to trigger 0-ms geometric `ScribbleToErase` detection (`T-010`).
    pub const SCRIBBLE_ELIGIBLE: Self = Self(1 << 10);

    const ALL_BITS: u32 = (1 << 11) - 1;

    /// Returns an empty capability set (`0`).
    #[must_use]
    pub const fn empty() -> Self {
        Self(0)
    }

    /// Returns the raw `u32` bitmask representation.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Creates a capability set from raw bits, truncating any unknown/reserved upper bits.
    #[must_use]
    pub const fn from_bits_truncate(bits: u32) -> Self {
        Self(bits & Self::ALL_BITS)
    }

    /// Returns `true` when every bit set in `other` is also set in `self`.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Returns `true` when no capability bits are set.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Inserts all capability bits from `other` into `self`.
    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    /// Removes all capability bits in `other` from `self`.
    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }

    /// Const bitwise union of two capability sets.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl BitOr for BrushCapabilities {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl BitAnd for BrushCapabilities {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self::Output {
        Self(self.0 & rhs.0)
    }
}

impl BitOrAssign for BrushCapabilities {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

/// Canonical brush families supported by the unified `InkForge` brush engine.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum BrushKind {
    /// Classic fountain pen with bipolar `tip_sharpness`, pressure/speed width, and `roll_angle`.
    Fountain,
    /// Expressive flow pen with smooth body taper and `begin_grow_length_pt`.
    Flow,
    /// Fixed-width ballpoint pen with optional `Single`, `Dotted`, or `Dashed` patterns.
    Ballpoint,
    /// Technical underline pen with `horizontal_lock` and 5 parametric patterns.
    TechnicalUnderline,
    /// Broad-edge calligraphy pen with `NibRule::BroadEdge` and hardware `roll_angle`.
    ItalicCalligraphy,
    /// Hardware-instanced graphite pencil with tilt shading and deterministic 3-round LCG scatter.
    GraphitePencil,
    /// Translucent non-buildup highlighter with 4 blend modes and `straight_line_snap`.
    Highlighter,
    /// Hardware-instanced watercolor brush with 5 rotation modes and `NO_BUILDUP` compositing.
    Watercolor,
    /// Soft instanced brush with force-modulated opacity and 5 rotation modes.
    SoftBrush,
    /// Arc-length phase-accurate dashed pen.
    DashedPen,
    /// Arc-length phase-accurate dotted pen.
    DottedPen,
    /// Ephemeral TTL laser pointer (`Dot` or `Tail`), never persisted to document or Undo stack.
    LaserPointer,
    /// Study masking tape brush (`T-008` geometry modes in `c_flags::TAPE_MODE_MASK`).
    MaskingTape,
}

impl BrushKind {
    /// Returns `true` when the brush requires dual-texture Porter-Duff compositing to prevent
    /// translucent alpha buildup on self-overlapping strokes.
    #[must_use]
    pub const fn uses_dual_texture_compositing(self) -> bool {
        matches!(self, Self::Highlighter | Self::Watercolor)
    }

    /// Returns `true` when strokes produced by this brush may be persisted into documents and Undo
    /// history. [`BrushKind::LaserPointer`] is strictly ephemeral (`false`).
    #[must_use]
    pub const fn is_persistent(self) -> bool {
        !matches!(self, Self::LaserPointer)
    }

    /// Maps this brush family to the canonical `0..=9` C-ABI `BrushConfigC::brush_kind` code
    /// (`docs/CONTRACTS.md` §2.5).
    #[must_use]
    pub const fn to_c_brush_kind(self) -> u8 {
        match self {
            Self::Fountain | Self::Flow => 0,
            Self::Ballpoint => 1,
            Self::TechnicalUnderline => 2,
            Self::ItalicCalligraphy => 3,
            Self::GraphitePencil => 4,
            Self::Highlighter => 5,
            Self::Watercolor | Self::SoftBrush => 6,
            Self::DashedPen | Self::DottedPen => 7,
            Self::LaserPointer => 8,
            Self::MaskingTape => 9,
        }
    }

    /// Decodes a canonical `0..=9` C-ABI `BrushConfigC::brush_kind` value into [`BrushKind`].
    #[must_use]
    pub const fn from_c_brush_kind(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Fountain),
            1 => Some(Self::Ballpoint),
            2 => Some(Self::TechnicalUnderline),
            3 => Some(Self::ItalicCalligraphy),
            4 => Some(Self::GraphitePencil),
            5 => Some(Self::Highlighter),
            6 => Some(Self::Watercolor),
            7 => Some(Self::DashedPen),
            8 => Some(Self::LaserPointer),
            9 => Some(Self::MaskingTape),
            _ => None,
        }
    }

    /// Returns `(persist_tilt, persist_opacity)` for the `T-025` `.lnote` binary stroke codec
    /// (`crates/ink-doc` `ChannelMask::for_brush` parity).
    ///
    /// Pure vector pens elide per-point tilt and opacity channels because width is pre-baked into
    /// `StrokePoint::width`; `ItalicCalligraphy` retains tilt/roll, `GraphitePencil` retains both
    /// tilt/roll and opacity, and `Watercolor`/`SoftBrush` retain per-point opacity.
    #[must_use]
    pub const fn persists_tilt_and_opacity_in_lnote(self) -> (bool, bool) {
        match self {
            Self::ItalicCalligraphy => (true, false),
            Self::GraphitePencil => (true, true),
            Self::Watercolor | Self::SoftBrush => (false, true),
            Self::Fountain
            | Self::Flow
            | Self::Ballpoint
            | Self::TechnicalUnderline
            | Self::Highlighter
            | Self::DashedPen
            | Self::DottedPen
            | Self::LaserPointer
            | Self::MaskingTape => (false, false),
        }
    }
}

/// Stamp orientation mode for instanced brushes (`GraphitePencil`, `Watercolor`, `SoftBrush`).
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum StampRotationMode {
    /// Constant stamp orientation in radians.
    Fixed {
        /// Fixed angle in radians.
        angle_rad: f32,
    },
    /// Deterministic pseudo-random angle sampled from [`crate::RandomAnglePool`].
    Random,
    /// Aligns stamp rotation directly with the local stroke tangent angle.
    Ahead,
    /// Cycles deterministically through `period_steps` discrete angles stepped by `step_rad`.
    Period {
        /// Number of discrete steps before wrapping back to step `0` (clamped `>= 1`).
        period_steps: u32,
        /// Angular increment per step in radians.
        step_rad: f32,
    },
    /// Smoothly tracks the stroke tangent via shortest-arc angular damping.
    Fluid {
        /// Angular damping factor in `[0.0, 1.0]` (`0.0` = instant follow, `1.0` = frozen).
        angular_damping: f32,
    },
}

impl StampRotationMode {
    /// Encodes this mode into the `0..=4` `BrushConfigC::rotation_mode` ABI value.
    #[must_use]
    pub const fn to_c_rotation_mode(self) -> u8 {
        match self {
            Self::Fixed { .. } => 0,
            Self::Random => 1,
            Self::Ahead => 2,
            Self::Period { .. } => 3,
            Self::Fluid { .. } => 4,
        }
    }

    /// Decodes a `BrushConfigC::rotation_mode` value (`0..=4`) with canonical defaults.
    #[must_use]
    pub const fn from_c_rotation_mode(raw: u8) -> Self {
        match raw {
            1 => Self::Random,
            2 => Self::Ahead,
            3 => Self::Period {
                period_steps: 8,
                step_rad: core::f32::consts::FRAC_PI_4,
            },
            4 => Self::Fluid {
                angular_damping: 0.35,
            },
            _ => Self::Fixed { angle_rad: 0.0 },
        }
    }
}

/// Parametric line/underline pattern encoded in `BrushConfigC::flags` bits `5..=7`.
#[repr(u8)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum UnderlinePattern {
    /// Solid continuous single stroke (`LINE_PATTERN = 0`).
    #[default]
    Single = 0,
    /// Evenly spaced circular dots (`LINE_PATTERN = 1`).
    Dotted = 1,
    /// Arc-length phase-accurate dashes (`LINE_PATTERN = 2`).
    Dashed = 2,
    /// Sinusoidal wave displaced along the stroke normal (`LINE_PATTERN = 3`).
    Wave = 3,
    /// Triangular zig-zag displaced along the stroke normal (`LINE_PATTERN = 4`).
    ZigZag = 4,
    /// Two disjoint parallel ribbons offset by `±H` (`LINE_PATTERN = 5`).
    Double = 5,
}

impl UnderlinePattern {
    /// Decodes the 3-bit `LINE_PATTERN` field (`0..=5`; reserved `6..=7` fall back to `Single`).
    #[must_use]
    pub const fn from_bits(bits: u8) -> Self {
        match bits & 0b111 {
            1 => Self::Dotted,
            2 => Self::Dashed,
            3 => Self::Wave,
            4 => Self::ZigZag,
            5 => Self::Double,
            _ => Self::Single,
        }
    }
}

/// Highlighter compositing blend mode encoded in `BrushConfigC::flags` bits `3..=4`.
#[repr(u8)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum HighlighterBlendMode {
    /// Automatically selects `Multiply` on light paper and `Screen` on dark paper (`0`).
    #[default]
    Automatic = 0,
    /// Standard Porter-Duff source-over compositing (`1`).
    Normal = 1,
    /// Multiplicative ink-preserving highlight (`2`).
    Multiply = 2,
    /// Additive/screen highlight for dark pages (`3`).
    Screen = 3,
}

impl HighlighterBlendMode {
    /// Decodes the 2-bit `HIGHLIGHTER_BLEND` field (`0..=3`).
    #[must_use]
    pub const fn from_bits(bits: u8) -> Self {
        match bits & 0b11 {
            1 => Self::Normal,
            2 => Self::Multiply,
            3 => Self::Screen,
            _ => Self::Automatic,
        }
    }
}

/// Five curated calligraphy & writing-feel presets mapped directly onto `BrushDescriptor` and
/// `ink-math` options.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum BrushFeelPreset {
    /// Balanced thin/thick contrast (`tip_sharpness = +35`, `streamline = 0.25`).
    CalligraphyClassic,
    /// High dynamic nib contrast (`tip_sharpness = +70`, `streamline = 0.15`).
    CalligraphyExpressive,
    /// Soft rounded handwriting feel (`tip_sharpness = -40`, `streamline = 0.35`).
    SoftRounded,
    /// Fluid, creamy stabilized flow (`tip_sharpness = 0`, `streamline = 0.50`).
    CreamyFlow,
    /// Crisp fine note-taking nib (`tip_sharpness = +55`, `streamline = 0.20`).
    FineNib,
}

/// Deterministic projection of bipolar `tip_sharpness` (`-100..=+100`) onto canonical
/// `BrushConfigC` / `WidthOptions` fields (`docs/CONTRACTS.md` §2.5).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct TipSharpnessMapping {
    /// Minimum cross-stroke thickness ratio in `[0.25, 0.95]` (`0.60` at `0`).
    pub nib_thin_ratio: f32,
    /// Lower width multiplier in `[0.20, 0.60]` (`0.40` at `0`).
    pub min_width_mul: f32,
    /// Upper width multiplier in `[1.64, 2.40]` (`2.02` at `0`).
    pub max_width_mul: f32,
}

/// Maps bipolar `tip_sharpness` (`-100..=+100`) using the canonical `docs/CONTRACTS.md` §2.5
/// deterministic formulas:
/// - `s = (tip_sharpness as f32 / 100.0).clamp(-1.0, 1.0)`
/// - `nib_thin_ratio = (0.60 - 0.35 * s).clamp(0.25, 0.95)`
/// - `min_width_mul = (0.40 - 0.20 * s).clamp(0.20, 0.60)`
/// - `max_width_mul = (2.02 + 0.38 * s).clamp(1.64, 2.40)`
#[must_use]
pub fn map_tip_sharpness(tip_sharpness: i8) -> TipSharpnessMapping {
    let s = (f32::from(tip_sharpness) / 100.0).clamp(-1.0, 1.0);
    TipSharpnessMapping {
        nib_thin_ratio: (0.60 - 0.35 * s).clamp(0.25, 0.95),
        min_width_mul: (0.40 - 0.20 * s).clamp(0.20, 0.60),
        max_width_mul: (2.02 + 0.38 * s).clamp(1.64, 2.40),
    }
}

/// Maps an integer UI thickness slider (`min_slider..=max_slider`) logarithmically onto
/// `0.2..=60.0 pt` for high-precision thin-stroke control (`10..3000`, `1..150`, `1..300`).
#[must_use]
pub fn slider_to_width_pt(slider: u32, min_slider: u32, max_slider: u32) -> f32 {
    if max_slider <= min_slider {
        return MIN_BRUSH_WIDTH_PT;
    }
    let clamped = slider.clamp(min_slider, max_slider);
    let t = f64::from(clamped - min_slider) / f64::from(max_slider - min_slider);
    let min_w = f64::from(MIN_BRUSH_WIDTH_PT);
    let max_w = f64::from(MAX_BRUSH_WIDTH_PT);
    let width = min_w * crate::scatter::det_pow_pos_f64(max_w / min_w, t);
    (width as f32).clamp(MIN_BRUSH_WIDTH_PT, MAX_BRUSH_WIDTH_PT)
}

/// Unpacked view of all defined bits `0..=12` in [`BrushConfigC::flags`] (`docs/CONTRACTS.md` §2.5).
#[allow(clippy::struct_excessive_bools)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct DecodedCFlags {
    /// Bit `0`: Straight-line endpoint snap enabled.
    pub straight_snap: bool,
    /// Bit `1`: Dual-texture non-buildup compositing enabled.
    pub non_buildup: bool,
    /// Bit `2`: `85°/75°` pressure-cone corner protection enabled.
    pub pressure_cone_85_75: bool,
    /// Bits `3..=4`: Highlighter blend mode.
    pub highlighter_blend: HighlighterBlendMode,
    /// Bits `5..=7`: Line/underline pattern.
    pub line_pattern: UnderlinePattern,
    /// Bits `8..=9`: Masking tape geometry mode (`0=Freehand, 1=Line, 2=Rect`).
    pub tape_mode: u8,
    /// Bit `10`: Laser pointer tail enabled (`false=Dot, true=Tail`).
    pub laser_tail: bool,
    /// Bit `11`: Technical underline horizontal axis lock enabled.
    pub horizontal_lock: bool,
    /// Bit `12`: Auto-deselect UI hint enabled.
    pub auto_deselect_hint: bool,
}

/// Encodes [`DecodedCFlags`] into the canonical [`BrushConfigC::flags`] `u32` bitmask.
///
/// Reserved bits `13..=31` are always zero, and reserved `tape_mode` values (`> 2`) fall back to
/// `0` (`Freehand`).
#[must_use]
pub const fn encode_c_flags(decoded: DecodedCFlags) -> u32 {
    let mut bits = 0u32;
    if decoded.straight_snap {
        bits |= c_flags::STRAIGHT_SNAP;
    }
    if decoded.non_buildup {
        bits |= c_flags::NON_BUILDUP;
    }
    if decoded.pressure_cone_85_75 {
        bits |= c_flags::PRESSURE_CONE_85_75;
    }
    bits |= ((decoded.highlighter_blend as u32) & 0b11) << c_flags::HIGHLIGHTER_BLEND_SHIFT;
    bits |= ((decoded.line_pattern as u32) & 0b111) << c_flags::LINE_PATTERN_SHIFT;
    let tape_mode = if decoded.tape_mode <= 2 {
        decoded.tape_mode as u32
    } else {
        0
    };
    bits |= (tape_mode & 0b11) << c_flags::TAPE_MODE_SHIFT;
    if decoded.laser_tail {
        bits |= c_flags::LASER_TAIL;
    }
    if decoded.horizontal_lock {
        bits |= c_flags::HORIZONTAL_LOCK;
    }
    if decoded.auto_deselect_hint {
        bits |= c_flags::AUTO_DESELECT_HINT;
    }
    bits
}

/// Decodes [`BrushConfigC::flags`] bits `0..=12` into [`DecodedCFlags`], ignoring reserved upper
/// bits `13..=31` and normalizing reserved enum values to canonical defaults.
#[must_use]
pub const fn decode_c_flags(bits: u32) -> DecodedCFlags {
    let blend_bits =
        ((bits & c_flags::HIGHLIGHTER_BLEND_MASK) >> c_flags::HIGHLIGHTER_BLEND_SHIFT) as u8;
    let pattern_bits = ((bits & c_flags::LINE_PATTERN_MASK) >> c_flags::LINE_PATTERN_SHIFT) as u8;
    let raw_tape = ((bits & c_flags::TAPE_MODE_MASK) >> c_flags::TAPE_MODE_SHIFT) as u8;
    let tape_mode = if raw_tape <= 2 { raw_tape } else { 0 };
    DecodedCFlags {
        straight_snap: (bits & c_flags::STRAIGHT_SNAP) != 0,
        non_buildup: (bits & c_flags::NON_BUILDUP) != 0,
        pressure_cone_85_75: (bits & c_flags::PRESSURE_CONE_85_75) != 0,
        highlighter_blend: HighlighterBlendMode::from_bits(blend_bits),
        line_pattern: UnderlinePattern::from_bits(pattern_bits),
        tape_mode,
        laser_tail: (bits & c_flags::LASER_TAIL) != 0,
        horizontal_lock: (bits & c_flags::HORIZONTAL_LOCK) != 0,
        auto_deselect_hint: (bits & c_flags::AUTO_DESELECT_HINT) != 0,
    }
}

/// Complete data-driven descriptor for all brush families in `crates/ink-brushes`.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq)]
pub struct BrushDescriptor {
    /// Active brush family.
    pub kind: BrushKind,
    /// Capability flags controlling rendering, modulation, and persistence semantics.
    pub capabilities: BrushCapabilities,
    /// Nominal base width in PDF points (`0.2..=60.0 pt`).
    pub base_width_pt: f32,
    /// Canonical little-endian premultiplied `RGBA8` (`0xAA_BB_GG_RR`).
    pub color_rgba8: u32,
    /// Brush opacity in `[0.0, 1.0]` (`docs/CONTRACTS.md` §2.5 ABI range; UI presets typically
    /// stay within `[0.05, 1.0]`).
    pub opacity: f32,
    /// Dynamic width modulation source for `ink-math`.
    pub width_source: WidthSource,
    /// Directional nib transfer rule for flat/chisel nibs.
    pub nib_rule: NibRule,
    /// Base nib orientation angle in degrees.
    pub nib_angle_deg: f32,
    /// Cross-stroke minimum thickness ratio (`[0.25, 0.95]` from bipolar `tip_sharpness`;
    /// accepts custom C-ABI overrides in `[0.05, 1.0]`).
    pub nib_thin_ratio: f32,
    /// Bipolar tip sharpness (`-100..=+100`) mapped via [`map_tip_sharpness`].
    pub tip_sharpness: i8,
    /// Stylus pressure sensitivity in `[0.0, 1.0]`.
    pub pressure_sensitivity: f32,
    /// Whether handwriting prediction hints are enabled for this pen.
    pub handwriting_prediction: bool,
    /// Global writing stability level in `0..=100` (recommended default `1`).
    pub stability_level: u8,
    /// Streamline stabilization intensity in `[0.0, 1.0]`.
    pub streamline: f32,
    /// Initial ramp length in PDF points for Flow/Fountain stroke entry growth.
    pub begin_grow_length_pt: f32,
    /// Body smoothing weight in `[0.0, 1.0]` for Flow strokes.
    pub body_smoothness: f32,
    /// Stamp step spacing as a fraction of `base_width_pt` (e.g., Pencil `0.18`, Watercolor `0.25`).
    pub stamp_spacing_ratio: f32,
    /// Base per-stamp cell opacity in `[0.0, 1.0]`.
    pub cell_opacity: f32,
    /// Tilt-to-width/opacity sensitivity in `[0.0, 1.0]` for `GraphitePencil`.
    pub altitude_sensitivity: f32,
    /// Whether stamp opacity scales with stylus force.
    pub opacity_from_force: bool,
    /// Stamp rotation rule (`Fixed`, `Random`, `Ahead`, `Period`, `Fluid`).
    pub rotation_mode: StampRotationMode,
    /// Hardware texture atlas slot identifier (`0..=65535`).
    pub texture_atlas_id: u16,
    /// Highlighter compositing blend mode (`Automatic`/`Normal`/`Multiply`/`Screen`).
    pub highlighter_blend: HighlighterBlendMode,
    /// Snap stroke endpoints to a straight line.
    pub straight_line_snap: bool,
    /// Lock technical underline stroke coordinates to the initial `y0` horizontal axis.
    pub horizontal_lock: bool,
    /// Active parametric line/underline pattern (`Single`..`Double`).
    pub underline_pattern: UnderlinePattern,
    /// Normalized pattern amplitude / dash-length parameter in `[0.0, 1.0]`.
    pub pattern_amplitude: f32,
    /// Normalized pattern spacing / quarter-period parameter in `[0.0, 1.0]`.
    pub pattern_spacing: f32,
    /// Whether the laser pointer renders a decaying ribbon tail (`true`) or dot only (`false`).
    pub laser_has_tail: bool,
    /// Laser pointer decay duration in milliseconds (`500..=5000 ms`, default `850 ms`).
    pub laser_duration_ms: u32,
    /// Masking tape geometry mode (`0=Freehand, 1=Line, 2=Rect`, `T-008`).
    pub tape_mode: u8,
    /// UI hint requesting automatic return to the prior writing tool after one stroke.
    pub auto_deselect_hint: bool,
    /// `85°/75°` pressure-cone sharp-corner protection flag (`BrushConfigC::flags` bit `2`).
    pub pressure_cone_85_75: bool,
    /// Last `tip_sharpness` synchronized with `nib_thin_ratio` / `width_bounds_override`.
    synced_tip_sharpness: i8,
    /// Optional exact C-ABI width/nib snapshot preserved across lossless round-trips until the
    /// caller mutates `tip_sharpness`, `nib_thin_ratio`, or `pressure_sensitivity`.
    width_bounds_override: Option<WidthBoundsOverride>,
    /// Optional raw `nib_angle_rad` bits `(rad, converted_deg_bits)` preserved across lossless
    /// 49-byte `brush_blob` / `BrushConfigC` round-trips until `nib_angle_deg` is mutated.
    raw_nib_angle_rad: Option<(f32, u32)>,
    /// Explicit fixed-width lock (`BrushConfigC::width_source == 0`), orthogonal to
    /// `tip_sharpness` and feel presets so `set_tip_sharpness`/`apply_feel_preset` never unlock
    /// an explicitly selected fixed-width mode.
    fixed_width_locked: bool,
}

/// Snapshot of validated effective bounds decoded from a 48-byte [`BrushConfigC`].
#[derive(Copy, Clone, Debug, PartialEq)]
struct WidthBoundsOverride {
    nib_thin: f32,
    min_mul: f32,
    max_mul: f32,
    is_dynamic: bool,
    captured_ps_bits: u32,
}

impl BrushDescriptor {
    /// Constructs a canonical spec-compliant preset descriptor for any [`BrushKind`].
    #[must_use]
    pub fn preset(kind: BrushKind) -> Self {
        let mut desc = Self::base_defaults(kind);
        match kind {
            BrushKind::Fountain
            | BrushKind::Flow
            | BrushKind::Ballpoint
            | BrushKind::TechnicalUnderline
            | BrushKind::ItalicCalligraphy => desc.apply_writing_pen_defaults(kind),
            BrushKind::GraphitePencil
            | BrushKind::Highlighter
            | BrushKind::Watercolor
            | BrushKind::SoftBrush => desc.apply_art_brush_defaults(kind),
            BrushKind::DashedPen
            | BrushKind::DottedPen
            | BrushKind::LaserPointer
            | BrushKind::MaskingTape => desc.apply_utility_brush_defaults(kind),
        }
        desc
    }

    fn base_defaults(kind: BrushKind) -> Self {
        Self {
            kind,
            capabilities: BrushCapabilities::empty(),
            base_width_pt: 2.5,
            color_rgba8: pack_premul_rgba8(0, 0, 0, 255),
            opacity: 1.0,
            width_source: WidthSource::ForceAndSpeed,
            nib_rule: NibRule::DownStroke,
            nib_angle_deg: 90.0,
            nib_thin_ratio: 0.60,
            tip_sharpness: 0,
            pressure_sensitivity: 1.0,
            handwriting_prediction: true,
            stability_level: 1,
            streamline: 0.25,
            begin_grow_length_pt: 0.0,
            body_smoothness: 0.35,
            stamp_spacing_ratio: 0.18,
            cell_opacity: 0.35,
            altitude_sensitivity: 0.0,
            opacity_from_force: false,
            rotation_mode: StampRotationMode::Fixed { angle_rad: 0.0 },
            texture_atlas_id: 0,
            highlighter_blend: HighlighterBlendMode::Automatic,
            straight_line_snap: false,
            horizontal_lock: false,
            underline_pattern: UnderlinePattern::Single,
            pattern_amplitude: 0.35,
            pattern_spacing: 0.35,
            laser_has_tail: true,
            laser_duration_ms: 850,
            tape_mode: 0,
            auto_deselect_hint: false,
            pressure_cone_85_75: false,
            synced_tip_sharpness: 0,
            width_bounds_override: None,
            raw_nib_angle_rad: None,
            fixed_width_locked: false,
        }
    }

    fn apply_writing_pen_defaults(&mut self, kind: BrushKind) {
        match kind {
            BrushKind::Fountain => {
                self.capabilities = BrushCapabilities::PRESSURE
                    | BrushCapabilities::ROLL_ANGLE
                    | BrushCapabilities::FLAT_NIB
                    | BrushCapabilities::SCRIBBLE_ELIGIBLE;
                self.pressure_sensitivity = 1.0;
                self.pressure_cone_85_75 = true;
                self.begin_grow_length_pt = 4.0;
            }
            BrushKind::Flow => {
                self.capabilities = BrushCapabilities::PRESSURE
                    | BrushCapabilities::ROLL_ANGLE
                    | BrushCapabilities::FLAT_NIB
                    | BrushCapabilities::SCRIBBLE_ELIGIBLE;
                self.base_width_pt = 3.0;
                self.pressure_sensitivity = 0.65;
                self.pressure_cone_85_75 = true;
                self.streamline = 0.45;
                self.begin_grow_length_pt = 8.0;
                self.body_smoothness = 0.60;
            }
            BrushKind::Ballpoint => {
                self.capabilities =
                    BrushCapabilities::PATTERN_PARAMS | BrushCapabilities::SCRIBBLE_ELIGIBLE;
                self.base_width_pt = 2.0;
                self.width_source = WidthSource::Speed;
                self.pressure_sensitivity = 0.0;
            }
            BrushKind::TechnicalUnderline => {
                self.capabilities = BrushCapabilities::HORIZONTAL_LOCK
                    | BrushCapabilities::PATTERN_PARAMS
                    | BrushCapabilities::STRAIGHT_SNAP
                    | BrushCapabilities::SCRIBBLE_ELIGIBLE;
                self.base_width_pt = 2.0;
                self.width_source = WidthSource::Speed;
                self.pressure_sensitivity = 0.0;
                self.horizontal_lock = true;
                self.pattern_amplitude = 0.40;
                self.pattern_spacing = 0.40;
            }
            BrushKind::ItalicCalligraphy => {
                self.capabilities = BrushCapabilities::PRESSURE
                    | BrushCapabilities::ROLL_ANGLE
                    | BrushCapabilities::FLAT_NIB
                    | BrushCapabilities::SCRIBBLE_ELIGIBLE;
                self.base_width_pt = 4.0;
                self.width_source = WidthSource::Nib;
                self.nib_rule = NibRule::BroadEdge;
                self.nib_angle_deg = 45.0;
                self.tip_sharpness = 70;
                self.synced_tip_sharpness = 70;
                self.nib_thin_ratio = map_tip_sharpness(self.tip_sharpness).nib_thin_ratio;
                self.pressure_sensitivity = 0.70;
                self.pressure_cone_85_75 = true;
            }
            _ => {}
        }
    }

    fn apply_art_brush_defaults(&mut self, kind: BrushKind) {
        match kind {
            BrushKind::GraphitePencil => {
                self.capabilities = BrushCapabilities::PRESSURE
                    | BrushCapabilities::TILT_SHADING
                    | BrushCapabilities::STAMP_INSTANCED
                    | BrushCapabilities::SCRIBBLE_ELIGIBLE;
                self.base_width_pt = 3.0;
                self.color_rgba8 = pack_premul_rgba8(48, 48, 52, 255);
                self.opacity = 1.0;
                self.width_source = WidthSource::Force;
                self.pressure_sensitivity = 0.85;
                self.pressure_cone_85_75 = true;
                self.stamp_spacing_ratio = 0.18;
                self.cell_opacity = 0.35;
                self.altitude_sensitivity = 0.85;
                self.opacity_from_force = true;
                self.rotation_mode = StampRotationMode::Random;
                self.texture_atlas_id = 1;
            }
            BrushKind::Highlighter => {
                self.capabilities = BrushCapabilities::NO_BUILDUP
                    | BrushCapabilities::STRAIGHT_SNAP
                    | BrushCapabilities::PATTERN_PARAMS;
                self.base_width_pt = 14.0;
                self.color_rgba8 = pack_premul_rgba8(255, 224, 0, 255);
                self.opacity = 0.35;
                self.width_source = WidthSource::Speed;
                self.pressure_sensitivity = 0.0;
                self.highlighter_blend = HighlighterBlendMode::Automatic;
            }
            BrushKind::Watercolor => {
                self.capabilities = BrushCapabilities::PRESSURE
                    | BrushCapabilities::STAMP_INSTANCED
                    | BrushCapabilities::NO_BUILDUP
                    | BrushCapabilities::SCRIBBLE_ELIGIBLE;
                self.base_width_pt = 12.0;
                self.color_rgba8 = pack_premul_rgba8(32, 104, 212, 255);
                self.opacity = 0.65;
                self.width_source = WidthSource::Force;
                self.pressure_sensitivity = 0.80;
                self.pressure_cone_85_75 = true;
                self.stamp_spacing_ratio = 0.25;
                self.cell_opacity = 0.35;
                self.altitude_sensitivity = 0.35;
                self.opacity_from_force = true;
                self.rotation_mode = StampRotationMode::Fluid {
                    angular_damping: 0.35,
                };
                self.texture_atlas_id = 2;
            }
            BrushKind::SoftBrush => {
                self.capabilities = BrushCapabilities::PRESSURE
                    | BrushCapabilities::STAMP_INSTANCED
                    | BrushCapabilities::SCRIBBLE_ELIGIBLE;
                self.base_width_pt = 10.0;
                self.opacity = 0.80;
                self.width_source = WidthSource::Force;
                self.pressure_sensitivity = 0.75;
                self.pressure_cone_85_75 = true;
                self.stamp_spacing_ratio = 0.15;
                self.cell_opacity = 0.35;
                self.altitude_sensitivity = 0.20;
                self.opacity_from_force = true;
                self.rotation_mode = StampRotationMode::Ahead;
                self.texture_atlas_id = 3;
            }
            _ => {}
        }
    }

    fn apply_utility_brush_defaults(&mut self, kind: BrushKind) {
        match kind {
            BrushKind::DashedPen => {
                self.capabilities = BrushCapabilities::PATTERN_PARAMS
                    | BrushCapabilities::STRAIGHT_SNAP
                    | BrushCapabilities::SCRIBBLE_ELIGIBLE;
                self.base_width_pt = 2.0;
                self.width_source = WidthSource::Speed;
                self.pressure_sensitivity = 0.0;
                self.underline_pattern = UnderlinePattern::Dashed;
            }
            BrushKind::DottedPen => {
                self.capabilities = BrushCapabilities::PATTERN_PARAMS
                    | BrushCapabilities::STRAIGHT_SNAP
                    | BrushCapabilities::SCRIBBLE_ELIGIBLE;
                self.base_width_pt = 2.5;
                self.width_source = WidthSource::Speed;
                self.pressure_sensitivity = 0.0;
                self.underline_pattern = UnderlinePattern::Dotted;
            }
            BrushKind::LaserPointer => {
                self.capabilities = BrushCapabilities::EPHEMERAL_TTL;
                self.base_width_pt = 5.0;
                self.color_rgba8 = pack_premul_rgba8(255, 48, 48, 255);
                self.width_source = WidthSource::Speed;
                self.pressure_sensitivity = 0.0;
                self.handwriting_prediction = false;
                self.laser_has_tail = true;
                self.laser_duration_ms = 850;
            }
            BrushKind::MaskingTape => {
                self.capabilities = BrushCapabilities::STRAIGHT_SNAP;
                self.base_width_pt = 18.0;
                self.color_rgba8 = pack_premul_rgba8(245, 200, 76, 255);
                self.width_source = WidthSource::Speed;
                self.pressure_sensitivity = 0.0;
                self.handwriting_prediction = false;
                self.tape_mode = 0;
            }
            _ => {}
        }
    }

    /// Applies one of the 5 curated writing-feel presets (`tip_sharpness`, `nib_thin_ratio`,
    /// `streamline`, `stability_level`, `nib_rule`, and `nib_angle_deg`).
    pub fn apply_feel_preset(&mut self, preset: BrushFeelPreset) {
        match preset {
            BrushFeelPreset::CalligraphyClassic => {
                self.tip_sharpness = 35;
                self.streamline = 0.25;
                self.stability_level = 20;
                self.nib_rule = NibRule::DownStroke;
                self.nib_angle_deg = 45.0;
            }
            BrushFeelPreset::CalligraphyExpressive => {
                self.tip_sharpness = 70;
                self.streamline = 0.15;
                self.stability_level = 10;
                self.nib_rule = NibRule::BroadEdge;
                self.nib_angle_deg = 40.0;
            }
            BrushFeelPreset::SoftRounded => {
                self.tip_sharpness = -40;
                self.streamline = 0.35;
                self.stability_level = 30;
                self.nib_rule = NibRule::DownStroke;
                self.nib_angle_deg = 90.0;
            }
            BrushFeelPreset::CreamyFlow => {
                self.tip_sharpness = 0;
                self.streamline = 0.50;
                self.stability_level = 45;
                self.nib_rule = NibRule::DownStroke;
                self.nib_angle_deg = 90.0;
            }
            BrushFeelPreset::FineNib => {
                self.tip_sharpness = 55;
                self.streamline = 0.20;
                self.stability_level = 15;
                self.nib_rule = NibRule::DownStroke;
                self.nib_angle_deg = 60.0;
            }
        }
        self.synced_tip_sharpness = self.tip_sharpness;
        self.width_bounds_override = None;
        self.raw_nib_angle_rad = None;
        self.nib_thin_ratio = map_tip_sharpness(self.tip_sharpness).nib_thin_ratio;
    }

    /// Updates bipolar `tip_sharpness` (`-100..=+100`), synchronizes `nib_thin_ratio` via
    /// [`map_tip_sharpness`], and clears any preserved raw `BrushConfigC` width overrides without
    /// discarding unrelated `raw_nib_angle_rad` bits or `fixed_width_locked`.
    pub fn set_tip_sharpness(&mut self, sharpness: i8) {
        self.tip_sharpness = sharpness.clamp(-100, 100);
        self.synced_tip_sharpness = self.tip_sharpness;
        self.width_bounds_override = None;
        self.nib_thin_ratio = map_tip_sharpness(self.tip_sharpness).nib_thin_ratio;
    }

    /// Explicitly locks or unlocks fixed-width mode (`BrushConfigC::width_source == 0`).
    ///
    /// When locked (`true`), [`Self::resolved_width_params`] reports fixed width
    /// `(false, nib_thin, 1.0, 1.0)` even after subsequent [`Self::set_tip_sharpness`] or
    /// [`Self::apply_feel_preset`] updates.
    pub fn set_fixed_width(&mut self, fixed: bool) {
        self.fixed_width_locked = fixed;
        if let Some(ov) = self.width_bounds_override.as_mut() {
            ov.is_dynamic = !fixed;
        }
    }

    /// Extracts the cold-path preset metadata not represented in the locked 48-byte
    /// [`BrushConfigC`] layout for lossless pairing with [`Self::from_brush_config_c_with_metadata`].
    #[must_use]
    pub const fn preset_metadata(&self) -> BrushPresetMetadata {
        BrushPresetMetadata {
            kind: self.kind,
            begin_grow_length_pt: self.begin_grow_length_pt,
            body_smoothness: self.body_smoothness,
            cell_opacity: self.cell_opacity,
            altitude_sensitivity: self.altitude_sensitivity,
            opacity_from_force: self.opacity_from_force,
            rotation_mode: self.rotation_mode,
            texture_atlas_id: self.texture_atlas_id,
            pattern_amplitude: self.pattern_amplitude,
            pattern_spacing: self.pattern_spacing,
            laser_duration_ms: self.laser_duration_ms,
            stability_level: self.stability_level,
            pressure_sensitivity: self.pressure_sensitivity,
            handwriting_prediction: self.handwriting_prediction,
        }
    }

    /// Resolves unified `(is_dynamic_width, nib_thin, min_width_mul, max_width_mul)` shared by
    /// [`Self::to_brush_config_c`], [`Self::to_width_options`], and live ribbon width evaluation.
    ///
    /// Checks the explicit `fixed_width_locked` state first so [`Self::set_tip_sharpness`] and
    /// [`Self::apply_feel_preset`] never inadvertently unlock an explicitly selected fixed-width
    /// mode. Preserves canonical `docs/CONTRACTS.md` §2.5 `min_width_mul` / `max_width_mul` /
    /// `nib_thin` bounds without double-scaling by `pressure_sensitivity`.
    #[must_use]
    pub fn resolved_width_params(&self) -> (bool, f32, f32, f32) {
        let mapped = map_tip_sharpness(self.tip_sharpness);
        let ps = sanitize_finite_f32(self.pressure_sensitivity, 0.0).clamp(0.0, 1.0);

        if self.fixed_width_locked {
            let nib_thin = if self.tip_sharpness == self.synced_tip_sharpness {
                sanitize_finite_f32(self.nib_thin_ratio, mapped.nib_thin_ratio).clamp(0.05, 1.0)
            } else {
                mapped.nib_thin_ratio
            };
            return (false, nib_thin, 1.0, 1.0);
        }

        if self.tip_sharpness == self.synced_tip_sharpness {
            if let Some(ov) = self.width_bounds_override {
                let ps_unchanged = self.pressure_sensitivity.is_finite()
                    && self.pressure_sensitivity.to_bits() == ov.captured_ps_bits;
                if ps_unchanged {
                    let nib_unchanged = self.nib_thin_ratio.is_finite()
                        && self.nib_thin_ratio.to_bits() == ov.nib_thin.to_bits();
                    let nib_thin = if nib_unchanged {
                        ov.nib_thin
                    } else {
                        sanitize_finite_f32(self.nib_thin_ratio, mapped.nib_thin_ratio)
                            .clamp(0.05, 1.0)
                    };
                    return if ov.is_dynamic {
                        (true, nib_thin, ov.min_mul, ov.max_mul)
                    } else {
                        (false, nib_thin, 1.0, 1.0)
                    };
                }
            }
        }

        let (nib_thin, raw_min, raw_max) = if self.tip_sharpness == self.synced_tip_sharpness {
            let custom_nib =
                sanitize_finite_f32(self.nib_thin_ratio, mapped.nib_thin_ratio).clamp(0.05, 1.0);
            (custom_nib, mapped.min_width_mul, mapped.max_width_mul)
        } else {
            (
                mapped.nib_thin_ratio,
                mapped.min_width_mul,
                mapped.max_width_mul,
            )
        };

        let is_nib_dynamic = self.width_source == WidthSource::Nib
            && self.capabilities.contains(BrushCapabilities::FLAT_NIB);
        let is_dynamic =
            (self.capabilities.contains(BrushCapabilities::PRESSURE) && ps > 0.0) || is_nib_dynamic;
        if is_dynamic {
            let min_w = raw_min.max(0.05);
            let max_w = raw_max.max(min_w);
            (true, nib_thin, min_w, max_w)
        } else {
            (false, nib_thin, 1.0, 1.0)
        }
    }

    /// Returns `true` when strokes produced by this descriptor may be persisted into documents and
    /// Undo history (`false` for [`BrushKind::LaserPointer`] or `EPHEMERAL_TTL` tools).
    #[must_use]
    pub const fn is_persistent(&self) -> bool {
        self.kind.is_persistent() && !self.capabilities.contains(BrushCapabilities::EPHEMERAL_TTL)
    }

    /// Returns `true` when this brush accepts transient OS-predicted stylus samples
    /// (`handwriting_prediction == true` and persistent ink tool).
    #[must_use]
    pub const fn accepts_predicted_samples(&self) -> bool {
        self.handwriting_prediction && self.is_persistent()
    }

    /// Converts this descriptor into the 48-byte hot-path C-ABI [`BrushConfigC`] struct
    /// (`docs/CONTRACTS.md` §2.5), keeping `reserved == 0` and bits `13..=31 == 0`.
    ///
    /// **Lossy ABI projection note:** The locked 48-byte [`BrushConfigC`] layout does not store
    /// cold-path UI/preset metadata such as `Flow` vs. `Fountain` sub-kind, `begin_grow_length_pt`,
    /// `body_smoothness`, parametric [`StampRotationMode`] payloads (`angle_rad`, `period_steps`,
    /// `step_rad`, `angular_damping`), `pattern_amplitude`/`pattern_spacing`, `laser_duration_ms`,
    /// `texture_atlas_id`, or `stability_level`. Retain those fields in the preset layer and
    /// overlay incoming C-ABI updates with [`Self::apply_brush_config_c`] when lossless
    /// round-tripping of non-ABI parameters is required.
    #[must_use]
    pub fn to_brush_config_c(&self) -> BrushConfigC {
        let (is_dynamic, nib_thin, min_width_mul, max_width_mul) = self.resolved_width_params();
        let width_source = if is_dynamic {
            match self.width_source {
                WidthSource::Force => 1,
                WidthSource::Speed => 2,
                WidthSource::ForceAndSpeed => 3,
                WidthSource::Nib => 4,
            }
        } else {
            0
        };

        let nib_rule = if self.capabilities.contains(BrushCapabilities::FLAT_NIB) {
            match self.nib_rule {
                NibRule::DownStroke => 1,
                NibRule::BroadEdge => 2,
            }
        } else {
            0
        };

        let flags = encode_c_flags(DecodedCFlags {
            straight_snap: self.straight_line_snap,
            non_buildup: self.capabilities.contains(BrushCapabilities::NO_BUILDUP)
                || self.kind.uses_dual_texture_compositing(),
            pressure_cone_85_75: self.pressure_cone_85_75,
            highlighter_blend: self.highlighter_blend,
            line_pattern: self.underline_pattern,
            tape_mode: self.tape_mode,
            laser_tail: self.laser_has_tail,
            horizontal_lock: self.horizontal_lock,
            auto_deselect_hint: self.auto_deselect_hint,
        });

        let nib_angle_rad = if let Some((raw_rad, captured_deg_bits)) = self.raw_nib_angle_rad {
            if self.nib_angle_deg.is_finite() && self.nib_angle_deg.to_bits() == captured_deg_bits {
                raw_rad
            } else {
                sanitize_finite_f32(
                    self.nib_angle_deg.to_radians(),
                    core::f32::consts::FRAC_PI_2,
                )
            }
        } else {
            sanitize_finite_f32(
                self.nib_angle_deg.to_radians(),
                core::f32::consts::FRAC_PI_2,
            )
        };

        BrushConfigC {
            brush_kind: self.kind.to_c_brush_kind(),
            width_source,
            nib_rule,
            rotation_mode: self.rotation_mode.to_c_rotation_mode(),
            base_width: sanitize_finite_f32(self.base_width_pt, 2.5)
                .clamp(MIN_BRUSH_WIDTH_PT, MAX_BRUSH_WIDTH_PT),
            min_width_mul,
            max_width_mul,
            nib_angle_rad,
            nib_thin,
            streamline: sanitize_finite_f32(self.streamline, 0.25).clamp(0.0, 1.0),
            opacity: sanitize_finite_f32(self.opacity, 1.0).clamp(0.0, 1.0),
            rgba_packed: self.color_rgba8,
            stamp_spacing: resolve_stamp_spacing(self.stamp_spacing_ratio, self.kind),
            flags,
            reserved: 0,
        }
    }

    /// Reconstructs a [`BrushDescriptor`] from a C-ABI [`BrushConfigC`], sanitizing all
    /// floating-point fields, preserving exact valid width/nib bounds for lossless C-ABI
    /// round-trips, and decoding bits `0..=12` via [`decode_c_flags`].
    ///
    /// Canonical C-ABI `brush_kind == 6` always decodes to [`BrushKind::Watercolor`]
    /// (`NO_BUILDUP = true`, atlas `2`) per `docs/CONTRACTS.md` §2.5. Because [`BrushConfigC`] is a
    /// 48-byte hot-path projection, fields not represented in the C struct are initialized from
    /// [`Self::preset`]. Use [`Self::apply_brush_config_c`] to merge a `BrushConfigC` onto an
    /// existing preset (such as `Flow` or `SoftBrush`) without discarding non-ABI parameters.
    #[must_use]
    pub fn from_brush_config_c(cfg: &BrushConfigC) -> Self {
        let decoded = decode_c_flags(cfg.flags);
        let kind = Self::resolve_c_brush_kind(cfg.brush_kind, decoded);
        let mut desc = Self::preset(kind);
        desc.apply_brush_config_c(cfg);
        desc
    }

    /// Reconstructs a [`BrushDescriptor`] from a 48-byte [`BrushConfigC`] paired with optional
    /// cold-path [`BrushPresetMetadata`].
    ///
    /// When `meta` is `Some` and belongs to the same C-ABI brush family (`meta.kind.to_c_brush_kind()
    /// == cfg.brush_kind`), non-ABI fields (`Flow`/`SoftBrush` sub-kind, parametric
    /// `StampRotationMode`, `texture_atlas_id`, `begin_grow_length_pt`, `body_smoothness`,
    /// `pattern_amplitude`/`pattern_spacing`, `laser_duration_ms`, `stability_level`,
    /// `pressure_sensitivity`, `handwriting_prediction`) are restored losslessly before applying
    /// `cfg`. When `meta` is `None` or belongs to a different C-ABI family, falls back safely to
    /// canonical [`Self::from_brush_config_c`].
    #[must_use]
    pub fn from_brush_config_c_with_metadata(
        cfg: &BrushConfigC,
        meta: Option<&BrushPresetMetadata>,
    ) -> Self {
        let Some(m) = meta else {
            return Self::from_brush_config_c(cfg);
        };
        if m.kind.to_c_brush_kind() != cfg.brush_kind {
            return Self::from_brush_config_c(cfg);
        }

        let mut desc = Self::preset(m.kind);
        desc.begin_grow_length_pt =
            sanitize_finite_f32(m.begin_grow_length_pt, desc.begin_grow_length_pt).max(0.0);
        desc.body_smoothness =
            sanitize_finite_f32(m.body_smoothness, desc.body_smoothness).clamp(0.0, 1.0);
        desc.cell_opacity = sanitize_finite_f32(m.cell_opacity, desc.cell_opacity).clamp(0.0, 1.0);
        desc.altitude_sensitivity =
            sanitize_finite_f32(m.altitude_sensitivity, desc.altitude_sensitivity).clamp(0.0, 1.0);
        desc.opacity_from_force = m.opacity_from_force;
        desc.rotation_mode = m.rotation_mode;
        desc.texture_atlas_id = m.texture_atlas_id;
        desc.pattern_amplitude =
            sanitize_finite_f32(m.pattern_amplitude, desc.pattern_amplitude).clamp(0.0, 1.0);
        desc.pattern_spacing =
            sanitize_finite_f32(m.pattern_spacing, desc.pattern_spacing).clamp(0.0, 1.0);
        desc.laser_duration_ms = m.laser_duration_ms.clamp(500, 5000);
        desc.stability_level = m.stability_level.min(100);
        desc.pressure_sensitivity =
            sanitize_finite_f32(m.pressure_sensitivity, desc.pressure_sensitivity).clamp(0.0, 1.0);
        desc.handwriting_prediction = m.handwriting_prediction;
        desc.apply_brush_config_c(cfg);
        desc
    }

    /// Overlays all fields carried by a 48-byte [`BrushConfigC`] onto `self`, preserving
    /// descriptor-only metadata (such as `Flow` or `SoftBrush` identity, `begin_grow_length_pt`,
    /// `body_smoothness`, `pressure_sensitivity`, and matching [`StampRotationMode`] parameters)
    /// when `cfg.brush_kind` stays in the same C-ABI family.
    ///
    /// When `cfg.brush_kind` transitions to a different C-ABI brush family (for example,
    /// `Fountain -> LaserPointer` or `SoftBrush -> Watercolor` with `NON_BUILDUP`), `self` is
    /// first re-initialized from [`Self::preset`] of the incoming family so persistence and
    /// capability invariants (such as `EPHEMERAL_TTL` or `NO_BUILDUP`) are never violated.
    pub fn apply_brush_config_c(&mut self, cfg: &BrushConfigC) {
        let decoded = decode_c_flags(cfg.flags);
        let target_kind = Self::resolve_c_brush_kind(cfg.brush_kind, decoded);
        let keep_flow_identity = self.kind == BrushKind::Flow && target_kind == BrushKind::Fountain;
        let keep_soft_identity = self.kind == BrushKind::SoftBrush
            && target_kind == BrushKind::Watercolor
            && !decoded.non_buildup;
        if target_kind != self.kind && !keep_flow_identity && !keep_soft_identity {
            *self = Self::preset(target_kind);
        }

        self.base_width_pt = sanitize_finite_f32(cfg.base_width, self.base_width_pt)
            .clamp(MIN_BRUSH_WIDTH_PT, MAX_BRUSH_WIDTH_PT);
        self.color_rgba8 = cfg.rgba_packed;
        self.opacity = sanitize_finite_f32(cfg.opacity, self.opacity).clamp(0.0, 1.0);
        self.streamline = sanitize_finite_f32(cfg.streamline, self.streamline).clamp(0.0, 1.0);
        let converted_deg = cfg.nib_angle_rad.to_degrees();
        if cfg.nib_angle_rad.is_finite() && converted_deg.is_finite() {
            self.nib_angle_deg = converted_deg;
            self.raw_nib_angle_rad = Some((cfg.nib_angle_rad, converted_deg.to_bits()));
        } else {
            self.raw_nib_angle_rad = None;
        }

        self.apply_width_and_nib_from_c(cfg);

        if self.rotation_mode.to_c_rotation_mode() != cfg.rotation_mode {
            self.rotation_mode = StampRotationMode::from_c_rotation_mode(cfg.rotation_mode);
        }
        self.stamp_spacing_ratio = resolve_stamp_spacing(cfg.stamp_spacing, self.kind);

        self.straight_line_snap = decoded.straight_snap;
        if decoded.non_buildup || self.kind.uses_dual_texture_compositing() {
            self.capabilities.insert(BrushCapabilities::NO_BUILDUP);
        } else {
            self.capabilities.remove(BrushCapabilities::NO_BUILDUP);
        }
        self.pressure_cone_85_75 = decoded.pressure_cone_85_75;
        self.highlighter_blend = decoded.highlighter_blend;
        self.underline_pattern = decoded.line_pattern;
        self.tape_mode = decoded.tape_mode;
        self.laser_has_tail = decoded.laser_tail;
        self.horizontal_lock = decoded.horizontal_lock;
        self.auto_deselect_hint = decoded.auto_deselect_hint;
    }

    fn apply_width_and_nib_from_c(&mut self, cfg: &BrushConfigC) {
        let nib_thin = sanitize_finite_f32(cfg.nib_thin, 0.60).clamp(0.05, 1.0);
        self.nib_thin_ratio = nib_thin;
        let sharpness_s = ((0.60 - nib_thin.clamp(0.25, 0.95)) / 0.35).clamp(-1.0, 1.0);
        self.tip_sharpness = (sharpness_s * 100.0).round() as i8;
        self.synced_tip_sharpness = self.tip_sharpness;

        let mapped = map_tip_sharpness(self.tip_sharpness);
        let valid_min = cfg.min_width_mul.is_finite() && cfg.min_width_mul > 0.0;
        let valid_max = cfg.max_width_mul.is_finite() && cfg.max_width_mul >= cfg.min_width_mul;
        let (min_mul, max_mul) = if valid_min && valid_max {
            let min_c = cfg.min_width_mul.clamp(0.05, 10.0);
            let max_c = cfg.max_width_mul.clamp(min_c, 10.0);
            (min_c, max_c)
        } else {
            (mapped.min_width_mul, mapped.max_width_mul)
        };

        let is_dynamic = match cfg.width_source {
            0 => {
                self.fixed_width_locked = true;
                self.pressure_sensitivity = 0.0;
                false
            }
            1 => {
                self.fixed_width_locked = false;
                self.capabilities.insert(BrushCapabilities::PRESSURE);
                self.width_source = WidthSource::Force;
                self.ensure_positive_pressure_sensitivity();
                true
            }
            2 => {
                self.fixed_width_locked = false;
                self.capabilities.insert(BrushCapabilities::PRESSURE);
                self.width_source = WidthSource::Speed;
                self.ensure_positive_pressure_sensitivity();
                true
            }
            3 => {
                self.fixed_width_locked = false;
                self.capabilities.insert(BrushCapabilities::PRESSURE);
                self.width_source = WidthSource::ForceAndSpeed;
                self.ensure_positive_pressure_sensitivity();
                true
            }
            4 => {
                self.fixed_width_locked = false;
                self.capabilities.insert(BrushCapabilities::PRESSURE);
                self.width_source = WidthSource::Nib;
                self.ensure_positive_pressure_sensitivity();
                true
            }
            _ => {
                !self.fixed_width_locked
                    && self.capabilities.contains(BrushCapabilities::PRESSURE)
                    && sanitize_finite_f32(self.pressure_sensitivity, 0.0) > 0.0
            }
        };

        self.width_bounds_override = Some(WidthBoundsOverride {
            nib_thin,
            min_mul,
            max_mul,
            is_dynamic,
            captured_ps_bits: self.pressure_sensitivity.to_bits(),
        });

        match cfg.nib_rule {
            0 => self.capabilities.remove(BrushCapabilities::FLAT_NIB),
            1 => {
                self.capabilities.insert(BrushCapabilities::FLAT_NIB);
                self.nib_rule = NibRule::DownStroke;
            }
            2 => {
                self.capabilities.insert(BrushCapabilities::FLAT_NIB);
                self.nib_rule = NibRule::BroadEdge;
            }
            _ => {}
        }
    }

    fn resolve_c_brush_kind(raw_kind: u8, decoded: DecodedCFlags) -> BrushKind {
        let mut kind = BrushKind::from_c_brush_kind(raw_kind).unwrap_or(BrushKind::Fountain);
        if raw_kind == 7 && decoded.line_pattern == UnderlinePattern::Dotted {
            kind = BrushKind::DottedPen;
        }
        kind
    }

    fn ensure_positive_pressure_sensitivity(&mut self) {
        if !self.pressure_sensitivity.is_finite() || self.pressure_sensitivity <= 0.0 {
            self.pressure_sensitivity = 1.0;
        }
    }

    /// Maps `stability_level` (`0..=100`) and `streamline` (`0.0..=1.0`) onto validated `ink-math`
    /// [`CleanOptions`] (`Spec 02` §4.D).
    ///
    /// Keeps `position_fit_half_window_s = lerp(0.020, 0.042, stability)` strictly within the
    /// Spec §4.D `[20, 42] ms` range while activating `PositionSmoothing::OneEuro` (`min_cutoff_hz
    /// = lerp(2.4, 0.45, stability)`, `beta = lerp(0.5, 0.02, streamline)`) so both `stability`
    /// and `streamline` monotonically modulate `CleanStage`.
    #[must_use]
    pub fn to_clean_options(&self) -> CleanOptions {
        let stability = f64::from(self.stability_level.min(100)) / 100.0;
        let streamline = f64::from(sanitize_finite_f32(self.streamline, 0.25).clamp(0.0, 1.0));

        let mut opts = CleanOptions {
            position_mode: PositionSmoothing::OneEuro,
            position_fit_half_window_s: lerp_f64(0.020, 0.042, stability),
            position_window_half_window_s: lerp_f64(0.0085, 0.020, streamline),
            ..CleanOptions::default()
        };
        opts.position_one_euro.min_cutoff_hz = lerp_f64(2.4, 0.45, stability);
        opts.position_one_euro.beta = lerp_f64(0.5, 0.02, streamline);
        opts
    }

    /// Maps brush width, bipolar `tip_sharpness`, nib physics, and growth ramp onto validated
    /// `ink-math` [`WidthOptions`], sharing [`Self::resolved_width_params`] with
    /// [`Self::to_brush_config_c`].
    #[must_use]
    pub fn to_width_options(&self) -> WidthOptions {
        let base_w = f64::from(
            sanitize_finite_f32(self.base_width_pt, 2.5)
                .clamp(MIN_BRUSH_WIDTH_PT, MAX_BRUSH_WIDTH_PT),
        );
        let (_, nib_thin, min_mul, max_mul) = self.resolved_width_params();

        WidthOptions {
            base_pen_width_pt: base_w,
            source: self.width_source,
            min_width_ratio: f64::from(min_mul),
            max_width_ratio: f64::from(max_mul),
            nib_rule: self.nib_rule,
            nib_angle_deg: f64::from(sanitize_finite_f32(self.nib_angle_deg, 90.0)),
            nib_thin_ratio: f64::from(nib_thin).clamp(0.05, 1.0),
            use_roll_angle: self.capabilities.contains(BrushCapabilities::ROLL_ANGLE),
            grow_in_length_mult: (f64::from(
                sanitize_finite_f32(self.begin_grow_length_pt, 0.0).max(0.0),
            ) / base_w)
                .clamp(0.0, 10.0),
            ..WidthOptions::default()
        }
    }
}

/// Zero-copy borrowed GPU render output returned by [`crate::BrushEngine`].
#[derive(Debug)]
pub enum BrushRenderOutput<'a> {
    /// Vector triangle ribbon mesh (Fountain, Flow, Ballpoint, Technical, Calligraphy, Highlighter).
    Ribbon {
        /// Lightweight 24-byte ribbon vertices.
        vertices: &'a [InkRibbonVertex],
        /// Normal and local width of the vertex at the same index, for the 56-byte layout.
        frames: &'a [RibbonVertexFrame],
        /// Triangle index list (length is always a multiple of 3).
        indices: &'a [u32],
        /// Whether dual-texture Porter-Duff compositing is required (`Highlighter`).
        no_buildup: bool,
        /// Active highlighter blend mode (`Automatic` for non-highlighter pens).
        blend: HighlighterBlendMode,
    },
    /// Hardware-instanced stamp stream (`GraphitePencil`, `Watercolor`, `SoftBrush`).
    Stamps {
        /// 32-byte instanced stamp descriptors.
        instances: &'a [StampInstance],
        /// Whether dual-texture Porter-Duff compositing is required (`Watercolor`).
        no_buildup: bool,
        /// Texture atlas slot ID bound by the Metal/GLES fragment shader.
        atlas_id: u16,
    },
    /// Ephemeral TTL laser pointer geometry (never persisted to document or Undo history).
    EphemeralLaser {
        /// Decaying ribbon tail vertices (empty in `NoTail` / `Dot` mode or after TTL expiry).
        trail_vertices: &'a [InkRibbonVertex],
        /// Decaying ribbon tail triangle indices.
        trail_indices: &'a [u32],
        /// Current laser dot center `[x, y]` in page points.
        head_center: [f32; 2],
        /// Inner bright core radius (`0.45 * W`, `0.0` when expired).
        core_radius_pt: f32,
        /// Outer soft glow halo radius (`1.6 * W`, `0.0` when expired).
        halo_radius_pt: f32,
    },
}

#[inline]
fn sanitize_finite_f32(val: f32, fallback: f32) -> f32 {
    if val.is_finite() {
        val
    } else {
        fallback
    }
}

#[inline]
fn lerp_f64(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use ink_contracts::{decode_brush_blob, encode_brush_blob, BRUSH_BLOB_V1_LEN};

    use super::*;

    #[test]
    fn c_flags_masks_are_disjoint_and_cover_bits_0_to_12() {
        let all = [
            c_flags::STRAIGHT_SNAP,
            c_flags::NON_BUILDUP,
            c_flags::PRESSURE_CONE_85_75,
            c_flags::HIGHLIGHTER_BLEND_MASK,
            c_flags::LINE_PATTERN_MASK,
            c_flags::TAPE_MODE_MASK,
            c_flags::LASER_TAIL,
            c_flags::HORIZONTAL_LOCK,
            c_flags::AUTO_DESELECT_HINT,
        ];
        let mut combined = 0u32;
        for mask in all {
            assert_eq!(combined & mask, 0, "overlapping c_flags mask {mask:#x}");
            combined |= mask;
        }
        assert_eq!(combined, 0x1FFF);
    }

    #[test]
    fn c_flags_encode_decode_roundtrip_and_zeroes_upper_bits() {
        for blend in [
            HighlighterBlendMode::Automatic,
            HighlighterBlendMode::Normal,
            HighlighterBlendMode::Multiply,
            HighlighterBlendMode::Screen,
        ] {
            for pattern in [
                UnderlinePattern::Single,
                UnderlinePattern::Dotted,
                UnderlinePattern::Dashed,
                UnderlinePattern::Wave,
                UnderlinePattern::ZigZag,
                UnderlinePattern::Double,
            ] {
                for tape_mode in 0u8..=2 {
                    let flags = DecodedCFlags {
                        straight_snap: (tape_mode & 1) != 0,
                        non_buildup: matches!(blend, HighlighterBlendMode::Multiply),
                        pressure_cone_85_75: true,
                        highlighter_blend: blend,
                        line_pattern: pattern,
                        tape_mode,
                        laser_tail: matches!(pattern, UnderlinePattern::Wave),
                        horizontal_lock: matches!(pattern, UnderlinePattern::Double),
                        auto_deselect_hint: tape_mode == 2,
                    };
                    let encoded = encode_c_flags(flags);
                    assert_eq!(encoded & !0x1FFF, 0, "bits 13..31 must stay zero");
                    assert_eq!(decode_c_flags(encoded), flags);
                }
            }
        }

        // Reserved upper bits and reserved enum encodings sanitize cleanly.
        let dirty = 0xFFFF_E000
            | (0b111 << c_flags::LINE_PATTERN_SHIFT)
            | (0b11 << c_flags::TAPE_MODE_SHIFT);
        let decoded = decode_c_flags(dirty);
        assert_eq!(decoded.line_pattern, UnderlinePattern::Single);
        assert_eq!(decoded.tape_mode, 0);
    }

    #[test]
    fn bipolar_tip_sharpness_matches_contracts_md_exact_bounds() {
        let neg = map_tip_sharpness(-100);
        assert!((neg.nib_thin_ratio - 0.95).abs() < 1e-6);
        assert!((neg.min_width_mul - 0.60).abs() < 1e-6);
        assert!((neg.max_width_mul - 1.64).abs() < 1e-6);

        let zero = map_tip_sharpness(0);
        assert!((zero.nib_thin_ratio - 0.60).abs() < 1e-6);
        assert!((zero.min_width_mul - 0.40).abs() < 1e-6);
        assert!((zero.max_width_mul - 2.02).abs() < 1e-6);

        let pos = map_tip_sharpness(100);
        assert!((pos.nib_thin_ratio - 0.25).abs() < 1e-6);
        assert!((pos.min_width_mul - 0.20).abs() < 1e-6);
        assert!((pos.max_width_mul - 2.40).abs() < 1e-6);

        // Out-of-range i8 values clamp safely.
        assert_eq!(map_tip_sharpness(-128), neg);
        assert_eq!(map_tip_sharpness(127), pos);

        // Monotonicity across full -100..=+100 range.
        let mut prev = map_tip_sharpness(-100);
        for s in -99..=100 {
            let cur = map_tip_sharpness(s);
            assert!(cur.nib_thin_ratio <= prev.nib_thin_ratio + 1e-6);
            assert!(cur.min_width_mul <= prev.min_width_mul + 1e-6);
            assert!(cur.max_width_mul >= prev.max_width_mul - 1e-6);
            prev = cur;
        }
    }

    #[test]
    fn slider_to_width_pt_is_monotonic_and_bounded() {
        assert!((slider_to_width_pt(10, 10, 3000) - 0.2).abs() < 1e-5);
        assert!((slider_to_width_pt(3000, 10, 3000) - 60.0).abs() < 1e-4);
        assert!((slider_to_width_pt(0, 10, 3000) - 0.2).abs() < 1e-5);
        assert!((slider_to_width_pt(9999, 10, 3000) - 60.0).abs() < 1e-4);
        assert!((slider_to_width_pt(50, 50, 50) - 0.2).abs() < 1e-5);

        let mut prev = 0.0_f32;
        for v in (10..=3000).step_by(29) {
            let w = slider_to_width_pt(v, 10, 3000);
            assert!(w.is_finite() && (0.2..=60.0).contains(&w));
            assert!(w >= prev);
            prev = w;
        }
    }

    #[test]
    fn capabilities_bitops_and_truncation_work() {
        let mut caps = BrushCapabilities::empty();
        assert!(caps.is_empty());
        caps.insert(BrushCapabilities::PRESSURE | BrushCapabilities::ROLL_ANGLE);
        assert!(caps.contains(BrushCapabilities::PRESSURE));
        assert!(caps.contains(BrushCapabilities::ROLL_ANGLE));
        assert!(!caps.contains(BrushCapabilities::NO_BUILDUP));
        caps |= BrushCapabilities::FLAT_NIB;
        assert_eq!(
            caps & BrushCapabilities::FLAT_NIB,
            BrushCapabilities::FLAT_NIB
        );
        caps.remove(BrushCapabilities::ROLL_ANGLE);
        assert!(!caps.contains(BrushCapabilities::ROLL_ANGLE));

        let trunc = BrushCapabilities::from_bits_truncate(u32::MAX);
        assert_eq!(trunc.bits(), (1 << 11) - 1);
    }

    #[test]
    fn all_presets_produce_valid_brush_config_c_and_math_options() {
        let all_kinds = [
            BrushKind::Fountain,
            BrushKind::Flow,
            BrushKind::Ballpoint,
            BrushKind::TechnicalUnderline,
            BrushKind::ItalicCalligraphy,
            BrushKind::GraphitePencil,
            BrushKind::Highlighter,
            BrushKind::Watercolor,
            BrushKind::SoftBrush,
            BrushKind::DashedPen,
            BrushKind::DottedPen,
            BrushKind::LaserPointer,
            BrushKind::MaskingTape,
        ];

        for kind in all_kinds {
            let desc = BrushDescriptor::preset(kind);
            assert_eq!(desc.is_persistent(), kind != BrushKind::LaserPointer);
            assert_eq!(desc.to_clean_options().validate(), Ok(()));
            assert_eq!(desc.to_width_options().validate(), Ok(()));

            let cfg = desc.to_brush_config_c();
            assert_eq!(cfg.reserved, 0);
            assert_eq!(cfg.flags & !0x1FFF, 0);

            let blob = encode_brush_blob(&cfg);
            assert_eq!(blob.len(), BRUSH_BLOB_V1_LEN);
            let decoded_cfg = decode_brush_blob(&blob).expect("valid v1 brush_blob");
            assert_eq!(decoded_cfg, cfg);

            let roundtrip = BrushDescriptor::from_brush_config_c(&decoded_cfg);
            if kind == BrushKind::SoftBrush {
                // C-ABI brush_kind=6 always decodes to canonical Watercolor (NO_BUILDUP=true).
                assert_eq!(roundtrip.kind, BrushKind::Watercolor);
                assert_eq!(
                    roundtrip.to_brush_config_c().flags,
                    cfg.flags | c_flags::NON_BUILDUP
                );
            } else {
                assert_eq!(roundtrip.to_brush_config_c().flags, cfg.flags);
            }
            assert_eq!(roundtrip.to_brush_config_c().reserved, 0);
        }

        // Verify lnote tilt/opacity codec table parity with ink-doc ChannelMask::for_brush.
        assert_eq!(
            BrushKind::GraphitePencil.persists_tilt_and_opacity_in_lnote(),
            (true, true)
        );
        assert_eq!(
            BrushKind::ItalicCalligraphy.persists_tilt_and_opacity_in_lnote(),
            (true, false)
        );
        assert_eq!(
            BrushKind::Watercolor.persists_tilt_and_opacity_in_lnote(),
            (false, true)
        );
        assert_eq!(
            BrushKind::SoftBrush.persists_tilt_and_opacity_in_lnote(),
            (false, true)
        );
        assert_eq!(
            BrushKind::Fountain.persists_tilt_and_opacity_in_lnote(),
            (false, false)
        );
    }

    #[test]
    fn feel_presets_and_non_finite_config_sanitization() {
        let presets = [
            BrushFeelPreset::CalligraphyClassic,
            BrushFeelPreset::CalligraphyExpressive,
            BrushFeelPreset::SoftRounded,
            BrushFeelPreset::CreamyFlow,
            BrushFeelPreset::FineNib,
        ];
        for feel in presets {
            let mut desc = BrushDescriptor::preset(BrushKind::Fountain);
            desc.apply_feel_preset(feel);
            assert_eq!(desc.to_clean_options().validate(), Ok(()));
            assert_eq!(desc.to_width_options().validate(), Ok(()));
        }

        let bad_cfg = BrushConfigC {
            brush_kind: 99,
            width_source: 3,
            nib_rule: 1,
            rotation_mode: 9,
            base_width: f32::NAN,
            min_width_mul: f32::INFINITY,
            max_width_mul: f32::NEG_INFINITY,
            nib_angle_rad: f32::NAN,
            nib_thin: f32::NAN,
            streamline: f32::INFINITY,
            opacity: -5.0,
            rgba_packed: 0xFF00_0000,
            stamp_spacing: f32::NAN,
            flags: u32::MAX,
            reserved: 0,
        };
        let sanitized = BrushDescriptor::from_brush_config_c(&bad_cfg);
        assert!(sanitized.base_width_pt.is_finite());
        assert!(sanitized.opacity.is_finite());
        assert!(sanitized.streamline.is_finite());
        assert!(sanitized.nib_angle_deg.is_finite());
        assert!(sanitized.nib_thin_ratio.is_finite());
        assert_eq!(sanitized.to_clean_options().validate(), Ok(()));
        assert_eq!(sanitized.to_width_options().validate(), Ok(()));
    }

    #[test]
    fn overflow_nib_angle_rad_never_leaks_inf() {
        for extreme in [f32::MAX, -f32::MAX, 1.0e37_f32, -1.0e37_f32] {
            let cfg = BrushConfigC {
                nib_angle_rad: extreme,
                ..BrushDescriptor::preset(BrushKind::Fountain).to_brush_config_c()
            };
            let decoded = BrushDescriptor::from_brush_config_c(&cfg);
            assert!(
                decoded.nib_angle_deg.is_finite(),
                "nib_angle_deg must stay finite for input {extreme}"
            );
            assert_eq!(decoded.to_width_options().validate(), Ok(()));
            assert!(decoded.to_brush_config_c().nib_angle_rad.is_finite());
        }
    }

    #[test]
    fn pressure_cone_flag_and_custom_width_bounds_roundtrip_exactly() {
        // Independent bit 2 preservation on both dynamic and fixed width sources.
        let mut dynamic_no_cone = BrushDescriptor::preset(BrushKind::Fountain).to_brush_config_c();
        dynamic_no_cone.flags &= !c_flags::PRESSURE_CONE_85_75;
        let round_dyn = BrushDescriptor::from_brush_config_c(&dynamic_no_cone).to_brush_config_c();
        assert_eq!(round_dyn.flags & c_flags::PRESSURE_CONE_85_75, 0);

        let mut fixed_with_cone = BrushDescriptor::preset(BrushKind::Ballpoint).to_brush_config_c();
        fixed_with_cone.flags |= c_flags::PRESSURE_CONE_85_75;
        let round_fix = BrushDescriptor::from_brush_config_c(&fixed_with_cone).to_brush_config_c();
        assert_eq!(
            round_fix.flags & c_flags::PRESSURE_CONE_85_75,
            c_flags::PRESSURE_CONE_85_75
        );

        // Exact bit-for-bit preservation of custom valid (nib_thin, min_width_mul, max_width_mul).
        let mut custom = BrushDescriptor::preset(BrushKind::Fountain).to_brush_config_c();
        custom.nib_thin = 0.50;
        custom.min_width_mul = 0.30;
        custom.max_width_mul = 1.80;
        let mut desc = BrushDescriptor::from_brush_config_c(&custom);
        let back = desc.to_brush_config_c();
        assert_eq!(back.nib_thin.to_bits(), 0.50_f32.to_bits());
        assert_eq!(back.min_width_mul.to_bits(), 0.30_f32.to_bits());
        assert_eq!(back.max_width_mul.to_bits(), 1.80_f32.to_bits());

        // Even tiny sub-1e-6 direct edits to nib_thin_ratio take effect immediately.
        desc.nib_thin_ratio = 0.500_000_5_f32;
        assert_eq!(
            desc.to_brush_config_c().nib_thin.to_bits(),
            0.500_000_5_f32.to_bits()
        );

        // All 201 sharpness levels at ps=1.0 match map_tip_sharpness bit-for-bit.
        for s in -100..=100_i8 {
            let mut fountain_s = BrushDescriptor::preset(BrushKind::Fountain);
            fountain_s.set_tip_sharpness(s);
            let mapped = map_tip_sharpness(s);
            let cfg_s = fountain_s.to_brush_config_c();
            assert_eq!(cfg_s.nib_thin.to_bits(), mapped.nib_thin_ratio.to_bits());
            assert_eq!(
                cfg_s.min_width_mul.to_bits(),
                mapped.min_width_mul.to_bits()
            );
            assert_eq!(
                cfg_s.max_width_mul.to_bits(),
                mapped.max_width_mul.to_bits()
            );
        }

        // Direct nib_thin_ratio customization on ItalicCalligraphy is honored in both adapters.
        let mut italic = BrushDescriptor::preset(BrushKind::ItalicCalligraphy);
        italic.nib_thin_ratio = 0.30;
        assert_eq!(
            italic.to_brush_config_c().nib_thin.to_bits(),
            0.30_f32.to_bits()
        );
        assert!((italic.to_width_options().nib_thin_ratio - 0.30).abs() < 1e-6);

        // Overlay preserves non-ABI metadata (Flow identity, ps=0.65, custom rotation payload).
        let mut flow = BrushDescriptor::preset(BrushKind::Flow);
        flow.rotation_mode = StampRotationMode::Fixed { angle_rad: 1.2 };
        let cfg = flow.to_brush_config_c();
        flow.apply_brush_config_c(&cfg);
        assert_eq!(flow.kind, BrushKind::Flow);
        assert!((flow.begin_grow_length_pt - 8.0).abs() < 1e-6);
        assert_eq!(flow.pressure_sensitivity.to_bits(), 0.65_f32.to_bits());
        assert_eq!(
            flow.rotation_mode,
            StampRotationMode::Fixed { angle_rad: 1.2 }
        );
        assert_eq!(flow.to_brush_config_c(), cfg);

        // Changing sharpness after overlay emits canonical CONTRACTS.md bounds while preserving
        // Flow's pressure_sensitivity=0.65 for live width modulation (no double-scaling).
        flow.set_tip_sharpness(100);
        assert_eq!(flow.pressure_sensitivity.to_bits(), 0.65_f32.to_bits());
        assert_eq!(
            flow.to_brush_config_c().min_width_mul.to_bits(),
            0.20_f32.to_bits()
        );
        assert_eq!(
            flow.to_brush_config_c().max_width_mul.to_bits(),
            2.40_f32.to_bits()
        );

        // Applying a different C-ABI family resets kind & persistence (Fountain -> LaserPointer).
        let mut fountain = BrushDescriptor::preset(BrushKind::Fountain);
        let laser_cfg = BrushDescriptor::preset(BrushKind::LaserPointer).to_brush_config_c();
        fountain.apply_brush_config_c(&laser_cfg);
        assert_eq!(fountain.kind, BrushKind::LaserPointer);
        assert!(!fountain.is_persistent());

        // Fixed-width overlay locks Fixed mode across set_tip_sharpness/apply_feel_preset;
        // explicit set_fixed_width(false) + raising ps cleanly restores dynamic width.
        let mut f_dyn = BrushDescriptor::preset(BrushKind::Fountain);
        let mut f_fixed_cfg = f_dyn.to_brush_config_c();
        f_fixed_cfg.width_source = 0;
        f_dyn.apply_brush_config_c(&f_fixed_cfg);
        assert_eq!(f_dyn.to_brush_config_c().width_source, 0);
        f_dyn.set_tip_sharpness(80);
        assert_eq!(f_dyn.to_brush_config_c().width_source, 0);
        f_dyn.set_fixed_width(false);
        f_dyn.pressure_sensitivity = 0.5;
        assert_ne!(f_dyn.to_brush_config_c().width_source, 0);
        assert_eq!(
            f_dyn.to_brush_config_c().min_width_mul.to_bits(),
            0.24_f32.to_bits()
        );
    }

    #[test]
    fn preset_metadata_roundtrip_and_fixed_width_lock_invariants() {
        // Lossless SoftBrush reconstruction via BrushPresetMetadata (atlas 3, NO_BUILDUP=false).
        let mut soft = BrushDescriptor::preset(BrushKind::SoftBrush);
        soft.rotation_mode = StampRotationMode::Period {
            period_steps: 5,
            step_rad: 0.42,
        };
        let soft_cfg = soft.to_brush_config_c();
        let soft_meta = soft.preset_metadata();
        let restored_soft =
            BrushDescriptor::from_brush_config_c_with_metadata(&soft_cfg, Some(&soft_meta));
        assert_eq!(restored_soft.kind, BrushKind::SoftBrush);
        assert_eq!(restored_soft.texture_atlas_id, 3);
        assert!(!restored_soft
            .capabilities
            .contains(BrushCapabilities::NO_BUILDUP));
        assert_eq!(restored_soft.rotation_mode, soft.rotation_mode);

        // Lossless Flow reconstruction with metadata vs. canonical Watercolor/Fountain without metadata.
        let flow = BrushDescriptor::preset(BrushKind::Flow);
        let flow_cfg = flow.to_brush_config_c();
        let flow_meta = flow.preset_metadata();
        let restored_flow =
            BrushDescriptor::from_brush_config_c_with_metadata(&flow_cfg, Some(&flow_meta));
        assert_eq!(restored_flow.kind, BrushKind::Flow);
        assert!((restored_flow.begin_grow_length_pt - 8.0).abs() < 1e-6);
        assert_eq!(
            BrushDescriptor::from_brush_config_c_with_metadata(&soft_cfg, None).kind,
            BrushKind::Watercolor
        );

        // ItalicCalligraphy explicitly locked to Fixed survives set_tip_sharpness & apply_feel_preset.
        let mut italic = BrushDescriptor::preset(BrushKind::ItalicCalligraphy);
        italic.set_fixed_width(true);
        italic.set_tip_sharpness(80);
        italic.apply_feel_preset(BrushFeelPreset::CalligraphyExpressive);
        assert!(!italic.resolved_width_params().0);
        assert_eq!(italic.to_brush_config_c().width_source, 0);
        assert_eq!(
            italic.to_brush_config_c().min_width_mul.to_bits(),
            1.0_f32.to_bits()
        );
        assert_eq!(
            italic.to_brush_config_c().max_width_mul.to_bits(),
            1.0_f32.to_bits()
        );
    }

    #[test]
    fn raw_nib_angle_rad_subkind_transitions_nib_zero_ps_and_stamp_spacing() {
        // Raw nib_angle_rad bits (e.g. 0.01_f32 = 0x3C23D70A) survive 49 B brush_blob round-trip
        // and set_tip_sharpness with 0 ULP drift until nib_angle_deg itself is edited.
        let mut rad_cfg = BrushDescriptor::preset(BrushKind::ItalicCalligraphy).to_brush_config_c();
        rad_cfg.nib_angle_rad = 0.01_f32;
        let rad_blob = encode_brush_blob(&rad_cfg);
        let rad_decoded_cfg = decode_brush_blob(&rad_blob).expect("valid blob");
        let mut rad_desc = BrushDescriptor::from_brush_config_c(&rad_decoded_cfg);
        assert_eq!(
            rad_desc.to_brush_config_c().nib_angle_rad.to_bits(),
            0.01_f32.to_bits()
        );
        rad_desc.set_tip_sharpness(50);
        assert_eq!(
            rad_desc.to_brush_config_c().nib_angle_rad.to_bits(),
            0.01_f32.to_bits()
        );
        rad_desc.nib_angle_deg = 45.0;
        assert_eq!(
            rad_desc.to_brush_config_c().nib_angle_rad.to_bits(),
            45.0_f32.to_radians().to_bits()
        );

        // C-ABI brush_kind=6 with NON_BUILDUP=0 decodes canonically to Watercolor (atlas=2, NO_BUILDUP=true);
        // SoftBrush identity/atlas=3 is preserved only when overlaying onto an existing SoftBrush.
        let soft_cfg = BrushDescriptor::preset(BrushKind::SoftBrush).to_brush_config_c();
        let decoded_wc = BrushDescriptor::from_brush_config_c(&soft_cfg);
        assert_eq!(decoded_wc.kind, BrushKind::Watercolor);
        assert_eq!(decoded_wc.texture_atlas_id, 2);
        assert!(decoded_wc
            .capabilities
            .contains(BrushCapabilities::NO_BUILDUP));

        let mut soft = BrushDescriptor::preset(BrushKind::SoftBrush);
        soft.apply_brush_config_c(&soft_cfg);
        assert_eq!(soft.kind, BrushKind::SoftBrush);
        assert_eq!(soft.texture_atlas_id, 3);
        let wc_cfg = BrushDescriptor::preset(BrushKind::Watercolor).to_brush_config_c();
        soft.apply_brush_config_c(&wc_cfg);
        assert_eq!(soft.kind, BrushKind::Watercolor);
        assert_eq!(soft.texture_atlas_id, 2);

        let mut dashed = BrushDescriptor::preset(BrushKind::DashedPen);
        let dotted_cfg = BrushDescriptor::preset(BrushKind::DottedPen).to_brush_config_c();
        dashed.apply_brush_config_c(&dotted_cfg);
        assert_eq!(dashed.kind, BrushKind::DottedPen);
        assert_eq!(dashed.underline_pattern, UnderlinePattern::Dotted);

        // Nib + FLAT_NIB stays dynamic (width_source=4) even when pressure_sensitivity == 0.0.
        let mut nib_zero_ps = BrushDescriptor::preset(BrushKind::ItalicCalligraphy);
        nib_zero_ps.pressure_sensitivity = 0.0;
        let (nib_dyn, _, _, _) = nib_zero_ps.resolved_width_params();
        assert!(nib_dyn);
        assert_eq!(nib_zero_ps.to_brush_config_c().width_source, 4);

        // Stamp spacing resolution matches C-ABI clamping [0.02, 2.0].
        assert_eq!(
            resolve_stamp_spacing(3.0, BrushKind::GraphitePencil).to_bits(),
            MAX_STAMP_SPACING_RATIO.to_bits()
        );
        assert_eq!(
            resolve_stamp_spacing(0.001, BrushKind::GraphitePencil).to_bits(),
            MIN_STAMP_SPACING_RATIO.to_bits()
        );
        assert_eq!(
            resolve_stamp_spacing(f32::NAN, BrushKind::Watercolor).to_bits(),
            0.25_f32.to_bits()
        );
    }

    #[test]
    fn pressure_sensitivity_consistency_between_c_abi_and_width_options() {
        for ps in [0.0_f32, 0.5, 1.0, f32::NAN] {
            let mut desc = BrushDescriptor::preset(BrushKind::Fountain);
            desc.tip_sharpness = 0;
            desc.pressure_sensitivity = ps;
            let cfg = desc.to_brush_config_c();
            let width = desc.to_width_options();
            let (is_dyn, nib_thin, min_mul, max_mul) = desc.resolved_width_params();
            assert_eq!(width.validate(), Ok(()));
            assert_eq!(cfg.nib_thin.to_bits(), nib_thin.to_bits());
            assert_eq!(cfg.min_width_mul.to_bits(), min_mul.to_bits());
            assert_eq!(cfg.max_width_mul.to_bits(), max_mul.to_bits());
            assert!((f64::from(cfg.min_width_mul) - width.min_width_ratio).abs() < 1e-6);
            assert!((f64::from(cfg.max_width_mul) - width.max_width_ratio).abs() < 1e-6);
            if !ps.is_finite() || ps <= 0.0 {
                assert!(!is_dyn);
                assert_eq!(cfg.width_source, 0);
                assert_eq!(cfg.min_width_mul.to_bits(), 1.0_f32.to_bits());
                assert_eq!(cfg.max_width_mul.to_bits(), 1.0_f32.to_bits());
            } else {
                assert!(is_dyn);
                assert_ne!(cfg.width_source, 0);
                // Canonical CONTRACTS.md bounds stay unscaled in C-ABI and WidthOptions.
                assert_eq!(cfg.min_width_mul.to_bits(), 0.40_f32.to_bits());
                assert_eq!(cfg.max_width_mul.to_bits(), 2.02_f32.to_bits());
            }
        }
    }

    #[test]
    fn feel_presets_exact_table_and_stability_extremes() {
        let expected_table = [
            (BrushFeelPreset::CalligraphyClassic, 35_i8, 0.25_f32),
            (BrushFeelPreset::CalligraphyExpressive, 70_i8, 0.15_f32),
            (BrushFeelPreset::SoftRounded, -40_i8, 0.35_f32),
            (BrushFeelPreset::CreamyFlow, 0_i8, 0.50_f32),
            (BrushFeelPreset::FineNib, 55_i8, 0.20_f32),
        ];

        for (preset, exp_sharpness, exp_streamline) in expected_table {
            let mut desc = BrushDescriptor::preset(BrushKind::Fountain);
            desc.apply_feel_preset(preset);
            assert_eq!(desc.tip_sharpness, exp_sharpness);
            assert_eq!(desc.streamline.to_bits(), exp_streamline.to_bits());
            let mapped = map_tip_sharpness(exp_sharpness);
            assert_eq!(
                desc.nib_thin_ratio.to_bits(),
                mapped.nib_thin_ratio.to_bits()
            );
            assert_eq!(desc.to_clean_options().validate(), Ok(()));
            assert_eq!(desc.to_width_options().validate(), Ok(()));
        }

        let mut d0 = BrushDescriptor::preset(BrushKind::Fountain);
        d0.streamline = 0.0;
        d0.stability_level = 0;
        let c0 = d0.to_clean_options();
        assert!((c0.position_one_euro.min_cutoff_hz - 2.4).abs() < 1e-12);
        assert!((c0.position_fit_half_window_s - 0.020).abs() < 1e-12);

        let mut d100 = d0.clone();
        d100.stability_level = 100;
        let c100 = d100.to_clean_options();
        assert!((c100.position_one_euro.min_cutoff_hz - 0.45).abs() < 1e-12);
        assert!((c100.position_fit_half_window_s - 0.042).abs() < 1e-12);

        let mut d255 = d0;
        d255.stability_level = 255;
        assert_eq!(d255.to_clean_options(), c100);
    }

    #[test]
    fn streamline_actively_modulates_ink_math_clean_stage_one_euro_output() {
        use ink_contracts::RawTouchSample;
        use ink_math::{CleanStage, TouchPhase};

        fn run_clean_jitter(
            stability_level: u8,
            streamline: f32,
            mode: PositionSmoothing,
        ) -> (Vec<f32>, f64) {
            let mut desc = BrushDescriptor::preset(BrushKind::Fountain);
            desc.stability_level = stability_level;
            desc.streamline = streamline;
            let mut opts = desc.to_clean_options();
            opts.position_mode = mode;
            assert_eq!(opts.validate(), Ok(()));

            let mut stage = CleanStage::new(opts);
            let mut ys = Vec::new();
            let count = 48_usize;
            for i in 0..count {
                let jitter = if i % 2 == 0 { 4.0_f32 } else { -4.0_f32 };
                let phase = if i == 0 {
                    TouchPhase::Began as u8
                } else if i + 1 == count {
                    TouchPhase::Ended as u8
                } else {
                    TouchPhase::Moved as u8
                };
                let sample = RawTouchSample {
                    x: (i as f32) * 3.5,
                    y: 50.0 + jitter,
                    force: 0.5,
                    altitude: core::f32::consts::FRAC_PI_3,
                    azimuth: 0.0,
                    roll_angle: 0.0,
                    timestamp_sec: (i as f64) / 240.0,
                    estimation_update_index: 0,
                    phase,
                    input_kind: 0,
                    flags: 0,
                    zoom_scale: 1.0,
                };
                let slice = stage.push_raw(sample).expect("push_raw should succeed");
                for s in &slice.samples[slice.newly_frozen_range] {
                    ys.push(s.y);
                }
            }
            let fin = stage.finish();
            for s in &fin.samples[fin.newly_frozen_range] {
                ys.push(s.y);
            }

            let interior = &ys[8..ys.len().saturating_sub(8)];
            let mse = interior
                .iter()
                .map(|&y| {
                    let dy = f64::from(y) - 50.0;
                    dy * dy
                })
                .sum::<f64>()
                / (interior.len().max(1) as f64);
            (ys, mse.sqrt())
        }

        // Default OneEuro mode: higher streamline monotonically reduces jitter.
        let (ys_0, rms_0) = run_clean_jitter(1, 0.0, PositionSmoothing::OneEuro);
        let (ys_half, rms_half) = run_clean_jitter(1, 0.5, PositionSmoothing::OneEuro);
        let (ys_1, rms_1) = run_clean_jitter(1, 1.0, PositionSmoothing::OneEuro);

        assert_eq!(ys_0.len(), ys_half.len());
        assert_eq!(ys_0.len(), ys_1.len());
        let max_diff_0_half = ys_0
            .iter()
            .zip(ys_half.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        let max_diff_half_1 = ys_half
            .iter()
            .zip(ys_1.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_diff_0_half > 1e-3,
            "streamline 0.0 vs 0.5 must measurably change OneEuro coordinates (diff={max_diff_0_half})"
        );
        assert!(
            max_diff_half_1 > 1e-3,
            "streamline 0.5 vs 1.0 must measurably change OneEuro coordinates (diff={max_diff_half_1})"
        );
        assert!(
            rms_1 < rms_half && rms_half < rms_0,
            "higher streamline must attenuate OneEuro jitter more: rms(0.0)={rms_0}, rms(0.5)={rms_half}, rms(1.0)={rms_1}"
        );

        // Explicit PositionSmoothing::Fit mode: stability_level monotonically modulates [20, 42] ms Fit smoothing.
        let (_, fit_rms_0) = run_clean_jitter(0, 0.0, PositionSmoothing::Fit);
        let (_, fit_rms_100) = run_clean_jitter(100, 0.0, PositionSmoothing::Fit);
        assert!(
            fit_rms_100 < fit_rms_0,
            "higher stability must attenuate Fit jitter more: rms(0)={fit_rms_0}, rms(100)={fit_rms_100}"
        );
    }
}
