//! Per-engine live inspector. Brush-controlled width fields also feed the C brush
//! configuration that the pipeline applies when it begins a stroke.

use std::{fmt::Debug, ops::RangeInclusive};

use egui::{ComboBox, Slider, Ui};
use ink_brushes::{
    descriptor::{MAX_BRUSH_WIDTH_PT, MIN_BRUSH_WIDTH_PT},
    BrushDescriptor, BrushFeelPreset, BrushKind, HighlighterBlendMode, StampRotationMode,
    TapeDrawMode, UnderlinePattern, MAX_STAMP_SPACING_RATIO, MIN_STAMP_SPACING_RATIO,
    MIN_TAPE_WIDTH_PT,
};
use ink_contracts::{pack_premul_rgba8, unpack_premul_rgba8};
use ink_math::{
    CapStyle, CentreLineCurve, CleanOptions, FoldRule, InkPipelineOptions, NibRule, OneEuroParams,
    OutlineOptions, PositionSmoothing, ScalarSmoothing, SimplifyOptions, WidthOptions, WidthSource,
    ZoomRule,
};

const BRUSHES: [BrushKind; 13] = [
    BrushKind::Fountain,
    BrushKind::Flow,
    BrushKind::Ballpoint,
    BrushKind::ItalicCalligraphy,
    BrushKind::GraphitePencil,
    BrushKind::Highlighter,
    BrushKind::Watercolor,
    BrushKind::SoftBrush,
    BrushKind::TechnicalUnderline,
    BrushKind::DashedPen,
    BrushKind::DottedPen,
    BrushKind::LaserPointer,
    BrushKind::MaskingTape,
];
const FEELS: [BrushFeelPreset; 5] = [
    BrushFeelPreset::CalligraphyClassic,
    BrushFeelPreset::CalligraphyExpressive,
    BrushFeelPreset::SoftRounded,
    BrushFeelPreset::CreamyFlow,
    BrushFeelPreset::FineNib,
];

#[derive(Debug, Clone, PartialEq)]
pub struct Inspector {
    pub options: InkPipelineOptions,
    pub brush: BrushDescriptor,
}

impl Default for Inspector {
    fn default() -> Self {
        let brush = BrushDescriptor::preset(BrushKind::Fountain);
        let options = InkPipelineOptions {
            width: brush.to_width_options(),
            ..InkPipelineOptions::default()
        };
        Self { options, brush }
    }
}

impl Inspector {
    #[must_use]
    pub fn engine_b() -> Self {
        let mut inspector = Self::default();
        inspector.options.clean.position_mode = PositionSmoothing::Off;
        inspector.options.clean.pressure_mode = ScalarSmoothing::Off;
        inspector.options.clean.speed_mode = ScalarSmoothing::Off;
        inspector
    }

    pub fn select_brush(&mut self, kind: BrushKind) {
        self.brush = BrushDescriptor::preset(kind);
        self.sync_width();
    }

    // Keep independent pressure, speed, reconciliation and cone tuning across brush changes.
    fn sync_width(&mut self) {
        let width = self.brush.to_width_options();
        self.options.width = WidthOptions {
            base_pen_width_pt: width.base_pen_width_pt,
            source: width.source,
            min_width_ratio: width.min_width_ratio,
            max_width_ratio: width.max_width_ratio,
            nib_rule: width.nib_rule,
            nib_angle_deg: width.nib_angle_deg,
            nib_thin_ratio: width.nib_thin_ratio,
            use_roll_angle: width.use_roll_angle,
            grow_in_length_mult: width.grow_in_length_mult,
            ..self.options.width
        };
    }

    fn sync_feel(&mut self) {
        let clean = self.brush.to_clean_options();
        self.options.clean = CleanOptions {
            position_mode: clean.position_mode,
            position_one_euro: clean.position_one_euro,
            position_fit_half_window_s: clean.position_fit_half_window_s,
            position_window_half_window_s: clean.position_window_half_window_s,
            ..self.options.clean
        };
    }

