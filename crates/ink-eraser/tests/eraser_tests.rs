//! Integration and TDD acceptance tests for `ink-eraser` (`T-011`).
//!
//! Covers Spec 02 §5 mandatory tests, the 100k R*-Tree `< 10 µs` SLA, 5-kind lasso filtering,
//! partial clipping, affine width clamping, `EraserSplitDescriptorC` C-ABI parity, and atomic
//! layer clearing.

use core::f32::consts::FRAC_PI_2;
use std::collections::HashMap;
use std::hint::black_box;
use std::time::Instant;

use ink_contracts::{
    stroke_id_to_u64_pair, EraserSplitDescriptorC, StrokePoint, ERASER_FLAG_SPLIT_REPLACEMENT,
    ERASER_FLAG_WHOLE_REMOVED,
};
use ink_eraser::{
    apply_affine_to_stroke_points, build_eraser_capsule, effective_eraser_radius,
    index_stroke_chunks, prepare_clear_layer, signed_area_ring, slice_stroke_polygon,
    stroke_points_to_ribbon_polygon, AffineTransform2D, EntityKind, EraserConfig,
    EraserContentFilter, EraserEngine, EraserMode, IndexedEntity, LassoEngine, LassoFilterFlags,
    LassoFilterMask, LassoGeometryMode, LassoSelectionConfig, PageSpatialIndex,
    PressureEraserState, SlicedPolygonShape, AUTO_DESELECT_HINT_FLAG, MAX_AFFINE_STROKE_WIDTH_PT,
    MIN_AFFINE_STROKE_WIDTH_PT,
};

fn pt(x: f32, y: f32, width: f32) -> StrokePoint {
    StrokePoint {
        x,
        y,
        width,
        force: 0.5,
        tilt_packed: 0,
        dt_micros: 4_167,
    }
}

#[test]
fn precision_slice_splits_stroke_into_two_clean_islands() {
    let stroke_pts = [pt(0.0, 50.0, 8.0), pt(100.0, 50.0, 8.0)];
    let ribbon = stroke_points_to_ribbon_polygon(&stroke_pts)
        .expect("horizontal ribbon [0..100, y=50, w=8] should build");
    let before_area = ribbon.net_area();
    assert!((before_area - 800.0).abs() < 1.0e-2);

    // Vertical eraser sweep at x=50 with r=10 cuts a 20 pt wide gap out of the 8 pt ribbon.
    let capsule = build_eraser_capsule([50.0, 0.0], [50.0, 100.0], 10.0);
    assert_eq!(capsule.len(), 16);

    let (did_intersect, remaining) = slice_stroke_polygon(&[ribbon], &capsule);
    assert!(
        did_intersect,
        "eraser sweep must intersect horizontal stroke"
    );
    assert_eq!(
        remaining.len(),
        2,
        "must split into exactly 2 disjoint islands"
    );

    let mut total_area = 0.0_f64;
    let mut x_ranges: Vec<(f32, f32)> = Vec::with_capacity(2);
    for shape in &remaining {
        assert!(shape.is_valid(), "every surviving island must be valid");
        assert!(
            shape.holes.is_empty(),
            "straight cut should not create holes"
        );
        assert!(
            signed_area_ring(&shape.outer) > 0.0,
            "outer ring must be CCW"
        );
        total_area += shape.net_area();
        let (min_pt, max_pt) = shape.aabb().expect("island must have finite AABB");
        x_ranges.push((min_pt[0], max_pt[0]));
    }

    x_ranges.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert!(
        x_ranges[0].1 < x_ranges[1].0,
        "two islands must be strictly disjoint along X: {x_ranges:?}"
    );
    assert!((x_ranges[0].1 - 40.0).abs() < 0.25);
    assert!((x_ranges[1].0 - 60.0).abs() < 0.25);

    // Expected surviving area: (40 + 40) * 8 = 640 pt^2 (< 1% error).
    let expected_area = 640.0_f64;
    let rel_err = (total_area - expected_area).abs() / expected_area;
    assert!(
        rel_err < 0.01,
        "total area {total_area:.3} deviated from expected {expected_area:.3} by {:.3}%",
        rel_err * 100.0
    );
}

