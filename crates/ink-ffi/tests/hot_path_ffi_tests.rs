//! Comprehensive integration test suite exercising the `extern "C"` C-ABI hot-path
//! functions in `ink-ffi` (`docs/CONTRACTS.md` §2–§3, `T-013`).

use core::f32::consts::TAU;
use core::mem::{align_of, offset_of, size_of, MaybeUninit};
use core::ptr;

use ink_brushes::{BrushDescriptor, BrushKind};
use ink_contracts::{
    pack_premul_rgba8, BrushConfigC, CleanSample, EraserSplitDescriptorC, InkFfiStatus,
    InkRibbonVertex, InkVertex, RawTouchSample, StampInstance, StrokePatchHeader, StrokePoint,
    ABI_VERSION, ERASER_FLAG_SPLIT_REPLACEMENT, ERASER_FLAG_WHOLE_REMOVED,
};
use ink_ffi::android_jni::{handle_from_jlong, handle_to_jlong, ANDROID_ELF_PAGE_ALIGNMENT};
use ink_ffi::packing::{pack_delta, pack_delta_checked, unpack_delta, PACKED_ERROR_SENTINEL};
use ink_ffi::{
    ink_clear_predicted, ink_core_abi_version, ink_engine_create, ink_engine_destroy,
    ink_eraser_drain_splits, ink_eraser_move_slice, ink_get_last_error, ink_hit_test_rect,
    ink_page_clear, ink_page_remove_stroke, ink_page_render_ribbon_into,
    ink_page_render_stamps_into, ink_page_upsert_stroke, ink_push_samples,
    ink_set_predicted_samples, ink_stroke_begin, ink_stroke_cancel, ink_stroke_end,
    ink_stroke_export_points, ink_tessellate_into, ink_tessellate_ribbon_into,
    ink_tessellate_stamps_into, ink_update_force, InkEngine,
};
use ink_math::{touch_flags, TouchPhase};

const VERTEX_FLAG_PREDICTED: u32 = 1 << 1;

/// Single-ownership RAII wrapper mirroring Swift's `InkEngineHandle` (never double-frees).
struct TestEngine {
    ptr: *mut InkEngine,
}

impl TestEngine {
    fn new(max_vertex_capacity: usize, max_stamp_capacity: usize) -> Self {
        let ptr = ink_engine_create(max_vertex_capacity, max_stamp_capacity);
        assert!(
            !ptr.is_null(),
            "ink_engine_create({max_vertex_capacity}, {max_stamp_capacity}) returned null"
        );
        Self { ptr }
    }

    fn as_mut_ptr(&mut self) -> *mut InkEngine {
        self.ptr
    }

    fn as_ptr(&self) -> *const InkEngine {
        self.ptr
    }
}

impl Drop for TestEngine {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            let raw = self.ptr;
            self.ptr = ptr::null_mut();
            // SAFETY: `raw` was returned by `ink_engine_create` and is destroyed exactly once.
            unsafe {
                ink_engine_destroy(raw);
            }
        }
    }
}

fn make_sample(x: f32, y: f32, timestamp_sec: f64) -> RawTouchSample {
    RawTouchSample {
        x,
        y,
        force: 0.55,
        altitude: 1.15,
        azimuth: 0.25,
        roll_angle: 0.1,
        timestamp_sec,
        estimation_update_index: 0,
        phase: TouchPhase::Moved as u8,
        input_kind: 0,
        flags: 0,
        zoom_scale: 1.0,
    }
}

fn make_stroke_point(x: f32, y: f32, width: f32, dt_micros: u32) -> StrokePoint {
    StrokePoint {
        x,
        y,
        width,
        force: 0.5,
        tilt_packed: 0,
        dt_micros,
    }
}

fn horizontal_stroke(start_x: f32, y: f32, count: u16, width: f32) -> Vec<StrokePoint> {
    (0..=count)
        .map(|idx| make_stroke_point(start_x + f32::from(idx) * 5.0, y, width, 4000))
        .collect()
}

fn curve_frames() -> (
    [RawTouchSample; 4],
    [RawTouchSample; 4],
    [RawTouchSample; 2],
) {
    let mut frame1 = [
        make_sample(10.0, 20.0, 1.000),
        make_sample(22.0, 31.0, 1.004),
        make_sample(36.0, 25.0, 1.008),
        make_sample(50.0, 44.0, 1.012),
    ];
    frame1[0].phase = TouchPhase::Began as u8;
    frame1[2].estimation_update_index = 77;
    frame1[2].flags = touch_flags::ESTIMATED_FORCE;
    frame1[2].force = 0.2;

    let frame2 = [
        make_sample(68.0, 35.0, 1.016),
        make_sample(82.0, 60.0, 1.020),
        make_sample(105.0, 48.0, 1.024),
        make_sample(120.0, 74.0, 1.028),
    ];
    let mut predicted = [
        make_sample(135.0, 82.0, 1.032),
        make_sample(150.0, 90.0, 1.036),
    ];
    for sample in &mut predicted {
        sample.phase = TouchPhase::Predicted as u8;
    }
    (frame1, frame2, predicted)
}

fn build_scribble_samples() -> Vec<RawTouchSample> {
    let mut samples = Vec::new();
    let mut time_sec = 0.0_f64;
    let passes = 8_u16;
    let substeps = 4_u16;
    for pass in 0..passes {
        let (x_start, x_end) = if pass % 2 == 0 {
            (105.0_f32, 175.0_f32)
        } else {
            (175.0_f32, 105.0_f32)
        };
        let y_start = 394.0 + f32::from(pass) * 1.5;
        let y_end = 395.5 + f32::from(pass) * 1.5;
        for step in 0..substeps {
            let frac = f32::from(step) / f32::from(substeps);
            let px = x_start + (x_end - x_start) * frac;
            let py = y_start + (y_end - y_start) * frac;
            let mut sample = make_sample(px, py, time_sec);
            if samples.is_empty() {
                sample.phase = TouchPhase::Began as u8;
            }
            samples.push(sample);
            time_sec += 0.012;
        }
    }
    samples.push(make_sample(105.0, 406.0, time_sec));
    samples
}

fn fountain_brush() -> BrushConfigC {
    BrushDescriptor::preset(BrushKind::Fountain).to_brush_config_c()
}

fn pencil_brush() -> BrushConfigC {
    BrushDescriptor::preset(BrushKind::GraphitePencil).to_brush_config_c()
}

fn watercolor_brush() -> BrushConfigC {
    BrushDescriptor::preset(BrushKind::Watercolor).to_brush_config_c()
}

fn highlighter_brush() -> BrushConfigC {
    let mut cfg = BrushDescriptor::preset(BrushKind::Highlighter).to_brush_config_c();
    cfg.rgba_packed = pack_premul_rgba8(180, 180, 0, 180);
    cfg
}