    /// Returns true only when the active engine needs rebuilding.
    pub fn ui(&mut self, ui: &mut Ui) -> bool {
        let before = self.clone();
        brush_selector(ui, self);
        self.brush_controls(ui);
        ui.collapsing("Clean", |ui| clean_controls(ui, &mut self.options.clean));
        ui.collapsing("Width", |ui| {
            width_controls(ui, &mut self.brush, &mut self.options.width);
        });
        ui.collapsing("Simplify", |ui| {
            simplify_controls(ui, &mut self.options.simplify);
        });
        ui.collapsing("Centerline", |ui| {
            let c = &mut self.options.centerline;
            choice(
                ui,
                "Curve",
                &mut c.curve,
                &[
                    CentreLineCurve::CatmullRom,
                    CentreLineCurve::Cubic,
                    CentreLineCurve::Lines,
                ],
            );
            match c.curve {
                CentreLineCurve::CatmullRom => {
                    slider(ui, "Alpha", &mut c.catmull_rom_alpha, 0.0..=1.0);
                }
                CentreLineCurve::Cubic => slider(ui, "Reach", &mut c.cubic_reach, 0.01..=1.0),
                CentreLineCurve::Lines => {}
            }
            slider(ui, "Segment pt", &mut c.max_segment_pt, 0.25..=8.0);
            slider(ui, "Flatness pt", &mut c.flatness_tol_pt, 0.01..=1.0);
        });
        ui.collapsing("Outline", |ui| {
            outline_controls(ui, &mut self.options.outline);
        });
        if self.brush != before.brush {
            self.sync_width();
        }
        *self != before
    }

    fn brush_controls(&mut self, ui: &mut Ui) {
        let b = &mut self.brush;
        ui.horizontal(|ui| {
            let [r, g, blue, a] = unpack_premul_rgba8(b.color_rgba8);
            let mut color = egui::Color32::from_rgba_premultiplied(r, g, blue, a);
            if ui.color_edit_button_srgba(&mut color).changed() {
                let [r, g, blue, a] = color.to_array();
                b.color_rgba8 = pack_premul_rgba8(r, g, blue, a);
            }
            let min = if b.kind == BrushKind::MaskingTape {
                MIN_TAPE_WIDTH_PT
            } else {
                MIN_BRUSH_WIDTH_PT
            };
            slider(
                ui,
                "Size pt",
                &mut b.base_width_pt,
                min..=MAX_BRUSH_WIDTH_PT,
            );
        });
        slider(ui, "Opacity", &mut b.opacity, 0.0..=1.0);
        family_controls(ui, b);
        let mut apply_feel = false;
        ui.collapsing("Writing feel", |ui| {
            ui.menu_button("Apply preset", |ui| {
                for feel in FEELS {
                    if ui.button(format!("{feel:?}")).clicked() {
                        b.apply_feel_preset(feel);
                        apply_feel = true;
                        ui.close_menu();
                    }
                }
            });
            ui.small("Presets, stability and streamline enable One Euro.");
            apply_feel |= ui
                .add(Slider::new(&mut b.stability_level, 0..=100).text("Stability"))
                .changed();
            apply_feel |= ui
                .add(Slider::new(&mut b.streamline, 0.0..=1.0).text("Streamline"))
                .changed();
            let mut sharpness = b.tip_sharpness;
            if ui
                .add(Slider::new(&mut sharpness, -100..=100).text("Sharpness"))
                .changed()
            {
                b.set_tip_sharpness(sharpness);
            }
            slider(ui, "Sensitivity", &mut b.pressure_sensitivity, 0.0..=1.0);
            slider(ui, "Entry pt", &mut b.begin_grow_length_pt, 0.0..=30.0);
            slider(ui, "Smoothness", &mut b.body_smoothness, 0.0..=1.0);
            ui.checkbox(&mut b.handwriting_prediction, "Prediction");
            ui.checkbox(&mut b.straight_line_snap, "Snap to straight line");
            ui.checkbox(&mut b.pressure_cone_85_75, "Pressure cone 85° / 75°");
            ui.checkbox(&mut b.auto_deselect_hint, "Auto-deselect hint");
        });
        if apply_feel {
            self.sync_feel();
        }
    }
}

pub fn brush_selector(ui: &mut Ui, inspector: &mut Inspector) -> bool {
    let mut kind = inspector.brush.kind;
    choice(ui, "Brush", &mut kind, &BRUSHES);
    if kind == inspector.brush.kind {
        return false;
    }
    inspector.select_brush(kind);
    true
}

fn choice<T: Copy + Debug + PartialEq>(ui: &mut Ui, label: &str, value: &mut T, choices: &[T]) {
    ComboBox::from_label(label)
        .selected_text(format!("{value:?}"))
        .show_ui(ui, |ui| {
            for &item in choices {
                ui.selectable_value(value, item, format!("{item:?}"));
            }
        });
}

fn slider<T: egui::emath::Numeric>(
    ui: &mut Ui,
    label: &str,
    value: &mut T,
    range: RangeInclusive<T>,
) {
    ui.add(Slider::new(value, range).text(label));
}

