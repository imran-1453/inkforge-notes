//! Integration and property tests for `T-002` 3-channel signal smoothing and sample merging.
//!
//! Covers all six mandatory verification suites from `docs/specs/01_ink_math_signal_processing.md`
//! (`T-002` §5) plus endpoint pinning, delayed force patching, and `LiveStrokePipeline` checks.

use proptest::prelude::*;

use ink_math::clean::merge::MergeOutcome;
use ink_math::clean::one_euro::OneEuro2D;
use ink_math::clean::poly_fit::{LocalQuadraticFit, TimedPoint2D};
use ink_math::clean::{
    CleanOptions, CleanStage, OneEuroParams, PositionSmoothing, ScalarSmoothing, CLEAN_FLAG_FROZEN,
    CLEAN_FLAG_PENDING_FORCE,
};
use ink_math::{
    force_update_flags, touch_flags, BrushConfigC, CleanSample, ForceUpdate, InkPipelineOptions,
    LiveStrokePipeline, RawTouchSample, SamplePushResult, TouchInputKind, TouchPhase, Vec2,
};

fn make_raw(x: f64, y: f64, t: f64, phase: TouchPhase, zoom_scale: f32) -> RawTouchSample {
    RawTouchSample {
        x: x as f32,
        y: y as f32,
        force: 0.4,
        altitude: 1.2,
        azimuth: 0.3,
        roll_angle: 0.0,
        timestamp_sec: t,
        estimation_update_index: 0,
        phase: phase as u8,
        input_kind: TouchInputKind::Stylus as u8,
        flags: touch_flags::NONE,
        zoom_scale,
    }
}

fn collect_all_frozen(stage: &mut CleanStage, inputs: &[RawTouchSample]) -> Vec<CleanSample> {
    let mut out = Vec::with_capacity(inputs.len());
    for &sample in inputs {
        let slice = stage
            .push_raw(sample)
            .expect("valid sample should not fail");
        out.extend_from_slice(&slice.samples[slice.newly_frozen_range]);
    }
    let tail = stage.finish();
    assert!(
        tail.live_tail_range.is_empty(),
        "finish() must leave an empty live tail"
    );
    out.extend_from_slice(&tail.samples[tail.newly_frozen_range]);
    out
}

fn assert_sample_finite(sample: &CleanSample) {
    assert!(sample.x.is_finite(), "x not finite: {}", sample.x);
    assert!(sample.y.is_finite(), "y not finite: {}", sample.y);
    assert!(sample.vx.is_finite(), "vx not finite: {}", sample.vx);
    assert!(sample.vy.is_finite(), "vy not finite: {}", sample.vy);
    assert!(
        sample.force.is_finite(),
        "force not finite: {}",
        sample.force
    );
    assert!(
        sample.radius.is_finite(),
        "radius not finite: {}",
        sample.radius
    );
    assert!(
        sample.altitude.is_finite(),
        "altitude not finite: {}",
        sample.altitude
    );
    assert!(
        sample.azimuth.is_finite(),
        "azimuth not finite: {}",
        sample.azimuth
    );
    assert!(
        sample.roll_angle.is_finite(),
        "roll_angle not finite: {}",
        sample.roll_angle
    );
}

fn build_parabolic_turn_samples(
    n: usize,
    fs: f64,
) -> (Vec<RawTouchSample>, Vec<RawTouchSample>, Vec<(f64, f64)>) {
    let mut raw_samples = Vec::with_capacity(n);
    let mut noise_free_samples = Vec::with_capacity(n);
    let mut true_xy = Vec::with_capacity(n);

    for i in 0..n {
        let t = i as f64 / fs;
        let tx = 100.0 * t;
        let ty = 200.0 * (t - 0.5) * (t - 0.5);
        true_xy.push((tx, ty));

        // Deterministic zero-mean high-frequency digitizer jitter bounded in [-0.4, +0.4] pt.
        let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
        let nx = sign * 0.4 * (0.85 + 0.15 * ((i as f64) * 1.732_050_8).sin());
        let ny = -sign * 0.4 * (0.85 + 0.15 * ((i as f64) * 2.236_067_9).cos());

        let phase = if i == 0 {
            TouchPhase::Began
        } else if i + 1 == n {
            TouchPhase::Ended
        } else {
            TouchPhase::Moved
        };

        raw_samples.push(make_raw(tx + nx, ty + ny, t, phase, 1.0));
        noise_free_samples.push(make_raw(tx, ty, t, phase, 1.0));
    }

    (raw_samples, noise_free_samples, true_xy)
}

