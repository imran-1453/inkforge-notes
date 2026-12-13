//! Regression, numerical quality, determinism, and release microsecond SLA tests for `T-006`.

use std::collections::BTreeSet;

use ink_math::recording::{
    ablation_scenarios, generate_synthetic_suite, load_recording_csv, load_recording_json,
    replay_recording, report_to_json, run_ablation_matrix, run_ablation_matrix_detailed,
    save_recording_csv, save_recording_json, RecordedEvent, StrokeRecording,
    DEFAULT_SYNTHETIC_SEED, RECORDING_FORMAT_VERSION,
};
use ink_math::{InkRibbonVertex, StrokePoint};

const FIXTURE_JSONS: [(&str, &str); 5] = [
    (
        "rapid_circles_240hz",
        include_str!("../fixtures/rapid_circles_240hz.json"),
    ),
    (
        "sharp_cursive_corners_240hz",
        include_str!("../fixtures/sharp_cursive_corners_240hz.json"),
    ),
    (
        "slow_pressure_ramp_240hz",
        include_str!("../fixtures/slow_pressure_ramp_240hz.json"),
    ),
    (
        "delayed_force_jitter_240hz",
        include_str!("../fixtures/delayed_force_jitter_240hz.json"),
    ),
    (
        "high_speed_flick_taper_240hz",
        include_str!("../fixtures/high_speed_flick_taper_240hz.json"),
    ),
];

const APPLE_PENCIL_MAX_FORCE: f32 = 4.1667;

fn load_all_fixtures() -> Vec<StrokeRecording> {
    FIXTURE_JSONS
        .iter()
        .map(|(name, json)| {
            load_recording_json(json)
                .unwrap_or_else(|err| panic!("failed to parse fixture {name}: {err}"))
        })
        .collect()
}

fn load_fixture(target_name: &str) -> StrokeRecording {
    let (_, json) = FIXTURE_JSONS
        .iter()
        .find(|(name, _)| *name == target_name)
        .unwrap_or_else(|| panic!("unknown fixture name: {target_name}"));
    load_recording_json(json)
        .unwrap_or_else(|err| panic!("failed to parse fixture {target_name}: {err}"))
}

fn ribbon_vertices_to_bytes(vertices: &[InkRibbonVertex]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(core::mem::size_of_val(vertices));
    for vertex in vertices {
        bytes.extend_from_slice(&vertex.pos[0].to_bits().to_le_bytes());
        bytes.extend_from_slice(&vertex.pos[1].to_bits().to_le_bytes());
        bytes.extend_from_slice(&vertex.rgba_packed.to_le_bytes());
        bytes.extend_from_slice(&vertex.edge_dist.to_bits().to_le_bytes());
        bytes.extend_from_slice(&vertex.arc_length.to_bits().to_le_bytes());
        bytes.extend_from_slice(&vertex.flags.to_le_bytes());
    }
    bytes
}

