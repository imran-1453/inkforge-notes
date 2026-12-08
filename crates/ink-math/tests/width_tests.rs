//! Integration and property tests for `T-003`: delayed real-force reconciliation,
//! 4-source dynamic width, dual nib physics, `growIn` tapering, `chunkSize = 48` chunking,
//! pre-baked 24 B `StrokePoint` parity, and `85° / 75°` cone-angle protection.

use core::mem::{align_of, size_of};

use proptest::prelude::*;

use ink_math::clean::{CLEAN_FLAG_FROZEN, CLEAN_FLAG_PENDING_FORCE};
use ink_math::width::{
    back_adjust_tail, clamp_radius_cone, compute_target_width_pt, effective_nib_angle_rad,
    force_multiplier, grow_in_factor, nib_multiplier, pack_tilt, segment_distance,
    synthetic_finger_force, unpack_tilt, WidthEvalInput, WidthSampleMeta, WidthStage,
    WidthUpdateOutcome, DEFAULT_BACK_ADJUST_EPS, DEFAULT_CONE_BACKWARD_DEG,
    DEFAULT_CONE_FORWARD_DEG,
};
use ink_math::{
    force_update_flags, touch_flags, BrushConfigC, CleanSample, ForceUpdate, InkPipelineOptions,
    LiveStrokePipeline, NibRule, RawTouchSample, StrokePoint, TouchInputKind, TouchPhase,
    WidthOptions, WidthSource, PRESET_CALM, PRESET_EXPRESSIVE, PRESET_MEDIUM,
};

fn make_clean_sample(x: f32, y: f32, vx: f32, vy: f32, force: f32) -> CleanSample {
    CleanSample {
        x,
        y,
        vx,
        vy,
        force,
        radius: 0.0,
        altitude: 1.2,
        azimuth: 0.4,
        roll_angle: 0.0,
        flags: 0,
    }
}

#[test]
fn three_point_force_curve_exact() {
    let opts = WidthOptions::default();

    let m0 = force_multiplier(0.0, &opts);
    let m_avg = force_multiplier(0.25, &opts);
    let m_full = force_multiplier(1.0, &opts);

    assert!((m0 - 0.40).abs() < 1e-6, "M_f(0.0) expected 0.40, got {m0}");
    assert!(
        (m_avg - 1.00).abs() < 1e-6,
        "M_f(0.25) expected 1.00, got {m_avg}"
    );
    assert!(
        (m_full - 2.02).abs() < 1e-6,
        "M_f(1.0) expected 2.02, got {m_full}"
    );

    // Presets also satisfy the exact 3-point curve through (0, min), (0.25, 1.0), (1.0, max).
    for preset in [PRESET_CALM, PRESET_MEDIUM, PRESET_EXPRESSIVE] {
        let p_opts = WidthOptions {
            min_width_ratio: preset.min_width_ratio,
            max_width_ratio: preset.max_width_ratio,
            ..opts
        };
        assert!((force_multiplier(0.0, &p_opts) - preset.min_width_ratio).abs() < 1e-6);
        assert!((force_multiplier(0.25, &p_opts) - 1.00).abs() < 1e-6);
        assert!((force_multiplier(1.0, &p_opts) - preset.max_width_ratio).abs() < 1e-6);
    }
}

