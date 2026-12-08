//! Integration and property tests for `T-004` online 3D `(x, y, lambda * r)` RDP simplification.

mod rdp_simplify_tests {
    use core::f64::consts::TAU;

    use ink_math::simplify::{
        effective_tolerance, point_to_segment_3d_distance, OnlineRdp3D, SimplifyOptions, ZoomRule,
    };
    use ink_math::{
        touch_flags, BrushConfigC, InkPipelineOptions, LiveStrokePipeline, RawTouchSample,
        StrokePoint, TouchInputKind, TouchPhase,
    };
    use proptest::prelude::*;

    fn make_point(x: f64, y: f64, radius: f64, dt_micros: u32) -> StrokePoint {
        StrokePoint {
            x: x as f32,
            y: y as f32,
            width: (2.0 * radius) as f32,
            force: ((radius - 1.0) / 3.0).clamp(0.0, 1.0) as f32,
            tilt_packed: 0,
            dt_micros,
        }
    }

    fn verify_every_discarded_point_within_tolerance(
        input: &[StrokePoint],
        kept: &[StrokePoint],
        eps_eff: f64,
        lambda: f64,
    ) -> f64 {
        assert!(!kept.is_empty(), "non-empty input must emit >= 1 point");

        // Reconstruct cumulative microsecond timestamps to map each kept point back to its
        // exact original index in `input` (works whenever every non-initial dt_micros > 0).
        let mut input_ts = Vec::with_capacity(input.len());
        let mut acc = 0_u64;
        for pt in input {
            acc = acc.saturating_add(u64::from(pt.dt_micros));
            input_ts.push(acc);
        }

        let mut kept_orig_indices = Vec::with_capacity(kept.len());
        let mut k_acc = 0_u64;
        let mut scan = 0_usize;
        for pt in kept {
            k_acc = k_acc.saturating_add(u64::from(pt.dt_micros));
            while scan < input_ts.len() && input_ts[scan] < k_acc {
                scan += 1;
            }
            assert!(
                scan < input_ts.len() && input_ts[scan] == k_acc,
                "kept point timestamp {k_acc} must match an original input timestamp"
            );
            kept_orig_indices.push(scan);
            scan += 1;
        }

        assert_eq!(kept_orig_indices[0], 0, "first input point must be kept");
        assert_eq!(
            kept_orig_indices[kept_orig_indices.len() - 1],
            input.len() - 1,
            "last input point must be kept"
        );

        let mut worst_err = 0.0_f64;
        for seg in 0..kept_orig_indices.len().saturating_sub(1) {
            let lo = kept_orig_indices[seg];
            let hi = kept_orig_indices[seg + 1];
            let t_a = (input_ts[lo] as f64) * 1e-6;
            let t_b = (input_ts[hi] as f64) * 1e-6;

            for k in (lo + 1)..hi {
                let t_p = (input_ts[k] as f64) * 1e-6;
                let err = point_to_segment_3d_distance(
                    &input[k], &input[lo], &input[hi], t_p, t_a, t_b, lambda,
                );
                assert!(
                    err.is_finite() && err <= eps_eff + 1e-9,
                    "discarded point {k} between [{lo}, {hi}] exceeded tolerance: err={err} > eps={eps_eff}"
                );
                worst_err = worst_err.max(err);
            }
        }
        worst_err
    }

