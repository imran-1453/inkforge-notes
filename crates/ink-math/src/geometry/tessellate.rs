//! Zero-allocation variable-width stroke ribbon tessellator (`T-005`).
//!
//! Converts finalized [`StrokePoint`] sequences into:
//! - Closed CCW outer polygon rings (`build_closed_outline_polygon`) for `T-011` (`i_overlay`
//!   precision eraser) and `T-032` (vector PDF export).
//! - Lightweight 24-byte [`InkRibbonVertex`] or full 56-byte [`InkVertex`] triangle meshes with
//!   strictly counter-clockwise (`cross > 0`) winding, both into `Vec` buffers and zero-copy into
//!   caller-supplied Metal `MTLBuffer` slices (`tessellate_ribbon_into` / `tessellate_full_into`).

use core::f64::consts::{PI, TAU};

use ink_contracts::{
    pack_premul_rgba8, unpack_premul_rgba8, InkRibbonVertex, InkVertex, StrokePoint,
};

use crate::geometry::centerline::{sample_centerline_bounded, CenterlineSample, CenterlineSpan};
use crate::geometry::outline::{
    build_ribbon_outline, extract_closed_ccw_rings, OutlineEdgePair, OutlineWorkspace,
};
use crate::geometry::{OutlineDebugTrace, StrokeMeshCounts};
use crate::options::{CapStyle, CentreLineOptions, OutlineOptions};
use crate::vec2::Vec2;
use crate::InkError;

/// Default pre-allocated centerline span capacity inside [`RibbonTessellator`].
const DEFAULT_SPAN_CAPACITY: usize = 1024;

/// Default pre-allocated centerline sample capacity inside [`RibbonTessellator`].
const DEFAULT_SAMPLE_CAPACITY: usize = 4096;

/// Stroke length threshold below which the stroke is tessellated as a single-point tap dot.
const TAP_DOT_LENGTH_EPS: f64 = 1e-4;

/// Minimum positive radius required to emit non-degenerate geometry.
const MIN_RADIUS_EPS: f64 = 1e-6;

/// Minimum signed parallelogram area (`2 * triangle_area`) required to emit a CCW triangle.
const MIN_TRI_CROSS_AREA: f64 = 1e-9;

/// Minimum segment count for a single-point tap-dot circle fan (Spec §4.C.4).
const TAP_DOT_SEGMENTS_MIN: u32 = 12;

/// Maximum segment count for a single-point tap-dot circle fan (Spec §4.C.4).
const TAP_DOT_SEGMENTS_MAX: u32 = 32;

/// Default opaque black premultiplied RGBA8 color used by [`RibbonTessellator::tessellate_full`].
const DEFAULT_BLACK_RGBA: u32 = pack_premul_rgba8(0, 0, 0, 255);

#[derive(Copy, Clone, Debug)]
struct VertexStyle {
    rgba_packed: u32,
    color_f32: [f32; 4],
    brush_flags: u32,
}

impl VertexStyle {
    #[inline]
    fn new(rgba_packed: u32, brush_flags: u32) -> Self {
        let [r, g, b, a] = unpack_premul_rgba8(rgba_packed);
        Self {
            rgba_packed,
            color_f32: [
                f32::from(r) / 255.0,
                f32::from(g) / 255.0,
                f32::from(b) / 255.0,
                f32::from(a) / 255.0,
            ],
            brush_flags,
        }
    }
}

/// What a 24-byte [`InkRibbonVertex`] leaves out of a 56-byte [`InkVertex`].
///
/// Brushes emit ribbon vertices with one frame each, so both vertex layouts always describe the
/// same mesh.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct RibbonVertexFrame {
    /// Unit normal pointing out of the stroke (along it in the middle of a cap).
    pub normal: [f32; 2],
    /// Local stroke width in page points.
    pub width: f32,
}

impl RibbonVertexFrame {
    /// Combines `vertex` with this frame into the 56-byte layout.
    #[must_use]
    #[inline]
    pub fn widen(self, vertex: InkRibbonVertex) -> InkVertex {
        InkVertex::build(
            vertex.pos,
            self.normal,
            vertex.edge_dist,
            self.width,
            vertex.arc_length,
            VertexStyle::new(vertex.rgba_packed, vertex.flags),
        )
    }
}

trait RibbonVertexOps: Copy {
    fn build(
        pos: [f32; 2],
        normal: [f32; 2],
        edge_aa: f32,
        width: f32,
        arc_length: f32,
        style: VertexStyle,
    ) -> Self;

    fn position(self) -> [f32; 2];
}

impl RibbonVertexOps for InkRibbonVertex {
    #[inline]
    fn build(
        pos: [f32; 2],
        _normal: [f32; 2],
        edge_aa: f32,
        _width: f32,
        arc_length: f32,
        style: VertexStyle,
    ) -> Self {
        Self {
            pos,
            rgba_packed: style.rgba_packed,
            edge_dist: edge_aa,
            arc_length: if arc_length.is_finite() {
                arc_length
            } else {
                0.0
            },
            flags: style.brush_flags,
        }
    }

    #[inline]
    fn position(self) -> [f32; 2] {
        self.pos
    }
}

impl RibbonVertexOps for InkVertex {
    #[inline]
    fn build(
        pos: [f32; 2],
        normal: [f32; 2],
        edge_aa: f32,
        width: f32,
        arc_length: f32,
        style: VertexStyle,
    ) -> Self {
        let safe_width = if width.is_finite() && width >= 0.0 {
            width
        } else {
            0.0
        };
        let denom = safe_width.max(1e-6);
        let safe_arc = if arc_length.is_finite() {
            arc_length
        } else {
            0.0
        };
        let u = safe_arc / denom;
        Self {
            pos,
            normal,
            uv: [if u.is_finite() { u } else { 0.0 }, edge_aa],
            color: style.color_f32,
            width: safe_width,
            arc_length: safe_arc,
            edge_aa,
            brush_flags: style.brush_flags,
        }
    }

    #[inline]
    fn position(self) -> [f32; 2] {
        self.pos
    }
}