#[test]
fn delayed_force_reconciliation_within_120ms() {
    let opts = WidthOptions {
        source: WidthSource::Force,
        waits_for_real_force: true,
        real_force_wait_s: 0.120,
        ..WidthOptions::default()
    };
    let mut stage = WidthStage::new(opts);

    // t = 0 ms: estimated force = 0.333, awaiting delayed Apple Pencil real force.
    let s0 = make_clean_sample(0.0, 0.0, 100.0, 0.0, 0.333);
    let seq0 = stage.push_sample(
        s0,
        WidthSampleMeta {
            timestamp_s: 0.0,
            estimation_update_index: 1001,
            awaits_force: true,
            ..WidthSampleMeta::default()
        },
    );
    assert_eq!(seq0, 0);
    let width_before = stage
        .get_stroke_point(0)
        .expect("sample 0 must exist")
        .width;

    // t = 65 ms (< 120 ms): push subsequent sample; sample 0 must STILL be unfrozen!
    let _ = stage.push_sample(
        make_clean_sample(20.0, 0.0, 100.0, 0.0, 0.333),
        WidthSampleMeta {
            timestamp_s: 0.065,
            clean_frozen: true,
            ..WidthSampleMeta::default()
        },
    );
    assert_eq!(
        stage.frozen_point_count(),
        0,
        "sample 0 awaiting force must not freeze before 120 ms"
    );

    // 65 ms later: real force = 2.5 / 4.1667 arrives via ForceUpdate.
    let real_force = (2.5_f64 / 4.1667_f64) as f32;
    let outcome = stage
        .apply_force_update(ForceUpdate {
            estimation_update_index: 1001,
            real_force,
            real_altitude: 1.1,
            real_azimuth: 0.3,
            update_flags: force_update_flags::FORCE_FINAL,
        })
        .expect("valid force update must succeed");
    assert_eq!(
        outcome,
        WidthUpdateOutcome::Reconciled {
            sample_seq_id: 0,
            dirty_from: 0,
        }
    );

    let pt0_after = stage
        .get_stroke_point(0)
        .expect("sample 0 must remain present");
    assert!(
        pt0_after.width > width_before,
        "reconciled higher real force must increase width ({width_before} -> {})",
        pt0_after.width
    );
    let expected_w0 =
        (opts.base_pen_width_pt * force_multiplier(f64::from(real_force), &opts)) as f32;
    assert!(
        (pt0_after.width - expected_w0).abs() < 1e-4,
        "reconciled width {} should match force curve {expected_w0}",
        pt0_after.width
    );
    assert_eq!(stage.metrics().resolved_updates, 1);
    assert_eq!(stage.metrics().late_updates_dropped, 0);

    // t = 130 ms: push new samples -> sample 0 must now be frozen.
    let _ = stage.push_sample(
        make_clean_sample(40.0, 0.0, 100.0, 0.0, 0.5),
        WidthSampleMeta {
            timestamp_s: 0.130,
            ..WidthSampleMeta::default()
        },
    );
    assert!(
        stage.frozen_point_count() >= 1,
        "sample 0 must freeze once resolved and past lookahead (130 ms)"
    );
    assert_ne!(
        stage
            .get_clean_sample(0)
            .expect("sample 0 must exist")
            .flags
            & CLEAN_FLAG_FROZEN,
        0
    );
}

#[test]
fn late_force_update_after_freeze_counted_not_panicked() {
    let opts = WidthOptions {
        source: WidthSource::Force,
        waits_for_real_force: true,
        real_force_wait_s: 0.120,
        ..WidthOptions::default()
    };
    let mut stage = WidthStage::new(opts);

    // Sample 0 arrives at t = 0 ms awaiting delayed force (index = 55).
    let _ = stage.push_sample(
        make_clean_sample(0.0, 0.0, 100.0, 0.0, 0.25),
        WidthSampleMeta {
            timestamp_s: 0.0,
            estimation_update_index: 55,
            awaits_force: true,
            ..WidthSampleMeta::default()
        },
    );

    // Advance past 150 ms so sample 0 crosses the 120 ms realForceWait barrier and freezes.
    for step in 1_u32..=40 {
        let t = f64::from(step) * 0.004; // reaches 0.160 s = 160 ms
        let _ = stage.push_sample(
            make_clean_sample(f32::from(step as u16) * 2.0, 0.0, 100.0, 0.0, 0.25),
            WidthSampleMeta {
                timestamp_s: t,
                ..WidthSampleMeta::default()
            },
        );
    }

    assert!(
        stage.frozen_point_count() >= 1,
        "sample 0 must be frozen after 150 ms"
    );
    let frozen_pt_before = *stage
        .get_stroke_point(0)
        .expect("frozen sample 0 must exist");

    // Late ForceUpdate arrives at >150 ms -> must drop cleanly, increment counter, never mutate frozen point.
    let outcome = stage
        .apply_force_update(ForceUpdate {
            estimation_update_index: 55,
            real_force: 1.0,
            real_altitude: 0.5,
            real_azimuth: 1.0,
            update_flags: force_update_flags::FORCE_FINAL,
        })
        .expect("late update must return Ok(LateDropped), never Err or panic");

    assert_eq!(
        outcome,
        WidthUpdateOutcome::LateDropped { sample_seq_id: 0 }
    );
    assert_eq!(stage.metrics().late_updates_dropped, 1);
    assert_eq!(stage.metrics().resolved_updates, 0);

    let frozen_pt_after = *stage
        .get_stroke_point(0)
        .expect("frozen sample 0 must still exist");
    assert_eq!(
        frozen_pt_before, frozen_pt_after,
        "late force update must never mutate an already-frozen point"
    );
}