    /// Spec §5 Test 1: Straight horizontal line (`y = 0, x in [0, 100]`, 100 points) with a
    /// triangular radius peak (`r: 1.0 -> 4.0 -> 1.0`) in the center.
    /// 3D RDP must preserve the pressure inflection peak and keep every discarded error <= 0.2 pt.
    #[test]
    fn preserves_pressure_inflection_on_straight_line() {
        let opts = SimplifyOptions::default();
        let mut rdp = OnlineRdp3D::new(opts);
        let mut kept = Vec::new();
        let mut input = Vec::with_capacity(100);

        let peak_idx = 50_usize;
        for i in 0..100_usize {
            let x = (i as f64) * (100.0 / 99.0);
            let r = if i <= peak_idx {
                1.0 + 3.0 * (i as f64) / (peak_idx as f64)
            } else {
                4.0 - 3.0 * ((i - peak_idx) as f64) / ((99 - peak_idx) as f64)
            };
            let dt = if i == 0 { 0 } else { 4_167 };
            let pt = make_point(x, 0.0, r, dt);
            input.push(pt);
            let _ = rdp.push_frozen(pt, 1.0, &mut kept);
        }
        let _ = rdp.finish(1.0, &mut kept);

        let stats = rdp.stats();
        assert_eq!(stats.input_points, 100);
        assert_eq!(stats.kept_points, kept.len());
        assert!(
            stats.max_discarded_error_pt <= 0.2 + 1e-9,
            "max_discarded_error_pt exceeded 0.2 pt: {}",
            stats.max_discarded_error_pt
        );

        // Peak point (r = 4.0 => width = 8.0) MUST be preserved in `kept`.
        let has_peak = kept
            .iter()
            .any(|p| (f64::from(p.width) * 0.5 - 4.0).abs() < 1e-4);
        assert!(
            has_peak,
            "3D RDP must preserve the triangular pressure peak (r = 4.0) on a straight line; kept={kept:?}"
        );

        // Verify massive compression on the two linear ramps (only start, peak, end needed).
        assert!(
            kept.len() <= 5,
            "linear pressure triangle should compress tightly, got {} points",
            kept.len()
        );

        let independent_max =
            verify_every_discarded_point_within_tolerance(&input, &kept, 0.2, 1.0);
        assert!(independent_max <= 0.2 + 1e-9);
    }

    /// Spec §5 Test 2: `ZoomRule::ScreenWhenZoomedIn` gives `0.04 pt` at `zoom = 5.0` and
    /// `0.20 pt` at `zoom = 0.5`.
    #[test]
    fn zoom_rule_screen_when_zoomed_in() {
        let eps_zoomed_in = effective_tolerance(0.2, 5.0, ZoomRule::ScreenWhenZoomedIn);
        let eps_zoomed_out = effective_tolerance(0.2, 0.5, ZoomRule::ScreenWhenZoomedIn);

        assert!(
            (eps_zoomed_in - 0.04).abs() < 1e-12,
            "expected 0.04 pt at zoom=5.0, got {eps_zoomed_in}"
        );
        assert!(
            (eps_zoomed_out - 0.20).abs() < 1e-12,
            "expected 0.20 pt at zoom=0.5, got {eps_zoomed_out}"
        );

        // Verify zoomed-in simplification retains strictly more detail on a fine curve than zoomed-out.
        let mut rdp_hi = OnlineRdp3D::new(SimplifyOptions::default());
        let mut rdp_lo = OnlineRdp3D::new(SimplifyOptions::default());
        let mut kept_hi = Vec::new();
        let mut kept_lo = Vec::new();

        for i in 0..80_usize {
            let x = i as f64 * 1.5;
            // Gentle wave with amplitude 0.12 pt (< 0.20 pt zoomed-out, > 0.04 pt zoomed-in).
            let y = 0.12 * (x * 0.25).sin();
            let pt = make_point(x, y, 1.25, if i == 0 { 0 } else { 4_167 });
            let _ = rdp_hi.push_frozen(pt, 5.0, &mut kept_hi);
            let _ = rdp_lo.push_frozen(pt, 0.5, &mut kept_lo);
        }
        let _ = rdp_hi.finish(5.0, &mut kept_hi);
        let _ = rdp_lo.finish(0.5, &mut kept_lo);

        assert!(
            kept_hi.len() > kept_lo.len(),
            "zoom=5.0 ({}) should keep more points than zoom=0.5 ({}) on a 0.12 pt wave",
            kept_hi.len(),
            kept_lo.len()
        );
        assert!(rdp_hi.stats().max_discarded_error_pt <= 0.04 + 1e-9);
        assert!(rdp_lo.stats().max_discarded_error_pt <= 0.20 + 1e-9);
    }

