//! Zero-ML pure geometric scribble-to-erase detector (`ScribbleToErase`, `T-010`).
//!
//! Matches `docs/specs/02_brushes_geometry_and_sandbox.md` (`T-010`) and
//! `.agents/rules/architecture.md` (0 B embedded ML weights, `< 200 µs` pure geometry,
//! zero `[]` indexing, zero `.unwrap()`/`.expect()`, zero `panic!`).

use ink_contracts::StrokePoint;

use crate::descriptor::{BrushCapabilities, BrushDescriptor, BrushKind};
use crate::scatter::{det_cos_f64, det_hypot_f64};

/// Default minimum number of significant back-and-forth direction reversals.
pub const DEFAULT_MIN_TURNS: u32 = 5;

/// Default minimum amplitude in page points required for a direction reversal to count.
pub const DEFAULT_MIN_TURN_REACH_PT: f64 = 8.0;

/// Default minimum fraction of oscillation passes that must intersect existing ink (`75%`).
pub const DEFAULT_MIN_INK_PASS_RATIO: f64 = 0.75;

/// Default minimum angle in degrees between consecutive pass vectors (`125°`).
pub const DEFAULT_MIN_REVERSAL_ANGLE_DEG: f64 = 125.0;

/// Default maximum net start-to-end progression divided by total arc length (`0.42`).
pub const DEFAULT_MAX_PROGRESSION_RATIO: f64 = 0.42;

/// Default maximum candidate stroke duration in seconds (`3.5 s`).
pub const DEFAULT_MAX_STROKE_DURATION_S: f64 = 3.5;

/// Default minimum bounding-envelope overlap ratio with target ink (`0.35`).
pub const DEFAULT_MIN_BBOX_OVERLAP_RATIO: f64 = 0.35;

/// Minimum finite sample count required before geometric analysis runs (`Spec 02` §4.1).
const MIN_FINITE_POINTS: usize = 10;

/// Minimum total candidate arc length in page points (`Spec 02` §4.1).
const MIN_ARC_LENGTH_PT: f64 = 45.0;

/// Minimum per-stroke pass hit count required to qualify as an erased target (`Spec 02` §4.4).
const MIN_PASSES_PER_TARGET: u32 = 2;

/// Narrowing inset ratio applied to each side of the candidate bounding envelope (`5%` per side).
const ENVELOPE_INSET_RATIO: f64 = 0.05;

/// Minimum fallback half-width in page points when stroke widths are missing or non-finite.
const DEFAULT_QUERY_RADIUS_PT: f32 = 2.0;

/// Minimum query radius in page points passed to [`InkHitQuery::query_segment_hits`].
const MIN_QUERY_RADIUS_PT: f32 = 2.0;

/// Maximum query radius in page points passed to [`InkHitQuery::query_segment_hits`].
const MAX_QUERY_RADIUS_PT: f32 = 6.0;

/// Minimum thickness in page points used to give 1D horizontal/vertical AABBs positive area.
const MIN_BBOX_THICKNESS_PT: f64 = 1.0;

/// Minimum aspect ratio `H_obb / W_obb` required before the minor PCA axis `e_2` may qualify as
/// the oscillation axis, preventing progressive horizontal cursive (`mmm`/`www`/`minimum`) from
/// matching on vertical strokes.
const MIN_MINOR_AXIS_ASPECT_RATIO: f64 = 0.80;

/// Minimum mean pass span divided by total oscillation-axis extent (rejects local loop trains such
/// as `"eee"` and `"888"`).
const MIN_MEAN_PASS_SPAN_RATIO: f64 = 0.42;

/// Minimum mean interval overlap between consecutive passes along the oscillation axis.
const MIN_CONSECUTIVE_PASS_OVERLAP: f64 = 0.40;

/// Maximum drift between first and last pass midpoints divided by oscillation-axis extent.
const MAX_PASS_MIDPOINT_DRIFT_RATIO: f64 = 0.55;

/// Fixed stack capacity for finite candidate points (avoids heap allocations for normal scribbles).
const STACK_POINT_CAP: usize = 256;

/// Fixed stack capacity for extracted pass endpoint pairs.
const STACK_PASS_CAP: usize = 64;

/// Fixed stack capacity for per-target stroke hit accumulators.
const STACK_TARGET_CAP: usize = 32;

/// Configuration thresholds controlling 0-ms pure geometric [`ScribbleDetector`] classification.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ScribbleConfig {
    /// Minimum number of back-and-forth direction reversals (default: `5`).
    pub min_turns: u32,
    /// Minimum projection reach in page points to count a turn and ignore jitter (default: `8.0`).
    pub min_turn_reach_pt: f64,
    /// Minimum ratio of passes intersecting erasable ink in `[0.0, 1.0]` (default: `0.75`).
    pub min_ink_pass_ratio: f64,
    /// Minimum consecutive pass-vector reversal angle in degrees (default: `125.0`).
    pub min_reversal_angle_deg: f64,
    /// Maximum net displacement / arc-length ratio to exclude cursive progression (default: `0.42`).
    pub max_progression_ratio: f64,
    /// Maximum stroke duration in seconds; longer drawings are excluded (default: `3.5`).
    pub max_stroke_duration_s: f64,
    /// Minimum narrowed bounding-envelope overlap ratio with target ink (default: `0.35`).
    pub min_bbox_overlap_ratio: f64,
}

impl Default for ScribbleConfig {
    fn default() -> Self {
        Self {
            min_turns: DEFAULT_MIN_TURNS,
            min_turn_reach_pt: DEFAULT_MIN_TURN_REACH_PT,
            min_ink_pass_ratio: DEFAULT_MIN_INK_PASS_RATIO,
            min_reversal_angle_deg: DEFAULT_MIN_REVERSAL_ANGLE_DEG,
            max_progression_ratio: DEFAULT_MAX_PROGRESSION_RATIO,
            max_stroke_duration_s: DEFAULT_MAX_STROKE_DURATION_S,
            min_bbox_overlap_ratio: DEFAULT_MIN_BBOX_OVERLAP_RATIO,
        }
    }
}

impl ScribbleConfig {
    /// Returns a sanitized copy of this configuration, replacing any non-finite or invalid
    /// thresholds with safe canonical defaults and clamping ratios/angles to valid domains.
    #[must_use]
    pub fn sanitized(self) -> Self {
        let min_turns = self.min_turns.max(1);
        let min_turn_reach_pt =
            if self.min_turn_reach_pt.is_finite() && self.min_turn_reach_pt > 0.0 {
                self.min_turn_reach_pt
            } else {
                DEFAULT_MIN_TURN_REACH_PT
            };
        let min_ink_pass_ratio = if self.min_ink_pass_ratio.is_finite() {
            self.min_ink_pass_ratio.clamp(0.0, 1.0)
        } else {
            DEFAULT_MIN_INK_PASS_RATIO
        };
        let min_reversal_angle_deg = if self.min_reversal_angle_deg.is_finite() {
            self.min_reversal_angle_deg.clamp(0.0, 180.0)
        } else {
            DEFAULT_MIN_REVERSAL_ANGLE_DEG
        };
        let max_progression_ratio = if self.max_progression_ratio.is_finite() {
            self.max_progression_ratio.clamp(0.0, 1.0)
        } else {
            DEFAULT_MAX_PROGRESSION_RATIO
        };
        let max_stroke_duration_s =
            if self.max_stroke_duration_s.is_finite() && self.max_stroke_duration_s > 0.0 {
                self.max_stroke_duration_s
            } else {
                DEFAULT_MAX_STROKE_DURATION_S
            };
        let min_bbox_overlap_ratio = if self.min_bbox_overlap_ratio.is_finite() {
            self.min_bbox_overlap_ratio.clamp(0.0, 1.0)
        } else {
            DEFAULT_MIN_BBOX_OVERLAP_RATIO
        };
        Self {
            min_turns,
            min_turn_reach_pt,
            min_ink_pass_ratio,
            min_reversal_angle_deg,
            max_progression_ratio,
            max_stroke_duration_s,
            min_bbox_overlap_ratio,
        }
    }
}

/// Diagnostic and geometric metrics emitted for every [`ScribbleDetector::evaluate`] call.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScribbleMetrics {
    /// Count of significant back-and-forth direction reversals along the oscillation axis.
    pub turns: u32,
    /// Total oscillation passes extracted from the candidate stroke.
    pub total_passes: u32,
    /// Number of oscillation passes intersecting at least one erasable target ink stroke.
    pub passes_hitting_ink: u32,
    /// Fraction of passes hitting ink (`passes_hitting_ink / total_passes`), clamped to `[0, 1]`.
    pub ink_hit_ratio: f64,
    /// Dominant PCA eigenvalue ratio `lambda_1 / (lambda_1 + lambda_2)`, clamped to `[0, 1]`.
    pub along_one_line_ratio: f64,
    /// Net start-to-end distance divided by total arc length, clamped to `[0, 1]`.
    pub progression_ratio: f64,
    /// Consecutive pass reversals whose vector turn angle is `>= min_reversal_angle_deg`.
    pub sharp_reversals: u32,
    /// Overlap ratio between the candidate narrowed bounding envelope and target ink bounds.
    pub bounding_envelope_overlap_ratio: f64,
}