#[test]
fn broad_edge_and_roll_angle() {
    let opts = WidthOptions {
        base_pen_width_pt: 4.0,
        source: WidthSource::Nib,
        nib_rule: NibRule::BroadEdge,
        nib_angle_deg: 0.0,
        nib_thin_ratio: 0.60,
        use_roll_angle: true,
        ..WidthOptions::default()
    };

    let roll_45 = 45.0_f64.to_radians();
    let eff_nib = effective_nib_angle_rad(&opts, roll_45, true);
    assert!((eff_nib - roll_45).abs() < 1e-12);

    // Direct nib_multiplier verification: 45° & 225° -> max, 135° -> min (0.6x ratio).
    let m45 = nib_multiplier(45.0_f64.to_radians(), eff_nib, opts.nib_rule, 0.60);
    let m225 = nib_multiplier(225.0_f64.to_radians(), eff_nib, opts.nib_rule, 0.60);
    let m135 = nib_multiplier(135.0_f64.to_radians(), eff_nib, opts.nib_rule, 0.60);

    assert!((m45 - m225).abs() < 1e-12);
    assert!(m45 > m135);
    assert!(((m135 / m45) - 0.60).abs() < 1e-12);

    // Full target-width verification through compute_target_width_pt.
    let eval = |dir_deg: f64| {
        compute_target_width_pt(
            &WidthEvalInput {
                direction_rad: dir_deg.to_radians(),
                roll_angle_rad: roll_45,
                has_roll: true,
                ..WidthEvalInput::default()
            },
            &opts,
        )
    };
    let w45 = eval(45.0);
    let w225 = eval(225.0);
    let w135 = eval(135.0);
    assert!((w45 - w225).abs() < 1e-12);
    assert!(((w135 / w45) - 0.60).abs() < 1e-9);
}

#[test]
fn cone_guard_85_75_prevents_circle_containment() {
    let cot85 = 1.0 / DEFAULT_CONE_FORWARD_DEG.to_radians().tan();
    let cot75 = 1.0 / DEFAULT_CONE_BACKWARD_DEG.to_radians().tan();

    // 1. Forward 85° cone guard on sudden jump d = 1.0 pt, r0 = 0.5 -> r1 = 5.0 pt.
    let d = 1.0;
    let r0 = 0.5;
    let r1_clamped = clamp_radius_cone(r0, 5.0, d, DEFAULT_CONE_FORWARD_DEG, 0.25);
    assert!(
        (r1_clamped - r0).abs() <= d * cot85 + 1e-5,
        "forward 85° guard failed: |{r1_clamped} - {r0}| > {}",
        d * cot85 + 1e-5
    );
    assert!(r1_clamped >= 0.25);

    // 2. Backward 75° pen-lift tail adjustment (direct & via WidthStage::finish_with_tip_radius).
    let r_floor = 0.40;
    let frozen_count = 4;
    let positions: Vec<(f64, f64)> = (0..16).map(|i| (f64::from(i), 0.0)).collect();
    let mut radii = vec![2.5; 16];
    radii[15] = r_floor;

    let dirty_from = back_adjust_tail(
        &mut radii,
        &positions,
        frozen_count,
        DEFAULT_CONE_BACKWARD_DEG,
        DEFAULT_BACK_ADJUST_EPS,
        r_floor,
    );
    assert!(dirty_from >= frozen_count);
    for &r in &radii[..frozen_count] {
        assert!(
            (r - 2.5).abs() < 1e-12,
            "frozen radii must never be mutated"
        );
    }
    for k in frozen_count..(radii.len() - 1) {
        let seg_d = segment_distance(positions[k], positions[k + 1]);
        assert!(
            (radii[k] - radii[k + 1]).abs() <= seg_d * cot75 + DEFAULT_BACK_ADJUST_EPS,
            "pair ({k}, {}) violated 75° cone guard",
            k + 1
        );
        assert!(radii[k] >= r_floor);
    }

    // 3. End-to-end through WidthStage::finish_with_tip_radius.
    let opts = WidthOptions {
        base_pen_width_pt: 2.5,
        source: WidthSource::Force,
        waits_for_real_force: false,
        ..WidthOptions::default()
    };
    let mut stage = WidthStage::new(opts);
    for i in 0_u32..12 {
        let _ = stage.push_sample(
            make_clean_sample(f32::from(i as u16) * 2.0, 0.0, 100.0, 0.0, 1.0),
            WidthSampleMeta {
                timestamp_s: f64::from(i) * 0.004,
                ..WidthSampleMeta::default()
            },
        );
    }
    let frozen_before = stage.frozen_point_count();
    let frozen_radii_before: Vec<f64> = stage.radii()[..frozen_before].to_vec();

    let stage_r_floor = 0.5 * opts.min_width_ratio * opts.base_pen_width_pt;
    let finish = stage.finish_with_tip_radius(stage_r_floor);
    assert_eq!(finish.frozen_point_count, 12);
    assert_eq!(
        &stage.radii()[..frozen_before],
        frozen_radii_before.as_slice()
    );

    let final_radii = stage.radii();
    for k in frozen_before..(final_radii.len() - 1) {
        let d_k = 2.0;
        assert!(
            (final_radii[k] - final_radii[k + 1]).abs() <= d_k * cot75 + DEFAULT_BACK_ADJUST_EPS,
            "WidthStage tail pair ({k}, {}) violated 75° cone guard",
            k + 1
        );
        assert!(final_radii[k] >= stage_r_floor - 1e-12);
    }
}