#[test]
fn precision_slice_punches_hole_in_wide_stroke() {
    let wide_pts = [pt(0.0, 50.0, 40.0), pt(100.0, 50.0, 40.0)];
    let ribbon = stroke_points_to_ribbon_polygon(&wide_pts)
        .expect("wide ribbon [0..100, y=50, w=40] should build");
    let before_area = ribbon.net_area();
    assert!((before_area - 4_000.0).abs() < 1.0e-2);

    // Degenerate circular eraser dot (p0 == p1) at the center with r=6 pt.
    let circle_eraser = build_eraser_capsule([50.0, 50.0], [50.0, 50.0], 6.0);
    assert_eq!(circle_eraser.len(), 16);
    let hole_expected_area = signed_area_ring(&circle_eraser).abs();

    let (did_intersect, remaining) = slice_stroke_polygon(&[ribbon], &circle_eraser);
    assert!(did_intersect);
    assert_eq!(
        remaining.len(),
        1,
        "punching interior hole keeps 1 outer shape"
    );

    let shape = &remaining[0];
    assert!(shape.is_valid());
    assert_eq!(shape.holes.len(), 1, "must contain exactly 1 interior hole");
    assert!(
        signed_area_ring(&shape.outer) > 0.0,
        "outer contour must be CCW"
    );
    assert!(
        signed_area_ring(&shape.holes[0]) < 0.0,
        "hole contour must be CW"
    );

    let expected_net = before_area - hole_expected_area;
    let rel_err = (shape.net_area() - expected_net).abs() / expected_net;
    assert!(
        rel_err < 0.01,
        "net area {:.3} deviated from expected {:.3} by {:.3}%",
        shape.net_area(),
        expected_net,
        rel_err * 100.0
    );
}

fn build_grid_index(count: usize) -> PageSpatialIndex {
    let cols = (count as f64).sqrt().ceil() as usize;
    let mut items = Vec::with_capacity(count);
    for i in 0..count {
        let col = (i % cols) as f32;
        let row = (i / cols) as f32;
        let x = col * 12.0;
        let y = row * 12.0;
        items.push(IndexedEntity::new(
            (i + 1) as u64,
            0,
            0,
            EntityKind::Handwriting,
            [x, y],
            [x + 6.0, y + 6.0],
        ));
    }
    PageSpatialIndex::bulk_load(items)
}

#[test]
fn rtree_10000_strokes_query_under_100us() {
    let index = build_grid_index(10_000);
    assert_eq!(index.len(), 10_000);

    let mut out = Vec::with_capacity(32);
    // Warm up caches.
    for k in 0..100u32 {
        let p = (k as f32) * 10.0;
        index.query_capsule_into([p, p], [p + 8.0, p + 4.0], 5.0, &mut out);
        black_box(&out);
    }

    let queries = 2_000u32;
    let mut total_hits = 0usize;
    let start = Instant::now();
    for k in 0..queries {
        let x = ((k * 37) % 1_180) as f32;
        let y = ((k * 53) % 1_180) as f32;
        index.query_capsule_into([x, y], [x + 8.0, y + 6.0], 5.0, &mut out);
        total_hits += out.len();
    }
    let elapsed = start.elapsed();
    black_box(total_hits);

    let avg_us = elapsed.as_secs_f64() * 1.0e6 / f64::from(queries);
    eprintln!(
        "[SLA] rtree 10k capsule query avg: {avg_us:.3} us ({queries} queries, {total_hits} total hits)"
    );
    assert!(total_hits > 0);

    #[cfg(not(debug_assertions))]
    assert!(
        avg_us < 100.0,
        "10k R*-Tree capsule query avg {avg_us:.3} us exceeded 100 us SLA"
    );
    #[cfg(debug_assertions)]
    assert!(
        avg_us < 5_000.0,
        "10k R*-Tree capsule debug sanity bound exceeded: {avg_us:.3} us"
    );
}