#[test]
fn abi_version_status_codes_and_sample_struct_layouts() {
    assert_eq!(ink_core_abi_version(), 1);
    assert_eq!(ink_core_abi_version(), ABI_VERSION);

    assert_eq!(InkFfiStatus::Ok as i32, 0);
    assert_eq!(InkFfiStatus::NullPointer as i32, -1);
    assert_eq!(InkFfiStatus::BufferTooSmall as i32, -2);
    assert_eq!(InkFfiStatus::InvalidHandle as i32, -3);
    assert_eq!(InkFfiStatus::InvalidArgument as i32, -4);
    assert_eq!(InkFfiStatus::OutOfMemory as i32, -5);
    assert_eq!(InkFfiStatus::StrokeNotActive as i32, -6);
    assert_eq!(InkFfiStatus::InternalPanic as i32, -99);

    assert_eq!(size_of::<RawTouchSample>(), 48);
    assert_eq!(align_of::<RawTouchSample>(), 8);
    assert_eq!(offset_of!(RawTouchSample, x), 0x00);
    assert_eq!(offset_of!(RawTouchSample, y), 0x04);
    assert_eq!(offset_of!(RawTouchSample, force), 0x08);
    assert_eq!(offset_of!(RawTouchSample, altitude), 0x0C);
    assert_eq!(offset_of!(RawTouchSample, azimuth), 0x10);
    assert_eq!(offset_of!(RawTouchSample, roll_angle), 0x14);
    assert_eq!(offset_of!(RawTouchSample, timestamp_sec), 0x18);
    assert_eq!(offset_of!(RawTouchSample, estimation_update_index), 0x20);
    assert_eq!(offset_of!(RawTouchSample, phase), 0x28);
    assert_eq!(offset_of!(RawTouchSample, input_kind), 0x29);
    assert_eq!(offset_of!(RawTouchSample, flags), 0x2A);
    assert_eq!(offset_of!(RawTouchSample, zoom_scale), 0x2C);

    assert_eq!(size_of::<CleanSample>(), 40);
    assert_eq!(align_of::<CleanSample>(), 4);
    assert_eq!(offset_of!(CleanSample, x), 0x00);
    assert_eq!(offset_of!(CleanSample, y), 0x04);
    assert_eq!(offset_of!(CleanSample, vx), 0x08);
    assert_eq!(offset_of!(CleanSample, vy), 0x0C);
    assert_eq!(offset_of!(CleanSample, force), 0x10);
    assert_eq!(offset_of!(CleanSample, radius), 0x14);
    assert_eq!(offset_of!(CleanSample, altitude), 0x18);
    assert_eq!(offset_of!(CleanSample, azimuth), 0x1C);
    assert_eq!(offset_of!(CleanSample, roll_angle), 0x20);
    assert_eq!(offset_of!(CleanSample, flags), 0x24);

    assert_eq!(size_of::<StrokePoint>(), 24);
    assert_eq!(align_of::<StrokePoint>(), 4);
    assert_eq!(offset_of!(StrokePoint, x), 0x00);
    assert_eq!(offset_of!(StrokePoint, y), 0x04);
    assert_eq!(offset_of!(StrokePoint, width), 0x08);
    assert_eq!(offset_of!(StrokePoint, force), 0x0C);
    assert_eq!(offset_of!(StrokePoint, tilt_packed), 0x10);
    assert_eq!(offset_of!(StrokePoint, dt_micros), 0x14);
}

#[test]
fn abi_gpu_vertex_patch_brush_and_eraser_struct_layouts() {
    assert_eq!(size_of::<InkVertex>(), 56);
    assert_eq!(align_of::<InkVertex>(), 4);
    assert_eq!(offset_of!(InkVertex, pos), 0x00);
    assert_eq!(offset_of!(InkVertex, normal), 0x08);
    assert_eq!(offset_of!(InkVertex, uv), 0x10);
    assert_eq!(offset_of!(InkVertex, color), 0x18);
    assert_eq!(offset_of!(InkVertex, width), 0x28);
    assert_eq!(offset_of!(InkVertex, arc_length), 0x2C);
    assert_eq!(offset_of!(InkVertex, edge_aa), 0x30);
    assert_eq!(offset_of!(InkVertex, brush_flags), 0x34);

    assert_eq!(size_of::<InkRibbonVertex>(), 24);
    assert_eq!(align_of::<InkRibbonVertex>(), 4);
    assert_eq!(offset_of!(InkRibbonVertex, pos), 0x00);
    assert_eq!(offset_of!(InkRibbonVertex, rgba_packed), 0x08);
    assert_eq!(offset_of!(InkRibbonVertex, edge_dist), 0x0C);
    assert_eq!(offset_of!(InkRibbonVertex, arc_length), 0x10);
    assert_eq!(offset_of!(InkRibbonVertex, flags), 0x14);

    assert_eq!(size_of::<StampInstance>(), 32);
    assert_eq!(align_of::<StampInstance>(), 4);
    assert_eq!(offset_of!(StampInstance, center), 0x00);
    assert_eq!(offset_of!(StampInstance, size), 0x08);
    assert_eq!(offset_of!(StampInstance, rotation_rad), 0x10);
    assert_eq!(offset_of!(StampInstance, opacity), 0x14);
    assert_eq!(offset_of!(StampInstance, rgba_packed), 0x18);
    assert_eq!(offset_of!(StampInstance, texture_slot_and_seed), 0x1C);

    assert_eq!(size_of::<StrokePatchHeader>(), 48);
    assert_eq!(align_of::<StrokePatchHeader>(), 8);
    assert_eq!(offset_of!(StrokePatchHeader, stroke_id_lo), 0x00);
    assert_eq!(offset_of!(StrokePatchHeader, stroke_id_hi), 0x08);
    assert_eq!(offset_of!(StrokePatchHeader, first_vertex_offset), 0x10);
    assert_eq!(offset_of!(StrokePatchHeader, vertex_count), 0x14);
    assert_eq!(offset_of!(StrokePatchHeader, frozen_vertex_count), 0x18);
    assert_eq!(offset_of!(StrokePatchHeader, stamp_count), 0x1C);
    assert_eq!(offset_of!(StrokePatchHeader, dirty_min), 0x20);
    assert_eq!(offset_of!(StrokePatchHeader, dirty_max), 0x28);

    assert_eq!(size_of::<BrushConfigC>(), 48);
    assert_eq!(align_of::<BrushConfigC>(), 4);
    assert_eq!(offset_of!(BrushConfigC, brush_kind), 0x00);
    assert_eq!(offset_of!(BrushConfigC, width_source), 0x01);
    assert_eq!(offset_of!(BrushConfigC, nib_rule), 0x02);
    assert_eq!(offset_of!(BrushConfigC, rotation_mode), 0x03);
    assert_eq!(offset_of!(BrushConfigC, base_width), 0x04);
    assert_eq!(offset_of!(BrushConfigC, min_width_mul), 0x08);
    assert_eq!(offset_of!(BrushConfigC, max_width_mul), 0x0C);
    assert_eq!(offset_of!(BrushConfigC, nib_angle_rad), 0x10);
    assert_eq!(offset_of!(BrushConfigC, nib_thin), 0x14);
    assert_eq!(offset_of!(BrushConfigC, streamline), 0x18);
    assert_eq!(offset_of!(BrushConfigC, opacity), 0x1C);
    assert_eq!(offset_of!(BrushConfigC, rgba_packed), 0x20);
    assert_eq!(offset_of!(BrushConfigC, stamp_spacing), 0x24);
    assert_eq!(offset_of!(BrushConfigC, flags), 0x28);
    assert_eq!(offset_of!(BrushConfigC, reserved), 0x2C);

    assert_eq!(size_of::<EraserSplitDescriptorC>(), 48);
    assert_eq!(align_of::<EraserSplitDescriptorC>(), 8);
    assert_eq!(offset_of!(EraserSplitDescriptorC, removed_id_lo), 0x00);
    assert_eq!(offset_of!(EraserSplitDescriptorC, removed_id_hi), 0x08);
    assert_eq!(offset_of!(EraserSplitDescriptorC, replacement_id_lo), 0x10);
    assert_eq!(offset_of!(EraserSplitDescriptorC, replacement_id_hi), 0x18);
    assert_eq!(offset_of!(EraserSplitDescriptorC, first_point_offset), 0x20);
    assert_eq!(offset_of!(EraserSplitDescriptorC, point_count), 0x24);
    assert_eq!(offset_of!(EraserSplitDescriptorC, flags), 0x28);
    assert_eq!(offset_of!(EraserSplitDescriptorC, reserved), 0x2C);
}