#[test]
fn finger_synthetic_force_curve() {
    let opts = WidthOptions::default();

    assert!((synthetic_finger_force(0.0, &opts) - 0.45).abs() < 1e-12);
    assert!((synthetic_finger_force(700.0, &opts) - 0.30).abs() < 1e-12);
    assert!((synthetic_finger_force(1400.0, &opts) - 0.15).abs() < 1e-12);
    assert!((synthetic_finger_force(2800.0, &opts) - 0.15).abs() < 1e-12);

    // End-to-end through WidthStage with TouchInputKind::Finger:
    // slow finger stroke must produce wider stroke than fast finger stroke.
    let mut slow_stage = WidthStage::new(WidthOptions {
        source: WidthSource::Force,
        ..opts
    });
    let mut fast_stage = WidthStage::new(WidthOptions {
        source: WidthSource::Force,
        ..opts
    });

    let _ = slow_stage.push_sample(
        make_clean_sample(0.0, 0.0, 0.0, 0.0, 0.0),
        WidthSampleMeta {
            timestamp_s: 0.0,
            input_kind: TouchInputKind::Finger,
            max_force: 0.0,
            ..WidthSampleMeta::default()
        },
    );
    let _ = fast_stage.push_sample(
        make_clean_sample(0.0, 0.0, 1400.0, 0.0, 0.0),
        WidthSampleMeta {
            timestamp_s: 0.0,
            input_kind: TouchInputKind::Finger,
            max_force: 0.0,
            ..WidthSampleMeta::default()
        },
    );

    let pt_slow = slow_stage.get_stroke_point(0).expect("slow finger point");
    let pt_fast = fast_stage.get_stroke_point(0).expect("fast finger point");
    assert!((f64::from(pt_slow.force) - 0.45).abs() < 1e-6);
    assert!((f64::from(pt_fast.force) - 0.15).abs() < 1e-6);
    assert!(pt_slow.width > pt_fast.width);
}

