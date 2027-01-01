//! Zero-ML pure geometric automatic shape recognition (`DrawnShape`), hold-still detection,
//! live anchor editing, and Undo-ready stroke replacement (`T-009`).
//!
//! Matches `docs/specs/02_brushes_geometry_and_sandbox.md` (`T-009`) and
//! `.agents/rules/architecture.md` (0 B embedded ML weights, `< 0.5 ms` pure geometry,
//! zero `[]` indexing, zero `.unwrap()`/`.expect()`, zero `panic!`).

use core::f64::consts::{FRAC_PI_2, PI, TAU};

use ink_contracts::StrokePoint;

use crate::scatter::{det_atan2_f64, det_cos_f64, det_hypot_f64, det_sin_f64};

/// Fixed uniform arc-length resampling resolution kept entirely on the stack.
const RESAMPLE_LEN: usize = 64;

/// Minimum raw stroke sample count required before geometric recognition runs.
const MIN_INPUT_POINTS: usize = 4;

/// Minimum total stroke arc length in page points (`16.0 pt`); rejects dots and commas.
const MIN_STROKE_LENGTH_PT: f64 = 16.0;

/// Minimum bounding-box diagonal in page points required for non-degenerate geometry.
const MIN_BBOX_DIAG_PT: f64 = 4.0;

/// Minimum geometric fit confidence accepted by [`recognize_shape`].
const MIN_CONFIDENCE: f32 = 0.72;

/// Fallback stroke width in points when input widths are missing or non-finite.
const DEFAULT_STROKE_WIDTH_PT: f32 = 2.0;

/// Number of sampled contour segments emitted for smooth closed primitives (`Circle`, `Ellipse`, `Heart`).
const SMOOTH_CLOSED_SAMPLES: usize = 64;

/// Number of resampled segments at each end of a closed contour searched for a seam crossing.
const SEAM_SEARCH_LEN: usize = 9;

/// Distance in page points between a polygon corner and its [`RecognizedShape::render_points`]
/// guard points.
const CORNER_GUARD_PT: f64 = 0.25;

/// Minimum drag extent in page points accepted by [`shape_from_drag`]; rejects accidental taps.
const MIN_DRAG_EXTENT_PT: f64 = 4.0;

/// Golden-ratio inner/outer radius factor for an idealized 5-pointed pentagram (`sin(18°) / sin(54°)`).
const PENTAGRAM_INNER_RATIO: f64 = 0.381_966_011_250_105_1;

/// Half-angle of ideal symmetrical arrowhead wings (`30°` in radians).
const ARROW_WING_ANGLE_RAD: f64 = PI / 6.0;

/// Recognized geometric primitive classification produced by [`recognize_shape`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ShapeKind {
    /// Straight line segment, optionally snapped to angle multiples or grid intersections.
    Line,
    /// Single-stroke arrow consisting of a straight shaft and symmetrical arrowhead wings.
    Arrow,
    /// Open circular arc spanning between `35°` and `305°`.
    Arc,
    /// Closed circular loop.
    Circle,
    /// Closed elliptical loop with distinct major and minor semi-axes.
    Ellipse,
    /// Closed 3-vertex polygon.
    Triangle,
    /// Closed 4-vertex right-angled polygon with near-equal side lengths.
    Square,
    /// Closed 4-vertex right-angled polygon with unequal side lengths.
    Rectangle,
    /// Closed 4-vertex general convex polygon.
    Quadrilateral,
    /// Closed 5-vertex convex polygon.
    Pentagon,
    /// Closed 6-vertex convex polygon.
    Hexagon,
    /// Closed 5-pointed star (10 alternating outer/inner vertices or 5-crossing pentagram).
    Star,
    /// Closed heart curve with a pronounced top concave cleft and bottom apex.
    Heart,
}

/// Semantic role of a draggable [`ShapeAnchor`] handle on a [`RecognizedShape`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum AnchorKind {
    /// Polygon vertex or open-curve endpoint.
    Vertex,
    /// Center handle translating a circle, ellipse, star, or heart.
    Center,
    /// Radial or semi-axis handle resizing/rotating a circle, ellipse, star, or heart.
    RadiusHandle,
    /// Mid-arc control handle adjusting circular arc curvature.
    ArcControl,
    /// Arrowhead tip handle controlling shaft orientation, length, and arrowhead placement.
    ArrowTip,
}

/// Interactive handle point on a [`RecognizedShape`] dragged via [`rebuild_shape_from_anchor`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ShapeAnchor {
    /// Stable identifier of this anchor within [`RecognizedShape::anchors`].
    pub id: u8,
    /// Position in page points `[x, y]`.
    pub pos: [f32; 2],
    /// Semantic behavior of this anchor when dragged.
    pub kind: AnchorKind,
}

/// Output of [`recognize_shape`] and [`rebuild_shape_from_anchor`].
#[derive(Clone, Debug, PartialEq)]
pub struct RecognizedShape {
    /// Classified geometric shape kind.
    pub kind: ShapeKind,
    /// Geometric fit confidence in `[0.0, 1.0]` (`>= 0.72` for accepted recognitions).
    pub confidence: f32,
    /// Whether the recognized contour forms a closed loop.
    pub is_closed: bool,
    /// Ideal geometric stroke polyline preserving the original stroke's median width.
    pub snapped_points: Vec<StrokePoint>,
    /// Draggable control anchors for live or post-snap shape editing.
    pub anchors: Vec<ShapeAnchor>,
    /// Closed polygon outline suitable for auto-fill rendering (`Some` for closed shapes).
    pub fill_polygon: Option<Vec<[f32; 2]>>,
}

impl RecognizedShape {
    /// Returns [`Self::snapped_points`] with guard points inserted next to every corner, ready
    /// for [`crate::BrushEngine::render_persisted_stroke`].
    ///
    /// Ribbon brushes fit a Catmull-Rom centerline through their input. Passing the bare vertices
    /// of a polygon makes that curve bulge outwards between corners, so a square renders as a
    /// pillow. The guard points confine the turn to [`CORNER_GUARD_PT`] around each vertex and
    /// keep the edges straight. Smooth shapes are returned unchanged.
    #[must_use]
    pub fn render_points(&self) -> Vec<StrokePoint> {
        if matches!(
            self.kind,
            ShapeKind::Arc | ShapeKind::Circle | ShapeKind::Ellipse | ShapeKind::Heart
        ) {
            return self.snapped_points.clone();
        }
        let mut out = Vec::with_capacity(self.snapped_points.len() * 3);
        for pair in self.snapped_points.windows(2) {
            let [a, b] = pair else { continue };
            let from = Vec2::new(f64::from(a.x), f64::from(a.y));
            let to = Vec2::new(f64::from(b.x), f64::from(b.y));
            let len = from.dist(to);
            out.push(*a);
            if len > 1e-6 && len.is_finite() {
                let step = to.sub(from).scale(CORNER_GUARD_PT.min(0.25 * len) / len);
                out.push(stroke_point(from.add(step), a.width));
                out.push(stroke_point(to.sub(step), b.width));
            }
        }
        out.extend(self.snapped_points.last().copied());
        out
    }
}

/// Atomic Undo-ready payload replacing a raw hand-drawn stroke with a [`RecognizedShape`].
///
/// Integrates with Dev B's `T-026` `UndoManager` so raw hand-drawn strokes and snapped shapes
/// toggle losslessly in a single atomic Undo/Redo transaction.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplaceStrokeWithShape {
    /// Identifier of the original raw hand-drawn stroke (`16`-byte UUID/ULID).
    pub original_stroke_id: [u8; 16],
    /// Identifier of the replacement snapped shape stroke (`16`-byte UUID/ULID).
    pub replacement_stroke_id: [u8; 16],
    /// Exact original raw stroke points retained for lossless Undo restoration.
    pub original_points: Vec<StrokePoint>,
    /// Recognized ideal geometric shape and its replacement [`StrokePoint`] contour.
    pub shape: RecognizedShape,
}

impl ReplaceStrokeWithShape {
    /// Constructs a new [`ReplaceStrokeWithShape`] atomic Undo payload.
    #[must_use]
    pub fn new(
        original_stroke_id: [u8; 16],
        replacement_stroke_id: [u8; 16],
        original_points: Vec<StrokePoint>,
        shape: RecognizedShape,
    ) -> Self {
        Self {
            original_stroke_id,
            replacement_stroke_id,
            original_points,
            shape,
        }
    }

    /// Returns the replacement snapped geometric stroke points.
    #[must_use]
    pub fn replacement_points(&self) -> &[StrokePoint] {
        &self.shape.snapped_points
    }

    /// Computes the combined finite dirty bounding box `[min_x, min_y, max_x, max_y]` in page
    /// points covering both [`Self::original_points`] and [`RecognizedShape::snapped_points`],
    /// padded by each point's stroke half-width. Returns `None` if no finite points exist.
    #[must_use]
    pub fn dirty_bounds_pt(&self) -> Option<[f32; 4]> {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut found = false;

        let mut include_stroke_pt = |pt: &StrokePoint| {
            if !pt.x.is_finite() || !pt.y.is_finite() {
                return;
            }
            let half_w = if pt.width.is_finite() && pt.width > 0.0 {
                0.5 * pt.width
            } else {
                0.0
            };
            min_x = min_x.min(pt.x - half_w);
            min_y = min_y.min(pt.y - half_w);
            max_x = max_x.max(pt.x + half_w);
            max_y = max_y.max(pt.y + half_w);
            found = true;
        };

        for pt in &self.original_points {
            include_stroke_pt(pt);
        }
        for pt in &self.shape.snapped_points {
            include_stroke_pt(pt);
        }
        if let Some(fill) = &self.shape.fill_polygon {
            for pos in fill {
                let Some(&fx) = pos.first() else {
                    continue;
                };
                let Some(&fy) = pos.get(1) else {
                    continue;
                };
                if fx.is_finite() && fy.is_finite() {
                    min_x = min_x.min(fx);
                    min_y = min_y.min(fy);
                    max_x = max_x.max(fx);
                    max_y = max_y.max(fy);
                    found = true;
                }
            }
        }

        if found && min_x.is_finite() && min_y.is_finite() && max_x.is_finite() && max_y.is_finite()
        {
            Some([min_x, min_y, max_x, max_y])
        } else {
            None
        }
    }
}

/// Configuration thresholds for [`HoldStillDetector`] (*hold-to-snap*).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct HoldDetectorConfig {
    /// Continuous stillness duration in seconds required to trigger (default: `0.450` s).
    pub hold_duration_s: f64,
    /// Maximum allowed screen-space drift in points from the hold anchor (default: `4.0` pt).
    pub max_drift_screen_pt: f64,
    /// Maximum allowed stylus speed in screen points per second (default: `18.0` pt/s).
    pub max_speed_screen_pts: f64,
    /// Minimum stroke arc length in points required before hold can trigger (default: `16.0` pt).
    pub min_stroke_length_pt: f64,
}

impl Default for HoldDetectorConfig {
    fn default() -> Self {
        Self {
            hold_duration_s: 0.450,
            max_drift_screen_pt: 4.0,
            max_speed_screen_pts: 18.0,
            min_stroke_length_pt: MIN_STROKE_LENGTH_PT,
        }
    }
}

/// Stateful stylus stillness detector triggering *hold-to-snap* shape recognition.
#[derive(Clone, Debug, PartialEq)]
pub struct HoldStillDetector {
    cfg: HoldDetectorConfig,
    anchor_pos: Option<[f64; 2]>,
    still_since_s: Option<f64>,
    triggered: bool,
}

impl HoldStillDetector {
    /// Creates a new [`HoldStillDetector`] with the given [`HoldDetectorConfig`].
    #[must_use]
    pub fn new(cfg: HoldDetectorConfig) -> Self {
        Self {
            cfg,
            anchor_pos: None,
            still_since_s: None,
            triggered: false,
        }
    }

    /// Resets the detector timer, anchor position, and triggered state for the next stroke.
    pub fn reset(&mut self) {
        self.anchor_pos = None;
        self.still_since_s = None;
        self.triggered = false;
    }

    /// Returns whether the hold-still condition has triggered since the last [`Self::reset`].
    #[must_use]
    pub fn is_triggered(&self) -> bool {
        self.triggered
    }

    /// Updates stillness state on each touch or display-link tick, returning `true` once the
    /// stylus has stayed within drift and speed limits for `hold_duration_s` on a stroke at least
    /// `min_stroke_length_pt` long.
    pub fn update(
        &mut self,
        screen_pos: [f64; 2],
        speed_pts: f64,
        now_s: f64,
        total_len_pt: f64,
    ) -> bool {
        let Some(&px) = screen_pos.first() else {
            return false;
        };
        let Some(&py) = screen_pos.get(1) else {
            return false;
        };
        if !px.is_finite()
            || !py.is_finite()
            || !speed_pts.is_finite()
            || !now_s.is_finite()
            || !total_len_pt.is_finite()
            || !self.cfg.hold_duration_s.is_finite()
            || !self.cfg.max_drift_screen_pt.is_finite()
            || !self.cfg.max_speed_screen_pts.is_finite()
            || !self.cfg.min_stroke_length_pt.is_finite()
            || self.cfg.hold_duration_s < 0.0
            || self.cfg.max_drift_screen_pt <= 0.0
            || self.cfg.max_speed_screen_pts <= 0.0
        {
            self.anchor_pos = None;
            self.still_since_s = None;
            return false;
        }

        if self.triggered {
            return true;
        }

        if total_len_pt < self.cfg.min_stroke_length_pt
            || speed_pts.abs() >= self.cfg.max_speed_screen_pts
        {
            self.anchor_pos = None;
            self.still_since_s = None;
            return false;
        }

        if let (Some(anchor), Some(since_s)) = (self.anchor_pos, self.still_since_s) {
            let ax = anchor.first().copied().unwrap_or(px);
            let ay = anchor.get(1).copied().unwrap_or(py);
            let drift = det_hypot_f64(px - ax, py - ay);
            if drift >= self.cfg.max_drift_screen_pt || now_s < since_s {
                self.anchor_pos = Some([px, py]);
                self.still_since_s = Some(now_s);
                false
            } else if now_s - since_s >= self.cfg.hold_duration_s {
                self.triggered = true;
                true
            } else {
                false
            }
        } else {
            self.anchor_pos = Some([px, py]);
            self.still_since_s = Some(now_s);
            if self.cfg.hold_duration_s <= 0.0 {
                self.triggered = true;
                true
            } else {
                false
            }
        }
    }
}

/// Tunable angle/grid snapping and recognition options for [`recognize_shape`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ShapeRecognizerOptions {
    /// Angle snapping increment in degrees (default: `15.0°`; `<= 0.0` disables angle snap).
    pub snap_angles_deg: f64,
    /// Maximum angular deviation in degrees from a snap multiple to snap (default: `6.0°`).
    pub snap_angle_tol_deg: f64,
    /// Optional grid spacing in page points for snapping vertices/endpoints (default: `None`).
    pub grid_spacing_pt: Option<f64>,
    /// Whether to recognize [`ShapeKind::Star`] and [`ShapeKind::Heart`] (default: `true`).
    pub allow_heart_and_star: bool,
}

impl Default for ShapeRecognizerOptions {
    fn default() -> Self {
        Self {
            snap_angles_deg: 15.0,
            snap_angle_tol_deg: 6.0,
            grid_spacing_pt: None,
            allow_heart_and_star: true,
        }
    }
}

// ============================================================================
// Internal Pure-Geometry Helpers (Zero Indexing, Zero Panic, Stack-Allocated)
// ============================================================================

#[derive(Copy, Clone, Debug, Default, PartialEq)]
struct Vec2 {
    x: f64,
    y: f64,
}

impl Vec2 {
    #[inline]
    const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    #[inline]
    fn from_f32(pos: [f32; 2]) -> Option<Self> {
        let x = f64::from(*pos.first()?);
        let y = f64::from(*pos.get(1)?);
        if x.is_finite() && y.is_finite() {
            Some(Self { x, y })
        } else {
            None
        }
    }

    #[inline]
    fn to_f32(self) -> [f32; 2] {
        [self.x as f32, self.y as f32]
    }

    #[inline]
    fn add(self, other: Self) -> Self {
        Self::new(self.x + other.x, self.y + other.y)
    }

    #[inline]
    fn sub(self, other: Self) -> Self {
        Self::new(self.x - other.x, self.y - other.y)
    }

    #[inline]
    fn scale(self, s: f64) -> Self {
        Self::new(self.x * s, self.y * s)
    }

    #[inline]
    fn dot(self, other: Self) -> f64 {
        self.x * other.x + self.y * other.y
    }

    #[inline]
    fn cross(self, other: Self) -> f64 {
        self.x * other.y - self.y * other.x
    }

    #[inline]
    fn len(self) -> f64 {
        det_hypot_f64(self.x, self.y)
    }

    #[inline]
    fn dist(self, other: Self) -> f64 {
        det_hypot_f64(self.x - other.x, self.y - other.y)
    }

    #[inline]
    fn normalized(self) -> Option<Self> {
        let l = self.len();
        if l > 1e-9 && l.is_finite() {
            Some(self.scale(1.0 / l))
        } else {
            None
        }
    }

    #[inline]
    fn perp(self) -> Self {
        Self::new(-self.y, self.x)
    }

    #[inline]
    fn rotate(self, rad: f64) -> Self {
        let c = det_cos_f64(rad);
        let s = det_sin_f64(rad);
        Self::new(self.x * c - self.y * s, self.x * s + self.y * c)
    }
}

#[inline]
fn pt_at(pts: &[Vec2], idx: usize) -> Vec2 {
    pts.get(idx).copied().unwrap_or_default()
}

#[inline]
fn set_pt(pts: &mut [Vec2], idx: usize, val: Vec2) {
    if let Some(slot) = pts.get_mut(idx) {
        *slot = val;
    }
}