#[test]
fn pack_and_unpack_delta_boundary_roundtrips() {
    assert_eq!(PACKED_ERROR_SENTINEL, u64::MAX);
    assert_eq!(pack_delta(0, 0), 0);
    assert_eq!(unpack_delta(0), Some((0, 0)));

    let mid = pack_delta(42, 1024);
    assert_eq!(unpack_delta(mid), Some((42, 1024)));

    let near_max = pack_delta(u32::MAX - 1, u32::MAX - 1);
    assert_ne!(near_max, u64::MAX);
    assert_eq!(unpack_delta(near_max), Some((u32::MAX - 1, u32::MAX - 1)));

    assert_eq!(unpack_delta(pack_delta(u32::MAX, 0)), Some((u32::MAX, 0)));
    assert_eq!(unpack_delta(pack_delta(0, u32::MAX)), Some((0, u32::MAX)));
    assert_eq!(unpack_delta(u64::MAX), None);

    assert_eq!(pack_delta_checked(0, 0), Some(0));
    assert_eq!(
        pack_delta_checked((u32::MAX - 1) as usize, (u32::MAX - 1) as usize),
        Some(near_max)
    );
    assert_eq!(
        pack_delta_checked(u32::MAX as usize, u32::MAX as usize),
        None
    );
}

#[test]
fn multiframe_stroke_lifecycle_force_prediction_and_ribbon_tessellation() {
    let mut engine = TestEngine::new(4096, 1024);
    let brush = fountain_brush();
    let (frame1, frame2, predicted) = curve_frames();
    let (lo, hi) = (0x1122_3344_5566_7788, 0x99AA_BBCC_DDEE_FF00);
    let mut full = vec![MaybeUninit::<InkVertex>::uninit(); 4096];
    let mut ribbon = vec![MaybeUninit::<InkRibbonVertex>::uninit(); 4096];
    let mut patch = MaybeUninit::<StrokePatchHeader>::uninit();

    // SAFETY: Valid engine, aligned buffers, uninitialized outputs accepted by contract.
    unsafe {
        assert_eq!(
            ink_stroke_begin(engine.as_mut_ptr(), lo, hi, 3, &raw const brush),
            InkFfiStatus::Ok
        );
        assert_eq!(
            ink_push_samples(engine.as_mut_ptr(), frame1.as_ptr(), frame1.len()),
            InkFfiStatus::Ok
        );
        assert_eq!(
            ink_update_force(engine.as_mut_ptr(), 77, 0.85, 1.1, 0.3),
            InkFfiStatus::Ok
        );
        let p1 = ink_tessellate_into(
            engine.as_mut_ptr(),
            full.as_mut_ptr().cast(),
            full.len(),
            patch.as_mut_ptr(),
        );
        assert!(unpack_delta(p1).is_some_and(|(off, cnt)| off == 0 && cnt > 0));

        assert_eq!(
            ink_push_samples(engine.as_mut_ptr(), frame2.as_ptr(), frame2.len()),
            InkFfiStatus::Ok
        );
        assert_eq!(
            ink_set_predicted_samples(engine.as_mut_ptr(), predicted.as_ptr(), predicted.len()),
            InkFfiStatus::Ok
        );

        let p_full = ink_tessellate_into(
            engine.as_mut_ptr(),
            full.as_mut_ptr().cast(),
            full.len(),
            patch.as_mut_ptr(),
        );
        let (_, cnt_full) = unpack_delta(p_full).expect("predicted full tessellation");
        let hdr = patch.assume_init();
        assert_eq!((hdr.stroke_id_lo, hdr.stroke_id_hi), (lo, hi));
        assert!(hdr.vertex_count > hdr.frozen_vertex_count);
        let full_slice =
            core::slice::from_raw_parts(full.as_ptr().cast::<InkVertex>(), cnt_full as usize);
        assert!(full_slice
            .iter()
            .any(|v| (v.brush_flags & VERTEX_FLAG_PREDICTED) != 0));

        let p_rib = ink_tessellate_ribbon_into(
            engine.as_mut_ptr(),
            ribbon.as_mut_ptr().cast(),
            ribbon.len(),
            patch.as_mut_ptr(),
        );
        let (_, cnt_rib) = unpack_delta(p_rib).expect("predicted ribbon tessellation");
        let rib_slice = core::slice::from_raw_parts(
            ribbon.as_ptr().cast::<InkRibbonVertex>(),
            cnt_rib as usize,
        );
        assert!(
            cnt_rib > 0
                && rib_slice
                    .iter()
                    .any(|v| (v.flags & VERTEX_FLAG_PREDICTED) != 0)
        );

        assert_eq!(ink_clear_predicted(engine.as_mut_ptr()), InkFfiStatus::Ok);
        let p_clr = ink_tessellate_into(
            engine.as_mut_ptr(),
            full.as_mut_ptr().cast(),
            full.len(),
            patch.as_mut_ptr(),
        );
        let (_, cnt_clr) = unpack_delta(p_clr).expect("post-clear tessellation");
        let hdr_clr = patch.assume_init();
        assert_eq!(hdr_clr.vertex_count, hdr_clr.frozen_vertex_count);
        let cleared =
            core::slice::from_raw_parts(full.as_ptr().cast::<InkVertex>(), cnt_clr as usize);
        assert!(cleared
            .iter()
            .all(|v| (v.brush_flags & VERTEX_FLAG_PREDICTED) == 0));
    }
}

#[test]
fn stroke_end_export_points_preserves_multiframe_dt_and_cancel_preserves_last_committed() {
    let mut engine = TestEngine::new(4096, 1024);
    let brush = fountain_brush();
    let (frame1, frame2, predicted) = curve_frames();
    let mut full = vec![MaybeUninit::<InkVertex>::uninit(); 4096];
    let mut patch = MaybeUninit::<StrokePatchHeader>::uninit();
    let mut gesture = MaybeUninit::<u8>::uninit();

    // SAFETY: Valid engine and aligned buffers.
    unsafe {
        assert_eq!(
            ink_stroke_begin(engine.as_mut_ptr(), 7, 9, 0, &raw const brush),
            InkFfiStatus::Ok
        );
        assert_eq!(
            ink_push_samples(engine.as_mut_ptr(), frame1.as_ptr(), frame1.len()),
            InkFfiStatus::Ok
        );
        assert_eq!(
            ink_push_samples(engine.as_mut_ptr(), frame2.as_ptr(), frame2.len()),
            InkFfiStatus::Ok
        );
        assert_eq!(
            ink_set_predicted_samples(engine.as_mut_ptr(), predicted.as_ptr(), predicted.len()),
            InkFfiStatus::Ok
        );
        assert_eq!(
            ink_stroke_end(
                engine.as_mut_ptr(),
                full.as_mut_ptr().cast(),
                full.len(),
                patch.as_mut_ptr(),
                gesture.as_mut_ptr(),
            ),
            InkFfiStatus::Ok
        );
        assert_eq!(gesture.assume_init(), 0);

        let mut pt_count = 0usize;
        assert_eq!(
            ink_stroke_export_points(engine.as_ptr(), ptr::null_mut(), 0, &raw mut pt_count),
            InkFfiStatus::Ok
        );
        assert!(pt_count >= 4);

        let mut exported = vec![MaybeUninit::<StrokePoint>::uninit(); pt_count];
        let mut copied = 0usize;
        assert_eq!(
            ink_stroke_export_points(
                engine.as_ptr(),
                exported.as_mut_ptr().cast(),
                exported.len(),
                &raw mut copied,
            ),
            InkFfiStatus::Ok
        );
        assert_eq!(copied, pt_count);
        let pts = core::slice::from_raw_parts(exported.as_ptr().cast::<StrokePoint>(), pt_count);
        let max_x = pts.iter().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max);
        assert!((110.0..130.0).contains(&max_x));
        let total_dt_us: u64 = pts.iter().map(|p| u64::from(p.dt_micros)).sum();
        assert!(total_dt_us >= 20_000);

        // Cancel preserves last committed export & resets timestamp state for next stroke at t=0.0
        assert_eq!(
            ink_stroke_begin(engine.as_mut_ptr(), 99, 1, 0, &raw const brush),
            InkFfiStatus::Ok
        );
        let temp = make_sample(5.0, 5.0, 2.0);
        assert_eq!(
            ink_push_samples(engine.as_mut_ptr(), &raw const temp, 1),
            InkFfiStatus::Ok
        );
        assert_eq!(ink_stroke_cancel(engine.as_mut_ptr()), InkFfiStatus::Ok);

        let mut still = 0usize;
        assert_eq!(
            ink_stroke_export_points(engine.as_ptr(), ptr::null_mut(), 0, &raw mut still),
            InkFfiStatus::Ok
        );
        assert_eq!(still, pt_count);

        assert_eq!(
            ink_stroke_begin(engine.as_mut_ptr(), 100, 1, 0, &raw const brush),
            InkFfiStatus::Ok
        );
        let restart = make_sample(0.0, 0.0, 0.0);
        assert_eq!(
            ink_push_samples(engine.as_mut_ptr(), &raw const restart, 1),
            InkFfiStatus::Ok
        );
        assert_eq!(ink_stroke_cancel(engine.as_mut_ptr()), InkFfiStatus::Ok);
    }
}

