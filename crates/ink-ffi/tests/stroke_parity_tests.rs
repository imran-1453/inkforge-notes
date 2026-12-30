//! A stroke must look the same in every C-ABI path: live 24-byte ribbon, live 56-byte full,
//! `ink_stroke_end`, and reopened from `ink_stroke_export_points`.

use core::ptr;
use std::cell::RefCell;

use ink_brushes::{BrushDescriptor, BrushEngine, BrushKind, BrushRenderOutput, UnderlinePattern};
use ink_contracts::{
    pack_premul_rgba8, unpack_premul_rgba8, BrushConfigC, InkFfiStatus, InkRibbonVertex, InkVertex,
    RawTouchSample, StampInstance, StrokePatchHeader, StrokePoint,
};
use ink_ffi::packing::unpack_delta;
use ink_ffi::{
    ink_engine_create, ink_engine_destroy, ink_get_last_error, ink_hit_test_rect, ink_page_clear,
    ink_page_render_ribbon_into, ink_page_render_stamps_into, ink_page_upsert_stroke,
    ink_push_samples, ink_set_predicted_samples, ink_stroke_begin, ink_stroke_cancel,
    ink_stroke_end, ink_stroke_export_points, ink_tessellate_into, ink_tessellate_ribbon_into,
    ink_tessellate_stamps_into, InkEngine,
};
use ink_math::TouchPhase;

const ID_LO: u64 = 0x1122_3344_5566_7788;
const ID_HI: u64 = 0x99AA_BBCC_DDEE_FF00;
const STROKE_SEED: u64 = ID_LO ^ ID_HI.rotate_left(17);
const VERTEX_FLAG_PREDICTED: u32 = 1 << 1;
const OUT_CAPACITY: usize = 200_000;

struct Finished {
    vertices: Vec<InkVertex>,
    points: Vec<StrokePoint>,
    patch: StrokePatchHeader,
    gesture: u8,
}

struct Engine(*mut InkEngine);

impl Engine {
    fn drawing(brush: &BrushConfigC, samples: &[RawTouchSample]) -> Self {
        let engine = IDLE_ENGINES
            .with_borrow_mut(Vec::pop)
            .unwrap_or_else(|| ink_engine_create(16_384, 4096));
        let engine = Self(engine);
        assert!(!engine.0.is_null());
        // SAFETY: The engine is live and both inputs are valid for reads.
        unsafe {
            assert_eq!(
                ink_stroke_begin(engine.0, ID_LO, ID_HI, 0, ptr::from_ref(brush)),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_push_samples(engine.0, samples.as_ptr(), samples.len()),
                InkFfiStatus::Ok
            );
        }
        engine
    }

    fn predict(&self, samples: &[RawTouchSample]) {
        // SAFETY: The engine is live and `samples` is valid for reads.
        let status = unsafe { ink_set_predicted_samples(self.0, samples.as_ptr(), samples.len()) };
        assert_eq!(status, InkFfiStatus::Ok);
    }

    fn collect<T: Copy>(
        &self,
        tessellate: unsafe extern "C" fn(
            *mut InkEngine,
            *mut T,
            usize,
            *mut StrokePatchHeader,
        ) -> u64,
    ) -> (Vec<T>, StrokePatchHeader) {
        let mut out = Vec::<T>::with_capacity(OUT_CAPACITY);
        let mut patch = StrokePatchHeader::default();
        // SAFETY: The engine is live and `out` is writable for `OUT_CAPACITY` elements.
        let packed = unsafe { tessellate(self.0, out.as_mut_ptr(), OUT_CAPACITY, &raw mut patch) };
        // SAFETY: The engine is live.
        let error = unsafe { ink_get_last_error(self.0) };
        let (offset, count) = unpack_delta(packed).unwrap_or_else(|| panic!("failed: {error:?}"));
        assert_eq!(offset, 0);
        // SAFETY: The call wrote the first `count` elements.
        unsafe { out.set_len(count as usize) };
        (out, patch)
    }

    fn ribbon(&self) -> (Vec<InkRibbonVertex>, StrokePatchHeader) {
        self.collect(ink_tessellate_ribbon_into)
    }

    fn full(&self) -> (Vec<InkVertex>, StrokePatchHeader) {
        self.collect(ink_tessellate_into)
    }

    fn stamps(&self) -> (Vec<StampInstance>, StrokePatchHeader) {
        self.collect(ink_tessellate_stamps_into)
    }

    fn end(self) -> Finished {
        let (status, finished) = self.finish();
        assert_eq!(status, InkFfiStatus::Ok);
        finished
    }

    /// Lifts the pen and exports the points, whatever `ink_stroke_end` reports.
    fn finish(&self) -> (InkFfiStatus, Finished) {
        let mut vertices = Vec::<InkVertex>::with_capacity(OUT_CAPACITY);
        let mut patch = StrokePatchHeader::default();
        let mut gesture = 99;
        let mut points = Vec::<StrokePoint>::with_capacity(OUT_CAPACITY);
        let status;
        let mut written = 0;
        // SAFETY: The engine is live, every output is writable for the length passed with it, and
        // the calls report how many elements they wrote.
        unsafe {
            status = ink_stroke_end(
                self.0,
                vertices.as_mut_ptr(),
                OUT_CAPACITY,
                &raw mut patch,
                &raw mut gesture,
            );
            assert_eq!(
                ink_stroke_export_points(
                    self.0,
                    points.as_mut_ptr(),
                    OUT_CAPACITY,
                    &raw mut written
                ),
                InkFfiStatus::Ok
            );
            vertices.set_len(patch.vertex_count as usize);
            points.set_len(written);
        }
        let finished = Finished {
            vertices,
            points,
            patch,
            gesture,
        };
        (status, finished)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // SAFETY: The engine is live.
        unsafe {
            ink_stroke_cancel(self.0);
            ink_page_clear(self.0);
        }
        // An app keeps one engine for all its strokes; creating one per stroke is slow.
        IDLE_ENGINES.with_borrow_mut(|engines| engines.push(self.0));
    }
}

thread_local! {
    static IDLE_ENGINES: RefCell<Vec<*mut InkEngine>> = const { RefCell::new(Vec::new()) };
    static REOPENING_ENGINE: RefCell<BrushEngine> = RefCell::new(BrushEngine::new());
}

// MARK: Brushes and strokes

fn brush(kind: BrushKind, width: f32, opacity: f32) -> BrushConfigC {
    let mut cfg = BrushDescriptor::preset(kind).to_brush_config_c();
    cfg.base_width = width;
    cfg.opacity = opacity;
    cfg.rgba_packed = pack_premul_rgba8(200, 120, 40, 255);
    cfg
}

fn patterned(kind: BrushKind, pattern: UnderlinePattern, snap: bool, lock: bool) -> BrushConfigC {
    let mut desc = BrushDescriptor::preset(kind);
    desc.underline_pattern = pattern;
    desc.straight_line_snap = snap;
    desc.horizontal_lock = lock;
    desc.to_brush_config_c()
}

/// The ballpoint always draws its base width, whatever width range the configuration carries.
fn ballpoint_with_width_range(width: f32) -> BrushConfigC {
    BrushConfigC {
        width_source: 1,
        min_width_mul: 0.4,
        max_width_mul: 2.02,
        ..brush(BrushKind::Ballpoint, width, 1.0)
    }
}

/// Every brush that is drawn as a ribbon, including the pattern and snapping variants.
fn ribbon_brushes() -> Vec<(&'static str, BrushConfigC)> {
    use UnderlinePattern as P;
    vec![
        ("fountain", brush(BrushKind::Fountain, 3.0, 1.0)),
        ("fountain 0.5", brush(BrushKind::Fountain, 6.0, 0.5)),
        ("flow", brush(BrushKind::Flow, 4.0, 0.8)),
        ("ballpoint", brush(BrushKind::Ballpoint, 3.0, 1.0)),
        ("ballpoint with range", ballpoint_with_width_range(3.0)),
        ("ballpoint 0.6", brush(BrushKind::Ballpoint, 1.5, 0.6)),
        ("calligraphy", brush(BrushKind::ItalicCalligraphy, 5.0, 0.9)),
        ("highlighter", brush(BrushKind::Highlighter, 14.0, 0.35)),
        ("technical", brush(BrushKind::TechnicalUnderline, 2.0, 0.7)),
        ("dashed", brush(BrushKind::DashedPen, 2.0, 0.7)),
        ("dotted", brush(BrushKind::DottedPen, 3.0, 0.7)),
        ("tape", brush(BrushKind::MaskingTape, 16.0, 0.9)),
        (
            "wave",
            patterned(BrushKind::Ballpoint, P::Wave, false, false),
        ),
        (
            "zigzag",
            patterned(BrushKind::Ballpoint, P::ZigZag, false, false),
        ),
        (
            "double",
            patterned(BrushKind::Ballpoint, P::Double, false, false),
        ),
        (
            "straight highlighter",
            patterned(BrushKind::Highlighter, P::Single, true, false),
        ),
        (
            "locked underline",
            patterned(BrushKind::TechnicalUnderline, P::Single, false, true),
        ),
    ]
}