#[inline]
fn get_f64(slice: &[f64], idx: usize) -> f64 {
    slice.get(idx).copied().unwrap_or(0.0)
}

#[inline]
fn set_f64(slice: &mut [f64], idx: usize, val: f64) {
    if let Some(slot) = slice.get_mut(idx) {
        *slot = val;
    }
}

#[inline]
fn stroke_point(pos: Vec2, width: f32) -> StrokePoint {
    StrokePoint {
        x: pos.x as f32,
        y: pos.y as f32,
        width,
        force: 0.5,
        tilt_packed: 0,
        dt_micros: 0,
    }
}

#[inline]
fn wrap_pi(mut angle: f64) -> f64 {
    while angle > PI {
        angle -= TAU;
    }
    while angle <= -PI {
        angle += TAU;
    }
    angle
}

#[inline]
fn snap_angle_rad(theta: f64, opts: ShapeRecognizerOptions) -> f64 {
    if !theta.is_finite()
        || !opts.snap_angles_deg.is_finite()
        || !opts.snap_angle_tol_deg.is_finite()
        || opts.snap_angles_deg <= 0.0
        || opts.snap_angle_tol_deg <= 0.0
    {
        return theta;
    }
    let step = opts.snap_angles_deg.to_radians();
    let tol = opts.snap_angle_tol_deg.to_radians();
    if step <= 1e-9 {
        return theta;
    }
    let nearest = (theta / step).round() * step;
    if (theta - nearest).abs() <= tol {
        nearest
    } else {
        theta
    }
}

#[inline]
fn snap_to_grid(pos: Vec2, grid: Option<f64>) -> Vec2 {
    match grid {
        Some(spacing) if spacing.is_finite() && spacing > 1e-6 => Vec2::new(
            (pos.x / spacing).round() * spacing,
            (pos.y / spacing).round() * spacing,
        ),
        _ => pos,
    }
}

fn median_width(points: &[StrokePoint]) -> f32 {
    let mut sample = [0.0_f32; RESAMPLE_LEN];
    let mut count = 0_usize;
    let step = (points.len() / RESAMPLE_LEN).max(1);
    let mut idx = 0_usize;
    while idx < points.len() && count < RESAMPLE_LEN {
        if let Some(pt) = points.get(idx) {
            if pt.width.is_finite() && pt.width > 0.0 {
                if let Some(slot) = sample.get_mut(count) {
                    *slot = pt.width;
                    count += 1;
                }
            }
        }
        idx += step;
    }
    if count == 0 {
        return DEFAULT_STROKE_WIDTH_PT;
    }
    if let Some(valid) = sample.get_mut(..count) {
        valid.sort_by(f32::total_cmp);
        let mid = count / 2;
        if count % 2 == 1 {
            valid.get(mid).copied().unwrap_or(DEFAULT_STROKE_WIDTH_PT)
        } else {
            let a = valid
                .get(mid.saturating_sub(1))
                .copied()
                .unwrap_or(DEFAULT_STROKE_WIDTH_PT);
            let b = valid.get(mid).copied().unwrap_or(a);
            f32::midpoint(a, b)
        }
    } else {
        DEFAULT_STROKE_WIDTH_PT
    }
}

#[derive(Copy, Clone, Debug)]
struct BBox {
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
}

impl BBox {
    fn from_points(pts: &[Vec2]) -> Option<Self> {
        let first = *pts.first()?;
        let mut bbox = Self {
            min_x: first.x,
            min_y: first.y,
            max_x: first.x,
            max_y: first.y,
        };
        for &p in pts {
            bbox.min_x = bbox.min_x.min(p.x);
            bbox.min_y = bbox.min_y.min(p.y);
            bbox.max_x = bbox.max_x.max(p.x);
            bbox.max_y = bbox.max_y.max(p.y);
        }
        Some(bbox)
    }

    #[inline]
    fn width(&self) -> f64 {
        (self.max_x - self.min_x).max(0.0)
    }

    #[inline]
    fn height(&self) -> f64 {
        (self.max_y - self.min_y).max(0.0)
    }

    #[inline]
    fn diag(&self) -> f64 {
        det_hypot_f64(self.width(), self.height())
    }
}

fn validate_and_resample(points: &[StrokePoint]) -> Option<([Vec2; RESAMPLE_LEN], f64, BBox, f32)> {
    if points.len() < MIN_INPUT_POINTS {
        return None;
    }

    let mut total_len = 0.0_f64;
    let first = points.first()?;
    let fx = f64::from(first.x);
    let fy = f64::from(first.y);
    if !fx.is_finite() || !fy.is_finite() {
        return None;
    }
    let mut prev = Vec2::new(fx, fy);
    let mut bbox = BBox {
        min_x: fx,
        min_y: fy,
        max_x: fx,
        max_y: fy,
    };

    for pt in points.iter().skip(1) {
        let px = f64::from(pt.x);
        let py = f64::from(pt.y);
        if !px.is_finite() || !py.is_finite() {
            return None;
        }
        let cur = Vec2::new(px, py);
        total_len += prev.dist(cur);
        bbox.min_x = bbox.min_x.min(px);
        bbox.min_y = bbox.min_y.min(py);
        bbox.max_x = bbox.max_x.max(px);
        bbox.max_y = bbox.max_y.max(py);
        prev = cur;
    }

    let diag = bbox.diag();
    if !total_len.is_finite()
        || total_len < MIN_STROKE_LENGTH_PT
        || !diag.is_finite()
        || diag < MIN_BBOX_DIAG_PT
    {
        return None;
    }

    let mut out = [Vec2::default(); RESAMPLE_LEN];
    set_pt(&mut out, 0, Vec2::new(fx, fy));
    set_pt(&mut out, RESAMPLE_LEN - 1, prev);

    let step = total_len / ((RESAMPLE_LEN - 1) as f64);
    let mut target_idx = 1_usize;
    let mut target_dist = step;
    let mut accum = 0.0_f64;
    let mut seg_start = Vec2::new(fx, fy);

    for pt in points.iter().skip(1) {
        let seg_end = Vec2::new(f64::from(pt.x), f64::from(pt.y));
        let seg_len = seg_start.dist(seg_end);
        if seg_len > 1e-12 {
            while target_idx < RESAMPLE_LEN - 1 && accum + seg_len >= target_dist {
                let frac = ((target_dist - accum) / seg_len).clamp(0.0, 1.0);
                let interp = Vec2::new(
                    seg_start.x + (seg_end.x - seg_start.x) * frac,
                    seg_start.y + (seg_end.y - seg_start.y) * frac,
                );
                set_pt(&mut out, target_idx, interp);
                target_idx += 1;
                target_dist = (target_idx as f64) * step;
            }
            accum += seg_len;
        }
        seg_start = seg_end;
    }

    while target_idx < RESAMPLE_LEN - 1 {
        set_pt(&mut out, target_idx, prev);
        target_idx += 1;
    }

    Some((out, total_len, bbox, median_width(points)))
}

fn resample_vec2_slice(src: &[Vec2]) -> [Vec2; RESAMPLE_LEN] {
    let mut out = [Vec2::default(); RESAMPLE_LEN];
    let Some(&first) = src.first() else {
        return out;
    };
    let last = src.last().copied().unwrap_or(first);
    if src.len() < 2 {
        out.fill(first);
        return out;
    }
    let mut total = 0.0_f64;
    for pair in src.windows(2) {
        total += pt_at(pair, 0).dist(pt_at(pair, 1));
    }
    if total <= 1e-9 {
        out.fill(first);
        return out;
    }
    set_pt(&mut out, 0, first);
    set_pt(&mut out, RESAMPLE_LEN - 1, last);
    let step = total / ((RESAMPLE_LEN - 1) as f64);
    let mut target_idx = 1_usize;
    let mut target_dist = step;
    let mut accum = 0.0_f64;
    for pair in src.windows(2) {
        let a = pt_at(pair, 0);
        let b = pt_at(pair, 1);
        let seg_len = a.dist(b);
        if seg_len > 1e-12 {
            while target_idx < RESAMPLE_LEN - 1 && accum + seg_len >= target_dist {
                let frac = ((target_dist - accum) / seg_len).clamp(0.0, 1.0);
                set_pt(
                    &mut out,
                    target_idx,
                    Vec2::new(a.x + (b.x - a.x) * frac, a.y + (b.y - a.y) * frac),
                );
                target_idx += 1;
                target_dist = (target_idx as f64) * step;
            }
            accum += seg_len;
        }
    }
    while target_idx < RESAMPLE_LEN - 1 {
        set_pt(&mut out, target_idx, last);
        target_idx += 1;
    }
    out
}

fn smooth_open(pts: &[Vec2; RESAMPLE_LEN]) -> [Vec2; RESAMPLE_LEN] {
    let mut out = *pts;
    for i in 1..(RESAMPLE_LEN - 1) {
        let prev = pt_at(pts, i - 1);
        let cur = pt_at(pts, i);
        let next = pt_at(pts, i + 1);
        set_pt(
            &mut out,
            i,
            Vec2::new(
                0.25 * prev.x + 0.5 * cur.x + 0.25 * next.x,
                0.25 * prev.y + 0.5 * cur.y + 0.25 * next.y,
            ),
        );
    }
    out
}

fn smooth_closed(pts: &[Vec2; RESAMPLE_LEN]) -> [Vec2; RESAMPLE_LEN] {
    let n = RESAMPLE_LEN - 1;
    let mut out = *pts;
    for i in 0..n {
        let prev = pt_at(pts, (i + n - 1) % n);
        let cur = pt_at(pts, i);
        let next = pt_at(pts, (i + 1) % n);
        set_pt(
            &mut out,
            i,
            Vec2::new(
                0.25 * prev.x + 0.5 * cur.x + 0.25 * next.x,
                0.25 * prev.y + 0.5 * cur.y + 0.25 * next.y,
            ),
        );
    }
    let first_pt = pt_at(&out, 0);
    set_pt(&mut out, n, first_pt);
    out
}

#[inline]
fn polyline_len_strided(pts: &[Vec2], stride: usize) -> f64 {
    let n = pts.len();
    if n < 2 {
        return 0.0;
    }
    let step = stride.max(1);
    let mut len = 0.0_f64;
    let mut idx = 0_usize;
    while idx + step < n {
        len += pt_at(pts, idx).dist(pt_at(pts, idx + step));
        idx += step;
    }
    if idx < n - 1 {
        len += pt_at(pts, idx).dist(pt_at(pts, n - 1));
    }
    len
}

#[inline]
fn point_to_segment_dist(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let ab = b.sub(a);
    let len_sq = ab.dot(ab);
    if len_sq <= 1e-18 {
        return p.dist(a);
    }
    let t = (p.sub(a).dot(ab) / len_sq).clamp(0.0, 1.0);
    let proj = Vec2::new(a.x + ab.x * t, a.y + ab.y * t);
    p.dist(proj)
}

fn signed_polygon_area(pts: &[Vec2]) -> f64 {
    let n = pts.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0_f64;
    for i in 0..n {
        let a = pt_at(pts, i);
        let b = pt_at(pts, (i + 1) % n);
        sum += a.cross(b);
    }
    0.5 * sum
}

fn centroid_of(pts: &[Vec2]) -> Vec2 {
    if pts.is_empty() {
        return Vec2::default();
    }
    let mut sx = 0.0_f64;
    let mut sy = 0.0_f64;
    for &p in pts {
        sx += p.x;
        sy += p.y;
    }
    let inv = 1.0 / (pts.len() as f64);
    Vec2::new(sx * inv, sy * inv)
}

fn segments_proper_intersect(a1: Vec2, a2: Vec2, b1: Vec2, b2: Vec2) -> Option<Vec2> {
    let r = a2.sub(a1);
    let s = b2.sub(b1);
    let denom = r.cross(s);
    if denom.abs() <= 1e-12 {
        return None;
    }
    let diff = b1.sub(a1);
    let t = diff.cross(s) / denom;
    let u = diff.cross(r) / denom;
    if t > 0.02 && t < 0.98 && u > 0.02 && u < 0.98 {
        Some(a1.add(r.scale(t)))
    } else {
        None
    }
}

/// Repairs the seam of a hand-drawn closed contour whose ends overlap or do not quite meet.
///
/// Ends that cross near the seam are cut at the crossing. Any remaining gap is distributed
/// linearly along the whole contour, which moves each point by at most half the gap. Without this,
/// an overshoot counts as a self-crossing and a gap reads as an extra short polygon side.
fn close_seam(pts: &[Vec2; RESAMPLE_LEN]) -> [Vec2; RESAMPLE_LEN] {
    let mut out = *pts;
    'search: for head in 0..SEAM_SEARCH_LEN {
        for tail in ((RESAMPLE_LEN - 1 - SEAM_SEARCH_LEN)..(RESAMPLE_LEN - 1)).rev() {
            let hit = segments_proper_intersect(
                pt_at(pts, head),
                pt_at(pts, head + 1),
                pt_at(pts, tail),
                pt_at(pts, tail + 1),
            );
            if let Some(hit) = hit {
                let mut trimmed = *pts;
                set_pt(&mut trimmed, head, hit);
                set_pt(&mut trimmed, tail + 1, hit);
                if let Some(slice) = trimmed.get(head..=(tail + 1)) {
                    out = resample_vec2_slice(slice);
                }
                break 'search;
            }
        }
    }
    let gap = pt_at(&out, RESAMPLE_LEN - 1).sub(pt_at(&out, 0));
    for (i, p) in out.iter_mut().enumerate() {
        let t = (i as f64) / ((RESAMPLE_LEN - 1) as f64);
        *p = p.sub(gap.scale(t - 0.5));
    }
    out
}

fn classify_closed_and_trim(
    pts: &[Vec2; RESAMPLE_LEN],
    total_len: f64,
    bbox: BBox,
) -> (bool, [Vec2; RESAMPLE_LEN]) {
    let diag = bbox.diag();
    let d_end = pt_at(pts, 0).dist(pt_at(pts, RESAMPLE_LEN - 1));
    let close_tol = 18.0_f64.max(0.22 * diag);
    let area = signed_polygon_area(pts).abs();
    let box_area = (bbox.width() * bbox.height()).max(1.0);
    let area_ratio = area / box_area;

    if d_end <= close_tol
        && (total_len >= 2.2 * diag || (total_len >= 2.02 * diag && area_ratio >= 0.08))
    {
        return (true, *pts);
    }

    // Tail self-closure: final 15% approaches or crosses initial 10%.
    if total_len >= 2.2 * diag && area_ratio >= 0.06 {
        let near_tol = 12.0_f64.max(0.14 * diag);
        let mut best_pair: Option<(usize, usize, f64)> = None;
        for tail_idx in 54..RESAMPLE_LEN {
            let tp = pt_at(pts, tail_idx);
            for head_idx in 0..7 {
                if tail_idx.saturating_sub(head_idx) < 40 {
                    continue;
                }
                let dist = tp.dist(pt_at(pts, head_idx));
                if dist <= near_tol {
                    let better = best_pair.is_none_or(|(_, _, bd)| dist < bd);
                    if better {
                        best_pair = Some((head_idx, tail_idx, dist));
                    }
                }
            }
        }
        if let Some((h, t, _)) = best_pair {
            if let Some(slice) = pts.get(h..=t) {
                return (true, resample_vec2_slice(slice));
            }
        }
        for tail_idx in 54..(RESAMPLE_LEN - 1) {
            for head_idx in 0..7 {
                if segments_proper_intersect(
                    pt_at(pts, tail_idx),
                    pt_at(pts, tail_idx + 1),
                    pt_at(pts, head_idx),
                    pt_at(pts, head_idx + 1),
                )
                .is_some()
                {
                    if let Some(slice) = pts.get(head_idx..=tail_idx) {
                        return (true, resample_vec2_slice(slice));
                    }
                }
            }
        }
    }

    (false, *pts)
}

// ============================================================================
// Circle (Taubin / Kåsa 3×3) & Ellipse (PCA + 2×2 Least Squares) Fits
// ============================================================================

#[derive(Copy, Clone, Debug)]
struct CircleFit {
    center: Vec2,
    radius: f64,
    radial_err: f64,
}

fn solve_3x3(mat: [[f64; 3]; 3], rhs: [f64; 3]) -> Option<[f64; 3]> {
    let a00 = mat.first().and_then(|r| r.first()).copied().unwrap_or(0.0);
    let a01 = mat.first().and_then(|r| r.get(1)).copied().unwrap_or(0.0);
    let a02 = mat.first().and_then(|r| r.get(2)).copied().unwrap_or(0.0);
    let a10 = mat.get(1).and_then(|r| r.first()).copied().unwrap_or(0.0);
    let a11 = mat.get(1).and_then(|r| r.get(1)).copied().unwrap_or(0.0);
    let a12 = mat.get(1).and_then(|r| r.get(2)).copied().unwrap_or(0.0);
    let a20 = mat.get(2).and_then(|r| r.first()).copied().unwrap_or(0.0);
    let a21 = mat.get(2).and_then(|r| r.get(1)).copied().unwrap_or(0.0);
    let a22 = mat.get(2).and_then(|r| r.get(2)).copied().unwrap_or(0.0);

    let b0 = rhs.first().copied().unwrap_or(0.0);
    let b1 = rhs.get(1).copied().unwrap_or(0.0);
    let b2 = rhs.get(2).copied().unwrap_or(0.0);

    let det = a00 * (a11 * a22 - a12 * a21) - a01 * (a10 * a22 - a12 * a20)
        + a02 * (a10 * a21 - a11 * a20);
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let dx =
        b0 * (a11 * a22 - a12 * a21) - a01 * (b1 * a22 - a12 * b2) + a02 * (b1 * a21 - a11 * b2);
    let dy =
        a00 * (b1 * a22 - a12 * b2) - b0 * (a10 * a22 - a12 * a20) + a02 * (a10 * b2 - b1 * a20);
    let dz =
        a00 * (a11 * b2 - b1 * a21) - a01 * (a10 * b2 - b1 * a20) + b0 * (a10 * a21 - a11 * a20);
    let res = [dx * inv, dy * inv, dz * inv];
    if res.iter().all(|v| v.is_finite()) {
        Some(res)
    } else {
        None
    }
}