#[derive(Copy, Clone)]
struct FramedVertex {
    vertex: InkRibbonVertex,
    frame: RibbonVertexFrame,
}

impl RibbonVertexOps for FramedVertex {
    #[inline]
    fn build(
        pos: [f32; 2],
        normal: [f32; 2],
        edge_aa: f32,
        width: f32,
        arc_length: f32,
        style: VertexStyle,
    ) -> Self {
        Self {
            vertex: InkRibbonVertex::build(pos, normal, edge_aa, width, arc_length, style),
            frame: RibbonVertexFrame { normal, width },
        }
    }

    #[inline]
    fn position(self) -> [f32; 2] {
        self.vertex.pos
    }
}

trait MeshSink<V: RibbonVertexOps> {
    fn push_vertex(&mut self, vertex: V) -> Result<u32, InkError>;
    fn push_triangle(&mut self, i0: u32, i1: u32, i2: u32) -> Result<(), InkError>;
    fn vertex_pos(&self, index: u32) -> Option<[f32; 2]>;
    fn counts(&self) -> StrokeMeshCounts;
}

struct SliceSink<'a, V> {
    verts: &'a mut [V],
    indices: &'a mut [u32],
    v_len: usize,
    i_len: usize,
}

impl<'a, V: RibbonVertexOps> SliceSink<'a, V> {
    fn new(verts: &'a mut [V], indices: &'a mut [u32]) -> Self {
        Self {
            verts,
            indices,
            v_len: 0,
            i_len: 0,
        }
    }
}

impl<V: RibbonVertexOps> MeshSink<V> for SliceSink<'_, V> {
    #[inline]
    fn push_vertex(&mut self, vertex: V) -> Result<u32, InkError> {
        let idx = u32::try_from(self.v_len).map_err(|_| InkError::BufferTooSmall)?;
        let Some(slot) = self.verts.get_mut(self.v_len) else {
            return Err(InkError::BufferTooSmall);
        };
        *slot = vertex;
        self.v_len += 1;
        Ok(idx)
    }

    #[inline]
    fn push_triangle(&mut self, i0: u32, i1: u32, i2: u32) -> Result<(), InkError> {
        let Some(new_len) = self.i_len.checked_add(3) else {
            return Err(InkError::BufferTooSmall);
        };
        if new_len > self.indices.len() {
            return Err(InkError::BufferTooSmall);
        }
        if let Some(s0) = self.indices.get_mut(self.i_len) {
            *s0 = i0;
        }
        if let Some(s1) = self.indices.get_mut(self.i_len + 1) {
            *s1 = i1;
        }
        if let Some(s2) = self.indices.get_mut(self.i_len + 2) {
            *s2 = i2;
        }
        self.i_len = new_len;
        Ok(())
    }

    #[inline]
    fn vertex_pos(&self, index: u32) -> Option<[f32; 2]> {
        let idx = usize::try_from(index).ok()?;
        if idx >= self.v_len {
            return None;
        }
        self.verts.get(idx).map(|v| v.position())
    }

    #[inline]
    fn counts(&self) -> StrokeMeshCounts {
        StrokeMeshCounts {
            vertex_count: self.v_len,
            index_count: self.i_len,
        }
    }
}

/// [`SliceSink`] that also stores the frame of every vertex.
struct FramedSink<'a> {
    mesh: SliceSink<'a, InkRibbonVertex>,
    frames: &'a mut [RibbonVertexFrame],
}

impl MeshSink<FramedVertex> for FramedSink<'_> {
    #[inline]
    fn push_vertex(&mut self, vertex: FramedVertex) -> Result<u32, InkError> {
        let Some(slot) = self.frames.get_mut(self.mesh.v_len) else {
            return Err(InkError::BufferTooSmall);
        };
        *slot = vertex.frame;
        self.mesh.push_vertex(vertex.vertex)
    }

    #[inline]
    fn push_triangle(&mut self, i0: u32, i1: u32, i2: u32) -> Result<(), InkError> {
        self.mesh.push_triangle(i0, i1, i2)
    }

    #[inline]
    fn vertex_pos(&self, index: u32) -> Option<[f32; 2]> {
        self.mesh.vertex_pos(index)
    }

    #[inline]
    fn counts(&self) -> StrokeMeshCounts {
        self.mesh.counts()
    }
}

struct VecSink<'a, V> {
    verts: &'a mut Vec<V>,
    indices: &'a mut Vec<u32>,
}

impl<'a, V: RibbonVertexOps> VecSink<'a, V> {
    fn new(verts: &'a mut Vec<V>, indices: &'a mut Vec<u32>) -> Self {
        verts.clear();
        indices.clear();
        Self { verts, indices }
    }
}

impl<V: RibbonVertexOps> MeshSink<V> for VecSink<'_, V> {
    #[inline]
    fn push_vertex(&mut self, vertex: V) -> Result<u32, InkError> {
        let idx = u32::try_from(self.verts.len()).map_err(|_| InkError::CapacityExceeded)?;
        self.verts.push(vertex);
        Ok(idx)
    }

    #[inline]
    fn push_triangle(&mut self, i0: u32, i1: u32, i2: u32) -> Result<(), InkError> {
        self.indices.push(i0);
        self.indices.push(i1);
        self.indices.push(i2);
        Ok(())
    }

    #[inline]
    fn vertex_pos(&self, index: u32) -> Option<[f32; 2]> {
        let idx = usize::try_from(index).ok()?;
        self.verts.get(idx).map(|v| v.position())
    }

    #[inline]
    fn counts(&self) -> StrokeMeshCounts {
        StrokeMeshCounts {
            vertex_count: self.verts.len(),
            index_count: self.indices.len(),
        }
    }
}

/// Pre-allocated variable-width ribbon tessellator (`T-005`).
///
/// Allocates internal centerline and outline workspaces once in [`RibbonTessellator::new`].
/// Subsequent tessellation calls perform zero internal heap allocations.
#[derive(Debug)]
pub struct RibbonTessellator {
    cl_opts: CentreLineOptions,
    out_opts: OutlineOptions,
    spans: Vec<CenterlineSpan>,
    samples: Vec<CenterlineSample>,
    outline_ws: OutlineWorkspace,
}