fn sample(x: f32, y: f32, force: f32, time_sec: f64) -> RawTouchSample {
    RawTouchSample {
        x,
        y,
        force,
        altitude: 1.1,
        azimuth: 0.4,
        roll_angle: 0.1,
        timestamp_sec: 1.0 + time_sec,
        phase: TouchPhase::Moved as u8,
        zoom_scale: 1.0,
        ..RawTouchSample::default()
    }
}

/// Handwriting-like curve with changing pressure and speed.
fn curve() -> Vec<RawTouchSample> {
    (0..180_u16)
        .map(|i| {
            let t = f32::from(i) / 179.0;
            let eased = t + 0.08 * (t * 18.0).sin();
            sample(
                20.0 + 220.0 * eased,
                60.0 + 24.0 * (eased * 17.0).cos() + 9.0 * (eased * 5.0).sin(),
                0.45 + 0.4 * (t * 21.0).sin(),
                f64::from(i) / 240.0,
            )
        })
        .collect()
}

/// Uneven spikes with corners far sharper than the 45 degree split angle.
fn sharp_turns() -> Vec<RawTouchSample> {
    let corners = [
        (20.0_f32, 20.0_f32),
        (52.0, 88.0),
        (66.0, 31.0),
        (104.0, 60.0),
        (112.0, 12.0),
        (170.0, 95.0),
        (181.0, 40.0),
    ];
    let mut out = Vec::new();
    for pair in corners.windows(2) {
        for step in 0..14_u16 {
            let t = f32::from(step) / 14.0;
            let i = out.len() as f64;
            out.push(sample(
                pair[0].0 + (pair[1].0 - pair[0].0) * t,
                pair[0].1 + (pair[1].1 - pair[0].1) * t,
                0.3 + 0.5 * t,
                i / 240.0,
            ));
        }
    }
    out
}

fn short_strokes() -> Vec<(&'static str, Vec<RawTouchSample>)> {
    vec![
        ("tap", vec![sample(30.0, 30.0, 0.5, 0.0)]),
        (
            "two samples",
            vec![sample(30.0, 30.0, 0.4, 0.0), sample(30.6, 30.3, 0.6, 0.004)],
        ),
        (
            "comma",
            (0..6_u16)
                .map(|i| {
                    let t = f32::from(i);
                    sample(
                        30.0 - 0.1 * t * t,
                        30.0 + 0.9 * t,
                        0.7 - 0.1 * t,
                        f64::from(i) / 240.0,
                    )
                })
                .collect(),
        ),
    ]
}

fn all_strokes() -> Vec<(&'static str, Vec<RawTouchSample>)> {
    let mut strokes = vec![("curve", curve()), ("sharp turns", sharp_turns())];
    strokes.extend(short_strokes());
    strokes
}

fn after(samples: &[RawTouchSample], count: u16) -> Vec<RawTouchSample> {
    let last = samples[samples.len() - 1];
    (1..=count)
        .map(|i| {
            let t = f32::from(i);
            let mut s = sample(last.x + 3.0 * t, last.y + 1.5 * t, last.force, 0.0);
            s.timestamp_sec = last.timestamp_sec + f64::from(i) / 240.0;
            s.phase = TouchPhase::Predicted as u8;
            s
        })
        .collect()
}

// MARK: Measuring meshes

/// Position-only view of an expanded triangle list.
fn positions<V>(verts: &[V], pos: impl Fn(&V) -> [f32; 2]) -> Vec<[f32; 2]> {
    verts.iter().map(pos).collect()
}

fn full_positions(verts: &[InkVertex]) -> Vec<[f32; 2]> {
    positions(verts, |v| v.pos)
}

fn ribbon_positions(verts: &[InkRibbonVertex]) -> Vec<[f32; 2]> {
    positions(verts, |v| v.pos)
}

/// Grid cells covered by a mesh.
struct Coverage {
    covered: Vec<bool>,
    columns: usize,
}

const CELL: f64 = 0.1;

impl Coverage {
    /// Rasterizes two meshes on one grid.
    fn pair(first: &[[f32; 2]], second: &[[f32; 2]]) -> [Self; 2] {
        // A few empty cells on every side keep neighbour lookups on the grid.
        let margin = 5.0 * CELL as f32;
        let mut lo = [f32::INFINITY; 2];
        let mut hi = [f32::NEG_INFINITY; 2];
        for p in first.iter().chain(second) {
            for axis in 0..2 {
                lo[axis] = lo[axis].min(p[axis] - margin);
                hi[axis] = hi[axis].max(p[axis] + margin);
            }
        }
        let cells = |axis: usize| (f64::from(hi[axis] - lo[axis]) / CELL).ceil() as usize;
        let (columns, rows) = (cells(0), cells(1));
        [first, second].map(|mesh| {
            let mut covered = vec![false; columns * rows];
            for tri in mesh.as_chunks::<3>().0 {
                let [a, b, c] =
                    tri.map(|p| [0, 1].map(|axis| f64::from(p[axis] - lo[axis]) / CELL));
                let from = |i: usize| a[i].min(b[i]).min(c[i]).floor() as usize;
                let to = |i: usize| a[i].max(b[i]).max(c[i]).ceil() as usize;
                for y in from(1)..to(1) {
                    for x in from(0)..to(0) {
                        let p = [x as f64 + 0.5, y as f64 + 0.5];
                        let side = |u: [f64; 2], v: [f64; 2]| {
                            (v[0] - u[0]) * (p[1] - u[1]) - (v[1] - u[1]) * (p[0] - u[0])
                        };
                        if side(a, b) > 0.0 && side(b, c) > 0.0 && side(c, a) > 0.0 {
                            covered[y * columns + x] = true;
                        }
                    }
                }
            }
            Self { covered, columns }
        })
    }

    fn area(&self) -> usize {
        self.covered.iter().filter(|&&c| c).count()
    }

    /// Cells inside `self` more than 3 cells away from anything `other` covers.
    fn cells_missing_from(&self, other: &Self) -> usize {
        let is_near = |i: usize| {
            (0..7).any(|dy| {
                let row = i + dy * self.columns - 3 * self.columns;
                other.covered[row - 3..=row + 3].contains(&true)
            })
        };
        (0..self.covered.len())
            .filter(|&i| self.covered[i] && !other.covered[i] && !is_near(i))
            .count()
    }
}

/// Width of the ink along `normal` through `at`.
fn ink_width(triangles: &[[f32; 2]], at: [f64; 2], normal: [f64; 2]) -> f64 {
    let tangent = [normal[1], -normal[0]];
    let mut spans: Vec<[f64; 2]> = Vec::new();
    for tri in triangles.as_chunks::<3>().0 {
        let local = tri.map(|p| {
            let d = [f64::from(p[0]) - at[0], f64::from(p[1]) - at[1]];
            [
                d[0] * tangent[0] + d[1] * tangent[1],
                d[0] * normal[0] + d[1] * normal[1],
            ]
        });
        let mut cuts = Vec::new();
        for i in 0..3 {
            let (p, q) = (local[i], local[(i + 1) % 3]);
            if (p[0] <= 0.0) != (q[0] <= 0.0) {
                cuts.push(p[1] + (q[1] - p[1]) * (-p[0] / (q[0] - p[0])));
            }
        }
        if let [u, v] = cuts[..] {
            spans.push([u.min(v), u.max(v)]);
        }
    }
    spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut total: Option<[f64; 2]> = None;
    for span in spans {
        total = match total {
            Some([lo, hi]) if span[0] <= hi + 1e-3 => Some([lo, hi.max(span[1])]),
            Some(done) if done[1] >= 0.0 => return done[1] - done[0],
            _ => Some(span),
        };
    }
    total.map_or(0.0, |[lo, hi]| hi - lo)
}

fn max_component_difference(full: [f32; 4], packed: u32) -> f32 {
    unpack_premul_rgba8(packed)
        .iter()
        .zip(full)
        .map(|(&byte, value)| (f32::from(byte) / 255.0 - value).abs())
        .fold(0.0, f32::max)
}