fn fit_circle_kasa(pts: &[Vec2]) -> Option<CircleFit> {
    if pts.len() < 4 {
        return None;
    }
    let mean = centroid_of(pts);
    let mut suu = 0.0_f64;
    let mut svv = 0.0_f64;
    let mut suv = 0.0_f64;
    let mut su = 0.0_f64;
    let mut sv = 0.0_f64;
    let mut suz = 0.0_f64;
    let mut svz = 0.0_f64;
    let mut sz = 0.0_f64;

    for &p in pts {
        let u = p.x - mean.x;
        let v = p.y - mean.y;
        let z = u * u + v * v;
        suu += u * u;
        svv += v * v;
        suv += u * v;
        su += u;
        sv += v;
        suz += u * z;
        svz += v * z;
        sz += z;
    }

    let n = pts.len() as f64;
    let sol = solve_3x3(
        [[suu, suv, su], [suv, svv, sv], [su, sv, n]],
        [suz, svz, sz],
    )?;
    let a = sol.first().copied().unwrap_or(0.0);
    let b = sol.get(1).copied().unwrap_or(0.0);
    let c = sol.get(2).copied().unwrap_or(0.0);

    let cx = mean.x + 0.5 * a;
    let cy = mean.y + 0.5 * b;
    let r_sq = 0.25 * (a * a + b * b) + c;
    if !r_sq.is_finite() || r_sq <= 1e-6 {
        return None;
    }
    let radius = r_sq.sqrt();
    if !radius.is_finite() || radius <= 1e-3 {
        return None;
    }

    let center = Vec2::new(cx, cy);
    let mut sq_sum = 0.0_f64;
    for &p in pts {
        let dr = p.dist(center) - radius;
        sq_sum += dr * dr;
    }
    let radial_err = (sq_sum / n).sqrt() / radius;
    if !radial_err.is_finite() {
        return None;
    }
    Some(CircleFit {
        center,
        radius,
        radial_err,
    })
}

#[derive(Copy, Clone, Debug)]
struct EllipseFit {
    center: Vec2,
    semi_major: f64,
    semi_minor: f64,
    angle: f64,
    err: f64,
}

fn fit_ellipse_pca(pts: &[Vec2]) -> Option<EllipseFit> {
    if pts.len() < 8 {
        return None;
    }
    let n = pts.len() as f64;
    let mean = centroid_of(pts);
    let mut cxx = 0.0_f64;
    let mut cyy = 0.0_f64;
    let mut cxy = 0.0_f64;
    for &p in pts {
        let dx = p.x - mean.x;
        let dy = p.y - mean.y;
        cxx += dx * dx;
        cyy += dy * dy;
        cxy += dx * dy;
    }
    cxx /= n;
    cyy /= n;
    cxy /= n;

    let tr = cxx + cyy;
    let diff = cxx - cyy;
    let disc = det_hypot_f64(diff, 2.0 * cxy);
    let lam1 = f64::midpoint(tr, disc);
    let lam2 = (0.5 * (tr - disc)).max(0.0);
    if !lam1.is_finite() || lam1 <= 1e-4 {
        return None;
    }

    let mut angle = 0.5 * det_atan2_f64(2.0 * cxy, diff);
    let u1 = Vec2::new(det_cos_f64(angle), det_sin_f64(angle));
    let u2 = u1.perp();

    // 2×2 linear least-squares solve for alpha = 1/a^2, beta = 1/b^2 so uniform arc-length
    // sampling does not bias semi-axis estimates on eccentric ellipses.
    let mut spp = 0.0_f64;
    let mut sqq = 0.0_f64;
    let mut spq = 0.0_f64;
    let mut sp = 0.0_f64;
    let mut sq = 0.0_f64;
    for &pt in pts {
        let rel = pt.sub(mean);
        let p = rel.dot(u1);
        let q = rel.dot(u2);
        let p2 = p * p;
        let q2 = q * q;
        spp += p2 * p2;
        sqq += q2 * q2;
        spq += p2 * q2;
        sp += p2;
        sq += q2;
    }

    let det = spp * sqq - spq * spq;
    let (mut semi_major, mut semi_minor) = if det.is_finite() && det.abs() > 1e-12 {
        let alpha = (sp * sqq - sq * spq) / det;
        let beta = (spp * sq - spq * sp) / det;
        if alpha > 1e-12 && beta > 1e-12 {
            (alpha.recip().sqrt(), beta.recip().sqrt())
        } else {
            ((2.0 * lam1).sqrt(), (2.0 * lam2).sqrt())
        }
    } else {
        ((2.0 * lam1).sqrt(), (2.0 * lam2).sqrt())
    };

    if semi_minor > semi_major {
        core::mem::swap(&mut semi_major, &mut semi_minor);
        angle = wrap_pi(angle + FRAC_PI_2);
    }
    if !semi_major.is_finite() || !semi_minor.is_finite() || semi_major <= 1.0 || semi_minor <= 0.5
    {
        return None;
    }

    let axis_u = Vec2::new(det_cos_f64(angle), det_sin_f64(angle));
    let axis_v = axis_u.perp();
    let inv_major_sq = 1.0 / (semi_major * semi_major);
    let inv_minor_sq = 1.0 / (semi_minor * semi_minor);
    let mut sq_err = 0.0_f64;
    for &pt in pts {
        let rel = pt.sub(mean);
        let p = rel.dot(axis_u);
        let q = rel.dot(axis_v);
        let norm_r = (p * p * inv_major_sq + q * q * inv_minor_sq).sqrt();
        let diff_r = norm_r - 1.0;
        sq_err += diff_r * diff_r;
    }
    let err = (sq_err / n).sqrt();
    if !err.is_finite() {
        return None;
    }
    Some(EllipseFit {
        center: mean,
        semi_major,
        semi_minor,
        angle,
        err,
    })
}

// ============================================================================
// Open Shape Recognizers: Line, Arrow, Arc
// ============================================================================

fn build_line(start: Vec2, end: Vec2, width: f32, confidence: f32) -> RecognizedShape {
    RecognizedShape {
        kind: ShapeKind::Line,
        confidence: confidence.clamp(0.0, 1.0),
        is_closed: false,
        snapped_points: vec![stroke_point(start, width), stroke_point(end, width)],
        anchors: vec![
            ShapeAnchor {
                id: 0,
                pos: start.to_f32(),
                kind: AnchorKind::Vertex,
            },
            ShapeAnchor {
                id: 1,
                pos: end.to_f32(),
                kind: AnchorKind::Vertex,
            },
        ],
        fill_polygon: None,
    }
}

fn try_recognize_line(
    pts: &[Vec2; RESAMPLE_LEN],
    smooth: &[Vec2; RESAMPLE_LEN],
    diag: f64,
    width: f32,
    opts: ShapeRecognizerOptions,
) -> Option<RecognizedShape> {
    let p0 = pt_at(pts, 0);
    let p1 = pt_at(pts, RESAMPLE_LEN - 1);
    let d_end = p0.dist(p1);
    let smooth_len = polyline_len_strided(smooth, 4);
    if smooth_len <= 1e-6 || d_end < 12.0 {
        return None;
    }

    let straightness = d_end / smooth_len;
    let mut max_dev = 0.0_f64;
    for &p in pts {
        max_dev = max_dev.max(point_to_segment_dist(p, p0, p1));
    }
    let rel_err = max_dev / diag;
    if straightness < 0.965 || rel_err > 0.045 {
        return None;
    }

    let raw_angle = det_atan2_f64(p1.y - p0.y, p1.x - p0.x);
    let snapped_angle = snap_angle_rad(raw_angle, opts);
    let mid = p0.add(p1).scale(0.5);
    let half_vec =
        Vec2::new(det_cos_f64(snapped_angle), det_sin_f64(snapped_angle)).scale(0.5 * d_end);
    let start = snap_to_grid(mid.sub(half_vec), opts.grid_spacing_pt);
    let end = snap_to_grid(mid.add(half_vec), opts.grid_spacing_pt);

    let c_straight = ((straightness - 0.965) / 0.035).clamp(0.0, 1.0);
    let c_err = (1.0 - rel_err / 0.045).clamp(0.0, 1.0);
    let confidence = (0.80 + 0.20 * (0.5 * c_straight + 0.5 * c_err)) as f32;
    Some(build_line(start, end, width, confidence))
}

fn build_arrow(
    tail: Vec2,
    tip: Vec2,
    head_len: f64,
    width: f32,
    confidence: f32,
) -> RecognizedShape {
    let shaft_len = tail.dist(tip).max(1.0);
    let clamped_head = head_len.clamp(0.12 * shaft_len, 0.32 * shaft_len);
    let back_dir = tail.sub(tip).normalized().unwrap_or(Vec2::new(-1.0, 0.0));
    let wing_left = tip.add(back_dir.rotate(ARROW_WING_ANGLE_RAD).scale(clamped_head));
    let wing_right = tip.add(back_dir.rotate(-ARROW_WING_ANGLE_RAD).scale(clamped_head));

    RecognizedShape {
        kind: ShapeKind::Arrow,
        confidence: confidence.clamp(0.0, 1.0),
        is_closed: false,
        snapped_points: vec![
            stroke_point(tail, width),
            stroke_point(tip, width),
            stroke_point(wing_left, width),
            stroke_point(tip, width),
            stroke_point(wing_right, width),
        ],
        anchors: vec![
            ShapeAnchor {
                id: 0,
                pos: tail.to_f32(),
                kind: AnchorKind::Vertex,
            },
            ShapeAnchor {
                id: 1,
                pos: tip.to_f32(),
                kind: AnchorKind::ArrowTip,
            },
        ],
        fill_polygon: None,
    }
}

fn evaluate_arrow_candidate(
    pts: &[Vec2; RESAMPLE_LEN],
    smooth: &[Vec2; RESAMPLE_LEN],
    tip_idx: usize,
) -> Option<(f64, Vec2, f64, f32)> {
    let tail = pt_at(pts, 0);
    let tip = pt_at(pts, tip_idx);
    let d_shaft = tail.dist(tip);
    if d_shaft < 14.0 {
        return None;
    }
    let shaft_slice = smooth.get(..=tip_idx)?;
    let l_shaft = polyline_len_strided(shaft_slice, 3);
    if l_shaft <= 1e-6 {
        return None;
    }
    let shaft_straight = d_shaft / l_shaft;
    if shaft_straight < 0.93 {
        return None;
    }
    let mut max_shaft_err = 0.0_f64;
    for i in 0..=tip_idx {
        max_shaft_err = max_shaft_err.max(point_to_segment_dist(pt_at(pts, i), tail, tip));
    }
    if max_shaft_err / d_shaft > 0.065 {
        return None;
    }

    let shaft_dir = tip.sub(tail).normalized()?;
    let perp = shaft_dir.perp();
    let mut max_pos_perp = 0.0_f64;
    let mut max_neg_perp = 0.0_f64;
    let mut wing_pos = tip;
    let mut wing_neg = tip;

    for i in (tip_idx + 1)..RESAMPLE_LEN {
        let p = pt_at(pts, i);
        let rel = p.sub(tip);
        if rel.len() > 0.45 * d_shaft || rel.dot(shaft_dir) > 0.08 * d_shaft {
            return None;
        }
        let lat = rel.dot(perp);
        if lat > max_pos_perp {
            max_pos_perp = lat;
            wing_pos = p;
        }
        if -lat > max_neg_perp {
            max_neg_perp = -lat;
            wing_neg = p;
        }
    }
    if max_pos_perp <= 0.03 * d_shaft || max_neg_perp <= 0.03 * d_shaft {
        return None;
    }

    let len1 = wing_pos.dist(tip);
    let len2 = wing_neg.dist(tip);
    let min_head = 0.08 * d_shaft;
    let max_head = 0.40 * d_shaft;
    if len1 < min_head || len1 > max_head || len2 < min_head || len2 > max_head {
        return None;
    }
    let sym = len1.min(len2) / len1.max(len2);
    if sym < 0.48 {
        return None;
    }

    let rel1 = wing_pos.sub(tip);
    let rel2 = wing_neg.sub(tip);
    let ang1 = det_atan2_f64(rel1.dot(perp).abs(), -rel1.dot(shaft_dir)).to_degrees();
    let ang2 = det_atan2_f64(rel2.dot(perp).abs(), -rel2.dot(shaft_dir)).to_degrees();
    if !(12.0..=72.0).contains(&ang1) || !(12.0..=72.0).contains(&ang2) {
        return None;
    }

    let mut max_head_err = 0.0_f64;
    for i in (tip_idx + 1)..RESAMPLE_LEN {
        let p = pt_at(pts, i);
        let d1 = point_to_segment_dist(p, tip, wing_pos);
        let d2 = point_to_segment_dist(p, tip, wing_neg);
        let d3 = point_to_segment_dist(p, wing_pos, wing_neg);
        max_head_err = max_head_err.max(d1.min(d2).min(d3));
    }
    if max_head_err > 0.10 * d_shaft {
        return None;
    }

    let score = d_shaft * shaft_straight * (0.5 + 0.5 * sym);
    let conf = (0.76 + 0.12 * ((shaft_straight - 0.93) / 0.07).clamp(0.0, 1.0) + 0.12 * sym) as f32;
    Some((score, tip, f64::midpoint(len1, len2), conf))
}

fn try_recognize_arrow_directed(
    pts: &[Vec2; RESAMPLE_LEN],
    smooth: &[Vec2; RESAMPLE_LEN],
    width: f32,
    opts: ShapeRecognizerOptions,
) -> Option<RecognizedShape> {
    let tail = pt_at(pts, 0);
    let mut best: Option<(f64, Vec2, f64, f32)> = None;

    for tip_idx in 26..=56 {
        if let Some(cand) = evaluate_arrow_candidate(pts, smooth, tip_idx) {
            if best.is_none_or(|(best_score, _, _, _)| cand.0 > best_score) {
                best = Some(cand);
            }
        }
    }

    let (_, raw_tip, head_len, conf) = best?;
    let shaft_len = tail.dist(raw_tip);
    let raw_angle = det_atan2_f64(raw_tip.y - tail.y, raw_tip.x - tail.x);
    let snapped_angle = snap_angle_rad(raw_angle, opts);
    let mid = tail.add(raw_tip).scale(0.5);
    let half =
        Vec2::new(det_cos_f64(snapped_angle), det_sin_f64(snapped_angle)).scale(0.5 * shaft_len);
    let snapped_tail = snap_to_grid(mid.sub(half), opts.grid_spacing_pt);
    let snapped_tip = snap_to_grid(mid.add(half), opts.grid_spacing_pt);

    Some(build_arrow(
        snapped_tail,
        snapped_tip,
        head_len,
        width,
        conf,
    ))
}

fn try_recognize_arrow(
    pts: &[Vec2; RESAMPLE_LEN],
    smooth: &[Vec2; RESAMPLE_LEN],
    width: f32,
    opts: ShapeRecognizerOptions,
) -> Option<RecognizedShape> {
    if let Some(arrow) = try_recognize_arrow_directed(pts, smooth, width, opts) {
        return Some(arrow);
    }
    let mut rev_pts = *pts;
    rev_pts.reverse();
    let rev_smooth = smooth_open(&rev_pts);
    try_recognize_arrow_directed(&rev_pts, &rev_smooth, width, opts)
}

fn build_arc(
    center: Vec2,
    radius: f64,
    start_angle: f64,
    sweep: f64,
    width: f32,
    confidence: f32,
) -> RecognizedShape {
    let seg_count = ((sweep.abs() / TAU) * 64.0).round().clamp(16.0, 64.0) as usize;
    let mut snapped_points = Vec::with_capacity(seg_count + 1);
    for i in 0..=seg_count {
        let frac = (i as f64) / (seg_count as f64);
        let theta = start_angle + sweep * frac;
        let pos = Vec2::new(
            center.x + radius * det_cos_f64(theta),
            center.y + radius * det_sin_f64(theta),
        );
        snapped_points.push(stroke_point(pos, width));
    }

    let start_pos = Vec2::new(
        center.x + radius * det_cos_f64(start_angle),
        center.y + radius * det_sin_f64(start_angle),
    );
    let mid_theta = start_angle + 0.5 * sweep;
    let mid_pos = Vec2::new(
        center.x + radius * det_cos_f64(mid_theta),
        center.y + radius * det_sin_f64(mid_theta),
    );
    let end_theta = start_angle + sweep;
    let end_pos = Vec2::new(
        center.x + radius * det_cos_f64(end_theta),
        center.y + radius * det_sin_f64(end_theta),
    );

    RecognizedShape {
        kind: ShapeKind::Arc,
        confidence: confidence.clamp(0.0, 1.0),
        is_closed: false,
        snapped_points,
        anchors: vec![
            ShapeAnchor {
                id: 0,
                pos: start_pos.to_f32(),
                kind: AnchorKind::Vertex,
            },
            ShapeAnchor {
                id: 1,
                pos: mid_pos.to_f32(),
                kind: AnchorKind::ArcControl,
            },
            ShapeAnchor {
                id: 2,
                pos: end_pos.to_f32(),
                kind: AnchorKind::Vertex,
            },
        ],
        fill_polygon: None,
    }
}