#[test]
fn grow_in_tapering_ramps_smoothly_in_speed_mode() {
    let opts = WidthOptions {
        base_pen_width_pt: 2.5,
        source: WidthSource::Speed,
        grow_in_start: 0.45,
        grow_in_length_mult: 1.20, // ramp length = 3.0 pt
        ..WidthOptions::default()
    };

    assert!((grow_in_factor(0.0, &opts) - 0.45).abs() < 1e-12);
    assert!((grow_in_factor(1.5, &opts) - 0.725).abs() < 1e-12);
    assert!((grow_in_factor(3.0, &opts) - 1.00).abs() < 1e-12);

    // Through WidthStage at constant nominal speed (390 pt/s -> M_v = 1.0):
    // point 0 starts at 0.45 * 2.5 = 1.125 pt, and grows smoothly as arc length passes 3.0 pt.
    let mut stage = WidthStage::new(opts);
    for i in 0_u32..25 {
        let _ = stage.push_sample(
            make_clean_sample(f32::from(i as u16) * 1.0, 0.0, 390.0, 0.0, 0.25),
            WidthSampleMeta {
                timestamp_s: f64::from(i) / 240.0,
                ..WidthSampleMeta::default()
            },
        );
    }

    let w_start = stage.get_stroke_point(0).expect("pt 0").width;
    let w_end = stage.get_stroke_point(24).expect("pt 24").width;
    assert!((f64::from(w_start) - 1.125).abs() < 1e-4);
    assert!(
        w_end > w_start + 1.0,
        "growIn width must ramp up from {w_start} toward 2.5 pt, got {w_end}"
    );
}

#[test]
fn chunk_size_48_freeze_boundary_and_immutable_chunks() {
    let opts = WidthOptions {
        chunk_size: 48,
        waits_for_real_force: true,
        real_force_wait_s: 0.120,
        ..WidthOptions::default()
    };
    let mut stage = WidthStage::new(opts);

    let mut emitted_chunks: Vec<(usize, usize, Vec<StrokePoint>)> = Vec::new();
    let total_samples = 120_usize;

    for i in 0..total_samples {
        let t = (i as f64) / 240.0; // 120 samples = 500 ms
        let _ = stage.push_sample(
            make_clean_sample(i as f32 * 2.0, 0.0, 200.0, 0.0, 0.3),
            WidthSampleMeta {
                timestamp_s: t,
                estimation_update_index: if i == 0 { 999 } else { 0 },
                awaits_force: i == 0,
                ..WidthSampleMeta::default()
            },
        );

        while let Some(chunk) = stage.pop_frozen_chunk() {
            assert_eq!(chunk.range.len, 48);
            assert_eq!(chunk.points.len(), 48);
            emitted_chunks.push((
                chunk.range.start_seq,
                chunk.range.len,
                chunk.points.to_vec(),
            ));
        }
    }

    // By 500 ms, at least 1 full 48-point chunk (and likely 2: 0..48, 48..96) must have emitted.
    assert!(
        emitted_chunks.len() >= 2,
        "expected >= 2 finalized 48-point chunks across 500 ms, got {}",
        emitted_chunks.len()
    );
    assert_eq!(emitted_chunks[0].0, 0);
    assert_eq!(emitted_chunks[0].1, 48);
    assert_eq!(emitted_chunks[1].0, 48);
    assert_eq!(emitted_chunks[1].1, 48);

    // Late update targeting sample 0 (inside already-emitted chunk 0) must be dropped without mutating!
    let late = stage
        .apply_force_update(ForceUpdate {
            estimation_update_index: 999,
            real_force: 1.0,
            real_altitude: 1.0,
            real_azimuth: 0.0,
            update_flags: force_update_flags::FORCE_FINAL,
        })
        .expect("late update must not fail");
    assert_eq!(late, WidthUpdateOutcome::LateDropped { sample_seq_id: 0 });
    assert_eq!(stage.metrics().late_updates_dropped, 1);
    assert_eq!(
        *stage.get_stroke_point(0).expect("sample 0 buffered"),
        emitted_chunks[0].2[0]
    );

    // Finalize stroke and flush remaining partial chunk (96..120 -> 24 points).
    let _ = stage.finish();
    while let Some(chunk) = stage.pop_frozen_chunk() {
        emitted_chunks.push((
            chunk.range.start_seq,
            chunk.range.len,
            chunk.points.to_vec(),
        ));
    }
    if let Some(final_chunk) = stage.flush_final_chunk() {
        emitted_chunks.push((
            final_chunk.range.start_seq,
            final_chunk.range.len,
            final_chunk.points.to_vec(),
        ));
    }

    let total_emitted: usize = emitted_chunks.iter().map(|c| c.1).sum();
    assert_eq!(total_emitted, total_samples);
    assert_eq!(stage.metrics().emitted_chunk_count, 3);
    assert_eq!(emitted_chunks[2].0, 96);
    assert_eq!(emitted_chunks[2].1, 24);
}

