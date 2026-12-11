//! Cold-path UI, Custom Pen Case, Toolbar, Eraser, Tool-Isolated Palette Library, and
//! Appearance/Eye-Care persistence (`docs/CONTRACTS.md` §8.1–8.6).

use std::collections::{BTreeMap, HashSet};

use ink_contracts::pack_premul_rgba8;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

use crate::db::MetaDatabase;
use crate::error::StorageError;

/// Current JSON schema version for all §8 UI preference payloads.
pub const UI_PREFS_SCHEMA_VERSION: u16 = 1;

/// Hard upper bound on Custom Pen Case slots (`CONTRACTS.md` §8.2).
pub const MAX_PEN_SLOTS: usize = 16;

/// Hard upper bound on swatches per named palette (`CONTRACTS.md` §8.4).
pub const MAX_PALETTE_SWATCHES: usize = 50;

/// Hard upper bound on recent/undo color history (`CONTRACTS.md` §8.4).
pub const MAX_RECENT_COLORS: usize = 16;

/// Canonical `ui_preferences.pref_key` for [`ToolbarLayoutConfig`].
pub const PREF_KEY_TOOLBAR_LAYOUT: &str = "toolbar_layout";
/// Canonical `ui_preferences.pref_key` for [`CustomPenCaseConfig`].
pub const PREF_KEY_PEN_CASE: &str = "pen_case";
/// Canonical `ui_preferences.pref_key` for [`EraserPreferences`].
pub const PREF_KEY_ERASER_PREFS: &str = "eraser_prefs";
/// Canonical `ui_preferences.pref_key` for [`ToolPaletteLibrary`].
pub const PREF_KEY_PALETTE_LIBRARY: &str = "palette_library";
/// Canonical `ui_preferences.pref_key` for [`AppearanceEyeCareConfig`].
pub const PREF_KEY_APPEARANCE_EYE_CARE: &str = "appearance_eye_care";
/// Canonical `ui_preferences.pref_key` for [`LassoFilterMask`].
pub const PREF_KEY_LASSO_FILTER: &str = "lasso_filter";

/// Tool kinds considered writing pens for the minimum-1-writing-pen guard.
const WRITING_TOOL_KINDS: &[&str] = &[
    "fountain",
    "ballpoint",
    "pencil",
    "highlighter",
    "technical",
    "calligraphy",
    "watercolor",
    "dashed",
];

/// All valid `PenSlotConfig::tool_kind` identifiers (`CONTRACTS.md` §8.2).
const ALL_TOOL_KINDS: &[&str] = &[
    "fountain",
    "ballpoint",
    "pencil",
    "highlighter",
    "technical",
    "calligraphy",
    "watercolor",
    "dashed",
    "laser",
    "maskingTape",
    "eraser",
    "lasso",
    "ruler",
];

const VALID_TOOLBAR_STYLES: &[&str] = &["floating", "topSticky"];
const VALID_DOCK_EDGES: &[&str] = &["top", "bottom", "leading", "trailing"];
const VALID_SIDEBAR_EDGES: &[&str] = &["leading", "trailing"];
const VALID_SIDEBAR_PRESENTATIONS: &[&str] = &["sidebar", "sheet"];
const VALID_ERASER_MODES: &[&str] = &["stroke", "precision", "lasso"];
const VALID_DOUBLE_TAP_ACTIONS: &[&str] =
    &["switchEraser", "switchLastTool", "showColorPalette", "none"];
const VALID_SQUEEZE_ACTIONS: &[&str] = &["arcMenu", "switchEraser", "switchLastTool", "undo"];
const VALID_COLOR_SCHEMES: &[&str] = &["system", "light", "dark"];
const VALID_ACCENT_THEMES: &[&str] = &[
    "inkBlue",
    "forestGreen",
    "deepIndigo",
    "plumPurple",
    "coralRose",
    "graphiteMono",
];

/// Toolbar, pen-case docking, and sidebar layout configuration (`CONTRACTS.md` §8.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolbarLayoutConfig {
    pub schema_version: u16,
    pub style: String,
    pub pen_case_dock_edge: String,
    pub pen_case_collapsed: bool,
    pub floating_quick_extension_expanded: bool,
    pub leading_tool_ids: Vec<String>,
    pub trailing_tool_ids: Vec<String>,
    pub hidden_tool_ids: Vec<String>,
    pub sidebar_edge: String,
    pub sidebar_width_pt: f32,
    pub sidebar_presentation: String,
    pub reading_focus_mode: bool,
}

impl Default for ToolbarLayoutConfig {
    fn default() -> Self {
        Self {
            schema_version: UI_PREFS_SCHEMA_VERSION,
            style: "floating".to_owned(),
            pen_case_dock_edge: "trailing".to_owned(),
            pen_case_collapsed: false,
            floating_quick_extension_expanded: true,
            leading_tool_ids: vec![
                "back".to_owned(),
                "sidebar".to_owned(),
                "undo".to_owned(),
                "redo".to_owned(),
            ],
            trailing_tool_ids: vec![
                "appearance".to_owned(),
                "search".to_owned(),
                "audio".to_owned(),
                "share".to_owned(),
            ],
            hidden_tool_ids: vec!["ruler".to_owned(), "laser".to_owned()],
            sidebar_edge: "leading".to_owned(),
            sidebar_width_pt: 300.0,
            sidebar_presentation: "sidebar".to_owned(),
            reading_focus_mode: false,
        }
    }
}