fn try_recognize_arc(pts: &[Vec2; RESAMPLE_LEN], diag: f64, width: f32) -> Option<RecognizedShape> {
    let fit = fit_circle_kasa(pts)?;
    if fit.radius < 8.0 || fit.radius > 20.0 * diag || fit.radial_err > 0.065 {
        return None;
    }

    let first = pt_at(pts, 0);
    let start_angle = det_atan2_f64(first.y - fit.center.y, first.x - fit.center.x);
    let mut prev_angle = start_angle;
    let mut signed_sweep = 0.0_f64;
    let mut abs_sweep = 0.0_f64;

    for i in 1..RESAMPLE_LEN {
        let p = pt_at(pts, i);
        let ang = det_atan2_f64(p.y - fit.center.y, p.x - fit.center.x);
        let delta = wrap_pi(ang - prev_angle);
        signed_sweep += delta;
        abs_sweep += delta.abs();
        prev_angle = ang;
    }

    if abs_sweep <= 1e-6 {
        return None;
    }
    let monotonicity = signed_sweep.abs() / abs_sweep;
    let sweep_deg = signed_sweep.abs().to_degrees();
    if monotonicity < 0.88 || !(35.0..=305.0).contains(&sweep_deg) {
        return None;
    }

    let conf = (0.76
        + 0.16 * (1.0 - fit.radial_err / 0.065).clamp(0.0, 1.0)
        + 0.08 * ((monotonicity - 0.88) / 0.12).clamp(0.0, 1.0)) as f32;
    Some(build_arc(
        fit.center,
        fit.radius,
        start_angle,
        signed_sweep,
        width,
        conf,
    ))
}

// ============================================================================
// Closed Shape Analysis: Crossings, Winding, Sharp Corners, Iterative RDP
// ============================================================================

fn count_raw_crossings(pts: &[Vec2; RESAMPLE_LEN], diag: f64) -> usize {
    let n = RESAMPLE_LEN - 1;
    let cluster_tol = 0.05 * diag;
    let mut crossings = [Vec2::default(); 16];
    let mut count = 0_usize;

    for i in 0..n {
        let a1 = pt_at(pts, i);
        let a2 = pt_at(pts, (i + 1) % n);
        for j in (i + 5)..n {
            let cyc_dist = (i + n).saturating_sub(j);
            if cyc_dist < 5 {
                continue;
            }
            let b1 = pt_at(pts, j);
            let b2 = pt_at(pts, (j + 1) % n);
            if let Some(hit) = segments_proper_intersect(a1, a2, b1, b2) {
                let mut duplicate = false;
                for k in 0..count {
                    if pt_at(&crossings, k).dist(hit) < cluster_tol {
                        duplicate = true;
                        break;
                    }
                }
                if !duplicate && count < crossings.len() {
                    set_pt(&mut crossings, count, hit);
                    count += 1;
                }
            }
        }
    }
    count
}

fn closed_winding_metrics(smooth: &[Vec2; RESAMPLE_LEN]) -> (f64, f64) {
    let n = RESAMPLE_LEN - 1;
    let step = 3_usize; // Divides `n = 63` evenly with zero wrap-around overlap.
    let mut net_turn = 0.0_f64;
    let mut abs_turn = 0.0_f64;
    let mut i = 0_usize;
    while i < n {
        let prev = pt_at(smooth, (i + n - step) % n);
        let cur = pt_at(smooth, i);
        let next = pt_at(smooth, (i + step) % n);
        let v1 = cur.sub(prev);
        let v2 = next.sub(cur);
        if v1.len() > 1e-6 && v2.len() > 1e-6 {
            let turn = det_atan2_f64(v1.cross(v2), v1.dot(v2));
            net_turn += turn;
            abs_turn += turn.abs();
        }
        i += step;
    }
    (net_turn, abs_turn)
}

#[derive(Copy, Clone, Debug)]
struct SharpCornerSummary {
    count: usize,
    indices: [usize; 16],
}

fn detect_sharp_corners(pts: &[Vec2; RESAMPLE_LEN]) -> SharpCornerSummary {
    let n = RESAMPLE_LEN - 1;
    let win = 4_usize;
    let mut turns = [0.0_f64; RESAMPLE_LEN];
    for i in 0..n {
        let prev = pt_at(pts, (i + n - win) % n);
        let cur = pt_at(pts, i);
        let next = pt_at(pts, (i + win) % n);
        let v1 = cur.sub(prev);
        let v2 = next.sub(cur);
        if v1.len() > 1e-6 && v2.len() > 1e-6 {
            let angle = det_atan2_f64(v1.cross(v2), v1.dot(v2)).abs().to_degrees();
            set_f64(&mut turns, i, angle);
        }
    }

    let mut sorted = [0.0_f64; RESAMPLE_LEN];
    sorted.copy_from_slice(&turns);
    let median_turn = if let Some(valid) = sorted.get_mut(..n) {
        valid.sort_by(f64::total_cmp);
        get_f64(valid, n / 2)
    } else {
        0.0
    };

    let mut indices = [0_usize; 16];
    let mut count = 0_usize;
    for i in 0..n {
        let cur_turn = get_f64(&turns, i);
        if cur_turn < 38.0 || (cur_turn - median_turn) < 16.0 {
            continue;
        }
        let mut is_local_max = true;
        for offset in 1..=4 {
            let left = get_f64(&turns, (i + n - offset) % n);
            let right = get_f64(&turns, (i + offset) % n);
            if left > cur_turn || right >= cur_turn {
                is_local_max = false;
                break;
            }
        }
        if is_local_max && count < indices.len() {
            if let Some(slot) = indices.get_mut(count) {
                *slot = i;
                count += 1;
            }
        }
    }
    SharpCornerSummary { count, indices }
}

/// Iterative (non-recursive) 2D Ramer-Douglas-Peucker over `chain[0..len]` using a fixed stack.
fn rdp_open_iterative(chain: &[Vec2], eps: f64, out: &mut [Vec2; RESAMPLE_LEN]) -> usize {
    let n = chain.len();
    if n == 0 {
        return 0;
    }
    if n <= 2 {
        for (i, &p) in chain.iter().enumerate() {
            set_pt(out, i, p);
        }
        return n;
    }

    let mut keep = [false; RESAMPLE_LEN];
    if let Some(first) = keep.first_mut() {
        *first = true;
    }
    if let Some(last) = keep.get_mut(n - 1) {
        *last = true;
    }

    let mut stack = [(0_usize, 0_usize); RESAMPLE_LEN];
    let mut sp = 0_usize;
    if let Some(slot) = stack.get_mut(sp) {
        *slot = (0, n - 1);
        sp += 1;
    }

    while sp > 0 {
        sp -= 1;
        let (start, end) = stack.get(sp).copied().unwrap_or((0, 0));
        if end <= start + 1 {
            continue;
        }
        let a = pt_at(chain, start);
        let b = pt_at(chain, end);
        let mut max_dist = -1.0_f64;
        let mut split_idx = start;
        for i in (start + 1)..end {
            let d = point_to_segment_dist(pt_at(chain, i), a, b);
            if d > max_dist {
                max_dist = d;
                split_idx = i;
            }
        }
        if max_dist > eps && split_idx > start && split_idx < end {
            if let Some(flag) = keep.get_mut(split_idx) {
                *flag = true;
            }
            if sp + 2 <= stack.len() {
                if let Some(slot) = stack.get_mut(sp) {
                    *slot = (start, split_idx);
                    sp += 1;
                }
                if let Some(slot) = stack.get_mut(sp) {
                    *slot = (split_idx, end);
                    sp += 1;
                }
            }
        }
    }

    let mut out_len = 0_usize;
    for i in 0..n {
        if keep.get(i).copied().unwrap_or(false) && out_len < RESAMPLE_LEN {
            set_pt(out, out_len, pt_at(chain, i));
            out_len += 1;
        }
    }
    out_len
}

fn simplify_closed_polygon(
    pts: &[Vec2; RESAMPLE_LEN],
    diag: f64,
    out: &mut [Vec2; RESAMPLE_LEN],
) -> usize {
    let n = RESAMPLE_LEN - 1;
    let center = centroid_of(pts.get(..n).unwrap_or(pts));

    // Anchor 1: point furthest from centroid (always lands on an outer vertex).
    let mut idx_a = 0_usize;
    let mut max_from_center = -1.0_f64;
    for i in 0..n {
        let d = pt_at(pts, i).dist(center);
        if d > max_from_center {
            max_from_center = d;
            idx_a = i;
        }
    }

    // Anchor 2: point furthest from Anchor 1.
    let anchor_a = pt_at(pts, idx_a);
    let mut idx_b = (idx_a + n / 2) % n;
    let mut max_from_first = -1.0_f64;
    for i in 0..n {
        let d = pt_at(pts, i).dist(anchor_a);
        if d > max_from_first {
            max_from_first = d;
            idx_b = i;
        }
    }

    // Build the two open chains connecting idx_a -> idx_b and idx_b -> idx_a.
    let mut chain1 = [Vec2::default(); RESAMPLE_LEN];
    let mut len1 = 0_usize;
    let mut cur = idx_a;
    loop {
        if len1 < RESAMPLE_LEN {
            set_pt(&mut chain1, len1, pt_at(pts, cur));
            len1 += 1;
        }
        if cur == idx_b || len1 >= RESAMPLE_LEN {
            break;
        }
        cur = (cur + 1) % n;
    }

    let mut chain2 = [Vec2::default(); RESAMPLE_LEN];
    let mut len2 = 0_usize;
    cur = idx_b;
    loop {
        if len2 < RESAMPLE_LEN {
            set_pt(&mut chain2, len2, pt_at(pts, cur));
            len2 += 1;
        }
        if cur == idx_a || len2 >= RESAMPLE_LEN {
            break;
        }
        cur = (cur + 1) % n;
    }

    let eps = 0.045 * diag;
    let mut rdp1 = [Vec2::default(); RESAMPLE_LEN];
    let rlen1 = rdp_open_iterative(chain1.get(..len1).unwrap_or(&[]), eps, &mut rdp1);
    let mut rdp2 = [Vec2::default(); RESAMPLE_LEN];
    let rlen2 = rdp_open_iterative(chain2.get(..len2).unwrap_or(&[]), eps, &mut rdp2);

    let mut verts = [Vec2::default(); RESAMPLE_LEN];
    let mut vlen = 0_usize;
    for i in 0..rlen1 {
        if vlen < RESAMPLE_LEN {
            set_pt(&mut verts, vlen, pt_at(&rdp1, i));
            vlen += 1;
        }
    }
    for i in 1..rlen2.saturating_sub(1) {
        if vlen < RESAMPLE_LEN {
            set_pt(&mut verts, vlen, pt_at(&rdp2, i));
            vlen += 1;
        }
    }

    // Cyclic corner merge for adjacent vertices closer than 0.08 * diag.
    let merge_tol = 0.08 * diag;
    vlen = merge_close_cyclic_vertices(&mut verts, vlen, merge_tol);

    // Prune artificial split points whose deviation from neighbor chord is within RDP eps.
    vlen = prune_rdp_redundant_cyclic_vertices(&mut verts, vlen, eps);

    // Prune nearly collinear vertices (|turn| < 18 deg).
    vlen = prune_collinear_cyclic_vertices(&mut verts, vlen, 18.0);

    for i in 0..vlen {
        set_pt(out, i, pt_at(&verts, i));
    }
    vlen
}

fn merge_close_cyclic_vertices(
    verts: &mut [Vec2; RESAMPLE_LEN],
    mut len: usize,
    tol: f64,
) -> usize {
    let mut merged = true;
    while merged && len > 3 {
        merged = false;
        let mut i = 0_usize;
        while i < len && len > 3 {
            let next = (i + 1) % len;
            let a = pt_at(verts, i);
            let b = pt_at(verts, next);
            if a.dist(b) < tol {
                let mid = a.add(b).scale(0.5);
                set_pt(verts, i, mid);
                // Remove index `next`.
                if next == 0 {
                    for k in 0..(len - 1) {
                        let shifted = pt_at(verts, k + 1);
                        set_pt(verts, k, shifted);
                    }
                } else {
                    for k in next..(len - 1) {
                        let shifted = pt_at(verts, k + 1);
                        set_pt(verts, k, shifted);
                    }
                }
                len -= 1;
                merged = true;
                break;
            }
            i += 1;
        }
    }
    len
}

fn prune_rdp_redundant_cyclic_vertices(
    verts: &mut [Vec2; RESAMPLE_LEN],
    mut len: usize,
    eps: f64,
) -> usize {
    let mut changed = true;
    while changed && len > 3 {
        changed = false;
        let mut best_idx = None;
        let mut min_dist = eps;
        for i in 0..len {
            let prev = pt_at(verts, (i + len - 1) % len);
            let cur = pt_at(verts, i);
            let next = pt_at(verts, (i + 1) % len);
            let d = point_to_segment_dist(cur, prev, next);
            if d < min_dist {
                min_dist = d;
                best_idx = Some(i);
            }
        }
        if let Some(rm) = best_idx {
            for k in rm..(len - 1) {
                let shifted = pt_at(verts, k + 1);
                set_pt(verts, k, shifted);
            }
            len -= 1;
            changed = true;
        }
    }
    len
}

fn prune_collinear_cyclic_vertices(
    verts: &mut [Vec2; RESAMPLE_LEN],
    mut len: usize,
    min_turn_deg: f64,
) -> usize {
    let mut changed = true;
    while changed && len > 3 {
        changed = false;
        let mut remove_idx = None;
        for i in 0..len {
            let prev = pt_at(verts, (i + len - 1) % len);
            let cur = pt_at(verts, i);
            let next = pt_at(verts, (i + 1) % len);
            let e1 = cur.sub(prev);
            let e2 = next.sub(cur);
            let turn_deg = if e1.len() > 1e-6 && e2.len() > 1e-6 {
                det_atan2_f64(e1.cross(e2), e1.dot(e2)).abs().to_degrees()
            } else {
                0.0
            };
            if turn_deg < min_turn_deg {
                remove_idx = Some(i);
                break;
            }
        }
        if let Some(rm) = remove_idx {
            for k in rm..(len - 1) {
                let shifted = pt_at(verts, k + 1);
                set_pt(verts, k, shifted);
            }
            len -= 1;
            changed = true;
        }
    }
    len
}

#[derive(Copy, Clone, Debug)]
struct PolygonAnalysis {
    corners: usize,
    dents: usize,
    winding_sign: f64,
    first_dent_idx: Option<usize>,
    rmse: f64,
    max_err: f64,
}

fn analyze_polygon(pts: &[Vec2; RESAMPLE_LEN], verts: &[Vec2]) -> PolygonAnalysis {
    let vlen = verts.len();
    let area = signed_polygon_area(verts);
    let winding_sign = if area >= 0.0 { 1.0 } else { -1.0 };

    let mut corners = 0_usize;
    let mut dents = 0_usize;
    let mut first_dent_idx = None;
    let mut deepest_dent_turn = 0.0_f64;

    if vlen >= 3 {
        for i in 0..vlen {
            let prev = pt_at(verts, (i + vlen - 1) % vlen);
            let cur = pt_at(verts, i);
            let next = pt_at(verts, (i + 1) % vlen);
            let e1 = cur.sub(prev);
            let e2 = next.sub(cur);
            if e1.len() <= 1e-6 || e2.len() <= 1e-6 {
                continue;
            }
            let signed_turn = det_atan2_f64(winding_sign * e1.cross(e2), e1.dot(e2)).to_degrees();
            if signed_turn > 18.0 {
                corners += 1;
            } else if signed_turn < -18.0 {
                dents += 1;
                if signed_turn < deepest_dent_turn {
                    deepest_dent_turn = signed_turn;
                    first_dent_idx = Some(i);
                }
            }
        }
    }

    let mut sq_sum = 0.0_f64;
    let mut max_err = 0.0_f64;
    if vlen >= 3 {
        for &p in pts {
            let mut min_d = f64::INFINITY;
            for i in 0..vlen {
                let a = pt_at(verts, i);
                let b = pt_at(verts, (i + 1) % vlen);
                min_d = min_d.min(point_to_segment_dist(p, a, b));
            }
            sq_sum += min_d * min_d;
            max_err = max_err.max(min_d);
        }
    }
    let rmse = (sq_sum / (RESAMPLE_LEN as f64)).sqrt();

    PolygonAnalysis {
        corners,
        dents,
        winding_sign,
        first_dent_idx,
        rmse,
        max_err,
    }
}

// ============================================================================
// Closed Shape Builders & Classifiers
// ============================================================================

fn build_circle(center: Vec2, radius: f64, width: f32, confidence: f32) -> RecognizedShape {
    let mut snapped_points = Vec::with_capacity(SMOOTH_CLOSED_SAMPLES + 1);
    let mut fill = Vec::with_capacity(SMOOTH_CLOSED_SAMPLES);
    for i in 0..=SMOOTH_CLOSED_SAMPLES {
        let theta = TAU * (i as f64) / (SMOOTH_CLOSED_SAMPLES as f64);
        let pos = Vec2::new(
            center.x + radius * det_cos_f64(theta),
            center.y + radius * det_sin_f64(theta),
        );
        snapped_points.push(stroke_point(pos, width));
        if i < SMOOTH_CLOSED_SAMPLES {
            fill.push(pos.to_f32());
        }
    }

    let handle = Vec2::new(center.x + radius, center.y);
    RecognizedShape {
        kind: ShapeKind::Circle,
        confidence: confidence.clamp(0.0, 1.0),
        is_closed: true,
        snapped_points,
        anchors: vec![
            ShapeAnchor {
                id: 0,
                pos: center.to_f32(),
                kind: AnchorKind::Center,
            },
            ShapeAnchor {
                id: 1,
                pos: handle.to_f32(),
                kind: AnchorKind::RadiusHandle,
            },
        ],
        fill_polygon: Some(fill),
    }
}