impl Default for RibbonTessellator {
    fn default() -> Self {
        Self::new(CentreLineOptions::default(), OutlineOptions::default())
    }
}

impl RibbonTessellator {
    /// Constructs a new tessellator and pre-allocates all hot-path scratch buffers.
    #[must_use]
    pub fn new(cl_opts: CentreLineOptions, out_opts: OutlineOptions) -> Self {
        Self {
            cl_opts,
            out_opts,
            spans: Vec::with_capacity(DEFAULT_SPAN_CAPACITY),
            samples: Vec::with_capacity(DEFAULT_SAMPLE_CAPACITY),
            outline_ws: OutlineWorkspace::new(),
        }
    }

    /// [`Self::new`] with room for `max_samples` centerline samples and `max_corners` sharp turns.
    ///
    /// A path that needs more is cut off at the capacity, so callers have to check it first.
    #[must_use]
    pub fn with_capacities(
        cl_opts: CentreLineOptions,
        out_opts: OutlineOptions,
        max_samples: usize,
        max_corners: usize,
    ) -> Self {
        Self {
            cl_opts,
            out_opts,
            spans: Vec::with_capacity(max_samples),
            samples: Vec::with_capacity(max_samples),
            // Both sides of a corner store its sample.
            outline_ws: OutlineWorkspace::with_capacities(
                max_samples.saturating_add(max_corners),
                max_corners,
            ),
        }
    }

    /// Clears all internal working buffers while preserving allocated capacity.
    pub fn reset(&mut self) {
        self.spans.clear();
        self.samples.clear();
        self.outline_ws.clear();
    }

    /// Updates centerline and outline options and resets scratch state without reallocating.
    pub fn reconfigure(&mut self, cl_opts: CentreLineOptions, out_opts: OutlineOptions) {
        self.cl_opts = cl_opts;
        self.out_opts = out_opts;
        self.reset();
    }

    /// Returns the active centerline curve options.
    #[must_use]
    pub const fn centerline_options(&self) -> &CentreLineOptions {
        &self.cl_opts
    }

    /// Returns the active outline generation options.
    #[must_use]
    pub const fn outline_options(&self) -> &OutlineOptions {
        &self.out_opts
    }

    /// Centerline samples, and therefore points, that one pass can hold.
    #[must_use]
    pub fn sample_capacity(&self) -> usize {
        self.samples.capacity().min(self.spans.capacity())
    }

    /// Builds closed counter-clockwise (CCW) outer polygon rings for `points`.
    ///
    /// Used by `T-011` (`i_overlay` precision vector eraser) and `T-032` (vector PDF export).
    pub fn build_closed_outline_polygon(
        &mut self,
        points: &[StrokePoint],
        out_rings: &mut Vec<Vec<[f64; 2]>>,
        trace: Option<&mut OutlineDebugTrace>,
    ) {
        out_rings.clear();
        self.reset();

        if points.is_empty() {
            if let Some(t) = trace {
                t.clear();
            }
            return;
        }

        let max_spans = self.spans.capacity();
        let max_samples = self.samples.capacity();
        sample_centerline_bounded(
            points,
            &self.cl_opts,
            &mut self.spans,
            &mut self.samples,
            max_spans,
            max_samples,
        );

        if let Some((center, radius)) = self.detect_tap_dot(points) {
            if let Some(t) = trace {
                self.populate_trace(t);
            }
            if radius > MIN_RADIUS_EPS && center.is_finite() && radius.is_finite() {
                let n_seg = tap_dot_segments(radius);
                let mut ring = Vec::with_capacity(usize::try_from(n_seg).unwrap_or(16));
                for k in 0..n_seg {
                    let theta = TAU * (f64::from(k) / f64::from(n_seg));
                    let p = Vec2::new(
                        radius.mul_add(theta.cos(), center.x),
                        radius.mul_add(theta.sin(), center.y),
                    );
                    if p.is_finite() {
                        ring.push(p.to_f64_array());
                    }
                }
                if ring.len() >= 3 {
                    out_rings.push(ring);
                }
            }
            return;
        }

        build_ribbon_outline(&self.samples, &self.out_opts, &mut self.outline_ws);
        if let Some(t) = trace {
            self.populate_trace(t);
        }
        extract_closed_ccw_rings(&self.outline_ws, &self.out_opts, out_rings);
    }

    /// Tessellates `points` into compact 24-byte [`InkRibbonVertex`] and `u32` index vectors.
    ///
    /// Clears `out_vertices` and `out_indices` first while retaining their pre-allocated capacity.
    pub fn tessellate_ribbon(
        &mut self,
        points: &[StrokePoint],
        rgba_packed: u32,
        brush_flags: u32,
        out_vertices: &mut Vec<InkRibbonVertex>,
        out_indices: &mut Vec<u32>,
        trace: Option<&mut OutlineDebugTrace>,
    ) {
        let style = VertexStyle::new(rgba_packed, brush_flags);
        let mut sink = VecSink::new(out_vertices, out_indices);
        let _ = self.tessellate_into_sink(points, style, &mut sink, trace);
    }

    /// Tessellates `points` into full 56-byte [`InkVertex`] and `u32` index vectors using opaque
    /// black color and zero brush flags (Spec §3).
    pub fn tessellate_full(
        &mut self,
        points: &[StrokePoint],
        out_vertices: &mut Vec<InkVertex>,
        out_indices: &mut Vec<u32>,
    ) {
        self.tessellate_full_styled(points, DEFAULT_BLACK_RGBA, 0, out_vertices, out_indices);
    }

    /// Tessellates `points` into full 56-byte [`InkVertex`] and `u32` index vectors with explicit
    /// premultiplied RGBA8 color and brush flags.
    pub fn tessellate_full_styled(
        &mut self,
        points: &[StrokePoint],
        rgba_packed: u32,
        brush_flags: u32,
        out_vertices: &mut Vec<InkVertex>,
        out_indices: &mut Vec<u32>,
    ) {
        let style = VertexStyle::new(rgba_packed, brush_flags);
        let mut sink = VecSink::new(out_vertices, out_indices);
        let _ = self.tessellate_into_sink(points, style, &mut sink, None);
    }