/// Multi-slot pre-configured Custom Pen Case configuration (`CONTRACTS.md` §8.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomPenCaseConfig {
    pub schema_version: u16,
    pub max_slots: u8,
    pub active_slot_id: String,
    pub previous_writing_slot_id: Option<String>,
    pub global_stability: u8,
    pub slots: Vec<PenSlotConfig>,
}

/// Single independent tool/pen slot inside [`CustomPenCaseConfig`] (`CONTRACTS.md` §8.2).
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PenSlotConfig {
    pub slot_id: String,
    pub tool_kind: String,
    pub display_name: Option<String>,
    pub base_width_pt: f32,
    pub quick_thickness_presets_pt: [f32; 3],
    pub opacity: f32,
    pub rgba_packed: u32,
    pub pressure_sensitivity: f32,
    pub tip_sharpness: i8,
    pub streamline: f32,
    pub nib_angle_deg: f32,
    pub follow_barrel_roll: bool,
    pub prediction_enabled: bool,
    pub straight_line_snap: bool,
    pub highlighter_blend_mode: u8,
    pub line_pattern: u8,
    pub pattern_spacing: f32,
    pub pattern_amplitude: f32,
    pub horizontal_lock: bool,
    pub tape_mode: u8,
    pub tape_texture_id: Option<String>,
    pub laser_tail_enabled: bool,
    pub laser_fade_duration_sec: f32,
    pub active_palette_id: Option<String>,
}

fn default_pen_slot(
    slot_id: &str,
    tool_kind: &str,
    display_name: &str,
    base_width_pt: f32,
    quick_thickness_presets_pt: [f32; 3],
    opacity: f32,
    rgba_packed: u32,
) -> PenSlotConfig {
    PenSlotConfig {
        slot_id: slot_id.to_owned(),
        tool_kind: tool_kind.to_owned(),
        display_name: Some(display_name.to_owned()),
        base_width_pt,
        quick_thickness_presets_pt,
        opacity,
        rgba_packed,
        pressure_sensitivity: 0.35,
        tip_sharpness: 0,
        streamline: 0.35,
        nib_angle_deg: 90.0,
        follow_barrel_roll: false,
        prediction_enabled: true,
        straight_line_snap: false,
        highlighter_blend_mode: 0,
        line_pattern: 0,
        pattern_spacing: 0.25,
        pattern_amplitude: 0.2,
        horizontal_lock: false,
        tape_mode: 0,
        tape_texture_id: None,
        laser_tail_enabled: false,
        laser_fade_duration_sec: 1.5,
        active_palette_id: None,
    }
}

impl Default for CustomPenCaseConfig {
    fn default() -> Self {
        let black_ink = pack_premul_rgba8(18, 22, 31, 255);
        let royal_blue = pack_premul_rgba8(29, 78, 216, 255);
        let pastel_yellow = pack_premul_rgba8(254, 240, 138, 128);
        let neutral_slate = pack_premul_rgba8(100, 116, 139, 255);

        let mut fountain = default_pen_slot(
            "slot-fountain-black",
            "fountain",
            "0.4mm Siyah Dolma Kalem",
            1.4,
            [0.8, 1.4, 2.4],
            1.0,
            black_ink,
        );
        fountain.pressure_sensitivity = 0.75;
        fountain.tip_sharpness = 15;
        fountain.streamline = 0.4;
        fountain.nib_angle_deg = 45.0;
        fountain.follow_barrel_roll = true;

        let ballpoint = default_pen_slot(
            "slot-ballpoint-blue",
            "ballpoint",
            "0.6mm Mavi Tükenmez",
            1.8,
            [1.0, 1.8, 3.0],
            1.0,
            royal_blue,
        );

        let mut highlighter = default_pen_slot(
            "slot-highlighter-yellow",
            "highlighter",
            "Pastel Sarı Fosforlu",
            14.0,
            [8.0, 14.0, 22.0],
            0.5,
            pastel_yellow,
        );
        highlighter.pressure_sensitivity = 0.1;
        highlighter.streamline = 0.5;
        highlighter.straight_line_snap = true;

        let mut eraser = default_pen_slot(
            "slot-eraser",
            "eraser",
            "Silgi",
            18.0,
            [8.0, 18.0, 36.0],
            1.0,
            neutral_slate,
        );
        eraser.pressure_sensitivity = 0.0;
        eraser.streamline = 0.0;
        eraser.prediction_enabled = false;
        eraser.pattern_spacing = 0.0;
        eraser.pattern_amplitude = 0.0;

        let mut lasso = default_pen_slot(
            "slot-lasso",
            "lasso",
            "Kement",
            2.0,
            [1.0, 2.0, 3.0],
            1.0,
            neutral_slate,
        );
        lasso.pressure_sensitivity = 0.0;
        lasso.streamline = 0.0;
        lasso.prediction_enabled = false;
        lasso.pattern_spacing = 0.0;
        lasso.pattern_amplitude = 0.0;

        Self {
            schema_version: UI_PREFS_SCHEMA_VERSION,
            max_slots: 16,
            active_slot_id: "slot-fountain-black".to_owned(),
            previous_writing_slot_id: Some("slot-fountain-black".to_owned()),
            global_stability: 4,
            slots: vec![fountain, ballpoint, highlighter, eraser, lasso],
        }
    }
}

