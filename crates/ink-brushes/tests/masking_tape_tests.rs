//! Comprehensive integration, contract, and property tests for `T-008` Masking Tape
//! (`crates/ink-brushes/src/tape.rs` & `crates/ink-brushes/src/lib.rs`).
//!
//! Verifies all `docs/specs/02_brushes_geometry_and_sandbox.md` (`T-008`) and
//! `docs/CONTRACTS.md` (§2.3, §2.5 `TAPE_MODE` bits `8..=9`, §8.3 `EraserPreferences`,
//! §8.5 `all_masking_tapes_hidden`) requirements.

use ink_brushes::{
    c_flags, decode_c_flags, encode_c_flags, BrushDescriptor, BrushKind, DecodedCFlags,
    MaskingTapeEntity, TapeCodecError, TapeDrawMode, TapeGeometry, TapeId, TapePatternKind,
    TapeStudyController, DEFAULT_HIT_SLOP_SCREEN_PT, DEFAULT_REVEALED_OPACITY,
    MAX_REVEALED_OPACITY, MAX_TAPE_WIDTH_PT, MIN_REVEALED_OPACITY, MIN_TAPE_WIDTH_PT,
    TAPE_CODEC_VERSION,
};
use ink_contracts::{
    decode_brush_blob, encode_brush_blob, pack_premul_rgba8, unpack_premul_rgba8, InkRibbonVertex,
};
use proptest::prelude::*;

/// Vertex flag bit `2` (`TAPE`) from `docs/CONTRACTS.md` §2.3.
const VERTEX_FLAG_TAPE: u32 = 1 << 2;

/// Defined bitmask (`bits 0..=12`) for `BrushConfigC::flags` (`docs/CONTRACTS.md` §2.5).
const DEFINED_C_FLAGS_MASK: u32 = (1_u32 << 13) - 1;

fn make_tape(
    id: u64,
    layer_id: u32,
    geometry: TapeGeometry,
    pattern: TapePatternKind,
) -> MaskingTapeEntity {
    MaskingTapeEntity {
        id: TapeId(id),
        layer_id,
        geometry,
        fill_rgba8: pack_premul_rgba8(245, 200, 76, 255),
        pattern,
        pattern_accent_rgba8: pack_premul_rgba8(180, 140, 40, 255),
        is_revealed: false,
        revealed_opacity: DEFAULT_REVEALED_OPACITY,
    }
}