fn family_controls(ui: &mut Ui, b: &mut BrushDescriptor) {
    if b.kind == BrushKind::TechnicalUnderline {
        ui.checkbox(&mut b.horizontal_lock, "Horizontal lock");
    }
    if b.kind == BrushKind::Highlighter {
        choice(
            ui,
            "Blend",
            &mut b.highlighter_blend,
            &[
                HighlighterBlendMode::Automatic,
                HighlighterBlendMode::Normal,
                HighlighterBlendMode::Multiply,
                HighlighterBlendMode::Screen,
            ],
        );
    }
    match b.kind {
        BrushKind::LaserPointer => {
            ui.checkbox(&mut b.laser_has_tail, "Laser tail");
            slider(ui, "Duration ms", &mut b.laser_duration_ms, 500..=5000);
        }
        BrushKind::MaskingTape => {
            let mut mode = TapeDrawMode::from_c_tape_mode_bits(b.tape_mode);
            choice(
                ui,
                "Tape mode",
                &mut mode,
                &[
                    TapeDrawMode::Freehand,
                    TapeDrawMode::Line,
                    TapeDrawMode::Rect,
                ],
            );
            b.tape_mode = mode.to_c_tape_mode_bits();
        }
        BrushKind::TechnicalUnderline | BrushKind::Ballpoint | BrushKind::Highlighter => {
            choice(
                ui,
                "Pattern",
                &mut b.underline_pattern,
                &[
                    UnderlinePattern::Single,
                    UnderlinePattern::Dotted,
                    UnderlinePattern::Dashed,
                    UnderlinePattern::Wave,
                    UnderlinePattern::ZigZag,
                    UnderlinePattern::Double,
                ],
            );
        }
        BrushKind::GraphitePencil | BrushKind::SoftBrush | BrushKind::Watercolor => {
            ui.collapsing("Stamp", |ui| {
                slider(
                    ui,
                    "Spacing",
                    &mut b.stamp_spacing_ratio,
                    MIN_STAMP_SPACING_RATIO..=MAX_STAMP_SPACING_RATIO,
                );
                slider(ui, "Cell opacity", &mut b.cell_opacity, 0.0..=1.0);
                slider(ui, "Tilt", &mut b.altitude_sensitivity, 0.0..=1.0);
                ui.checkbox(&mut b.opacity_from_force, "Pressure opacity");
                let mut index = usize::from(b.rotation_mode.to_c_rotation_mode());
                if ComboBox::from_label("Rotation")
                    .show_index(ui, &mut index, 5, |i| {
                        ["Fixed", "Random", "Ahead", "Period", "Fluid"][i]
                    })
                    .changed()
                {
                    b.rotation_mode = StampRotationMode::from_c_rotation_mode(index as u8);
                }
                match &mut b.rotation_mode {
                    StampRotationMode::Fixed { angle_rad } => {
                        slider(ui, "Radians", angle_rad, 0.0..=std::f32::consts::TAU);
                    }
                    StampRotationMode::Period {
                        period_steps,
                        step_rad,
                    } => {
                        slider(ui, "Steps", period_steps, 1..=64);
                        slider(ui, "Radians", step_rad, 0.0..=std::f32::consts::TAU);
                    }
                    StampRotationMode::Fluid { angular_damping } => {
                        slider(ui, "Damping", angular_damping, 0.0..=1.0);
                    }
                    _ => {}
                }
            });
        }
        _ => {}
    }
    if b.underline_pattern != UnderlinePattern::Single {
        slider(ui, "Amplitude", &mut b.pattern_amplitude, 0.0..=1.0);
        slider(ui, "Spacing", &mut b.pattern_spacing, 0.0..=1.0);
    }
}

fn clean_controls(ui: &mut Ui, c: &mut CleanOptions) {
    choice(
        ui,
        "Position",
        &mut c.position_mode,
        &[
            PositionSmoothing::Fit,
            PositionSmoothing::Window,
            PositionSmoothing::OneEuro,
            PositionSmoothing::Off,
        ],
    );
    match c.position_mode {
        PositionSmoothing::Fit => half_window(ui, &mut c.position_fit_half_window_s),
        PositionSmoothing::Window => half_window(ui, &mut c.position_window_half_window_s),
        PositionSmoothing::OneEuro => one_euro(ui, &mut c.position_one_euro),
        PositionSmoothing::Off => {}
    }
    for (label, mode, window, params) in [
        (
            "Pressure",
            &mut c.pressure_mode,
            &mut c.pressure_window_half_window_s,
            &mut c.pressure_one_euro,
        ),
        (
            "Speed",
            &mut c.speed_mode,
            &mut c.speed_window_half_window_s,
            &mut c.speed_one_euro,
        ),
    ] {
        choice(
            ui,
            label,
            mode,
            &[
                ScalarSmoothing::Window,
                ScalarSmoothing::OneEuro,
                ScalarSmoothing::Off,
            ],
        );
        match mode {
            ScalarSmoothing::Window => half_window(ui, window),
            ScalarSmoothing::OneEuro => one_euro(ui, params),
            ScalarSmoothing::Off => {}
        }
    }
    slider(ui, "Merge pt", &mut c.merge_spacing_screen_pt, 0.0..=3.0);
    slider(ui, "Merge s", &mut c.merge_time_limit_s, 0.001..=0.25);
    ui.add(
        Slider::new(&mut c.min_dt_s, 1e-7..=0.004)
            .logarithmic(true)
            .text("Min dt s"),
    );
}