/// 4-channel eraser ergonomics preferences (`CONTRACTS.md` §8.3).
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EraserPreferences {
    pub schema_version: u16,
    pub mode: String,
    pub radius_pt: f32,
    pub auto_deselect_after_use: bool,
    pub erase_highlighter_only: bool,
    pub erase_masking_tapes: bool,
    pub hold_to_erase_enabled: bool,
    pub hold_to_erase_sensitivity: u8,
    pub scribble_to_erase_enabled: bool,
    pub pencil_double_tap_action: String,
    pub pencil_squeeze_action: String,
}

impl Default for EraserPreferences {
    fn default() -> Self {
        Self {
            schema_version: UI_PREFS_SCHEMA_VERSION,
            mode: "stroke".to_owned(),
            radius_pt: 18.0,
            auto_deselect_after_use: false,
            erase_highlighter_only: false,
            erase_masking_tapes: false,
            hold_to_erase_enabled: true,
            hold_to_erase_sensitivity: 50,
            scribble_to_erase_enabled: true,
            pencil_double_tap_action: "switchEraser".to_owned(),
            pencil_squeeze_action: "arcMenu".to_owned(),
        }
    }
}

/// Lasso selection geometry and 5-category object filter mask (`CONTRACTS.md` §8.3).
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LassoFilterMask {
    pub selection_geometry: u8,
    pub include_handwriting: bool,
    pub include_highlighter: bool,
    pub include_images: bool,
    pub include_text_boxes: bool,
    pub include_masking_tapes: bool,
}

impl Default for LassoFilterMask {
    fn default() -> Self {
        Self {
            selection_geometry: 0,
            include_handwriting: true,
            include_highlighter: true,
            include_images: true,
            include_text_boxes: true,
            include_masking_tapes: false,
        }
    }
}

/// Named color palette (`<= 50` swatches, JSON import/exportable; `CONTRACTS.md` §8.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamedColorPalette {
    pub palette_id: String,
    pub name: String,
    pub is_builtin: bool,
    pub swatches_rgba_packed: Vec<u32>,
}

/// Per-tool isolated active color palette mapping and palette library (`CONTRACTS.md` §8.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolPaletteLibrary {
    pub schema_version: u16,
    pub active_palette_by_tool: BTreeMap<String, String>,
    pub recent_colors_rgba_packed: Vec<u32>,
    pub palettes: Vec<NamedColorPalette>,
}

impl Default for ToolPaletteLibrary {
    fn default() -> Self {
        let classic_ink = NamedColorPalette {
            palette_id: "builtin-classic-ink".to_owned(),
            name: "Klasik Mürekkep".to_owned(),
            is_builtin: true,
            swatches_rgba_packed: vec![
                pack_premul_rgba8(18, 22, 31, 255),
                pack_premul_rgba8(29, 78, 216, 255),
                pack_premul_rgba8(220, 38, 38, 255),
                pack_premul_rgba8(22, 163, 74, 255),
                pack_premul_rgba8(124, 58, 237, 255),
                pack_premul_rgba8(234, 88, 12, 255),
            ],
        };
        let pastel_highlighter = NamedColorPalette {
            palette_id: "builtin-pastel-highlighter".to_owned(),
            name: "Pastel Fosforlu".to_owned(),
            is_builtin: true,
            swatches_rgba_packed: vec![
                pack_premul_rgba8(254, 240, 138, 128),
                pack_premul_rgba8(187, 247, 208, 128),
                pack_premul_rgba8(191, 219, 254, 128),
                pack_premul_rgba8(251, 207, 232, 128),
                pack_premul_rgba8(221, 214, 254, 128),
                pack_premul_rgba8(254, 215, 170, 128),
            ],
        };
        let study_tape = NamedColorPalette {
            palette_id: "builtin-study-tape".to_owned(),
            name: "Çalışma Bandı".to_owned(),
            is_builtin: true,
            swatches_rgba_packed: vec![
                pack_premul_rgba8(59, 130, 246, 255),
                pack_premul_rgba8(16, 185, 129, 255),
                pack_premul_rgba8(245, 158, 11, 255),
                pack_premul_rgba8(236, 72, 153, 255),
            ],
        };
        let laser_pointer = NamedColorPalette {
            palette_id: "builtin-laser-glow".to_owned(),
            name: "Lazer İşaretçi".to_owned(),
            is_builtin: true,
            swatches_rgba_packed: vec![
                pack_premul_rgba8(239, 68, 68, 255),
                pack_premul_rgba8(59, 130, 246, 255),
                pack_premul_rgba8(34, 197, 94, 255),
            ],
        };

        let mut active_palette_by_tool = BTreeMap::new();
        active_palette_by_tool.insert("fountain".to_owned(), classic_ink.palette_id.clone());
        active_palette_by_tool.insert("ballpoint".to_owned(), classic_ink.palette_id.clone());
        active_palette_by_tool.insert("pencil".to_owned(), classic_ink.palette_id.clone());
        active_palette_by_tool.insert("technical".to_owned(), classic_ink.palette_id.clone());
        active_palette_by_tool.insert("calligraphy".to_owned(), classic_ink.palette_id.clone());
        active_palette_by_tool.insert("watercolor".to_owned(), classic_ink.palette_id.clone());
        active_palette_by_tool.insert("dashed".to_owned(), classic_ink.palette_id.clone());
        active_palette_by_tool.insert(
            "highlighter".to_owned(),
            pastel_highlighter.palette_id.clone(),
        );
        active_palette_by_tool.insert("maskingTape".to_owned(), study_tape.palette_id.clone());
        active_palette_by_tool.insert("laser".to_owned(), laser_pointer.palette_id.clone());

        Self {
            schema_version: UI_PREFS_SCHEMA_VERSION,
            active_palette_by_tool,
            recent_colors_rgba_packed: vec![
                pack_premul_rgba8(18, 22, 31, 255),
                pack_premul_rgba8(29, 78, 216, 255),
            ],
            palettes: vec![classic_ink, pastel_highlighter, study_tape, laser_pointer],
        }
    }
}