#[test]
fn stroke_point_24b_prebaked_width_and_pipeline_parity() {
    assert_eq!(size_of::<StrokePoint>(), 24);
    assert_eq!(align_of::<StrokePoint>(), 4);

    // Tilt pack/unpack round-trip accuracy.
    let alt = 1.1_f32;
    let az = -0.85_f32;
    let roll = 2.4_f32;
    let packed = pack_tilt(alt, az, roll);
    let (u_alt, u_az, u_roll) = unpack_tilt(packed);
    assert!((u_alt - alt).abs() < 0.01);
    assert!((u_az - az).abs() < 0.01);
    assert!((u_roll - roll).abs() < 0.01);

    // Full LiveStrokePipeline CleanStage -> WidthStage parity check.
    let mut pipeline = LiveStrokePipeline::new(InkPipelineOptions::default())
        .expect("default options must construct pipeline");
    let brush = BrushConfigC {
        base_width: 3.0,
        min_width_mul: 0.40,
        max_width_mul: 2.02,
        width_source: 3, // ForceAndSpeed
        opacity: 1.0,
        ..BrushConfigC::default()
    };
    pipeline
        .begin_stroke(1, 2, brush)
        .expect("begin_stroke must succeed");

    for i in 0_u32..30 {
        let t = f64::from(i) / 240.0;
        let phase = if i == 0 {
            TouchPhase::Began
        } else if i == 29 {
            TouchPhase::Ended
        } else {
            TouchPhase::Moved
        };
        let raw = RawTouchSample {
            x: f32::from(i as u16) * 2.5,
            y: (f32::from(i as u16) * 0.2).sin() * 4.0,
            force: 0.25 + (f32::from(i as u16) / 60.0),
            altitude: alt,
            azimuth: az,
            roll_angle: roll,
            timestamp_sec: t,
            estimation_update_index: if i == 5 { 77 } else { 0 },
            phase: phase as u8,
            input_kind: TouchInputKind::Stylus as u8,
            flags: if i == 5 {
                touch_flags::ESTIMATED_FORCE | touch_flags::HAS_ROLL
            } else {
                touch_flags::HAS_ROLL
            },
            zoom_scale: 1.0,
        };
        let _ = pipeline.push_sample(raw).expect("push_sample must succeed");
    }

    // Reconcile pending sample 5 before end_stroke.
    let applied = pipeline
        .apply_force_update(ForceUpdate {
            estimation_update_index: 77,
            real_force: 0.85,
            real_altitude: alt,
            real_azimuth: az,
            update_flags: force_update_flags::FORCE_FINAL,
        })
        .expect("apply_force_update must succeed");
    assert!(applied);

    let final_len = pipeline.end_stroke().expect("end_stroke must succeed");
    assert!(final_len >= 20);

    let ws = pipeline.width_stage();
    assert_eq!(ws.stroke_points().len(), ws.clean_samples().len());
    for (idx, (pt, clean)) in ws
        .stroke_points()
        .iter()
        .zip(ws.clean_samples().iter())
        .enumerate()
    {
        assert!(pt.width.is_finite() && pt.width > 0.0);
        assert!(
            (pt.width - 2.0 * clean.radius).abs() < 1e-4,
            "StrokePoint.width must equal 2 * CleanSample.radius at idx {idx}"
        );
        assert_ne!(clean.flags & CLEAN_FLAG_FROZEN, 0);
        assert_eq!(clean.flags & CLEAN_FLAG_PENDING_FORCE, 0);
        if idx == 0 {
            assert_eq!(pt.dt_micros, 0);
        } else {
            assert!(pt.dt_micros > 0);
        }
    }
}

fn width_source_strategy() -> impl Strategy<Value = WidthSource> {
    prop_oneof![
        Just(WidthSource::Force),
        Just(WidthSource::Speed),
        Just(WidthSource::ForceAndSpeed),
        Just(WidthSource::Nib),
    ]
}