    /// Spec §5 Test 3: 200-point straight constant-pressure line must never let the open window
    /// exceed 64 points and must emit at least 3 intermediate points before `finish`.
    #[test]
    fn ruler_straight_line_window_limit_64() {
        let opts = SimplifyOptions::default();
        assert_eq!(opts.window_limit, 64);

        let mut rdp = OnlineRdp3D::new(opts);
        let mut kept = Vec::new();
        let mut max_window_len = 0_usize;

        for i in 0..200_usize {
            let pt = make_point(i as f64 * 2.0, 5.0, 1.5, if i == 0 { 0 } else { 4_167 });
            let _ = rdp.push_frozen(pt, 1.0, &mut kept);
            let cur_len = rdp.preview_tail().len();
            max_window_len = max_window_len.max(cur_len);
            assert!(
                cur_len <= 64,
                "open RDP window exceeded 64 points at step {i}: len={cur_len}"
            );
        }

        // Before `finish()`, point 0 plus at least 3 intermediate points must already be committed.
        let intermediate_before_finish = kept.len().saturating_sub(1);
        assert!(
            intermediate_before_finish >= 3,
            "expected >= 3 intermediate ruler flushes before finish, got {intermediate_before_finish} (kept={})",
            kept.len()
        );

        let _ = rdp.finish(1.0, &mut kept);
        assert_eq!(rdp.preview_tail(), []);
        assert!(max_window_len <= 64);
        assert!(rdp.stats().max_discarded_error_pt <= 1e-9);
    }

    /// Spec §5 Test 4: Previously committed `out_kept` prefix is strictly immutable across all
    /// subsequent `push_frozen` and `finish` calls (bit-for-bit identical).
    #[test]
    fn online_immutability_invariant() {
        let mut rdp = OnlineRdp3D::new(SimplifyOptions::default());
        let mut kept = Vec::new();
        let mut snapshot: Vec<StrokePoint> = Vec::new();

        for i in 0..300_usize {
            let t = i as f64 / 240.0;
            let x = 120.0 * t + 18.0 * (TAU * 2.0 * t).sin();
            let y = 40.0 * (TAU * 1.5 * t).cos() + 6.0 * (TAU * 5.0 * t).sin();
            let r = 1.2 + 0.9 * (TAU * 1.2 * t).sin().abs();
            let pt = make_point(x, y, r, if i == 0 { 0 } else { 4_167 });

            let added = rdp.push_frozen(pt, 1.5, &mut kept);
            assert_eq!(kept.len(), snapshot.len() + added);
            assert_eq!(
                &kept[..snapshot.len()],
                snapshot.as_slice(),
                "previously committed kept prefix mutated at step {i}"
            );
            snapshot.extend_from_slice(&kept[snapshot.len()..]);

            // `preview_tail` must not mutate state or kept points.
            let tail_before = rdp.preview_tail().to_vec();
            let tail_after = rdp.preview_tail();
            assert_eq!(tail_before.as_slice(), tail_after);
        }

        let added_end = rdp.finish(1.5, &mut kept);
        assert_eq!(kept.len(), snapshot.len() + added_end);
        assert_eq!(
            &kept[..snapshot.len()],
            snapshot.as_slice(),
            "previously committed kept prefix mutated during finish()"
        );
    }