/// Unified Appearance & Eye-Care configuration (`CONTRACTS.md` §8.5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppearanceEyeCareConfig {
    pub schema_version: u16,
    pub color_scheme: String,
    pub accent_theme_id: String,
    pub alternate_app_icon_name: Option<String>,
    pub smart_dark_paper_enabled: bool,
    pub paper_warmth: f32,
    pub export_with_original_light_paper: bool,
    pub all_masking_tapes_hidden: bool,
}

impl Default for AppearanceEyeCareConfig {
    fn default() -> Self {
        Self {
            schema_version: UI_PREFS_SCHEMA_VERSION,
            color_scheme: "system".to_owned(),
            accent_theme_id: "inkBlue".to_owned(),
            alternate_app_icon_name: None,
            smart_dark_paper_enabled: false,
            paper_warmth: 0.0,
            export_with_original_light_paper: true,
            all_masking_tapes_hidden: false,
        }
    }
}

fn validate_range_f32(label: &str, value: f32, min: f32, max: f32) -> Result<(), StorageError> {
    if !value.is_finite() || value < min || value > max {
        return Err(StorageError::InvalidArgument(format!(
            "{label} ({value}) must be finite within [{min}, {max}]"
        )));
    }
    Ok(())
}

/// Validates [`ToolbarLayoutConfig`] against `CONTRACTS.md` §8.1 constraints.
pub fn validate_toolbar_layout(cfg: &ToolbarLayoutConfig) -> Result<(), StorageError> {
    if cfg.schema_version == 0 {
        return Err(StorageError::InvalidArgument(
            "toolbar_layout schema_version must be >= 1".to_owned(),
        ));
    }
    if !VALID_TOOLBAR_STYLES.contains(&cfg.style.as_str()) {
        return Err(StorageError::InvalidArgument(format!(
            "invalid toolbar style '{}'",
            cfg.style
        )));
    }
    if !VALID_DOCK_EDGES.contains(&cfg.pen_case_dock_edge.as_str()) {
        return Err(StorageError::InvalidArgument(format!(
            "invalid pen_case_dock_edge '{}'",
            cfg.pen_case_dock_edge
        )));
    }
    if !VALID_SIDEBAR_EDGES.contains(&cfg.sidebar_edge.as_str()) {
        return Err(StorageError::InvalidArgument(format!(
            "invalid sidebar_edge '{}'",
            cfg.sidebar_edge
        )));
    }
    if !VALID_SIDEBAR_PRESENTATIONS.contains(&cfg.sidebar_presentation.as_str()) {
        return Err(StorageError::InvalidArgument(format!(
            "invalid sidebar_presentation '{}'",
            cfg.sidebar_presentation
        )));
    }
    validate_range_f32("sidebar_width_pt", cfg.sidebar_width_pt, 240.0, 440.0)?;
    Ok(())
}

fn validate_pen_slot(slot: &PenSlotConfig) -> Result<(), StorageError> {
    if slot.slot_id.trim().is_empty() {
        return Err(StorageError::InvalidArgument(
            "pen_case slot_id must not be empty".to_owned(),
        ));
    }
    if !ALL_TOOL_KINDS.contains(&slot.tool_kind.as_str()) {
        return Err(StorageError::InvalidArgument(format!(
            "invalid pen_case tool_kind '{}'",
            slot.tool_kind
        )));
    }
    validate_range_f32("base_width_pt", slot.base_width_pt, 0.1, 64.0)?;
    for preset in slot.quick_thickness_presets_pt {
        validate_range_f32("quick_thickness_presets_pt", preset, 0.1, 64.0)?;
    }
    validate_range_f32("opacity", slot.opacity, 0.0, 1.0)?;
    validate_range_f32("pressure_sensitivity", slot.pressure_sensitivity, 0.0, 1.0)?;
    if !(-100..=100).contains(&slot.tip_sharpness) {
        return Err(StorageError::InvalidArgument(format!(
            "tip_sharpness ({}) must be in -100..=100",
            slot.tip_sharpness
        )));
    }
    validate_range_f32("streamline", slot.streamline, 0.0, 1.0)?;
    validate_range_f32("nib_angle_deg", slot.nib_angle_deg, 0.0, 180.0)?;
    if slot.highlighter_blend_mode > 3 {
        return Err(StorageError::InvalidArgument(format!(
            "highlighter_blend_mode ({}) must be in 0..=3",
            slot.highlighter_blend_mode
        )));
    }
    if slot.line_pattern > 5 {
        return Err(StorageError::InvalidArgument(format!(
            "line_pattern ({}) must be in 0..=5",
            slot.line_pattern
        )));
    }
    validate_range_f32("pattern_spacing", slot.pattern_spacing, 0.0, 1.0)?;
    validate_range_f32("pattern_amplitude", slot.pattern_amplitude, 0.0, 1.0)?;
    if slot.tape_mode > 2 {
        return Err(StorageError::InvalidArgument(format!(
            "tape_mode ({}) must be in 0..=2",
            slot.tape_mode
        )));
    }
    validate_range_f32(
        "laser_fade_duration_sec",
        slot.laser_fade_duration_sec,
        0.5,
        5.0,
    )?;
    Ok(())
}

