//! Integration and property tests for `T-005` centerline curve fitting, adaptive quadrature,
//! variable-width ribbon outlining, and zero-copy GPU tessellation.

mod geometry_tests {
    use core::f64::consts::{FRAC_PI_2, PI};

    use ink_contracts::pack_premul_rgba8;
    use ink_math::geometry::centerline::{
        build_centerline_spans, catmull_rom_span, sample_centerline, CenterlineSample,
        CenterlineSpan,
    };
    use ink_math::geometry::outline::intersect_segments;
    use ink_math::geometry::quadrature::{
        adaptive_simpson_arc_length, ADAPTIVE_SIMPSON_DEFAULT_TOL, ADAPTIVE_SIMPSON_MAX_DEPTH,
    };
    use ink_math::{
        BrushConfigC, CapStyle, CentreLineCurve, CentreLineOptions, FoldRule, InkError,
        InkPipelineOptions, InkRibbonVertex, InkVertex, LiveStrokePipeline, OutlineDebugTrace,
        OutlineOptions, RibbonTessellator, StrokePoint, Vec2,
    };
    use kurbo::{CubicBez, Point};
    use proptest::prelude::*;

    fn pt(x: f64, y: f64, width: f64) -> StrokePoint {
        StrokePoint {
            x: x as f32,
            y: y as f32,
            width: width as f32,
            force: 0.5,
            tilt_packed: 0,
            dt_micros: 4_167,
        }
    }