/// Result of evaluating a candidate stroke with [`ScribbleDetector`] or [`evaluate_scribble`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScribbleDecision {
    /// Whether the candidate stroke is classified as a scribble-to-erase gesture.
    pub is_scribble: bool,
    /// Finite geometric and ink-intersection metrics computed for the candidate stroke.
    pub metrics: ScribbleMetrics,
    /// Deterministically sorted, deduplicated erasable target stroke IDs to delete atomically.
    pub target_stroke_ids: Vec<u64>,
}

/// Spatial query abstraction over existing erasable page ink (`T-011` R*-Tree or test scene).
pub trait InkHitQuery {
    /// Appends all erasable target stroke IDs intersecting segment `(p0 -> p1)` expanded by
    /// `radius_pt` into `out_ids`.
    fn query_segment_hits(
        &self,
        p0: [f32; 2],
        p1: [f32; 2],
        radius_pt: f32,
        out_ids: &mut Vec<u64>,
    );

    /// Returns the axis-aligned bounding box `(min_xy, max_xy)` in page points for `stroke_id`,
    /// if known.
    ///
    /// When `Some`, [`ScribbleDetector`] validates `bounding_envelope_overlap_ratio` against the
    /// exact target stroke bounds; when `None`, envelope overlap is estimated from the bounds of
    /// ink-hitting passes.
    fn stroke_bounding_box(&self, _stroke_id: u64) -> Option<([f32; 2], [f32; 2])> {
        None
    }
}

/// Stateless 0-ms pure geometric scribble-to-erase classifier (`T-010`).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ScribbleDetector {
    config: ScribbleConfig,
}

impl Default for ScribbleDetector {
    fn default() -> Self {
        Self::with_defaults()
    }
}

impl ScribbleDetector {
    /// Creates a new [`ScribbleDetector`] with the given [`ScribbleConfig`].
    #[must_use]
    pub const fn new(config: ScribbleConfig) -> Self {
        Self { config }
    }

    /// Creates a new [`ScribbleDetector`] using [`ScribbleConfig::default`].
    #[must_use]
    pub fn with_defaults() -> Self {
        Self {
            config: ScribbleConfig::default(),
        }
    }

    /// Returns the detector's configured [`ScribbleConfig`].
    #[must_use]
    pub const fn config(&self) -> ScribbleConfig {
        self.config
    }

    /// Returns `true` only when `desc` is a writing pen (`Fountain`, `Flow`, `Ballpoint`,
    /// `ItalicCalligraphy`, or `GraphitePencil`) with [`BrushCapabilities::SCRIBBLE_ELIGIBLE`].
    ///
    /// `Highlighter`, `MaskingTape`, and `LaserPointer` always return `false`.
    #[must_use]
    pub fn is_brush_eligible(desc: &BrushDescriptor) -> bool {
        desc.capabilities
            .contains(BrushCapabilities::SCRIBBLE_ELIGIBLE)
            && matches!(
                desc.kind,
                BrushKind::Fountain
                    | BrushKind::Flow
                    | BrushKind::Ballpoint
                    | BrushKind::ItalicCalligraphy
                    | BrushKind::GraphitePencil
            )
    }

    /// Evaluates whether `candidate` is a scribble-to-erase gesture over existing ink queried via
    /// `query`.
    #[must_use]
    pub fn evaluate(
        &self,
        candidate: &[StrokePoint],
        brush_is_eligible: bool,
        query: &dyn InkHitQuery,
    ) -> ScribbleDecision {
        if !brush_is_eligible || candidate.len() < MIN_FINITE_POINTS {
            return ScribbleDecision::default();
        }
        let cfg = self.config.sanitized();
        evaluate_inner(candidate, query, cfg)
    }

    /// Convenience wrapper around [`Self::evaluate`] deriving brush eligibility from `desc` via
    /// [`Self::is_brush_eligible`].
    #[must_use]
    pub fn evaluate_for_brush(
        &self,
        candidate: &[StrokePoint],
        desc: &BrushDescriptor,
        query: &dyn InkHitQuery,
    ) -> ScribbleDecision {
        self.evaluate(candidate, Self::is_brush_eligible(desc), query)
    }
}

/// Evaluates whether `candidate` is a scribble-to-erase gesture using `cfg` (`Spec 02` §3).
#[must_use]
pub fn evaluate_scribble(
    candidate: &[StrokePoint],
    brush_is_eligible: bool,
    query: &dyn InkHitQuery,
    cfg: ScribbleConfig,
) -> ScribbleDecision {
    ScribbleDetector::new(cfg).evaluate(candidate, brush_is_eligible, query)
}

#[derive(Copy, Clone, Debug)]
struct Aabb2 {
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
}

impl Aabb2 {
    fn empty() -> Self {
        Self {
            min_x: f64::INFINITY,
            min_y: f64::INFINITY,
            max_x: f64::NEG_INFINITY,
            max_y: f64::NEG_INFINITY,
        }
    }

    fn include_point(&mut self, x: f64, y: f64) {
        if x < self.min_x {
            self.min_x = x;
        }
        if x > self.max_x {
            self.max_x = x;
        }
        if y < self.min_y {
            self.min_y = y;
        }
        if y > self.max_y {
            self.max_y = y;
        }
    }

    fn is_valid(self) -> bool {
        self.min_x.is_finite()
            && self.min_y.is_finite()
            && self.max_x.is_finite()
            && self.max_y.is_finite()
            && self.max_x >= self.min_x
            && self.max_y >= self.min_y
    }

    fn expanded_to_min_thickness(self, min_thickness: f64) -> Self {
        let mut out = self;
        let w = out.max_x - out.min_x;
        if w < min_thickness {
            let mid = f64::midpoint(out.min_x, out.max_x);
            let half = 0.5 * min_thickness;
            out.min_x = mid - half;
            out.max_x = mid + half;
        }
        let h = out.max_y - out.min_y;
        if h < min_thickness {
            let mid = f64::midpoint(out.min_y, out.max_y);
            let half = 0.5 * min_thickness;
            out.min_y = mid - half;
            out.max_y = mid + half;
        }
        out
    }

    fn narrowed_envelope(self, inset_ratio: f64, min_thickness: f64) -> Self {
        let w = (self.max_x - self.min_x).max(0.0);
        let h = (self.max_y - self.min_y).max(0.0);
        let inset_x = (w * inset_ratio).min(0.45 * w);
        let inset_y = (h * inset_ratio).min(0.45 * h);
        Self {
            min_x: self.min_x + inset_x,
            min_y: self.min_y + inset_y,
            max_x: self.max_x - inset_x,
            max_y: self.max_y - inset_y,
        }
        .expanded_to_min_thickness(min_thickness)
    }

    fn area(self) -> f64 {
        let w = (self.max_x - self.min_x).max(0.0);
        let h = (self.max_y - self.min_y).max(0.0);
        let a = w * h;
        if a.is_finite() {
            a
        } else {
            0.0
        }
    }

    fn intersection_area(self, other: Self) -> f64 {
        let ix = (self.max_x.min(other.max_x) - self.min_x.max(other.min_x)).max(0.0);
        let iy = (self.max_y.min(other.max_y) - self.min_y.max(other.min_y)).max(0.0);
        let a = ix * iy;
        if a.is_finite() {
            a
        } else {
            0.0
        }
    }

    fn from_raw_pair(min_xy: [f32; 2], max_xy: [f32; 2]) -> Option<Self> {
        let [ax, ay] = min_xy;
        let [bx, by] = max_xy;
        if !ax.is_finite() || !ay.is_finite() || !bx.is_finite() || !by.is_finite() {
            return None;
        }
        let x0 = f64::from(ax).min(f64::from(bx));
        let x1 = f64::from(ax).max(f64::from(bx));
        let y0 = f64::from(ay).min(f64::from(by));
        let y1 = f64::from(ay).max(f64::from(by));
        Some(
            Self {
                min_x: x0,
                min_y: y0,
                max_x: x1,
                max_y: y1,
            }
            .expanded_to_min_thickness(MIN_BBOX_THICKNESS_PT),
        )
    }
}

#[allow(clippy::large_enum_variant)]
enum PointBuffer {
    Stack {
        data: [[f64; 2]; STACK_POINT_CAP],
        len: usize,
    },
    Heap(Vec<[f64; 2]>),
}

impl PointBuffer {
    fn new() -> Self {
        Self::Stack {
            data: [[0.0, 0.0]; STACK_POINT_CAP],
            len: 0,
        }
    }