fn assert_same_geometry(name: &str, ribbon: &[InkRibbonVertex], full: &[InkVertex]) {
    assert_eq!(ribbon.len(), full.len(), "{name}: vertex count");
    for (i, (r, f)) in ribbon.iter().zip(full).enumerate() {
        assert_eq!(r.pos, f.pos, "{name}: position {i}");
        assert!(
            max_component_difference(f.color, r.rgba_packed) < 1e-6,
            "{name}: colour {i}: {:?} against {:08x}",
            f.color,
            r.rgba_packed
        );
        assert!((r.edge_dist - f.edge_aa).abs() < 1e-6, "{name}: edge {i}");
        assert!(
            (r.arc_length - f.arc_length).abs() < 1e-6,
            "{name}: arc {i}"
        );
        assert_eq!(r.flags, f.brush_flags, "{name}: flags {i}");
    }
}

fn assert_attributes_are_meaningful(name: &str, verts: &[InkVertex]) {
    for (i, v) in verts.iter().enumerate() {
        let length = v.normal[0].hypot(v.normal[1]);
        assert!(
            (length - 1.0).abs() < 1e-3,
            "{name}: normal {i} {:?}",
            v.normal
        );
        assert!(v.width.is_finite() && v.width > 0.0, "{name}: width {i}");
        assert!(v.arc_length >= 0.0, "{name}: arc {i}");
        let along = v.arc_length / v.width;
        assert!(
            (v.uv[0] - along).abs() <= 1e-3 * along.max(1.0),
            "{name}: uv {i}"
        );
        assert!((v.uv[1] - v.edge_aa).abs() < 1e-6, "{name}: uv {i}");
    }
}

fn reopened(brush: &BrushConfigC, points: &[StrokePoint]) -> Vec<InkRibbonVertex> {
    let desc = BrushDescriptor::from_brush_config_c(brush);
    REOPENING_ENGINE.with_borrow_mut(|engine| {
        match engine.render_persisted_stroke(&desc, points, STROKE_SEED) {
            Ok(BrushRenderOutput::Ribbon {
                vertices, indices, ..
            }) => indices.iter().map(|&i| vertices[i as usize]).collect(),
            other => panic!("expected a ribbon, got {other:?}"),
        }
    })
}

// MARK: Tests

#[test]
fn live_full_path_equals_live_ribbon_path_for_every_ribbon_brush() {
    for (brush_name, cfg) in ribbon_brushes() {
        for (stroke_name, samples) in all_strokes() {
            let name = format!("{brush_name} / {stroke_name}");
            let engine = Engine::drawing(&cfg, &samples);
            let (ribbon, ribbon_patch) = engine.ribbon();
            let (full, full_patch) = engine.full();
            assert!(!ribbon.is_empty(), "{name}: no ink");
            assert_same_geometry(&name, &ribbon, &full);
            assert_attributes_are_meaningful(&name, &full);
            assert_eq!(ribbon_patch, full_patch, "{name}");
        }
    }
}

#[test]
fn live_ribbon_path_is_what_the_brush_engine_draws() {
    // The FFI bakes first and draws the baked points. That must stay a pure refactoring of
    // `BrushEngine::render_stroke`, which the pen lab uses directly.
    let points: Vec<StrokePoint> = (0..900_u16)
        .map(|i| {
            let t = f32::from(i) / 60.0;
            StrokePoint {
                x: 10.0 + 9.0 * t,
                y: 60.0 + 20.0 * (t * 1.7).sin(),
                width: 9.0,
                force: 0.5 + 0.4 * (t * 3.0).cos(),
                tilt_packed: 0x1234_5678,
                dt_micros: 4_167,
            }
        })
        .collect();
    for (name, cfg) in ribbon_brushes() {
        let desc = BrushDescriptor::from_brush_config_c(&cfg);
        for count in [1, 2, 40, 900] {
            let mut engine = BrushEngine::new();
            let live: Vec<InkRibbonVertex> =
                match engine.render_stroke(&desc, &points[..count], STROKE_SEED) {
                    Ok(BrushRenderOutput::Ribbon {
                        vertices, indices, ..
                    }) => indices.iter().map(|&i| vertices[i as usize]).collect(),
                    other => panic!("{name}: {other:?}"),
                };
            let mut baked = vec![StrokePoint::default(); count];
            let written = engine
                .bake_ribbon_widths(&desc, &points[..count], &mut baked)
                .expect("room for every point");
            // Two points this close together are a tap for a wide pen.
            assert!(written == count || (count == 2 && written == 1), "{name}");
            assert_eq!(
                live,
                reopened(&cfg, &baked[..written]),
                "{name} with {count} points"
            );
        }
    }
}

#[test]
fn finished_stroke_equals_the_stroke_reopened_from_its_exported_points() {
    for (brush_name, cfg) in ribbon_brushes() {
        for (stroke_name, samples) in all_strokes() {
            let name = format!("{brush_name} / {stroke_name}");
            let done = Engine::drawing(&cfg, &samples).end();
            assert_eq!(done.gesture, 0, "{name}: test stroke must stay ink");
            assert_same_geometry(&name, &reopened(&cfg, &done.points), &done.vertices);
            assert_attributes_are_meaningful(&name, &done.vertices);
        }
    }
}

/// # Safety
/// The page must be live and exclusively accessible.
unsafe fn upsert(page: *mut InkEngine, hi: u64, cfg: &BrushConfigC, points: &[StrokePoint]) {
    // SAFETY: The caller owns the page, and the brush and point slice are readable.
    unsafe {
        assert_eq!(
            ink_page_upsert_stroke(
                page,
                ID_LO,
                hi,
                0,
                ptr::from_ref(cfg),
                points.as_ptr(),
                points.len()
            ),
            InkFfiStatus::Ok
        );
    }
}

#[test]
fn stored_strokes_match_the_finished_geometry_and_patch() {
    // Reopen on a different page with enough space even for a multi-pass triangle list.
    let page = ink_engine_create(OUT_CAPACITY, 8192);
    assert!(!page.is_null());
    let mut ribbon = vec![InkRibbonVertex::default(); OUT_CAPACITY];
    let mut stamps = vec![StampInstance::default(); 8192];
    let mut cases = ribbon_brushes();
    cases.extend([
        ("pencil", brush(BrushKind::GraphitePencil, 6.0, 0.8)),
        ("watercolor", brush(BrushKind::Watercolor, 6.0, 0.8)),
        ("soft brush", brush(BrushKind::SoftBrush, 6.0, 0.8)),
    ]);
    for (name, cfg) in cases {
        let desc = BrushDescriptor::from_brush_config_c(&cfg);
        let mut strokes = vec![
            ("curve", curve()),
            ("tap", vec![sample(30.0, 30.0, 0.5, 0.0)]),
        ];
        if name == "fountain" {
            strokes.push(("long", endless(1_100)));
            strokes.push((
                "shape",
                along(
                    &[(20.0, 20.0), (180.0, 20.0), (100.0, 158.0), (20.0, 20.0)],
                    20,
                ),
            ));
        }
        for (stroke, samples) in strokes {
            let samples = if stroke == "shape" {
                held(samples)
            } else {
                samples
            };
            let case = format!("{name} / {stroke}");
            let done = Engine::drawing(&cfg, &samples).end();
            if stroke == "shape" {
                assert_eq!(done.gesture, 1, "{case}");
            }
            // SAFETY: This test owns the page.
            unsafe { upsert(page, ID_HI, &cfg, &done.points) };
            let mut patch = StrokePatchHeader::default();
            REOPENING_ENGINE.with_borrow_mut(|reference| {
                match reference.render_persisted_stroke(&desc, &done.points, STROKE_SEED) {
                    Ok(BrushRenderOutput::Ribbon {
                        vertices, indices, ..
                    }) => {
                        // SAFETY: The page is live and both outputs are writable and disjoint.
                        let packed = unsafe {
                            ink_page_render_ribbon_into(
                                page,
                                ID_LO,
                                ID_HI,
                                ribbon.as_mut_ptr(),
                                ribbon.len(),
                                &raw mut patch,
                            )
                        };
                        assert_eq!(packed, indices.len() as u64, "{case}");
                        let drawn = &ribbon[..indices.len()];
                        assert!(!drawn.is_empty(), "{case}");
                        assert!(
                            drawn
                                .iter()
                                .copied()
                                .eq(indices.iter().map(|&i| vertices[i as usize])),
                            "{case}"
                        );
                        assert_same_geometry(&case, drawn, &done.vertices);
                        assert_eq!(patch, done.patch, "{case}");
                    }
                    Ok(BrushRenderOutput::Stamps { instances, .. }) => {
                        // SAFETY: The page is live and both outputs are writable and disjoint.
                        let packed = unsafe {
                            ink_page_render_stamps_into(
                                page,
                                ID_LO,
                                ID_HI,
                                stamps.as_mut_ptr(),
                                stamps.len(),
                                &raw mut patch,
                            )
                        };
                        assert!(!instances.is_empty(), "{case}");
                        assert_eq!(packed, instances.len() as u64, "{case}");
                        assert_eq!(&stamps[..instances.len()], instances, "{case}");
                        assert!(done.vertices.is_empty(), "{case}");
                        assert_eq!(
                            patch,
                            StrokePatchHeader {
                                stamp_count: instances.len() as u32,
                                ..done.patch
                            },
                            "{case}"
                        );
                    }
                    other => panic!("{case}: {other:?}"),
                }
            });
            assert_eq!((patch.stroke_id_lo, patch.stroke_id_hi), (ID_LO, ID_HI));
            assert_eq!(patch.first_vertex_offset, 0);
            assert_eq!(patch.frozen_vertex_count, patch.vertex_count);
            assert_eq!(patch.vertex_count as usize, done.vertices.len());
            assert_eq!(patch.stamp_count == 0, !done.vertices.is_empty());
        }
    }
    // SAFETY: Created above and destroyed exactly once.
    unsafe { ink_engine_destroy(page) };
}

