//! Criterion 240 Hz hot-path and 12-scenario ablation benchmark suite (`T-006`).

use std::hint::black_box;

use criterion::{criterion_group, criterion_main, BenchmarkId, Criterion, Throughput};
use ink_math::recording::{
    ablation_scenarios, load_recording_json, replay_recording, RecordedEvent, StrokeRecording,
};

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

fn load_all_fixtures() -> Vec<StrokeRecording> {
    FIXTURE_JSONS
        .iter()
        .map(|(name, json)| {
            load_recording_json(json)
                .unwrap_or_else(|err| panic!("failed to parse fixture {name}: {err}"))
        })
        .collect()
}

fn touch_sample_count(recording: &StrokeRecording) -> u64 {
    recording
        .events
        .iter()
        .filter(|event| matches!(event, RecordedEvent::Touch { .. }))
        .count() as u64
}

fn bench_240hz_fixtures(c: &mut Criterion) {
    let fixtures = load_all_fixtures();
    let scenarios = ablation_scenarios();
    let defaults = &scenarios[0];

    let mut group = c.benchmark_group("bench_240hz_fixtures");
    for recording in &fixtures {
        let samples = touch_sample_count(recording);
        group.throughput(Throughput::Elements(samples));
        group.bench_with_input(
            BenchmarkId::new(defaults.name, &recording.name),
            recording,
            |b, rec| {
                b.iter(|| {
                    let output = replay_recording(black_box(rec), black_box(defaults));
                    black_box(output.report)
                });
            },
        );
    }
    group.finish();
}

fn bench_12_ablation_scenarios(c: &mut Criterion) {
    let sharp_cursive = load_recording_json(FIXTURE_JSONS[1].1)
        .unwrap_or_else(|err| panic!("failed to parse sharp_cursive_corners_240hz fixture: {err}"));
    let samples = touch_sample_count(&sharp_cursive);
    let scenarios = ablation_scenarios();

    let mut group = c.benchmark_group("bench_12_ablation_scenarios");
    group.throughput(Throughput::Elements(samples));
    for scenario in &scenarios {
        group.bench_with_input(
            BenchmarkId::from_parameter(scenario.name),
            scenario,
            |b, scen| {
                b.iter(|| {
                    let output = replay_recording(black_box(&sharp_cursive), black_box(scen));
                    black_box(output.report)
                });
            },
        );
    }
    group.finish();
}

criterion_group!(benches, bench_240hz_fixtures, bench_12_ablation_scenarios);
criterion_main!(benches);