fn half_window(ui: &mut Ui, seconds: &mut f64) {
    let mut ms = *seconds * 1000.0;
    if ui
        .add(Slider::new(&mut ms, 0.5..=60.0).text("± ms"))
        .changed()
    {
        *seconds = ms / 1000.0;
    }
}

fn one_euro(ui: &mut Ui, params: &mut OneEuroParams) {
    slider(ui, "Cutoff Hz", &mut params.min_cutoff_hz, 0.1..=30.0);
    slider(ui, "Beta", &mut params.beta, 0.0..=1.0);
    slider(
        ui,
        "Derivative Hz",
        &mut params.derivative_cutoff_hz,
        0.1..=10.0,
    );
}

fn width_controls(ui: &mut Ui, b: &mut BrushDescriptor, w: &mut WidthOptions) {
    choice(
        ui,
        "Source",
        &mut b.width_source,
        &[
            WidthSource::Force,
            WidthSource::Speed,
            WidthSource::ForceAndSpeed,
            WidthSource::Nib,
        ],
    );
    choice(
        ui,
        "Nib",
        &mut b.nib_rule,
        &[NibRule::DownStroke, NibRule::BroadEdge],
    );
    slider(ui, "Nib angle °", &mut b.nib_angle_deg, 0.0..=360.0);
    slider(ui, "Nib thin", &mut b.nib_thin_ratio, 0.05..=1.0);
    let mut roll = w.use_roll_angle;
    if ui.checkbox(&mut roll, "Barrel roll").changed() {
        let capability = ink_brushes::BrushCapabilities::ROLL_ANGLE;
        if roll {
            b.capabilities.insert(capability);
        } else {
            b.capabilities.remove(capability);
        }
    }
    let mut config = b.to_brush_config_c();
    if config.width_source != 0 {
        let min_changed = ui
            .add(Slider::new(&mut config.min_width_mul, 0.05..=1.0).text("Min ratio"))
            .changed();
        let max_changed = ui
            .add(Slider::new(&mut config.max_width_mul, 1.0..=4.0).text("Max ratio"))
            .changed();
        if min_changed || max_changed {
            b.apply_brush_config_c(&config);
        }
    } else {
        ui.small("This brush has fixed width.");
    }
    slider(ui, "Mean force", &mut w.average_force, 0.01..=0.99);
    slider(
        ui,
        "Full force",
        &mut w.full_pressure,
        (w.average_force + 0.01).min(1.0)..=1.0,
    );
    slider(ui, "Mean pt/s", &mut w.average_speed_pts, 1.0..=2000.0);
    slider(
        ui,
        "Fast pt/s",
        &mut w.fast_speed_pts,
        (w.average_speed_pts + 1.0)..=4000.0,
    );
    slider(ui, "Speed mix", &mut w.both_speed_change, -1.0..=1.0);
    slider(ui, "Width slope", &mut w.max_width_derivative, 0.01..=0.3);
    slider(ui, "Entry ratio", &mut w.grow_in_start, 0.01..=1.0);
    ui.collapsing("Mouse and finger", |ui| {
        slider(ui, "Slow force", &mut w.finger_slow_force, 0.0..=1.0);
        slider(ui, "Fast force", &mut w.finger_fast_force, 0.0..=1.0);
        slider(ui, "Fast pt/s", &mut w.finger_fast_speed_pts, 1.0..=4000.0);
    });
    ui.checkbox(&mut w.waits_for_real_force, "Wait for real force");
    slider(ui, "Wait s", &mut w.real_force_wait_s, 0.0..=0.5);
    slider(ui, "Forward °", &mut w.cone_forward_deg, 1.0..=89.9);
    slider(ui, "Backward °", &mut w.cone_backward_deg, 1.0..=89.9);
    ui.add(
        Slider::new(&mut w.back_adjust_eps, 1e-6..=0.01)
            .logarithmic(true)
            .text("Tail epsilon"),
    );
}