#[test]
fn stored_rendering_preserves_live_input_exports_and_page_hits() {
    let prior = brush(BrushKind::Ballpoint, 3.0, 1.0);
    let live = brush(BrushKind::Fountain, 4.0, 1.0);
    let samples = curve();
    let (first, pending) = samples.split_at(90);
    let predicted = after(&samples, 4);
    let run = |replay: bool| {
        let engine = Engine::drawing(&prior, &sharp_turns());
        let (status, saved) = engine.finish();
        assert_eq!(status, InkFfiStatus::Ok);
        let pencil = brush(BrushKind::GraphitePencil, 6.0, 0.8);
        let point = StrokePoint {
            x: 400.0,
            y: 400.0,
            width: 6.0,
            force: 0.5,
            ..StrokePoint::default()
        };
        // SAFETY: All calls are serialized, and the engine and input buffers are live.
        unsafe {
            upsert(engine.0, ID_HI + 1, &pencil, &[point]);
            assert_eq!(
                ink_stroke_begin(engine.0, 1, 2, 0, &raw const live),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_push_samples(engine.0, first.as_ptr(), first.len()),
                InkFfiStatus::Ok
            );
            assert_ne!(engine.ribbon().0, []);
            assert_eq!(
                ink_push_samples(engine.0, pending.as_ptr(), pending.len()),
                InkFfiStatus::Ok
            );
        }
        engine.predict(&predicted);
        if replay {
            let mut ribbon = vec![InkRibbonVertex::default(); saved.vertices.len()];
            let mut stamps = [StampInstance::default(); 64];
            // SAFETY: The outputs are disjoint and writable for the specified lengths.
            unsafe {
                assert_eq!(
                    ink_page_render_ribbon_into(
                        engine.0,
                        ID_LO,
                        ID_HI,
                        ribbon.as_mut_ptr(),
                        ribbon.len(),
                        ptr::null_mut()
                    ),
                    ribbon.len() as u64
                );
                assert_same_geometry("during live stroke", &ribbon, &saved.vertices);
                let written = ink_page_render_stamps_into(
                    engine.0,
                    ID_LO,
                    ID_HI + 1,
                    stamps.as_mut_ptr(),
                    stamps.len(),
                    ptr::null_mut(),
                );
                assert!((1..=64).contains(&written));
            }
            assert_saved_page(&engine, &saved.points);
        }
        let preview = engine.ribbon();
        assert!(preview
            .0
            .iter()
            .any(|v| v.flags & VERTEX_FLAG_PREDICTED != 0));
        let done = engine.end();
        (preview, done.vertices, done.patch, done.points)
    };
    assert_eq!(run(true), run(false));
}

fn assert_saved_page(engine: &Engine, points: &[StrokePoint]) {
    let mut exported = vec![StrokePoint::default(); points.len()];
    let mut count = 0;
    let (mut lo, mut hi) = ([0; 2], [0; 2]);
    // SAFETY: The engine is live, and each output covers the requested length.
    unsafe {
        assert_eq!(
            ink_stroke_export_points(
                engine.0,
                exported.as_mut_ptr(),
                exported.len(),
                &raw mut count
            ),
            InkFfiStatus::Ok
        );
        assert_eq!(count, points.len());
        assert_eq!(exported, points);
        assert_eq!(
            ink_hit_test_rect(
                engine.0,
                0.0,
                0.0,
                500.0,
                500.0,
                lo.as_mut_ptr(),
                hi.as_mut_ptr(),
                2,
                &raw mut count
            ),
            InkFfiStatus::Ok
        );
        assert_eq!(count, 2);
        assert_eq!(lo, [ID_LO; 2]);
        assert_eq!(hi, [ID_HI, ID_HI + 1]);
    }
}

#[test]
fn lifting_the_pen_changes_neither_colour_nor_silhouette() {
    for (brush_name, cfg) in ribbon_brushes() {
        for (stroke_name, samples) in all_strokes() {
            let name = format!("{brush_name} / {stroke_name}");
            let engine = Engine::drawing(&cfg, &samples);
            let live = engine.ribbon().0;
            let done = engine.end();

            let colour = live[0].rgba_packed;
            for v in &done.vertices {
                assert!(max_component_difference(v.color, colour) < 1e-6, "{name}");
            }

            // Lifting the pen simplifies the last points. That can shift a repeating pattern
            // along the line.
            let repeats = matches!(brush_name, "dashed" | "dotted" | "wave" | "zigzag");
            let [before, after] =
                Coverage::pair(&ribbon_positions(&live), &full_positions(&done.vertices));
            let (a, b) = (before.area() as f64, after.area() as f64);
            let tolerance = if repeats { 0.08 } else { 0.03 };
            assert!(
                (a - b).abs() <= tolerance * a + 4.0,
                "{name}: area {a} became {b}"
            );
            if !repeats {
                let moved = before.cells_missing_from(&after) + after.cells_missing_from(&before);
                assert_eq!(
                    moved, 0,
                    "{name}: {moved} of {a} cells moved by more than 0.3 pt"
                );
            }
        }
    }
}

#[test]
fn fixed_width_pens_keep_their_nominal_width_and_opacity() {
    // Gentle bend: straight enough to measure, too curved to snap to a line.
    let samples: Vec<RawTouchSample> = (0..120_u16)
        .map(|i| {
            let t = f32::from(i) / 119.0;
            sample(
                20.0 + 200.0 * t,
                60.0 + 30.0 * (t * 6.0).sin(),
                0.2 + 0.7 * t,
                f64::from(i) / 240.0,
            )
        })
        .collect();
    for (kind, cfg) in [
        ("ballpoint", brush(BrushKind::Ballpoint, 3.0, 1.0)),
        ("ballpoint with range", ballpoint_with_width_range(3.0)),
        ("thin ballpoint", brush(BrushKind::Ballpoint, 1.0, 0.5)),
        ("highlighter", brush(BrushKind::Highlighter, 12.0, 0.35)),
    ] {
        let (width, opacity) = (cfg.base_width, cfg.opacity);
        let engine = Engine::drawing(&cfg, &samples);
        let live = ribbon_positions(&engine.ribbon().0);
        let full = engine.full().0;
        let done = engine.end();
        assert_eq!(done.gesture, 0);
        for (path, mesh) in [
            ("live ribbon", live),
            ("live full", full_positions(&full)),
            ("finished", full_positions(&done.vertices)),
        ] {
            for i in [25_usize, 45, 60, 80, 100] {
                let (p, q) = (samples[i - 1], samples[i + 1]);
                let d = [f64::from(q.x - p.x), f64::from(q.y - p.y)];
                let len = d[0].hypot(d[1]);
                let at = [f64::from(samples[i].x), f64::from(samples[i].y)];
                let measured = ink_width(&mesh, at, [-d[1] / len, d[0] / len]);
                assert!(
                    (measured - f64::from(width)).abs() < 0.03 * f64::from(width) + 0.02,
                    "{kind:?} {path}: {measured} pt instead of {width} pt"
                );
            }
        }
        for v in full.iter().chain(&done.vertices) {
            assert!(
                (v.color[3] - opacity).abs() < 0.003,
                "{kind:?}: {:?}",
                v.color
            );
            assert!((v.width - width).abs() < 1e-3, "{kind:?}: {}", v.width);
        }
    }
}