#[test]
fn stamp_brush_tessellation_pencil_and_watercolor_with_retry() {
    let mut engine = TestEngine::new(4096, 4096);

    for (idx, brush) in [pencil_brush(), watercolor_brush()].into_iter().enumerate() {
        let mut samples = Vec::new();
        for step in 0_u16..12 {
            let mut sample = make_sample(
                20.0 + f32::from(step) * 8.0,
                40.0 + f32::from(step) * 3.0,
                f64::from(step) * 0.004,
            );
            if step == 0 {
                sample.phase = TouchPhase::Began as u8;
            }
            samples.push(sample);
        }

        let mut tiny = [MaybeUninit::<StampInstance>::uninit(); 1];
        let mut stamps = vec![MaybeUninit::<StampInstance>::uninit(); 4096];
        let mut patch = MaybeUninit::<StrokePatchHeader>::uninit();

        // SAFETY: Valid engine and aligned buffers.
        unsafe {
            assert_eq!(
                ink_stroke_begin(
                    engine.as_mut_ptr(),
                    500 + idx as u64,
                    1,
                    0,
                    &raw const brush
                ),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_push_samples(engine.as_mut_ptr(), samples.as_ptr(), samples.len()),
                InkFfiStatus::Ok
            );

            let too_small = ink_tessellate_stamps_into(
                engine.as_mut_ptr(),
                tiny.as_mut_ptr().cast(),
                tiny.len(),
                patch.as_mut_ptr(),
            );
            assert_eq!(too_small, PACKED_ERROR_SENTINEL);
            assert_eq!(
                ink_get_last_error(engine.as_ptr()),
                InkFfiStatus::BufferTooSmall
            );

            let packed = ink_tessellate_stamps_into(
                engine.as_mut_ptr(),
                stamps.as_mut_ptr().cast(),
                stamps.len(),
                patch.as_mut_ptr(),
            );
            let (offset, count) = unpack_delta(packed).expect("stamp tessellation retry");
            assert_eq!(offset, 0);
            assert!(count > 1);
            let hdr = patch.assume_init();
            assert_eq!(hdr.stamp_count, count);
            assert_eq!(hdr.stroke_id_lo, 500 + idx as u64);

            let written = core::slice::from_raw_parts(
                stamps.as_ptr().cast::<StampInstance>(),
                count as usize,
            );
            for inst in written {
                assert!(inst.center[0].is_finite() && inst.center[1].is_finite());
                assert!(inst.size[0] > 0.0 && inst.size[1] > 0.0);
                assert!(inst.opacity.is_finite() && (0.0..=1.0).contains(&inst.opacity));
            }
            assert_eq!(ink_stroke_cancel(engine.as_mut_ptr()), InkFfiStatus::Ok);
        }
    }
}

#[test]
fn gesture_detection_normal_stroke_and_autoshape_snapped() {
    let mut engine = TestEngine::new(4096, 1024);
    let brush = fountain_brush();
    let mut verts = vec![MaybeUninit::<InkVertex>::uninit(); 8192];
    let mut patch = MaybeUninit::<StrokePatchHeader>::uninit();

    let mut circle = Vec::new();
    for step in 0_u16..=48 {
        let theta = TAU * f32::from(step) / 48.0;
        let mut s = make_sample(
            200.0 + 60.0 * theta.cos(),
            200.0 + 60.0 * theta.sin(),
            f64::from(step) * 0.008,
        );
        if step == 0 {
            s.phase = TouchPhase::Began as u8;
        }
        circle.push(s);
    }

    let mut lift = *circle.last().unwrap();
    lift.phase = TouchPhase::Ended as u8;
    lift.timestamp_sec += 0.5;
    circle.push(lift);

    let wave_pts = [
        (10.0_f32, 10.0_f32),
        (25.0, 42.0),
        (48.0, 14.0),
        (72.0, 58.0),
        (110.0, 22.0),
        (145.0, 75.0),
        (180.0, 30.0),
    ];
    let wave: Vec<RawTouchSample> = wave_pts
        .iter()
        .enumerate()
        .map(|(idx, &(px, py))| {
            let mut s = make_sample(px, py, (idx as f64) * 0.012);
            if idx == 0 {
                s.phase = TouchPhase::Began as u8;
            }
            s
        })
        .collect();

    // SAFETY: Valid engine and aligned buffers.
    unsafe {
        assert_eq!(
            ink_stroke_begin(engine.as_mut_ptr(), 10, 1, 0, &raw const brush),
            InkFfiStatus::Ok
        );
        assert_eq!(
            ink_push_samples(engine.as_mut_ptr(), circle.as_ptr(), circle.len()),
            InkFfiStatus::Ok
        );
        let mut gesture = 99u8;
        assert_eq!(
            ink_stroke_end(
                engine.as_mut_ptr(),
                verts.as_mut_ptr().cast(),
                verts.len(),
                patch.as_mut_ptr(),
                &raw mut gesture,
            ),
            InkFfiStatus::Ok
        );
        assert_eq!(gesture, 1, "clean circle must trigger AutoShapeSnapped (1)");
        assert!(patch.assume_init().vertex_count > 0);

        assert_eq!(
            ink_stroke_begin(engine.as_mut_ptr(), 11, 1, 0, &raw const brush),
            InkFfiStatus::Ok
        );
        assert_eq!(
            ink_push_samples(engine.as_mut_ptr(), wave.as_ptr(), wave.len()),
            InkFfiStatus::Ok
        );
        gesture = 99;
        assert_eq!(
            ink_stroke_end(
                engine.as_mut_ptr(),
                verts.as_mut_ptr().cast(),
                verts.len(),
                patch.as_mut_ptr(),
                &raw mut gesture,
            ),
            InkFfiStatus::Ok
        );
        assert_eq!(gesture, 0, "irregular wave must remain NormalStroke (0)");
    }
}