fn build_ellipse(
    center: Vec2,
    semi_major: f64,
    semi_minor: f64,
    angle: f64,
    width: f32,
    confidence: f32,
) -> RecognizedShape {
    let axis_u = Vec2::new(det_cos_f64(angle), det_sin_f64(angle));
    let axis_v = axis_u.perp();
    let mut snapped_points = Vec::with_capacity(SMOOTH_CLOSED_SAMPLES + 1);
    let mut fill = Vec::with_capacity(SMOOTH_CLOSED_SAMPLES);

    for i in 0..=SMOOTH_CLOSED_SAMPLES {
        let theta = TAU * (i as f64) / (SMOOTH_CLOSED_SAMPLES as f64);
        let pos = center
            .add(axis_u.scale(semi_major * det_cos_f64(theta)))
            .add(axis_v.scale(semi_minor * det_sin_f64(theta)));
        snapped_points.push(stroke_point(pos, width));
        if i < SMOOTH_CLOSED_SAMPLES {
            fill.push(pos.to_f32());
        }
    }

    let handle_major = center.add(axis_u.scale(semi_major));
    let handle_minor = center.add(axis_v.scale(semi_minor));
    RecognizedShape {
        kind: ShapeKind::Ellipse,
        confidence: confidence.clamp(0.0, 1.0),
        is_closed: true,
        snapped_points,
        anchors: vec![
            ShapeAnchor {
                id: 0,
                pos: center.to_f32(),
                kind: AnchorKind::Center,
            },
            ShapeAnchor {
                id: 1,
                pos: handle_major.to_f32(),
                kind: AnchorKind::RadiusHandle,
            },
            ShapeAnchor {
                id: 2,
                pos: handle_minor.to_f32(),
                kind: AnchorKind::RadiusHandle,
            },
        ],
        fill_polygon: Some(fill),
    }
}

fn build_polygon(kind: ShapeKind, verts: &[Vec2], width: f32, confidence: f32) -> RecognizedShape {
    let mut snapped_points = Vec::with_capacity(verts.len() + 1);
    let mut fill = Vec::with_capacity(verts.len());
    let mut anchors = Vec::with_capacity(verts.len());

    for (idx, &v) in verts.iter().enumerate() {
        snapped_points.push(stroke_point(v, width));
        fill.push(v.to_f32());
        anchors.push(ShapeAnchor {
            id: idx as u8,
            pos: v.to_f32(),
            kind: AnchorKind::Vertex,
        });
    }
    if let Some(&first) = verts.first() {
        snapped_points.push(stroke_point(first, width));
    }

    RecognizedShape {
        kind,
        confidence: confidence.clamp(0.0, 1.0),
        is_closed: true,
        snapped_points,
        anchors,
        fill_polygon: Some(fill),
    }
}

fn build_star(
    center: Vec2,
    outer_r: f64,
    inner_r: f64,
    base_angle: f64,
    width: f32,
    confidence: f32,
) -> RecognizedShape {
    let mut snapped_points = Vec::with_capacity(11);
    let mut fill = Vec::with_capacity(10);
    let step = TAU / 10.0;

    for i in 0_u32..=10 {
        let r = if i % 2 == 0 { outer_r } else { inner_r };
        let theta = base_angle + f64::from(i) * step;
        let pos = Vec2::new(
            center.x + r * det_cos_f64(theta),
            center.y + r * det_sin_f64(theta),
        );
        snapped_points.push(stroke_point(pos, width));
        if i < 10 {
            fill.push(pos.to_f32());
        }
    }

    let outer_handle = Vec2::new(
        center.x + outer_r * det_cos_f64(base_angle),
        center.y + outer_r * det_sin_f64(base_angle),
    );
    let inner_angle = base_angle + step;
    let inner_handle = Vec2::new(
        center.x + inner_r * det_cos_f64(inner_angle),
        center.y + inner_r * det_sin_f64(inner_angle),
    );

    RecognizedShape {
        kind: ShapeKind::Star,
        confidence: confidence.clamp(0.0, 1.0),
        is_closed: true,
        snapped_points,
        anchors: vec![
            ShapeAnchor {
                id: 0,
                pos: center.to_f32(),
                kind: AnchorKind::Center,
            },
            ShapeAnchor {
                id: 1,
                pos: outer_handle.to_f32(),
                kind: AnchorKind::RadiusHandle,
            },
            ShapeAnchor {
                id: 2,
                pos: inner_handle.to_f32(),
                kind: AnchorKind::RadiusHandle,
            },
        ],
        fill_polygon: Some(fill),
    }
}

fn build_heart(
    center: Vec2,
    axis_to_apex: Vec2,
    half_width: f64,
    half_height: f64,
    width: f32,
    confidence: f32,
) -> RecognizedShape {
    let down = axis_to_apex.normalized().unwrap_or(Vec2::new(0.0, 1.0));
    let up = down.scale(-1.0);
    let right = Vec2::new(-up.y, up.x);

    let mut snapped_points = Vec::with_capacity(SMOOTH_CLOSED_SAMPLES + 1);
    let mut fill = Vec::with_capacity(SMOOTH_CLOSED_SAMPLES);
    for i in 0..=SMOOTH_CLOSED_SAMPLES {
        let t = TAU * (i as f64) / (SMOOTH_CLOSED_SAMPLES as f64);
        let st = det_sin_f64(t);
        let hx = st * st * st;
        let raw_y = 13.0 * det_cos_f64(t)
            - 5.0 * det_cos_f64(2.0 * t)
            - 2.0 * det_cos_f64(3.0 * t)
            - det_cos_f64(4.0 * t);
        let hy = (raw_y + 2.535) / 14.465;
        let pos = center
            .add(right.scale(hx * half_width))
            .add(up.scale(hy * half_height));
        snapped_points.push(stroke_point(pos, width));
        if i < SMOOTH_CLOSED_SAMPLES {
            fill.push(pos.to_f32());
        }
    }

    let apex = center.add(down.scale(half_height));
    let right_handle = center.add(right.scale(half_width));
    RecognizedShape {
        kind: ShapeKind::Heart,
        confidence: confidence.clamp(0.0, 1.0),
        is_closed: true,
        snapped_points,
        anchors: vec![
            ShapeAnchor {
                id: 0,
                pos: center.to_f32(),
                kind: AnchorKind::Center,
            },
            ShapeAnchor {
                id: 1,
                pos: apex.to_f32(),
                kind: AnchorKind::Vertex,
            },
            ShapeAnchor {
                id: 2,
                pos: right_handle.to_f32(),
                kind: AnchorKind::RadiusHandle,
            },
        ],
        fill_polygon: Some(fill),
    }
}

fn try_recognize_pentagram(
    pts: &[Vec2; RESAMPLE_LEN],
    diag: f64,
    width: f32,
    opts: ShapeRecognizerOptions,
) -> Option<RecognizedShape> {
    let mut rdp_out = [Vec2::default(); RESAMPLE_LEN];
    let raw_len = rdp_open_iterative(pts, 0.045 * diag, &mut rdp_out);
    if raw_len < 5 {
        return None;
    }
    let mut verts = rdp_out;
    let mut vlen = raw_len;
    // Drop duplicate closing endpoint before cyclic merge.
    if vlen > 5 && pt_at(&verts, 0).dist(pt_at(&verts, vlen - 1)) < 0.16 * diag {
        vlen -= 1;
    }
    vlen = merge_close_cyclic_vertices(&mut verts, vlen, 0.08 * diag);
    vlen = prune_collinear_cyclic_vertices(&mut verts, vlen, 22.0);
    if vlen != 5 {
        return None;
    }

    let vslice = verts.get(..5)?;

    // Count pairwise intersections among the 5 star chords (must equal 5).
    let mut edge_crossings = 0_usize;
    for i in 0..5 {
        let a1 = pt_at(vslice, i);
        let a2 = pt_at(vslice, (i + 1) % 5);
        for j in (i + 2)..5 {
            if i == 0 && j == 4 {
                continue;
            }
            let b1 = pt_at(vslice, j);
            let b2 = pt_at(vslice, (j + 1) % 5);
            if segments_proper_intersect(a1, a2, b1, b2).is_some() {
                edge_crossings += 1;
            }
        }
    }
    if edge_crossings != 5 {
        return None;
    }

    // Verify sharp pentagram tip turns (~144 deg) and chord uniformity.
    let mut min_chord = f64::INFINITY;
    let mut max_chord = 0.0_f64;
    for i in 0..5 {
        let prev = pt_at(vslice, (i + 4) % 5);
        let cur = pt_at(vslice, i);
        let next = pt_at(vslice, (i + 1) % 5);
        let e1 = cur.sub(prev);
        let e2 = next.sub(cur);
        let l1 = e1.len();
        min_chord = min_chord.min(l1);
        max_chord = max_chord.max(l1);
        let turn_deg = det_atan2_f64(e1.cross(e2), e1.dot(e2)).abs().to_degrees();
        if !(112.0..=170.0).contains(&turn_deg) {
            return None;
        }
    }
    if max_chord <= 1e-6 || (min_chord / max_chord) < 0.50 {
        return None;
    }

    let analysis = analyze_polygon(pts, vslice);
    if analysis.rmse / diag > 0.075 {
        return None;
    }

    let center = snap_to_grid(centroid_of(vslice), opts.grid_spacing_pt);
    let mut r_sum = 0.0_f64;
    for &v in vslice {
        r_sum += v.dist(center);
    }
    let outer_r = (r_sum / 5.0).max(4.0);
    let inner_r = outer_r * PENTAGRAM_INNER_RATIO;
    let first_v = pt_at(vslice, 0);
    let base_angle = snap_angle_rad(
        det_atan2_f64(first_v.y - center.y, first_v.x - center.x),
        opts,
    );
    let conf = (0.82 + 0.18 * (1.0 - (analysis.rmse / diag) / 0.075).clamp(0.0, 1.0)) as f32;
    Some(build_star(
        center, outer_r, inner_r, base_angle, width, conf,
    ))
}

fn try_recognize_outline_star(
    verts: &[Vec2],
    analysis: PolygonAnalysis,
    diag: f64,
    width: f32,
    opts: ShapeRecognizerOptions,
) -> Option<RecognizedShape> {
    if verts.len() != 10 || analysis.corners != 5 || analysis.dents != 5 {
        return None;
    }
    if analysis.rmse / diag > 0.075 {
        return None;
    }

    let center = centroid_of(verts);
    let mut outer_pts = [Vec2::default(); 5];
    let mut outer_len = 0_usize;
    let mut outer_sum = 0.0_f64;
    let mut inner_sum = 0.0_f64;
    let mut inner_len = 0_usize;

    for i in 0..10 {
        let prev = pt_at(verts, (i + 9) % 10);
        let cur = pt_at(verts, i);
        let next = pt_at(verts, (i + 1) % 10);
        let e1 = cur.sub(prev);
        let e2 = next.sub(cur);
        let signed_turn = det_atan2_f64(analysis.winding_sign * e1.cross(e2), e1.dot(e2));
        let dist = cur.dist(center);
        if signed_turn > 0.0 {
            if outer_len < 5 {
                set_pt(&mut outer_pts, outer_len, cur);
                outer_len += 1;
                outer_sum += dist;
            }
        } else {
            inner_sum += dist;
            inner_len += 1;
        }
    }

    if outer_len != 5 || inner_len != 5 {
        return None;
    }
    let outer_r = outer_sum / 5.0;
    let inner_r = inner_sum / 5.0;
    if outer_r <= 4.0 || inner_r < 0.18 * outer_r || inner_r > 0.78 * outer_r {
        return None;
    }

    // Check radial consistency and angular spacing of outer tips.
    let mut angles = [0.0_f64; 5];
    let mut var_r = 0.0_f64;
    for i in 0..5 {
        let p = pt_at(&outer_pts, i);
        let dr = p.dist(center) - outer_r;
        var_r += dr * dr;
        set_f64(
            &mut angles,
            i,
            det_atan2_f64(p.y - center.y, p.x - center.x),
        );
    }
    if (var_r / 5.0).sqrt() / outer_r > 0.28 {
        return None;
    }
    angles.sort_by(f64::total_cmp);
    for i in 0..5 {
        let a0 = get_f64(&angles, i);
        let a1 = if i + 1 < 5 {
            get_f64(&angles, i + 1)
        } else {
            get_f64(&angles, 0) + TAU
        };
        let gap_deg = (a1 - a0).to_degrees();
        if !(35.0..=115.0).contains(&gap_deg) {
            return None;
        }
    }

    let snapped_center = snap_to_grid(center, opts.grid_spacing_pt);
    let base_angle = snap_angle_rad(get_f64(&angles, 0), opts);
    let conf = (0.80 + 0.20 * (1.0 - (analysis.rmse / diag) / 0.075).clamp(0.0, 1.0)) as f32;
    Some(build_star(
        snapped_center,
        outer_r,
        inner_r,
        base_angle,
        width,
        conf,
    ))
}

fn try_recognize_heart(
    pts: &[Vec2; RESAMPLE_LEN],
    verts: &[Vec2],
    analysis: PolygonAnalysis,
    diag: f64,
    width: f32,
    opts: ShapeRecognizerOptions,
) -> Option<RecognizedShape> {
    if analysis.dents != 1 || analysis.corners < 2 || analysis.corners > 8 {
        return None;
    }
    let dent_idx = analysis.first_dent_idx?;
    let cleft = pt_at(verts, dent_idx);
    let center = centroid_of(pts);

    // Find opposite apex maximizing distance along (cleft -> center) direction.
    let approx_dir = center.sub(cleft).normalized()?;
    let mut apex = pt_at(pts, 0);
    let mut best_proj = f64::NEG_INFINITY;
    for &p in pts {
        let proj = p.sub(cleft).dot(approx_dir);
        if proj > best_proj {
            best_proj = proj;
            apex = p;
        }
    }
    let cleft_to_apex = cleft.dist(apex);
    if cleft_to_apex < 0.42 * diag {
        return None;
    }

    let axis = apex.sub(cleft).normalized()?;
    let perp = axis.perp();

    // Verify both lobes rise behind the cleft and extend laterally on both sides.
    let mut min_along_pos = f64::INFINITY;
    let mut min_along_neg = f64::INFINITY;
    let mut min_along = f64::INFINITY;
    let mut max_along = f64::NEG_INFINITY;
    let mut max_pos_lat = 0.0_f64;
    let mut max_neg_lat = 0.0_f64;

    for &p in pts {
        let rel = p.sub(cleft);
        let along = rel.dot(axis);
        let lat = rel.dot(perp);
        min_along = min_along.min(along);
        max_along = max_along.max(along);
        if lat >= 0.0 {
            min_along_pos = min_along_pos.min(along);
            max_pos_lat = max_pos_lat.max(lat);
        } else {
            min_along_neg = min_along_neg.min(along);
            max_neg_lat = max_neg_lat.max(-lat);
        }
    }

    let cleft_depth = (-min_along_pos).min(-min_along_neg);
    if cleft_depth < 0.06 * diag || max_pos_lat < 0.22 * diag || max_neg_lat < 0.22 * diag {
        return None;
    }

    let span_w = max_pos_lat + max_neg_lat;
    let span_h = (max_along - min_along).max(1e-6);
    let aspect = span_w / span_h;
    if !(0.55..=1.75).contains(&aspect) {
        return None;
    }

    // Bilateral reflection symmetry across the cleft-to-apex line (requires >= 0.78).
    let mut sym_err_sum = 0.0_f64;
    for &p in pts {
        let rel = p.sub(cleft);
        let along = rel.dot(axis);
        let lat = rel.dot(perp);
        let reflected = cleft.add(axis.scale(along)).sub(perp.scale(lat));
        let mut min_d = f64::INFINITY;
        for &q in pts {
            min_d = min_d.min(reflected.dist(q));
        }
        sym_err_sum += min_d;
    }
    let mean_sym_err = sym_err_sum / (RESAMPLE_LEN as f64);
    let symmetry = (1.0 - mean_sym_err / (0.25 * diag)).clamp(0.0, 1.0);
    if symmetry < 0.78 {
        return None;
    }

    let box_center = cleft
        .add(axis.scale(f64::midpoint(min_along, max_along)))
        .add(perp.scale(0.5 * (max_pos_lat - max_neg_lat)));
    let snapped_center = snap_to_grid(box_center, opts.grid_spacing_pt);
    let raw_axis_angle = det_atan2_f64(axis.y, axis.x);
    let snapped_axis_angle = snap_angle_rad(raw_axis_angle, opts);
    let snapped_axis = Vec2::new(
        det_cos_f64(snapped_axis_angle),
        det_sin_f64(snapped_axis_angle),
    );
    let conf = (0.74 + 0.26 * ((symmetry - 0.78) / 0.22).clamp(0.0, 1.0)) as f32;
    Some(build_heart(
        snapped_center,
        snapped_axis,
        0.5 * span_w,
        0.5 * span_h,
        width,
        conf,
    ))
}