#[test]
fn full_vertex_normals_point_out_of_the_stroke() {
    // Vertical, so a constant `(0, 1)` normal cannot pass.
    let samples: Vec<RawTouchSample> = (0..60_u16)
        .map(|i| sample(50.0, 20.0 + 1.5 * f32::from(i), 0.5, f64::from(i) / 240.0))
        .collect();
    for (name, kind) in [
        ("ballpoint", BrushKind::Ballpoint),
        ("dashed", BrushKind::DashedPen),
        ("dotted", BrushKind::DottedPen),
        ("highlighter", BrushKind::Highlighter),
        ("laser", BrushKind::LaserPointer),
    ] {
        let engine = Engine::drawing(&brush(kind, 4.0, 1.0), &samples);
        let (full, _) = engine.full();
        assert!(!full.is_empty(), "{name}");
        for v in full.iter().filter(|v| v.edge_aa.abs() > 0.99) {
            let side = v.pos[0] - 50.0;
            if side.abs() > 0.5 {
                assert!(v.normal[0] * side > 0.0, "{name}: {v:?}");
            }
        }
    }
}

#[test]
fn predicted_tail_is_identical_in_both_live_paths_and_joins_the_ink() {
    for (brush_name, cfg) in ribbon_brushes() {
        if !BrushDescriptor::from_brush_config_c(&cfg).accepts_predicted_samples() {
            continue;
        }
        for (stroke_name, samples) in all_strokes() {
            let name = format!("{brush_name} / {stroke_name}");
            let engine = Engine::drawing(&cfg, &samples);
            engine.predict(&after(&samples, 4));
            let (ribbon, ribbon_patch) = engine.ribbon();
            let (full, full_patch) = engine.full();
            assert_same_geometry(&name, &ribbon, &full);
            assert_attributes_are_meaningful(&name, &full);
            assert_eq!(ribbon_patch, full_patch, "{name}");

            let frozen = full_patch.frozen_vertex_count as usize;
            assert!(full[..frozen]
                .iter()
                .all(|v| v.brush_flags & VERTEX_FLAG_PREDICTED == 0));
            assert!(full[frozen..]
                .iter()
                .all(|v| v.brush_flags & VERTEX_FLAG_PREDICTED != 0));

            let continuous = matches!(
                brush_name,
                "fountain" | "fountain 0.5" | "flow" | "ballpoint"
            );
            if continuous {
                let tail = &full[frozen..];
                assert!(!tail.is_empty(), "{name}");
                let end = full[..frozen]
                    .iter()
                    .max_by(|a, b| a.arc_length.total_cmp(&b.arc_length))
                    .expect("ink");
                let start = tail
                    .iter()
                    .min_by(|a, b| a.arc_length.total_cmp(&b.arc_length))
                    .expect("tail");
                assert!(
                    (end.width - start.width).abs() < 0.02,
                    "{name}: tail starts {} pt wide on ink ending {} pt wide",
                    start.width,
                    end.width
                );
            }

            // Prediction must leave no trace in the finished stroke.
            let with = engine.end();
            let without = Engine::drawing(&cfg, &samples).end();
            assert_eq!(with.points, without.points, "{name}");
            assert_eq!(with.vertices, without.vertices, "{name}");
        }
    }
}

#[test]
fn stamp_brushes_never_produce_a_solid_ribbon() {
    let samples = curve();
    for kind in [BrushKind::GraphitePencil, BrushKind::Watercolor] {
        let engine = Engine::drawing(&brush(kind, 6.0, 0.8), &samples);
        let (stamps, live_patch) = engine.stamps();
        assert!(stamps.len() > 50);
        assert!(engine.ribbon().0.is_empty(), "{kind:?}: ribbon path");
        assert!(engine.full().0.is_empty(), "{kind:?}: full path");

        let done = engine.end();
        assert_eq!(done.gesture, 0);
        assert!(done.vertices.is_empty(), "{kind:?}: stroke end");
        assert_eq!(done.patch.stamp_count, 0, "no stamps were written");
        assert!(done.points.len() > 2, "{kind:?}: points must be kept");
        // The caller still learns which part of the page to redraw.
        for axis in 0..2 {
            assert!((done.patch.dirty_min[axis] - live_patch.dirty_min[axis]).abs() < 1.0);
            assert!((done.patch.dirty_max[axis] - live_patch.dirty_max[axis]).abs() < 1.0);
        }

        let desc = BrushDescriptor::from_brush_config_c(&brush(kind, 6.0, 0.8));
        let mut engine = BrushEngine::new();
        match engine.render_persisted_stroke(&desc, &done.points, STROKE_SEED) {
            Ok(BrushRenderOutput::Stamps { instances, .. }) => {
                let ratio = instances.len() as f64 / stamps.len() as f64;
                assert!((ratio - 1.0).abs() < 0.03, "{kind:?}: {ratio}");
            }
            other => panic!("{kind:?}: {other:?}"),
        }
    }
}

fn held(mut samples: Vec<RawTouchSample>) -> Vec<RawTouchSample> {
    let mut lift = *samples.last().unwrap();
    lift.timestamp_sec += 0.5;
    lift.phase = TouchPhase::Ended as u8;
    samples.push(lift);
    samples
}

#[test]
fn handwriting_needs_a_real_hold_at_lift() {
    let cfg = brush(BrushKind::Ballpoint, 1.0, 1.0);
    let arc = |span: f32| {
        (0..=48u16)
            .map(|i| {
                let angle = 0.6 + span * f32::from(i) / 48.;
                sample(
                    30. + 9. * angle.cos(),
                    30. + 9. * angle.sin(),
                    0.5,
                    f64::from(i) / 240.,
                )
            })
            .collect::<Vec<_>>()
    };
    for (name, mut path, recognizable) in [
        ("o", arc(core::f32::consts::TAU), true),
        ("l", along(&[(20., 12.), (21., 37.)], 15), true),
        ("dash", along(&[(20., 20.), (36., 20.)], 16), true),
        ("c", arc(4.8), true),
        ("v", along(&[(10., 10.), (20., 30.), (30., 10.)], 12), false),
        (
            "square",
            along(
                &[(10., 10.), (26., 10.), (26., 26.), (10., 26.), (10., 10.)],
                12,
            ),
            true,
        ),
    ] {
        let interrupted = Engine::drawing(&cfg, &path).end();
        assert_eq!(interrupted.gesture, 0, "{name} without a lift");
        let held_path = held(path.clone());
        path.last_mut().unwrap().phase = TouchPhase::Ended as u8;
        let written = Engine::drawing(&cfg, &path).end();
        assert_eq!(written.gesture, 0, "{name} lifted immediately");
        assert_eq!(written.points, interrupted.points, "{name}");
        assert_eq!(written.vertices, interrupted.vertices, "{name}");
        // An open V is not one of the recognizer's primitives.
        assert_eq!(
            Engine::drawing(&cfg, &held_path).end().gesture,
            u8::from(recognizable),
            "{name} held"
        );
    }
}

#[test]
fn hold_uses_screen_distance_raw_time_and_only_the_last_real_samples() {
    let cfg = brush(BrushKind::Fountain, 2., 1.);
    let gesture = |samples: &[RawTouchSample]| Engine::drawing(&cfg, samples).end().gesture;
    let mut line = along(&[(10., 20.), (16., 20.)], 12);
    for s in &mut line {
        s.zoom_scale = 3.;
    }
    let mut path = held(line.clone());
    assert_eq!(gesture(&path), 1, "six page points at 3x");
    let tip = *line.last().unwrap();
    path.insert(
        line.len(),
        RawTouchSample {
            x: tip.x + 1.3,
            timestamp_sec: tip.timestamp_sec + 0.3,
            ..tip
        },
    );
    assert_eq!(gesture(&path), 1, "3.9 screen points of drift");
    path[line.len()].x = tip.x + 1.4;
    assert_eq!(gesture(&path), 0, "4.2 screen points of drift");
    path[line.len()].phase = TouchPhase::Predicted as u8;
    assert_eq!(gesture(&path), 1, "predicted drift is transient");
    let mut short = held(line);
    for s in &mut short {
        s.zoom_scale = 2.;
    }
    assert_eq!(gesture(&short), 0, "only twelve screen points");

    let mut long = held(along(&[(10., 20.), (50., 20.)], 6));
    let lift = long.pop().unwrap();
    let tip = *long.last().unwrap();
    let engine = Engine::drawing(&cfg, &long);
    engine.predict(&[RawTouchSample {
        phase: TouchPhase::Predicted as u8,
        ..lift
    }]);
    assert_eq!(engine.end().gesture, 0);
    for (gap, expected) in [(0.449, 0), (0.450, 1), (0.500, 1)] {
        long.push(RawTouchSample {
            timestamp_sec: tip.timestamp_sec + gap,
            ..lift
        });
        assert_eq!(gesture(&long), expected, "silent gap {gap}");
        long.pop();
    }
    long.push(RawTouchSample {
        phase: TouchPhase::Moved as u8,
        ..lift
    });
    assert_eq!(gesture(&long), 0, "interruption after holding");
    long.push(RawTouchSample {
        x: 65.,
        timestamp_sec: lift.timestamp_sec + 0.01,
        ..lift
    });
    assert_eq!(gesture(&long), 0, "pause in the middle");
}