    fn push(&mut self, pt: [f64; 2]) {
        match self {
            Self::Stack { data, len } => {
                if let Some(slot) = data.get_mut(*len) {
                    *slot = pt;
                    *len += 1;
                } else {
                    let mut heap = Vec::with_capacity(STACK_POINT_CAP * 2);
                    heap.extend_from_slice(data.as_slice());
                    heap.push(pt);
                    *self = Self::Heap(heap);
                }
            }
            Self::Heap(vec) => vec.push(pt),
        }
    }

    fn as_slice(&self) -> &[[f64; 2]] {
        match self {
            Self::Stack { data, len } => data.get(..*len).unwrap_or(&[]),
            Self::Heap(vec) => vec.as_slice(),
        }
    }
}

#[derive(Copy, Clone, Debug)]
struct PassSegment {
    start_idx: usize,
    end_idx: usize,
    start_proj: f64,
    end_proj: f64,
}

#[allow(clippy::large_enum_variant)]
enum PassBuffer {
    Stack {
        data: [PassSegment; STACK_PASS_CAP],
        len: usize,
    },
    Heap(Vec<PassSegment>),
}

impl PassBuffer {
    fn new() -> Self {
        let zero = PassSegment {
            start_idx: 0,
            end_idx: 0,
            start_proj: 0.0,
            end_proj: 0.0,
        };
        Self::Stack {
            data: [zero; STACK_PASS_CAP],
            len: 0,
        }
    }

    fn push(&mut self, seg: PassSegment) {
        match self {
            Self::Stack { data, len } => {
                if let Some(slot) = data.get_mut(*len) {
                    *slot = seg;
                    *len += 1;
                } else {
                    let mut heap = Vec::with_capacity(STACK_PASS_CAP * 2);
                    heap.extend_from_slice(data.as_slice());
                    heap.push(seg);
                    *self = Self::Heap(heap);
                }
            }
            Self::Heap(vec) => vec.push(seg),
        }
    }

    fn as_slice(&self) -> &[PassSegment] {
        match self {
            Self::Stack { data, len } => data.get(..*len).unwrap_or(&[]),
            Self::Heap(vec) => vec.as_slice(),
        }
    }
}

#[derive(Copy, Clone, Debug)]
struct TargetHitRecord {
    stroke_id: u64,
    pass_count: u32,
    hit_pass_box: Aabb2,
}

#[allow(clippy::large_enum_variant)]
enum TargetHitBuffer {
    Stack {
        data: [TargetHitRecord; STACK_TARGET_CAP],
        len: usize,
    },
    Heap(Vec<TargetHitRecord>),
}

impl TargetHitBuffer {
    fn new() -> Self {
        let empty_rec = TargetHitRecord {
            stroke_id: 0,
            pass_count: 0,
            hit_pass_box: Aabb2::empty(),
        };
        Self::Stack {
            data: [empty_rec; STACK_TARGET_CAP],
            len: 0,
        }
    }

    fn record_hit(&mut self, stroke_id: u64, p0: [f64; 2], p1: [f64; 2]) {
        let [x0, y0] = p0;
        let [x1, y1] = p1;
        for rec in self.as_mut_slice() {
            if rec.stroke_id == stroke_id {
                rec.pass_count = rec.pass_count.saturating_add(1);
                rec.hit_pass_box.include_point(x0, y0);
                rec.hit_pass_box.include_point(x1, y1);
                return;
            }
        }
        let mut hit_pass_box = Aabb2::empty();
        hit_pass_box.include_point(x0, y0);
        hit_pass_box.include_point(x1, y1);
        let new_rec = TargetHitRecord {
            stroke_id,
            pass_count: 1,
            hit_pass_box,
        };
        match self {
            Self::Stack { data, len } => {
                if let Some(slot) = data.get_mut(*len) {
                    *slot = new_rec;
                    *len += 1;
                } else {
                    let mut heap = Vec::with_capacity(STACK_TARGET_CAP * 2);
                    heap.extend_from_slice(data.as_slice());
                    heap.push(new_rec);
                    *self = Self::Heap(heap);
                }
            }
            Self::Heap(vec) => vec.push(new_rec),
        }
    }

    fn as_slice(&self) -> &[TargetHitRecord] {
        match self {
            Self::Stack { data, len } => data.get(..*len).unwrap_or(&[]),
            Self::Heap(vec) => vec.as_slice(),
        }
    }

    fn as_mut_slice(&mut self) -> &mut [TargetHitRecord] {
        match self {
            Self::Stack { data, len } => data.get_mut(..*len).unwrap_or(&mut []),
            Self::Heap(vec) => vec.as_mut_slice(),
        }
    }
}

struct AxisAnalysis {
    passes: PassBuffer,
    turns: u32,
    sharp_reversals: u32,
    extent: f64,
    axis_fold_ratio: f64,
    mean_pass_span_ratio: f64,
    mean_consec_overlap: f64,
    midpoint_drift_ratio: f64,
}

struct PcaFrame {
    mean: [f64; 2],
    e1: [f64; 2],
    e2: [f64; 2],
    along_one_line_ratio: f64,
}