/// Validates [`CustomPenCaseConfig`] against `CONTRACTS.md` §8.2 (including min-1-writing-pen guard).
pub fn validate_pen_case(cfg: &CustomPenCaseConfig) -> Result<(), StorageError> {
    if cfg.schema_version == 0 {
        return Err(StorageError::InvalidArgument(
            "pen_case schema_version must be >= 1".to_owned(),
        ));
    }
    if cfg.max_slots == 0 || usize::from(cfg.max_slots) > MAX_PEN_SLOTS {
        return Err(StorageError::InvalidArgument(format!(
            "pen_case max_slots ({}) must be in 1..={MAX_PEN_SLOTS}",
            cfg.max_slots
        )));
    }
    if cfg.global_stability > 10 {
        return Err(StorageError::InvalidArgument(format!(
            "pen_case global_stability ({}) must be in 0..=10",
            cfg.global_stability
        )));
    }
    if cfg.slots.len() > MAX_PEN_SLOTS || cfg.slots.len() > usize::from(cfg.max_slots) {
        return Err(StorageError::InvalidArgument(format!(
            "pen_case slot count ({}) exceeds limit ({})",
            cfg.slots.len(),
            cfg.max_slots.min(16)
        )));
    }

    let mut seen_ids = HashSet::with_capacity(cfg.slots.len());
    let mut writing_pen_count = 0_usize;

    for slot in &cfg.slots {
        validate_pen_slot(slot)?;
        if !seen_ids.insert(slot.slot_id.as_str()) {
            return Err(StorageError::InvalidArgument(format!(
                "duplicate pen_case slot_id '{}'",
                slot.slot_id
            )));
        }
        if WRITING_TOOL_KINDS.contains(&slot.tool_kind.as_str()) {
            writing_pen_count += 1;
        }
    }

    if writing_pen_count == 0 {
        return Err(StorageError::InvalidArgument(
            "pen_case must retain at least 1 writing pen slot".to_owned(),
        ));
    }
    if !seen_ids.contains(cfg.active_slot_id.as_str()) {
        return Err(StorageError::InvalidArgument(format!(
            "active_slot_id '{}' does not match any slot",
            cfg.active_slot_id
        )));
    }
    if let Some(ref prev_id) = cfg.previous_writing_slot_id {
        if !seen_ids.contains(prev_id.as_str()) {
            return Err(StorageError::InvalidArgument(format!(
                "previous_writing_slot_id '{prev_id}' does not match any slot"
            )));
        }
    }

    Ok(())
}

/// Validates [`EraserPreferences`] against `CONTRACTS.md` §8.3.
pub fn validate_eraser_prefs(cfg: &EraserPreferences) -> Result<(), StorageError> {
    if cfg.schema_version == 0 {
        return Err(StorageError::InvalidArgument(
            "eraser_prefs schema_version must be >= 1".to_owned(),
        ));
    }
    if !VALID_ERASER_MODES.contains(&cfg.mode.as_str()) {
        return Err(StorageError::InvalidArgument(format!(
            "invalid eraser mode '{}'",
            cfg.mode
        )));
    }
    validate_range_f32("radius_pt", cfg.radius_pt, 4.0, 120.0)?;
    if cfg.hold_to_erase_sensitivity > 100 {
        return Err(StorageError::InvalidArgument(format!(
            "hold_to_erase_sensitivity ({}) must be in 0..=100",
            cfg.hold_to_erase_sensitivity
        )));
    }
    if !VALID_DOUBLE_TAP_ACTIONS.contains(&cfg.pencil_double_tap_action.as_str()) {
        return Err(StorageError::InvalidArgument(format!(
            "invalid pencil_double_tap_action '{}'",
            cfg.pencil_double_tap_action
        )));
    }
    if !VALID_SQUEEZE_ACTIONS.contains(&cfg.pencil_squeeze_action.as_str()) {
        return Err(StorageError::InvalidArgument(format!(
            "invalid pencil_squeeze_action '{}'",
            cfg.pencil_squeeze_action
        )));
    }
    Ok(())
}

/// Validates [`LassoFilterMask`] against `CONTRACTS.md` §8.3.
pub fn validate_lasso_filter(mask: &LassoFilterMask) -> Result<(), StorageError> {
    if mask.selection_geometry > 1 {
        return Err(StorageError::InvalidArgument(format!(
            "invalid lasso selection_geometry {}; expected 0 or 1",
            mask.selection_geometry
        )));
    }
    Ok(())
}

/// Validates a single [`NamedColorPalette`] (`CONTRACTS.md` §8.4).
pub fn validate_named_palette(palette: &NamedColorPalette) -> Result<(), StorageError> {
    if palette.palette_id.trim().is_empty() {
        return Err(StorageError::InvalidArgument(
            "palette_id must not be empty".to_owned(),
        ));
    }
    if palette.name.trim().is_empty() {
        return Err(StorageError::InvalidArgument(
            "palette name must not be empty".to_owned(),
        ));
    }
    if palette.swatches_rgba_packed.len() > MAX_PALETTE_SWATCHES {
        return Err(StorageError::InvalidArgument(format!(
            "palette '{}' has {} swatches, exceeding max {MAX_PALETTE_SWATCHES}",
            palette.palette_id,
            palette.swatches_rgba_packed.len()
        )));
    }
    Ok(())
}