fn nib_rule_strategy() -> impl Strategy<Value = NibRule> {
    prop_oneof![Just(NibRule::DownStroke), Just(NibRule::BroadEdge)]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn proptest_cone_guard_and_rate_invariants_hold_on_random_corner_spikes(
        source in width_source_strategy(),
        nib_rule in nib_rule_strategy(),
        samples in prop::collection::vec(
            (
                -50.0_f32..50.0_f32,   // dx step (includes sharp corners & reversals)
                -50.0_f32..50.0_f32,   // dy step
                0.0_f32..1.0_f32,      // force spikes
                0.0_f32..2000.0_f32,   // speed spikes
                0.0_f32..core::f32::consts::TAU, // roll angle
                0.0_f64..0.020_f64,    // dt step
                any::<bool>(),         // finger vs stylus
            ),
            2..40,
        ),
        tip_ratio in 0.0_f64..1.0_f64,
    ) {
        let opts = WidthOptions {
            source,
            nib_rule,
            waits_for_real_force: false,
            ..WidthOptions::default()
        };
        let w_floor = opts.min_width_ratio * opts.base_pen_width_pt;
        let r_floor = 0.5 * w_floor;
        let cot85 = 1.0 / opts.cone_forward_deg.to_radians().tan();
        let cot75 = 1.0 / opts.cone_backward_deg.to_radians().tan();

        let mut stage = WidthStage::new(opts);
        let mut x = 0.0_f32;
        let mut y = 0.0_f32;
        let mut t = 0.0_f64;
        let mut coords: Vec<(f64, f64)> = Vec::with_capacity(samples.len());

        for (dx, dy, force, speed, roll, dt, is_finger) in samples {
            x += dx;
            y += dy;
            t += dt;
            coords.push((f64::from(x), f64::from(y)));

            let mut clean = make_clean_sample(x, y, speed, 0.0, force);
            clean.roll_angle = roll;
            let _ = stage.push_sample(
                clean,
                WidthSampleMeta {
                    timestamp_s: t,
                    input_kind: if is_finger {
                        TouchInputKind::Finger
                    } else {
                        TouchInputKind::Stylus
                    },
                    max_force: if is_finger { 0.0 } else { 1.0 },
                    has_roll: true,
                    ..WidthSampleMeta::default()
                },
            );
        }

        // Verify forward invariants before finish(): no NaN, r >= r_floor, |dw/ds| <= 0.30, 85° cone.
        let radii_before = stage.radii();
        prop_assert_eq!(radii_before.len(), coords.len());
        for (idx, &r) in radii_before.iter().enumerate() {
            prop_assert!(r.is_finite(), "radius must be finite at idx {idx}");
            prop_assert!(r >= r_floor - 1e-12, "radius {r} < r_floor {r_floor} at idx {idx}");
            if idx > 0 {
                let d = segment_distance(coords[idx - 1], coords[idx]);
                let dr = (r - radii_before[idx - 1]).abs();
                let dw = 2.0 * dr;
                prop_assert!(
                    dw <= opts.max_width_derivative * d + 1e-6,
                    "|dw/ds| exceeded 0.30 at idx {idx}: dw={dw}, d={d}"
                );
                prop_assert!(
                    dr <= d * cot85 + 1e-6,
                    "forward 85° cone violated at idx {idx}: dr={dr}, max={}",
                    d * cot85
                );
            }
        }

        // Capture frozen prefix and run pen-lift backward 75° tail adjustment.
        let frozen_before = stage.frozen_point_count();
        let frozen_prefix: Vec<f64> = stage.radii()[..frozen_before].to_vec();
        let tip_r = r_floor + tip_ratio * (opts.base_pen_width_pt * 0.5 - r_floor);
        let _ = stage.finish_with_tip_radius(tip_r);

        let radii_after = stage.radii();
        prop_assert_eq!(&radii_after[..frozen_before], frozen_prefix.as_slice());

        for &r in radii_after {
            prop_assert!(r.is_finite());
            prop_assert!(r >= r_floor - 1e-12);
        }
        for k in frozen_before..(radii_after.len() - 1) {
            let d = segment_distance(coords[k], coords[k + 1]);
            let dr = (radii_after[k] - radii_after[k + 1]).abs();
            prop_assert!(
                dr <= d * cot75 + opts.back_adjust_eps + 1e-6,
                "backward 75° cone violated at ({k}, {}): dr={dr}, d={d}",
                k + 1
            );
        }

        for pt in stage.stroke_points() {
            prop_assert!(pt.x.is_finite() && pt.y.is_finite() && pt.width.is_finite() && pt.force.is_finite());
            prop_assert!(pt.width >= (w_floor as f32) - 1e-4);
        }
    }
}