    /// Spec §5 Test 5: Synthetic 240 Hz handwriting stroke achieves `kept / input <= 0.35`
    /// (>= 65% point reduction) with `max_discarded_error_pt <= 0.20 pt`.
    #[test]
    fn storage_reduction_ratio() {
        let opts = SimplifyOptions::default();
        let mut rdp = OnlineRdp3D::new(opts);
        let mut kept = Vec::new();
        let mut input = Vec::with_capacity(480);

        // 2.0 seconds of smooth 240 Hz cursive handwriting (480 samples) with natural pen-pressure
        // modulation on downstrokes.
        for i in 0..480_usize {
            let t = i as f64 / 240.0;
            let x = 160.0 * t + 9.0 * (TAU * 2.5 * t).sin();
            let y = 14.0 * (TAU * 2.5 * t).cos() + 3.0 * (TAU * 1.25 * t).sin();
            let r = 1.25 + 0.45 * (0.5 + 0.5 * (TAU * 2.5 * t).sin());
            let pt = make_point(x, y, r, if i == 0 { 0 } else { 4_167 });
            input.push(pt);
            let _ = rdp.push_frozen(pt, 1.0, &mut kept);
        }
        let _ = rdp.finish(1.0, &mut kept);

        let stats = rdp.stats();
        let kept_ratio = (stats.kept_points as f64) / (stats.input_points as f64);
        assert_eq!(stats.input_points, 480);
        assert_eq!(stats.kept_points, kept.len());
        assert!(
            kept_ratio <= 0.35,
            "expected kept/input <= 0.35 (>= 65% reduction), got kept={} / input={} ({kept_ratio:.4})",
            stats.kept_points,
            stats.input_points
        );
        assert!(
            stats.reduction_ratio() >= 0.65,
            "expected reduction_ratio >= 0.65, got {:.4}",
            stats.reduction_ratio()
        );
        assert!(
            stats.max_discarded_error_pt <= 0.20 + 1e-9,
            "max_discarded_error_pt exceeded 0.20 pt: {}",
            stats.max_discarded_error_pt
        );

        let independent_max =
            verify_every_discarded_point_within_tolerance(&input, &kept, 0.20, 1.0);
        assert!(independent_max <= 0.20 + 1e-9);
    }

    /// Integration test: `LiveStrokePipeline` feeds ONLY frozen `WidthStage` points to
    /// `OnlineRdp3D` (never unfrozen points awaiting `CleanStage` lookahead or `120 ms` force
    /// reconciliation), and finalizes all remaining points cleanly on `end_stroke()`.
    #[test]
    fn pipeline_feeds_only_frozen_width_points_to_rdp() {
        let mut opts = InkPipelineOptions::default();
        opts.width.waits_for_real_force = true;
        opts.width.real_force_wait_s = 0.120;

        let mut pipeline =
            LiveStrokePipeline::new(opts).expect("valid options must build pipeline");
        let brush = BrushConfigC {
            base_width: 3.0,
            min_width_mul: 0.4,
            max_width_mul: 2.0,
            opacity: 1.0,
            ..BrushConfigC::default()
        };
        assert_eq!(pipeline.begin_stroke(1, 2, brush), Ok(()));

        // Stream 12 samples over ~45 ms with ESTIMATED_FORCE set (still inside the 120 ms barrier).
        for i in 0_u32..12 {
            let t = f64::from(i) / 240.0;
            let sample = RawTouchSample {
                x: (i as f32) * 3.0,
                y: 0.0,
                force: 0.3,
                altitude: 1.2,
                azimuth: 0.0,
                roll_angle: 0.0,
                timestamp_sec: t,
                estimation_update_index: u64::from(i) + 1,
                phase: if i == 0 {
                    TouchPhase::Began as u8
                } else {
                    TouchPhase::Moved as u8
                },
                input_kind: TouchInputKind::Stylus as u8,
                flags: touch_flags::ESTIMATED_FORCE,
                zoom_scale: 1.0,
            };
            let _ = pipeline.push_sample(sample).expect("valid sample");

            // Invariant at every step: RDP NEVER consumes more points than `width_stage.frozen_point_count()`.
            assert_eq!(
                pipeline.rdp_fed_count(),
                pipeline.width_stage().frozen_point_count(),
                "RDP fed count must track frozen_point_count strictly"
            );
            assert_eq!(
                pipeline.rdp_stats().input_points,
                pipeline.width_stage().frozen_point_count(),
                "unfrozen samples must never enter OnlineRdp3D"
            );
        }

        // Because sample 0 still awaits real force and elapsed time (45 ms) < 120 ms,
        // ZERO samples should have been frozen or fed to RDP yet!
        assert_eq!(pipeline.width_stage().frozen_point_count(), 0);
        assert_eq!(pipeline.rdp_stats().input_points, 0);
        assert_eq!(pipeline.rdp_preview_tail(), []);

        // Now continue streaming past the 120 ms barrier (up to ~0.40 s = 96 samples).
        for i in 12_u32..96 {
            let t = f64::from(i) / 240.0;
            let sample = RawTouchSample {
                x: (i as f32) * 3.0,
                y: (f64::from(i) * 0.08).sin() as f32 * 10.0,
                force: 0.4,
                altitude: 1.2,
                azimuth: 0.0,
                roll_angle: 0.0,
                timestamp_sec: t,
                estimation_update_index: 0,
                phase: TouchPhase::Moved as u8,
                input_kind: TouchInputKind::Stylus as u8,
                flags: touch_flags::NONE,
                zoom_scale: 1.0,
            };
            let _ = pipeline.push_sample(sample).expect("valid sample");
            assert_eq!(
                pipeline.rdp_stats().input_points,
                pipeline.width_stage().frozen_point_count(),
                "RDP must ingest strictly frozen width points"
            );
        }

        // Before `end_stroke()`, some points are frozen and fed, while the recent tail remains unfrozen.
        let frozen_mid = pipeline.width_stage().frozen_point_count();
        let total_mid = pipeline.width_stage().total_points();
        assert!(frozen_mid > 0 && frozen_mid < total_mid);
        assert_eq!(pipeline.rdp_stats().input_points, frozen_mid);
        assert_ne!(pipeline.rdp_preview_tail(), []);

        // Finalize stroke: all remaining points freeze, enter RDP, and close the open window.
        let _ = pipeline.end_stroke().expect("end_stroke must succeed");
        let final_total = pipeline.width_stage().total_points();
        let stats = pipeline.rdp_stats();
        assert_eq!(pipeline.width_stage().frozen_point_count(), final_total);
        assert_eq!(pipeline.rdp_fed_count(), final_total);
        assert_eq!(stats.input_points, final_total);
        assert!(stats.kept_points >= 2 && stats.kept_points < final_total);
        assert!(stats.max_discarded_error_pt <= 0.20 + 1e-9);
        assert_eq!(pipeline.rdp_preview_tail(), []);
        assert!(!pipeline.scratch().rdp_window.is_empty());
    }