    /// Zero-copy, zero-heap-allocation tessellation directly into caller-provided compact 24-byte
    /// [`InkRibbonVertex`] and `u32` index slices (Metal `.storageModeShared` `MTLBuffer` compatible).
    ///
    /// Returns [`InkError::BufferTooSmall`] without panicking if either slice cannot hold the mesh.
    pub fn tessellate_ribbon_into(
        &mut self,
        points: &[StrokePoint],
        rgba_packed: u32,
        brush_flags: u32,
        out_vertices: &mut [InkRibbonVertex],
        out_indices: &mut [u32],
    ) -> Result<StrokeMeshCounts, InkError> {
        let style = VertexStyle::new(rgba_packed, brush_flags);
        let mut sink = SliceSink::new(out_vertices, out_indices);
        self.tessellate_into_sink(points, style, &mut sink, None)
    }

    /// [`Self::tessellate_ribbon_into`] that also writes the [`RibbonVertexFrame`] of every vertex
    /// to the same index of `out_frames`.
    ///
    /// Returns [`InkError::BufferTooSmall`] without panicking if any slice cannot hold the mesh, or
    /// if the path needs more than [`Self::sample_capacity`] samples.
    pub fn tessellate_framed_into(
        &mut self,
        points: &[StrokePoint],
        rgba_packed: u32,
        brush_flags: u32,
        out_vertices: &mut [InkRibbonVertex],
        out_frames: &mut [RibbonVertexFrame],
        out_indices: &mut [u32],
    ) -> Result<StrokeMeshCounts, InkError> {
        let style = VertexStyle::new(rgba_packed, brush_flags);
        let mut sink = FramedSink {
            mesh: SliceSink::new(out_vertices, out_indices),
            frames: out_frames,
        };
        self.sample(points);
        if self.is_cut_off(points) {
            return Err(InkError::BufferTooSmall);
        }
        self.emit_sampled(points, style, &mut sink, None)
    }

    /// Zero-copy, zero-heap-allocation tessellation directly into caller-provided full 56-byte
    /// [`InkVertex`] and `u32` index slices (Metal `.storageModeShared` `MTLBuffer` compatible).
    ///
    /// Returns [`InkError::BufferTooSmall`] without panicking if either slice cannot hold the mesh.
    pub fn tessellate_full_into(
        &mut self,
        points: &[StrokePoint],
        rgba_packed: u32,
        brush_flags: u32,
        out_vertices: &mut [InkVertex],
        out_indices: &mut [u32],
    ) -> Result<StrokeMeshCounts, InkError> {
        let style = VertexStyle::new(rgba_packed, brush_flags);
        let mut sink = SliceSink::new(out_vertices, out_indices);
        self.tessellate_into_sink(points, style, &mut sink, None)
    }

    fn tessellate_into_sink<V: RibbonVertexOps, S: MeshSink<V>>(
        &mut self,
        points: &[StrokePoint],
        style: VertexStyle,
        sink: &mut S,
        trace: Option<&mut OutlineDebugTrace>,
    ) -> Result<StrokeMeshCounts, InkError> {
        self.sample(points);
        self.emit_sampled(points, style, sink, trace)
    }

    /// Resamples `points` into `self.samples`, as far as they fit.
    fn sample(&mut self, points: &[StrokePoint]) {
        self.reset();
        let max_spans = self.spans.capacity();
        let max_samples = self.samples.capacity();
        sample_centerline_bounded(
            points,
            &self.cl_opts,
            &mut self.spans,
            &mut self.samples,
            max_spans,
            max_samples,
        );
    }

    /// Whether [`Self::sample`] ran out of room before the last point.
    fn is_cut_off(&self, points: &[StrokePoint]) -> bool {
        let (Some(sample), Some(end)) = (self.samples.last(), points.last()) else {
            return false;
        };
        self.samples.len() >= self.samples.capacity()
            && sample.pos.distance_to(Vec2::from_f32(end.x, end.y)) > TAP_DOT_LENGTH_EPS
    }

    /// Meshes the centerline left by [`Self::sample`].
    fn emit_sampled<V: RibbonVertexOps, S: MeshSink<V>>(
        &mut self,
        points: &[StrokePoint],
        style: VertexStyle,
        sink: &mut S,
        trace: Option<&mut OutlineDebugTrace>,
    ) -> Result<StrokeMeshCounts, InkError> {
        if points.is_empty() {
            if let Some(t) = trace {
                t.clear();
            }
            return Ok(sink.counts());
        }

        if let Some((center, radius)) = self.detect_tap_dot(points) {
            if let Some(t) = trace {
                self.populate_trace(t);
            }
            let n_seg = tap_dot_segments(radius);
            emit_full_disc(center, radius, 0.0, n_seg, style, sink)?;
            return Ok(sink.counts());
        }

        build_ribbon_outline(&self.samples, &self.out_opts, &mut self.outline_ws);
        if let Some(t) = trace {
            self.populate_trace(t);
        }

        let sub_count = self.outline_ws.sub_ribbons.len();
        for (sub_idx, sub) in self.outline_ws.sub_ribbons.iter().enumerate() {
            let Some(edges) = self.outline_ws.edges.get(sub.start..sub.end) else {
                continue;
            };
            if edges.is_empty() {
                continue;
            }

            let is_stroke_start = sub_idx == 0;
            let is_stroke_end = sub_idx + 1 == sub_count;
            let start_round =
                sub.start_cap && (!is_stroke_start || self.out_opts.cap_style == CapStyle::Round);
            let end_round =
                sub.end_cap && (!is_stroke_end || self.out_opts.cap_style == CapStyle::Round);

            emit_sub_ribbon(edges, start_round, end_round, &self.out_opts, style, sink)?;
        }

        for disc in &self.outline_ws.turn_discs {
            let n_seg = turn_disc_segments(disc.radius, &self.out_opts);
            emit_full_disc(
                disc.center,
                disc.radius,
                disc.arc_length,
                n_seg,
                style,
                sink,
            )?;
        }

        Ok(sink.counts())
    }