#[test]
fn fit_zero_phase_and_cusp_preservation() {
    // 240 Hz parabolic turn: x(t) = 100t, y(t) = 200(t - 0.5)^2 + deterministic ±0.4 pt jitter.
    const N: usize = 241;
    const FS: f64 = 240.0;
    const VERTEX_IDX: usize = 120; // t = 0.500 s, true vertex (50.0, 0.0)

    let (raw_samples, noise_free_samples, true_xy) = build_parabolic_turn_samples(N, FS);

    let fit_opts = CleanOptions {
        position_mode: PositionSmoothing::Fit,
        position_fit_half_window_s: 0.030,
        merge_spacing_screen_pt: 0.0,
        ..CleanOptions::default()
    };
    let win_opts = CleanOptions {
        position_mode: PositionSmoothing::Window,
        position_window_half_window_s: 0.016,
        merge_spacing_screen_pt: 0.0,
        ..CleanOptions::default()
    };

    let mut fit_stage = CleanStage::new(fit_opts);
    let fit_out = collect_all_frozen(&mut fit_stage, &raw_samples);
    assert_eq!(fit_out.len(), N);

    let mut fit_clean_stage = CleanStage::new(fit_opts);
    let fit_clean = collect_all_frozen(&mut fit_clean_stage, &noise_free_samples);
    let mut win_clean_stage = CleanStage::new(win_opts);
    let win_clean = collect_all_frozen(&mut win_clean_stage, &noise_free_samples);

    // 1. Phase lag (< 0.5 ms) and RMS jitter reduction (>= 65%) over interior points [20..N-20].
    let mut sum_lag_s = 0.0_f64;
    let mut count = 0_usize;
    let mut sum_sq_raw = 0.0_f64;
    let mut sum_sq_fit = 0.0_f64;
    for i in 20..(N - 20) {
        let (tx, ty) = true_xy[i];
        let rx = f64::from(raw_samples[i].x) - tx;
        let ry = f64::from(raw_samples[i].y) - ty;
        sum_sq_raw += rx * rx + ry * ry;

        let fx = f64::from(fit_out[i].x) - tx;
        let fy = f64::from(fit_out[i].y) - ty;
        sum_sq_fit += fx * fx + fy * fy;

        sum_lag_s += (tx - f64::from(fit_out[i].x)) / 100.0;
        count += 1;
    }

    let mean_phase_lag_ms = (sum_lag_s / count as f64).abs() * 1000.0;
    assert!(
        mean_phase_lag_ms < 0.5,
        "Fit (±30 ms) phase lag must be < 0.5 ms, got {mean_phase_lag_ms:.4} ms"
    );

    let rms_raw = (sum_sq_raw / count as f64).sqrt();
    let rms_fit = (sum_sq_fit / count as f64).sqrt();
    let rms_reduction = 1.0 - (rms_fit / rms_raw);
    assert!(
        rms_reduction >= 0.65,
        "Fit (±30 ms) must reduce RMS jitter by >= 65%, got {:.2}% (raw={rms_raw:.4}, fit={rms_fit:.4})",
        rms_reduction * 100.0
    );

    // 2. Vertex / cusp deviation at t = 0.5: Fit must beat Window (±16 ms) by >= 60%.
    let fit_vertex_bias = f64::from(fit_clean[VERTEX_IDX].y).abs();
    let win_vertex_bias = f64::from(win_clean[VERTEX_IDX].y).abs();
    assert!(
        win_vertex_bias > 0.005,
        "Window (±16 ms) should exhibit measurable positive bias at parabola vertex (got {win_vertex_bias:.6})"
    );
    assert!(
        fit_vertex_bias <= win_vertex_bias * 0.40,
        "Fit vertex bias ({fit_vertex_bias:.6}) must be >= 60% lower than Window ±16ms ({win_vertex_bias:.6})"
    );
}