    /// Edge cases: disabled mode, empty/1-point/2-point strokes, stationary pressure ramp,
    /// cumulative `dt_micros` conservation, and non-finite/non-positive zoom guards.
    #[test]
    fn disabled_mode_and_degenerate_strokes() {
        // 1. Disabled passthrough keeps every point bit-for-bit.
        let disabled_opts = SimplifyOptions {
            enabled: false,
            ..SimplifyOptions::default()
        };
        let mut rdp = OnlineRdp3D::new(disabled_opts);
        let mut kept = Vec::new();
        let pts = [
            make_point(0.0, 0.0, 1.0, 0),
            make_point(5.0, 0.0, 1.0, 4_167),
            make_point(10.0, 0.0, 1.0, 4_167),
        ];
        for p in pts {
            assert_eq!(rdp.push_frozen(p, 1.0, &mut kept), 1);
        }
        assert_eq!(rdp.finish(1.0, &mut kept), 0);
        assert_eq!(kept.as_slice(), pts.as_slice());
        assert_eq!(rdp.stats().reduction_ratio(), 0.0);
        assert_eq!(rdp.stats().max_discarded_error_pt, 0.0);

        // 2. Empty stroke & idempotent finish.
        rdp.reconfigure(SimplifyOptions::default());
        rdp.reset();
        kept.clear();
        assert_eq!(rdp.finish(1.0, &mut kept), 0);
        assert_eq!(rdp.finish(1.0, &mut kept), 0);
        assert_eq!(kept.as_slice(), []);
        assert_eq!(rdp.preview_tail(), []);

        // 3. Single-point stroke: no duplication on finish.
        rdp.reset();
        let p0 = make_point(3.0, 4.0, 2.0, 0);
        assert_eq!(rdp.push_frozen(p0, 1.0, &mut kept), 1);
        assert_eq!(rdp.finish(1.0, &mut kept), 0);
        assert_eq!(kept, vec![p0]);
        assert_eq!(rdp.stats().input_points, 1);
        assert_eq!(rdp.stats().kept_points, 1);

        // 4. Two-point stroke: keeps both endpoints cleanly.
        rdp.reset();
        kept.clear();
        let p1 = make_point(13.0, 4.0, 2.5, 4_167);
        assert_eq!(rdp.push_frozen(p0, 1.0, &mut kept), 1);
        assert_eq!(rdp.push_frozen(p1, 1.0, &mut kept), 0);
        assert_eq!(rdp.finish(1.0, &mut kept), 1);
        assert_eq!(kept, vec![p0, p1]);

        // 5. Stationary zero-length pressure ramp (x=10, y=20 constant, r: 1 -> 5 -> 1).
        rdp.reset();
        kept.clear();
        let mut total_in_dt = 0_u64;
        for i in 0..41_usize {
            let r = if i <= 20 {
                1.0 + 4.0 * (i as f64 / 20.0)
            } else {
                5.0 - 4.0 * ((i - 20) as f64 / 20.0)
            };
            let dt = if i == 0 { 0 } else { 4_167 };
            total_in_dt += u64::from(dt);
            let _ = rdp.push_frozen(make_point(10.0, 20.0, r, dt), 1.0, &mut kept);
        }
        let _ = rdp.finish(1.0, &mut kept);
        let has_stationary_peak = kept
            .iter()
            .any(|p| (f64::from(p.width) * 0.5 - 5.0).abs() < 1e-4);
        assert!(
            has_stationary_peak,
            "stationary zero-length pressure peak must be preserved via time-proportional t"
        );
        let total_kept_dt: u64 = kept.iter().map(|p| u64::from(p.dt_micros)).sum();
        assert_eq!(
            total_kept_dt, total_in_dt,
            "cumulative dt_micros must be conserved for T-037 audio sync"
        );

        // 6. Non-finite / non-positive zoom guards: zero panics, finite stats.
        rdp.reset();
        kept.clear();
        for (i, z) in [0.0, -2.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY]
            .into_iter()
            .enumerate()
        {
            let _ = rdp.push_frozen(make_point(i as f64 * 2.0, 0.0, 1.5, 4_167), z, &mut kept);
        }
        let _ = rdp.finish(f64::NAN, &mut kept);
        assert!(rdp.stats().max_discarded_error_pt.is_finite());
        assert_ne!(kept.as_slice(), []);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(96))]

        /// Property test: for arbitrary random 3D `(x, y, r)` strokes and tolerances,
        /// - No NaN or panic ever occurs,
        /// - First and last points are always preserved,
        /// - Every discarded point stays within `eps_eff + 1e-9` of its final kept segment,
        /// - Straight multi-segment strokes compress by >= 50%.
        #[test]
        fn proptest_rdp_bounded_error_and_compression(
            steps in prop::collection::vec((-12.0_f64..=12.0_f64, -12.0_f64..=12.0_f64, 0.5_f64..=5.0_f64), 3..120),
            tolerance_pt in 0.05_f64..=1.5_f64,
            zoom_scale in 0.25_f64..=6.0_f64,
            lambda in 0.0_f64..=2.0_f64,
            rule_idx in 0_u8..=2_u8,
            window_limit in 4_usize..=96_usize,
        ) {
            let zoom_rule = match rule_idx {
                0 => ZoomRule::Page,
                1 => ZoomRule::Screen,
                _ => ZoomRule::ScreenWhenZoomedIn,
            };
            let opts = SimplifyOptions {
                enabled: true,
                tolerance_pt,
                zoom_rule,
                radius_weight_lambda: lambda,
                window_limit,
            };
            let eps_eff = effective_tolerance(tolerance_pt, zoom_scale, zoom_rule);

            let mut rdp = OnlineRdp3D::new(opts);
            let mut input = Vec::with_capacity(steps.len());
            let mut kept = Vec::new();
            let mut x = 0.0_f64;
            let mut y = 0.0_f64;

            for (i, (dx, dy, r)) in steps.iter().copied().enumerate() {
                x += dx;
                y += dy;
                let dt = if i == 0 { 0 } else { 4_167 };
                let pt = make_point(x, y, r, dt);
                input.push(pt);
                let _ = rdp.push_frozen(pt, zoom_scale, &mut kept);
                prop_assert!(rdp.preview_tail().len() <= window_limit);
            }
            let _ = rdp.finish(zoom_scale, &mut kept);

            let stats = rdp.stats();
            prop_assert_eq!(stats.input_points, input.len());
            prop_assert_eq!(stats.kept_points, kept.len());
            prop_assert!(stats.max_discarded_error_pt.is_finite());
            prop_assert!(
                stats.max_discarded_error_pt <= eps_eff + 1e-9,
                "stats max_discarded_error_pt={} > eps_eff={}",
                stats.max_discarded_error_pt,
                eps_eff
            );

            // First & last endpoints are always preserved (same position & width).
            let first_in = input[0];
            let last_in = input[input.len() - 1];
            let first_kept = kept[0];
            let last_kept = kept[kept.len() - 1];
            prop_assert_eq!(first_kept.x.to_bits(), first_in.x.to_bits());
            prop_assert_eq!(first_kept.y.to_bits(), first_in.y.to_bits());
            prop_assert_eq!(first_kept.width.to_bits(), first_in.width.to_bits());
            prop_assert_eq!(last_kept.x.to_bits(), last_in.x.to_bits());
            prop_assert_eq!(last_kept.y.to_bits(), last_in.y.to_bits());
            prop_assert_eq!(last_kept.width.to_bits(), last_in.width.to_bits());

            // Independently verify every discarded point lies within eps_eff of its kept segment.
            let independent_max =
                verify_every_discarded_point_within_tolerance(&input, &kept, eps_eff, lambda);
            prop_assert!(independent_max <= eps_eff + 1e-9);
        }

        /// Property test: piecewise straight segments always achieve strong compression (>= 50%).
        #[test]
        fn proptest_rdp_straight_segments_compression(
            seg_len in 20_usize..=50_usize,
            angle1 in -3.0_f64..=3.0_f64,
            angle2 in -3.0_f64..=3.0_f64,
            r0 in 0.8_f64..=3.0_f64,
            r1 in 0.8_f64..=3.0_f64,
        ) {
            let mut rdp = OnlineRdp3D::new(SimplifyOptions::default());
            let mut kept = Vec::new();
            let mut x = 0.0_f64;
            let mut y = 0.0_f64;
            let total_pts = seg_len * 2 + 1;

            for i in 0..total_pts {
                let (ang, t_seg) = if i <= seg_len {
                    (angle1, i as f64 / seg_len as f64)
                } else {
                    (angle2, (i - seg_len) as f64 / seg_len as f64)
                };
                if i > 0 {
                    x += 2.0 * ang.cos();
                    y += 2.0 * ang.sin();
                }
                let r = if i <= seg_len {
                    r0 + (r1 - r0) * t_seg
                } else {
                    r1 + (r0 - r1) * t_seg
                };
                let pt = make_point(x, y, r, if i == 0 { 0 } else { 4_167 });
                let _ = rdp.push_frozen(pt, 1.0, &mut kept);
            }
            let _ = rdp.finish(1.0, &mut kept);

            prop_assert!(
                rdp.stats().reduction_ratio() >= 0.60,
                "expected >= 60% reduction on two straight segments, got {:.3} (kept {}/{})",
                rdp.stats().reduction_ratio(),
                kept.len(),
                total_pts
            );
            prop_assert!(rdp.stats().max_discarded_error_pt <= 0.20 + 1e-9);
        }
    }
}