#[test]
fn held_freehand_does_not_save_the_stationary_tail() {
    let cfg = brush(BrushKind::Fountain, 2., 1.);
    let mut drawing = curve();
    let original = Engine::drawing(&cfg, &drawing).end();
    let tip = *drawing.last().unwrap();
    for i in 1..=120 {
        drawing.push(RawTouchSample {
            y: tip.y + if i % 2 == 0 { 2.8 } else { -2.8 },
            force: 1.,
            timestamp_sec: tip.timestamp_sec + f64::from(i) / 240.,
            ..tip
        });
    }
    drawing.push(RawTouchSample {
        timestamp_sec: tip.timestamp_sec + 0.51,
        phase: TouchPhase::Ended as u8,
        ..tip
    });
    let done = Engine::drawing(&cfg, &drawing).end();
    assert_eq!(done.gesture, 0);
    assert_eq!(done.points.len(), original.points.len());
    assert_eq!(done.points, original.points);
}

#[test]
fn snapped_shape_uses_the_width_of_the_ink_it_replaces() {
    let circle: Vec<RawTouchSample> = (0..=72_u16)
        .map(|i| {
            let a = core::f32::consts::TAU * f32::from(i) / 72.0;
            sample(
                120.0 + 50.0 * a.cos(),
                80.0 + 50.0 * a.sin(),
                0.8,
                f64::from(i) / 120.0,
            )
        })
        .collect();
    for (name, cfg) in [
        ("fountain", brush(BrushKind::Fountain, 4.0, 0.7)),
        ("ballpoint", brush(BrushKind::Ballpoint, 3.0, 1.0)),
        ("highlighter", brush(BrushKind::Highlighter, 12.0, 0.35)),
    ] {
        let engine = Engine::drawing(&cfg, &held(circle.clone()));
        let live = engine.ribbon().0;
        let done = engine.end();
        assert_eq!(done.gesture, 1, "{name}: circle must snap");
        assert_same_geometry(name, &reopened(&cfg, &done.points), &done.vertices);
        let [live, snapped] =
            Coverage::pair(&ribbon_positions(&live), &full_positions(&done.vertices))
                .map(|c| c.area() as f64);
        assert!(
            (snapped / live - 1.0).abs() < 0.08,
            "{name}: ink area {live} became {snapped}"
        );
    }
}

/// About 5 pt per sample, without lifting the pen.
fn endless(count: u16) -> Vec<RawTouchSample> {
    (0..count)
        .map(|i| {
            let t = f32::from(i) * 0.05;
            sample(
                160.0 + 130.0 * (t * 1.03).sin(),
                80.0 + 70.0 * (t * 0.71).cos(),
                0.5,
                f64::from(i) / 240.0,
            )
        })
        .collect()
}

#[test]
fn finishing_works_even_when_the_stroke_outgrew_the_live_buffers() {
    let samples = endless(4_000);
    let done = Engine::drawing(&brush(BrushKind::Ballpoint, 1.0, 1.0), &samples).end();
    let last = samples[samples.len() - 1];
    let end = done.points[done.points.len() - 1];
    assert!((end.x - last.x).hypot(end.y - last.y) < 0.5);
    let arc = done
        .vertices
        .iter()
        .map(|v| v.arc_length)
        .fold(0.0, f32::max);
    assert!(arc > 16_000.0, "{arc}");
}

#[test]
fn a_stroke_the_engine_cannot_draw_is_still_stored() {
    // A hair-thin dotted line this long needs tens of thousands of dots, the pencil as many stamps.
    let samples = endless(4_000);
    for cfg in [
        brush(BrushKind::DottedPen, 0.2, 1.0),
        brush(BrushKind::GraphitePencil, 1.0, 1.0),
    ] {
        let name = format!("brush {}", cfg.brush_kind);
        let engine = Engine::drawing(&cfg, &samples);
        // SAFETY: The engine is live and `out` holds one element.
        unsafe {
            if cfg.brush_kind == BrushKind::GraphitePencil.to_c_brush_kind() {
                let mut out = [StampInstance::default(); 1];
                ink_tessellate_stamps_into(engine.0, out.as_mut_ptr(), 1, ptr::null_mut());
            } else {
                let mut out = [InkRibbonVertex::default(); 1];
                ink_tessellate_ribbon_into(engine.0, out.as_mut_ptr(), 1, ptr::null_mut());
            }
            // Not `BufferTooSmall`: no buffer of the caller would be large enough.
            assert_eq!(
                ink_get_last_error(engine.0),
                InkFfiStatus::OutOfMemory,
                "{name}"
            );
        }

        let (status, done) = engine.finish();
        assert_eq!(status, InkFfiStatus::OutOfMemory, "{name}");
        assert_eq!(done.gesture, 0, "{name}");
        assert_eq!(done.vertices, [], "{name}");
        assert!(done.points.len() > 1_000, "{name}");
        for (axis, reach) in [(0, 260.0), (1, 140.0)] {
            assert!(done.patch.dirty_max[axis] - done.patch.dirty_min[axis] > reach);
        }

        // The stroke is over: a second lift is refused and leaves the points alone, the page
        // knows the stroke, and the next one can start.
        let (again, kept) = engine.finish();
        assert_eq!(again, InkFfiStatus::StrokeNotActive, "{name}");
        assert_eq!(kept.points, done.points, "{name}");
        let mut hits = 0;
        // SAFETY: The engine is live; null id buffers only ask for the count.
        unsafe {
            let (lo, hi) = (done.patch.dirty_min, done.patch.dirty_max);
            let none = ptr::null_mut();
            ink_hit_test_rect(
                engine.0,
                lo[0],
                lo[1],
                hi[0],
                hi[1],
                none,
                none,
                0,
                &raw mut hits,
            );
            assert_eq!(hits, 1, "{name}");
            assert_eq!(
                ink_stroke_begin(engine.0, 1, 1, 0, &raw const cfg),
                InkFfiStatus::Ok,
                "{name}"
            );
        }
    }
}

#[test]
fn very_long_strokes_are_drawn_to_the_end_in_every_path() {
    // Longer than one tessellator pass (4,096 samples, 1 pt apart) can hold.
    let samples = endless(1_100);
    let last = samples[samples.len() - 1];
    for (name, cfg) in [
        ("ballpoint", brush(BrushKind::Ballpoint, 1.0, 1.0)),
        ("fountain", brush(BrushKind::Fountain, 1.5, 1.0)),
    ] {
        let engine = Engine::drawing(&cfg, &samples);
        let ribbon = engine.ribbon().0;
        let full = engine.full().0;
        assert_same_geometry(name, &ribbon, &full);
        let done = engine.end();
        assert_eq!(done.gesture, 0);
        for mesh in [&full, &done.vertices] {
            let near = mesh
                .iter()
                .map(|v| (v.pos[0] - last.x).hypot(v.pos[1] - last.y))
                .fold(f32::INFINITY, f32::min);
            assert!(near < 2.0, "{name}: ink stops {near} pt before the pen");
            let arc = mesh.iter().map(|v| v.arc_length).fold(0.0, f32::max);
            assert!(arc > 4_500.0, "{name}: arc length restarts, max {arc}");
        }
    }
}

/// Small loops along rows of text, 1,000 samples per row. Simplification keeps nearly every point.
fn loops_in_rows(count: u16) -> Vec<RawTouchSample> {
    (0..count)
        .map(|i| {
            let angle = 0.3 * f32::from(i);
            sample(
                20.0 + 0.4 * f32::from(i % 1_000) + 6.0 * angle.cos(),
                30.0 + 14.0 * f32::from(i / 1_000) + 6.0 * angle.sin(),
                0.5,
                f64::from(i) / 240.0,
            )
        })
        .collect()
}