fn classify_quad(
    verts: &[Vec2],
    winding_sign: f64,
    width: f32,
    confidence: f32,
    opts: ShapeRecognizerOptions,
) -> Option<RecognizedShape> {
    if verts.len() != 4 {
        return None;
    }
    let mut all_right = true;
    let mut sides = [0.0_f64; 4];
    for i in 0..4 {
        let prev = pt_at(verts, (i + 3) % 4);
        let cur = pt_at(verts, i);
        let next = pt_at(verts, (i + 1) % 4);
        let e1 = prev.sub(cur);
        let e2 = next.sub(cur);
        let l1 = e1.len();
        let l2 = e2.len();
        set_f64(&mut sides, i, cur.dist(next));
        if l1 <= 1e-6 || l2 <= 1e-6 {
            return None;
        }
        let cos_a = (e1.dot(e2) / (l1 * l2)).clamp(-1.0, 1.0);
        let sin_a = (e1.cross(e2).abs() / (l1 * l2)).clamp(0.0, 1.0);
        let interior_deg = det_atan2_f64(sin_a, cos_a).to_degrees();
        if (interior_deg - 90.0).abs() > 18.0 {
            all_right = false;
        }
    }

    if !all_right {
        let snapped = [
            snap_to_grid(pt_at(verts, 0), opts.grid_spacing_pt),
            snap_to_grid(pt_at(verts, 1), opts.grid_spacing_pt),
            snap_to_grid(pt_at(verts, 2), opts.grid_spacing_pt),
            snap_to_grid(pt_at(verts, 3), opts.grid_spacing_pt),
        ];
        return Some(build_polygon(
            ShapeKind::Quadrilateral,
            &snapped,
            width,
            confidence,
        ));
    }

    let s0 = get_f64(&sides, 0);
    let s1 = get_f64(&sides, 1);
    let s2 = get_f64(&sides, 2);
    let s3 = get_f64(&sides, 3);
    let min_side = s0.min(s1).min(s2).min(s3);
    let max_side = s0.max(s1).max(s2).max(s3);
    let rect_w = f64::midpoint(s0, s2);
    let rect_h = f64::midpoint(s1, s3);
    let is_square = max_side > 1e-6
        && (min_side / max_side) >= 0.75
        && (rect_w.min(rect_h) / rect_w.max(rect_h).max(1e-6)) >= 0.85;

    let v0 = pt_at(verts, 0);
    let v1 = pt_at(verts, 1);
    let v2 = pt_at(verts, 2);
    let v3 = pt_at(verts, 3);
    let center = centroid_of(verts);

    let dir_u = v1.sub(v0).add(v2.sub(v3));
    let raw_theta = det_atan2_f64(dir_u.y, dir_u.x);
    let snapped_theta = snap_angle_rad(raw_theta, opts);
    let u = Vec2::new(det_cos_f64(snapped_theta), det_sin_f64(snapped_theta));
    let v = u.perp().scale(winding_sign);

    let (hw, hh, kind) = if is_square {
        let half = 0.25 * (rect_w + rect_h);
        (half, half, ShapeKind::Square)
    } else {
        (0.5 * rect_w, 0.5 * rect_h, ShapeKind::Rectangle)
    };

    let c0 = snap_to_grid(
        center.sub(u.scale(hw)).sub(v.scale(hh)),
        opts.grid_spacing_pt,
    );
    let c1 = snap_to_grid(
        center.add(u.scale(hw)).sub(v.scale(hh)),
        opts.grid_spacing_pt,
    );
    let c2 = snap_to_grid(
        center.add(u.scale(hw)).add(v.scale(hh)),
        opts.grid_spacing_pt,
    );
    let c3 = snap_to_grid(
        center.sub(u.scale(hw)).add(v.scale(hh)),
        opts.grid_spacing_pt,
    );

    Some(build_polygon(kind, &[c0, c1, c2, c3], width, confidence))
}

fn build_regular_polygon(
    kind: ShapeKind,
    verts: &[Vec2],
    winding_sign: f64,
    width: f32,
    confidence: f32,
    opts: ShapeRecognizerOptions,
) -> Option<RecognizedShape> {
    let n = verts.len();
    if !(5..=6).contains(&n) {
        return None;
    }
    let mut min_s = f64::INFINITY;
    let mut max_s = 0.0_f64;
    for i in 0..n {
        let l = pt_at(verts, i).dist(pt_at(verts, (i + 1) % n));
        min_s = min_s.min(l);
        max_s = max_s.max(l);
    }
    if max_s <= 1e-6 || min_s / max_s < 0.35 {
        return None;
    }

    let center = snap_to_grid(centroid_of(verts), opts.grid_spacing_pt);
    let mut r_sum = 0.0_f64;
    let mut sin_sum = 0.0_f64;
    let mut cos_sum = 0.0_f64;
    let step = winding_sign * TAU / (n as f64);

    for (i, &v) in verts.iter().enumerate() {
        r_sum += v.dist(center);
        let raw_ang = det_atan2_f64(v.y - center.y, v.x - center.x);
        let shifted = wrap_pi(raw_ang - (i as f64) * step);
        sin_sum += det_sin_f64(shifted);
        cos_sum += det_cos_f64(shifted);
    }

    let radius = (r_sum / (n as f64)).max(4.0);
    let base_angle = snap_angle_rad(det_atan2_f64(sin_sum, cos_sum), opts);
    let mut ideal = [Vec2::default(); 6];
    for i in 0..n {
        let theta = base_angle + (i as f64) * step;
        let p = Vec2::new(
            center.x + radius * det_cos_f64(theta),
            center.y + radius * det_sin_f64(theta),
        );
        set_pt(&mut ideal, i, snap_to_grid(p, opts.grid_spacing_pt));
    }
    Some(build_polygon(kind, ideal.get(..n)?, width, confidence))
}

fn sharp_corners_near_major_poles(
    pts: &[Vec2; RESAMPLE_LEN],
    sharp: SharpCornerSummary,
    fit: EllipseFit,
) -> bool {
    let axis_u = Vec2::new(det_cos_f64(fit.angle), det_sin_f64(fit.angle));
    for k in 0..sharp.count {
        let idx = sharp.indices.get(k).copied().unwrap_or(0);
        let rel = pt_at(pts, idx).sub(fit.center);
        let Some(dir) = rel.normalized() else {
            return false;
        };
        if dir.dot(axis_u).abs() < 0.85 {
            return false;
        }
    }
    true
}

fn try_recognize_circle_or_ellipse(
    pts: &[Vec2; RESAMPLE_LEN],
    circle_fit: Option<CircleFit>,
    ellipse_fit: Option<EllipseFit>,
    sharp: SharpCornerSummary,
    analysis: PolygonAnalysis,
    width: f32,
    opts: ShapeRecognizerOptions,
) -> Option<RecognizedShape> {
    if let Some(cf) = circle_fit {
        let poly_beats_circle = analysis.dents == 0
            && (analysis.corners == 5 || analysis.corners == 6)
            && sharp.count >= 2
            && (analysis.rmse / cf.radius) < 0.75 * cf.radial_err;
        if cf.radial_err <= 0.085 && sharp.count <= 1 && !poly_beats_circle {
            let conf = (0.76 + 0.24 * (1.0 - cf.radial_err / 0.085).clamp(0.0, 1.0)) as f32;
            let center = snap_to_grid(cf.center, opts.grid_spacing_pt);
            return Some(build_circle(center, cf.radius, width, conf));
        }
    }

    if let Some(ef) = ellipse_fit {
        let aspect = ef.semi_minor / ef.semi_major;
        let allowed_corners = sharp.count <= 1
            || (sharp.count == 2
                && aspect < 0.65
                && sharp_corners_near_major_poles(pts, sharp, ef));
        if ef.err <= 0.095 && aspect >= 0.20 && allowed_corners {
            let conf = (0.75 + 0.25 * (1.0 - ef.err / 0.095).clamp(0.0, 1.0)) as f32;
            let center = snap_to_grid(ef.center, opts.grid_spacing_pt);
            if aspect >= 0.88 {
                let r = f64::midpoint(ef.semi_major, ef.semi_minor);
                return Some(build_circle(center, r, width, conf));
            }
            let snapped_angle = snap_angle_rad(ef.angle, opts);
            return Some(build_ellipse(
                center,
                ef.semi_major,
                ef.semi_minor,
                snapped_angle,
                width,
                conf,
            ));
        }
    }
    None
}

fn try_recognize_convex_polygon(
    vslice: &[Vec2],
    analysis: PolygonAnalysis,
    diag: f64,
    width: f32,
    opts: ShapeRecognizerOptions,
) -> Option<RecognizedShape> {
    if analysis.dents != 0 || analysis.rmse / diag > 0.065 || analysis.max_err / diag > 0.14 {
        return None;
    }
    let conf = (0.76 + 0.24 * (1.0 - (analysis.rmse / diag) / 0.065).clamp(0.0, 1.0)) as f32;
    if conf < MIN_CONFIDENCE {
        return None;
    }
    match analysis.corners {
        3 if vslice.len() == 3 => {
            let tri = [
                snap_to_grid(pt_at(vslice, 0), opts.grid_spacing_pt),
                snap_to_grid(pt_at(vslice, 1), opts.grid_spacing_pt),
                snap_to_grid(pt_at(vslice, 2), opts.grid_spacing_pt),
            ];
            Some(build_polygon(ShapeKind::Triangle, &tri, width, conf))
        }
        4 if vslice.len() == 4 => classify_quad(vslice, analysis.winding_sign, width, conf, opts),
        5 if vslice.len() == 5 => build_regular_polygon(
            ShapeKind::Pentagon,
            vslice,
            analysis.winding_sign,
            width,
            conf,
            opts,
        ),
        6 if vslice.len() == 6 => build_regular_polygon(
            ShapeKind::Hexagon,
            vslice,
            analysis.winding_sign,
            width,
            conf,
            opts,
        ),
        _ => None,
    }
}

fn recognize_closed_shape(
    pts: &[Vec2; RESAMPLE_LEN],
    diag: f64,
    width: f32,
    opts: ShapeRecognizerOptions,
) -> Option<RecognizedShape> {
    // 1. Self-intersecting 5-crossing pentagram star check before crossing rejection.
    if opts.allow_heart_and_star {
        if let Some(star) = try_recognize_pentagram(pts, diag, width, opts) {
            if star.confidence >= MIN_CONFIDENCE {
                return Some(star);
            }
        }
    }

    // 2. Reject self-crossing scribbles / figure-8s / cursive loops (e.g. "e", "8").
    if count_raw_crossings(pts, diag) >= 1 {
        return None;
    }

    let smooth = smooth_closed(pts);
    let (net_turn, abs_turn) = closed_winding_metrics(&smooth);
    // 10-vertex star naturally has `abs_turn = 3 * TAU` (`5*144° + 5*72° = 1080°`);
    // convex shapes are further gated to `abs_turn <= 1.65 * TAU` below.
    if net_turn.abs() < 0.70 * TAU || net_turn.abs() > 1.35 * TAU || abs_turn > 3.9 * TAU {
        return None;
    }

    // Exclude the duplicate closing endpoint so seam repetition does not bias circle/ellipse fits.
    let unique_pts = pts.get(..RESAMPLE_LEN - 1).unwrap_or(pts);
    let circle_fit = fit_circle_kasa(unique_pts);
    let ellipse_fit = fit_ellipse_pca(unique_pts);
    let sharp = detect_sharp_corners(pts);

    let mut rdp_verts = [Vec2::default(); RESAMPLE_LEN];
    let vlen = simplify_closed_polygon(pts, diag, &mut rdp_verts);
    let vslice = rdp_verts.get(..vlen).unwrap_or(&[]);
    let analysis = analyze_polygon(pts, vslice);

    let circle_err = circle_fit.map_or(f64::INFINITY, |f| f.radial_err);
    let ellipse_err = ellipse_fit.map_or(f64::INFINITY, |f| f.err);

    // 3. Concave shapes (Heart and 10-vertex outline Star).
    if opts.allow_heart_and_star {
        if analysis.dents == 1 && circle_err > 0.085 && ellipse_err > 0.095 {
            if let Some(heart) = try_recognize_heart(pts, vslice, analysis, diag, width, opts) {
                if heart.confidence >= MIN_CONFIDENCE {
                    return Some(heart);
                }
            }
        }
        if analysis.corners == 5 && analysis.dents == 5 {
            if let Some(star) = try_recognize_outline_star(vslice, analysis, diag, width, opts) {
                if star.confidence >= MIN_CONFIDENCE {
                    return Some(star);
                }
            }
        }
    }

    // 4. Circle, Ellipse, and Convex Polygons.
    if abs_turn <= 1.65 * TAU {
        if let Some(curved) = try_recognize_circle_or_ellipse(
            pts,
            circle_fit,
            ellipse_fit,
            sharp,
            analysis,
            width,
            opts,
        ) {
            return Some(curved);
        }
        return try_recognize_convex_polygon(vslice, analysis, diag, width, opts);
    }

    None
}

// ============================================================================
// Public Recognition Entry Point
// ============================================================================

/// Recognizes a pure geometric [`RecognizedShape`] from raw [`StrokePoint`] samples without any
/// ML model (`< 0.5 ms`). Returns `None` for short strokes (`< 16 pt`), `< 4` points, non-finite
/// inputs, cursive handwriting, or shapes below the `0.72` confidence threshold.
#[must_use]
pub fn recognize_shape(
    points: &[StrokePoint],
    opts: ShapeRecognizerOptions,
) -> Option<RecognizedShape> {
    let (resampled, total_len, bbox, width) = validate_and_resample(points)?;
    let (is_closed, closed_pts) = classify_closed_and_trim(&resampled, total_len, bbox);

    let candidate = if is_closed {
        let closed_bbox = BBox::from_points(&closed_pts).unwrap_or(bbox);
        let closed_diag = closed_bbox.diag();
        if closed_diag < MIN_BBOX_DIAG_PT {
            return None;
        }
        // Try the repaired seam first; fall back to the raw contour for shapes it does not suit.
        recognize_closed_shape(&close_seam(&closed_pts), closed_diag, width, opts)
            .or_else(|| recognize_closed_shape(&closed_pts, closed_diag, width, opts))
    } else {
        let diag = bbox.diag();
        let smooth = smooth_open(&smooth_open(&resampled));
        try_recognize_line(&resampled, &smooth, diag, width, opts)
            .or_else(|| try_recognize_arrow(&resampled, &smooth, width, opts))
            .or_else(|| try_recognize_arc(&resampled, diag, width))
    };

    candidate.filter(|shape| shape.confidence >= MIN_CONFIDENCE)
}

// ============================================================================
// Explicit Shape Tool (`shape_from_drag`)
// ============================================================================

/// Builds an ideal shape from a press-drag-release gesture spanning `start` to `end`.
///
/// Closed shapes fill the dragged box. `constrain` (usually the Shift key) forces equal sides, and
/// snaps [`ShapeKind::Line`] and [`ShapeKind::Arrow`] to `15°` steps. [`ShapeKind::Square`],
/// [`ShapeKind::Circle`] and the regular polygons are always constrained.
///
/// Returns `None` for non-finite input, drags too small to be intentional, and kinds that have no
/// box construction ([`ShapeKind::Arc`], [`ShapeKind::Quadrilateral`], [`ShapeKind::Heart`]).
#[must_use]
pub fn shape_from_drag(
    kind: ShapeKind,
    start: [f32; 2],
    end: [f32; 2],
    width: f32,
    constrain: bool,
) -> Option<RecognizedShape> {
    let from = Vec2::from_f32(start)?;
    let to = Vec2::from_f32(end)?;
    let delta = to.sub(from);
    if delta.x.abs().max(delta.y.abs()) < MIN_DRAG_EXTENT_PT {
        return None;
    }
    let width = if width.is_finite() && width > 0.0 {
        width
    } else {
        DEFAULT_STROKE_WIDTH_PT
    };

    if matches!(kind, ShapeKind::Line | ShapeKind::Arrow) {
        let to = if constrain {
            let step = PI / 12.0;
            let angle = (det_atan2_f64(delta.y, delta.x) / step).round() * step;
            from.add(Vec2::new(det_cos_f64(angle), det_sin_f64(angle)).scale(delta.len()))
        } else {
            to
        };
        return Some(if kind == ShapeKind::Line {
            build_line(from, to, width, 1.0)
        } else {
            build_arrow(from, to, 0.22 * from.dist(to), width, 1.0)
        });
    }

    let equal_sides = constrain
        || matches!(
            kind,
            ShapeKind::Square
                | ShapeKind::Circle
                | ShapeKind::Pentagon
                | ShapeKind::Hexagon
                | ShapeKind::Star
        );
    let extent = if equal_sides {
        let side = delta.x.abs().max(delta.y.abs());
        Vec2::new(side.copysign(delta.x), side.copysign(delta.y))
    } else {
        delta
    };
    if extent.x.abs() < 1.0 || extent.y.abs() < 1.0 {
        return None;
    }
    let opposite = from.add(extent);
    let min = Vec2::new(from.x.min(opposite.x), from.y.min(opposite.y));
    let max = Vec2::new(from.x.max(opposite.x), from.y.max(opposite.y));
    let center = min.add(max).scale(0.5);
    let half = max.sub(min).scale(0.5);

    match kind {
        ShapeKind::Square | ShapeKind::Rectangle => {
            let kind = if equal_sides {
                ShapeKind::Square
            } else {
                ShapeKind::Rectangle
            };
            let verts = [min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)];
            Some(build_polygon(kind, &verts, width, 1.0))
        }
        ShapeKind::Triangle => {
            let verts = [Vec2::new(center.x, min.y), max, Vec2::new(min.x, max.y)];
            Some(build_polygon(kind, &verts, width, 1.0))
        }
        ShapeKind::Circle | ShapeKind::Ellipse => Some(if equal_sides {
            build_circle(center, half.x, width, 1.0)
        } else if half.x >= half.y {
            build_ellipse(center, half.x, half.y, 0.0, width, 1.0)
        } else {
            build_ellipse(center, half.y, half.x, FRAC_PI_2, width, 1.0)
        }),
        ShapeKind::Pentagon | ShapeKind::Hexagon => {
            let sides = if kind == ShapeKind::Pentagon { 5 } else { 6 };
            let mut verts = [Vec2::default(); 6];
            for i in 0..sides {
                let theta = TAU * (i as f64) / (sides as f64) - FRAC_PI_2;
                let dir = Vec2::new(det_cos_f64(theta), det_sin_f64(theta));
                set_pt(&mut verts, i, center.add(dir.scale(half.x)));
            }
            Some(build_polygon(kind, verts.get(..sides)?, width, 1.0))
        }
        ShapeKind::Star => Some(build_star(
            center,
            half.x,
            half.x * PENTAGRAM_INNER_RATIO,
            -FRAC_PI_2,
            width,
            1.0,
        )),
        ShapeKind::Line
        | ShapeKind::Arrow
        | ShapeKind::Arc
        | ShapeKind::Quadrilateral
        | ShapeKind::Heart => None,
    }
}

// ============================================================================
// Live Anchor Dragging (`rebuild_shape_from_anchor`)
// ============================================================================