#[test]
fn fit_exact_quadratic_recovery() {
    // Noiseless quadratic: x(t) = 3 + 50t - 120t^2, y(t) = 100t (moves > 0.2 pt/sample at 240 Hz).
    const N: usize = 121; // t in [0.0, 0.5]
    const FS: f64 = 240.0;

    let mut timed = Vec::with_capacity(N);
    let mut raw = Vec::with_capacity(N);
    for i in 0..N {
        let t = i as f64 / FS;
        let x = 3.0 + 50.0 * t - 120.0 * t * t;
        let y = 100.0 * t;
        timed.push(TimedPoint2D { t, x, y });
        let phase = if i == 0 {
            TouchPhase::Began
        } else if i == N - 1 {
            TouchPhase::Ended
        } else {
            TouchPhase::Moved
        };
        raw.push(make_raw(x, y, t, phase, 1.0));
    }

    // 1. Direct f64 LocalQuadraticFit verification: machine-level precision (< 1e-6).
    let fit = LocalQuadraticFit::new(0.030);
    for (idx, pt) in timed.iter().enumerate() {
        let recovered = fit
            .evaluate_slice(&timed, idx)
            .expect("valid index must evaluate");
        let err_x = (recovered.x - pt.x).abs();
        let err_y = (recovered.y - pt.y).abs();
        assert!(
            err_x < 1e-6 && err_y < 1e-6,
            "f64 quadratic recovery failed at idx {idx}: err_x={err_x:.3e}, err_y={err_y:.3e}"
        );
    }

    // 2. End-to-end CleanStage verification (including default 0.2 pt merger & f32 CleanSample).
    let mut stage = CleanStage::new(CleanOptions::default());
    let cleaned = collect_all_frozen(&mut stage, &raw);
    assert_eq!(cleaned.len(), N);
    for (idx, (sample, expected)) in cleaned.iter().zip(timed.iter()).enumerate() {
        let err_x = (f64::from(sample.x) - expected.x).abs();
        let err_y = (f64::from(sample.y) - expected.y).abs();
        assert!(
            err_x < 1e-6,
            "CleanStage quadratic recovery failed at idx {idx}: got {}, expected {}, err={err_x:.3e}",
            sample.x,
            expected.x
        );
        assert!(
            err_y < 1e-5,
            "CleanStage linear Y recovery failed at idx {idx}: err={err_y:.3e}"
        );
        assert_ne!(sample.flags & CLEAN_FLAG_FROZEN, 0);
    }
}

#[test]
fn merge_stationary_pen_timeout() {
    // Pen dwells within Δd = 0.05 pt < 0.2 pt for 250 ms; mergeTimeLimit = 100 ms must emit >= 2 new samples.
    let mut stage = CleanStage::new(CleanOptions::default());
    let began = make_raw(20.0, 30.0, 0.0, TouchPhase::Began, 1.0);
    let mut emitted_during_dwell = 0_usize;

    let _ = stage.push_raw(began).expect("began must succeed");

    for step in 1_u32..=60 {
        let t = f64::from(step) / 240.0; // reaches 0.250 s
        let dx = if step % 2 == 0 { 0.0 } else { 0.05 };
        let sample = make_raw(20.0 + dx, 30.0, t, TouchPhase::Moved, 1.0);
        let _ = stage.push_raw(sample).expect("moved must succeed");
        match stage.last_outcome() {
            MergeOutcome::Emitted(_) => emitted_during_dwell += 1,
            MergeOutcome::EmittedTwo(_, _) => emitted_during_dwell += 2,
            MergeOutcome::Merged | MergeOutcome::Ignored => {}
        }
    }

    let tail = stage.finish();
    assert_ne!(tail.samples.len(), 0);
    assert!(
        emitted_during_dwell >= 2,
        "250 ms stationary dwell with 100 ms merge timeout must emit >= 2 new samples, got {emitted_during_dwell}"
    );
}