#[test]
fn rtree_100000_strokes_query_under_10us() {
    let index = build_grid_index(100_000);
    assert_eq!(index.len(), 100_000);

    let mut out = Vec::with_capacity(32);
    // Warm up caches.
    for k in 0..200u32 {
        let p = (k as f32) * 15.0;
        index.query_aabb_into([p, p], [p + 10.0, p + 10.0], &mut out);
        index.query_capsule_into([p, p], [p + 8.0, p + 4.0], 4.0, &mut out);
        black_box(&out);
    }

    let queries = 5_000u32;

    let mut aabb_hits = 0usize;
    let start_aabb = Instant::now();
    for k in 0..queries {
        let x = ((k * 73) % 3_750) as f32;
        let y = ((k * 97) % 3_750) as f32;
        index.query_aabb_into([x, y], [x + 10.0, y + 10.0], &mut out);
        aabb_hits += out.len();
    }
    let aabb_us = start_aabb.elapsed().as_secs_f64() * 1.0e6 / f64::from(queries);
    black_box(aabb_hits);

    let mut cap_hits = 0usize;
    let start_cap = Instant::now();
    for k in 0..queries {
        let x = ((k * 73) % 3_750) as f32;
        let y = ((k * 97) % 3_750) as f32;
        index.query_capsule_into([x, y], [x + 8.0, y + 6.0], 4.0, &mut out);
        cap_hits += out.len();
    }
    let cap_us = start_cap.elapsed().as_secs_f64() * 1.0e6 / f64::from(queries);
    black_box(cap_hits);

    eprintln!(
        "[SLA] rtree 100k AABB avg: {aabb_us:.3} us ({aabb_hits} hits), capsule avg: {cap_us:.3} us ({cap_hits} hits)"
    );
    assert!(aabb_hits > 0);
    assert!(cap_hits > 0);

    #[cfg(not(debug_assertions))]
    {
        assert!(
            aabb_us < 10.0,
            "100k R*-Tree AABB query avg {aabb_us:.3} us exceeded 10 us SLA"
        );
        assert!(
            cap_us < 10.0,
            "100k R*-Tree capsule query avg {cap_us:.3} us exceeded 10 us SLA"
        );
    }
    #[cfg(debug_assertions)]
    {
        assert!(aabb_us < 5_000.0);
        assert!(cap_us < 5_000.0);
    }
}

