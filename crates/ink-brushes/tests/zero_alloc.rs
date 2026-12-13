//! Integration guard verifying strictly zero heap allocations across the `ink-brushes` hot path.

use core::alloc::{GlobalAlloc, Layout};
use core::cell::Cell;
use core::f32::consts::{PI, TAU};
use core::hint::black_box;
use core::sync::atomic::{compiler_fence, AtomicUsize, Ordering};
use std::alloc::System;

use ink_brushes::pattern_brushes::apply_horizontal_lock;
use ink_brushes::ribbon_brushes::{apply_straight_line_snap, build_preview_stroke_points};
use ink_brushes::{
    BrushDescriptor, BrushEngine, BrushKind, BrushRenderError, PredictedStrokeContinuation,
    StampRotationMode, UnderlinePattern,
};
use ink_contracts::StrokePoint;
use ink_math::width::pack_tilt;

struct CountingAlloc;

static ACTIVE_TRACKERS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static TRACK_THIS_THREAD: Cell<bool> = const { Cell::new(false) };
    static THREAD_ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

#[inline]
fn record_alloc_if_tracked() {
    if ACTIVE_TRACKERS.load(Ordering::Relaxed) == 0 {
        return;
    }
    let _ = TRACK_THIS_THREAD.try_with(|enabled| {
        if enabled.get() {
            let _ = THREAD_ALLOC_COUNT.try_with(|count| {
                count.set(count.get().saturating_add(1));
            });
        }
    });
}

// SAFETY: Delegates directly to `std::alloc::System` and only increments per-thread TLS count.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record_alloc_if_tracked();
        // SAFETY: Upheld by `GlobalAlloc` caller contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Upheld by `GlobalAlloc` caller contract.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record_alloc_if_tracked();
        // SAFETY: Upheld by `GlobalAlloc` caller contract.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        record_alloc_if_tracked();
        // SAFETY: Upheld by `GlobalAlloc` caller contract.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

struct TrackingGuard {
    active: bool,
}

impl TrackingGuard {
    fn start() -> Self {
        TRACK_THIS_THREAD.with(|enabled| enabled.set(false));
        THREAD_ALLOC_COUNT.with(|count| count.set(0));
        ACTIVE_TRACKERS.fetch_add(1, Ordering::SeqCst);
        TRACK_THIS_THREAD.with(|enabled| enabled.set(true));
        compiler_fence(Ordering::SeqCst);
        Self { active: true }
    }

    fn finish(mut self) -> usize {
        compiler_fence(Ordering::SeqCst);
        TRACK_THIS_THREAD.with(|enabled| enabled.set(false));
        ACTIVE_TRACKERS.fetch_sub(1, Ordering::SeqCst);
        self.active = false;
        THREAD_ALLOC_COUNT.with(Cell::get)
    }
}

impl Drop for TrackingGuard {
    fn drop(&mut self) {
        if self.active {
            compiler_fence(Ordering::SeqCst);
            TRACK_THIS_THREAD.with(|enabled| enabled.set(false));
            ACTIVE_TRACKERS.fetch_sub(1, Ordering::SeqCst);
            self.active = false;
        }
    }
}

struct ZeroAllocFixtures {
    points: Vec<StrokePoint>,
    descriptors: Vec<BrushDescriptor>,
    underline_descs: Vec<BrushDescriptor>,
    wc_fluid: BrushDescriptor,
    thin_wave: BrushDescriptor,
    laser_5s: BrushDescriptor,
}

fn build_zero_alloc_fixtures() -> ZeroAllocFixtures {
    let points: Vec<StrokePoint> = (0..32)
        .map(|i| {
            let t = i as f32 / 31.0;
            StrokePoint {
                x: 10.0 + t * 180.0,
                y: 40.0 + 14.0 * (t * TAU).sin(),
                width: 3.0 + (t * PI).sin(),
                force: 0.25 + 0.7 * t,
                tilt_packed: pack_tilt(0.45 + 0.9 * t, 0.2, 0.3),
                dt_micros: 4_166,
            }
        })
        .collect();

    let descriptors: Vec<BrushDescriptor> = [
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
    ]
    .into_iter()
    .map(BrushDescriptor::preset)
    .collect();

    let underline_descs: Vec<BrushDescriptor> = [
        UnderlinePattern::Single,
        UnderlinePattern::Dotted,
        UnderlinePattern::Dashed,
        UnderlinePattern::Wave,
        UnderlinePattern::ZigZag,
        UnderlinePattern::Double,
    ]
    .into_iter()
    .map(|p| {
        let mut d = BrushDescriptor::preset(BrushKind::TechnicalUnderline);
        d.underline_pattern = p;
        d.horizontal_lock = p == UnderlinePattern::Single;
        d
    })
    .collect();

    let mut wc_fluid = BrushDescriptor::preset(BrushKind::Watercolor);
    wc_fluid.rotation_mode = StampRotationMode::Fluid {
        angular_damping: 0.75,
    };

    let mut thin_wave = BrushDescriptor::preset(BrushKind::TechnicalUnderline);
    thin_wave.base_width_pt = 0.2;
    thin_wave.underline_pattern = UnderlinePattern::Wave;
    thin_wave.pattern_spacing = 0.0;
    thin_wave.pattern_amplitude = 0.5;
    thin_wave.horizontal_lock = false;

    let mut laser_5s = BrushDescriptor::preset(BrushKind::LaserPointer);
    laser_5s.laser_duration_ms = 5000;
    laser_5s.laser_has_tail = true;

    ZeroAllocFixtures {
        points,
        descriptors,
        underline_descs,
        wc_fluid,
        thin_wave,
        laser_5s,
    }
}

struct ZeroAllocCounters {
    ok_count: usize,
    err_count: usize,
    unexpected_failures: usize,
}