#[test]
fn merge_zoom_invariance() {
    // zoom = 4.0: 0.1 pt page step -> 0.4 pt screen step (>= 0.2 pt) -> NOT merged.
    let mut zoomed_in = CleanStage::new(CleanOptions::default());
    let mut high_zoom_inputs = Vec::new();
    for i in 0_u32..10 {
        let t = f64::from(i) / 240.0;
        let phase = if i == 0 {
            TouchPhase::Began
        } else {
            TouchPhase::Moved
        };
        high_zoom_inputs.push(make_raw(f64::from(i) * 0.1, 0.0, t, phase, 4.0));
    }
    let high_zoom_out = collect_all_frozen(&mut zoomed_in, &high_zoom_inputs);
    assert_eq!(
        high_zoom_out.len(),
        high_zoom_inputs.len(),
        "zoom=4.0 with 0.1 pt page movement (0.4 pt screen) must not merge samples"
    );

    // zoom = 0.5: 0.3 pt page step -> 0.15 pt screen step (< 0.2 pt) -> MERGED.
    let mut zoomed_out = CleanStage::new(CleanOptions::default());
    let mut low_zoom_merged_seen = false;
    let mut low_zoom_inputs = Vec::new();
    for i in 0_u32..10 {
        let t = f64::from(i) / 240.0;
        let phase = if i == 0 {
            TouchPhase::Began
        } else {
            TouchPhase::Moved
        };
        // Step 0.3 pt page => 0.15 pt screen (< 0.2 pt), alternating back and forth so anchor dist stays 0.15 pt.
        let x = if i % 2 == 0 { 0.0 } else { 0.3 };
        low_zoom_inputs.push(make_raw(x, 0.0, t, phase, 0.5));
    }
    let mut low_zoom_out = Vec::new();
    for &sample in &low_zoom_inputs {
        let slice = zoomed_out
            .push_raw(sample)
            .expect("low zoom sample must succeed");
        low_zoom_out.extend_from_slice(&slice.samples[slice.newly_frozen_range]);
        if zoomed_out.last_was_cluster_merge() {
            low_zoom_merged_seen = true;
        }
    }
    let tail = zoomed_out.finish();
    low_zoom_out.extend_from_slice(&tail.samples[tail.newly_frozen_range]);

    assert!(
        low_zoom_merged_seen,
        "zoom=0.5 with 0.3 pt page step (0.15 pt screen) must trigger merging"
    );
    assert!(
        low_zoom_out.len() < low_zoom_inputs.len(),
        "zoom=0.5 merged output ({}) must be strictly smaller than raw input ({})",
        low_zoom_out.len(),
        low_zoom_inputs.len()
    );
}