fn anchor_vec2(anchors: &[ShapeAnchor], id: u8) -> Option<Vec2> {
    anchors
        .iter()
        .find(|a| a.id == id)
        .and_then(|a| Vec2::from_f32(a.pos))
}

fn circumcircle_arc(start: Vec2, mid: Vec2, end: Vec2, width: f32, conf: f32) -> RecognizedShape {
    let d =
        2.0 * (start.x * (mid.y - end.y) + mid.x * (end.y - start.y) + end.x * (start.y - mid.y));
    let chord = start.dist(end);
    if !d.is_finite() || d.abs() < 1e-6 * chord.max(1.0) {
        return RecognizedShape {
            kind: ShapeKind::Arc,
            confidence: conf,
            is_closed: false,
            snapped_points: vec![
                stroke_point(start, width),
                stroke_point(mid, width),
                stroke_point(end, width),
            ],
            anchors: vec![
                ShapeAnchor {
                    id: 0,
                    pos: start.to_f32(),
                    kind: AnchorKind::Vertex,
                },
                ShapeAnchor {
                    id: 1,
                    pos: mid.to_f32(),
                    kind: AnchorKind::ArcControl,
                },
                ShapeAnchor {
                    id: 2,
                    pos: end.to_f32(),
                    kind: AnchorKind::Vertex,
                },
            ],
            fill_polygon: None,
        };
    }

    let s2 = start.x * start.x + start.y * start.y;
    let m2 = mid.x * mid.x + mid.y * mid.y;
    let e2 = end.x * end.x + end.y * end.y;
    let ux = (s2 * (mid.y - end.y) + m2 * (end.y - start.y) + e2 * (start.y - mid.y)) / d;
    let uy = (s2 * (end.x - mid.x) + m2 * (start.x - end.x) + e2 * (mid.x - start.x)) / d;
    let center = Vec2::new(ux, uy);
    let radius = center.dist(start);
    if !radius.is_finite() || radius < 1.0 || radius > 1000.0 * chord.max(10.0) {
        return RecognizedShape {
            kind: ShapeKind::Arc,
            confidence: conf,
            is_closed: false,
            snapped_points: vec![
                stroke_point(start, width),
                stroke_point(mid, width),
                stroke_point(end, width),
            ],
            anchors: vec![
                ShapeAnchor {
                    id: 0,
                    pos: start.to_f32(),
                    kind: AnchorKind::Vertex,
                },
                ShapeAnchor {
                    id: 1,
                    pos: mid.to_f32(),
                    kind: AnchorKind::ArcControl,
                },
                ShapeAnchor {
                    id: 2,
                    pos: end.to_f32(),
                    kind: AnchorKind::Vertex,
                },
            ],
            fill_polygon: None,
        };
    }

    let a_start = det_atan2_f64(start.y - center.y, start.x - center.x);
    let a_mid = det_atan2_f64(mid.y - center.y, mid.x - center.x);
    let a_end = det_atan2_f64(end.y - center.y, end.x - center.x);

    let ccw_mid = (a_mid - a_start).rem_euclid(TAU);
    let ccw_end = (a_end - a_start).rem_euclid(TAU);
    let sweep = if ccw_mid < ccw_end {
        ccw_end
    } else {
        ccw_end - TAU
    };
    build_arc(center, radius, a_start, sweep, width, conf)
}

fn rebuild_rect_or_square(
    shape: &RecognizedShape,
    anchor_id: u8,
    target: Vec2,
    width: f32,
) -> RecognizedShape {
    let idx = usize::from(anchor_id);
    if idx >= 4 {
        return shape.clone();
    }
    let (Some(v0), Some(v1), Some(v2), Some(v3)) = (
        anchor_vec2(&shape.anchors, 0),
        anchor_vec2(&shape.anchors, 1),
        anchor_vec2(&shape.anchors, 2),
        anchor_vec2(&shape.anchors, 3),
    ) else {
        return shape.clone();
    };
    let old = [v0, v1, v2, v3];
    let opp_idx = (idx + 2) % 4;
    let next_idx = (idx + 1) % 4;
    let prev_idx = (idx + 3) % 4;
    let opp = pt_at(&old, opp_idx);

    let u = pt_at(&old, next_idx)
        .sub(opp)
        .normalized()
        .or_else(|| v1.sub(v0).normalized())
        .unwrap_or(Vec2::new(1.0, 0.0));
    let raw_v = pt_at(&old, prev_idx).sub(opp);
    let v_orth = raw_v.sub(u.scale(raw_v.dot(u)));
    let v = v_orth.normalized().unwrap_or_else(|| u.perp());

    let diag = target.sub(opp);
    let mut du = diag.dot(u);
    let mut dv = diag.dot(v);

    if shape.kind == ShapeKind::Square {
        let side = du.abs().max(dv.abs()).max(1.0);
        du = if du < 0.0 { -side } else { side };
        dv = if dv < 0.0 { -side } else { side };
    }

    let mut updated = old;
    set_pt(&mut updated, opp_idx, opp);
    set_pt(&mut updated, next_idx, opp.add(u.scale(du)));
    set_pt(&mut updated, prev_idx, opp.add(v.scale(dv)));
    set_pt(&mut updated, idx, opp.add(u.scale(du)).add(v.scale(dv)));

    build_polygon(shape.kind, &updated, width, shape.confidence)
}

fn rebuild_ellipse_from_anchor(
    shape: &RecognizedShape,
    anchor_id: u8,
    target: Vec2,
    width: f32,
) -> RecognizedShape {
    let (Some(center), Some(h1), Some(h2)) = (
        anchor_vec2(&shape.anchors, 0),
        anchor_vec2(&shape.anchors, 1),
        anchor_vec2(&shape.anchors, 2),
    ) else {
        return shape.clone();
    };
    match anchor_id {
        0 => {
            let semi_major = center.dist(h1).max(1.0);
            let semi_minor = center.dist(h2).max(1.0);
            let angle = det_atan2_f64(h1.y - center.y, h1.x - center.x);
            build_ellipse(
                target,
                semi_major,
                semi_minor,
                angle,
                width,
                shape.confidence,
            )
        }
        1 => {
            let semi_major = center.dist(target).max(1.0);
            let semi_minor = center.dist(h2).max(1.0);
            let angle = det_atan2_f64(target.y - center.y, target.x - center.x);
            build_ellipse(
                center,
                semi_major,
                semi_minor,
                angle,
                width,
                shape.confidence,
            )
        }
        2 => {
            let semi_major = center.dist(h1).max(1.0);
            let semi_minor = center.dist(target).max(1.0);
            let angle = det_atan2_f64(target.y - center.y, target.x - center.x) - FRAC_PI_2;
            build_ellipse(
                center,
                semi_major,
                semi_minor,
                angle,
                width,
                shape.confidence,
            )
        }
        _ => shape.clone(),
    }
}

fn rebuild_star_from_anchor(
    shape: &RecognizedShape,
    anchor_id: u8,
    target: Vec2,
    width: f32,
) -> RecognizedShape {
    let (Some(center), Some(outer_h), Some(inner_h)) = (
        anchor_vec2(&shape.anchors, 0),
        anchor_vec2(&shape.anchors, 1),
        anchor_vec2(&shape.anchors, 2),
    ) else {
        return shape.clone();
    };
    let old_outer = center.dist(outer_h).max(2.0);
    let old_inner = center.dist(inner_h).max(1.0);
    let old_angle = det_atan2_f64(outer_h.y - center.y, outer_h.x - center.x);

    match anchor_id {
        0 => build_star(
            target,
            old_outer,
            old_inner,
            old_angle,
            width,
            shape.confidence,
        ),
        1 => {
            let new_outer = center.dist(target).max(2.0);
            let ratio = (old_inner / old_outer).clamp(0.18, 0.80);
            let new_angle = det_atan2_f64(target.y - center.y, target.x - center.x);
            build_star(
                center,
                new_outer,
                new_outer * ratio,
                new_angle,
                width,
                shape.confidence,
            )
        }
        2 => {
            let new_inner = center
                .dist(target)
                .clamp(0.15 * old_outer, 0.85 * old_outer);
            build_star(
                center,
                old_outer,
                new_inner,
                old_angle,
                width,
                shape.confidence,
            )
        }
        _ => shape.clone(),
    }
}

fn rebuild_heart_from_anchor(
    shape: &RecognizedShape,
    anchor_id: u8,
    target: Vec2,
    width: f32,
) -> RecognizedShape {
    let (Some(center), Some(apex), Some(right_h)) = (
        anchor_vec2(&shape.anchors, 0),
        anchor_vec2(&shape.anchors, 1),
        anchor_vec2(&shape.anchors, 2),
    ) else {
        return shape.clone();
    };
    let old_axis = apex.sub(center).normalized().unwrap_or(Vec2::new(0.0, 1.0));
    let old_h = center.dist(apex).max(4.0);
    let old_w = center.dist(right_h).max(4.0);

    match anchor_id {
        0 => build_heart(target, old_axis, old_w, old_h, width, shape.confidence),
        1 => {
            let new_axis = target.sub(center).normalized().unwrap_or(old_axis);
            let new_h = center.dist(target).max(4.0);
            build_heart(center, new_axis, old_w, new_h, width, shape.confidence)
        }
        2 => {
            let new_w = center.dist(target).max(4.0);
            build_heart(center, old_axis, new_w, old_h, width, shape.confidence)
        }
        _ => shape.clone(),
    }
}

fn rebuild_circle_from_anchor(
    shape: &RecognizedShape,
    anchor_id: u8,
    target: Vec2,
    width: f32,
) -> RecognizedShape {
    let (Some(center), Some(handle)) = (
        anchor_vec2(&shape.anchors, 0),
        anchor_vec2(&shape.anchors, 1),
    ) else {
        return shape.clone();
    };
    if anchor_id == 0 {
        let delta = target.sub(center);
        let radius = center.dist(handle).max(1.0);
        let mut rebuilt = build_circle(target, radius, width, shape.confidence);
        if let Some(h) = rebuilt.anchors.get_mut(1) {
            h.pos = handle.add(delta).to_f32();
        }
        rebuilt
    } else {
        let radius = center.dist(target).max(1.0);
        let mut rebuilt = build_circle(center, radius, width, shape.confidence);
        if let Some(h) = rebuilt.anchors.get_mut(1) {
            h.pos = target.to_f32();
        }
        rebuilt
    }
}

fn rebuild_arrow_from_anchor(
    shape: &RecognizedShape,
    anchor_id: u8,
    target: Vec2,
    width: f32,
) -> RecognizedShape {
    let (Some(p0), Some(p1)) = (
        anchor_vec2(&shape.anchors, 0),
        anchor_vec2(&shape.anchors, 1),
    ) else {
        return shape.clone();
    };
    let old_head = shape
        .snapped_points
        .get(1)
        .zip(shape.snapped_points.get(2))
        .map_or(20.0, |(t, w)| {
            det_hypot_f64(f64::from(w.x - t.x), f64::from(w.y - t.y))
        });
    let (tail, tip) = if anchor_id == 0 {
        (target, p1)
    } else {
        (p0, target)
    };
    build_arrow(tail, tip, old_head, width, shape.confidence)
}

/// Rebuilds a [`RecognizedShape`] after the user drags the handle identified by `anchor_id` to
/// `new_pos`. Non-finite `new_pos` or unknown `anchor_id` safely return an unchanged clone.
#[must_use]
pub fn rebuild_shape_from_anchor(
    shape: &RecognizedShape,
    anchor_id: u8,
    new_pos: [f32; 2],
) -> RecognizedShape {
    let Some(target) = Vec2::from_f32(new_pos) else {
        return shape.clone();
    };
    if !shape.anchors.iter().any(|a| a.id == anchor_id) {
        return shape.clone();
    }
    let width = median_width(&shape.snapped_points);

    match shape.kind {
        ShapeKind::Line => {
            let (Some(p0), Some(p1)) = (
                anchor_vec2(&shape.anchors, 0),
                anchor_vec2(&shape.anchors, 1),
            ) else {
                return shape.clone();
            };
            let (start, end) = if anchor_id == 0 {
                (target, p1)
            } else {
                (p0, target)
            };
            build_line(start, end, width, shape.confidence)
        }
        ShapeKind::Arrow => rebuild_arrow_from_anchor(shape, anchor_id, target, width),
        ShapeKind::Arc => {
            let (Some(p0), Some(p1), Some(p2)) = (
                anchor_vec2(&shape.anchors, 0),
                anchor_vec2(&shape.anchors, 1),
                anchor_vec2(&shape.anchors, 2),
            ) else {
                return shape.clone();
            };
            let (start, mid, end) = match anchor_id {
                0 => (target, p1, p2),
                1 => (p0, target, p2),
                2 => (p0, p1, target),
                _ => return shape.clone(),
            };
            circumcircle_arc(start, mid, end, width, shape.confidence)
        }
        ShapeKind::Circle => rebuild_circle_from_anchor(shape, anchor_id, target, width),
        ShapeKind::Ellipse => rebuild_ellipse_from_anchor(shape, anchor_id, target, width),
        ShapeKind::Square | ShapeKind::Rectangle => {
            rebuild_rect_or_square(shape, anchor_id, target, width)
        }
        ShapeKind::Triangle
        | ShapeKind::Quadrilateral
        | ShapeKind::Pentagon
        | ShapeKind::Hexagon => {
            let mut verts = Vec::with_capacity(shape.anchors.len());
            for a in &shape.anchors {
                if a.id == anchor_id {
                    verts.push(target);
                } else if let Some(v) = Vec2::from_f32(a.pos) {
                    verts.push(v);
                }
            }
            if verts.len() < 3 {
                shape.clone()
            } else {
                build_polygon(shape.kind, &verts, width, shape.confidence)
            }
        }
        ShapeKind::Star => rebuild_star_from_anchor(shape, anchor_id, target, width),
        ShapeKind::Heart => rebuild_heart_from_anchor(shape, anchor_id, target, width),
    }
}

#[cfg(test)]
mod tests {
    use core::f64::consts::{PI, TAU};

    use super::*;

    fn pt(x: f64, y: f64, width: f32) -> StrokePoint {
        StrokePoint {
            x: x as f32,
            y: y as f32,
            width,
            force: 0.5,
            tilt_packed: 0,
            dt_micros: 4167,
        }
    }

    fn jitter(idx: usize, scale: f64) -> (f64, f64) {
        let t = idx as f64;
        let dx = (t * 1.73 + 0.4).sin() * scale;
        let dy = (t * 2.17 + 1.1).cos() * scale;
        (dx, dy)
    }

    fn sample_polyline(
        verts: &[(f64, f64)],
        samples_per_seg: usize,
        jitter_amp: f64,
    ) -> Vec<StrokePoint> {
        let mut out = Vec::new();
        let mut counter = 0usize;
        for pair in verts.windows(2) {
            let (x0, y0) = pair[0];
            let (x1, y1) = pair[1];
            for s in 0..samples_per_seg {
                let u = s as f64 / samples_per_seg as f64;
                let (jx, jy) = jitter(counter, jitter_amp);
                out.push(pt(x0 + (x1 - x0) * u + jx, y0 + (y1 - y0) * u + jy, 3.5));
                counter += 1;
            }
        }
        if let Some(&(lx, ly)) = verts.last() {
            out.push(pt(lx, ly, 3.5));
        }
        out
    }

    #[test]
    fn hold_still_detector_triggers_at_450ms_and_resets_on_drift_or_speed() {
        let mut det = HoldStillDetector::new(HoldDetectorConfig::default());
        assert!(!det.update([100.0, 100.0], 2.0, 0.0, 60.0));
        assert!(!det.update([101.0, 100.5], 1.5, 0.440, 60.0));
        assert!(!det.is_triggered());
        assert!(det.update([101.0, 100.5], 1.0, 0.455, 60.0));
        assert!(det.is_triggered());

        det.reset();
        assert!(!det.is_triggered());
        assert!(!det.update([100.0, 100.0], 1.0, 0.0, 60.0));
        assert!(!det.update([106.0, 100.0], 1.0, 0.300, 60.0));
        assert!(!det.update([106.0, 100.0], 1.0, 0.460, 60.0));
        assert!(det.update([106.0, 100.0], 1.0, 0.755, 60.0));

        det.reset();
        assert!(!det.update([50.0, 50.0], 0.0, 0.0, 10.0));
        assert!(!det.update([50.0, 50.0], 0.0, 2.0, 10.0));
        assert!(!det.update([f64::NAN, 50.0], 0.0, 3.0, 80.0));
    }

    #[test]
    fn recognize_open_shapes_line_arrow_arc() {
        let opts = ShapeRecognizerOptions::default();

        // Line tilted 3 deg from 45 deg
        let ang = 48.0_f64.to_radians();
        let line = sample_polyline(
            &[(0.0, 0.0), (160.0 * ang.cos(), 160.0 * ang.sin())],
            32,
            1.5,
        );
        let r_line = recognize_shape(&line, opts).expect("line recognized");
        assert_eq!(r_line.kind, ShapeKind::Line);
        assert!(!r_line.is_closed);
        assert!(r_line.confidence >= 0.72);
        let p0 = r_line.snapped_points[0];
        let p1 = *r_line.snapped_points.last().expect("end");
        let snapped_deg = f64::from(p1.y - p0.y)
            .atan2(f64::from(p1.x - p0.x))
            .to_degrees();
        assert!((snapped_deg - 45.0).abs() < 0.25, "got {snapped_deg}");

        // Arrow: tail -> tip -> wing1 -> tip -> wing2
        let tail = (0.0, 0.0);
        let tip = (180.0, 0.0);
        let head = 34.0;
        let a1 = (180.0 - 30.0_f64).to_radians();
        let a2 = (180.0 + 30.0_f64).to_radians();
        let w1 = (tip.0 + head * a1.cos(), tip.1 + head * a1.sin());
        let w2 = (tip.0 + head * a2.cos(), tip.1 + head * a2.sin());
        let arrow = sample_polyline(&[tail, tip, w1, tip, w2], 14, 1.2);
        let r_arrow = recognize_shape(&arrow, opts).expect("arrow recognized");
        assert_eq!(r_arrow.kind, ShapeKind::Arrow);
        assert!(!r_arrow.is_closed);

        // Arc: 140 degrees
        let mut arc = Vec::new();
        for i in 0..=48 {
            let t = i as f64 / 48.0;
            let th = t * 140.0_f64.to_radians();
            let (jx, jy) = jitter(i, 1.5);
            arc.push(pt(
                100.0 + 90.0 * th.cos() + jx,
                100.0 + 90.0 * th.sin() + jy,
                3.0,
            ));
        }
        let r_arc = recognize_shape(&arc, opts).expect("arc recognized");
        assert_eq!(r_arc.kind, ShapeKind::Arc);
        assert!(!r_arc.is_closed);
    }