    fn detect_tap_dot(&self, points: &[StrokePoint]) -> Option<(Vec2, f64)> {
        if points.len() == 1 {
            if let Some(sample) = self.samples.first() {
                if sample.pos.is_finite() && sample.radius.is_finite() {
                    return Some((sample.pos, sample.radius.max(0.0)));
                }
            }
            let pt = points.first()?;
            let pos = Vec2::from_f32(pt.x, pt.y);
            let radius = 0.5 * f64::from(pt.width);
            if pos.is_finite() && radius.is_finite() {
                return Some((pos, radius.max(0.0)));
            }
            return None;
        }

        if self.samples.is_empty() {
            for pt in points {
                let pos = Vec2::from_f32(pt.x, pt.y);
                let radius = 0.5 * f64::from(pt.width);
                if pos.is_finite() && radius.is_finite() {
                    return Some((pos, radius.max(0.0)));
                }
            }
            return None;
        }

        if self.samples.len() == 1 {
            let sample = self.samples.first()?;
            if sample.pos.is_finite() && sample.radius.is_finite() {
                return Some((sample.pos, sample.radius.max(0.0)));
            }
            return None;
        }

        let total_arc = self.samples.last().map_or(0.0, |s| s.arc_length);
        if total_arc.is_finite() && total_arc < TAP_DOT_LENGTH_EPS {
            let first = self.samples.first()?;
            let mut max_r = 0.0_f64;
            for s in &self.samples {
                if s.radius.is_finite() && s.radius > max_r {
                    max_r = s.radius;
                }
            }
            if first.pos.is_finite() {
                return Some((first.pos, max_r));
            }
        }

        None
    }

    fn populate_trace(&self, trace: &mut OutlineDebugTrace) {
        trace.clear();
        for s in &self.samples {
            if s.pos.is_finite() && s.radius.is_finite() {
                trace.centerline_samples.push([
                    s.pos.x as f32,
                    s.pos.y as f32,
                    s.radius.max(0.0) as f32,
                ]);
            }
        }
        for e in &self.outline_ws.edges {
            if e.left.is_finite() && e.right.is_finite() {
                trace.left_edge.push(e.left.to_f32_array());
                trace.right_edge.push(e.right.to_f32_array());
            }
        }
        trace
            .split_indices
            .extend_from_slice(&self.outline_ws.split_indices);
        trace.trimmed_count = self.outline_ws.trimmed_count;
        trace.patched_count = self.outline_ws.patched_count;
    }
}

#[inline]
fn tap_dot_segments(radius: f64) -> u32 {
    if !radius.is_finite() || radius <= 0.0 {
        return TAP_DOT_SEGMENTS_MIN;
    }
    let raw = (PI * radius / 1.5).ceil();
    if !raw.is_finite() || raw <= f64::from(TAP_DOT_SEGMENTS_MIN) {
        TAP_DOT_SEGMENTS_MIN
    } else if raw >= f64::from(TAP_DOT_SEGMENTS_MAX) {
        TAP_DOT_SEGMENTS_MAX
    } else {
        raw as u32
    }
}

#[inline]
fn cap_segment_count(radius: f64, sweep_rad: f64, opts: &OutlineOptions) -> u32 {
    let min_seg = opts.cap_segments_min.max(2);
    let max_seg = opts.cap_segments_max.max(min_seg);
    if !radius.is_finite() || !sweep_rad.is_finite() || radius <= 0.0 {
        return min_seg;
    }
    let arc_len = (radius * sweep_rad.abs()).max(0.0);
    let raw = (arc_len / 1.5).ceil();
    if !raw.is_finite() || raw <= f64::from(min_seg) {
        min_seg
    } else if raw >= f64::from(max_seg) {
        max_seg
    } else {
        raw as u32
    }
}

#[inline]
fn turn_disc_segments(radius: f64, opts: &OutlineOptions) -> u32 {
    let min_seg = opts.cap_segments_min.max(8);
    let max_seg = opts.cap_segments_max.max(min_seg);
    if !radius.is_finite() || radius <= 0.0 {
        return min_seg;
    }
    let raw = (PI * radius / 1.5).ceil();
    if !raw.is_finite() || raw <= f64::from(min_seg) {
        min_seg
    } else if raw >= f64::from(max_seg) {
        max_seg
    } else {
        raw as u32
    }
}