#[test]
fn one_euro_2d_isotropic_rotation_invariance() {
    let angle = core::f64::consts::FRAC_PI_4; // 45 degrees
    let (sin_a, cos_a) = angle.sin_cos();
    let rotate = |p: Vec2| Vec2::new(p.x * cos_a - p.y * sin_a, p.x * sin_a + p.y * cos_a);

    let params = OneEuroParams {
        min_cutoff_hz: 10.0,
        beta: 0.5,
        derivative_cutoff_hz: 1.0,
    };

    // 1. Direct OneEuro2D verification in f64 (< 1e-5, expected ~1e-13).
    let mut filter_orig = OneEuro2D::new(params, 1e-6);
    let mut filter_rot = OneEuro2D::new(params, 1e-6);

    let mut max_err_direct = 0.0_f64;
    for i in 0_u32..120 {
        let t = f64::from(i) / 240.0;
        let p = Vec2::new(
            40.0 * t + 3.0 * (18.0 * t).sin(),
            25.0 * (t - 0.25).powi(2) + 2.0 * (31.0 * t).cos(),
        );
        let out_orig_then_rot = rotate(filter_orig.filter(p, t, 1.5));
        let out_rot_then_filt = filter_rot.filter(rotate(p), t, 1.5);
        let err = out_orig_then_rot.distance_to(out_rot_then_filt);
        if err > max_err_direct {
            max_err_direct = err;
        }
    }
    assert!(
        max_err_direct < 1e-5,
        "OneEuro2D must be 45-deg rotation-invariant (< 1e-5), got {max_err_direct:.3e}"
    );

    // 2. Through CleanStage with PositionSmoothing::OneEuro (merging disabled).
    let opts = CleanOptions {
        position_mode: PositionSmoothing::OneEuro,
        merge_spacing_screen_pt: 0.0,
        ..CleanOptions::default()
    };
    let mut stage_orig = CleanStage::new(opts);
    let mut stage_rot = CleanStage::new(opts);

    let mut orig_inputs = Vec::with_capacity(80);
    let mut rot_inputs = Vec::with_capacity(80);
    for i in 0_u32..80 {
        let t = f64::from(i) / 240.0;
        let p = Vec2::new(
            12.0 * t + 0.8 * (20.0 * t).sin(),
            8.0 * t * t + 0.5 * (27.0 * t).cos(),
        );
        let pr = rotate(p);
        let phase = if i == 0 {
            TouchPhase::Began
        } else if i == 79 {
            TouchPhase::Ended
        } else {
            TouchPhase::Moved
        };
        orig_inputs.push(make_raw(p.x, p.y, t, phase, 1.0));
        rot_inputs.push(make_raw(pr.x, pr.y, t, phase, 1.0));
    }

    let out_orig = collect_all_frozen(&mut stage_orig, &orig_inputs);
    let out_rot = collect_all_frozen(&mut stage_rot, &rot_inputs);
    assert_eq!(out_orig.len(), out_rot.len());
    for (idx, (a, b)) in out_orig.iter().zip(out_rot.iter()).enumerate() {
        let a_rot = rotate(Vec2::from_f32(a.x, a.y));
        let b_pos = Vec2::from_f32(b.x, b.y);
        let err = a_rot.distance_to(b_pos);
        assert!(
            err < 1e-5,
            "CleanStage OneEuro 45-deg invariance failed at {idx}: err={err:.3e}"
        );
    }
}