#[test]
fn gesture_detection_scribble_erased_removes_target_and_queues_split() {
    let mut engine = TestEngine::new(4096, 1024);
    let brush = fountain_brush();
    let mut verts = vec![MaybeUninit::<InkVertex>::uninit(); 4096];
    let mut patch = MaybeUninit::<StrokePatchHeader>::uninit();
    let (target_lo, target_hi) = (0xDEAD_BEEF_0000_0001, 0xCAFE_BABE_0000_0002);
    let target_pts = horizontal_stroke(100.0, 400.0, 16, 4.0);
    let scribble = build_scribble_samples();

    // SAFETY: Valid engine and aligned buffers.
    unsafe {
        assert_eq!(ink_page_clear(engine.as_mut_ptr()), InkFfiStatus::Ok);
        assert_eq!(
            ink_page_upsert_stroke(
                engine.as_mut_ptr(),
                target_lo,
                target_hi,
                0,
                &raw const brush,
                target_pts.as_ptr(),
                target_pts.len(),
            ),
            InkFfiStatus::Ok
        );
        assert_eq!(
            ink_stroke_begin(engine.as_mut_ptr(), 12, 1, 0, &raw const brush),
            InkFfiStatus::Ok
        );
        assert_eq!(
            ink_push_samples(engine.as_mut_ptr(), scribble.as_ptr(), scribble.len()),
            InkFfiStatus::Ok
        );
        let mut gesture = 99u8;
        assert_eq!(
            ink_stroke_end(
                engine.as_mut_ptr(),
                verts.as_mut_ptr().cast(),
                verts.len(),
                patch.as_mut_ptr(),
                &raw mut gesture,
            ),
            InkFfiStatus::Ok
        );
        assert_eq!(gesture, 2, "dense scribble must trigger ScribbleErased (2)");

        let mut remaining_hits = 99usize;
        assert_eq!(
            ink_hit_test_rect(
                engine.as_ptr(),
                90.0,
                380.0,
                190.0,
                420.0,
                ptr::null_mut(),
                ptr::null_mut(),
                0,
                &raw mut remaining_hits,
            ),
            InkFfiStatus::Ok
        );
        assert_eq!(remaining_hits, 0);

        let mut splits = [MaybeUninit::<EraserSplitDescriptorC>::uninit(); 4];
        let mut pts = [MaybeUninit::<StrokePoint>::uninit(); 4];
        let (mut s_written, mut p_written) = (0usize, 0usize);
        assert_eq!(
            ink_eraser_drain_splits(
                engine.as_mut_ptr(),
                splits.as_mut_ptr().cast(),
                splits.len(),
                &raw mut s_written,
                pts.as_mut_ptr().cast(),
                pts.len(),
                &raw mut p_written,
            ),
            InkFfiStatus::Ok
        );
        assert_eq!((s_written, p_written), (1, 0));
        let desc = splits[0].assume_init();
        assert_eq!(
            (desc.removed_id_lo, desc.removed_id_hi),
            (target_lo, target_hi)
        );
        assert_eq!(desc.flags, ERASER_FLAG_WHOLE_REMOVED);
    }
}

#[test]
fn page_hydration_hit_test_and_remove_stroke() {
    let mut engine = TestEngine::new(4096, 1024);
    let pen = fountain_brush();
    let hl = highlighter_brush();
    let stroke_a = horizontal_stroke(0.0, 50.0, 20, 4.0);
    let stroke_b = horizontal_stroke(0.0, 50.0, 20, 12.0);

    // SAFETY: Valid engine and aligned buffers.
    unsafe {
        assert_eq!(ink_page_clear(engine.as_mut_ptr()), InkFfiStatus::Ok);
        assert_eq!(
            ink_page_upsert_stroke(
                engine.as_mut_ptr(),
                1001,
                1,
                0,
                &raw const pen,
                stroke_a.as_ptr(),
                stroke_a.len(),
            ),
            InkFfiStatus::Ok
        );
        assert_eq!(
            ink_page_upsert_stroke(
                engine.as_mut_ptr(),
                1002,
                1,
                0,
                &raw const hl,
                stroke_b.as_ptr(),
                stroke_b.len(),
            ),
            InkFfiStatus::Ok
        );

        let mut count = 0usize;
        assert_eq!(
            ink_hit_test_rect(
                engine.as_ptr(),
                40.0,
                40.0,
                60.0,
                60.0,
                ptr::null_mut(),
                ptr::null_mut(),
                0,
                &raw mut count,
            ),
            InkFfiStatus::Ok
        );
        assert_eq!(count, 2);

        let (mut tiny_lo, mut tiny_hi) = ([0u64; 1], [0u64; 1]);
        assert_eq!(
            ink_hit_test_rect(
                engine.as_ptr(),
                40.0,
                40.0,
                60.0,
                60.0,
                tiny_lo.as_mut_ptr(),
                tiny_hi.as_mut_ptr(),
                1,
                &raw mut count,
            ),
            InkFfiStatus::BufferTooSmall
        );
        assert_eq!(count, 2);

        assert_eq!(
            ink_page_remove_stroke(engine.as_mut_ptr(), 1001, 1),
            InkFfiStatus::Ok
        );
        assert_eq!(
            ink_hit_test_rect(
                engine.as_ptr(),
                40.0,
                40.0,
                60.0,
                60.0,
                ptr::null_mut(),
                ptr::null_mut(),
                0,
                &raw mut count,
            ),
            InkFfiStatus::Ok
        );
        assert_eq!(count, 1);
    }
}

type PageRenderer<T> =
    unsafe extern "C" fn(*mut InkEngine, u64, u64, *mut T, usize, *mut StrokePatchHeader) -> u64;

const RIBBON_MARKER: InkRibbonVertex = InkRibbonVertex {
    pos: [-500.0; 2],
    rgba_packed: 5,
    edge_dist: 5.0,
    arc_length: 5.0,
    flags: 5,
};
const STAMP_MARKER: StampInstance = StampInstance {
    center: [-500.0; 2],
    size: [5.0; 2],
    rotation_rad: 5.0,
    opacity: 5.0,
    rgba_packed: 5,
    texture_slot_and_seed: 5,
};
const PATCH_MARKER: StrokePatchHeader = StrokePatchHeader {
    stroke_id_lo: 5,
    stroke_id_hi: 5,
    first_vertex_offset: 5,
    vertex_count: 5,
    frozen_vertex_count: 5,
    stamp_count: 5,
    dirty_min: [-500.0; 2],
    dirty_max: [-490.0; 2],
};

fn store_test_stroke(engine: &mut TestEngine, brush: BrushConfigC, points: &[StrokePoint]) {
    // SAFETY: Both inputs are live for the serialized upsert.
    unsafe {
        assert_eq!(
            ink_page_upsert_stroke(
                engine.as_mut_ptr(),
                11,
                22,
                0,
                &raw const brush,
                points.as_ptr(),
                points.len()
            ),
            InkFfiStatus::Ok
        );
    }
}

fn check_page_retry<T: Copy + PartialEq + core::fmt::Debug>(
    render: PageRenderer<T>,
    marker: T,
    brush: BrushConfigC,
    mut engine: TestEngine,
) {
    store_test_stroke(&mut engine, brush, &horizontal_stroke(10.0, 20.0, 4, 2.5));
    let eng = engine.as_mut_ptr();
    let mut output = [marker; 512];
    let mut patch = PATCH_MARKER;
    // SAFETY: The non-overlapping buffers cover every requested capacity.
    unsafe {
        for cap in [0, 1] {
            assert_eq!(
                render(eng, 11, 22, output.as_mut_ptr(), cap, &raw mut patch),
                PACKED_ERROR_SENTINEL
            );
            assert_eq!(ink_get_last_error(eng), InkFfiStatus::BufferTooSmall);
            assert_eq!(output, [marker; 512]);
            assert_eq!(patch, PATCH_MARKER);
        }
        let packed = render(
            eng,
            11,
            22,
            output.as_mut_ptr(),
            output.len(),
            &raw mut patch,
        );
        assert_eq!(ink_get_last_error(eng), InkFfiStatus::Ok);
        let (offset, count) = unpack_delta(packed).expect("stored stroke retry");
        assert_eq!(offset, 0);
        let written = count as usize;
        assert!((2..output.len()).contains(&written));
        assert!(output[..written].iter().all(|v| *v != marker));
        assert!(output[written..].iter().all(|v| *v == marker));
        assert_ne!(patch, PATCH_MARKER);
        assert_eq!(
            render(eng, 11, 22, output.as_mut_ptr(), written, ptr::null_mut()),
            packed
        );
        assert_eq!(ink_get_last_error(eng), InkFfiStatus::Ok);
    }
}

#[test]
fn page_render_retries_only_short_output_and_writes_just_the_prefix() {
    check_page_retry(
        ink_page_render_ribbon_into,
        RIBBON_MARKER,
        fountain_brush(),
        TestEngine::new(512, 1),
    );
    check_page_retry(
        ink_page_render_stamps_into,
        STAMP_MARKER,
        pencil_brush(),
        TestEngine::new(1, 512),
    );
}

