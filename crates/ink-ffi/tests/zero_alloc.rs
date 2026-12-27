//! Pushing samples and drawing live or stored strokes must not touch the heap.

use core::alloc::{GlobalAlloc, Layout};
use core::cell::Cell;
use core::ptr;
use std::alloc::System;

use ink_brushes::{BrushDescriptor, BrushKind};
use ink_contracts::{
    InkFfiStatus, InkRibbonVertex, InkVertex, RawTouchSample, StampInstance, StrokePatchHeader,
    StrokePoint,
};
use ink_ffi::{
    ink_engine_create, ink_engine_destroy, ink_page_render_ribbon_into,
    ink_page_render_stamps_into, ink_page_upsert_stroke, ink_push_samples,
    ink_set_predicted_samples, ink_stroke_begin, ink_stroke_cancel, ink_tessellate_into,
    ink_tessellate_ribbon_into, ink_tessellate_stamps_into,
};

thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

struct CountingAlloc;

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

// SAFETY: Every call is forwarded unchanged to `System`.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCATIONS.try_with(|n| n.set(n.get() + 1));
        // SAFETY: Upheld by the caller.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Upheld by the caller.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ = ALLOCATIONS.try_with(|n| n.set(n.get() + 1));
        // SAFETY: Upheld by the caller.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

fn samples(count: u16, step: f32) -> Vec<RawTouchSample> {
    (0..count)
        .map(|i| {
            let t = f32::from(i) * step;
            RawTouchSample {
                x: 150.0 + 120.0 * (t * 1.03).sin(),
                y: 90.0 + 70.0 * (t * 0.71).cos(),
                force: 0.5 + 0.3 * (t * 4.0).sin(),
                altitude: 1.1,
                timestamp_sec: 1.0 + f64::from(i) / 240.0,
                phase: 1,
                zoom_scale: 1.0,
                ..RawTouchSample::default()
            }
        })
        .collect()
}

#[test]
fn stored_drawing_makes_no_heap_allocation() {
    let engine = ink_engine_create(60_000, 8_192);
    assert!(!engine.is_null());
    let mut ribbon = vec![InkRibbonVertex::default(); 60_000];
    let mut stamps = vec![StampInstance::default(); 8_192];
    let mut patch = StrokePatchHeader::default();
    let points: Vec<_> = samples(120, 0.02)
        .into_iter()
        .map(|s| StrokePoint {
            x: s.x,
            y: s.y,
            width: 4.0,
            force: s.force,
            dt_micros: 4167,
            tilt_packed: 0,
        })
        .collect();
    for kind in [
        BrushKind::Fountain,
        BrushKind::DashedPen,
        BrushKind::GraphitePencil,
        BrushKind::Watercolor,
    ] {
        let brush = BrushDescriptor::preset(kind).to_brush_config_c();
        // SAFETY: The engine is live and inputs and outputs are valid and disjoint.
        unsafe {
            assert_eq!(
                ink_page_upsert_stroke(
                    engine,
                    1,
                    2,
                    0,
                    &raw const brush,
                    points.as_ptr(),
                    points.len()
                ),
                InkFfiStatus::Ok
            );
            let before = ALLOCATIONS.get();
            let written = match kind {
                BrushKind::GraphitePencil | BrushKind::Watercolor => ink_page_render_stamps_into(
                    engine,
                    1,
                    2,
                    stamps.as_mut_ptr(),
                    stamps.len(),
                    &raw mut patch,
                ),
                _ => ink_page_render_ribbon_into(
                    engine,
                    1,
                    2,
                    ribbon.as_mut_ptr(),
                    ribbon.len(),
                    &raw mut patch,
                ),
            };
            assert_eq!(ALLOCATIONS.get() - before, 0, "{kind:?}");
            assert!((1..=60_000).contains(&written), "{kind:?}: {written}");
        }
    }
    // SAFETY: Created above and destroyed exactly once.
    unsafe { ink_engine_destroy(engine) };
}

#[test]
fn live_drawing_makes_no_heap_allocation() {
    let mut ribbon = vec![InkRibbonVertex::default(); 60_000];
    let mut full = vec![InkVertex::default(); 60_000];
    let mut stamps = vec![StampInstance::default(); 60_000];
    let handwriting = samples(240, 0.02);
    // More than one tessellator pass, so ribbons are drawn in halves. Pencil stamps would not fit.
    let endless = samples(1_100, 0.05);

    for kind in [
        BrushKind::Fountain,
        BrushKind::Flow,
        BrushKind::Ballpoint,
        BrushKind::ItalicCalligraphy,
        BrushKind::Highlighter,
        BrushKind::TechnicalUnderline,
        BrushKind::DashedPen,
        BrushKind::DottedPen,
        BrushKind::MaskingTape,
        BrushKind::GraphitePencil,
        BrushKind::LaserPointer,
    ] {
        let brush = BrushDescriptor::preset(kind).to_brush_config_c();
        let engine = ink_engine_create(16_384, 8_192);
        assert!(!engine.is_null());
        for stroke in [&handwriting, &endless] {
            if kind == BrushKind::GraphitePencil && stroke.len() > handwriting.len() {
                continue;
            }
            let (drawn, predicted) = stroke.split_at(stroke.len() - 4);
            let before = ALLOCATIONS.get();
            // SAFETY: The engine is live and every buffer is valid for the length passed with it.
            let written = unsafe {
                assert_eq!(
                    ink_stroke_begin(engine, 1, 2, 0, &raw const brush),
                    InkFfiStatus::Ok
                );
                assert_eq!(
                    ink_push_samples(engine, drawn.as_ptr(), drawn.len()),
                    InkFfiStatus::Ok
                );
                ink_set_predicted_samples(engine, predicted.as_ptr(), predicted.len());
                let none = ptr::null_mut();
                let written = [
                    ink_tessellate_ribbon_into(engine, ribbon.as_mut_ptr(), ribbon.len(), none),
                    ink_tessellate_into(engine, full.as_mut_ptr(), full.len(), none),
                    ink_tessellate_stamps_into(engine, stamps.as_mut_ptr(), stamps.len(), none),
                ];
                ink_stroke_cancel(engine);
                written
            };
            assert_eq!(ALLOCATIONS.get() - before, 0, "{kind:?}");
            assert!(!written.contains(&u64::MAX), "{kind:?}: {written:?}");
            assert!(written.iter().any(|&w| w > 0), "{kind:?}");
        }
        // SAFETY: Created above and destroyed exactly once.
        unsafe { ink_engine_destroy(engine) };
    }
}