#[test]
fn endpoint_pinning_and_patch_force_window_recompute() {
    let opts = CleanOptions {
        position_mode: PositionSmoothing::Fit,
        pressure_mode: ScalarSmoothing::Window,
        merge_spacing_screen_pt: 0.0,
        ..CleanOptions::default()
    };
    let mut stage = CleanStage::new(opts);
    let mut inputs = Vec::new();
    for i in 0_u32..25 {
        let t = f64::from(i) / 240.0;
        let phase = if i == 0 {
            TouchPhase::Began
        } else if i == 24 {
            TouchPhase::Ended
        } else {
            TouchPhase::Moved
        };
        let mut s = make_raw(
            f64::from(i) * 2.0,
            (f64::from(i) * 0.5).sin() * 5.0,
            t,
            phase,
            1.0,
        );
        if i == 12 {
            s.force = 0.2;
            s.estimation_update_index = 777;
            s.flags = touch_flags::ESTIMATED_FORCE;
        }
        inputs.push(s);
    }

    // Push first 16 samples so index 12 is still in the active ring and has neighbors around ±20.5 ms.
    let mut frozen = Vec::new();
    for &sample in &inputs[..16] {
        let slice = stage.push_raw(sample).expect("sample must succeed");
        frozen.extend_from_slice(&slice.samples[slice.newly_frozen_range]);
    }

    let force_before_neighbor = stage.get_clean(11).expect("sample 11 must exist").force;
    let patched_range = stage.patch_force(ForceUpdate {
        estimation_update_index: 777,
        real_force: 0.95,
        real_altitude: 1.0,
        real_azimuth: 0.5,
        update_flags: force_update_flags::FORCE_FINAL,
    });
    assert!(
        patched_range.is_some(),
        "patch_force must locate matching estimation_update_index"
    );
    let range = patched_range.expect("checked Some");
    assert!(
        range.contains(&12) && range.len() >= 3,
        "patch_force must recompute ±20.5 ms neighborhood around index 12 (got {range:?})"
    );
    let patched_center = stage.get_clean(12).expect("sample 12 must exist");
    let force_after_neighbor = stage.get_clean(11).expect("sample 11 must exist").force;
    assert_eq!(patched_center.flags & CLEAN_FLAG_PENDING_FORCE, 0);
    assert!(
        force_after_neighbor > force_before_neighbor,
        "neighbor inside ±20.5 ms window must reflect patched real force ({force_before_neighbor} -> {force_after_neighbor})"
    );

    // Push remaining samples and finish to verify endpoint pinning on both first and last samples.
    for &sample in &inputs[16..] {
        let slice = stage.push_raw(sample).expect("sample must succeed");
        frozen.extend_from_slice(&slice.samples[slice.newly_frozen_range]);
    }
    let tail = stage.finish();
    frozen.extend_from_slice(&tail.samples[tail.newly_frozen_range]);

    assert_eq!(frozen.len(), inputs.len());
    let first = frozen[0];
    let last = frozen[frozen.len() - 1];
    assert_eq!(
        first.x, inputs[0].x,
        "first sample X must be endpoint-pinned"
    );
    assert_eq!(
        first.y, inputs[0].y,
        "first sample Y must be endpoint-pinned"
    );
    assert_eq!(
        last.x,
        inputs[inputs.len() - 1].x,
        "last sample X must be endpoint-pinned"
    );
    assert_eq!(
        last.y,
        inputs[inputs.len() - 1].y,
        "last sample Y must be endpoint-pinned"
    );
}

#[test]
fn pipeline_integrates_clean_stage_merge_and_predicted_exclusion() {
    let mut pipeline = LiveStrokePipeline::new(InkPipelineOptions::default())
        .expect("default options must build pipeline");
    let brush = BrushConfigC {
        base_width: 4.0,
        min_width_mul: 0.4,
        max_width_mul: 2.0,
        opacity: 1.0,
        ..BrushConfigC::default()
    };
    pipeline
        .begin_stroke(1, 2, brush)
        .expect("begin_stroke must succeed");

    // 1. Began -> Accepted
    let s0 = make_raw(10.0, 10.0, 0.0, TouchPhase::Began, 1.0);
    assert_eq!(pipeline.push_sample(s0), Ok(SamplePushResult::Accepted));

    // 2. First Moved opens cluster -> Accepted
    let s1 = make_raw(11.0, 10.0, 0.004, TouchPhase::Moved, 1.0);
    assert_eq!(pipeline.push_sample(s1), Ok(SamplePushResult::Accepted));

    // 3. Tiny move (< 0.2 pt, < 100 ms) merges into cluster -> Merged
    let s2 = make_raw(11.05, 10.02, 0.008, TouchPhase::Moved, 1.0);
    assert_eq!(pipeline.push_sample(s2), Ok(SamplePushResult::Merged));

    // 4. Predicted & Hover are ignored and never persisted
    let predicted = make_raw(50.0, 50.0, 0.012, TouchPhase::Predicted, 1.0);
    assert_eq!(
        pipeline.push_sample(predicted),
        Ok(SamplePushResult::Ignored)
    );
    let mut hover = make_raw(60.0, 60.0, 0.016, TouchPhase::Moved, 1.0);
    hover.flags = touch_flags::HOVER;
    assert_eq!(pipeline.push_sample(hover), Ok(SamplePushResult::Ignored));

    // 5. Ended flushes and pins endpoint
    let end_sample = make_raw(20.0, 15.0, 0.020, TouchPhase::Ended, 1.0);
    assert_eq!(
        pipeline.push_sample(end_sample),
        Ok(SamplePushResult::Accepted)
    );

    let count = pipeline.end_stroke().expect("end_stroke must succeed");
    assert_eq!(
        count, 3,
        "Began + 1 merged Moved cluster + Ended = 3 samples"
    );
    let last_clean = pipeline
        .scratch()
        .clean_tail
        .last()
        .expect("clean_tail must contain ended sample");
    assert_eq!(last_clean.x, end_sample.x);
    assert_eq!(last_clean.y, end_sample.y);
    assert_ne!(last_clean.flags & CLEAN_FLAG_FROZEN, 0);
}