#[test]
fn highlighter_only_and_tape_only_isolation() {
    let base_entities = vec![
        IndexedEntity::new(1, 1, 0, EntityKind::Handwriting, [10.0, 10.0], [30.0, 30.0]),
        IndexedEntity::new(1, 1, 1, EntityKind::Handwriting, [30.0, 10.0], [50.0, 30.0]),
        IndexedEntity::new(2, 1, 0, EntityKind::Highlighter, [10.0, 10.0], [40.0, 30.0]),
        IndexedEntity::new(3, 1, 0, EntityKind::Tape, [10.0, 10.0], [40.0, 30.0]),
        IndexedEntity::new(4, 1, 0, EntityKind::TextFrame, [10.0, 10.0], [40.0, 30.0]),
        IndexedEntity::new(5, 1, 0, EntityKind::Image, [10.0, 10.0], [40.0, 30.0]),
        IndexedEntity::new(6, 2, 0, EntityKind::Handwriting, [10.0, 10.0], [40.0, 30.0]),
        IndexedEntity::new(7, 2, 0, EntityKind::Tape, [10.0, 10.0], [40.0, 30.0]),
    ];

    // 1. erase_highlighter_only: true -> ONLY highlighter (id 2) removed; pen, tape, text, image safe.
    let mut idx_hl = PageSpatialIndex::bulk_load(base_entities.clone());
    let hl_engine = EraserEngine::new(EraserConfig {
        mode: EraserMode::Stroke,
        filter: EraserContentFilter {
            erase_highlighter_only: true,
            erase_masking_tapes: true,
        },
        ..EraserConfig::default()
    });
    let removed_hl =
        hl_engine.erase_whole_stroke_capsule(&mut idx_hl, [20.0, 20.0], [25.0, 20.0], 5.0);
    assert_eq!(removed_hl, vec![2]);
    assert_eq!(idx_hl.len(), 7);

    // 2. erase_masking_tapes: false (default) -> Handwriting (1, 6) + Highlighter (2) removed; Tape (3, 7) preserved.
    let mut idx_no_tape = PageSpatialIndex::bulk_load(base_entities.clone());
    let no_tape_engine = EraserEngine::new(EraserConfig {
        mode: EraserMode::Stroke,
        filter: EraserContentFilter {
            erase_highlighter_only: false,
            erase_masking_tapes: false,
        },
        ..EraserConfig::default()
    });
    let removed_no_tape = no_tape_engine.erase_whole_stroke_capsule(
        &mut idx_no_tape,
        [20.0, 20.0],
        [25.0, 20.0],
        5.0,
    );
    assert_eq!(removed_no_tape, vec![1, 2, 6]);
    assert!(
        idx_no_tape.stroke_aabb(3).is_some(),
        "tape 3 must remain protected"
    );
    assert!(
        idx_no_tape.stroke_aabb(7).is_some(),
        "tape 7 must remain protected"
    );
    assert!(
        idx_no_tape.stroke_aabb(4).is_some(),
        "text frame must remain protected"
    );
    assert!(
        idx_no_tape.stroke_aabb(5).is_some(),
        "image must remain protected"
    );

    // 3. erase_masking_tapes: true -> Tapes (3, 7) also erased; TextFrame (4) & Image (5) still protected.
    let mut idx_with_tape = PageSpatialIndex::bulk_load(base_entities.clone());
    let with_tape_engine = EraserEngine::new(EraserConfig {
        mode: EraserMode::Stroke,
        filter: EraserContentFilter {
            erase_highlighter_only: false,
            erase_masking_tapes: true,
        },
        ..EraserConfig::default()
    });
    let removed_with_tape = with_tape_engine.erase_whole_stroke_capsule(
        &mut idx_with_tape,
        [20.0, 20.0],
        [25.0, 20.0],
        5.0,
    );
    assert_eq!(removed_with_tape, vec![1, 2, 3, 6, 7]);
    assert_eq!(idx_with_tape.len(), 2);

    // 4. prepare_clear_layer isolation & atomicity on layer 1.
    let mut idx_clear = PageSpatialIndex::bulk_load(base_entities);
    let payload_no_tapes = prepare_clear_layer(&mut idx_clear, 1, false);
    assert_eq!(payload_no_tapes.layer_id, 1);
    assert_eq!(payload_no_tapes.removed_stroke_ids, vec![1, 2]);
    assert_eq!(payload_no_tapes.removed_tape_ids.len(), 0);
    // Remaining: layer 1 Tape(3), TextFrame(4), Image(5), layer 2 Handwriting(6), Tape(7).
    assert_eq!(idx_clear.len(), 5);
    assert!(idx_clear.stroke_aabb(3).is_some());
    assert!(idx_clear.stroke_aabb(6).is_some());

    let payload_tapes = prepare_clear_layer(&mut idx_clear, 1, true);
    assert_eq!(payload_tapes.layer_id, 1);
    assert_eq!(payload_tapes.removed_stroke_ids.len(), 0);
    assert_eq!(payload_tapes.removed_tape_ids, vec![3]);
    // Remaining: layer 1 TextFrame(4), Image(5), layer 2 Handwriting(6), Tape(7).
    assert_eq!(idx_clear.len(), 4);
    assert!(idx_clear.stroke_aabb(4).is_some());
    assert!(idx_clear.stroke_aabb(5).is_some());
    assert!(idx_clear.stroke_aabb(6).is_some());
    assert!(idx_clear.stroke_aabb(7).is_some());
}