fn compute_pca(points: &[[f64; 2]], sum_x: f64, sum_y: f64) -> Option<PcaFrame> {
    if points.is_empty() {
        return None;
    }
    let inv_n = 1.0 / (points.len() as f64);
    let mean_x = sum_x * inv_n;
    let mean_y = sum_y * inv_n;
    if !mean_x.is_finite() || !mean_y.is_finite() {
        return None;
    }

    let mut cxx = 0.0_f64;
    let mut cxy = 0.0_f64;
    let mut cyy = 0.0_f64;
    for &[x, y] in points {
        let dx = x - mean_x;
        let dy = y - mean_y;
        cxx += dx * dx;
        cxy += dx * dy;
        cyy += dy * dy;
    }
    cxx *= inv_n;
    cxy *= inv_n;
    cyy *= inv_n;

    if !cxx.is_finite() || !cxy.is_finite() || !cyy.is_finite() {
        return None;
    }
    let trace = cxx + cyy;
    if !trace.is_finite() || trace <= 1.0e-12 {
        return None;
    }

    let diff = cxx - cyy;
    let disc = det_hypot_f64(diff, 2.0 * cxy);
    let lambda1 = f64::midpoint(trace, disc);
    let lambda2 = (0.5 * (trace - disc)).max(0.0);
    let denom = lambda1 + lambda2;
    let along_one_line_ratio = if denom > 1.0e-12 && denom.is_finite() {
        (lambda1 / denom).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let (vx, vy) = if diff >= 0.0 {
        (lambda1 - cyy, cxy)
    } else {
        (cxy, lambda1 - cxx)
    };
    let norm = det_hypot_f64(vx, vy);
    let (e1x, e1y) = if norm > 1.0e-15 {
        (vx / norm, vy / norm)
    } else {
        (1.0, 0.0)
    };
    Some(PcaFrame {
        mean: [mean_x, mean_y],
        e1: [e1x, e1y],
        e2: [-e1y, e1x],
        along_one_line_ratio,
    })
}

fn project_onto_axis(pt: [f64; 2], mean: [f64; 2], axis: [f64; 2]) -> f64 {
    let [x, y] = pt;
    let [mx, my] = mean;
    let [ax, ay] = axis;
    (x - mx) * ax + (y - my) * ay
}

#[allow(clippy::too_many_lines)]
fn analyze_axis(
    points: &[[f64; 2]],
    mean: [f64; 2],
    axis: [f64; 2],
    min_reach_pt: f64,
    cos_reversal_thresh: f64,
) -> AxisAnalysis {
    let mut passes = PassBuffer::new();
    let Some(&first_pt) = points.first() else {
        return AxisAnalysis {
            passes,
            turns: 0,
            sharp_reversals: 0,
            extent: 0.0,
            axis_fold_ratio: 0.0,
            mean_pass_span_ratio: 0.0,
            mean_consec_overlap: 0.0,
            midpoint_drift_ratio: 1.0,
        };
    };

    let s0 = project_onto_axis(first_pt, mean, axis);
    let mut s_min = s0;
    let mut s_max = s0;
    let mut prev_s = s0;
    let mut total_abs_ds = 0.0_f64;

    let mut anchor_idx = 0usize;
    let mut anchor_s = s0;
    let mut min_idx = 0usize;
    let mut min_val = s0;
    let mut max_idx = 0usize;
    let mut max_val = s0;
    let mut direction: i8 = 0;

    for (idx, &pt) in points.iter().enumerate().skip(1) {
        let s = project_onto_axis(pt, mean, axis);
        if s < s_min {
            s_min = s;
        }
        if s > s_max {
            s_max = s;
        }
        total_abs_ds += (s - prev_s).abs();
        prev_s = s;

        if direction == 0 {
            if s < min_val {
                min_val = s;
                min_idx = idx;
            }
            if s > max_val {
                max_val = s;
                max_idx = idx;
            }
            if s - min_val >= min_reach_pt {
                anchor_idx = min_idx;
                anchor_s = min_val;
                direction = 1;
                max_idx = idx;
                max_val = s;
            } else if max_val - s >= min_reach_pt {
                anchor_idx = max_idx;
                anchor_s = max_val;
                direction = -1;
                min_idx = idx;
                min_val = s;
            }
        } else if direction > 0 {
            if s > max_val {
                max_val = s;
                max_idx = idx;
            } else if max_val - s >= min_reach_pt {
                passes.push(PassSegment {
                    start_idx: anchor_idx,
                    end_idx: max_idx,
                    start_proj: anchor_s,
                    end_proj: max_val,
                });
                anchor_idx = max_idx;
                anchor_s = max_val;
                direction = -1;
                min_idx = idx;
                min_val = s;
            }
        } else if s < min_val {
            min_val = s;
            min_idx = idx;
        } else if s - min_val >= min_reach_pt {
            passes.push(PassSegment {
                start_idx: anchor_idx,
                end_idx: min_idx,
                start_proj: anchor_s,
                end_proj: min_val,
            });
            anchor_idx = min_idx;
            anchor_s = min_val;
            direction = 1;
            max_idx = idx;
            max_val = s;
        }
    }

    if direction > 0 && max_idx != anchor_idx && (max_val - anchor_s).abs() >= min_reach_pt {
        passes.push(PassSegment {
            start_idx: anchor_idx,
            end_idx: max_idx,
            start_proj: anchor_s,
            end_proj: max_val,
        });
    } else if direction < 0 && min_idx != anchor_idx && (anchor_s - min_val).abs() >= min_reach_pt {
        passes.push(PassSegment {
            start_idx: anchor_idx,
            end_idx: min_idx,
            start_proj: anchor_s,
            end_proj: min_val,
        });
    }

    let pass_slice = passes.as_slice();
    let total_passes = pass_slice.len();
    let turns = total_passes.saturating_sub(1) as u32;
    let extent = (s_max - s_min).max(0.0);
    let axis_fold_ratio = if extent > 1.0e-9 && total_abs_ds.is_finite() {
        total_abs_ds / extent
    } else {
        0.0
    };

    let mut sharp_reversals = 0u32;
    let mut sum_spans = 0.0_f64;
    let mut sum_overlap = 0.0_f64;
    let mut pair_count = 0u32;
    let mut prev_unit: Option<[f64; 2]> = None;
    let mut prev_interval: Option<(f64, f64)> = None;

    for pass in pass_slice {
        let lo = pass.start_proj.min(pass.end_proj);
        let hi = pass.start_proj.max(pass.end_proj);
        let span = (hi - lo).max(0.0);
        sum_spans += span;

        if let Some((plo, phi)) = prev_interval {
            let inter = (hi.min(phi) - lo.max(plo)).max(0.0);
            let denom = span.max((phi - plo).max(0.0));
            if denom > 1.0e-9 {
                sum_overlap += (inter / denom).clamp(0.0, 1.0);
            }
            pair_count = pair_count.saturating_add(1);
        }
        prev_interval = Some((lo, hi));

        if let (Some(&[x0, y0]), Some(&[x1, y1])) =
            (points.get(pass.start_idx), points.get(pass.end_idx))
        {
            let dx = x1 - x0;
            let dy = y1 - y0;
            let len = det_hypot_f64(dx, dy);
            if len > 1.0e-9 {
                let unit = [dx / len, dy / len];
                if let Some([px, py]) = prev_unit {
                    let dot = (px * unit[0] + py * unit[1]).clamp(-1.0, 1.0);
                    if dot <= cos_reversal_thresh {
                        sharp_reversals = sharp_reversals.saturating_add(1);
                    }
                }
                prev_unit = Some(unit);
            }
        }
    }

    let mean_pass_span_ratio = if total_passes > 0 && extent > 1.0e-9 {
        ((sum_spans / (total_passes as f64)) / extent).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let mean_consec_overlap = if pair_count > 0 {
        (sum_overlap / f64::from(pair_count)).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let midpoint_drift_ratio =
        if let (Some(first), Some(last)) = (pass_slice.first(), pass_slice.last()) {
            if extent > 1.0e-9 {
                let m0 = f64::midpoint(first.start_proj, first.end_proj);
                let m1 = f64::midpoint(last.start_proj, last.end_proj);
                ((m1 - m0).abs() / extent).clamp(0.0, 1.0)
            } else {
                1.0
            }
        } else {
            1.0
        };

    AxisAnalysis {
        passes,
        turns,
        sharp_reversals,
        extent,
        axis_fold_ratio,
        mean_pass_span_ratio,
        mean_consec_overlap,
        midpoint_drift_ratio,
    }
}

fn axis_passes_geometry(
    axis: &AxisAnalysis,
    cfg: ScribbleConfig,
    progression_ratio: f64,
    obb_diag_fold_ratio: f64,
) -> bool {
    let min_sharp = cfg.min_turns.saturating_sub(1);
    let min_diag_fold = (0.70 * f64::from(cfg.min_turns.saturating_add(1))).min(4.2);
    let min_axis_fold = (0.55 * f64::from(cfg.min_turns.saturating_add(1))).min(3.3);

    axis.turns >= cfg.min_turns
        && axis.sharp_reversals >= min_sharp
        && progression_ratio <= cfg.max_progression_ratio
        && obb_diag_fold_ratio >= min_diag_fold
        && axis.axis_fold_ratio >= min_axis_fold
        && axis.mean_pass_span_ratio >= MIN_MEAN_PASS_SPAN_RATIO
        && axis.mean_consec_overlap >= MIN_CONSECUTIVE_PASS_OVERLAP
        && axis.midpoint_drift_ratio <= MAX_PASS_MIDPOINT_DRIFT_RATIO
}

#[allow(clippy::too_many_lines)]
fn evaluate_inner(
    candidate: &[StrokePoint],
    query: &dyn InkHitQuery,
    cfg: ScribbleConfig,
) -> ScribbleDecision {
    let mut points = PointBuffer::new();
    let mut sum_x = 0.0_f64;
    let mut sum_y = 0.0_f64;
    let mut total_arc_length = 0.0_f64;
    let mut total_dt_micros = 0u64;
    let mut prev_pt: Option<[f64; 2]> = None;
    let mut candidate_aabb = Aabb2::empty();
    let mut width_sum = 0.0_f64;
    let mut width_count = 0u32;

    for sample in candidate {
        if !sample.x.is_finite() || !sample.y.is_finite() {
            continue;
        }
        let x = f64::from(sample.x);
        let y = f64::from(sample.y);
        points.push([x, y]);
        sum_x += x;
        sum_y += y;
        candidate_aabb.include_point(x, y);
        total_dt_micros = total_dt_micros.saturating_add(u64::from(sample.dt_micros));
        if sample.width.is_finite() && sample.width > 0.0 {
            width_sum += f64::from(sample.width);
            width_count = width_count.saturating_add(1);
        }
        if let Some([px, py]) = prev_pt {
            total_arc_length += det_hypot_f64(x - px, y - py);
        }
        prev_pt = Some([x, y]);
    }

    let pts = points.as_slice();
    let max_duration_us = cfg.max_stroke_duration_s * 1_000_000.0;
    if pts.len() < MIN_FINITE_POINTS
        || !total_arc_length.is_finite()
        || total_arc_length < MIN_ARC_LENGTH_PT
        || (total_dt_micros as f64) > max_duration_us
        || !candidate_aabb.is_valid()
    {
        return ScribbleDecision::default();
    }

    let Some(pca) = compute_pca(pts, sum_x, sum_y) else {
        return ScribbleDecision::default();
    };

    let net_disp = match (pts.first(), pts.last()) {
        (Some(&[x0, y0]), Some(&[x1, y1])) => det_hypot_f64(x1 - x0, y1 - y0),
        _ => 0.0,
    };
    let progression_ratio = if total_arc_length > 1.0e-9 && net_disp.is_finite() {
        (net_disp / total_arc_length).clamp(0.0, 1.0)
    } else {
        1.0
    };

    let cos_thresh = det_cos_f64(cfg.min_reversal_angle_deg.to_radians());
    let a1 = analyze_axis(pts, pca.mean, pca.e1, cfg.min_turn_reach_pt, cos_thresh);
    let a2 = analyze_axis(pts, pca.mean, pca.e2, cfg.min_turn_reach_pt, cos_thresh);

    let obb_diag = det_hypot_f64(a1.extent, a2.extent);
    let obb_diag_fold_ratio = if obb_diag.is_finite() {
        total_arc_length / obb_diag.max(1.0)
    } else {
        0.0
    };

    let e1_ok = axis_passes_geometry(&a1, cfg, progression_ratio, obb_diag_fold_ratio);
    let minor_axis_allowed =
        a1.extent > 1.0e-9 && a2.extent >= MIN_MINOR_AXIS_ASPECT_RATIO * a1.extent;
    let e2_ok = minor_axis_allowed
        && axis_passes_geometry(&a2, cfg, progression_ratio, obb_diag_fold_ratio);

    let (chosen, geometry_ok) = if e1_ok {
        (&a1, true)
    } else if e2_ok {
        (&a2, true)
    } else if a1.turns >= a2.turns || !minor_axis_allowed {
        (&a1, false)
    } else {
        (&a2, false)
    };

    let pass_slice = chosen.passes.as_slice();
    let total_passes = pass_slice.len() as u32;
    let mut metrics = ScribbleMetrics {
        turns: chosen.turns,
        total_passes,
        passes_hitting_ink: 0,
        ink_hit_ratio: 0.0,
        along_one_line_ratio: pca.along_one_line_ratio,
        progression_ratio,
        sharp_reversals: chosen.sharp_reversals,
        bounding_envelope_overlap_ratio: 0.0,
    };

    if !geometry_ok || total_passes == 0 {
        return ScribbleDecision {
            is_scribble: false,
            metrics,
            target_stroke_ids: Vec::new(),
        };
    }

    let query_radius_pt = if width_count > 0 {
        ((width_sum / f64::from(width_count)) * 0.5).clamp(
            f64::from(MIN_QUERY_RADIUS_PT),
            f64::from(MAX_QUERY_RADIUS_PT),
        ) as f32
    } else {
        DEFAULT_QUERY_RADIUS_PT
    };

    let mut hit_buf: Vec<u64> = Vec::with_capacity(16);
    let mut target_hits = TargetHitBuffer::new();
    let mut passes_hitting_ink = 0u32;

    for pass in pass_slice {
        let (Some(&p0), Some(&p1)) = (pts.get(pass.start_idx), pts.get(pass.end_idx)) else {
            continue;
        };
        hit_buf.clear();
        query.query_segment_hits(
            [p0[0] as f32, p0[1] as f32],
            [p1[0] as f32, p1[1] as f32],
            query_radius_pt,
            &mut hit_buf,
        );
        if hit_buf.is_empty() {
            continue;
        }
        hit_buf.sort_unstable();
        hit_buf.dedup();
        passes_hitting_ink = passes_hitting_ink.saturating_add(1);
        for &stroke_id in &hit_buf {
            target_hits.record_hit(stroke_id, p0, p1);
        }
    }

    let ink_hit_ratio = (f64::from(passes_hitting_ink) / f64::from(total_passes)).clamp(0.0, 1.0);
    metrics.passes_hitting_ink = passes_hitting_ink;
    metrics.ink_hit_ratio = ink_hit_ratio;

    if passes_hitting_ink == 0 || ink_hit_ratio < cfg.min_ink_pass_ratio {
        return ScribbleDecision {
            is_scribble: false,
            metrics,
            target_stroke_ids: Vec::new(),
        };
    }

    let min_env_thickness = (2.0 * f64::from(query_radius_pt)).max(MIN_BBOX_THICKNESS_PT);
    let candidate_env = candidate_aabb.narrowed_envelope(ENVELOPE_INSET_RATIO, min_env_thickness);
    let candidate_env_area = candidate_env.area();

    let mut verified_targets = Vec::new();
    let mut max_overlap_all = 0.0_f64;
    let mut max_overlap_verified = 0.0_f64;

    for rec in target_hits.as_slice() {
        if rec.pass_count < MIN_PASSES_PER_TARGET {
            continue;
        }
        let overlap = if let Some((t_min, t_max)) = query.stroke_bounding_box(rec.stroke_id) {
            if let Some(target_box) = Aabb2::from_raw_pair(t_min, t_max) {
                let denom = candidate_env_area.min(target_box.area());
                if denom > 1.0e-9 {
                    (candidate_env.intersection_area(target_box) / denom).clamp(0.0, 1.0)
                } else {
                    0.0
                }
            } else {
                fallback_hit_pass_overlap(
                    candidate_env,
                    candidate_env_area,
                    rec.hit_pass_box,
                    min_env_thickness,
                )
            }
        } else {
            fallback_hit_pass_overlap(
                candidate_env,
                candidate_env_area,
                rec.hit_pass_box,
                min_env_thickness,
            )
        };

        if overlap > max_overlap_all {
            max_overlap_all = overlap;
        }
        if overlap >= cfg.min_bbox_overlap_ratio {
            verified_targets.push(rec.stroke_id);
            if overlap > max_overlap_verified {
                max_overlap_verified = overlap;
            }
        }
    }

    verified_targets.sort_unstable();
    verified_targets.dedup();

    let is_scribble = !verified_targets.is_empty();
    metrics.bounding_envelope_overlap_ratio = if is_scribble {
        max_overlap_verified
    } else {
        max_overlap_all
    };

    ScribbleDecision {
        is_scribble,
        metrics,
        target_stroke_ids: verified_targets,
    }
}

fn fallback_hit_pass_overlap(
    candidate_env: Aabb2,
    candidate_env_area: f64,
    hit_pass_box: Aabb2,
    min_thickness: f64,
) -> f64 {
    if !hit_pass_box.is_valid() || candidate_env_area <= 1.0e-9 {
        return 0.0;
    }
    let expanded = hit_pass_box.expanded_to_min_thickness(min_thickness);
    (candidate_env.intersection_area(expanded) / candidate_env_area).clamp(0.0, 1.0)
}

#[derive(Clone, Debug)]
struct SceneStroke {
    id: u64,
    erasable: bool,
    points: Vec<[f32; 2]>,
    half_widths: Vec<f32>,
    min_xy: [f32; 2],
    max_xy: [f32; 2],
    max_half_width: f32,
}

/// Lightweight deterministic reference [`InkHitQuery`] scene backed by exact segment-to-segment
/// distances for `T-010` tests and `T-012` sandbox previews.
#[derive(Clone, Debug, Default)]
pub struct PolylineInkScene {
    strokes: Vec<SceneStroke>,
}

impl PolylineInkScene {
    /// Creates an empty [`PolylineInkScene`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            strokes: Vec::new(),
        }
    }

    /// Removes all strokes from the scene.
    pub fn clear(&mut self) {
        self.strokes.clear();
    }

    /// Returns the number of stored strokes (both erasable and protected).
    #[must_use]
    pub fn len(&self) -> usize {
        self.strokes.len()
    }

    /// Returns `true` when the scene contains no strokes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.strokes.is_empty()
    }

    /// Adds a stroke to the scene; non-erasable strokes (`Highlighter`, `MaskingTape`, etc.) are
    /// stored as protected and excluded from scribble target hits.
    pub fn add_stroke(&mut self, id: u64, brush_is_erasable: bool, points: &[StrokePoint]) {
        let mut pts = Vec::with_capacity(points.len());
        let mut half_widths = Vec::with_capacity(points.len());
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut max_hw = 0.0_f32;

        for sample in points {
            if !sample.x.is_finite() || !sample.y.is_finite() {
                continue;
            }
            let hw = if sample.width.is_finite() && sample.width > 0.0 {
                (sample.width * 0.5).clamp(0.5, 60.0)
            } else {
                1.0
            };
            min_x = min_x.min(sample.x - hw);
            min_y = min_y.min(sample.y - hw);
            max_x = max_x.max(sample.x + hw);
            max_y = max_y.max(sample.y + hw);
            max_hw = max_hw.max(hw);
            pts.push([sample.x, sample.y]);
            half_widths.push(hw);
        }

        if pts.is_empty() {
            return;
        }

        self.strokes.push(SceneStroke {
            id,
            erasable: brush_is_erasable,
            points: pts,
            half_widths,
            min_xy: [min_x, min_y],
            max_xy: [max_x, max_y],
            max_half_width: max_hw,
        });
    }

    /// Adds a stroke to the scene using [`ScribbleDetector::is_brush_eligible`] to determine
    /// whether it is erasable by scribble-to-erase.
    pub fn add_stroke_for_brush(
        &mut self,
        id: u64,
        desc: &BrushDescriptor,
        points: &[StrokePoint],
    ) {
        self.add_stroke(id, ScribbleDetector::is_brush_eligible(desc), points);
    }
}