fn timestamp_delta_strategy() -> impl Strategy<Value = f64> {
    prop_oneof![
        Just(0.0),          // Identical timestamps (dt = 0)
        1e-7_f64..1e-4_f64, // Microsecond intervals
        1e-3_f64..0.02_f64, // Normal 50..1000 Hz intervals
        0.05_f64..5.0_f64,  // Large pauses / jumps
        -0.01_f64..0.0_f64, // Adversarial backward timestamp jump
    ]
}

fn pos_mode_strategy() -> impl Strategy<Value = PositionSmoothing> {
    prop_oneof![
        Just(PositionSmoothing::Off),
        Just(PositionSmoothing::OneEuro),
        Just(PositionSmoothing::Window),
        Just(PositionSmoothing::Fit),
    ]
}

fn scalar_mode_strategy() -> impl Strategy<Value = ScalarSmoothing> {
    prop_oneof![
        Just(ScalarSmoothing::Off),
        Just(ScalarSmoothing::OneEuro),
        Just(ScalarSmoothing::Window),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn proptest_no_nan_any_timestamps(
        pos_mode in pos_mode_strategy(),
        press_mode in scalar_mode_strategy(),
        speed_mode in scalar_mode_strategy(),
        deltas in prop::collection::vec(timestamp_delta_strategy(), 1..48),
        coords in prop::collection::vec((-1e4_f32..1e4_f32, -1e4_f32..1e4_f32, 0.0_f32..1.0_f32, 0.1_f32..8.0_f32), 1..48),
    ) {
        let len = deltas.len().min(coords.len());
        let opts = CleanOptions {
            position_mode: pos_mode,
            pressure_mode: press_mode,
            speed_mode,
            ..CleanOptions::default()
        };
        let mut stage = CleanStage::new(opts);

        let mut t = 10.0_f64;
        for i in 0..len {
            t += deltas[i];
            let (x, y, force, zoom) = coords[i];
            let phase = if i == 0 {
                TouchPhase::Began
            } else if i + 1 == len {
                TouchPhase::Ended
            } else {
                TouchPhase::Moved
            };
            let sample = RawTouchSample {
                x,
                y,
                force,
                altitude: 1.0,
                azimuth: 0.25,
                roll_angle: 0.0,
                timestamp_sec: t,
                estimation_update_index: (i as u64) + 1,
                phase: phase as u8,
                input_kind: TouchInputKind::Stylus as u8,
                flags: if i % 5 == 0 { touch_flags::ESTIMATED_FORCE } else { 0 },
                zoom_scale: zoom,
            };

            let slice = stage.push_raw(sample).expect("finite proptest sample must succeed");
            for s in slice.samples {
                assert_sample_finite(s);
            }
            if i % 5 == 0 {
                let _ = stage.patch_force(ForceUpdate {
                    estimation_update_index: (i as u64) + 1,
                    real_force: (force * 0.8 + 0.1).clamp(0.0, 1.0),
                    real_altitude: 1.1,
                    real_azimuth: 0.3,
                    update_flags: force_update_flags::FORCE_FINAL,
                });
            }
        }

        let tail = stage.finish();
        for s in tail.samples {
            assert_sample_finite(s);
        }
    }
}