/// Validates [`ToolPaletteLibrary`] against `CONTRACTS.md` §8.4.
pub fn validate_palette_library(lib: &ToolPaletteLibrary) -> Result<(), StorageError> {
    if lib.schema_version == 0 {
        return Err(StorageError::InvalidArgument(
            "palette_library schema_version must be >= 1".to_owned(),
        ));
    }
    if lib.recent_colors_rgba_packed.len() > MAX_RECENT_COLORS {
        return Err(StorageError::InvalidArgument(format!(
            "recent_colors_rgba_packed length ({}) exceeds max {MAX_RECENT_COLORS}",
            lib.recent_colors_rgba_packed.len()
        )));
    }

    let mut palette_ids = HashSet::with_capacity(lib.palettes.len());
    for palette in &lib.palettes {
        validate_named_palette(palette)?;
        if !palette_ids.insert(palette.palette_id.as_str()) {
            return Err(StorageError::InvalidArgument(format!(
                "duplicate palette_id '{}'",
                palette.palette_id
            )));
        }
    }

    for (tool_kind, palette_id) in &lib.active_palette_by_tool {
        if !ALL_TOOL_KINDS.contains(&tool_kind.as_str()) {
            return Err(StorageError::InvalidArgument(format!(
                "invalid tool_kind '{tool_kind}' in active_palette_by_tool"
            )));
        }
        if !palette_ids.contains(palette_id.as_str()) {
            return Err(StorageError::InvalidArgument(format!(
                "active_palette_by_tool['{tool_kind}'] references unknown palette_id '{palette_id}'"
            )));
        }
    }

    Ok(())
}

/// Validates [`AppearanceEyeCareConfig`] against `CONTRACTS.md` §8.5.
pub fn validate_appearance_eye_care(cfg: &AppearanceEyeCareConfig) -> Result<(), StorageError> {
    if cfg.schema_version == 0 {
        return Err(StorageError::InvalidArgument(
            "appearance_eye_care schema_version must be >= 1".to_owned(),
        ));
    }
    if !VALID_COLOR_SCHEMES.contains(&cfg.color_scheme.as_str()) {
        return Err(StorageError::InvalidArgument(format!(
            "invalid color_scheme '{}'",
            cfg.color_scheme
        )));
    }
    if !VALID_ACCENT_THEMES.contains(&cfg.accent_theme_id.as_str()) {
        return Err(StorageError::InvalidArgument(format!(
            "invalid accent_theme_id '{}'",
            cfg.accent_theme_id
        )));
    }
    validate_range_f32("paper_warmth", cfg.paper_warmth, 0.0, 1.0)?;
    Ok(())
}

fn validate_payload_for_key(key: &str, payload_json: &str) -> Result<(), StorageError> {
    match key {
        PREF_KEY_TOOLBAR_LAYOUT => {
            let parsed: ToolbarLayoutConfig = serde_json::from_str(payload_json).map_err(|e| {
                StorageError::InvalidArgument(format!("invalid toolbar_layout JSON: {e}"))
            })?;
            validate_toolbar_layout(&parsed)
        }
        PREF_KEY_PEN_CASE => {
            let parsed: CustomPenCaseConfig = serde_json::from_str(payload_json).map_err(|e| {
                StorageError::InvalidArgument(format!("invalid pen_case JSON: {e}"))
            })?;
            validate_pen_case(&parsed)
        }
        PREF_KEY_ERASER_PREFS => {
            let parsed: EraserPreferences = serde_json::from_str(payload_json).map_err(|e| {
                StorageError::InvalidArgument(format!("invalid eraser_prefs JSON: {e}"))
            })?;
            validate_eraser_prefs(&parsed)
        }
        PREF_KEY_PALETTE_LIBRARY => {
            let parsed: ToolPaletteLibrary = serde_json::from_str(payload_json).map_err(|e| {
                StorageError::InvalidArgument(format!("invalid palette_library JSON: {e}"))
            })?;
            validate_palette_library(&parsed)
        }
        PREF_KEY_APPEARANCE_EYE_CARE => {
            let parsed: AppearanceEyeCareConfig =
                serde_json::from_str(payload_json).map_err(|e| {
                    StorageError::InvalidArgument(format!("invalid appearance_eye_care JSON: {e}"))
                })?;
            validate_appearance_eye_care(&parsed)
        }
        PREF_KEY_LASSO_FILTER => {
            let parsed: LassoFilterMask = serde_json::from_str(payload_json).map_err(|e| {
                StorageError::InvalidArgument(format!("invalid lasso_filter JSON: {e}"))
            })?;
            validate_lasso_filter(&parsed)
        }
        _ => Err(StorageError::InvalidArgument(format!(
            "unknown ui_preferences key '{key}'"
        ))),
    }
}