impl InkHitQuery for PolylineInkScene {
    fn query_segment_hits(
        &self,
        p0: [f32; 2],
        p1: [f32; 2],
        radius_pt: f32,
        out_ids: &mut Vec<u64>,
    ) {
        let [qx0, qy0] = p0;
        let [qx1, qy1] = p1;
        if !qx0.is_finite() || !qy0.is_finite() || !qx1.is_finite() || !qy1.is_finite() {
            return;
        }
        let radius = if radius_pt.is_finite() && radius_pt > 0.0 {
            f64::from(radius_pt)
        } else {
            0.0
        };
        let qp0 = [f64::from(qx0), f64::from(qy0)];
        let qp1 = [f64::from(qx1), f64::from(qy1)];
        let q_min_x = qp0[0].min(qp1[0]) - radius;
        let q_max_x = qp0[0].max(qp1[0]) + radius;
        let q_min_y = qp0[1].min(qp1[1]) - radius;
        let q_max_y = qp0[1].max(qp1[1]) + radius;

        for stroke in &self.strokes {
            if !stroke.erasable {
                continue;
            }
            let [s_min_x, s_min_y] = stroke.min_xy;
            let [s_max_x, s_max_y] = stroke.max_xy;
            if f64::from(s_max_x) < q_min_x
                || f64::from(s_min_x) > q_max_x
                || f64::from(s_max_y) < q_min_y
                || f64::from(s_min_y) > q_max_y
            {
                continue;
            }

            if stroke_hits_segment(stroke, qp0, qp1, radius) {
                out_ids.push(stroke.id);
            }
        }
    }