#[test]
fn lasso_affine_width_clamp_and_rotation_roundtrip() {
    // 1. Aggressive shrink (0.01x) never drops width below 2.0 pt.
    let mut shrink_pts = [
        pt(10.0, 20.0, 8.0),
        pt(30.0, 40.0, 1.5),
        pt(50.0, 60.0, 2.0),
    ];
    let shrink_tf = AffineTransform2D {
        scale: [0.01, 0.01],
        ..AffineTransform2D::identity()
    };
    apply_affine_to_stroke_points(&mut shrink_pts, shrink_tf);
    for p in &shrink_pts {
        assert!(
            p.width >= MIN_AFFINE_STROKE_WIDTH_PT,
            "shrunk width {} fell below 2.0 pt",
            p.width
        );
    }
    assert!((shrink_pts[0].width - 2.06).abs() < 1e-4);
    assert!((shrink_pts[1].width - 2.0).abs() < 1e-6);

    // 2. Aggressive enlarge (500x) clamps at 252.0 pt unless allow_exceed_max_width is true.
    let mut clamped_pts = [pt(10.0, 20.0, 8.0)];
    let clamp_tf = AffineTransform2D {
        scale: [500.0, 500.0],
        allow_exceed_max_width: false,
        ..AffineTransform2D::identity()
    };
    apply_affine_to_stroke_points(&mut clamped_pts, clamp_tf);
    assert!((clamped_pts[0].width - MAX_AFFINE_STROKE_WIDTH_PT).abs() < 1e-6);

    let mut unclamped_pts = [pt(10.0, 20.0, 8.0)];
    let free_tf = AffineTransform2D {
        scale: [500.0, 500.0],
        allow_exceed_max_width: true,
        ..AffineTransform2D::identity()
    };
    apply_affine_to_stroke_points(&mut unclamped_pts, free_tf);
    assert!(unclamped_pts[0].width > MAX_AFFINE_STROKE_WIDTH_PT);
    assert!((unclamped_pts[0].width - 3_002.0).abs() < 1e-3);

    // 3. +90 deg followed by -90 deg round-trip around pivot returns within < 1e-4 pt.
    let original = [
        pt(12.5, 44.25, 6.0),
        pt(120.75, 88.5, 14.0),
        pt(-33.0, 210.0, 3.5),
    ];
    let mut rotated = original;
    let rot_pos = AffineTransform2D {
        pivot: [50.0, 75.0],
        angle_rad: FRAC_PI_2,
        ..AffineTransform2D::identity()
    };
    let rot_neg = AffineTransform2D {
        pivot: [50.0, 75.0],
        angle_rad: -FRAC_PI_2,
        ..AffineTransform2D::identity()
    };
    apply_affine_to_stroke_points(&mut rotated, rot_pos);
    apply_affine_to_stroke_points(&mut rotated, rot_neg);
    for (orig, back) in original.iter().zip(rotated.iter()) {
        assert!(
            (orig.x - back.x).abs() < 1e-4,
            "x drift: {} vs {}",
            orig.x,
            back.x
        );
        assert!(
            (orig.y - back.y).abs() < 1e-4,
            "y drift: {} vs {}",
            orig.y,
            back.y
        );
        assert!((orig.width - back.width).abs() < 1e-5);
    }

    // 4. to_contract_affine2d() exact 2x3 matrix parity with apply_affine_to_stroke_points().
    let full_tf = AffineTransform2D {
        pivot: [42.0, 18.0],
        translate: [15.5, -9.25],
        scale: [1.35, 0.75],
        angle_rad: 0.65,
        allow_exceed_max_width: false,
    };
    let mat = full_tf.to_contract_affine2d();
    let mut check_pts = original;
    apply_affine_to_stroke_points(&mut check_pts, full_tf);
    for (orig, moved) in original.iter().zip(check_pts.iter()) {
        let mx = mat.a * orig.x + mat.b * orig.y + mat.tx;
        let my = mat.c * orig.x + mat.d * orig.y + mat.ty;
        assert!((moved.x - mx).abs() < 1e-4, "matrix x parity mismatch");
        assert!((moved.y - my).abs() < 1e-4, "matrix y parity mismatch");
    }

    // 5. Non-finite transform parameters safely produce identity & no-op.
    let nan_tf = AffineTransform2D {
        angle_rad: f32::NAN,
        ..AffineTransform2D::identity()
    };
    let id_mat = nan_tf.to_contract_affine2d();
    assert_eq!(id_mat.a, 1.0);
    assert_eq!(id_mat.d, 1.0);
    assert_eq!(id_mat.tx, 0.0);
    let mut untouched = original;
    apply_affine_to_stroke_points(&mut untouched, nan_tf);
    assert_eq!(untouched, original);
}