#[inline]
fn tri_cross_2x(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f64 {
    let [ax, ay] = a;
    let [bx, by] = b;
    let [cx, cy] = c;
    let ax = f64::from(ax);
    let ay = f64::from(ay);
    let bx = f64::from(bx);
    let by = f64::from(by);
    let cx = f64::from(cx);
    let cy = f64::from(cy);
    (bx - ax).mul_add(cy - ay, -((by - ay) * (cx - ax)))
}

#[inline]
fn is_finite_f32_pair(p: [f32; 2]) -> bool {
    let [x, y] = p;
    x.is_finite() && y.is_finite()
}

#[inline]
fn unit_normal_or_default(v: Vec2) -> [f32; 2] {
    if let Some(u) = v.safe_normalize() {
        let arr = u.to_f32_array();
        if is_finite_f32_pair(arr) {
            return arr;
        }
    }
    [0.0, 1.0]
}

#[inline]
fn emit_ccw_triangle<V: RibbonVertexOps, S: MeshSink<V>>(
    sink: &mut S,
    i0: u32,
    i1: u32,
    i2: u32,
) -> Result<(), InkError> {
    let (Some(p0), Some(p1), Some(p2)) = (
        sink.vertex_pos(i0),
        sink.vertex_pos(i1),
        sink.vertex_pos(i2),
    ) else {
        return Ok(());
    };
    let cross = tri_cross_2x(p0, p1, p2);
    if cross.is_finite() && cross > MIN_TRI_CROSS_AREA {
        sink.push_triangle(i0, i1, i2)?;
    }
    Ok(())
}

fn emit_ccw_quad<V: RibbonVertexOps, S: MeshSink<V>>(
    sink: &mut S,
    l0: u32,
    r0: u32,
    l1: u32,
    r1: u32,
) -> Result<(), InkError> {
    let (Some(pl0), Some(pr0), Some(pl1), Some(pr1)) = (
        sink.vertex_pos(l0),
        sink.vertex_pos(r0),
        sink.vertex_pos(l1),
        sink.vertex_pos(r1),
    ) else {
        return Ok(());
    };

    // Diagonal A: (r0, r1, l1) + (r0, l1, l0)
    let a1 = tri_cross_2x(pr0, pr1, pl1);
    let a2 = tri_cross_2x(pr0, pl1, pl0);
    if a1.is_finite() && a2.is_finite() && a1 > MIN_TRI_CROSS_AREA && a2 > MIN_TRI_CROSS_AREA {
        sink.push_triangle(r0, r1, l1)?;
        sink.push_triangle(r0, l1, l0)?;
        return Ok(());
    }

    // Diagonal B: (l0, r0, r1) + (l0, r1, l1) — handles concave quads cleanly.
    let b1 = tri_cross_2x(pl0, pr0, pr1);
    let b2 = tri_cross_2x(pl0, pr1, pl1);
    if b1.is_finite() && b2.is_finite() && b1 > MIN_TRI_CROSS_AREA && b2 > MIN_TRI_CROSS_AREA {
        sink.push_triangle(l0, r0, r1)?;
        sink.push_triangle(l0, r1, l1)?;
        return Ok(());
    }

    // Degenerate or collapsed edge: emit only strictly positive-area CCW triangles.
    let primary_first = if a1.is_finite() && a1 > MIN_TRI_CROSS_AREA {
        a1
    } else {
        0.0
    };
    let primary_second = if a2.is_finite() && a2 > MIN_TRI_CROSS_AREA {
        a2
    } else {
        0.0
    };
    let alt_first = if b1.is_finite() && b1 > MIN_TRI_CROSS_AREA {
        b1
    } else {
        0.0
    };
    let alt_second = if b2.is_finite() && b2 > MIN_TRI_CROSS_AREA {
        b2
    } else {
        0.0
    };

    if (primary_first + primary_second) >= (alt_first + alt_second) {
        if primary_first > 0.0 {
            sink.push_triangle(r0, r1, l1)?;
        }
        if primary_second > 0.0 {
            sink.push_triangle(r0, l1, l0)?;
        }
    } else {
        if alt_first > 0.0 {
            sink.push_triangle(l0, r0, r1)?;
        }
        if alt_second > 0.0 {
            sink.push_triangle(l0, r1, l1)?;
        }
    }

    Ok(())
}

/// Emits one ribbon segment whose start and/or end edge is split at a cap's hub vertex, so cap and
/// ribbon share every vertex of that edge.
fn emit_ccw_quad_with_hubs<V: RibbonVertexOps, S: MeshSink<V>>(
    sink: &mut S,
    [l0, r0, l1, r1]: [u32; 4],
    start_hub: Option<u32>,
    end_hub: Option<u32>,
) -> Result<(), InkError> {
    let fan = match (start_hub, end_hub) {
        (None, None) => return emit_ccw_quad(sink, l0, r0, l1, r1),
        (Some(m0), None) => [
            Some([m0, r0, r1]),
            Some([m0, r1, l1]),
            Some([m0, l1, l0]),
            None,
        ],
        (None, Some(m1)) => [
            Some([m1, l1, l0]),
            Some([m1, l0, r0]),
            Some([m1, r0, r1]),
            None,
        ],
        (Some(m0), Some(m1)) => [
            Some([m0, r0, r1]),
            Some([m0, r1, m1]),
            Some([m0, m1, l1]),
            Some([m0, l1, l0]),
        ],
    };
    let is_ccw =
        |[a, b, c]: [u32; 3]| match (sink.vertex_pos(a), sink.vertex_pos(b), sink.vertex_pos(c)) {
            (Some(pa), Some(pb), Some(pc)) => tri_cross_2x(pa, pb, pc) > MIN_TRI_CROSS_AREA,
            _ => false,
        };
    if !fan.iter().flatten().all(|&tri| is_ccw(tri)) {
        // Folded segment: a fan would overlap itself.
        return emit_ccw_quad(sink, l0, r0, l1, r1);
    }
    for [a, b, c] in fan.into_iter().flatten() {
        sink.push_triangle(a, b, c)?;
    }
    Ok(())
}

fn emit_full_disc<V: RibbonVertexOps, S: MeshSink<V>>(
    center: Vec2,
    radius: f64,
    arc_length: f64,
    n_seg: u32,
    style: VertexStyle,
    sink: &mut S,
) -> Result<(), InkError> {
    if !center.is_finite() || !radius.is_finite() || radius <= MIN_RADIUS_EPS {
        return Ok(());
    }
    let c_pos = center.to_f32_array();
    if !is_finite_f32_pair(c_pos) {
        return Ok(());
    }

    let segs = n_seg.max(3);
    let width_f32 = (2.0 * radius) as f32;
    let arc_f32 = if arc_length.is_finite() {
        arc_length as f32
    } else {
        0.0
    };

    let center_idx =
        sink.push_vertex(V::build(c_pos, [1.0, 0.0], 0.0, width_f32, arc_f32, style))?;

    let first_pos = Vec2::new(center.x + radius, center.y).to_f32_array();
    if !is_finite_f32_pair(first_pos) {
        return Ok(());
    }
    let first_rim = sink.push_vertex(V::build(
        first_pos,
        [1.0, 0.0],
        1.0,
        width_f32,
        arc_f32,
        style,
    ))?;
    let mut prev_rim = first_rim;

    for k in 1..segs {
        let theta = TAU * (f64::from(k) / f64::from(segs));
        let (sin_t, cos_t) = theta.sin_cos();
        let p = Vec2::new(
            radius.mul_add(cos_t, center.x),
            radius.mul_add(sin_t, center.y),
        )
        .to_f32_array();
        if !is_finite_f32_pair(p) {
            continue;
        }
        let curr_rim = sink.push_vertex(V::build(
            p,
            [cos_t as f32, sin_t as f32],
            1.0,
            width_f32,
            arc_f32,
            style,
        ))?;
        emit_ccw_triangle(sink, center_idx, prev_rim, curr_rim)?;
        prev_rim = curr_rim;
    }

    emit_ccw_triangle(sink, center_idx, prev_rim, first_rim)?;
    Ok(())
}

fn resolve_round_cap_arc(edge: &OutlineEdgePair, is_start: bool) -> (f64, f64, bool) {
    let (start_pt, end_pt) = if is_start {
        (edge.left, edge.right)
    } else {
        (edge.right, edge.left)
    };
    let v0 = start_pt - edge.center;
    let v1 = end_pt - edge.center;
    if v0.is_finite()
        && v1.is_finite()
        && v0.length() > MIN_RADIUS_EPS
        && v1.length() > MIN_RADIUS_EPS
    {
        let ang0 = v0.y.atan2(v0.x);
        let ang1 = v1.y.atan2(v1.x);
        let mut sweep = ang1 - ang0;
        while sweep <= 0.0 {
            sweep += TAU;
        }
        while sweep > TAU {
            sweep -= TAU;
        }
        if sweep > 1e-3 && sweep < (TAU - 1e-3) {
            return (ang0, sweep, true);
        }
    }

    let fallback_n = if is_start {
        edge.normal
    } else {
        edge.normal.scale(-1.0)
    };
    let base = fallback_n.safe_normalize().map_or(0.0, |u| u.y.atan2(u.x));
    (base, PI, false)
}

/// Fills the area between the ribbon's end edge and the cap arc.
///
/// The fan starts from the middle of the end edge, not from `edge.center`: where the width changes,
/// that edge lies in front of or behind the centre, and a fan from the centre would leave the
/// triangle between them empty or cover it twice. Returns the index of that middle vertex, which
/// the adjoining ribbon segment has to use as well.
fn emit_round_cap<V: RibbonVertexOps, S: MeshSink<V>>(
    edge: &OutlineEdgePair,
    is_start: bool,
    opts: &OutlineOptions,
    style: VertexStyle,
    sink: &mut S,
) -> Result<Option<u32>, InkError> {
    if !edge.center.is_finite() || !edge.radius.is_finite() || edge.radius <= MIN_RADIUS_EPS {
        return Ok(None);
    }

    let r = edge.radius;
    let width_f32 = (2.0 * r) as f32;
    let arc_f32 = if edge.arc_length.is_finite() {
        edge.arc_length as f32
    } else {
        0.0
    };
    let (start_pt, end_pt) = if is_start {
        (edge.left, edge.right)
    } else {
        (edge.right, edge.left)
    };
    let (a0, sweep, use_exact_endpoints) = resolve_round_cap_arc(edge, is_start);
    let hub = if use_exact_endpoints {
        (start_pt + end_pt).scale(0.5)
    } else {
        edge.center
    };
    let hub_pos = hub.to_f32_array();
    if !is_finite_f32_pair(hub_pos) {
        return Ok(None);
    }

    let n_seg = cap_segment_count(r, sweep, opts);
    let center_normal = unit_normal_or_default(edge.tangent);
    let hub_idx = sink.push_vertex(V::build(
        hub_pos,
        center_normal,
        0.0,
        width_f32,
        arc_f32,
        style,
    ))?;

    let (p0, n0) = if use_exact_endpoints {
        (
            start_pt.to_f32_array(),
            unit_normal_or_default(start_pt - edge.center),
        )
    } else {
        let (sin_a, cos_a) = a0.sin_cos();
        (
            Vec2::new(
                r.mul_add(cos_a, edge.center.x),
                r.mul_add(sin_a, edge.center.y),
            )
            .to_f32_array(),
            [cos_a as f32, sin_a as f32],
        )
    };

    if !is_finite_f32_pair(p0) {
        return Ok(None);
    }
    let mut prev_idx = sink.push_vertex(V::build(p0, n0, 1.0, width_f32, arc_f32, style))?;

    for k in 1..=n_seg {
        let (pk, nk) = if k == n_seg && use_exact_endpoints {
            (
                end_pt.to_f32_array(),
                unit_normal_or_default(end_pt - edge.center),
            )
        } else {
            let t = f64::from(k) / f64::from(n_seg);
            let ang = sweep.mul_add(t, a0);
            let (sin_a, cos_a) = ang.sin_cos();
            (
                Vec2::new(
                    r.mul_add(cos_a, edge.center.x),
                    r.mul_add(sin_a, edge.center.y),
                )
                .to_f32_array(),
                [cos_a as f32, sin_a as f32],
            )
        };

        if !is_finite_f32_pair(pk) {
            continue;
        }
        let curr_idx = sink.push_vertex(V::build(pk, nk, 1.0, width_f32, arc_f32, style))?;
        emit_ccw_triangle(sink, hub_idx, prev_idx, curr_idx)?;
        prev_idx = curr_idx;
    }

    Ok(use_exact_endpoints.then_some(hub_idx))
}

fn emit_sub_ribbon<V: RibbonVertexOps, S: MeshSink<V>>(
    edges: &[OutlineEdgePair],
    start_round: bool,
    end_round: bool,
    opts: &OutlineOptions,
    style: VertexStyle,
    sink: &mut S,
) -> Result<(), InkError> {
    if edges.len() == 1 {
        if let Some(only) = edges.first() {
            if start_round || end_round {
                let n_seg = turn_disc_segments(only.radius, opts);
                emit_full_disc(
                    only.center,
                    only.radius,
                    only.arc_length,
                    n_seg,
                    style,
                    sink,
                )?;
            }
        }
        return Ok(());
    }

    let mut start_hub = match edges.first() {
        Some(first) if start_round => emit_round_cap(first, true, opts, style, sink)?,
        _ => None,
    };
    let mut end_hub = match edges.last() {
        Some(last) if end_round => emit_round_cap(last, false, opts, style, sink)?,
        _ => None,
    };

    let last_idx = edges.len().saturating_sub(1);
    let mut prev_pair: Option<(u32, u32)> = None;
    for (idx, edge) in edges.iter().enumerate() {
        if !edge.left.is_finite() || !edge.right.is_finite() {
            prev_pair = None;
            continue;
        }
        let l_pos = edge.left.to_f32_array();
        let r_pos = edge.right.to_f32_array();
        if !is_finite_f32_pair(l_pos) || !is_finite_f32_pair(r_pos) {
            prev_pair = None;
            continue;
        }

        let width_f32 = if edge.radius.is_finite() {
            (2.0 * edge.radius.max(0.0)) as f32
        } else {
            0.0
        };
        let arc_f32 = if edge.arc_length.is_finite() {
            edge.arc_length as f32
        } else {
            0.0
        };
        let left_normal = unit_normal_or_default(edge.normal);
        let right_normal = unit_normal_or_default(edge.normal.scale(-1.0));

        let l_idx = sink.push_vertex(V::build(
            l_pos,
            left_normal,
            -1.0,
            width_f32,
            arc_f32,
            style,
        ))?;
        let r_idx = sink.push_vertex(V::build(
            r_pos,
            right_normal,
            1.0,
            width_f32,
            arc_f32,
            style,
        ))?;

        if let Some((prev_l, prev_r)) = prev_pair {
            emit_ccw_quad_with_hubs(
                sink,
                [prev_l, prev_r, l_idx, r_idx],
                start_hub.take_if(|_| idx == 1),
                end_hub.take_if(|_| idx == last_idx),
            )?;
        }
        prev_pair = Some((l_idx, r_idx));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: f32, y: f32, width: f32) -> StrokePoint {
        StrokePoint {
            x,
            y,
            width,
            force: 0.5,
            tilt_packed: 0,
            dt_micros: 4_167,
        }
    }

    #[test]
    fn nan_and_negative_width_inputs_produce_no_nan_and_no_panic() {
        let mut tess = RibbonTessellator::default();
        let mut verts = vec![InkVertex::default(); 512];
        let mut indices = vec![0_u32; 1536];
        let rgba = pack_premul_rgba8(10, 20, 30, 255);

        let bad_cases: [&[StrokePoint]; 4] = [
            &[pt(f32::NAN, 0.0, 4.0)],
            &[pt(0.0, 0.0, -5.0)],
            &[pt(0.0, 0.0, 0.0), pt(10.0, 0.0, 0.0)],
            &[pt(0.0, 0.0, 4.0), pt(f32::INFINITY, 1.0, f32::NAN)],
        ];

        for points in bad_cases {
            let counts = tess
                .tessellate_full_into(points, rgba, 0, &mut verts, &mut indices)
                .expect("degenerate input must never fail with BufferTooSmall on large buffer");
            for v in &verts[..counts.vertex_count] {
                assert!(v.pos[0].is_finite() && v.pos[1].is_finite());
                assert!(v.normal[0].is_finite() && v.normal[1].is_finite());
                assert!(v.uv[0].is_finite() && v.uv[1].is_finite());
                assert!(v.width.is_finite() && v.width >= 0.0);
                assert!(v.arc_length.is_finite());
            }
            for &[i0, i1, i2] in indices[..counts.index_count].as_chunks::<3>().0 {
                let c = tri_cross_2x(
                    verts[i0 as usize].pos,
                    verts[i1 as usize].pos,
                    verts[i2 as usize].pos,
                );
                assert!(c > 0.0, "emitted triangle must be strictly CCW");
            }
        }
    }

    #[test]
    fn flat_vs_round_caps_and_color_unpacking() {
        let line = [pt(0.0, 0.0, 6.0), pt(40.0, 0.0, 6.0)];
        let rgba = pack_premul_rgba8(255, 128, 0, 255);
        let flags = 0b1010;

        let mut tess_round = RibbonTessellator::new(
            CentreLineOptions::default(),
            OutlineOptions {
                cap_style: CapStyle::Round,
                ..OutlineOptions::default()
            },
        );
        let mut tess_flat = RibbonTessellator::new(
            CentreLineOptions::default(),
            OutlineOptions {
                cap_style: CapStyle::Flat,
                ..OutlineOptions::default()
            },
        );

        let mut rv = Vec::new();
        let mut ri = Vec::new();
        let mut fv = Vec::new();
        let mut fi = Vec::new();

        tess_round.tessellate_full_styled(&line, rgba, flags, &mut rv, &mut ri);
        tess_flat.tessellate_full_styled(&line, rgba, flags, &mut fv, &mut fi);

        assert!(
            rv.len() > fv.len(),
            "round caps must emit more vertices than flat caps"
        );
        assert!(
            ri.len() > fi.len(),
            "round caps must emit more triangles than flat caps"
        );
        assert!(fi.len() >= 6, "flat line must still emit ribbon quads");

        let first = fv[0];
        assert!((first.color[0] - 1.0).abs() < 1e-6);
        assert!((first.color[1] - (128.0 / 255.0)).abs() < 1e-6);
        assert!(first.color[2].abs() < 1e-6);
        assert!((first.color[3] - 1.0).abs() < 1e-6);
        assert_eq!(first.brush_flags, flags);
    }

    #[test]
    fn reconfigure_and_reset_preserve_internal_capacities() {
        let mut tess = RibbonTessellator::default();
        let spans_cap = tess.spans.capacity();
        let samples_cap = tess.samples.capacity();
        let edges_cap = tess.outline_ws.edges.capacity();

        let stroke = [pt(0.0, 0.0, 4.0), pt(25.0, 10.0, 5.0), pt(50.0, 0.0, 4.0)];
        let mut out_v = vec![InkRibbonVertex::default(); 2048];
        let mut out_i = vec![0_u32; 6144];
        let counts = tess
            .tessellate_ribbon_into(&stroke, DEFAULT_BLACK_RGBA, 0, &mut out_v, &mut out_i)
            .expect("stroke must fit in pre-sized slices");
        assert!(counts.vertex_count > 0 && counts.index_count > 0);

        tess.reconfigure(CentreLineOptions::default(), OutlineOptions::default());
        assert_eq!(tess.spans.capacity(), spans_cap);
        assert_eq!(tess.samples.capacity(), samples_cap);
        assert_eq!(tess.outline_ws.edges.capacity(), edges_cap);
        assert_eq!(tess.spans.len(), 0);
        assert_eq!(tess.samples.len(), 0);
    }
}