#[test]
fn strokes_up_to_the_sample_limit_are_the_same_in_every_path() {
    for (name, cfg) in [
        ("ballpoint", brush(BrushKind::Ballpoint, 1.0, 1.0)),
        ("fountain", brush(BrushKind::Fountain, 1.5, 1.0)),
        ("highlighter", brush(BrushKind::Highlighter, 12.0, 0.35)),
    ] {
        for count in [8_150, 8_300, 10_000, 12_000, 16_384] {
            let name = format!("{name} / {count} samples");
            let samples = loops_in_rows(count);
            let last = samples[samples.len() - 1];
            let engine = Engine::drawing(&cfg, &samples);
            let ribbon = engine.ribbon().0;
            let full = engine.full().0;
            assert_same_geometry(&name, &ribbon, &full);
            let done = engine.end();
            assert_eq!(done.gesture, 0, "{name}");
            assert!(
                done.points.len() > usize::from(count) - 100,
                "{name}: only {} points",
                done.points.len()
            );
            assert_same_geometry(&name, &reopened(&cfg, &done.points), &done.vertices);
            for mesh in [&full, &done.vertices] {
                let near = mesh
                    .iter()
                    .map(|v| (v.pos[0] - last.x).hypot(v.pos[1] - last.y))
                    .fold(f32::INFINITY, f32::min);
                assert!(
                    near < cfg.base_width,
                    "{name}: ink stops {near} pt too early"
                );
            }
        }
    }
}

#[test]
fn a_long_dotted_stroke_keeps_every_dot() {
    let cfg = brush(BrushKind::DottedPen, 2.0, 1.0);
    let spacing = |verts: &[InkVertex]| {
        let mut arcs: Vec<f32> = verts.iter().map(|v| v.arc_length).collect();
        arcs.dedup();
        assert!(arcs.windows(2).all(|pair| pair[0] < pair[1]));
        (arcs.len(), arcs[1] - arcs[0])
    };
    let (_, short) = spacing(&Engine::drawing(&cfg, &endless(400)).end().vertices);
    let engine = Engine::drawing(&cfg, &endless(8_000));
    assert_same_geometry("dotted", &engine.ribbon().0, &engine.full().0);
    let done = engine.end();
    assert_same_geometry("dotted", &reopened(&cfg, &done.points), &done.vertices);
    let (dots, long) = spacing(&done.vertices);
    assert!(dots > 6_000, "{dots} dots");
    assert!((short - long).abs() < 1e-3, "{short} pt became {long} pt");
}

#[test]
fn a_frame_between_two_tries_to_lift_the_pen_does_not_change_the_stroke() {
    let cfg = brush(BrushKind::Fountain, 3.0, 1.0);
    let expected = Engine::drawing(&cfg, &curve()).end();
    let engine = Engine::drawing(&cfg, &curve());
    let mut too_small = [InkVertex::default(); 1];
    // SAFETY: The engine is live and `too_small` holds one vertex.
    let status = unsafe {
        ink_stroke_end(
            engine.0,
            too_small.as_mut_ptr(),
            1,
            ptr::null_mut(),
            ptr::null_mut(),
        )
    };
    assert_eq!(status, InkFfiStatus::BufferTooSmall);
    assert_ne!(engine.ribbon().0, []);
    assert_ne!(engine.full().0, []);
    let done = engine.end();
    assert_eq!(done.vertices, expected.vertices);
    assert_eq!(done.points, expected.points);
    assert_eq!(done.patch, expected.patch);
}

/// Straight or bent path through `corners`, `per_side` samples each, drawn with a steady hand.
fn along(corners: &[(f32, f32)], per_side: u16) -> Vec<RawTouchSample> {
    let mut out = Vec::new();
    for pair in corners.windows(2) {
        for step in 0..per_side {
            let t = f32::from(step) / f32::from(per_side);
            let time = out.len() as f64 / 240.0;
            out.push(sample(
                pair[0].0 + (pair[1].0 - pair[0].0) * t,
                pair[0].1 + (pair[1].1 - pair[0].1) * t,
                0.5,
                time,
            ));
        }
    }
    let last = corners[corners.len() - 1];
    out.push(sample(last.0, last.1, 0.5, out.len() as f64 / 240.0));
    out
}

/// Farthest vertex outside the straight lines between `points`, measured from their border.
fn overshoot(points: &[StrokePoint], verts: &[InkRibbonVertex]) -> f32 {
    verts
        .iter()
        .map(|v| {
            points
                .windows(2)
                .map(|pair| {
                    let (a, b) = (pair[0], pair[1]);
                    let (dx, dy) = (b.x - a.x, b.y - a.y);
                    let along = (v.pos[0] - a.x) * dx + (v.pos[1] - a.y) * dy;
                    let t = (along / (dx * dx + dy * dy).max(1e-9)).clamp(0.0, 1.0);
                    (v.pos[0] - a.x - t * dx).hypot(v.pos[1] - a.y - t * dy) - 0.5 * a.width
                })
                .fold(f32::INFINITY, f32::min)
        })
        .fold(f32::NEG_INFINITY, f32::max)
}

#[test]
fn long_segments_are_finished_drawn_to_the_end_and_reopened() {
    let straight = |length: f32| along(&[(10.0, 20.0), (10.0 + length, 20.0)], 240);
    let rectangle = along(
        &[
            (20.0, 20.0),
            (2_520.0, 20.0),
            (2_520.0, 1_020.0),
            (20.0, 1_020.0),
            (20.0, 20.0),
        ],
        40,
    );
    for (name, cfg) in [
        ("ballpoint", brush(BrushKind::Ballpoint, 3.0, 0.5)),
        ("fountain", brush(BrushKind::Fountain, 3.0, 1.0)),
        ("highlighter", brush(BrushKind::Highlighter, 12.0, 0.35)),
        ("tape", brush(BrushKind::MaskingTape, 16.0, 0.9)),
        ("dashed", brush(BrushKind::DashedPen, 2.0, 1.0)),
    ] {
        // A dash pattern may end in a gap, and snapping evens out a rectangle by about 1 %.
        for (stroke, samples, reach, tolerance) in [
            ("3,000 pt line", straight(3_000.0), 3_010.0, 16.0),
            ("9,000 pt line", straight(9_000.0), 9_010.0, 16.0),
            ("rectangle", rectangle.clone(), 2_520.0, 40.0),
        ] {
            let name = format!("{name} / {stroke}");
            let engine = Engine::drawing(&cfg, &samples);
            let live = engine.ribbon().0;
            let done = engine.end();
            let end_of = |xs: &mut dyn Iterator<Item = f32>| xs.fold(0.0, f32::max);
            for (path, x) in [
                ("live", end_of(&mut live.iter().map(|v| v.pos[0]))),
                (
                    "finished",
                    end_of(&mut done.vertices.iter().map(|v| v.pos[0])),
                ),
            ] {
                assert!(
                    (x - reach).abs() < tolerance,
                    "{name}: {path} ink ends at {x}"
                );
            }
            assert_same_geometry(&name, &reopened(&cfg, &done.points), &done.vertices);
        }
    }
}

#[test]
fn dense_hatching_is_the_same_after_reopening() {
    // 600 rows make far more sharp turns and points than one page of handwriting.
    for rows in [100_u16, 600] {
        let samples: Vec<RawTouchSample> = (0..rows * 8)
            .map(|i| {
                let t = f32::from(i % 8) / 8.0;
                let down = if (i / 8) % 2 == 0 { t } else { 1.0 - t };
                sample(
                    20.0 + 0.05 * f32::from(i),
                    20.0 + 50.0 * down,
                    0.5,
                    f64::from(i) / 240.0,
                )
            })
            .collect();
        for (name, cfg) in [
            ("ballpoint", brush(BrushKind::Ballpoint, 1.0, 1.0)),
            ("fountain", brush(BrushKind::Fountain, 1.0, 1.0)),
        ] {
            let name = format!("{name} / {rows} rows");
            let engine = Engine::drawing(&cfg, &samples);
            assert!(!engine.ribbon().0.is_empty(), "{name}");
            let done = engine.end();
            assert!(!done.vertices.is_empty(), "{name}");
            assert_same_geometry(&name, &reopened(&cfg, &done.points), &done.vertices);
        }
    }
}