    fn stroke_bounding_box(&self, stroke_id: u64) -> Option<([f32; 2], [f32; 2])> {
        for stroke in &self.strokes {
            if stroke.erasable && stroke.id == stroke_id {
                return Some((stroke.min_xy, stroke.max_xy));
            }
        }
        None
    }
}

fn stroke_hits_segment(stroke: &SceneStroke, qp0: [f64; 2], qp1: [f64; 2], radius: f64) -> bool {
    if stroke.points.len() == 1 {
        if let Some(&[sx, sy]) = stroke.points.first() {
            let hw = f64::from(stroke.max_half_width);
            let thresh = radius + hw;
            let d2 = point_segment_dist_sq_2d([f64::from(sx), f64::from(sy)], qp0, qp1);
            return d2 <= thresh * thresh;
        }
        return false;
    }

    for (idx, pair) in stroke.points.windows(2).enumerate() {
        let (Some(&[ax, ay]), Some(&[bx, by])) = (pair.first(), pair.get(1)) else {
            continue;
        };
        let hw_a = stroke.half_widths.get(idx).copied().unwrap_or(1.0);
        let hw_b = stroke.half_widths.get(idx + 1).copied().unwrap_or(hw_a);
        let thresh = radius + f64::from(hw_a.max(hw_b));
        let d2 = segment_segment_dist_sq_2d(
            qp0,
            qp1,
            [f64::from(ax), f64::from(ay)],
            [f64::from(bx), f64::from(by)],
        );
        if d2 <= thresh * thresh {
            return true;
        }
    }
    false
}

fn orient_2d(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    let [ax, ay] = a;
    let [bx, by] = b;
    let [cx, cy] = c;
    (bx - ax) * (cy - ay) - (by - ay) * (cx - ax)
}