fn default_entries() -> Result<[(&'static str, String); 6], StorageError> {
    Ok([
        (
            PREF_KEY_TOOLBAR_LAYOUT,
            serde_json::to_string(&ToolbarLayoutConfig::default())?,
        ),
        (
            PREF_KEY_PEN_CASE,
            serde_json::to_string(&CustomPenCaseConfig::default())?,
        ),
        (
            PREF_KEY_ERASER_PREFS,
            serde_json::to_string(&EraserPreferences::default())?,
        ),
        (
            PREF_KEY_PALETTE_LIBRARY,
            serde_json::to_string(&ToolPaletteLibrary::default())?,
        ),
        (
            PREF_KEY_APPEARANCE_EYE_CARE,
            serde_json::to_string(&AppearanceEyeCareConfig::default())?,
        ),
        (
            PREF_KEY_LASSO_FILTER,
            serde_json::to_string(&LassoFilterMask::default())?,
        ),
    ])
}

/// Idempotently seeds all 6 canonical UI preference rows using `INSERT OR IGNORE`.
pub fn seed_default_ui_preferences(conn: &mut Connection) -> Result<(), StorageError> {
    let entries = default_entries()?;
    let now_ms = MetaDatabase::now_unix_ms();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    {
        let mut stmt = tx.prepare(
            "INSERT OR IGNORE INTO ui_preferences (
                 pref_key, schema_version, payload_json, updated_unix_ms
             ) VALUES (?1, ?2, ?3, ?4)",
        )?;
        for (key, payload_json) in &entries {
            stmt.execute(params![
                key,
                i64::from(UI_PREFS_SCHEMA_VERSION),
                payload_json,
                now_ms
            ])?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Reads the raw JSON payload for a canonical `ui_preferences` key.
pub fn get_ui_preference_json(
    conn: &Connection,
    key: &str,
) -> Result<Option<String>, StorageError> {
    let payload: Option<String> = conn
        .query_row(
            "SELECT payload_json FROM ui_preferences WHERE pref_key = ?1",
            params![key],
            |row| row.get(0),
        )
        .optional()?;
    Ok(payload)
}

/// Validates and atomically upserts a canonical `ui_preferences` payload.
pub fn set_ui_preference_json(
    conn: &Connection,
    key: &str,
    schema_version: u16,
    payload_json: &str,
) -> Result<(), StorageError> {
    if schema_version == 0 {
        return Err(StorageError::InvalidArgument(
            "schema_version must be >= 1".to_owned(),
        ));
    }
    validate_payload_for_key(key, payload_json)?;

    let now_ms = MetaDatabase::now_unix_ms();
    conn.execute(
        "INSERT INTO ui_preferences (pref_key, schema_version, payload_json, updated_unix_ms)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(pref_key) DO UPDATE SET
             schema_version = excluded.schema_version,
             payload_json = excluded.payload_json,
             updated_unix_ms = excluded.updated_unix_ms",
        params![key, i64::from(schema_version), payload_json, now_ms],
    )?;
    Ok(())
}

/// Resets all 6 canonical UI preference records back to factory defaults inside one transaction.
pub fn reset_ui_preferences(conn: &mut Connection) -> Result<(), StorageError> {
    let entries = default_entries()?;
    let now_ms = MetaDatabase::now_unix_ms();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute("DELETE FROM ui_preferences", [])?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO ui_preferences (
                 pref_key, schema_version, payload_json, updated_unix_ms
             ) VALUES (?1, ?2, ?3, ?4)",
        )?;
        for (key, payload_json) in &entries {
            stmt.execute(params![
                key,
                i64::from(UI_PREFS_SCHEMA_VERSION),
                payload_json,
                now_ms
            ])?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Reads the persisted [`CustomPenCaseConfig`], returning factory defaults if unseeded.
pub fn get_pen_case(conn: &Connection) -> Result<CustomPenCaseConfig, StorageError> {
    match get_ui_preference_json(conn, PREF_KEY_PEN_CASE)? {
        Some(json) => Ok(serde_json::from_str(&json)?),
        None => Ok(CustomPenCaseConfig::default()),
    }
}

/// Validates and persists a [`CustomPenCaseConfig`].
pub fn save_pen_case(conn: &Connection, config: &CustomPenCaseConfig) -> Result<(), StorageError> {
    validate_pen_case(config)?;
    let json = serde_json::to_string(config)?;
    set_ui_preference_json(conn, PREF_KEY_PEN_CASE, config.schema_version, &json)
}

/// Reads the persisted [`ToolbarLayoutConfig`], returning factory defaults if unseeded.
pub fn get_toolbar_layout(conn: &Connection) -> Result<ToolbarLayoutConfig, StorageError> {
    match get_ui_preference_json(conn, PREF_KEY_TOOLBAR_LAYOUT)? {
        Some(json) => Ok(serde_json::from_str(&json)?),
        None => Ok(ToolbarLayoutConfig::default()),
    }
}

/// Validates and persists a [`ToolbarLayoutConfig`].
pub fn save_toolbar_layout(
    conn: &Connection,
    config: &ToolbarLayoutConfig,
) -> Result<(), StorageError> {
    validate_toolbar_layout(config)?;
    let json = serde_json::to_string(config)?;
    set_ui_preference_json(conn, PREF_KEY_TOOLBAR_LAYOUT, config.schema_version, &json)
}

/// Reads the persisted [`EraserPreferences`], returning factory defaults if unseeded.
pub fn get_eraser_prefs(conn: &Connection) -> Result<EraserPreferences, StorageError> {
    match get_ui_preference_json(conn, PREF_KEY_ERASER_PREFS)? {
        Some(json) => Ok(serde_json::from_str(&json)?),
        None => Ok(EraserPreferences::default()),
    }
}

/// Validates and persists [`EraserPreferences`].
pub fn save_eraser_prefs(
    conn: &Connection,
    config: &EraserPreferences,
) -> Result<(), StorageError> {
    validate_eraser_prefs(config)?;
    let json = serde_json::to_string(config)?;
    set_ui_preference_json(conn, PREF_KEY_ERASER_PREFS, config.schema_version, &json)
}

/// Reads the persisted [`LassoFilterMask`], returning factory defaults if unseeded.
pub fn get_lasso_filter(conn: &Connection) -> Result<LassoFilterMask, StorageError> {
    match get_ui_preference_json(conn, PREF_KEY_LASSO_FILTER)? {
        Some(json) => Ok(serde_json::from_str(&json)?),
        None => Ok(LassoFilterMask::default()),
    }
}

/// Validates and persists [`LassoFilterMask`].
pub fn save_lasso_filter(conn: &Connection, mask: &LassoFilterMask) -> Result<(), StorageError> {
    validate_lasso_filter(mask)?;
    let json = serde_json::to_string(mask)?;
    set_ui_preference_json(conn, PREF_KEY_LASSO_FILTER, UI_PREFS_SCHEMA_VERSION, &json)
}

/// Reads the persisted [`ToolPaletteLibrary`], returning factory defaults if unseeded.
pub fn get_palette_library(conn: &Connection) -> Result<ToolPaletteLibrary, StorageError> {
    match get_ui_preference_json(conn, PREF_KEY_PALETTE_LIBRARY)? {
        Some(json) => Ok(serde_json::from_str(&json)?),
        None => Ok(ToolPaletteLibrary::default()),
    }
}

/// Validates and persists [`ToolPaletteLibrary`].
pub fn save_palette_library(
    conn: &Connection,
    library: &ToolPaletteLibrary,
) -> Result<(), StorageError> {
    validate_palette_library(library)?;
    let json = serde_json::to_string(library)?;
    set_ui_preference_json(
        conn,
        PREF_KEY_PALETTE_LIBRARY,
        library.schema_version,
        &json,
    )
}

/// Reads the persisted [`AppearanceEyeCareConfig`], returning factory defaults if unseeded.
pub fn get_appearance_eye_care(conn: &Connection) -> Result<AppearanceEyeCareConfig, StorageError> {
    match get_ui_preference_json(conn, PREF_KEY_APPEARANCE_EYE_CARE)? {
        Some(json) => Ok(serde_json::from_str(&json)?),
        None => Ok(AppearanceEyeCareConfig::default()),
    }
}

/// Validates and persists [`AppearanceEyeCareConfig`].
pub fn save_appearance_eye_care(
    conn: &Connection,
    config: &AppearanceEyeCareConfig,
) -> Result<(), StorageError> {
    validate_appearance_eye_care(config)?;
    let json = serde_json::to_string(config)?;
    set_ui_preference_json(
        conn,
        PREF_KEY_APPEARANCE_EYE_CARE,
        config.schema_version,
        &json,
    )
}

/// Assigns `palette_id` as the active color palette for `tool_kind` without mutating any other tool.
pub fn set_active_palette_for_tool(
    conn: &Connection,
    tool_kind: &str,
    palette_id: &str,
) -> Result<ToolPaletteLibrary, StorageError> {
    if !ALL_TOOL_KINDS.contains(&tool_kind) {
        return Err(StorageError::InvalidArgument(format!(
            "invalid tool_kind '{tool_kind}'"
        )));
    }
    let mut library = get_palette_library(conn)?;
    if !library
        .palettes
        .iter()
        .any(|palette| palette.palette_id == palette_id)
    {
        return Err(StorageError::NotFound {
            entity: "palette",
            id: palette_id.to_owned(),
        });
    }
    library
        .active_palette_by_tool
        .insert(tool_kind.to_owned(), palette_id.to_owned());
    save_palette_library(conn, &library)?;
    Ok(library)
}

/// Exports a single [`NamedColorPalette`] from the persisted palette library as canonical JSON.
pub fn export_palette_json(conn: &Connection, palette_id: &str) -> Result<String, StorageError> {
    let library = get_palette_library(conn)?;
    let palette = library
        .palettes
        .iter()
        .find(|p| p.palette_id == palette_id)
        .ok_or_else(|| StorageError::NotFound {
            entity: "palette",
            id: palette_id.to_owned(),
        })?;
    Ok(serde_json::to_string(palette)?)
}

/// Validates and imports a [`NamedColorPalette`] JSON payload into the persisted palette library.
///
/// Updates an existing palette if `palette_id` already exists or appends it otherwise, returning
/// the imported `palette_id`.
pub fn import_palette_json(conn: &Connection, raw_json: &str) -> Result<String, StorageError> {
    let imported: NamedColorPalette = serde_json::from_str(raw_json).map_err(|e| {
        StorageError::InvalidArgument(format!("invalid NamedColorPalette JSON: {e}"))
    })?;
    validate_named_palette(&imported)?;

    let mut library = get_palette_library(conn)?;
    let imported_id = imported.palette_id.clone();

    if let Some(existing) = library
        .palettes
        .iter_mut()
        .find(|p| p.palette_id == imported_id)
    {
        *existing = imported;
    } else {
        library.palettes.push(imported);
    }

    save_palette_library(conn, &library)?;
    Ok(imported_id)
}