#[test]
fn long_translucent_strokes_have_no_darker_seam() {
    // Rows 30 pt apart joined by round bends: the path never touches itself.
    let mut path = Vec::new();
    for row in 0..14_u16 {
        let y = 20.0 + 30.0 * f32::from(row);
        let (from, side) = if row % 2 == 0 {
            (20.0, 1.0)
        } else {
            (420.0, -1.0)
        };
        path.extend((0..80_u16).map(|i| (from + side * 5.0 * f32::from(i), y)));
        path.extend((0..10_u16).map(|i| {
            let angle = core::f32::consts::PI * f32::from(i) / 10.0;
            (
                from + side * (400.0 + 15.0 * angle.sin()),
                y + 15.0 - 15.0 * angle.cos(),
            )
        }));
    }
    let samples: Vec<RawTouchSample> = path
        .iter()
        .enumerate()
        .map(|(i, &(x, y))| sample(x, y, 0.5, i as f64 / 240.0))
        .collect();
    let engine = Engine::drawing(&brush(BrushKind::Ballpoint, 8.0, 0.5), &samples);
    let live = ribbon_positions(&engine.ribbon().0);
    let done = full_positions(&engine.end().vertices);
    for (name, mesh) in [("live", live), ("finished", done)] {
        let painted: f64 = mesh
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|p| p.map(f64::from));
                0.5 * ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]))
            })
            .sum();
        let [seen, _] = Coverage::pair(&mesh, &mesh);
        let seen = seen.area() as f64 * CELL * CELL;
        // A single cap painted twice would add 25 pt².
        assert!(
            (painted - seen).abs() < 12.0,
            "{name}: painted {painted}, covers {seen}"
        );
    }
}

#[test]
fn a_shaky_tap_leaves_the_same_dot_in_every_path() {
    for (name, cfg) in [
        ("highlighter", brush(BrushKind::Highlighter, 12.0, 0.35)),
        ("calligraphy", brush(BrushKind::ItalicCalligraphy, 5.0, 1.0)),
        (
            "thin calligraphy",
            brush(BrushKind::ItalicCalligraphy, 2.0, 1.0),
        ),
        ("tape", brush(BrushKind::MaskingTape, 16.0, 0.9)),
        ("fountain", brush(BrushKind::Fountain, 3.0, 1.0)),
        ("ballpoint", brush(BrushKind::Ballpoint, 3.0, 1.0)),
    ] {
        let still = Engine::drawing(&cfg, &[sample(50.0, 50.0, 0.5, 0.0)]).end();
        let dot = 0.25 * core::f64::consts::PI * f64::from(still.points[0].width).powi(2);
        assert!(
            still.points[0].width > 0.9 * cfg.base_width,
            "{name}: dot of {} pt",
            still.points[0].width
        );
        for shake in [0.02_f32, 0.05, 0.15, 0.3] {
            for seed in 0..6_u16 {
                let samples: Vec<RawTouchSample> = (0..20_u16)
                    .map(|i| {
                        let a = f32::from(i) * 2.4 + f32::from(seed);
                        let r = shake * (f32::from(i) * 1.7 + 3.1 * f32::from(seed)).sin();
                        // Same peak pressure as the still tap.
                        let force = 0.5 - 0.02 * (f32::from(i) - 10.0).abs();
                        sample(
                            50.0 + r * a.cos(),
                            50.0 + r * a.sin(),
                            force,
                            f64::from(i) / 240.0,
                        )
                    })
                    .collect();
                let name = format!("{name}, {shake} pt, seed {seed}");
                let engine = Engine::drawing(&cfg, &samples);
                let live = engine.ribbon().0;
                let done = engine.end();
                assert_eq!(done.points.len(), 1, "{name}");
                assert_same_geometry(&name, &live, &done.vertices);
                assert_same_geometry(&name, &reopened(&cfg, &done.points), &done.vertices);
                let [area, _] = Coverage::pair(
                    &full_positions(&done.vertices),
                    &full_positions(&done.vertices),
                );
                let area = area.area() as f64 * CELL * CELL;
                assert!(
                    (area / dot - 1.0).abs() < 0.15,
                    "{name}: {area} pt², not {dot}"
                );
            }
        }
    }
}

#[test]
fn snapped_shapes_keep_straight_edges_after_saving() {
    let star: Vec<(f32, f32)> = (0..=10_u16)
        .map(|i| {
            let angle = core::f32::consts::TAU * f32::from(i) / 10.0 - core::f32::consts::FRAC_PI_2;
            let r = if i % 2 == 0 { 90.0 } else { 38.0 };
            (200.0 + r * angle.cos(), 200.0 + r * angle.sin())
        })
        .collect();
    let shapes: [(&str, Vec<(f32, f32)>); 6] = [
        (
            "rectangle",
            vec![
                (40.0, 40.0),
                (120.0, 40.0),
                (120.0, 100.0),
                (40.0, 100.0),
                (40.0, 40.0),
            ],
        ),
        (
            "large rectangle",
            vec![
                (50.0, 50.0),
                (650.0, 50.0),
                (650.0, 450.0),
                (50.0, 450.0),
                (50.0, 50.0),
            ],
        ),
        (
            "triangle",
            vec![(20.0, 20.0), (180.0, 20.0), (100.0, 158.0), (20.0, 20.0)],
        ),
        (
            "arrow",
            vec![
                (20.0, 120.0),
                (220.0, 120.0),
                (185.4, 100.0),
                (220.0, 120.0),
                (185.4, 140.0),
            ],
        ),
        ("star", star),
        ("long line", vec![(20.0, 20.0), (3_000.0, 400.0)]),
    ];
    for (name, corners) in shapes {
        for cfg in [
            brush(BrushKind::Ballpoint, 2.0, 1.0),
            brush(BrushKind::Fountain, 3.0, 1.0),
            brush(BrushKind::Highlighter, 8.0, 0.35),
        ] {
            let name = format!("{name}, brush {}", cfg.brush_kind);
            let done = Engine::drawing(&cfg, &held(along(&corners, 20))).end();
            assert_eq!(done.gesture, 1, "{name}: must snap");
            let shown = reopened(&cfg, &done.points);
            assert_same_geometry(&name, &shown, &done.vertices);
            let bulge = overshoot(&done.points, &shown);
            assert!(bulge < 0.05, "{name}: {bulge} pt outside its edges");

            // The file format rounds to 0.01 pt.
            let mask = ink_doc::ChannelMask(ink_doc::ChannelMask::WIDTH);
            let bytes = ink_doc::encode_stroke_points_inks(&done.points, mask, None)
                .expect("exported points must be storable");
            let saved = ink_doc::decode_stroke_points_inks(&bytes)
                .expect("round trip")
                .1;
            let bulge = overshoot(&done.points, &reopened(&cfg, &saved));
            assert!(
                bulge < 0.1,
                "{name}: {bulge} pt outside its edges after saving"
            );
        }
    }
}

/// The streamline slider must change the ink, not only the settings.
#[test]
fn streamline_smooths_a_shaky_hand() {
    // Slow waves, because a straight line would be recognized as a shape.
    let steady = |x: f32| 100.0 + 30.0 * ((x - 20.0) / 300.0 * 1.5 * core::f32::consts::TAU).sin();
    let samples: Vec<RawTouchSample> = (0..240_u16)
        .map(|i| {
            let t = f32::from(i) / 240.0;
            // A tremor of 1 pt at 20 Hz.
            let shake = (t * 20.0 * core::f32::consts::TAU).sin();
            RawTouchSample {
                x: 20.0 + 300.0 * t,
                y: steady(20.0 + 300.0 * t) + shake,
                force: 0.5,
                altitude: 1.2,
                timestamp_sec: 1.0 + f64::from(i) / 240.0,
                phase: if i == 0 {
                    TouchPhase::Began as u8
                } else {
                    TouchPhase::Moved as u8
                },
                zoom_scale: 1.0,
                ..RawTouchSample::default()
            }
        })
        .collect();
    let tremor = |streamline: f32| {
        let mut brush = BrushDescriptor::preset(BrushKind::Fountain).to_brush_config_c();
        brush.streamline = streamline;
        let points = Engine::drawing(&brush, &samples).end().points;
        // Leave out both ends, where the fit has points on one side only.
        let inner: Vec<f32> = points
            .iter()
            .filter(|p| (60.0..280.0).contains(&p.x))
            .map(|p| (p.y - steady(p.x)).abs())
            .collect();
        inner.iter().copied().fold(0.0_f32, f32::max)
    };
    let (none, normal, full) = (tremor(0.0), tremor(0.25), tremor(1.0));
    println!("tremor left: {none:.3} {normal:.3} {full:.3} pt");
    assert!(normal < none * 0.9, "{none} {normal}");
    assert!(full < normal * 0.8, "{normal} {full}");
}
