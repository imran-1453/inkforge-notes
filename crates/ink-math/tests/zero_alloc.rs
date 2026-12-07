//! Integration guard verifying strictly zero heap allocations across the 240 Hz hot path.

use core::alloc::{GlobalAlloc, Layout};
use core::hint::black_box;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::alloc::System;

use ink_math::{
    BrushConfigC, CleanSample, ForceUpdate, HotPathScratch, InkPipelineOptions, InkRibbonVertex,
    InkVertex, LiveStrokePipeline, RawTouchSample, StrokePoint, TouchInputKind, TouchPhase,
};

struct CountingAlloc;

static TRACKING_ENABLED: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

// SAFETY: Delegates every allocation request directly to `std::alloc::System` while atomically
// incrementing `ALLOC_COUNT` whenever tracking is active.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if TRACKING_ENABLED.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: Upheld by the `GlobalAlloc` caller contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Upheld by the `GlobalAlloc` caller contract.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if TRACKING_ENABLED.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: Upheld by the `GlobalAlloc` caller contract.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if TRACKING_ENABLED.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: Upheld by the `GlobalAlloc` caller contract.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

fn start_tracking() {
    ALLOC_COUNT.store(0, Ordering::SeqCst);
    TRACKING_ENABLED.store(true, Ordering::SeqCst);
}

fn stop_tracking() -> usize {
    TRACKING_ENABLED.store(false, Ordering::SeqCst);
    ALLOC_COUNT.load(Ordering::SeqCst)
}

#[test]
fn hot_path_zero_allocation_guard() {
    // Sanity-check that `CountingAlloc` observes real heap allocations before measuring zero-alloc.
    start_tracking();
    let probe = black_box(Box::new([1_u64; 8]));
    let probe_allocs = stop_tracking();
    drop(probe);
    assert!(
        probe_allocs >= 1,
        "CountingAlloc must observe heap allocations (saw {probe_allocs})"
    );

    // Pre-allocate hot-path structures outside the tracked 240 Hz loop.
    let mut scratch = HotPathScratch::new();
    let options = InkPipelineOptions::default();
    let pipeline_res = LiveStrokePipeline::new(options);
    assert!(
        pipeline_res.is_ok(),
        "default options must construct LiveStrokePipeline"
    );
    let Ok(mut pipeline) = pipeline_res else {
        return;
    };
    let brush = BrushConfigC {
        base_width: 4.0,
        min_width_mul: 0.4,
        max_width_mul: 1.6,
        opacity: 1.0,
        ..BrushConfigC::default()
    };

    let mut pipeline_errors = 0_usize;
    let mut overflow_errors = 0_usize;

    start_tracking();

    // 1. Begin a stroke and stream 10,000 synthetic 240 Hz samples through `LiveStrokePipeline`
    //    and `HotPathScratch` without triggering a single heap allocation.
    if pipeline
        .begin_stroke(0x1111_2222, 0x3333_4444, brush)
        .is_err()
    {
        pipeline_errors += 1;
    }

    for i in 0_u32..10_000 {
        let t = f64::from(i) / 240.0;
        let sample = RawTouchSample {
            x: (i as f32) * 0.5,
            y: ((i % 256) as f32) * 0.25,
            force: 0.5,
            altitude: 1.2,
            azimuth: 0.4,
            roll_angle: 0.0,
            timestamp_sec: t,
            estimation_update_index: u64::from(i) + 1,
            phase: TouchPhase::Moved as u8,
            input_kind: TouchInputKind::Stylus as u8,
            flags: 0,
            zoom_scale: 1.0,
        };

        if pipeline.push_sample(sample).is_err() {
            pipeline_errors += 1;
        }

        if i % 10 == 0 {
            let update = ForceUpdate {
                estimation_update_index: u64::from(i) + 1,
                real_force: 0.65,
                real_altitude: 1.1,
                real_azimuth: 0.45,
                update_flags: 0b111,
            };
            if pipeline.apply_force_update(update).is_err() {
                pipeline_errors += 1;
            }
        }

        // Exercise every `HotPathScratch` ring and capacity-guarded scratch vector.
        let _ = scratch.raw_tail.push_overwrite(sample);
        let _ = scratch.clean_tail.push_overwrite(CleanSample::default());
        let _ = scratch.rdp_window.push_overwrite(StrokePoint::default());

        if scratch.try_push_left([f64::from(i), t]).is_err() {
            overflow_errors += 1;
            scratch.reset();
        }
        let _ = scratch.try_push_right([f64::from(i), -t]);
        let _ = scratch.try_push_ribbon_vertex(InkRibbonVertex::default());
        let _ = scratch.try_push_full_vertex(InkVertex::default());
        let _ = scratch.try_push_index(i);
    }

    if pipeline.end_stroke().is_err() {
        pipeline_errors += 1;
    }

    // Start and cancel a second stroke to verify reset/reuse also allocates zero bytes.
    if pipeline
        .begin_stroke(0x5555_6666, 0x7777_8888, brush)
        .is_err()
    {
        pipeline_errors += 1;
    }
    pipeline.cancel_stroke();
    scratch.reset();

    let alloc_count = stop_tracking();

    assert_eq!(pipeline_errors, 0, "unexpected hot-path pipeline errors");
    assert!(
        overflow_errors > 0,
        "scratch capacity guard should have triggered and reset without reallocating"
    );
    assert_eq!(
        alloc_count, 0,
        "240 Hz hot path must perform 0 heap allocations across 10,000 samples (saw {alloc_count})"
    );
}