    #[test]
    fn recognize_closed_circle_and_ellipse() {
        let opts = ShapeRecognizerOptions::default();

        // Circle
        let mut circle = Vec::new();
        for i in 0..=64 {
            let th = TAU * (i as f64 / 64.0);
            let (jx, jy) = jitter(i, 1.8);
            circle.push(pt(
                120.0 + 80.0 * th.cos() + jx,
                120.0 + 80.0 * th.sin() + jy,
                2.5,
            ));
        }
        assert_eq!(
            recognize_shape(&circle, opts).expect("circle").kind,
            ShapeKind::Circle
        );

        // Ellipse (b/a = 0.45, rotated 30 deg)
        let rot = 30.0_f64.to_radians();
        let mut ellipse = Vec::new();
        for i in 0..=64 {
            let th = TAU * (i as f64 / 64.0);
            let lx = 110.0 * th.cos();
            let ly = 50.0 * th.sin();
            let (jx, jy) = jitter(i, 1.5);
            ellipse.push(pt(
                100.0 + lx * rot.cos() - ly * rot.sin() + jx,
                100.0 + lx * rot.sin() + ly * rot.cos() + jy,
                2.5,
            ));
        }
        assert_eq!(
            recognize_shape(&ellipse, opts).expect("ellipse").kind,
            ShapeKind::Ellipse
        );
    }

    #[test]
    fn recognize_closed_polygons() {
        let opts = ShapeRecognizerOptions::default();

        // Triangle
        let tri = sample_polyline(
            &[(0.0, 0.0), (140.0, 0.0), (70.0, 120.0), (0.0, 0.0)],
            16,
            1.5,
        );
        assert_eq!(
            recognize_shape(&tri, opts).expect("triangle").kind,
            ShapeKind::Triangle
        );

        // Square
        let sq = sample_polyline(
            &[
                (0.0, 0.0),
                (120.0, 0.0),
                (120.0, 118.0),
                (0.0, 118.0),
                (0.0, 0.0),
            ],
            14,
            1.5,
        );
        assert_eq!(
            recognize_shape(&sq, opts).expect("square").kind,
            ShapeKind::Square
        );

        // Rectangle
        let rect = sample_polyline(
            &[
                (0.0, 0.0),
                (180.0, 0.0),
                (180.0, 80.0),
                (0.0, 80.0),
                (0.0, 0.0),
            ],
            14,
            1.5,
        );
        assert_eq!(
            recognize_shape(&rect, opts).expect("rectangle").kind,
            ShapeKind::Rectangle
        );

        // Quadrilateral (trapezoid)
        let quad = sample_polyline(
            &[
                (0.0, 0.0),
                (180.0, 0.0),
                (135.0, 100.0),
                (30.0, 100.0),
                (0.0, 0.0),
            ],
            14,
            1.5,
        );
        assert_eq!(
            recognize_shape(&quad, opts).expect("quadrilateral").kind,
            ShapeKind::Quadrilateral
        );

        // Pentagon
        let mut pent_v = Vec::new();
        for i in 0..=5 {
            let th = -PI * 0.5 + TAU * (f64::from(i) / 5.0);
            pent_v.push((100.0 + 90.0 * th.cos(), 100.0 + 90.0 * th.sin()));
        }
        let pent = sample_polyline(&pent_v, 14, 1.2);
        assert_eq!(
            recognize_shape(&pent, opts).expect("pentagon").kind,
            ShapeKind::Pentagon
        );

        // Hexagon
        let mut hex_v = Vec::new();
        for i in 0..=6 {
            let th = TAU * (f64::from(i) / 6.0);
            hex_v.push((100.0 + 90.0 * th.cos(), 100.0 + 90.0 * th.sin()));
        }
        let hex = sample_polyline(&hex_v, 12, 1.2);
        assert_eq!(
            recognize_shape(&hex, opts).expect("hexagon").kind,
            ShapeKind::Hexagon
        );
    }

    #[test]
    fn recognize_star_and_heart_and_reject_cursive() {
        let opts = ShapeRecognizerOptions::default();

        // 10-vertex outline star
        let mut star_v = Vec::new();
        for i in 0..=10 {
            let th = -PI * 0.5 + TAU * (f64::from(i) / 10.0);
            let r = if i % 2 == 0 { 100.0 } else { 42.0 };
            star_v.push((150.0 + r * th.cos(), 150.0 + r * th.sin()));
        }
        let star = sample_polyline(&star_v, 8, 1.0);
        assert_eq!(
            recognize_shape(&star, opts).expect("outline star").kind,
            ShapeKind::Star
        );

        // 5-crossing pentagram star
        let mut penta_v = Vec::new();
        for k in 0..=5 {
            let idx = (k * 2) % 5;
            let th = -PI * 0.5 + TAU * (f64::from(idx) / 5.0);
            penta_v.push((150.0 + 100.0 * th.cos(), 150.0 + 100.0 * th.sin()));
        }
        let pentagram = sample_polyline(&penta_v, 14, 1.2);
        assert_eq!(
            recognize_shape(&pentagram, opts)
                .expect("pentagram star")
                .kind,
            ShapeKind::Star
        );

        // Parametric heart (Y-up and Y-down)
        let mut heart_up = Vec::new();
        let mut heart_down = Vec::new();
        for i in 0..=72 {
            let t = TAU * (i as f64 / 72.0);
            let x = 6.0 * (16.0 * t.sin().powi(3));
            let y = 6.0
                * (13.0 * t.cos()
                    - 5.0 * (2.0 * t).cos()
                    - 2.0 * (3.0 * t).cos()
                    - (4.0 * t).cos());
            let (jx, jy) = jitter(i, 1.5);
            heart_up.push(pt(200.0 + x + jx, 200.0 + y + jy, 3.0));
            heart_down.push(pt(200.0 + x + jx, 200.0 - y + jy, 3.0));
        }
        assert_eq!(
            recognize_shape(&heart_up, opts).expect("heart up").kind,
            ShapeKind::Heart
        );
        assert_eq!(
            recognize_shape(&heart_down, opts).expect("heart down").kind,
            ShapeKind::Heart
        );

        // Cursive "minimum" / "m" must return None
        let mut cursive_m = Vec::new();
        for i in 0..120 {
            let t = f64::from(i) / 119.0;
            let x = 20.0 + t * 180.0;
            let y = 100.0 - 45.0 * (t * 6.0 * PI).sin().abs();
            cursive_m.push(pt(x, y, 2.0));
        }
        assert!(recognize_shape(&cursive_m, opts).is_none());
    }

    #[test]
    fn anchor_drag_and_undo_payload() {
        let opts = ShapeRecognizerOptions::default();
        let rect = sample_polyline(
            &[
                (0.0, 0.0),
                (160.0, 0.0),
                (160.0, 80.0),
                (0.0, 80.0),
                (0.0, 0.0),
            ],
            12,
            0.5,
        );
        let recognized = recognize_shape(&rect, opts).expect("rect");
        assert_eq!(recognized.kind, ShapeKind::Rectangle);
        let dragged = rebuild_shape_from_anchor(&recognized, 1, [200.0, -20.0]);
        assert_eq!(dragged.kind, ShapeKind::Rectangle);
        assert!((dragged.anchors[1].pos[0] - 200.0).abs() < 1e-2);
        assert!((dragged.anchors[1].pos[1] + 20.0).abs() < 1e-2);

        // NaN drag returns unchanged clone safely
        let unchanged = rebuild_shape_from_anchor(&recognized, 1, [f32::NAN, 10.0]);
        assert_eq!(unchanged, recognized);

        let payload = ReplaceStrokeWithShape::new([1; 16], [2; 16], rect, recognized);
        assert_ne!(payload.replacement_points(), []);
        let bounds = payload.dirty_bounds_pt().expect("finite bounds");
        assert!(bounds[0] < bounds[2] && bounds[1] < bounds[3]);
    }

    #[test]
    fn stress_3pct_jitter_windings_mid_edge_starts_and_snapping() {
        let opts = ShapeRecognizerOptions::default();

        // 0°, 15°, 45°, 90° angle snapping from 3° tilt
        for target_deg in [0.0_f64, 15.0, 45.0, 90.0] {
            let tilted = (target_deg + 3.0).to_radians();
            let line = sample_polyline(
                &[
                    (20.0, 20.0),
                    (20.0 + 180.0 * tilted.cos(), 20.0 + 180.0 * tilted.sin()),
                ],
                40,
                3.0,
            );
            let res = recognize_shape(&line, opts).expect("snapped line");
            assert_eq!(res.kind, ShapeKind::Line);
            let p0 = res.snapped_points[0];
            let p1 = *res.snapped_points.last().expect("p1");
            let deg = f64::from(p1.y - p0.y)
                .atan2(f64::from(p1.x - p0.x))
                .to_degrees();
            assert!(
                (deg - target_deg).abs() < 0.25,
                "target {target_deg}, got {deg}"
            );
        }

        // Grid snapping
        let grid_opts = ShapeRecognizerOptions {
            grid_spacing_pt: Some(10.0),
            ..opts
        };
        let rect = sample_polyline(
            &[
                (12.0, 18.0),
                (152.0, 18.0),
                (152.0, 98.0),
                (12.0, 98.0),
                (12.0, 18.0),
            ],
            14,
            1.5,
        );
        let snapped_rect = recognize_shape(&rect, grid_opts).expect("grid rect");
        assert_eq!(snapped_rect.kind, ShapeKind::Rectangle);
        for a in &snapped_rect.anchors {
            assert!((a.pos[0] % 10.0).abs() < 1e-3 || (10.0 - (a.pos[0] % 10.0).abs()) < 1e-3);
            assert!((a.pos[1] % 10.0).abs() < 1e-3 || (10.0 - (a.pos[1] % 10.0).abs()) < 1e-3);
        }

        // Square started mid-edge in CW order with 3% jitter (~4.2 pt on 140 pt side)
        let sq_mid = sample_polyline(
            &[
                (70.0, 0.0),
                (140.0, 0.0),
                (140.0, 140.0),
                (0.0, 140.0),
                (0.0, 0.0),
                (70.0, 0.0),
            ],
            14,
            3.5,
        );
        assert_eq!(
            recognize_shape(&sq_mid, opts)
                .expect("mid-edge square")
                .kind,
            ShapeKind::Square
        );

        // Hand-drawn 2-lobe heart starting at top cleft
        let mut hand_heart = Vec::new();
        for i in 0..=32 {
            let t = f64::from(i) / 32.0;
            // Left lobe from cleft (0, 20) up to (-55, 75) down to apex (0, -85)
            let ang = PI * t;
            let x = -55.0 * ang.sin() - 10.0 * (2.0 * ang).sin();
            let y = 20.0 + 60.0 * (PI * t).sin() - 105.0 * t * t;
            hand_heart.push(pt(200.0 + x, 200.0 + y, 3.0));
        }
        for i in 1..=32 {
            let t = f64::from(i) / 32.0;
            let u = 1.0 - t;
            let ang = PI * u;
            let x = 55.0 * ang.sin() + 10.0 * (2.0 * ang).sin();
            let y = 20.0 + 60.0 * (PI * u).sin() - 105.0 * u * u;
            hand_heart.push(pt(200.0 + x, 200.0 + y, 3.0));
        }
        assert_eq!(
            recognize_shape(&hand_heart, opts).expect("hand heart").kind,
            ShapeKind::Heart
        );

        // allow_heart_and_star = false disables Star/Heart
        let no_fancy = ShapeRecognizerOptions {
            allow_heart_and_star: false,
            ..opts
        };
        assert_ne!(
            recognize_shape(&hand_heart, no_fancy).map(|s| s.kind),
            Some(ShapeKind::Heart)
        );
    }

    #[test]
    fn reject_cursive_words_figure8_punctuation_and_degenerate_inputs() {
        let opts = ShapeRecognizerOptions::default();

        // Degenerate inputs
        assert!(recognize_shape(&[], opts).is_none());
        assert!(recognize_shape(&[pt(0.0, 0.0, 2.0); 3], opts).is_none());
        assert!(recognize_shape(&[pt(10.0, 10.0, 2.0); 20], opts).is_none());
        assert!(recognize_shape(
            &[
                pt(0.0, 0.0, 2.0),
                pt(f64::NAN, 10.0, 2.0),
                pt(40.0, 20.0, 2.0),
                pt(80.0, 30.0, 2.0),
            ],
            opts
        )
        .is_none());

        // Short punctuation (< 16 pt)
        let comma = sample_polyline(&[(0.0, 0.0), (4.0, 5.0), (2.0, 11.0)], 4, 0.0);
        assert!(recognize_shape(&comma, opts).is_none());

        // Cursive "hello" (5 tall/short loops)
        let mut hello = Vec::new();
        for i in 0..200 {
            let t = f64::from(i) / 199.0;
            let x = 10.0 + t * 260.0 + 14.0 * (t * 10.0 * PI).cos();
            let y = 100.0 - 55.0 * (t * 10.0 * PI).sin();
            hello.push(pt(x, y, 2.0));
        }
        assert!(recognize_shape(&hello, opts).is_none());

        // Cursive "w"
        let w_stroke = sample_polyline(
            &[
                (0.0, 0.0),
                (25.0, 70.0),
                (50.0, 20.0),
                (75.0, 70.0),
                (100.0, 0.0),
            ],
            12,
            1.0,
        );
        assert!(recognize_shape(&w_stroke, opts).is_none());

        // Cursive "e" (self-crossing loop with exit tail)
        let mut cursive_e = Vec::new();
        for i in 0..64 {
            let t = f64::from(i) / 63.0;
            let th = -0.3 * PI + t * 2.1 * PI;
            let x = 40.0 + 50.0 * t + 28.0 * th.cos();
            let y = 60.0 - 24.0 * th.sin();
            cursive_e.push(pt(x, y, 2.0));
        }
        assert!(recognize_shape(&cursive_e, opts).is_none());

        // Figure-8 (lemniscate)
        let mut fig8 = Vec::new();
        for i in 0..=80 {
            let t = TAU * (f64::from(i) / 80.0);
            let x = 100.0 + 80.0 * t.sin();
            let y = 100.0 + 50.0 * (2.0 * t).sin();
            fig8.push(pt(x, y, 2.0));
        }
        assert!(recognize_shape(&fig8, opts).is_none());
    }

    #[test]
    fn rebuild_all_anchor_types_safely() {
        let opts = ShapeRecognizerOptions::default();

        // Circle radius handle + center drag
        let mut cpts = Vec::new();
        for i in 0..=64 {
            let th = TAU * (f64::from(i) / 64.0);
            cpts.push(pt(100.0 + 60.0 * th.cos(), 100.0 + 60.0 * th.sin(), 2.5));
        }
        let circle = recognize_shape(&cpts, opts).expect("circle");
        let resized = rebuild_shape_from_anchor(&circle, 1, [100.0, 200.0]);
        assert_eq!(resized.kind, ShapeKind::Circle);
        assert!((resized.anchors[1].pos[1] - 200.0).abs() < 1e-2);
        let moved = rebuild_shape_from_anchor(&resized, 0, [150.0, 150.0]);
        let expected_handle_x = 150.0 + (resized.anchors[1].pos[0] - resized.anchors[0].pos[0]);
        let expected_handle_y = 150.0 + (resized.anchors[1].pos[1] - resized.anchors[0].pos[1]);
        assert!((moved.anchors[0].pos[0] - 150.0).abs() < 1e-2);
        assert!((moved.anchors[1].pos[0] - expected_handle_x).abs() < 1e-2);
        assert!((moved.anchors[1].pos[1] - expected_handle_y).abs() < 1e-2);

        // Arc mid-control drag
        let mut apts = Vec::new();
        for i in 0..=48 {
            let th = (f64::from(i) / 48.0) * PI;
            apts.push(pt(100.0 + 80.0 * th.cos(), 100.0 + 80.0 * th.sin(), 2.5));
        }
        let arc = recognize_shape(&apts, opts).expect("arc");
        let bent = rebuild_shape_from_anchor(&arc, 1, [100.0, 140.0]);
        assert_eq!(bent.kind, ShapeKind::Arc);
        assert!(bent
            .snapped_points
            .iter()
            .all(|p| p.x.is_finite() && p.y.is_finite()));

        // Arrow tip drag
        let arrow_pts = sample_polyline(
            &[
                (0.0, 0.0),
                (150.0, 0.0),
                (125.0, 15.0),
                (150.0, 0.0),
                (125.0, -15.0),
            ],
            12,
            0.5,
        );
        let arrow = recognize_shape(&arrow_pts, opts).expect("arrow");
        let dragged_arrow = rebuild_shape_from_anchor(&arrow, 1, [220.0, 40.0]);
        assert_eq!(dragged_arrow.kind, ShapeKind::Arrow);
        assert!((dragged_arrow.anchors[1].pos[0] - 220.0).abs() < 1e-2);
        assert!((dragged_arrow.anchors[1].pos[1] - 40.0).abs() < 1e-2);
    }
}