fn indices_to_bytes(indices: &[u32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(core::mem::size_of_val(indices));
    for &idx in indices {
        bytes.extend_from_slice(&idx.to_le_bytes());
    }
    bytes
}

fn assert_points_and_mesh_finite(
    label: &str,
    points: &[StrokePoint],
    vertices: &[InkRibbonVertex],
    indices: &[u32],
) {
    assert!(!points.is_empty(), "{label}: kept_points must be non-empty");
    assert!(
        !vertices.is_empty(),
        "{label}: ribbon_vertices must be non-empty"
    );
    assert!(
        !indices.is_empty(),
        "{label}: ribbon_indices must be non-empty"
    );
    assert_eq!(
        indices.len() % 3,
        0,
        "{label}: index count must be a multiple of 3 (got {})",
        indices.len()
    );

    for (i, pt) in points.iter().enumerate() {
        assert!(
            pt.x.is_finite() && pt.y.is_finite() && pt.width.is_finite() && pt.force.is_finite(),
            "{label}: non-finite StrokePoint at {i}: {pt:?}"
        );
        assert!(
            pt.width > 0.0,
            "{label}: non-positive StrokePoint width at {i}: {}",
            pt.width
        );
    }

    for (i, v) in vertices.iter().enumerate() {
        assert!(
            v.pos[0].is_finite()
                && v.pos[1].is_finite()
                && v.edge_dist.is_finite()
                && v.arc_length.is_finite(),
            "{label}: non-finite InkRibbonVertex at {i}: {v:?}"
        );
    }

    for (i, &idx) in indices.iter().enumerate() {
        assert!(
            (idx as usize) < vertices.len(),
            "{label}: index[{i}]={idx} out of bounds for {} vertices",
            vertices.len()
        );
    }
}

/// Test 1: All 5 committed JSON fixtures parse cleanly, match `generate_synthetic_suite`
/// bit-for-bit, and survive JSON + CSV round-trips.
#[test]
fn fixtures_json_and_csv_roundtrip_match_generator() {
    let loaded = load_all_fixtures();
    let generated = generate_synthetic_suite(DEFAULT_SYNTHETIC_SEED);

    assert_eq!(loaded.len(), 5, "expected 5 committed synthetic fixtures");
    assert_eq!(
        generated.len(),
        5,
        "expected 5 generated synthetic fixtures"
    );
    assert_eq!(
        loaded, generated,
        "committed JSON fixtures must match generate_synthetic_suite(DEFAULT_SYNTHETIC_SEED) exactly"
    );

    for (expected_name, _) in FIXTURE_JSONS {
        let rec = loaded
            .iter()
            .find(|r| r.name == expected_name)
            .unwrap_or_else(|| panic!("missing fixture {expected_name}"));
        assert_eq!(rec.format_version, RECORDING_FORMAT_VERSION);
        assert!(
            (rec.sample_rate_hz - 240.0).abs() < 1e-9,
            "{}: expected 240 Hz sample rate, got {}",
            rec.name,
            rec.sample_rate_hz
        );
        assert!(
            !rec.events.is_empty(),
            "{}: events must not be empty",
            rec.name
        );

        // JSON round-trip must be exact.
        let json_out = save_recording_json(rec);
        let json_back = load_recording_json(&json_out)
            .unwrap_or_else(|err| panic!("{}: JSON round-trip parse failed: {err}", rec.name));
        assert_eq!(
            &json_back, rec,
            "{}: JSON round-trip altered StrokeRecording",
            rec.name
        );

        // CSV round-trip must preserve all Touch events (phase, timestamp, force, x, y).
        let csv_out = save_recording_csv(rec, APPLE_PENCIL_MAX_FORCE);
        assert!(
            csv_out.starts_with("phase,timestamp,force,location_x,location_y"),
            "{}: CSV must start with Freenotes header",
            rec.name
        );
        let csv_back = load_recording_csv(&csv_out, APPLE_PENCIL_MAX_FORCE)
            .unwrap_or_else(|err| panic!("{}: CSV round-trip parse failed: {err}", rec.name));

        let orig_touches: Vec<_> = rec
            .events
            .iter()
            .filter_map(|ev| match ev {
                RecordedEvent::Touch { sample } => Some(sample),
                RecordedEvent::EstimatedForce { .. } => None,
            })
            .collect();
        let csv_touches: Vec<_> = csv_back
            .events
            .iter()
            .filter_map(|ev| match ev {
                RecordedEvent::Touch { sample } => Some(sample),
                RecordedEvent::EstimatedForce { .. } => None,
            })
            .collect();

        assert_eq!(
            csv_touches.len(),
            orig_touches.len(),
            "{}: CSV round-trip touch count mismatch",
            rec.name
        );
        for (idx, (orig, back)) in orig_touches.iter().zip(csv_touches.iter()).enumerate() {
            assert_eq!(
                back.phase, orig.phase,
                "{}[{idx}]: CSV phase mismatch",
                rec.name
            );
            assert!(
                (back.timestamp_sec - orig.timestamp_sec).abs() < 1e-5,
                "{}[{idx}]: CSV timestamp drift {} vs {}",
                rec.name,
                back.timestamp_sec,
                orig.timestamp_sec
            );
            assert!(
                (back.force - orig.force).abs() < 1e-3,
                "{}[{idx}]: CSV force drift {} vs {}",
                rec.name,
                back.force,
                orig.force
            );
            assert!(
                (back.x - orig.x).abs() < 1e-3 && (back.y - orig.y).abs() < 1e-3,
                "{}[{idx}]: CSV position drift ({}, {}) vs ({}, {})",
                rec.name,
                back.x,
                back.y,
                orig.x,
                orig.y
            );
        }
    }
}

/// Test 2: Slow pressure ramp exhibits monotonic rising widths and bounded spatial derivative
/// `|dw/ds| <= 0.305 pt/pt`.
#[test]
fn slow_pressure_ramp() {
    let recording = load_fixture("slow_pressure_ramp_240hz");
    let defaults = &ablation_scenarios()[0];
    let output = replay_recording(&recording, defaults);

    assert_points_and_mesh_finite(
        "slow_pressure_ramp",
        &output.kept_points,
        &output.ribbon_vertices,
        &output.ribbon_indices,
    );
    assert_eq!(
        output.non_monotonic_ramp_violations, 0,
        "slow_pressure_ramp must have 0 non-monotonic rising-phase violations (got {})",
        output.non_monotonic_ramp_violations
    );
    assert!(
        output.max_width_derivative.is_finite() && output.max_width_derivative <= 0.305,
        "slow_pressure_ramp |dw/ds| exceeded 0.305 pt/pt (got {:.6})",
        output.max_width_derivative
    );
}

/// Test 3: Delayed force updates in `[15 ms, 87 ms]` are 100% reconciled; only intentional
/// `> 120 ms` late updates are counted in `late_force_updates`.
#[test]
fn delayed_force_jitter() {
    let recording = load_fixture("delayed_force_jitter_240hz");
    let defaults = &ablation_scenarios()[0];
    let output = replay_recording(&recording, defaults);

    assert_points_and_mesh_finite(
        "delayed_force_jitter",
        &output.kept_points,
        &output.ribbon_vertices,
        &output.ribbon_indices,
    );

    let total_force_events = recording
        .events
        .iter()
        .filter(|ev| matches!(ev, RecordedEvent::EstimatedForce { .. }))
        .count() as u32;
    assert!(
        total_force_events > 0,
        "delayed_force_jitter must contain EstimatedForce events"
    );
    assert!(
        output.injected_late_updates > 0,
        "delayed_force_jitter must inject > 0 late (>120 ms) stress updates"
    );
    assert_eq!(
        output.report.late_force_updates, output.injected_late_updates,
        "100% of 15-87 ms updates must reconcile; only intentional late updates ({}) may be late (got {})",
        output.injected_late_updates, output.report.late_force_updates
    );
    assert!(
        output.reconciled_force_updates > 0,
        "delayed_force_jitter must reconcile > 0 updates"
    );
    assert_eq!(
        output.reconciled_force_updates + output.report.late_force_updates,
        total_force_events,
        "every EstimatedForce event must be either reconciled ({}) or counted as late ({}) out of {}",
        output.reconciled_force_updates,
        output.report.late_force_updates,
        total_force_events
    );
}

/// Test 4: Sharp cursive V/M/W corners yield 0 outline self-intersections and 3D RDP keeps
/// `<= 40%` of raw samples.
#[test]
fn sharp_cursive_corners() {
    let recording = load_fixture("sharp_cursive_corners_240hz");
    let defaults = &ablation_scenarios()[0];
    let output = replay_recording(&recording, defaults);

    assert_points_and_mesh_finite(
        "sharp_cursive_corners",
        &output.kept_points,
        &output.ribbon_vertices,
        &output.ribbon_indices,
    );
    assert_eq!(
        output.report.self_intersection_count, 0,
        "sharp_cursive_corners must have 0 outline self-intersections (got {})",
        output.report.self_intersection_count
    );

    let max_kept = 0.40 * (output.report.raw_sample_count as f64);
    assert!(
        (output.report.kept_point_count as f64) <= max_kept,
        "sharp_cursive_corners kept_point_count ({}) exceeded 40% of raw_sample_count ({}, limit={max_kept:.1})",
        output.report.kept_point_count,
        output.report.raw_sample_count
    );
}

/// Test 5: Bit-exact determinism — two consecutive runs on each of the 5 fixtures produce
/// 0-byte difference across both `InkRibbonVertex` and `u32` index streams.
#[test]
fn determinism_exact_bytes() {
    let fixtures = load_all_fixtures();
    let defaults = &ablation_scenarios()[0];

    for recording in &fixtures {
        let run_a = replay_recording(recording, defaults);
        let run_b = replay_recording(recording, defaults);

        assert_points_and_mesh_finite(
            &recording.name,
            &run_a.kept_points,
            &run_a.ribbon_vertices,
            &run_a.ribbon_indices,
        );
        assert_eq!(
            run_a.kept_points, run_b.kept_points,
            "{}: kept_points drifted between identical runs",
            recording.name
        );

        let verts_bytes_a = ribbon_vertices_to_bytes(&run_a.ribbon_vertices);
        let verts_bytes_b = ribbon_vertices_to_bytes(&run_b.ribbon_vertices);
        assert_eq!(
            verts_bytes_a, verts_bytes_b,
            "{}: InkRibbonVertex bytes differed between identical runs",
            recording.name
        );

        let idx_bytes_a = indices_to_bytes(&run_a.ribbon_indices);
        let idx_bytes_b = indices_to_bytes(&run_b.ribbon_indices);
        assert_eq!(
            idx_bytes_a, idx_bytes_b,
            "{}: index bytes differed between identical runs",
            recording.name
        );
    }
}

/// Test 6: All 12 ablation scenarios run across all 5 fixtures (`5 × 12 = 60` runs) with
/// 0 NaN, 0 panics, positive vertex/index output, and valid serialized JSON reports.
#[test]
fn ablation_matrix_all_12_scenarios_valid() {
    let fixtures = load_all_fixtures();
    let scenarios = ablation_scenarios();
    assert_eq!(
        scenarios.len(),
        12,
        "expected exactly 12 ablation scenarios"
    );

    let unique_names: BTreeSet<&str> = scenarios.iter().map(|s| s.name).collect();
    assert_eq!(
        unique_names.len(),
        12,
        "all 12 ablation scenario names must be unique"
    );

    let matrix = run_ablation_matrix(&fixtures);
    assert_eq!(
        matrix.len(),
        12,
        "run_ablation_matrix must return 12 scenario reports"
    );
    for report in &matrix {
        assert!(
            report.raw_sample_count > 0
                && report.kept_point_count > 0
                && report.vertex_count > 0
                && report.index_count > 0
                && report.index_count % 3 == 0,
            "scenario {} produced empty or malformed counts: {report:?}",
            report.scenario_name
        );
        assert!(
            report.mean_us_per_sample.is_finite()
                && report.p50_us_per_sample.is_finite()
                && report.p99_us_per_sample.is_finite()
                && report.max_us_per_sample.is_finite()
                && report.pen_up_us.is_finite(),
            "scenario {} produced non-finite timing metrics: {report:?}",
            report.scenario_name
        );
        let json = report_to_json(report);
        assert!(
            json.contains(report.scenario_name) && json.starts_with('{') && json.ends_with('}'),
            "report_to_json output invalid for {}: {json}",
            report.scenario_name
        );
    }

    let detailed = run_ablation_matrix_detailed(&fixtures);
    assert_eq!(
        detailed.len(),
        fixtures.len() * scenarios.len(),
        "run_ablation_matrix_detailed must cover all 5 fixtures x 12 scenarios (60 entries)"
    );
    for (rec_name, report) in &detailed {
        assert!(
            !rec_name.is_empty(),
            "detailed ablation entry must carry a non-empty recording name"
        );
        assert!(
            report.vertex_count > 0 && report.index_count > 0 && report.index_count % 3 == 0,
            "{rec_name} / {} produced invalid mesh counts: {report:?}",
            report.scenario_name
        );
    }

    // Explicitly verify every vertex and point is finite across all 5 x 12 combinations.
    for recording in &fixtures {
        for scenario in &scenarios {
            let output = replay_recording(recording, scenario);
            let label = format!("{}/{}", recording.name, scenario.name);
            assert_points_and_mesh_finite(
                &label,
                &output.kept_points,
                &output.ribbon_vertices,
                &output.ribbon_indices,
            );
        }
    }
}

fn median_of_3(mut values: [f64; 3]) -> f64 {
    values.sort_by(f64::total_cmp);
    values[1]
}

/// Test 7: Performance SLA gates (`mean < 60 us`, `p99 < 250 us`, `pen_up < 400 us`,
/// 2-sample/frame budget `< 500 us`). Strict microsecond thresholds are enforced under
/// `--release` (`#[cfg(not(debug_assertions))]`) so debug builds remain green per Spec §6.
#[test]
fn release_performance_sla_gates() {
    let fixtures = load_all_fixtures();
    let defaults = &ablation_scenarios()[0];

    // Warm up caches and instruction pipeline before recording SLA timings.
    for recording in &fixtures {
        let _ = replay_recording(recording, defaults);
    }

    println!();
    println!(
        "{:<30} {:>6} {:>6} {:>7} {:>9} {:>9} {:>9} {:>9} {:>9}",
        "fixture", "raw", "kept", "verts", "p50_us", "mean_us", "p99_us", "max_us", "pen_up_us"
    );
    println!("{}", "-".repeat(104));

    for recording in &fixtures {
        // Take the median of 3 passes per fixture to reject single-run OS scheduler spikes
        // when the Rust test harness executes other tests concurrently.
        let r0 = replay_recording(recording, defaults).report;
        let r1 = replay_recording(recording, defaults).report;
        let r2 = replay_recording(recording, defaults).report;

        let p50_us = median_of_3([
            r0.p50_us_per_sample,
            r1.p50_us_per_sample,
            r2.p50_us_per_sample,
        ]);
        let mean_us = median_of_3([
            r0.mean_us_per_sample,
            r1.mean_us_per_sample,
            r2.mean_us_per_sample,
        ]);
        let p99_us = median_of_3([
            r0.p99_us_per_sample,
            r1.p99_us_per_sample,
            r2.p99_us_per_sample,
        ]);
        let max_us = median_of_3([
            r0.max_us_per_sample,
            r1.max_us_per_sample,
            r2.max_us_per_sample,
        ]);
        let pen_up_us = median_of_3([r0.pen_up_us, r1.pen_up_us, r2.pen_up_us]);
        let frame_budget_us = 2.0 * mean_us;

        println!(
            "{:<30} {:>6} {:>6} {:>7} {:>9.2} {:>9.2} {:>9.2} {:>9.2} {:>9.2}",
            recording.name,
            r0.raw_sample_count,
            r0.kept_point_count,
            r0.vertex_count,
            p50_us,
            mean_us,
            p99_us,
            max_us,
            pen_up_us
        );

        assert!(
            mean_us.is_finite()
                && p50_us.is_finite()
                && p99_us.is_finite()
                && max_us.is_finite()
                && pen_up_us.is_finite()
                && mean_us >= 0.0
                && p99_us >= 0.0
                && pen_up_us >= 0.0,
            "{}: non-finite or negative SLA metrics: {r0:?}",
            recording.name
        );

        #[cfg(not(debug_assertions))]
        {
            assert!(
                mean_us < 60.0,
                "{}: mean_us_per_sample {mean_us:.2} us exceeded 60.0 us SLA",
                recording.name
            );
            assert!(
                p99_us < 250.0,
                "{}: p99_us_per_sample {p99_us:.2} us exceeded 250.0 us SLA",
                recording.name
            );
            assert!(
                pen_up_us < 400.0,
                "{}: pen_up_us {pen_up_us:.2} us exceeded 400.0 us SLA",
                recording.name
            );
            assert!(
                frame_budget_us < 500.0,
                "{}: 2-sample/frame budget {frame_budget_us:.2} us exceeded 500.0 us SLA",
                recording.name
            );
        }

        #[cfg(debug_assertions)]
        let _ = frame_budget_us;
    }
}