fn point_segment_dist_sq_2d(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let [px, py] = p;
    let [ax, ay] = a;
    let [bx, by] = b;
    let abx = bx - ax;
    let aby = by - ay;
    let ab_len_sq = abx * abx + aby * aby;
    let t = if ab_len_sq > 1.0e-18 {
        (((px - ax) * abx + (py - ay) * aby) / ab_len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let cx = ax + t * abx;
    let cy = ay + t * aby;
    let dx = px - cx;
    let dy = py - cy;
    let d2 = dx * dx + dy * dy;
    if d2.is_finite() {
        d2
    } else {
        f64::INFINITY
    }
}

fn segment_segment_dist_sq_2d(p0: [f64; 2], p1: [f64; 2], q0: [f64; 2], q1: [f64; 2]) -> f64 {
    let o1 = orient_2d(p0, p1, q0);
    let o2 = orient_2d(p0, p1, q1);
    let o3 = orient_2d(q0, q1, p0);
    let o4 = orient_2d(q0, q1, p1);
    if ((o1 > 0.0 && o2 < 0.0) || (o1 < 0.0 && o2 > 0.0))
        && ((o3 > 0.0 && o4 < 0.0) || (o3 < 0.0 && o4 > 0.0))
    {
        return 0.0;
    }

    let d0 = point_segment_dist_sq_2d(p0, q0, q1);
    let d1 = point_segment_dist_sq_2d(p1, q0, q1);
    let d2 = point_segment_dist_sq_2d(q0, p0, p1);
    let d3 = point_segment_dist_sq_2d(q1, p0, p1);
    d0.min(d1).min(d2.min(d3))
}

#[cfg(test)]
mod tests {
    use core::f64::consts::{PI, TAU};
    use std::time::Instant;

    use super::*;

    fn pt(x: f32, y: f32, dt_micros: u32) -> StrokePoint {
        StrokePoint {
            x,
            y,
            width: 2.5,
            force: 0.5,
            tilt_packed: 0,
            dt_micros,
        }
    }

    fn sample_polyline(
        vertices: &[[f32; 2]],
        steps_per_seg: usize,
        dt_micros: u32,
    ) -> Vec<StrokePoint> {
        let mut out = Vec::new();
        for (seg_idx, pair) in vertices.windows(2).enumerate() {
            let [x0, y0] = pair[0];
            let [x1, y1] = pair[1];
            let start_step = usize::from(seg_idx > 0);
            for s in start_step..=steps_per_seg {
                let t = s as f32 / steps_per_seg as f32;
                let dt = if out.is_empty() { 0 } else { dt_micros };
                out.push(pt(x0 + (x1 - x0) * t, y0 + (y1 - y0) * t, dt));
            }
        }
        out
    }

    fn rotate_points(points: &[StrokePoint], cx: f32, cy: f32, angle_deg: f64) -> Vec<StrokePoint> {
        let rad = angle_deg.to_radians();
        let c = rad.cos();
        let s = rad.sin();
        points
            .iter()
            .map(|p| {
                let dx = f64::from(p.x - cx);
                let dy = f64::from(p.y - cy);
                StrokePoint {
                    x: (f64::from(cx) + dx * c - dy * s) as f32,
                    y: (f64::from(cy) + dx * s + dy * c) as f32,
                    ..*p
                }
            })
            .collect()
    }

    fn horizontal_scribble(x0: f32, x1: f32, y0: f32, y1: f32, passes: usize) -> Vec<StrokePoint> {
        let mut verts = Vec::with_capacity(passes + 1);
        for i in 0..=passes {
            let t = i as f32 / passes as f32;
            let x = if i % 2 == 0 { x0 } else { x1 };
            let y = y0 + (y1 - y0) * t;
            verts.push([x, y]);
        }
        sample_polyline(&verts, 12, 4_167)
    }

    fn synthetic_cursive_arches(
        humps: usize,
        hump_width: f64,
        height: f64,
        x0: f64,
        y_base: f64,
        inverted: bool,
    ) -> Vec<StrokePoint> {
        let total_samples = humps * 16;
        let mut out = Vec::with_capacity(total_samples + 1);
        for i in 0..=total_samples {
            let phase = (i as f64 / total_samples as f64) * (humps as f64);
            let x = x0 + phase * hump_width;
            let wave = (PI * phase).sin().abs();
            let y = if inverted {
                y_base + height * (1.0 - wave)
            } else {
                y_base - height * wave
            };
            let dt = if i == 0 { 0 } else { 4_167 };
            out.push(pt(x as f32, y as f32, dt));
        }
        out
    }

    fn synthetic_cursive_e_chain(
        count: usize,
        advance: f64,
        loop_radius_x: f64,
        height: f64,
        x0: f64,
        y_mid: f64,
    ) -> Vec<StrokePoint> {
        let samples_per_e = 28;
        let total = count * samples_per_e;
        let mut out = Vec::with_capacity(total + 1);
        for i in 0..=total {
            let t = i as f64 / samples_per_e as f64;
            let theta = TAU * t;
            let x = x0 + advance * t - loop_radius_x * theta.sin();
            let y = y_mid - 0.5 * height * theta.cos();
            let dt = if i == 0 { 0 } else { 4_167 };
            out.push(pt(x as f32, y as f32, dt));
        }
        out
    }

    fn synthetic_figure_8_chain(
        count: usize,
        width: f64,
        height: f64,
        gap: f64,
        x0: f64,
        y_mid: f64,
    ) -> Vec<StrokePoint> {
        let samples_per_8 = 36_u32;
        let mut out = Vec::new();
        for k in 0..count {
            let cx = x0 + (k as f64) * (width + gap) + 0.5 * width;
            for i in 0..samples_per_8 {
                let theta = TAU * (f64::from(i) / f64::from(samples_per_8));
                let x = cx + 0.5 * width * theta.sin();
                let y =
                    y_mid + 0.5 * height * (2.0 * theta).sin() * 0.5 + 0.25 * height * theta.cos();
                let dt = if out.is_empty() { 0 } else { 4_167 };
                out.push(pt(x as f32, y as f32, dt));
            }
        }
        out
    }

    fn synthetic_word_strokes(x0: f32, x1: f32, y_top: f32, y_bot: f32) -> Vec<StrokePoint> {
        let mid_x1 = x0 + (x1 - x0) * 0.25;
        let mid_x2 = x0 + (x1 - x0) * 0.50;
        let mid_x3 = x0 + (x1 - x0) * 0.75;
        sample_polyline(
            &[
                [x0, y_bot],
                [mid_x1, y_top],
                [mid_x2, y_bot],
                [mid_x3, y_top],
                [x1, y_bot],
            ],
            8,
            4_167,
        )
    }

    #[test]
    fn true_positive_horizontal_vertical_and_diagonal_scribbles_over_ink() {
        let mut scene = PolylineInkScene::new();
        let word1 = synthetic_word_strokes(10.0, 45.0, 40.0, 60.0);
        let word2 = synthetic_word_strokes(50.0, 90.0, 40.0, 60.0);
        scene.add_stroke(202, true, &word2);
        scene.add_stroke(101, true, &word1);

        let horiz = horizontal_scribble(5.0, 95.0, 40.0, 60.0, 6);
        let decision = evaluate_scribble(&horiz, true, &scene, ScribbleConfig::default());
        assert!(decision.is_scribble, "metrics={:?}", decision.metrics);
        assert_eq!(decision.target_stroke_ids, vec![101, 202]);
        assert!(decision.metrics.turns >= 5);
        assert!(decision.metrics.sharp_reversals >= 4);
        assert!(decision.metrics.ink_hit_ratio >= 0.75);
        assert!(decision.metrics.bounding_envelope_overlap_ratio >= 0.35);

        // Right-to-left scribble
        let rtl = horizontal_scribble(95.0, 5.0, 60.0, 40.0, 6);
        let rtl_dec = evaluate_scribble(&rtl, true, &scene, ScribbleConfig::default());
        assert!(rtl_dec.is_scribble, "rtl metrics={:?}", rtl_dec.metrics);
        assert_eq!(rtl_dec.target_stroke_ids, vec![101, 202]);

        // 35-degree diagonal scribble over a single horizontal stroke (every pass crosses y=50)
        let diag_base = horizontal_scribble(10.0, 90.0, 40.0, 60.0, 7);
        let diag = rotate_points(&diag_base, 50.0, 50.0, 35.0);
        let mut diag_scene = PolylineInkScene::new();
        let horiz_line = sample_polyline(&[[15.0, 50.0], [85.0, 50.0]], 16, 4_167);
        diag_scene.add_stroke(7, true, &horiz_line);
        let diag_dec = evaluate_scribble(&diag, true, &diag_scene, ScribbleConfig::default());
        assert!(diag_dec.is_scribble, "diag metrics={:?}", diag_dec.metrics);
        assert_eq!(diag_dec.target_stroke_ids, vec![7]);

        // Vertical scribble (90 degrees) over a vertical 2D column of ink
        let vert = rotate_points(&diag_base, 50.0, 50.0, 90.0);
        let mut vert_scene = PolylineInkScene::new();
        let vert_word = rotate_points(
            &synthetic_word_strokes(15.0, 85.0, 40.0, 60.0),
            50.0,
            50.0,
            90.0,
        );
        vert_scene.add_stroke(9, true, &vert_word);
        let vert_dec = evaluate_scribble(&vert, true, &vert_scene, ScribbleConfig::default());
        assert!(vert_dec.is_scribble, "vert metrics={:?}", vert_dec.metrics);
        assert_eq!(vert_dec.target_stroke_ids, vec![9]);
    }

    #[test]
    fn blank_paper_scribble_never_triggers() {
        let scene = PolylineInkScene::new();
        let scribble = horizontal_scribble(5.0, 95.0, 40.0, 60.0, 8);
        let decision = evaluate_scribble(&scribble, true, &scene, ScribbleConfig::default());

        assert!(!decision.is_scribble);
        assert_eq!(decision.target_stroke_ids, Vec::<u64>::new());
        assert_eq!(decision.metrics.passes_hitting_ink, 0);
        assert!(decision.metrics.turns >= 5);
    }

    #[test]
    fn zero_false_positives_cursive_m_w_e_u_minimum_888_over_ink() {
        let mut scene = PolylineInkScene::new();
        let baseline_ink = sample_polyline(&[[0.0, 50.0], [400.0, 50.0]], 40, 4_167);
        let midline_ink = sample_polyline(&[[0.0, 40.0], [400.0, 40.0]], 40, 4_167);
        scene.add_stroke(1, true, &baseline_ink);
        scene.add_stroke(2, true, &midline_ink);

        let samples: [(&str, Vec<StrokePoint>); 14] = [
            (
                "m",
                synthetic_cursive_arches(3, 12.0, 20.0, 10.0, 55.0, false),
            ),
            (
                "m_large",
                synthetic_cursive_arches(3, 24.0, 40.0, 10.0, 65.0, false),
            ),
            (
                "mmm",
                synthetic_cursive_arches(9, 10.0, 20.0, 10.0, 55.0, false),
            ),
            (
                "mmm_tight",
                synthetic_cursive_arches(9, 7.0, 22.0, 10.0, 55.0, false),
            ),
            (
                "w",
                synthetic_cursive_arches(2, 14.0, 20.0, 10.0, 35.0, true),
            ),
            (
                "www",
                synthetic_cursive_arches(6, 12.0, 20.0, 10.0, 35.0, true),
            ),
            (
                "www_large",
                synthetic_cursive_arches(6, 22.0, 36.0, 10.0, 25.0, true),
            ),
            (
                "u",
                synthetic_cursive_arches(2, 12.0, 18.0, 10.0, 35.0, true),
            ),
            (
                "uuu",
                synthetic_cursive_arches(6, 11.0, 18.0, 10.0, 35.0, true),
            ),
            (
                "minimum",
                synthetic_cursive_arches(15, 9.0, 20.0, 10.0, 55.0, false),
            ),
            (
                "e",
                synthetic_cursive_e_chain(1, 24.0, 8.0, 20.0, 10.0, 45.0),
            ),
            (
                "eee",
                synthetic_cursive_e_chain(5, 24.0, 10.0, 22.0, 10.0, 45.0),
            ),
            (
                "eee_large",
                synthetic_cursive_e_chain(5, 42.0, 18.0, 36.0, 10.0, 45.0),
            ),
            (
                "888",
                synthetic_figure_8_chain(3, 20.0, 28.0, 6.0, 10.0, 45.0),
            ),
        ];

        for (label, stroke) in &samples {
            let dec = evaluate_scribble(stroke, true, &scene, ScribbleConfig::default());
            assert!(
                !dec.is_scribble,
                "false positive on cursive '{label}': metrics={:?}",
                dec.metrics
            );
            assert_eq!(dec.target_stroke_ids, Vec::<u64>::new());
        }
    }

    #[test]
    fn underline_and_wave_near_ink_never_trigger() {
        let mut scene = PolylineInkScene::new();
        let word = sample_polyline(&[[10.0, 40.0], [120.0, 40.0]], 20, 4_167);
        scene.add_stroke(11, true, &word);

        let underline = sample_polyline(&[[10.0, 48.0], [120.0, 48.0]], 20, 4_167);
        assert!(
            !evaluate_scribble(&underline, true, &scene, ScribbleConfig::default()).is_scribble
        );

        let wave = synthetic_cursive_arches(8, 13.0, 6.0, 10.0, 52.0, false);
        assert!(!evaluate_scribble(&wave, true, &scene, ScribbleConfig::default()).is_scribble);
    }

    struct NoBboxQuery<'a>(&'a PolylineInkScene);

    impl InkHitQuery for NoBboxQuery<'_> {
        fn query_segment_hits(
            &self,
            p0: [f32; 2],
            p1: [f32; 2],
            radius_pt: f32,
            out_ids: &mut Vec<u64>,
        ) {
            self.0.query_segment_hits(p0, p1, radius_pt, out_ids);
        }
    }

    #[test]
    fn bounding_envelope_overlap_and_fallback_query_behavior() {
        // Target is a wide box [0..260, 40..60]; scribble only covers [0..35, 40..60] (~13% overlap)
        let mut scene = PolylineInkScene::new();
        let wide_word = sample_polyline(
            &[
                [0.0, 60.0],
                [17.5, 40.0],
                [35.0, 60.0],
                [140.0, 40.0],
                [260.0, 60.0],
            ],
            12,
            4_167,
        );
        scene.add_stroke(77, true, &wide_word);
        let corner_scribble = horizontal_scribble(0.0, 35.0, 40.0, 60.0, 6);
        let default_dec =
            evaluate_scribble(&corner_scribble, true, &scene, ScribbleConfig::default());
        assert!(default_dec.is_scribble, "metrics={:?}", default_dec.metrics);

        let mut edge_scene = PolylineInkScene::new();
        let target_right = sample_polyline(
            &[
                [80.0, 60.0],
                [86.0, 40.0],
                [92.0, 60.0],
                [125.0, 40.0],
                [160.0, 60.0],
            ],
            12,
            4_167,
        );
        edge_scene.add_stroke(88, true, &target_right);
        let grazing_scribble = horizontal_scribble(10.0, 92.0, 40.0, 60.0, 6);
        let strict_dec = evaluate_scribble(
            &grazing_scribble,
            true,
            &edge_scene,
            ScribbleConfig::default(),
        );
        assert!(
            !strict_dec.is_scribble,
            "edge-grazing scribble should fail min_bbox_overlap_ratio: {:?}",
            strict_dec.metrics
        );
        assert!(strict_dec.metrics.bounding_envelope_overlap_ratio < 0.35);

        let relaxed_cfg = ScribbleConfig {
            min_bbox_overlap_ratio: 0.05,
            ..ScribbleConfig::default()
        };
        let relaxed_dec = evaluate_scribble(&grazing_scribble, true, &edge_scene, relaxed_cfg);
        assert!(relaxed_dec.is_scribble, "metrics={:?}", relaxed_dec.metrics);
        assert_eq!(relaxed_dec.target_stroke_ids, vec![88]);

        // Custom min_turns = 3 (4 passes) works when configured explicitly
        let short_turns_scribble = horizontal_scribble(75.0, 165.0, 40.0, 60.0, 4);
        assert!(
            !evaluate_scribble(
                &short_turns_scribble,
                true,
                &edge_scene,
                ScribbleConfig::default()
            )
            .is_scribble
        );
        let three_turn_cfg = ScribbleConfig {
            min_turns: 3,
            ..ScribbleConfig::default()
        };
        let three_turn_dec =
            evaluate_scribble(&short_turns_scribble, true, &edge_scene, three_turn_cfg);
        assert!(
            three_turn_dec.is_scribble,
            "3-turn custom config metrics={:?}",
            three_turn_dec.metrics
        );

        // Fallback query without `stroke_bounding_box` implementation (`None`)
        let scribble_over = horizontal_scribble(75.0, 165.0, 40.0, 60.0, 6);
        let fallback_dec = evaluate_scribble(
            &scribble_over,
            true,
            &NoBboxQuery(&edge_scene),
            ScribbleConfig::default(),
        );
        assert!(fallback_dec.is_scribble);
        assert_eq!(fallback_dec.target_stroke_ids, vec![88]);
        assert!(fallback_dec.metrics.bounding_envelope_overlap_ratio >= 0.35);
    }

    #[test]
    fn single_pass_grazed_neighbor_is_not_erased() {
        let mut scene = PolylineInkScene::new();
        let target = synthetic_word_strokes(10.0, 90.0, 40.0, 60.0);
        let neighbor = sample_polyline(&[[10.0, 63.0], [90.0, 63.0]], 16, 4_167);
        scene.add_stroke(1, true, &target);
        scene.add_stroke(2, true, &neighbor);

        // Only the final bottom pass reaches y=61 (grazing neighbor at y=63 once)
        let scribble = horizontal_scribble(5.0, 95.0, 40.0, 61.0, 6);
        let dec = evaluate_scribble(&scribble, true, &scene, ScribbleConfig::default());
        assert!(dec.is_scribble);
        assert_eq!(dec.target_stroke_ids, vec![1]);
    }

    #[test]
    fn brush_eligibility_and_protected_targets() {
        assert!(ScribbleDetector::is_brush_eligible(
            &BrushDescriptor::preset(BrushKind::Fountain)
        ));
        assert!(ScribbleDetector::is_brush_eligible(
            &BrushDescriptor::preset(BrushKind::Flow)
        ));
        assert!(ScribbleDetector::is_brush_eligible(
            &BrushDescriptor::preset(BrushKind::Ballpoint)
        ));
        assert!(ScribbleDetector::is_brush_eligible(
            &BrushDescriptor::preset(BrushKind::ItalicCalligraphy)
        ));
        assert!(ScribbleDetector::is_brush_eligible(
            &BrushDescriptor::preset(BrushKind::GraphitePencil)
        ));
        assert!(!ScribbleDetector::is_brush_eligible(
            &BrushDescriptor::preset(BrushKind::Highlighter)
        ));
        assert!(!ScribbleDetector::is_brush_eligible(
            &BrushDescriptor::preset(BrushKind::MaskingTape)
        ));
        assert!(!ScribbleDetector::is_brush_eligible(
            &BrushDescriptor::preset(BrushKind::LaserPointer)
        ));

        // Protected highlighter/tape strokes in scene are never erased
        let mut scene = PolylineInkScene::new();
        let word = synthetic_word_strokes(10.0, 90.0, 40.0, 60.0);
        scene.add_stroke_for_brush(50, &BrushDescriptor::preset(BrushKind::Highlighter), &word);
        scene.add_stroke_for_brush(51, &BrushDescriptor::preset(BrushKind::MaskingTape), &word);
        let scribble = horizontal_scribble(5.0, 95.0, 40.0, 60.0, 6);

        let detector = ScribbleDetector::with_defaults();
        let dec = detector.evaluate_for_brush(
            &scribble,
            &BrushDescriptor::preset(BrushKind::Fountain),
            &scene,
        );
        assert!(!dec.is_scribble);
        assert_eq!(dec.target_stroke_ids, Vec::<u64>::new());

        // Highlighter candidate never triggers even over erasable ink
        scene.add_stroke_for_brush(52, &BrushDescriptor::preset(BrushKind::Fountain), &word);
        let hl_dec = detector.evaluate_for_brush(
            &scribble,
            &BrushDescriptor::preset(BrushKind::Highlighter),
            &scene,
        );
        assert!(!hl_dec.is_scribble);
    }

    #[test]
    fn duration_length_nan_and_config_sanitization_guards() {
        let mut scene = PolylineInkScene::new();
        let word = synthetic_word_strokes(10.0, 90.0, 40.0, 60.0);
        scene.add_stroke(1, true, &word);

        // Duration overflow > 3.5s
        let mut slow = horizontal_scribble(5.0, 95.0, 40.0, 60.0, 6);
        for p in &mut slow {
            p.dt_micros = u32::MAX;
        }
        assert!(!evaluate_scribble(&slow, true, &scene, ScribbleConfig::default()).is_scribble);

        // Short stroke < 45 pt
        let short = horizontal_scribble(10.0, 15.0, 48.0, 52.0, 6);
        assert!(!evaluate_scribble(&short, true, &scene, ScribbleConfig::default()).is_scribble);

        // NaN / Inf coordinates
        let nan_pts = vec![pt(f32::NAN, f32::INFINITY, 4_167); 20];
        let nan_dec = evaluate_scribble(&nan_pts, true, &scene, ScribbleConfig::default());
        assert!(!nan_dec.is_scribble);
        assert!(nan_dec.metrics.ink_hit_ratio.is_finite());
        assert!(nan_dec.metrics.along_one_line_ratio.is_finite());
        assert!(nan_dec.metrics.progression_ratio.is_finite());
        assert!(nan_dec.metrics.bounding_envelope_overlap_ratio.is_finite());

        // NaN config sanitizes cleanly back to defaults
        let dirty_cfg = ScribbleConfig {
            min_turns: 0,
            min_turn_reach_pt: f64::NAN,
            min_ink_pass_ratio: f64::NEG_INFINITY,
            min_reversal_angle_deg: f64::NAN,
            max_progression_ratio: f64::INFINITY,
            max_stroke_duration_s: -1.0,
            min_bbox_overlap_ratio: f64::NAN,
        };
        let clean = dirty_cfg.sanitized();
        assert_eq!(clean.min_turns, 1);
        assert_eq!(clean.min_turn_reach_pt, DEFAULT_MIN_TURN_REACH_PT);
        assert_eq!(clean.min_ink_pass_ratio, DEFAULT_MIN_INK_PASS_RATIO);
        assert_eq!(clean.min_reversal_angle_deg, DEFAULT_MIN_REVERSAL_ANGLE_DEG);
        assert_eq!(clean.max_progression_ratio, DEFAULT_MAX_PROGRESSION_RATIO);
        assert_eq!(clean.max_stroke_duration_s, DEFAULT_MAX_STROKE_DURATION_S);
        assert_eq!(clean.min_bbox_overlap_ratio, DEFAULT_MIN_BBOX_OVERLAP_RATIO);
    }

    #[test]
    fn zero_ms_latency_sla_150_points() {
        let mut scene = PolylineInkScene::new();
        let word = synthetic_word_strokes(10.0, 90.0, 40.0, 60.0);
        scene.add_stroke(1, true, &word);

        let verts: [[f32; 2]; 7] = [
            [5.0, 40.0],
            [95.0, 43.3],
            [5.0, 46.6],
            [95.0, 50.0],
            [5.0, 53.3],
            [95.0, 56.6],
            [5.0, 60.0],
        ];
        let pts_150 = sample_polyline(&verts, 25, 4_167);
        assert!(pts_150.len() >= 150);

        let detector = ScribbleDetector::with_defaults();
        let warm = detector.evaluate(&pts_150, true, &scene);
        assert!(warm.is_scribble, "metrics={:?}", warm.metrics);

        let iters = 200u32;
        let start = Instant::now();
        for _ in 0..iters {
            let dec = detector.evaluate(&pts_150, true, &scene);
            assert!(dec.is_scribble);
        }
        let avg_us = start.elapsed().as_secs_f64() * 1_000_000.0 / f64::from(iters);
        assert!(
            avg_us < 200.0,
            "150-point scribble evaluation exceeded 200 us SLA: {avg_us:.2} us"
        );
    }
}