#[allow(clippy::too_many_lines)]
#[test]
fn lasso_5_type_filter_mask_freehand_boxed_and_partial_clip() {
    let pen_pts = vec![pt(10.0, 20.0, 4.0), pt(30.0, 20.0, 4.0)];
    let marker_pts = vec![pt(10.0, 25.0, 10.0), pt(30.0, 25.0, 10.0)];
    let notch_pts = vec![pt(45.0, 65.0, 4.0), pt(55.0, 65.0, 4.0)];
    let clip_pts = vec![pt(0.0, 150.0, 8.0), pt(100.0, 150.0, 8.0)];

    let mut stroke_map: HashMap<u64, Vec<StrokePoint>> = HashMap::new();
    stroke_map.insert(1, pen_pts.clone());
    stroke_map.insert(2, marker_pts.clone());
    stroke_map.insert(6, notch_pts.clone());
    stroke_map.insert(7, clip_pts.clone());

    let mut entities = Vec::new();
    entities.extend(index_stroke_chunks(1, 0, EntityKind::Handwriting, &pen_pts));
    entities.extend(index_stroke_chunks(
        2,
        0,
        EntityKind::Highlighter,
        &marker_pts,
    ));
    entities.push(IndexedEntity::new(
        3,
        0,
        0,
        EntityKind::Image,
        [10.0, 15.0],
        [30.0, 30.0],
    ));
    entities.push(IndexedEntity::new(
        4,
        0,
        0,
        EntityKind::TextFrame,
        [10.0, 15.0],
        [30.0, 30.0],
    ));
    entities.push(IndexedEntity::new(
        5,
        0,
        0,
        EntityKind::Tape,
        [10.0, 15.0],
        [30.0, 30.0],
    ));
    entities.extend(index_stroke_chunks(
        6,
        0,
        EntityKind::Handwriting,
        &notch_pts,
    ));
    entities.extend(index_stroke_chunks(
        7,
        0,
        EntityKind::Handwriting,
        &clip_pts,
    ));

    let index = PageSpatialIndex::bulk_load(entities);
    let lookup = |id: u64| stroke_map.get(&id).map(Vec::as_slice);

    // 1. Verify exact 5-type isolation in boxed mode.
    let single_masks = [
        (LassoFilterFlags::HANDWRITING, vec![1]),
        (LassoFilterFlags::HIGHLIGHTER, vec![2]),
        (LassoFilterFlags::IMAGES, vec![3]),
        (LassoFilterFlags::TEXT_BOXES, vec![4]),
        (LassoFilterFlags::MASKING_TAPES, vec![5]),
    ];
    for (flag, expected_ids) in single_masks {
        let mask = LassoFilterMask::from_flags(flag);
        assert_eq!(mask.to_flags(), flag);
        // Pass inverted box corners to also verify automatic min <= max normalization.
        let res = LassoEngine::select_boxed(&index, [35.0, 35.0], [5.0, 5.0], mask, lookup);
        assert_eq!(res.selected_ids, expected_ids, "filter {flag:?} mismatch");
    }

    // 2. Concave U-shaped freehand polygon excludes stroke 6 sitting inside the notch,
    //    whereas Boxed mode over the same vertices selects stroke 6.
    let u_poly = [
        [0.0, 0.0],
        [100.0, 0.0],
        [100.0, 100.0],
        [70.0, 100.0],
        [70.0, 40.0],
        [30.0, 40.0],
        [30.0, 100.0],
        [0.0, 100.0],
    ];
    let hw_only = LassoFilterMask::from_flags(LassoFilterFlags::HANDWRITING);
    let freehand_res = LassoEngine::select_entities(
        &index,
        &u_poly,
        LassoSelectionConfig {
            geometry: LassoGeometryMode::Freehand,
            filter: hw_only,
            partial_clip: false,
        },
        lookup,
    );
    assert_eq!(freehand_res.selected_ids, vec![1]);

    let boxed_res = LassoEngine::select_entities(
        &index,
        &u_poly,
        LassoSelectionConfig {
            geometry: LassoGeometryMode::Boxed,
            filter: hw_only,
            partial_clip: false,
        },
        lookup,
    );
    assert_eq!(boxed_res.selected_ids, vec![1, 6]);

    // 3. Partial clip splits stroke 7 ([0..100, y=150, w=8]) at x=40 into inside [40..100] & outside [0..40].
    let clip_box = [[40.0, 120.0], [120.0, 120.0], [120.0, 180.0], [40.0, 180.0]];
    let partial_res = LassoEngine::select_and_clip_partial(
        &index,
        &clip_box,
        LassoSelectionConfig {
            geometry: LassoGeometryMode::Freehand,
            filter: hw_only,
            partial_clip: false, // select_and_clip_partial forces partial_clip = true
        },
        lookup,
    );
    assert_eq!(partial_res.selected_ids, vec![7]);
    assert_eq!(partial_res.clipped_strokes.len(), 1);
    let clip = &partial_res.clipped_strokes[0];
    assert_eq!(clip.stroke_id, 7);
    assert_ne!(clip.inside_shapes.len(), 0);
    assert_ne!(clip.outside_shapes.len(), 0);

    let inside_area: f64 = clip
        .inside_shapes
        .iter()
        .map(SlicedPolygonShape::net_area)
        .sum();
    let outside_area: f64 = clip
        .outside_shapes
        .iter()
        .map(SlicedPolygonShape::net_area)
        .sum();
    assert!(((inside_area - 480.0).abs() / 480.0) < 0.01);
    assert!(((outside_area - 320.0).abs() / 320.0) < 0.01);
}