impl ZeroAllocCounters {
    fn record_ok(&mut self, passed: bool) {
        if passed {
            self.ok_count += 1;
        } else {
            self.unexpected_failures += 1;
        }
    }

    fn record_err(&mut self, passed: bool) {
        if passed {
            self.err_count += 1;
        } else {
            self.unexpected_failures += 1;
        }
    }
}

fn exercise_error_and_helper_paths(
    engines: (&mut BrushEngine, &mut BrushEngine),
    descriptors: &[BrushDescriptor],
    laser_desc: &BrushDescriptor,
    points: &[StrokePoint],
    helpers: (&mut Vec<StrokePoint>, &mut Vec<StrokePoint>),
    counters: &mut ZeroAllocCounters,
) {
    let (engine, tiny_engine) = engines;
    let (helper_buf, tiny_helper_buf) = helpers;
    counters.record_err(matches!(
        engine.render_persisted_stroke(laser_desc, points, 1),
        Err(BrushRenderError::NonPersistentBrush)
    ));
    for desc in descriptors {
        counters.record_err(matches!(
            tiny_engine.render_stroke(desc, points, 1),
            Err(BrushRenderError::BufferTooSmall)
        ));
    }

    counters.record_ok(apply_straight_line_snap(points, helper_buf).is_ok());
    counters.record_ok(apply_horizontal_lock(points, helper_buf).is_ok());
    counters
        .record_ok(build_preview_stroke_points(&descriptors[0], 250.0, 66.0, helper_buf).is_ok());

    counters.record_err(
        apply_straight_line_snap(points, tiny_helper_buf) == Err(BrushRenderError::BufferTooSmall),
    );
    counters.record_err(
        apply_horizontal_lock(points, tiny_helper_buf) == Err(BrushRenderError::BufferTooSmall),
    );
    counters.record_err(
        build_preview_stroke_points(&descriptors[0], 250.0, 66.0, tiny_helper_buf)
            == Err(BrushRenderError::BufferTooSmall),
    );
}

#[test]
fn hot_path_brushes_perform_strictly_zero_heap_allocations() {
    let probe_guard = TrackingGuard::start();
    let probe = black_box(Box::new([1_u64; 4]));
    let probe_allocs = probe_guard.finish();
    drop(probe);
    assert!(probe_allocs >= 1, "CountingAlloc probe failed");

    let mut engine = BrushEngine::new();
    let mut tiny_engine = BrushEngine::with_capacities(8, 8, 8, 8);
    let fx = build_zero_alloc_fixtures();
    let mut baked_buf = vec![StrokePoint::default(); fx.points.len()];
    let mut helper_buf = Vec::with_capacity(64);
    let mut tiny_helper_buf = Vec::with_capacity(4);
    let laser_desc = BrushDescriptor::preset(BrushKind::LaserPointer);
    let continuation = PredictedStrokeContinuation {
        anchor_point: Some(fx.points[0]),
        prior_arc_length_pt: 25.0,
        prior_width_pt: 3.5,
    };

    let mut counters = ZeroAllocCounters {
        ok_count: 0,
        err_count: 0,
        unexpected_failures: 0,
    };

    let guard = TrackingGuard::start();

    for desc in &fx.descriptors {
        counters.record_ok(engine.render_stroke(desc, &fx.points, 0xCAFE).is_ok());
        match engine.bake_ribbon_widths(desc, &fx.points, &mut baked_buf) {
            Ok(written) => counters.record_ok(
                engine
                    .render_persisted_stroke(desc, &baked_buf[..written], 0xCAFE)
                    .is_ok(),
            ),
            Err(_) => counters.unexpected_failures += 1,
        }
        counters.record_ok(engine.render_preview_stroke(desc, 250.0, 66.0).is_ok());
    }

    counters.record_ok(
        engine
            .render_preview_stroke(&fx.thin_wave, 250.0, 66.0)
            .is_ok(),
    );
    counters.record_ok(matches!(
        engine.render_predicted_stroke(&fx.descriptors[0], &fx.points, continuation, 0xCAFE),
        Ok(Some(_))
    ));
    counters.record_ok(matches!(
        engine.render_predicted_stroke(
            &laser_desc,
            &fx.points,
            PredictedStrokeContinuation::default(),
            0xCAFE
        ),
        Ok(None)
    ));

    for desc in &fx.underline_descs {
        counters.record_ok(engine.render_stroke(desc, &fx.points, 7).is_ok());
    }
    counters.record_ok(engine.render_stroke(&fx.wc_fluid, &fx.points, 99).is_ok());

    for i in 0..1200_u32 {
        engine.push_laser_sample(i as f32 * 0.5, 10.0, f64::from(i) / 240.0);
    }
    let _ = black_box(engine.tick_and_render_laser(&fx.laser_5s, 4.996));
    let _ = black_box(engine.tick_and_render_laser(&fx.laser_5s, 10.2));

    exercise_error_and_helper_paths(
        (&mut engine, &mut tiny_engine),
        &fx.descriptors,
        &laser_desc,
        &fx.points,
        (&mut helper_buf, &mut tiny_helper_buf),
        &mut counters,
    );

    engine.reset();

    let allocs = guard.finish();

    let expected_ok = fx.descriptors.len() * 3 + 1 + 2 + fx.underline_descs.len() + 1 + 3;
    let expected_err = 1 + fx.descriptors.len() + 3;
    assert_eq!(
        counters.unexpected_failures, 0,
        "every tracked call must succeed/fail as expected"
    );
    assert_eq!(counters.ok_count, expected_ok);
    assert_eq!(counters.err_count, expected_err);
    assert_eq!(
        allocs, 0,
        "ink-brushes hot path must perform strictly 0 heap allocations (saw {allocs})"
    );
}