fn check_page_exhaustion<T: Copy + PartialEq + core::fmt::Debug>(
    render: PageRenderer<T>,
    marker: T,
    brush: BrushConfigC,
    mut engine: TestEngine,
    points: &[StrokePoint],
    cap: usize,
) {
    store_test_stroke(&mut engine, brush, points);
    let eng = engine.as_mut_ptr();
    let mut output = [marker; 512];
    let mut patch = PATCH_MARKER;
    // SAFETY: The output array covers cap, and the patch is a distinct object.
    unsafe {
        assert_eq!(
            render(eng, 11, 22, output.as_mut_ptr(), cap, &raw mut patch),
            PACKED_ERROR_SENTINEL
        );
        assert_eq!(ink_get_last_error(eng), InkFfiStatus::OutOfMemory);
    }
    assert_eq!(output, [marker; 512]);
    assert_eq!(patch, PATCH_MARKER);
}

/// The capacity of the engine is no limit for a stroke: some seconds of writing need more
/// vertices, and the stroke must not vanish when the pen lifts or the page is opened again.
#[test]
fn page_render_draws_strokes_larger_than_the_nominal_capacity() {
    let points: Vec<StrokePoint> = horizontal_stroke(0.0, 0.0, 3_000, 2.5)
        .into_iter()
        .enumerate()
        .map(|(index, point)| StrokePoint {
            x: index as f32 * 0.5,
            y: 200.0 + 40.0 * (index as f32 * 0.2).sin(),
            ..point
        })
        .collect();
    let mut engine = TestEngine::new(16_384, 8_192);
    store_test_stroke(&mut engine, fountain_brush(), &points);
    let mut output = vec![RIBBON_MARKER; 200_000];
    let mut patch = PATCH_MARKER;
    // SAFETY: The output holds every vertex it claims to, and the patch is a distinct object.
    let packed = unsafe {
        ink_page_render_ribbon_into(
            engine.as_mut_ptr(),
            11,
            22,
            output.as_mut_ptr(),
            output.len(),
            &raw mut patch,
        )
    };
    assert_ne!(packed, PACKED_ERROR_SENTINEL);
    assert!(patch.vertex_count > 16_384, "{}", patch.vertex_count);
    assert!(patch.dirty_min[0] < 1.0 && patch.dirty_max[0] > 1_499.0);
}

#[test]
fn page_render_brush_scratch_exhaustion_takes_priority_over_caller_capacity() {
    // One point beyond ribbon scratch and a segment requiring more than 8192 stamps.
    let ribbon = horizontal_stroke(0.0, 0.0, 16_384, 2.5);
    let stamps = [ribbon[0], ribbon[16_384]];
    check_page_exhaustion(
        ink_page_render_ribbon_into,
        RIBBON_MARKER,
        fountain_brush(),
        TestEngine::new(200_000, 1),
        &ribbon,
        1,
    );
    check_page_exhaustion(
        ink_page_render_stamps_into,
        STAMP_MARKER,
        pencil_brush(),
        TestEngine::new(1, 200_000),
        &stamps,
        1,
    );
}

fn check_page_rejections<T: Copy + PartialEq + core::fmt::Debug>(
    render: PageRenderer<T>,
    marker: T,
    brush: BrushConfigC,
    wrong_kind: BrushConfigC,
) {
    let mut engine = TestEngine::new(512, 512);
    let points = horizontal_stroke(0.0, 0.0, 4, 2.5);
    let mut output = [marker; 512];
    let mut patch = PATCH_MARKER;
    let dst = output.as_mut_ptr();
    let header = &raw mut patch;
    let laser = BrushDescriptor::preset(BrushKind::LaserPointer).to_brush_config_c();
    // SAFETY: Deliberately invalid pointers and lengths must be rejected before access.
    unsafe {
        for invalid in [wrong_kind, laser] {
            store_test_stroke(&mut engine, invalid, &points);
            assert_eq!(
                render(engine.as_mut_ptr(), 11, 22, dst, output.len(), header),
                PACKED_ERROR_SENTINEL
            );
            assert_eq!(
                ink_get_last_error(engine.as_ptr()),
                InkFfiStatus::InvalidArgument
            );
        }
        store_test_stroke(&mut engine, brush, &points);
        let eng = engine.as_mut_ptr();
        assert_eq!(
            render(ptr::null_mut(), 11, 22, dst, output.len(), header),
            PACKED_ERROR_SENTINEL
        );
        for (lo, hi) in [(11, 23), (12, 22)] {
            assert_eq!(
                render(eng, lo, hi, dst, output.len(), header),
                PACKED_ERROR_SENTINEL
            );
            assert_eq!(ink_get_last_error(eng), InkFfiStatus::InvalidArgument);
        }
        for cap in [0, output.len()] {
            assert_eq!(
                render(eng, 11, 22, ptr::null_mut(), cap, header),
                PACKED_ERROR_SENTINEL
            );
            assert_eq!(ink_get_last_error(eng), InkFfiStatus::NullPointer);
        }
        for (out, cap, patch_ptr) in [
            (dst.wrapping_byte_add(1), output.len() - 1, header),
            (dst, output.len(), header.wrapping_byte_add(1)),
            (dst, isize::MAX as usize / size_of::<T>() + 1, header),
            (dst, usize::MAX, header),
        ] {
            assert_eq!(
                render(eng, 11, 22, out, cap, patch_ptr),
                PACKED_ERROR_SENTINEL
            );
            assert_eq!(ink_get_last_error(eng), InkFfiStatus::InvalidArgument);
        }
    }
    assert_eq!(output, [marker; 512]);
    assert_eq!(patch, PATCH_MARKER);
}

#[test]
fn page_render_rejects_unknown_ids_laser_wrong_output_and_invalid_pointers() {
    check_page_rejections(
        ink_page_render_ribbon_into,
        RIBBON_MARKER,
        fountain_brush(),
        pencil_brush(),
    );
    check_page_rejections(
        ink_page_render_stamps_into,
        STAMP_MARKER,
        pencil_brush(),
        fountain_brush(),
    );
}

#[test]
fn eraser_highlighter_only_and_whole_stroke_modes() {
    let mut engine = TestEngine::new(4096, 1024);
    let pen = fountain_brush();
    let hl = highlighter_brush();
    let stroke_a = horizontal_stroke(0.0, 50.0, 20, 4.0);
    let stroke_b = horizontal_stroke(0.0, 50.0, 20, 12.0);
    let mut erased_lo = [MaybeUninit::<u64>::uninit(); 4];
    let mut erased_hi = [MaybeUninit::<u64>::uninit(); 4];
    let mut erased_count = 0usize;

    // SAFETY: Valid engine and aligned buffers.
    unsafe {
        assert_eq!(
            ink_page_upsert_stroke(
                engine.as_mut_ptr(),
                1001,
                1,
                0,
                &raw const pen,
                stroke_a.as_ptr(),
                stroke_a.len(),
            ),
            InkFfiStatus::Ok
        );
        assert_eq!(
            ink_page_upsert_stroke(
                engine.as_mut_ptr(),
                1002,
                1,
                0,
                &raw const hl,
                stroke_b.as_ptr(),
                stroke_b.len(),
            ),
            InkFfiStatus::Ok
        );

        // Mode 2: HighlighterOnly erases 1002 and preserves pen 1001
        assert_eq!(
            ink_eraser_move_slice(
                engine.as_mut_ptr(),
                50.0,
                50.0,
                10.0,
                2,
                erased_lo.as_mut_ptr().cast(),
                erased_hi.as_mut_ptr().cast(),
                4,
                &raw mut erased_count,
            ),
            InkFfiStatus::Ok
        );
        assert_eq!(erased_count, 1);
        assert_eq!(erased_lo[0].assume_init(), 1002);
        assert_eq!(erased_hi[0].assume_init(), 1);

        // Mode 0: WholeStroke erases remaining pen 1001
        assert_eq!(
            ink_eraser_move_slice(
                engine.as_mut_ptr(),
                50.0,
                50.0,
                10.0,
                0,
                erased_lo.as_mut_ptr().cast(),
                erased_hi.as_mut_ptr().cast(),
                4,
                &raw mut erased_count,
            ),
            InkFfiStatus::Ok
        );
        assert_eq!(erased_count, 1);
        assert_eq!(erased_lo[0].assume_init(), 1001);
    }
}