fn simplify_controls(ui: &mut Ui, s: &mut SimplifyOptions) {
    ui.checkbox(&mut s.enabled, "3D RDP");
    choice(
        ui,
        "Zoom",
        &mut s.zoom_rule,
        &[
            ZoomRule::Page,
            ZoomRule::Screen,
            ZoomRule::ScreenWhenZoomedIn,
        ],
    );
    slider(ui, "Tolerance pt", &mut s.tolerance_pt, 0.01..=2.0);
    slider(ui, "Radius weight", &mut s.radius_weight_lambda, 0.0..=5.0);
    slider(ui, "Window", &mut s.window_limit, 2..=128);
}

fn outline_controls(ui: &mut Ui, o: &mut OutlineOptions) {
    choice(
        ui,
        "Cap",
        &mut o.cap_style,
        &[CapStyle::Round, CapStyle::Flat],
    );
    choice(
        ui,
        "Folds",
        &mut o.fold_rule,
        &[FoldRule::Trim, FoldRule::Patch],
    );
    slider(ui, "Slope limit", &mut o.slope_limit, 0.01..=0.99);
    slider(ui, "Fold slope", &mut o.fold_slope, 0.01..=1.0);
    slider(ui, "Untangle", &mut o.untangle_reach, 1..=32);
    slider(ui, "Patch span", &mut o.patch_span, 1..=16);
    ui.checkbox(&mut o.splits_turns, "Split turns");
    slider(ui, "Split angle °", &mut o.split_angle_deg, 1.0..=180.0);
    ui.checkbox(&mut o.turn_discs, "Turn discs");
    slider(ui, "Turn angle °", &mut o.turn_angle_deg, 1.0..=180.0);
    slider(ui, "Min segments", &mut o.cap_segments_min, 2..=24);
    slider(
        ui,
        "Max segments",
        &mut o.cap_segments_max,
        o.cap_segments_min..=64,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_controls_does_not_change_a_preset() {
        let ctx = egui::Context::default();
        ctx.memory_mut(|m| m.set_everything_is_visible(true));
        let mut inspector = Inspector::default();
        for kind in BRUSHES {
            inspector.select_brush(kind);
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.set_width(286.0);
                    assert!(!inspector.ui(ui), "{kind:?} changed without input");
                    assert!(inspector.options.validate().is_ok());
                });
            });
        }
    }

    #[test]
    fn all_brush_presets_sync_width_without_resetting_ab_settings() {
        let a = Inspector::default();
        assert_eq!(a.options.clean.position_mode, PositionSmoothing::Fit);
        assert!((a.options.clean.position_fit_half_window_s - 0.030).abs() < f64::EPSILON);
        let mut b = Inspector::engine_b();
        b.options.simplify.enabled = false;
        b.options.width.average_force = 0.35;
        assert_eq!(BRUSHES.len(), 13);
        for kind in BRUSHES {
            b.select_brush(kind);
            assert_eq!(b.brush.kind, kind);
            assert_eq!(b.options.clean.position_mode, PositionSmoothing::Off);
            assert!(!b.options.simplify.enabled);
            assert!((b.options.width.average_force - 0.35).abs() < f64::EPSILON);
            let expected = b.brush.to_width_options();
            assert_eq!(
                b.options.width,
                ink_math::WidthOptions {
                    average_force: 0.35,
                    ..expected
                }
            );
            assert!(b.options.validate().is_ok());
        }
    }

    #[test]
    fn feel_controls_update_filters_and_width_but_preserve_custom_force_filter() {
        let mut inspector = Inspector::default();
        inspector.options.clean.pressure_mode = ink_math::ScalarSmoothing::Off;
        assert_eq!(FEELS.len(), 5);
        for feel in FEELS {
            inspector.brush.apply_feel_preset(feel);
            inspector.sync_feel();
            inspector.sync_width();
            let clean = inspector.brush.to_clean_options();
            assert_eq!(inspector.options.clean.position_mode, clean.position_mode);
            assert_eq!(
                inspector.options.clean.position_one_euro,
                clean.position_one_euro
            );
            assert_eq!(
                inspector.options.clean.pressure_mode,
                ink_math::ScalarSmoothing::Off
            );
            assert_eq!(inspector.options.width, inspector.brush.to_width_options());
            assert!(inspector.options.validate().is_ok());
        }
    }
}