fn tri_cross_f64(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f64 {
    let [ax, ay] = a;
    let [bx, by] = b;
    let [cx, cy] = c;
    (f64::from(bx) - f64::from(ax)) * (f64::from(cy) - f64::from(ay))
        - (f64::from(by) - f64::from(ay)) * (f64::from(cx) - f64::from(ax))
}

fn assert_valid_tape_mesh(verts: &[InkRibbonVertex], indices: &[u32], require_non_empty: bool) {
    if require_non_empty {
        assert_ne!(verts.len(), 0, "expected non-empty tape vertices");
        assert_ne!(indices.len(), 0, "expected non-empty tape indices");
    }
    assert_eq!(
        indices.len() % 3,
        0,
        "triangle index count must be divisible by 3"
    );
    for (idx, v) in verts.iter().enumerate() {
        assert!(
            v.pos[0].is_finite() && v.pos[1].is_finite(),
            "vertex {idx} has non-finite pos: {:?}",
            v.pos
        );
        assert!(
            v.edge_dist.is_finite(),
            "vertex {idx} has non-finite edge_dist"
        );
        assert!(
            v.arc_length.is_finite(),
            "vertex {idx} has non-finite arc_length"
        );
        assert_ne!(
            v.flags & VERTEX_FLAG_TAPE,
            0,
            "vertex {idx} missing TAPE flag bit 2"
        );
    }
    let (triangles, remainder) = indices.as_chunks::<3>();
    assert_eq!(remainder.len(), 0);
    for &[i0, i1, i2] in triangles {
        assert!((i0 as usize) < verts.len(), "index {i0} out of bounds");
        assert!((i1 as usize) < verts.len(), "index {i1} out of bounds");
        assert!((i2 as usize) < verts.len(), "index {i2} out of bounds");
        let cross = tri_cross_f64(
            verts[i0 as usize].pos,
            verts[i1 as usize].pos,
            verts[i2 as usize].pos,
        );
        assert!(
            cross > 0.0,
            "triangle ({i0}, {i1}, {i2}) must have positive CCW winding, got {cross}"
        );
    }
}

#[test]
fn hit_test_all_3_geometries() {
    let mut ctrl = TapeStudyController::new();

    // 1. FreeRibbon (L-shaped polyline, half-width = 10 pt)
    let ribbon_id = ctrl.add_tape(make_tape(
        0,
        0,
        TapeGeometry::FreeRibbon {
            centerline: vec![[10.0, 10.0], [90.0, 10.0], [90.0, 90.0]],
            width_pt: 20.0,
        },
        TapePatternKind::Solid,
    ));

    // 2. 45-degree StraightStrip from (200, 100) to (300, 200), half-width = 8 pt
    let strip_id = ctrl.add_tape(make_tape(
        0,
        0,
        TapeGeometry::StraightStrip {
            start: [200.0, 100.0],
            end: [300.0, 200.0],
            width_pt: 16.0,
        },
        TapePatternKind::DiagonalStripes,
    ));

    // 3. Reversed-corner Rect covering [400, 520] x [50, 130]
    let rect_id = ctrl.add_tape(make_tape(
        0,
        0,
        TapeGeometry::Rect {
            min_x: 520.0,
            min_y: 130.0,
            max_x: 400.0,
            max_y: 50.0,
        },
        TapePatternKind::PolkaDots,
    ));

    // FreeRibbon: interior, edge-slop at zoom 1.0 (slop=6.0) vs zoom 2.0 (slop=3.0), exterior
    assert_eq!(ctrl.hit_test([50.0, 10.0], 0.0), Some(ribbon_id));
    assert_eq!(ctrl.hit_test([90.0, 60.0], 0.0), Some(ribbon_id));
    assert_eq!(ctrl.hit_test([50.0, 25.0], 0.0), None);
    assert_eq!(ctrl.hit_test_at_zoom([50.0, 25.5], 1.0), Some(ribbon_id));
    assert_eq!(ctrl.hit_test_at_zoom([50.0, 25.5], 2.0), None);
    assert_eq!(ctrl.hit_test_at_zoom([50.0, 26.5], 1.0), None);
    // Inside the L-bend empty quadrant (far from both segments)
    assert_eq!(ctrl.hit_test([30.0, 60.0], 6.0), None);

    // 45-degree StraightStrip: midpoint on axis, perpendicular offset, AABB-corner reject
    assert_eq!(ctrl.hit_test([250.0, 150.0], 0.0), Some(strip_id));
    let inv_sqrt2 = core::f32::consts::FRAC_1_SQRT_2;
    // Perpendicular offset = 13.5 pt (> half_w=8.0, < 8.0 + 6.0 at zoom=1.0, > 8.0 + 3.0 at zoom=2.0)
    let near_edge = [250.0 - 13.5 * inv_sqrt2, 150.0 + 13.5 * inv_sqrt2];
    let far_edge = [250.0 - 14.5 * inv_sqrt2, 150.0 + 14.5 * inv_sqrt2];
    assert_eq!(ctrl.hit_test(near_edge, 0.0), None);
    assert_eq!(ctrl.hit_test_at_zoom(near_edge, 1.0), Some(strip_id));
    assert_eq!(ctrl.hit_test_at_zoom(near_edge, 2.0), None);
    assert_eq!(ctrl.hit_test_at_zoom(far_edge, 1.0), None);
    // AABB corner (200, 200) is inside strip AABB but ~70.7 pt away from diagonal
    assert_eq!(ctrl.hit_test([200.0, 200.0], 6.0), None);

    // Reversed Rect: interior, edge-slop, exterior, and normalized AABB
    assert_eq!(ctrl.hit_test([460.0, 90.0], 0.0), Some(rect_id));
    assert_eq!(ctrl.hit_test([394.5, 90.0], 0.0), None);
    assert_eq!(ctrl.hit_test_at_zoom([394.5, 90.0], 1.0), Some(rect_id));
    assert_eq!(ctrl.hit_test_at_zoom([394.5, 90.0], 2.0), None);
    assert_eq!(ctrl.hit_test_at_zoom([393.5, 90.0], 1.0), None);
    assert_eq!(ctrl.hit_test_at_zoom([389.0, 90.0], 0.5), Some(rect_id));
    let rect_entity = ctrl.get(rect_id).expect("rect entity must exist");
    assert_eq!(
        TapeStudyController::aabb_of(rect_entity),
        ([400.0, 50.0], [520.0, 130.0])
    );
}

#[test]
fn hit_test_edge_and_non_finite_boundary_cases() {
    let mut ctrl = TapeStudyController::new();
    let _empty_ribbon = ctrl.add_tape(make_tape(
        0,
        0,
        TapeGeometry::FreeRibbon {
            centerline: Vec::new(),
            width_pt: 18.0,
        },
        TapePatternKind::Solid,
    ));
    let _nan_ribbon = ctrl.add_tape(make_tape(
        0,
        0,
        TapeGeometry::FreeRibbon {
            centerline: vec![[f32::NAN, 0.0], [f32::INFINITY, 10.0]],
            width_pt: 18.0,
        },
        TapePatternKind::Solid,
    ));
    let single_pt_ribbon = ctrl.add_tape(make_tape(
        0,
        0,
        TapeGeometry::FreeRibbon {
            centerline: vec![[50.0, 50.0]],
            width_pt: 16.0,
        },
        TapePatternKind::Solid,
    ));
    let zero_strip = ctrl.add_tape(make_tape(
        0,
        0,
        TapeGeometry::StraightStrip {
            start: [150.0, 150.0],
            end: [150.0, 150.0],
            width_pt: 14.0,
        },
        TapePatternKind::Solid,
    ));

    // Degenerate single-point ribbon and zero-length strip behave as circular hits
    assert_eq!(ctrl.hit_test([57.5, 50.0], 0.0), Some(single_pt_ribbon));
    assert_eq!(ctrl.hit_test([58.5, 50.0], 0.0), None);
    assert_eq!(ctrl.hit_test([156.5, 150.0], 0.0), Some(zero_strip));
    assert_eq!(ctrl.hit_test([157.5, 150.0], 0.0), None);

    // Negative slop clamps cleanly to 0.0
    assert_eq!(ctrl.hit_test([50.0, 50.0], -10.0), Some(single_pt_ribbon));
    assert_eq!(ctrl.hit_test([58.5, 50.0], -10.0), None);

    // Non-finite query coordinates, slop, or zoom safely return None
    assert_eq!(ctrl.hit_test([f32::NAN, 50.0], 6.0), None);
    assert_eq!(ctrl.hit_test([50.0, f32::INFINITY], 6.0), None);
    assert_eq!(ctrl.hit_test([50.0, 50.0], f32::NAN), None);
    assert_eq!(ctrl.hit_test([50.0, 50.0], f32::INFINITY), None);
    assert_eq!(ctrl.hit_test_at_zoom([50.0, 50.0], f32::NAN), None);
    assert_eq!(ctrl.hit_test_at_zoom([50.0, 50.0], f32::NEG_INFINITY), None);

    // Low zoom clamps denominator to 0.1 -> hit_slop_pt = DEFAULT_HIT_SLOP_SCREEN_PT / 0.1 = 60.0
    let max_slop = DEFAULT_HIT_SLOP_SCREEN_PT / 0.1;
    assert_eq!(
        ctrl.hit_test_at_zoom([50.0 + 8.0 + max_slop - 0.5, 50.0], 0.01),
        Some(single_pt_ribbon)
    );
    assert_eq!(
        ctrl.hit_test_at_zoom([50.0 + 8.0 + max_slop + 0.5, 50.0], 0.01),
        None
    );

    // TapeGeometry::from_stroke_points normalization & width clamping
    assert_eq!(
        TapeGeometry::from_stroke_points(
            TapeDrawMode::Freehand,
            &[[f32::NAN, 1.0], [10.0, 20.0], [30.0, 40.0]],
            2.0
        ),
        Some(TapeGeometry::FreeRibbon {
            centerline: vec![[10.0, 20.0], [30.0, 40.0]],
            width_pt: MIN_TAPE_WIDTH_PT,
        })
    );
    assert_eq!(
        TapeGeometry::from_stroke_points(TapeDrawMode::Line, &[[1.0, 2.0], [9.0, 8.0]], 999.0),
        Some(TapeGeometry::StraightStrip {
            start: [1.0, 2.0],
            end: [9.0, 8.0],
            width_pt: MAX_TAPE_WIDTH_PT,
        })
    );
    assert!(TapeGeometry::from_stroke_points(TapeDrawMode::Rect, &[], 18.0).is_none());
    assert!(
        TapeGeometry::from_stroke_points(TapeDrawMode::Freehand, &[[1.0, 2.0]], f32::NAN).is_none()
    );
}

#[test]
fn z_order_topmost_wins() {
    let mut ctrl = TapeStudyController::new();
    let bottom_id = ctrl.add_tape(make_tape(
        0,
        0,
        TapeGeometry::Rect {
            min_x: 0.0,
            min_y: 0.0,
            max_x: 100.0,
            max_y: 100.0,
        },
        TapePatternKind::Solid,
    ));
    let middle_id = ctrl.add_tape(make_tape(
        0,
        0,
        TapeGeometry::StraightStrip {
            start: [20.0, 50.0],
            end: [120.0, 50.0],
            width_pt: 24.0,
        },
        TapePatternKind::DiagonalStripes,
    ));
    let top_id = ctrl.add_tape(make_tape(
        0,
        0,
        TapeGeometry::FreeRibbon {
            centerline: vec![[50.0, 20.0], [50.0, 120.0]],
            width_pt: 24.0,
        },
        TapePatternKind::CrossHatch,
    ));

    let shared = [50.0, 50.0];
    assert_eq!(ctrl.hit_test(shared, 0.0), Some(top_id));
    assert_eq!(ctrl.hit_test([10.0, 10.0], 0.0), Some(bottom_id));
    assert_eq!(ctrl.hit_test([110.0, 50.0], 0.0), Some(middle_id));

    // Removing the topmost exposes the middle tape
    let removed_top = ctrl.remove_tape(top_id);
    assert_eq!(removed_top.map(|t| t.id), Some(top_id));
    assert_eq!(ctrl.hit_test(shared, 0.0), Some(middle_id));

    // Removing the middle exposes the bottom tape
    let removed_mid = ctrl.remove_tape(middle_id);
    assert_eq!(removed_mid.map(|t| t.id), Some(middle_id));
    assert_eq!(ctrl.hit_test(shared, 0.0), Some(bottom_id));

    // Removing the bottom leaves no hit
    let removed_bot = ctrl.remove_tape(bottom_id);
    assert_eq!(removed_bot.map(|t| t.id), Some(bottom_id));
    assert_eq!(ctrl.hit_test(shared, 0.0), None);
    assert_eq!(ctrl.len(), 0);
    assert!(ctrl.is_empty());
}

#[test]
fn single_tap_toggle_and_bulk_all_hidden_all_display() {
    let mut ctrl = TapeStudyController::new();
    assert!(ctrl.export_include_tape);
    assert!(ctrl.all_hidden());
    assert!(!ctrl.all_revealed());
    assert_eq!(ctrl.toggle_reveal(TapeId(999)), None);

    let mut ids = Vec::with_capacity(50);
    for idx in 0..50_u32 {
        let base = idx as f32 * 30.0;
        let geometry = match idx % 3 {
            0 => TapeGeometry::Rect {
                min_x: base,
                min_y: 0.0,
                max_x: base + 20.0,
                max_y: 16.0,
            },
            1 => TapeGeometry::StraightStrip {
                start: [base, 30.0],
                end: [base + 20.0, 46.0],
                width_pt: 14.0,
            },
            _ => TapeGeometry::FreeRibbon {
                centerline: vec![[base, 60.0], [base + 10.0, 72.0], [base + 20.0, 64.0]],
                width_pt: 16.0,
            },
        };
        ids.push(ctrl.add_tape(make_tape(0, idx % 2, geometry, TapePatternKind::Solid)));
    }
    assert_eq!(ctrl.len(), 50);
    assert!(ctrl.all_hidden());
    assert!(!ctrl.all_revealed());

    // Single tap toggles one tape without disturbing the other 49
    let first = ids[0];
    assert_eq!(ctrl.toggle_reveal(first), Some(true));
    assert!(!ctrl.all_hidden());
    assert!(!ctrl.all_revealed());

    let first_entity = ctrl.get(first).expect("first tape must exist");
    assert!(first_entity.is_revealed);
    assert!(
        (first_entity.effective_opacity() - DEFAULT_REVEALED_OPACITY).abs() < 1e-6,
        "default revealed opacity must be 0.15"
    );
    assert!(first_entity.effective_opacity() > 0.0);

    // Opacity clamp guard: revealed tape must NEVER become alpha == 0.0
    {
        let mutable = ctrl.get_mut(first).expect("first tape mut");
        for extreme in [0.0_f32, -10.0, f32::NAN, f32::INFINITY, 2.5] {
            mutable.revealed_opacity = extreme;
            let eff = mutable.effective_opacity();
            assert!(
                (MIN_REVEALED_OPACITY..=MAX_REVEALED_OPACITY).contains(&eff),
                "revealed effective_opacity {eff} out of [{MIN_REVEALED_OPACITY}, {MAX_REVEALED_OPACITY}] for input {extreme}"
            );
            let [r, g, b, a] = unpack_premul_rgba8(mutable.effective_fill_rgba8());
            assert!(a > 0, "revealed premul alpha must never be 0");
            assert!(r <= a && g <= a && b <= a, "premul invariant violated");
        }
        mutable.revealed_opacity = DEFAULT_REVEALED_OPACITY;
    }

    assert_eq!(ctrl.toggle_reveal(first), Some(false));
    assert!(ctrl.all_hidden());

    // Bulk "All Display" / "All Hidden" and set_all_revealed across all 50 tapes
    ctrl.reveal_all_tapes();
    assert!(ctrl.all_revealed());
    assert!(!ctrl.all_hidden());
    assert!(ctrl.tapes().iter().all(|t| t.is_revealed));

    ctrl.hide_all_tapes();
    assert!(ctrl.all_hidden());
    assert!(!ctrl.all_revealed());
    assert!(ctrl.tapes().iter().all(|t| !t.is_revealed));

    ctrl.set_all_revealed(true);
    assert!(ctrl.all_revealed());
    ctrl.set_all_revealed(false);
    assert!(ctrl.all_hidden());

    // export_include_tape toggle
    ctrl.export_include_tape = false;
    assert!(!ctrl.export_include_tape);
}

#[test]
fn tape_mode_c_flags_bits_8_9_roundtrip_and_brush_config_parity() {
    let preset = BrushDescriptor::preset(BrushKind::MaskingTape);
    assert_eq!(preset.kind, BrushKind::MaskingTape);
    assert_eq!(preset.kind.to_c_brush_kind(), 9);
    assert!(preset.is_persistent());
    assert_eq!(preset.tape_mode, 0);

    // Preserve unrelated defined bits (0..=7, 10..=12) while zeroing reserved bits 13..=31
    let noisy_base = c_flags::STRAIGHT_SNAP
        | c_flags::PRESSURE_CONE_85_75
        | c_flags::HORIZONTAL_LOCK
        | c_flags::AUTO_DESELECT_HINT
        | (0xFFFF_E000_u32);

    for (mode, expected_bits) in [
        (TapeDrawMode::Freehand, 0_u8),
        (TapeDrawMode::Line, 1_u8),
        (TapeDrawMode::Rect, 2_u8),
    ] {
        assert_eq!(mode.to_c_tape_mode_bits(), expected_bits);
        assert_eq!(TapeDrawMode::from_c_tape_mode_bits(expected_bits), mode);

        let encoded = mode.encode_in_c_flags(noisy_base);
        assert_eq!(
            encoded & !DEFINED_C_FLAGS_MASK,
            0,
            "reserved bits 13..=31 must be zero"
        );
        assert_eq!(
            ((encoded & c_flags::TAPE_MODE_MASK) >> c_flags::TAPE_MODE_SHIFT) as u8,
            expected_bits
        );
        assert_eq!(TapeDrawMode::decode_from_c_flags(encoded), mode);
        assert_eq!(decode_c_flags(encoded).tape_mode, expected_bits);
        assert_ne!(encoded & c_flags::STRAIGHT_SNAP, 0);
        assert_ne!(encoded & c_flags::PRESSURE_CONE_85_75, 0);
        assert_ne!(encoded & c_flags::HORIZONTAL_LOCK, 0);
        assert_ne!(encoded & c_flags::AUTO_DESELECT_HINT, 0);

        // Full BrushDescriptor <-> BrushConfigC <-> 49-byte brush_blob round-trip
        let mut desc = BrushDescriptor::preset(BrushKind::MaskingTape);
        desc.tape_mode = expected_bits;
        let cfg = desc.to_brush_config_c();
        assert_eq!(cfg.brush_kind, 9);
        assert_eq!(cfg.reserved, 0);
        assert_eq!(cfg.flags & !DEFINED_C_FLAGS_MASK, 0);
        assert_eq!(TapeDrawMode::decode_from_c_flags(cfg.flags), mode);

        let blob = encode_brush_blob(&cfg);
        assert_eq!(blob.len(), 49);
        let decoded_cfg = decode_brush_blob(&blob).expect("49-byte brush_blob must decode");
        assert_eq!(decoded_cfg, cfg);

        let restored = BrushDescriptor::from_brush_config_c(&decoded_cfg);
        assert_eq!(restored.kind, BrushKind::MaskingTape);
        assert_eq!(restored.tape_mode, expected_bits);
        assert_eq!(
            TapeDrawMode::from_c_tape_mode_bits(restored.tape_mode),
            mode
        );
    }

    // Reserved tape_mode == 3 (0b11 << 8) and out-of-range raw bits fall back to Freehand (0)
    assert_eq!(
        TapeDrawMode::from_c_tape_mode_bits(3),
        TapeDrawMode::Freehand
    );
    assert_eq!(
        TapeDrawMode::from_c_tape_mode_bits(255),
        TapeDrawMode::Freehand
    );
    let reserved_flags = (0b11_u32 << c_flags::TAPE_MODE_SHIFT) | 0xFFFF_E000;
    assert_eq!(
        TapeDrawMode::decode_from_c_flags(reserved_flags),
        TapeDrawMode::Freehand
    );
    assert_eq!(decode_c_flags(reserved_flags).tape_mode, 0);

    let sanitized_c_flags = encode_c_flags(DecodedCFlags {
        tape_mode: 3,
        ..DecodedCFlags::default()
    });
    assert_eq!(sanitized_c_flags & c_flags::TAPE_MODE_MASK, 0);
    assert_eq!(sanitized_c_flags & !DEFINED_C_FLAGS_MASK, 0);

    let mut cfg_with_reserved = preset.to_brush_config_c();
    cfg_with_reserved.flags |= reserved_flags;
    let restored_reserved = BrushDescriptor::from_brush_config_c(&cfg_with_reserved);
    assert_eq!(restored_reserved.kind, BrushKind::MaskingTape);
    assert_eq!(restored_reserved.tape_mode, 0);
}

#[test]
fn normal_eraser_ignores_tape_contract() {
    let mut ctrl = TapeStudyController::new();
    let lower_id = ctrl.add_tape(make_tape(
        0,
        1,
        TapeGeometry::Rect {
            min_x: 0.0,
            min_y: 0.0,
            max_x: 100.0,
            max_y: 60.0,
        },
        TapePatternKind::Solid,
    ));
    let upper_id = ctrl.add_tape(make_tape(
        0,
        1,
        TapeGeometry::StraightStrip {
            start: [10.0, 30.0],
            end: [90.0, 30.0],
            width_pt: 20.0,
        },
        TapePatternKind::PaperGrain,
    ));
    let other_layer_id = ctrl.add_tape(make_tape(
        0,
        2,
        TapeGeometry::Rect {
            min_x: 200.0,
            min_y: 0.0,
            max_x: 260.0,
            max_y: 60.0,
        },
        TapePatternKind::CrossHatch,
    ));

    // Entity-level 2x2 truth table
    let entity = ctrl.get(upper_id).expect("upper tape exists");
    assert!(!entity.is_erasable_by_eraser(false, false));
    assert!(!entity.is_erasable_by_eraser(true, false));
    assert!(!entity.is_erasable_by_eraser(true, true));
    assert!(entity.is_erasable_by_eraser(false, true));

    // Controller-level eraser isolation at overlap point [50, 30]
    assert!(ctrl
        .erase_at_point([50.0, 30.0], 12.0, false, false)
        .is_none());
    assert!(ctrl
        .erase_at_point([50.0, 30.0], 12.0, true, false)
        .is_none());
    assert!(ctrl
        .erase_at_point([50.0, 30.0], 12.0, true, true)
        .is_none());
    assert!(ctrl
        .erase_at_point([f32::NAN, 30.0], 12.0, false, true)
        .is_none());
    assert!(ctrl
        .erase_at_point([50.0, 30.0], -1.0, false, true)
        .is_none());
    assert_eq!(ctrl.len(), 3);

    // Explicit tape eraser removes topmost overlapping tape first, then lower
    let first_erased = ctrl.erase_at_point([50.0, 30.0], 8.0, false, true);
    assert_eq!(first_erased.map(|t| t.id), Some(upper_id));
    assert_eq!(ctrl.len(), 2);

    // Layer isolation: Clear Handwriting (include_tapes = false) preserves all tapes
    let skipped = ctrl.remove_layer_tapes(1, false);
    assert_eq!(skipped.len(), 0);
    assert_eq!(ctrl.len(), 2);

    // Clear layer with include_tapes = true removes ONLY layer 1, preserving layer 2
    let removed_layer1 = ctrl.remove_layer_tapes(1, true);
    assert_eq!(removed_layer1, vec![lower_id]);
    assert_eq!(ctrl.len(), 1);
    assert!(ctrl.get(other_layer_id).is_some());

    // Removing layer 2 cleans up the remaining tape
    let removed_layer2 = ctrl.remove_layer_tapes(2, true);
    assert_eq!(removed_layer2, vec![other_layer_id]);
    assert!(ctrl.is_empty());
}

fn assert_degenerate_tapes_emit_empty() {
    let mut verts = Vec::new();
    let mut indices = Vec::new();
    for bad_geom in [
        TapeGeometry::FreeRibbon {
            centerline: Vec::new(),
            width_pt: 18.0,
        },
        TapeGeometry::Rect {
            min_x: 10.0,
            min_y: 10.0,
            max_x: 10.0,
            max_y: 50.0,
        },
        TapeGeometry::StraightStrip {
            start: [0.0, 0.0],
            end: [10.0, 10.0],
            width_pt: f32::NAN,
        },
    ] {
        let tape = make_tape(1, 0, bad_geom, TapePatternKind::Solid);
        verts.clear();
        indices.clear();
        TapeStudyController::tessellate_tape(&tape, &mut verts, &mut indices);
        assert_eq!(verts.len(), 0);
        assert_eq!(indices.len(), 0);
    }
}

#[test]
fn tessellate_tape_all_modes_patterns_and_revealed_alpha() {
    let geometries = [
        TapeGeometry::FreeRibbon {
            centerline: vec![
                [0.0, 0.0],
                [40.0, 0.0],
                [80.0, 20.0],
                [40.0, 20.0], // sharp 180-deg hairpin reversal
                [20.0, 50.0],
            ],
            width_pt: 18.0,
        },
        TapeGeometry::StraightStrip {
            start: [10.0, 10.0],
            end: [90.0, 90.0],
            width_pt: 16.0,
        },
        TapeGeometry::Rect {
            min_x: 120.0,
            min_y: 80.0,
            max_x: 40.0,
            max_y: 20.0,
        },
    ];
    let patterns = [
        TapePatternKind::Solid,
        TapePatternKind::DiagonalStripes,
        TapePatternKind::PolkaDots,
        TapePatternKind::CrossHatch,
        TapePatternKind::PaperGrain,
        TapePatternKind::TextureSlot(42),
    ];

    let mut verts = Vec::new();
    let mut indices = Vec::new();

    for geom in &geometries {
        let mut seen_flags = Vec::with_capacity(patterns.len());
        for &pattern in &patterns {
            let mut tape = make_tape(1, 0, geom.clone(), pattern);

            verts.clear();
            indices.clear();
            TapeStudyController::tessellate_tape(&tape, &mut verts, &mut indices);
            assert_valid_tape_mesh(&verts, &indices, true);
            let hidden_flags = verts[0].flags;
            let [_, _, _, hidden_a] = unpack_premul_rgba8(verts[0].rgba_packed);
            assert_eq!(hidden_a, 255);
            seen_flags.push(hidden_flags);

            tape.is_revealed = true;
            verts.clear();
            indices.clear();
            TapeStudyController::tessellate_tape(&tape, &mut verts, &mut indices);
            assert_valid_tape_mesh(&verts, &indices, true);
            let revealed_flags = verts[0].flags;
            let [rr, rg, rb, revealed_a] = unpack_premul_rgba8(verts[0].rgba_packed);
            assert_ne!(hidden_flags, revealed_flags);
            assert!(revealed_a > 0 && revealed_a < hidden_a);
            assert!((i32::from(revealed_a) - 38).abs() <= 1);
            assert!(rr <= revealed_a && rg <= revealed_a && rb <= revealed_a);
        }
        for i in 0..seen_flags.len() {
            for j in (i + 1)..seen_flags.len() {
                assert_ne!(seen_flags[i], seen_flags[j]);
            }
        }
    }

    assert_degenerate_tapes_emit_empty();

    let mut ctrl = TapeStudyController::new();
    for geom in geometries {
        let _ = ctrl.add_tape(make_tape(0, 0, geom, TapePatternKind::DiagonalStripes));
    }

    ctrl.export_include_tape = true;
    ctrl.tessellate_visible_tapes(true, &mut verts, &mut indices);
    assert_valid_tape_mesh(&verts, &indices, true);

    ctrl.export_include_tape = false;
    ctrl.tessellate_visible_tapes(false, &mut verts, &mut indices);
    assert_valid_tape_mesh(&verts, &indices, true);
    ctrl.tessellate_visible_tapes(true, &mut verts, &mut indices);
    assert_eq!(verts.len(), 0);
    assert_eq!(indices.len(), 0);
}

#[test]
fn serialization_roundtrip_all_modes_patterns_and_controller_state() {
    let mut ctrl = TapeStudyController::new();
    let specs = [
        (
            TapeGeometry::FreeRibbon {
                centerline: vec![[1.5, 2.25], [15.0, 20.5], [40.0, 12.0]],
                width_pt: 18.0,
            },
            TapePatternKind::Solid,
            false,
            DEFAULT_REVEALED_OPACITY,
        ),
        (
            TapeGeometry::StraightStrip {
                start: [10.0, 20.0],
                end: [110.0, 120.0],
                width_pt: 24.0,
            },
            TapePatternKind::DiagonalStripes,
            true,
            0.22,
        ),
        (
            TapeGeometry::Rect {
                min_x: 10.0,
                min_y: 20.0,
                max_x: 90.0,
                max_y: 70.0,
            },
            TapePatternKind::PolkaDots,
            false,
            0.15,
        ),
        (
            TapeGeometry::FreeRibbon {
                centerline: Vec::new(),
                width_pt: 12.0,
            },
            TapePatternKind::CrossHatch,
            true,
            0.30,
        ),
        (
            TapeGeometry::StraightStrip {
                start: [-50.0, -25.0],
                end: [-50.0, -25.0],
                width_pt: 8.0,
            },
            TapePatternKind::PaperGrain,
            false,
            0.15,
        ),
        (
            TapeGeometry::Rect {
                min_x: 200.0,
                min_y: 100.0,
                max_x: 150.0,
                max_y: 40.0,
            },
            TapePatternKind::TextureSlot(u16::MAX),
            true,
            0.45,
        ),
    ];

    for (idx, (geom, pattern, revealed, opacity)) in specs.into_iter().enumerate() {
        let mut entity = make_tape((idx as u64 + 1) * 5, idx as u32, geom, pattern);
        entity.is_revealed = revealed;
        entity.revealed_opacity = opacity;

        // Individual MaskingTapeEntity round-trip
        let entity_bytes = entity.to_bytes();
        assert_eq!(entity_bytes[0], TAPE_CODEC_VERSION);
        let decoded = MaskingTapeEntity::from_bytes(&entity_bytes)
            .expect("valid MaskingTapeEntity payload must decode");
        assert_eq!(decoded, entity);

        let _ = ctrl.add_tape(entity);
    }

    ctrl.export_include_tape = false;
    let ctrl_bytes = ctrl.to_bytes();
    let mut restored = TapeStudyController::from_bytes(&ctrl_bytes)
        .expect("valid TapeStudyController payload must decode");
    assert_eq!(restored, ctrl);
    assert!(!restored.export_include_tape);

    // Verify next_id state survived round-trip identically
    assert_eq!(restored.allocate_id(), ctrl.allocate_id());

    // Empty controller round-trip
    let empty = TapeStudyController::new();
    let empty_bytes = empty.to_bytes();
    assert_eq!(TapeStudyController::from_bytes(&empty_bytes), Ok(empty));
}

fn assert_corrupt_entity_payloads_rejected(entity_bytes: &[u8]) {
    for cut in 0..entity_bytes.len() {
        assert_eq!(
            MaskingTapeEntity::from_bytes(&entity_bytes[..cut]),
            Err(TapeCodecError::UnexpectedEof),
            "truncated prefix length {cut} must fail"
        );
    }

    let mut with_trailing = entity_bytes.to_vec();
    with_trailing.push(0xAA);
    assert_eq!(
        MaskingTapeEntity::from_bytes(&with_trailing),
        Err(TapeCodecError::TrailingBytes(1))
    );

    let mut bad_ver = entity_bytes.to_vec();
    bad_ver[0] = 0x02;
    assert_eq!(
        MaskingTapeEntity::from_bytes(&bad_ver),
        Err(TapeCodecError::UnsupportedVersion(0x02))
    );

    let mut bad_pattern = entity_bytes.to_vec();
    bad_pattern[17] = 99;
    assert_eq!(
        MaskingTapeEntity::from_bytes(&bad_pattern),
        Err(TapeCodecError::InvalidPatternTag(99))
    );

    let mut bad_bool = entity_bytes.to_vec();
    bad_bool[22] = 2;
    assert_eq!(
        MaskingTapeEntity::from_bytes(&bad_bool),
        Err(TapeCodecError::InvalidBoolByte(2))
    );

    let mut nan_opacity = entity_bytes.to_vec();
    nan_opacity[23..27].copy_from_slice(&f32::NAN.to_le_bytes());
    assert_eq!(
        MaskingTapeEntity::from_bytes(&nan_opacity),
        Err(TapeCodecError::NonFiniteFloat)
    );

    let mut bad_geom_tag = entity_bytes.to_vec();
    bad_geom_tag[27] = 7;
    assert_eq!(
        MaskingTapeEntity::from_bytes(&bad_geom_tag),
        Err(TapeCodecError::InvalidGeometryTag(7))
    );

    let mut neg_width = entity_bytes.to_vec();
    neg_width[28..32].copy_from_slice(&(-4.0_f32).to_le_bytes());
    assert_eq!(
        MaskingTapeEntity::from_bytes(&neg_width),
        Err(TapeCodecError::InvalidWidth)
    );

    let mut huge_pts = entity_bytes.to_vec();
    huge_pts[32..36].copy_from_slice(&70_000_u32.to_le_bytes());
    assert_eq!(
        MaskingTapeEntity::from_bytes(&huge_pts),
        Err(TapeCodecError::CountLimitExceeded {
            count: 70_000,
            max: 65_536,
        })
    );

    let mut inf_coord = entity_bytes.to_vec();
    inf_coord[36..40].copy_from_slice(&f32::INFINITY.to_le_bytes());
    assert_eq!(
        MaskingTapeEntity::from_bytes(&inf_coord),
        Err(TapeCodecError::NonFiniteFloat)
    );
}

#[test]
fn serialization_roundtrip_and_corrupt_input_rejection() {
    let valid_entity = make_tape(
        7,
        2,
        TapeGeometry::FreeRibbon {
            centerline: vec![[1.0, 2.0], [3.0, 4.0]],
            width_pt: 16.0,
        },
        TapePatternKind::Solid,
    );
    let entity_bytes = valid_entity.to_bytes();
    assert_eq!(
        MaskingTapeEntity::from_bytes(&entity_bytes),
        Ok(valid_entity.clone())
    );
    assert_corrupt_entity_payloads_rejected(&entity_bytes);

    let mut ctrl = TapeStudyController::new();
    let _ = ctrl.add_tape(valid_entity);
    let ctrl_bytes = ctrl.to_bytes();
    assert_eq!(TapeStudyController::from_bytes(&ctrl_bytes), Ok(ctrl));

    for cut in 0..ctrl_bytes.len() {
        assert_eq!(
            TapeStudyController::from_bytes(&ctrl_bytes[..cut]),
            Err(TapeCodecError::UnexpectedEof)
        );
    }

    let mut bad_export_bool = ctrl_bytes.clone();
    bad_export_bool[9] = 0x7F;
    assert_eq!(
        TapeStudyController::from_bytes(&bad_export_bool),
        Err(TapeCodecError::InvalidBoolByte(0x7F))
    );

    let mut huge_tapes = ctrl_bytes.clone();
    huge_tapes[10..14].copy_from_slice(&200_000_u32.to_le_bytes());
    assert_eq!(
        TapeStudyController::from_bytes(&huge_tapes),
        Err(TapeCodecError::CountLimitExceeded {
            count: 200_000,
            max: 100_000,
        })
    );

    let mut trailing_ctrl = ctrl_bytes;
    trailing_ctrl.extend_from_slice(&[0xDE, 0xAD]);
    assert_eq!(
        TapeStudyController::from_bytes(&trailing_ctrl),
        Err(TapeCodecError::TrailingBytes(2))
    );
}

fn arb_coord() -> impl Strategy<Value = f32> {
    (-2_000.0_f32..2_000.0_f32).prop_filter("finite coord", |v| v.is_finite())
}

fn arb_pattern() -> impl Strategy<Value = TapePatternKind> {
    prop_oneof![
        Just(TapePatternKind::Solid),
        Just(TapePatternKind::DiagonalStripes),
        Just(TapePatternKind::PolkaDots),
        Just(TapePatternKind::CrossHatch),
        Just(TapePatternKind::PaperGrain),
        any::<u16>().prop_map(TapePatternKind::TextureSlot),
    ]
}

fn arb_geometry() -> impl Strategy<Value = TapeGeometry> {
    prop_oneof![
        (
            prop::collection::vec([arb_coord(), arb_coord()], 0..10),
            0.5_f32..64.0_f32,
        )
            .prop_map(|(centerline, width_pt)| TapeGeometry::FreeRibbon {
                centerline,
                width_pt,
            }),
        (
            [arb_coord(), arb_coord()],
            [arb_coord(), arb_coord()],
            0.5_f32..64.0_f32,
        )
            .prop_map(|(start, end, width_pt)| TapeGeometry::StraightStrip {
                start,
                end,
                width_pt,
            }),
        (arb_coord(), arb_coord(), arb_coord(), arb_coord()).prop_map(
            |(min_x, min_y, max_x, max_y)| TapeGeometry::Rect {
                min_x,
                min_y,
                max_x,
                max_y,
            }
        ),
    ]
}

fn arb_entity() -> impl Strategy<Value = MaskingTapeEntity> {
    (
        1_u64..10_000_u64,
        0_u32..8_u32,
        arb_geometry(),
        any::<u32>(),
        arb_pattern(),
        any::<u32>(),
        any::<bool>(),
        0.0_f32..1.0_f32,
    )
        .prop_map(
            |(
                id,
                layer_id,
                geometry,
                fill_rgba8,
                pattern,
                pattern_accent_rgba8,
                is_revealed,
                revealed_opacity,
            )| MaskingTapeEntity {
                id: TapeId(id),
                layer_id,
                geometry,
                fill_rgba8,
                pattern,
                pattern_accent_rgba8,
                is_revealed,
                revealed_opacity,
            },
        )
}

proptest! {
    #[test]
    fn proptest_random_entity_roundtrip_aabb_and_tessellation(entity in arb_entity()) {
        // Bit-exact binary round-trip
        let bytes = entity.to_bytes();
        let decoded = MaskingTapeEntity::from_bytes(&bytes);
        prop_assert_eq!(decoded, Ok(entity.clone()));

        // Effective opacity invariant
        let eff = entity.effective_opacity();
        prop_assert!(eff.is_finite() && (MIN_REVEALED_OPACITY..=1.0).contains(&eff));

        // Normalized finite AABB invariant
        let ([x0, y0], [x1, y1]) = TapeStudyController::aabb_of(&entity);
        prop_assert!(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite());
        prop_assert!(x0 <= x1 && y0 <= y1);

        // Tessellation safety: zero NaN, valid indices, strictly CCW triangles
        let mut verts = Vec::new();
        let mut indices = Vec::new();
        TapeStudyController::tessellate_tape(&entity, &mut verts, &mut indices);
        assert_valid_tape_mesh(&verts, &indices, false);
    }

    #[test]
    fn proptest_random_controller_roundtrip_and_hit_test_safety(
        entities in prop::collection::vec(arb_entity(), 0..10),
        export_include in any::<bool>(),
        query in [arb_coord(), arb_coord()],
        zoom in 0.05_f32..10.0_f32,
        random_bytes in prop::collection::vec(any::<u8>(), 0..256),
    ) {
        let mut ctrl = TapeStudyController::new();
        ctrl.export_include_tape = export_include;
        for entity in entities {
            let _ = ctrl.add_tape(entity);
        }

        // Controller binary round-trip
        let bytes = ctrl.to_bytes();
        let decoded = TapeStudyController::from_bytes(&bytes);
        prop_assert_eq!(decoded, Ok(ctrl.clone()));

        // Hit-test safety and AABB consistency
        let slop = DEFAULT_HIT_SLOP_SCREEN_PT / zoom.max(0.1);
        if let Some(hit_id) = ctrl.hit_test_at_zoom(query, zoom) {
            let hit_entity = ctrl.get(hit_id);
            prop_assert!(hit_entity.is_some());
            if let Some(entity) = hit_entity {
                let ([x0, y0], [x1, y1]) = TapeStudyController::aabb_of(entity);
                let eps = 1e-2_f32;
                prop_assert!(query[0] >= x0 - slop - eps && query[0] <= x1 + slop + eps);
                prop_assert!(query[1] >= y0 - slop - eps && query[1] <= y1 + slop + eps);
            }
        }

        // Arbitrary fuzz bytes must never panic in either decoder
        let _ = MaskingTapeEntity::from_bytes(&random_bytes);
        let _ = TapeStudyController::from_bytes(&random_bytes);
    }
}