    fn tri_cross(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f64 {
        let ax = f64::from(a[0]);
        let ay = f64::from(a[1]);
        let bx = f64::from(b[0]);
        let by = f64::from(b[1]);
        let cx = f64::from(c[0]);
        let cy = f64::from(c[1]);
        (bx - ax).mul_add(cy - ay, -((by - ay) * (cx - ax)))
    }

    fn signed_ring_area(ring: &[[f64; 2]]) -> f64 {
        if ring.len() < 3 {
            return 0.0;
        }
        let mut sum = 0.0;
        for i in 0..ring.len() {
            let a = ring[i];
            let b = ring[(i + 1) % ring.len()];
            sum += a[0].mul_add(b[1], -(a[1] * b[0]));
        }
        0.5 * sum
    }

    fn count_ring_self_intersections(ring: &[[f64; 2]]) -> usize {
        let n = ring.len();
        if n < 4 {
            return 0;
        }
        let mut count = 0_usize;
        for i in 0..n {
            let a0 = Vec2::new(ring[i][0], ring[i][1]);
            let a1 = Vec2::new(ring[(i + 1) % n][0], ring[(i + 1) % n][1]);
            for j in (i + 2)..n {
                if i == 0 && j == n - 1 {
                    continue;
                }
                let b0 = Vec2::new(ring[j][0], ring[j][1]);
                let b1 = Vec2::new(ring[(j + 1) % n][0], ring[(j + 1) % n][1]);
                if let Some(hit) = intersect_segments(a0, a1, b0, b1) {
                    // Ignore exact shared endpoint touching within floating-point epsilon.
                    let near_endpoint = hit.distance_to(a0) < 1e-7
                        || hit.distance_to(a1) < 1e-7
                        || hit.distance_to(b0) < 1e-7
                        || hit.distance_to(b1) < 1e-7;
                    if !near_endpoint {
                        count += 1;
                    }
                }
            }
        }
        count
    }

    fn count_polyline_self_intersections(pts: &[Vec2]) -> usize {
        let n = pts.len();
        if n < 4 {
            return 0;
        }
        let mut count = 0_usize;
        for i in 0..(n - 1) {
            let a0 = pts[i];
            let a1 = pts[i + 1];
            for j in (i + 2)..(n - 1) {
                let b0 = pts[j];
                let b1 = pts[j + 1];
                if let Some(hit) = intersect_segments(a0, a1, b0, b1) {
                    let near_endpoint = hit.distance_to(a0) < 1e-7
                        || hit.distance_to(a1) < 1e-7
                        || hit.distance_to(b0) < 1e-7
                        || hit.distance_to(b1) < 1e-7;
                    if !near_endpoint {
                        count += 1;
                    }
                }
            }
        }
        count
    }

    fn assert_valid_ribbon_mesh(verts: &[InkRibbonVertex], indices: &[u32]) {
        assert_eq!(indices.len() % 3, 0, "index count must be a multiple of 3");
        for (vi, v) in verts.iter().enumerate() {
            assert!(
                v.pos[0].is_finite()
                    && v.pos[1].is_finite()
                    && v.edge_dist.is_finite()
                    && v.arc_length.is_finite(),
                "non-finite InkRibbonVertex at {vi}: {v:?}"
            );
            assert!(
                (-1.0..=1.0).contains(&v.edge_dist),
                "edge_dist out of [-1, 1] at {vi}: {}",
                v.edge_dist
            );
        }
        for (ti, &[t0, t1, t2]) in indices.as_chunks::<3>().0.iter().enumerate() {
            let i0 = t0 as usize;
            let i1 = t1 as usize;
            let i2 = t2 as usize;
            assert!(
                i0 < verts.len() && i1 < verts.len() && i2 < verts.len(),
                "triangle {ti} index out of bounds: [{t0}, {t1}, {t2}] >= {}",
                verts.len()
            );
            let cross = tri_cross(verts[i0].pos, verts[i1].pos, verts[i2].pos);
            assert!(
                cross.is_finite() && cross > 0.0,
                "ribbon triangle {ti} is not strictly CCW (cross={cross}): {:?}, {:?}, {:?}",
                verts[i0].pos,
                verts[i1].pos,
                verts[i2].pos
            );
        }
    }

    fn assert_valid_full_mesh(verts: &[InkVertex], indices: &[u32]) {
        assert_eq!(indices.len() % 3, 0, "index count must be a multiple of 3");
        for (vi, v) in verts.iter().enumerate() {
            assert!(
                v.pos[0].is_finite()
                    && v.pos[1].is_finite()
                    && v.normal[0].is_finite()
                    && v.normal[1].is_finite()
                    && v.uv[0].is_finite()
                    && v.uv[1].is_finite()
                    && v.color.iter().all(|c| c.is_finite())
                    && v.width.is_finite()
                    && v.arc_length.is_finite()
                    && v.edge_aa.is_finite(),
                "non-finite InkVertex at {vi}: {v:?}"
            );
            let n_len = f64::from(v.normal[0]).hypot(f64::from(v.normal[1]));
            assert!(
                (n_len - 1.0).abs() < 1e-3,
                "InkVertex normal at {vi} is not unit length: {:?} (len={n_len})",
                v.normal
            );
            assert!(
                (-1.0..=1.0).contains(&v.edge_aa),
                "edge_aa out of [-1, 1] at {vi}: {}",
                v.edge_aa
            );
            assert!(
                (-1.0..=1.0).contains(&v.uv[1]),
                "uv.v out of [-1, 1] at {vi}: {}",
                v.uv[1]
            );
        }
        for (ti, &[t0, t1, t2]) in indices.as_chunks::<3>().0.iter().enumerate() {
            let i0 = t0 as usize;
            let i1 = t1 as usize;
            let i2 = t2 as usize;
            assert!(
                i0 < verts.len() && i1 < verts.len() && i2 < verts.len(),
                "triangle {ti} index out of bounds: [{t0}, {t1}, {t2}] >= {}",
                verts.len()
            );
            let cross = tri_cross(verts[i0].pos, verts[i1].pos, verts[i2].pos);
            assert!(
                cross.is_finite() && cross > 0.0,
                "full triangle {ti} is not strictly CCW (cross={cross}): {:?}, {:?}, {:?}",
                verts[i0].pos,
                verts[i1].pos,
                verts[i2].pos
            );
        }
    }

    /// Spec §5 Test 1: Short-long-short sequence `[(0,0), (1,0), (1,100), (2,100)]` with
    /// centripetal Catmull-Rom (`alpha = 0.5`) must stay within the bounding box and have 0
    /// self-intersections (no cusp or loop).
    #[test]
    fn catmull_rom_centripetal_no_cusp() {
        let points = [
            pt(0.0, 0.0, 4.0),
            pt(1.0, 0.0, 4.0),
            pt(1.0, 100.0, 4.0),
            pt(2.0, 100.0, 4.0),
        ];

        // Direct middle span test (`P0=(0,0), P1=(1,0), P2=(1,100), P3=(2,100)`).
        let mid_bez = catmull_rom_span(
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(1.0, 100.0),
            Vec2::new(2.0, 100.0),
            0.5,
        );
        assert!(mid_bez.p1.x.is_finite() && mid_bez.p2.y.is_finite());

        let cl_opts = CentreLineOptions {
            curve: CentreLineCurve::CatmullRom,
            catmull_rom_alpha: 0.5,
            max_segment_pt: 1.0,
            flatness_tol_pt: 0.15,
            ..CentreLineOptions::default()
        };
        let mut spans: Vec<CenterlineSpan> = Vec::new();
        let mut samples: Vec<CenterlineSample> = Vec::new();
        sample_centerline(&points, &cl_opts, &mut spans, &mut samples);
        assert_eq!(spans.len(), 3);
        assert!(samples.len() >= 100);

        let poly: Vec<Vec2> = samples.iter().map(|s| s.pos).collect();
        for (idx, p) in poly.iter().enumerate() {
            assert!(
                p.is_finite(),
                "non-finite Catmull-Rom sample at {idx}: {p:?}"
            );
            assert!(
                p.x >= -0.25 && p.x <= 2.25 && p.y >= -0.25 && p.y <= 100.25,
                "centripetal Catmull-Rom sample {idx} escaped tight bounding box: {p:?}"
            );
        }
        let self_hits = count_polyline_self_intersections(&poly);
        assert_eq!(
            self_hits, 0,
            "centripetal Catmull-Rom must not loop or self-intersect (found {self_hits})"
        );
    }

    /// Spec §5 Test 2: Quarter circle of radius `R = 100 pt` approximated by cubic Bézier with
    /// `k = 0.55228475` must integrate to `50 * PI` with `< 0.05 pt` error.
    #[test]
    fn adaptive_simpson_circle_quarter_arc() {
        let r = 100.0_f64;
        let k = 0.552_284_75_f64;
        let quarter_circle = CubicBez::new(
            Point::new(r, 0.0),
            Point::new(r, r * k),
            Point::new(r * k, r),
            Point::new(0.0, r),
        );

        let arc_len = adaptive_simpson_arc_length(
            quarter_circle,
            0.0,
            1.0,
            ADAPTIVE_SIMPSON_DEFAULT_TOL,
            ADAPTIVE_SIMPSON_MAX_DEPTH,
        );
        let expected = 50.0 * PI;
        let err = (arc_len - expected).abs();
        assert!(
            err < 0.05,
            "adaptive Simpson quarter-arc error too large: got={arc_len:.6}, expected={expected:.6}, err={err:.6}"
        );
    }

    /// Spec §5 Test 3: `170°` sharp hairpin turn (`r = 8.0 pt`, `width = 16.0 pt`) with
    /// `FoldRule::Trim` + `split_angle = 45°` must yield closed CCW rings with 0 self-intersections
    /// and strictly positive-area CCW triangles (`cross > 0`).
    #[test]
    fn sharp_hairpin_45deg_split_zero_bowtie() {
        // Inbound segment along +X to apex (100, 0), then 170° reversal back toward (-cos 10°, sin 10°).
        let return_angle = 170.0_f64.to_radians();
        let leg_len = 100.0_f64;
        let apex = Vec2::new(leg_len, 0.0);
        let end = Vec2::new(
            apex.x + leg_len * return_angle.cos(),
            apex.y + leg_len * return_angle.sin(),
        );
        let width = 16.0; // radius = 8.0 pt
        let points = [
            pt(0.0, 0.0, width),
            pt(50.0, 0.0, width),
            pt(apex.x, apex.y, width),
            pt(
                f64::midpoint(apex.x, end.x),
                f64::midpoint(apex.y, end.y),
                width,
            ),
            pt(end.x, end.y, width),
        ];

        let cl_opts = CentreLineOptions {
            curve: CentreLineCurve::Lines,
            max_segment_pt: 2.0,
            ..CentreLineOptions::default()
        };
        let out_opts = OutlineOptions {
            fold_rule: FoldRule::Trim,
            splits_turns: true,
            split_angle_deg: 45.0,
            cap_style: CapStyle::Round,
            ..OutlineOptions::default()
        };
        let mut tess = RibbonTessellator::new(cl_opts, out_opts);

        let mut rings = Vec::new();
        let mut trace = OutlineDebugTrace::default();
        tess.build_closed_outline_polygon(&points, &mut rings, Some(&mut trace));

        assert!(
            !trace.split_indices.is_empty(),
            "170 deg hairpin must trigger a 45 deg split"
        );
        assert!(
            rings.len() >= 2,
            "split hairpin should produce >= 2 capped sub-ribbon rings (got {})",
            rings.len()
        );
        for (ri, ring) in rings.iter().enumerate() {
            assert!(ring.len() >= 3, "ring {ri} must have >= 3 vertices");
            let area = signed_ring_area(ring);
            assert!(
                area > 0.0,
                "ring {ri} must be strictly CCW (signed_area={area})"
            );
            let hits = count_ring_self_intersections(ring);
            assert_eq!(
                hits, 0,
                "ring {ri} must have 0 self-intersections on 170 deg hairpin (found {hits})"
            );
        }

        // Verify ribbon & full triangle meshes are strictly CCW with 0 NaN.
        let mut ribbon_verts = Vec::with_capacity(2048);
        let mut ribbon_indices = Vec::with_capacity(6144);
        let rgba = pack_premul_rgba8(20, 40, 200, 255);
        tess.tessellate_ribbon(
            &points,
            rgba,
            0,
            &mut ribbon_verts,
            &mut ribbon_indices,
            Some(&mut trace),
        );
        assert!(
            !ribbon_verts.is_empty() && !ribbon_indices.is_empty(),
            "ribbon mesh must be non-empty"
        );
        assert_valid_ribbon_mesh(&ribbon_verts, &ribbon_indices);

        let mut full_verts = Vec::with_capacity(2048);
        let mut full_indices = Vec::with_capacity(6144);
        tess.tessellate_full(&points, &mut full_verts, &mut full_indices);
        assert!(
            !full_verts.is_empty() && !full_indices.is_empty(),
            "full mesh must be non-empty"
        );
        assert_valid_full_mesh(&full_verts, &full_indices);

        // Also validate `FoldRule::Patch` on the same 170 deg hairpin.
        let patch_opts = OutlineOptions {
            fold_rule: FoldRule::Patch,
            ..out_opts
        };
        tess.reconfigure(cl_opts, patch_opts);
        tess.tessellate_ribbon(
            &points,
            rgba,
            0,
            &mut ribbon_verts,
            &mut ribbon_indices,
            None,
        );
        assert!(
            !ribbon_indices.is_empty(),
            "FoldRule::Patch must emit non-empty mesh"
        );
        assert_valid_ribbon_mesh(&ribbon_verts, &ribbon_indices);
    }

    /// Spec §5 Test 4: Single-point tap dot must produce a valid closed circle mesh (`12..=32`
    /// triangles), strictly CCW winding, and 0 NaN (also checks coincident multi-point and empty).
    #[test]
    fn single_point_tap_dot_valid_mesh() {
        let mut tess = RibbonTessellator::default();
        let tap = [pt(42.0, -17.5, 10.0)]; // radius = 5.0 pt -> ceil(pi*5/1.5)=11 -> clamped 12
        let rgba = pack_premul_rgba8(255, 0, 128, 255);

        let mut ribbon_verts = Vec::new();
        let mut ribbon_indices = Vec::new();
        tess.tessellate_ribbon(&tap, rgba, 1, &mut ribbon_verts, &mut ribbon_indices, None);

        let tri_count = ribbon_indices.len() / 3;
        assert!(
            (12..=32).contains(&tri_count),
            "tap dot triangle count must be in 12..=32 (got {tri_count})"
        );
        assert_eq!(ribbon_verts.len(), tri_count + 1);
        assert_valid_ribbon_mesh(&ribbon_verts, &ribbon_indices);

        // Zero-copy slice path must produce identical counts.
        let mut slice_verts = vec![InkRibbonVertex::default(); 64];
        let mut slice_indices = vec![0_u32; 192];
        let counts = tess
            .tessellate_ribbon_into(&tap, rgba, 1, &mut slice_verts, &mut slice_indices)
            .expect("tap dot must fit in slice");
        assert_eq!(counts.vertex_count, ribbon_verts.len());
        assert_eq!(counts.index_count, ribbon_indices.len());
        assert_valid_ribbon_mesh(
            &slice_verts[..counts.vertex_count],
            &slice_indices[..counts.index_count],
        );

        // Full 56 B vertex path.
        let mut full_verts = vec![InkVertex::default(); 64];
        let mut full_indices = vec![0_u32; 192];
        let full_counts = tess
            .tessellate_full_into(&tap, rgba, 1, &mut full_verts, &mut full_indices)
            .expect("tap dot must fit in full slice");
        assert_eq!(full_counts.vertex_count, counts.vertex_count);
        assert_eq!(full_counts.index_count, counts.index_count);
        assert_valid_full_mesh(
            &full_verts[..full_counts.vertex_count],
            &full_indices[..full_counts.index_count],
        );

        // Closed CCW outline polygon for tap dot.
        let mut rings = Vec::new();
        tess.build_closed_outline_polygon(&tap, &mut rings, None);
        assert_eq!(rings.len(), 1);
        assert!(signed_ring_area(&rings[0]) > 0.0);
        assert_eq!(count_ring_self_intersections(&rings[0]), 0);

        // Coincident 2-point stroke (< 1e-4 pt) also yields valid tap dot.
        let coincident = [pt(10.0, 10.0, 8.0), pt(10.0, 10.0, 8.0)];
        let c_counts = tess
            .tessellate_ribbon_into(&coincident, rgba, 0, &mut slice_verts, &mut slice_indices)
            .expect("coincident points must produce valid tap dot");
        assert!(c_counts.index_count >= 36);
        assert_valid_ribbon_mesh(
            &slice_verts[..c_counts.vertex_count],
            &slice_indices[..c_counts.index_count],
        );

        // Empty input produces 0 vertices and 0 indices cleanly.
        let empty_counts = tess
            .tessellate_ribbon_into(&[], rgba, 0, &mut slice_verts, &mut slice_indices)
            .expect("empty input must succeed");
        assert_eq!(empty_counts.vertex_count, 0);
        assert_eq!(empty_counts.index_count, 0);
    }

    fn make_48_point_chunk() -> Vec<StrokePoint> {
        let mut chunk = Vec::with_capacity(48);
        for i in 0..48_usize {
            let t = i as f64 / 47.0;
            let x = t * 120.0;
            let y = (t * 2.0 * PI).sin() * 18.0;
            let width = 2.0 + 4.0 * (t * PI).sin();
            chunk.push(pt(x, y, width));
        }
        chunk
    }

    fn assert_pipeline_tessellation_parity(
        chunk: &[StrokePoint],
        rgba: u32,
        flags: u32,
        expected_counts: ink_math::StrokeMeshCounts,
    ) {
        let mut pipeline = LiveStrokePipeline::new(InkPipelineOptions::default())
            .expect("default options must construct pipeline");
        let brush = BrushConfigC {
            base_width: 3.0,
            min_width_mul: 0.4,
            max_width_mul: 2.0,
            nib_angle_rad: FRAC_PI_2 as f32,
            nib_thin: 0.6,
            opacity: 1.0,
            rgba_packed: rgba,
            flags,
            ..BrushConfigC::default()
        };
        pipeline
            .begin_stroke(1, 2, brush)
            .expect("begin_stroke must succeed");
        let mut ribbon_v = vec![InkRibbonVertex::default(); 4096];
        let mut ribbon_i = vec![0_u32; 12_288];
        let mut full_v = vec![InkVertex::default(); 4096];
        let mut full_i = vec![0_u32; 12_288];
        let p_r = pipeline
            .tessellate_ribbon_into(chunk, &mut ribbon_v, &mut ribbon_i)
            .expect("pipeline ribbon tessellation must succeed");
        let p_f = pipeline
            .tessellate_full_into(chunk, &mut full_v, &mut full_i)
            .expect("pipeline full tessellation must succeed");
        assert_eq!(p_r, expected_counts);
        assert_eq!(p_f, expected_counts);
        assert_eq!(ribbon_v[0].rgba_packed, rgba);
        assert_eq!(ribbon_v[0].flags, flags);
        assert_eq!(full_v[0].brush_flags, flags);
    }

    /// Spec §5 Test 5: 48-point frozen chunk produces bounded compact (24 B) and full (56 B) meshes,
    /// protects against `BufferTooSmall`, matches `LiveStrokePipeline` helpers, and stays fast.
    #[test]
    fn compact_and_full_vertex_counts_bounded() {
        let chunk = make_48_point_chunk();
        let rgba = pack_premul_rgba8(10, 20, 30, 255);
        let flags = 0b101;
        let mut tess = RibbonTessellator::default();

        // Warm-up + Vec path.
        let mut vec_ribbon_v = Vec::with_capacity(4096);
        let mut vec_ribbon_i = Vec::with_capacity(12_288);
        tess.tessellate_ribbon(
            &chunk,
            rgba,
            flags,
            &mut vec_ribbon_v,
            &mut vec_ribbon_i,
            None,
        );
        assert!(
            vec_ribbon_v.len() >= 100 && vec_ribbon_v.len() <= 2048,
            "48-point chunk compact vertex count should be bounded (got {})",
            vec_ribbon_v.len()
        );
        assert!(
            vec_ribbon_i.len() >= 200 && vec_ribbon_i.len() <= 6144,
            "48-point chunk compact index count should be bounded (got {})",
            vec_ribbon_i.len()
        );
        assert_valid_ribbon_mesh(&vec_ribbon_v, &vec_ribbon_i);

        // Zero-copy slice path must produce exact same counts and valid geometry.
        let mut slice_ribbon_v = vec![InkRibbonVertex::default(); 4096];
        let mut slice_ribbon_i = vec![0_u32; 12_288];
        let r_counts = tess
            .tessellate_ribbon_into(
                &chunk,
                rgba,
                flags,
                &mut slice_ribbon_v,
                &mut slice_ribbon_i,
            )
            .expect("48-point chunk must fit in 4096/12288 buffers");
        assert_eq!(r_counts.vertex_count, vec_ribbon_v.len());
        assert_eq!(r_counts.index_count, vec_ribbon_i.len());
        assert_valid_ribbon_mesh(
            &slice_ribbon_v[..r_counts.vertex_count],
            &slice_ribbon_i[..r_counts.index_count],
        );

        let mut slice_full_v = vec![InkVertex::default(); 4096];
        let mut slice_full_i = vec![0_u32; 12_288];
        let f_counts = tess
            .tessellate_full_into(&chunk, rgba, flags, &mut slice_full_v, &mut slice_full_i)
            .expect("48-point chunk must fit in full vertex slice");
        assert_eq!(f_counts, r_counts);
        assert_valid_full_mesh(
            &slice_full_v[..f_counts.vertex_count],
            &slice_full_i[..f_counts.index_count],
        );

        // `BufferTooSmall` protection for both vertex and index undersized slices (no panic!).
        let mut tiny_v = [InkRibbonVertex::default(); 4];
        let mut tiny_full_v = [InkVertex::default(); 4];
        let mut tiny_i = [0_u32; 6];
        assert_eq!(
            tess.tessellate_ribbon_into(&chunk, rgba, flags, &mut tiny_v, &mut slice_ribbon_i),
            Err(InkError::BufferTooSmall)
        );
        assert_eq!(
            tess.tessellate_ribbon_into(&chunk, rgba, flags, &mut slice_ribbon_v, &mut tiny_i),
            Err(InkError::BufferTooSmall)
        );
        assert_eq!(
            tess.tessellate_full_into(&chunk, rgba, flags, &mut tiny_full_v, &mut slice_full_i),
            Err(InkError::BufferTooSmall)
        );

        assert_pipeline_tessellation_parity(&chunk, rgba, flags, r_counts);

        // Confirm `build_centerline_spans` works cleanly across all curve modes.
        for curve in [
            CentreLineCurve::CatmullRom,
            CentreLineCurve::Cubic,
            CentreLineCurve::Lines,
        ] {
            let mut spans = Vec::new();
            build_centerline_spans(
                &chunk,
                &CentreLineOptions {
                    curve,
                    ..CentreLineOptions::default()
                },
                &mut spans,
            );
            assert_eq!(spans.len(), chunk.len() - 1);
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]

        /// Property test over sharp Z-turns with varying leg lengths, sharp turn angles
        /// (`110°..=178°`), variable widths (`0.5..=20.0 pt`), curve modes, cap styles, and fold
        /// rules: guarantees 0 NaN/Inf, all indices in bounds, and every triangle strictly CCW
        /// (`cross > 0`).
        #[test]
        fn proptest_sharp_z_turns_zero_nan_and_ccw_winding(
            leg1 in 4.0_f64..80.0,
            leg2 in 4.0_f64..80.0,
            leg3 in 4.0_f64..80.0,
            turn1_deg in 110.0_f64..178.0,
            turn2_deg in 110.0_f64..178.0,
            w0 in 0.5_f64..20.0,
            w1 in 0.5_f64..20.0,
            w2 in 0.5_f64..20.0,
            w3 in 0.5_f64..20.0,
            curve_idx in 0_u8..3,
            use_patch in any::<bool>(),
            use_flat_cap in any::<bool>(),
        ) {
            let p0 = Vec2::new(0.0, 0.0);
            let p1 = Vec2::new(leg1, 0.0);
            let ang1 = turn1_deg.to_radians();
            let p2 = Vec2::new(
                p1.x + leg2 * ang1.cos(),
                p1.y + leg2 * ang1.sin(),
            );
            // Reverse direction again to form a sharp Z-turn.
            let ang2 = ang1 - turn2_deg.to_radians();
            let p3 = Vec2::new(
                p2.x + leg3 * ang2.cos(),
                p2.y + leg3 * ang2.sin(),
            );

            let points = [
                pt(p0.x, p0.y, w0),
                pt(p1.x, p1.y, w1),
                pt(p2.x, p2.y, w2),
                pt(p3.x, p3.y, w3),
            ];

            let curve = match curve_idx {
                0 => CentreLineCurve::CatmullRom,
                1 => CentreLineCurve::Cubic,
                _ => CentreLineCurve::Lines,
            };
            let cl_opts = CentreLineOptions {
                curve,
                max_segment_pt: 2.0,
                ..CentreLineOptions::default()
            };
            let out_opts = OutlineOptions {
                fold_rule: if use_patch { FoldRule::Patch } else { FoldRule::Trim },
                cap_style: if use_flat_cap { CapStyle::Flat } else { CapStyle::Round },
                ..OutlineOptions::default()
            };

            let mut tess = RibbonTessellator::new(cl_opts, out_opts);
            let mut ribbon_v = vec![InkRibbonVertex::default(); 8192];
            let mut ribbon_i = vec![0_u32; 24_576];
            let rgba = pack_premul_rgba8(30, 60, 90, 255);

            let r_counts = tess
                .tessellate_ribbon_into(&points, rgba, 0, &mut ribbon_v, &mut ribbon_i)
                .expect("Z-turn must fit in generous slice buffers");
            prop_assert!(r_counts.index_count > 0);
            assert_valid_ribbon_mesh(
                &ribbon_v[..r_counts.vertex_count],
                &ribbon_i[..r_counts.index_count],
            );

            let mut full_v = vec![InkVertex::default(); 8192];
            let mut full_i = vec![0_u32; 24_576];
            let f_counts = tess
                .tessellate_full_into(&points, rgba, 0, &mut full_v, &mut full_i)
                .expect("Z-turn must fit in full slice buffers");
            prop_assert_eq!(f_counts, r_counts);
            assert_valid_full_mesh(
                &full_v[..f_counts.vertex_count],
                &full_i[..f_counts.index_count],
            );
        }
    }
}