unsafe fn query_split_counts(eng: *mut InkEngine) -> (usize, usize) {
    let (mut req_s, mut req_p) = (0usize, 0usize);
    // SAFETY: Caller passes a valid live engine pointer.
    let status = unsafe {
        ink_eraser_drain_splits(
            eng,
            ptr::null_mut(),
            0,
            &raw mut req_s,
            ptr::null_mut(),
            0,
            &raw mut req_p,
        )
    };
    assert_eq!(status, InkFfiStatus::Ok);
    (req_s, req_p)
}

#[test]
fn precision_vector_slice_and_drain_splits_with_buffer_too_small_retry() {
    let mut engine = TestEngine::new(4096, 1024);
    let pen = fountain_brush();
    let long_stroke = horizontal_stroke(0.0, 50.0, 40, 4.0);
    let mut erased_lo = [MaybeUninit::<u64>::uninit(); 4];
    let mut erased_hi = [MaybeUninit::<u64>::uninit(); 4];
    let mut erased_count = 0usize;

    // SAFETY: Valid engine and aligned buffers.
    unsafe {
        assert_eq!(
            ink_page_upsert_stroke(
                engine.as_mut_ptr(),
                3001,
                7,
                0,
                &raw const pen,
                long_stroke.as_ptr(),
                long_stroke.len(),
            ),
            InkFfiStatus::Ok
        );
        assert_eq!(
            ink_eraser_move_slice(
                engine.as_mut_ptr(),
                100.0,
                50.0,
                14.0,
                1,
                erased_lo.as_mut_ptr().cast(),
                erased_hi.as_mut_ptr().cast(),
                4,
                &raw mut erased_count,
            ),
            InkFfiStatus::Ok
        );
        assert_eq!((erased_count, erased_lo[0].assume_init()), (1, 3001));

        let (req_s, req_p) = query_split_counts(engine.as_mut_ptr());
        assert!(req_s >= 2 && req_p >= 4);

        let mut tiny_s = [MaybeUninit::<EraserSplitDescriptorC>::uninit(); 1];
        let mut tiny_p = [MaybeUninit::<StrokePoint>::uninit(); 1];
        let (mut retry_s, mut retry_p) = (0usize, 0usize);
        assert_eq!(
            ink_eraser_drain_splits(
                engine.as_mut_ptr(),
                tiny_s.as_mut_ptr().cast(),
                1,
                &raw mut retry_s,
                tiny_p.as_mut_ptr().cast(),
                1,
                &raw mut retry_p,
            ),
            InkFfiStatus::BufferTooSmall
        );
        assert_eq!((retry_s, retry_p), (req_s, req_p));

        let mut full_s = vec![MaybeUninit::<EraserSplitDescriptorC>::uninit(); req_s];
        let mut full_p = vec![MaybeUninit::<StrokePoint>::uninit(); req_p];
        let (mut ds, mut dp) = (0usize, 0usize);
        assert_eq!(
            ink_eraser_drain_splits(
                engine.as_mut_ptr(),
                full_s.as_mut_ptr().cast(),
                full_s.len(),
                &raw mut ds,
                full_p.as_mut_ptr().cast(),
                full_p.len(),
                &raw mut dp,
            ),
            InkFfiStatus::Ok
        );
        assert_eq!((ds, dp), (req_s, req_p));

        let descs =
            core::slice::from_raw_parts(full_s.as_ptr().cast::<EraserSplitDescriptorC>(), ds);
        for desc in descs {
            assert_eq!((desc.removed_id_lo, desc.removed_id_hi), (3001, 7));
            assert!(desc.replacement_id_lo != 0 && desc.replacement_id_hi != 0);
            assert_eq!(desc.flags, ERASER_FLAG_SPLIT_REPLACEMENT);
            let end = (desc.first_point_offset as usize) + (desc.point_count as usize);
            assert!(desc.point_count > 0 && end <= dp);
        }

        assert_eq!(query_split_counts(engine.as_mut_ptr()), (0, 0));
    }
}

#[test]
fn safety_handles_sentinels_and_stroke_not_active_guards() {
    assert!(ink_engine_create(usize::MAX, 0).is_null());
    assert!(ink_engine_create(0, usize::MAX).is_null());

    let sentinel_eng: *mut InkEngine = ptr::without_provenance_mut(usize::MAX);
    let misaligned_eng: *mut InkEngine = ptr::without_provenance_mut(1);
    let mut engine = TestEngine::new(1024, 512);
    let sample_ok = make_sample(10.0, 10.0, 0.01);
    let mut verts = [MaybeUninit::<InkVertex>::uninit(); 64];
    let mut rverts = [MaybeUninit::<InkRibbonVertex>::uninit(); 64];
    let mut stamps = [MaybeUninit::<StampInstance>::uninit(); 64];

    // SAFETY: Null, sentinel, misaligned handles and inactive-stroke calls are guarded by contract.
    unsafe {
        ink_engine_destroy(ptr::null_mut());
        ink_engine_destroy(sentinel_eng);
        ink_engine_destroy(misaligned_eng);

        assert_eq!(ink_get_last_error(ptr::null()), InkFfiStatus::NullPointer);
        assert_eq!(
            ink_get_last_error(sentinel_eng),
            InkFfiStatus::InvalidHandle
        );
        if align_of::<InkEngine>() > 1 {
            assert_eq!(
                ink_get_last_error(misaligned_eng),
                InkFfiStatus::InvalidHandle
            );
        }

        assert_eq!(
            ink_push_samples(engine.as_mut_ptr(), &raw const sample_ok, 1),
            InkFfiStatus::StrokeNotActive
        );
        assert_eq!(
            ink_get_last_error(engine.as_ptr()),
            InkFfiStatus::StrokeNotActive
        );
        assert_eq!(
            ink_update_force(engine.as_mut_ptr(), 1, 0.5, 1.0, 0.0),
            InkFfiStatus::StrokeNotActive
        );
        assert_eq!(
            ink_set_predicted_samples(engine.as_mut_ptr(), &raw const sample_ok, 1),
            InkFfiStatus::StrokeNotActive
        );
        assert_eq!(
            ink_tessellate_into(
                engine.as_mut_ptr(),
                verts.as_mut_ptr().cast(),
                64,
                ptr::null_mut()
            ),
            PACKED_ERROR_SENTINEL
        );
        assert_eq!(
            ink_get_last_error(engine.as_ptr()),
            InkFfiStatus::StrokeNotActive
        );
        assert_eq!(
            ink_tessellate_ribbon_into(
                engine.as_mut_ptr(),
                rverts.as_mut_ptr().cast(),
                64,
                ptr::null_mut()
            ),
            PACKED_ERROR_SENTINEL
        );
        assert_eq!(
            ink_tessellate_stamps_into(
                engine.as_mut_ptr(),
                stamps.as_mut_ptr().cast(),
                64,
                ptr::null_mut()
            ),
            PACKED_ERROR_SENTINEL
        );
        assert_eq!(
            ink_stroke_end(
                engine.as_mut_ptr(),
                verts.as_mut_ptr().cast(),
                64,
                ptr::null_mut(),
                ptr::null_mut()
            ),
            InkFfiStatus::StrokeNotActive
        );
        assert_eq!(
            ink_stroke_begin(engine.as_mut_ptr(), 1, 1, 0, ptr::null()),
            InkFfiStatus::NullPointer
        );
        assert_eq!(
            ink_stroke_begin(
                engine.as_mut_ptr(),
                1,
                1,
                0,
                ptr::without_provenance(usize::MAX)
            ),
            InkFfiStatus::InvalidArgument
        );
        assert_eq!(
            ink_stroke_begin(engine.as_mut_ptr(), 1, 1, 0, ptr::without_provenance(1)),
            InkFfiStatus::InvalidArgument
        );
    }
}

