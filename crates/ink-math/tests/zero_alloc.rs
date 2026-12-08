//! Integration guard verifying strictly zero heap allocations across the 240 Hz hot path.

use core::alloc::{GlobalAlloc, Layout};
use core::cell::Cell;
use core::hint::black_box;
use core::sync::atomic::{compiler_fence, AtomicBool, AtomicUsize, Ordering};
use std::alloc::System;
use std::sync::Arc;
use std::thread;

use ink_math::{
    BrushConfigC, CleanSample, ForceUpdate, HotPathScratch, InkPipelineOptions, InkRibbonVertex,
    InkVertex, LiveStrokePipeline, RawTouchSample, StrokePoint, TouchInputKind, TouchPhase,
};

struct CountingAlloc;

/// Number of threads currently inside an active [`TrackingGuard`] region.
///
/// Allows [`CountingAlloc`] to skip thread-local lookups entirely when no thread is actively
/// measuring (including process startup, `libtest` initialization, and thread teardown).
static ACTIVE_TRACKERS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// Per-thread tracking gate backed by `const` native TLS (zero heap allocation, zero
    /// destructor registration, and re-entrancy-safe inside `GlobalAlloc`).
    static TRACK_THIS_THREAD: Cell<bool> = const { Cell::new(false) };
    /// Per-thread heap allocation counter incremented only when `TRACK_THIS_THREAD` is enabled.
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

// SAFETY: Delegates every allocation request directly to `std::alloc::System` while incrementing
// the current thread's `THREAD_ALLOC_COUNT` only when tracking is active on this thread.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record_alloc_if_tracked();
        // SAFETY: Upheld by the `GlobalAlloc` caller contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Upheld by the `GlobalAlloc` caller contract.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record_alloc_if_tracked();
        // SAFETY: Upheld by the `GlobalAlloc` caller contract.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        record_alloc_if_tracked();
        // SAFETY: Upheld by the `GlobalAlloc` caller contract.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

struct TrackingGuard {
    active: bool,
}

impl TrackingGuard {
    fn start() -> Self {
        // Warm up both `const` TLS slots on the calling thread before incrementing `ACTIVE_TRACKERS`.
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

#[test]
fn hot_path_zero_allocation_guard() {
    // Sanity-check that `CountingAlloc` observes real heap allocations on this thread before
    // measuring the 240 Hz hot path.
    let probe_guard = TrackingGuard::start();
    let probe = black_box(Box::new([1_u64; 8]));
    let probe_allocs = probe_guard.finish();
    drop(probe);
    assert!(
        probe_allocs >= 1,
        "CountingAlloc must observe heap allocations on the tracked thread (saw {probe_allocs})"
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

    let guard = TrackingGuard::start();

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

    let alloc_count = guard.finish();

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

#[test]
fn counting_alloc_ignores_concurrent_background_thread_allocations() {
    let stop = Arc::new(AtomicBool::new(false));
    let bg_allocs = Arc::new(AtomicUsize::new(0));

    let stop_bg = Arc::clone(&stop);
    let bg_allocs_bg = Arc::clone(&bg_allocs);
    let handle = thread::spawn(move || {
        while !stop_bg.load(Ordering::Relaxed) {
            let chunk = black_box(vec![42_u64; 32]);
            black_box(&chunk);
            drop(chunk);
            bg_allocs_bg.fetch_add(1, Ordering::Relaxed);
            thread::yield_now();
        }
    });

    // Wait until the background thread has demonstrably started allocating on the heap.
    while bg_allocs.load(Ordering::Relaxed) == 0 {
        thread::yield_now();
    }

    let before_bg = bg_allocs.load(Ordering::Relaxed);
    let guard = TrackingGuard::start();
    // Wait on this thread with zero heap allocations until the background thread performs
    // multiple heap allocations concurrently with our tracked window.
    while bg_allocs.load(Ordering::Relaxed).saturating_sub(before_bg) < 16 {
        core::hint::spin_loop();
    }
    let tracked_allocs = guard.finish();

    // Verify that real allocations on THIS thread are still caught while the background thread
    // continues allocating concurrently.
    let probe_guard = TrackingGuard::start();
    let probe_vec = black_box(vec![7_u64; 4]);
    let probe_box = black_box(Box::new([3_u64; 4]));
    let own_allocs = probe_guard.finish();
    drop(probe_vec);
    drop(probe_box);

    stop.store(true, Ordering::Relaxed);
    let _ = handle.join();

    assert_eq!(
        tracked_allocs, 0,
        "background thread heap allocations must not leak into tracked thread count (saw {tracked_allocs})"
    );
    assert!(
        own_allocs >= 2,
        "CountingAlloc must still catch all heap allocations on the tracked thread (saw {own_allocs})"
    );
}