#[test]
fn split_stroke_result_c_abi_descriptors_and_pressure_radius() {
    // 1. AUTO_DESELECT_HINT bit 12 parity with CONTRACTS.md §2.5.
    assert_eq!(AUTO_DESELECT_HINT_FLAG, 1u32 << 12);

    // 2. Pressure-modulated eraser radius formula: r_base * clamp(0.60 + 0.90 * f, 0.50, 1.60).
    assert!((effective_eraser_radius(10.0, 0.0) - 6.0).abs() < 1e-5);
    assert!((effective_eraser_radius(10.0, 0.5) - 10.5).abs() < 1e-5);
    assert!((effective_eraser_radius(10.0, 1.0) - 15.0).abs() < 1e-5);
    assert!((effective_eraser_radius(10.0, 2.0) - 16.0).abs() < 1e-5);
    assert!((effective_eraser_radius(10.0, -1.0) - 5.0).abs() < 1e-5);
    assert!((effective_eraser_radius(10.0, f32::NAN) - 10.0).abs() < 1e-5);
    assert_eq!(effective_eraser_radius(0.0, 0.5), 0.0);
    assert_eq!(effective_eraser_radius(f32::NAN, 0.5), 0.0);

    let cfg = EraserConfig {
        mode: EraserMode::Precision,
        radius_pt: 12.0,
        filter: EraserContentFilter::default(),
        auto_deselect_after_use: true,
        pressure_sensitive: true,
    };
    let mut state = PressureEraserState::new(cfg);
    state.begin([50.0, 0.0], 0.0);
    assert!((state.current_radius_pt() - 7.2).abs() < 1e-4);
    let (p0, p1, r_eff) = state
        .move_to([50.0, 100.0], 1.0)
        .expect("active gesture move should yield capsule");
    assert_eq!(p0, [50.0, 0.0]);
    assert_eq!(p1, [50.0, 100.0]);
    assert!((r_eff - 18.0).abs() < 1e-4);
    assert!(
        state.end(),
        "end() must return auto_deselect_after_use hint"
    );

    // 3. EraserSplitDescriptorC export for both split replacement & whole-removed outcomes.
    let stroke_pts = vec![pt(0.0, 50.0, 6.0), pt(100.0, 50.0, 6.0)];
    let index = PageSpatialIndex::bulk_load(index_stroke_chunks(
        77,
        5,
        EntityKind::Handwriting,
        &stroke_pts,
    ));
    let engine = EraserEngine::new(cfg);

    let mut next_id = 500_u64;
    let split_results = engine.erase_precision_stroke_points(
        &index,
        [50.0, 0.0],
        [50.0, 100.0],
        10.0,
        |id| (id == 77).then(|| stroke_pts.clone()),
        || {
            let id = next_id;
            next_id += 1;
            id
        },
    );
    assert_eq!(split_results.len(), 1);
    assert!(!split_results[0].whole_removed);
    assert_eq!(split_results[0].replacement_strokes.len(), 2);

    let mut descriptors: Vec<EraserSplitDescriptorC> = Vec::new();
    let mut flat_points: Vec<StrokePoint> = Vec::new();
    split_results[0].to_c_descriptors(&mut descriptors, &mut flat_points);

    let (exp_rem_lo, exp_rem_hi) = stroke_id_to_u64_pair(77u128.to_be_bytes());
    assert_eq!(descriptors.len(), 2);
    assert_eq!(descriptors[0].removed_id_lo, exp_rem_lo);
    assert_eq!(descriptors[0].removed_id_hi, exp_rem_hi);
    assert_eq!(descriptors[0].replacement_id_lo, 500);
    assert_eq!(descriptors[0].replacement_id_hi, 0);
    assert_eq!(descriptors[0].first_point_offset, 0);
    assert!(descriptors[0].point_count >= 2);
    assert_eq!(descriptors[0].flags, ERASER_FLAG_SPLIT_REPLACEMENT);
    assert_eq!(descriptors[0].reserved, 0);

    assert_eq!(descriptors[1].replacement_id_lo, 501);
    assert_eq!(
        descriptors[1].first_point_offset,
        descriptors[0].point_count
    );
    assert!(descriptors[1].point_count >= 2);
    assert_eq!(descriptors[1].flags, ERASER_FLAG_SPLIT_REPLACEMENT);
    assert_eq!(
        flat_points.len(),
        (descriptors[0].point_count + descriptors[1].point_count) as usize
    );

    // Whole-removed case (huge eraser swallows the entire stroke).
    let whole_results = engine.erase_precision_stroke_points(
        &index,
        [50.0, 50.0],
        [50.0, 50.0],
        120.0,
        |id| (id == 77).then(|| stroke_pts.clone()),
        || 9_999,
    );
    assert_eq!(whole_results.len(), 1);
    assert!(whole_results[0].whole_removed);

    let mut whole_descs = Vec::new();
    let mut whole_pts = Vec::new();
    whole_results[0].to_c_descriptors(&mut whole_descs, &mut whole_pts);
    assert_eq!(whole_descs.len(), 1);
    assert_eq!(whole_descs[0].removed_id_lo, exp_rem_lo);
    assert_eq!(whole_descs[0].removed_id_hi, exp_rem_hi);
    assert_eq!(whole_descs[0].replacement_id_lo, 0);
    assert_eq!(whole_descs[0].replacement_id_hi, 0);
    assert_eq!(whole_descs[0].first_point_offset, 0);
    assert_eq!(whole_descs[0].point_count, 0);
    assert_eq!(whole_descs[0].flags, ERASER_FLAG_WHOLE_REMOVED);
    assert_eq!(whole_pts.len(), 0);
}