#[test]
fn safety_atomic_invalid_sample_batch_and_output_pointer_rejection() {
    let mut engine = TestEngine::new(1024, 512);
    let brush = fountain_brush();
    let mut verts = [MaybeUninit::<InkVertex>::uninit(); 64];

    // SAFETY: Valid engine and aligned buffers.
    unsafe {
        assert_eq!(
            ink_stroke_begin(engine.as_mut_ptr(), 42, 7, 0, &raw const brush),
            InkFfiStatus::Ok
        );
        assert_eq!(
            ink_stroke_begin(engine.as_mut_ptr(), 43, 7, 0, &raw const brush),
            InkFfiStatus::InvalidArgument
        );

        let mut bad = [
            make_sample(1.0, 1.0, 0.01),
            make_sample(f32::NAN, 2.0, 0.02),
        ];
        assert_eq!(
            ink_push_samples(engine.as_mut_ptr(), bad.as_ptr(), bad.len()),
            InkFfiStatus::InvalidArgument
        );
        bad[1] = make_sample(2.0, f32::INFINITY, 0.02);
        assert_eq!(
            ink_push_samples(engine.as_mut_ptr(), bad.as_ptr(), bad.len()),
            InkFfiStatus::InvalidArgument
        );
        bad[1] = make_sample(2.0, 2.0, 0.02);
        bad[1].zoom_scale = 0.0;
        assert_eq!(
            ink_push_samples(engine.as_mut_ptr(), bad.as_ptr(), bad.len()),
            InkFfiStatus::InvalidArgument
        );
        bad[1].zoom_scale = -1.5;
        assert_eq!(
            ink_push_samples(engine.as_mut_ptr(), bad.as_ptr(), bad.len()),
            InkFfiStatus::InvalidArgument
        );
        let back_ts = [make_sample(1.0, 1.0, 0.05), make_sample(2.0, 2.0, 0.04)];
        assert_eq!(
            ink_push_samples(engine.as_mut_ptr(), back_ts.as_ptr(), back_ts.len()),
            InkFfiStatus::InvalidArgument
        );

        // Atomic guarantee: 0 samples were added from any rejected batch
        let empty = ink_tessellate_into(
            engine.as_mut_ptr(),
            verts.as_mut_ptr().cast(),
            verts.len(),
            ptr::null_mut(),
        );
        assert_eq!(unpack_delta(empty), Some((0, 0)));

        assert_eq!(
            ink_tessellate_into(engine.as_mut_ptr(), ptr::null_mut(), 8, ptr::null_mut()),
            PACKED_ERROR_SENTINEL
        );
        assert_eq!(
            ink_get_last_error(engine.as_ptr()),
            InkFfiStatus::NullPointer
        );
        assert_eq!(
            ink_tessellate_into(
                engine.as_mut_ptr(),
                ptr::without_provenance_mut(1),
                8,
                ptr::null_mut()
            ),
            PACKED_ERROR_SENTINEL
        );
        assert_eq!(
            ink_get_last_error(engine.as_ptr()),
            InkFfiStatus::InvalidArgument
        );
        assert_eq!(
            ink_tessellate_into(
                engine.as_mut_ptr(),
                verts.as_mut_ptr().cast(),
                usize::MAX,
                ptr::null_mut()
            ),
            PACKED_ERROR_SENTINEL
        );
        assert_eq!(
            ink_get_last_error(engine.as_ptr()),
            InkFfiStatus::InvalidArgument
        );
    }
}

#[test]
fn safety_buffer_too_small_grow_and_retry_on_tessellate_and_stroke_end() {
    let mut engine = TestEngine::new(1024, 512);
    let brush = fountain_brush();
    let batch = [
        make_sample(0.0, 0.0, 0.10),
        make_sample(20.0, 5.0, 0.11),
        make_sample(45.0, 12.0, 0.12),
    ];
    let mut tiny_full = [MaybeUninit::<InkVertex>::uninit(); 2];
    let mut big_full = vec![MaybeUninit::<InkVertex>::uninit(); 2048];
    let mut tiny_rib = [MaybeUninit::<InkRibbonVertex>::uninit(); 2];
    let mut big_rib = vec![MaybeUninit::<InkRibbonVertex>::uninit(); 2048];

    // SAFETY: Valid engine and aligned buffers.
    unsafe {
        assert_eq!(
            ink_stroke_begin(engine.as_mut_ptr(), 44, 7, 0, &raw const brush),
            InkFfiStatus::Ok
        );
        assert_eq!(
            ink_push_samples(engine.as_mut_ptr(), batch.as_ptr(), batch.len()),
            InkFfiStatus::Ok
        );

        assert_eq!(
            ink_tessellate_into(
                engine.as_mut_ptr(),
                tiny_full.as_mut_ptr().cast(),
                2,
                ptr::null_mut()
            ),
            PACKED_ERROR_SENTINEL
        );
        assert_eq!(
            ink_get_last_error(engine.as_ptr()),
            InkFfiStatus::BufferTooSmall
        );
        let ok_full = ink_tessellate_into(
            engine.as_mut_ptr(),
            big_full.as_mut_ptr().cast(),
            big_full.len(),
            ptr::null_mut(),
        );
        assert!(unpack_delta(ok_full).is_some_and(|(_, cnt)| cnt > 2));

        assert_eq!(
            ink_tessellate_ribbon_into(
                engine.as_mut_ptr(),
                tiny_rib.as_mut_ptr().cast(),
                2,
                ptr::null_mut()
            ),
            PACKED_ERROR_SENTINEL
        );
        assert_eq!(
            ink_get_last_error(engine.as_ptr()),
            InkFfiStatus::BufferTooSmall
        );
        let ok_rib = ink_tessellate_ribbon_into(
            engine.as_mut_ptr(),
            big_rib.as_mut_ptr().cast(),
            big_rib.len(),
            ptr::null_mut(),
        );
        assert!(unpack_delta(ok_rib).is_some_and(|(_, cnt)| cnt > 2));

        assert_eq!(
            ink_stroke_end(
                engine.as_mut_ptr(),
                tiny_full.as_mut_ptr().cast(),
                2,
                ptr::null_mut(),
                ptr::null_mut(),
            ),
            InkFfiStatus::BufferTooSmall
        );
        let mut gesture = MaybeUninit::<u8>::uninit();
        assert_eq!(
            ink_stroke_end(
                engine.as_mut_ptr(),
                big_full.as_mut_ptr().cast(),
                big_full.len(),
                ptr::null_mut(),
                gesture.as_mut_ptr(),
            ),
            InkFfiStatus::Ok
        );
        let _ = gesture.assume_init();

        assert_eq!(
            ink_push_samples(engine.as_mut_ptr(), batch.as_ptr(), 1),
            InkFfiStatus::StrokeNotActive
        );
    }
}

#[test]
fn android_jni_handle_helpers_and_16kb_alignment_contract() {
    assert_eq!(ANDROID_ELF_PAGE_ALIGNMENT, 16_384);
    assert!(handle_from_jlong(0).is_null());
    assert!(handle_from_jlong(-1).is_null());
    assert_eq!(handle_to_jlong(ptr::null_mut()), 0);
    assert_eq!(handle_to_jlong(ptr::without_provenance_mut(usize::MAX)), 0);

    let mut engine = TestEngine::new(256, 256);
    let jlong = handle_to_jlong(engine.as_mut_ptr());
    assert!(jlong > 0);
    assert_eq!(handle_from_jlong(jlong), engine.as_mut_ptr());
}
