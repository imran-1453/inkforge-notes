//! Standardized 240 Hz stroke recording I/O (JSON + CSV), deterministic synthetic Apple Pencil
//! calibration fixtures, 12-scenario ablation matrix, and end-to-end replay harness (`T-006`).
//!
//! Zero external dependencies beyond `std` and `ink-contracts` so `Cargo.lock` remains untouched
//! and `--locked` builds succeed cleanly. Emitted JSON conforms strictly to RFC 8259 and matches
//! the canonical `serde_json` schema for cross-crate reuse (`ink-doc`, `ink-crdt`).

use core::cmp::Ordering;
use core::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};
use core::fmt::Write as _;
use std::time::Instant;

use ink_contracts::{
    pack_premul_rgba8, BrushConfigC, InkRibbonVertex, RawTouchSample, StrokePoint,
};

use crate::geometry::outline::intersect_segments;
use crate::options::{
    CentreLineCurve, FoldRule, InkPipelineOptions, NibRule, PositionSmoothing, ScalarSmoothing,
    WidthSource,
};
use crate::pipeline::{LiveStrokePipeline, PipelineState};
use crate::vec2::{hypot, Vec2};
use crate::{force_update_flags, touch_flags, ForceUpdate, InkError, TouchInputKind, TouchPhase};

/// Canonical schema version for serialized [`StrokeRecording`] JSON files.
pub const RECORDING_FORMAT_VERSION: u32 = 1;

/// Canonical fixed seed (`"INKFORGE"` in ASCII) for 100% deterministic synthetic 240 Hz fixtures.
pub const DEFAULT_SYNTHETIC_SEED: u64 = 0x494E_4B46_4F52_4745;

/// Nominal Apple Pencil Pro sampling frequency in Hertz.
const NOMINAL_SAMPLE_RATE_HZ: f64 = 240.0;

/// Nominal sample interval at 240 Hz (`1 / 240` s).
const NOMINAL_DT_S: f64 = 1.0 / NOMINAL_SAMPLE_RATE_HZ;

/// Apple Pencil maximum raw force scale used for Freenotes-compatible calibration ramps.
const APPLE_PENCIL_MAX_FORCE: f64 = 4.1667;

/// Default initial estimated force ratio (`0.3333 / 4.1667`) prior to delayed force reconciliation.
const ESTIMATED_INITIAL_FORCE_NORM: f64 = 0.3333 / APPLE_PENCIL_MAX_FORCE;

/// Canonical synthetic device label stored in generated JSON fixtures.
const SYNTHETIC_DEVICE_LABEL: &str = "Synthetic Apple Pencil Pro 240Hz";

/// Pre-allocated per-chunk ribbon vertex capacity for incremental replay tessellation.
const REPLAY_CHUNK_VERTEX_CAP: usize = 8192;

/// Pre-allocated per-chunk ribbon index capacity for incremental replay tessellation.
const REPLAY_CHUNK_INDEX_CAP: usize = 24_576;

/// Maximum sliding tip points tessellated on live intermediate samples to bound per-sample work.
const LIVE_PREVIEW_MAX_POINTS: usize = 3;

/// Maximum kept points flushed per incremental frozen ribbon chunk on the 240 Hz hot path.
const INCREMENTAL_FLUSH_MAX_POINTS: usize = 4;

/// Arc-length threshold (pt) triggering an incremental frozen ribbon flush between samples.
const INCREMENTAL_FLUSH_ARC_PT: f64 = 24.0;

/// Standardized 240 Hz stroke recording containing interleaved touch and delayed force events.
#[derive(Clone, Debug, PartialEq)]
pub struct StrokeRecording {
    /// Wire format version (must equal [`RECORDING_FORMAT_VERSION`]).
    pub format_version: u32,
    /// Human-readable scenario or recording identifier.
    pub name: String,
    /// Nominal input sampling rate in Hertz (typically `240.0`).
    pub sample_rate_hz: f64,
    /// Device / capture provenance label.
    pub device_label: String,
    /// Chronological stream of raw touch samples and delayed force reconciliation updates.
    pub events: Vec<RecordedEvent>,
}

/// Single event inside a [`StrokeRecording`], matching `#[serde(tag = "kind")]` JSON layout.
#[derive(Clone, Debug, PartialEq)]
pub enum RecordedEvent {
    /// Raw 240 Hz touch/stylus sample delivered by the digitizer.
    Touch {
        /// Raw touch sample payload.
        sample: RawTouchSample,
    },
    /// Delayed real force/tilt reconciliation event arriving at `deliver_at_s`.
    EstimatedForce {
        /// Monotonic wall-clock delivery timestamp in seconds.
        deliver_at_s: f64,
        /// Authoritative real force/tilt update payload.
        update: ForceUpdate,
    },
}

/// Single row in a Freenotes-compatible 5-column CSV stroke log
/// (`phase,timestamp,force,location_x,location_y`).
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct CsvStrokeRow {
    /// Touch lifecycle phase discriminant (`0=Began`, `1=Moved`, `2=Ended`, `3=Cancelled`, `4=Predicted`).
    pub phase: u8,
    /// Monotonic timestamp in seconds.
    pub timestamp_sec: f64,
    /// Raw (unnormalized) stylus force in `[0.0, max_force]`.
    pub force: f32,
    /// Page-space horizontal coordinate in PDF points.
    pub location_x: f32,
    /// Page-space vertical coordinate in PDF points.
    pub location_y: f32,
}

impl CsvStrokeRow {
    /// Converts a [`RawTouchSample`] into a Freenotes-compatible CSV row scaled by `max_force`.
    #[must_use]
    pub fn from_raw_sample(sample: &RawTouchSample, max_force: f32) -> Self {
        let scale = if max_force.is_finite() && max_force > 0.0 {
            max_force
        } else {
            1.0
        };
        Self {
            phase: sample.phase,
            timestamp_sec: sample.timestamp_sec,
            force: sample.force * scale,
            location_x: sample.x,
            location_y: sample.y,
        }
    }

    /// Converts this CSV row into a normalized [`RawTouchSample`] dividing force by `max_force`.
    #[must_use]
    pub fn to_raw_sample(self, max_force: f32) -> RawTouchSample {
        let scale = if max_force.is_finite() && max_force > 0.0 {
            max_force
        } else {
            1.0
        };
        RawTouchSample {
            x: self.location_x,
            y: self.location_y,
            force: self.force / scale,
            altitude: 1.15,
            azimuth: 0.0,
            roll_angle: 0.0,
            timestamp_sec: self.timestamp_sec,
            estimation_update_index: 0,
            phase: self.phase,
            input_kind: TouchInputKind::Stylus as u8,
            flags: touch_flags::NONE,
            zoom_scale: 1.0,
        }
    }
}

/// Single-variable ablation configuration evaluated across calibration recordings.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct AblationScenario {
    /// Canonical scenario name (e.g. `"Defaults"`, `"NoSmoothing"`, `"Zoom4x"`).
    pub name: &'static str,
    /// Full pipeline configuration for stages `T-002`..`T-005`.
    pub options: InkPipelineOptions,
    /// Active brush parameter block synchronized with `options.width`.
    pub brush: BrushConfigC,
    /// Optional viewport zoom override applied to every replayed sample.
    pub zoom_override: Option<f32>,
}

/// Timing and geometric quality summary produced by replaying a recording through a scenario.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct PipelineBenchReport {
    /// Scenario name from [`AblationScenario::name`].
    pub scenario_name: &'static str,
    /// Total number of raw [`RecordedEvent::Touch`] samples submitted.
    pub raw_sample_count: usize,
    /// Final number of simplified [`StrokePoint`]s retained after online 3D RDP.
    pub kept_point_count: usize,
    /// Total number of lightweight [`InkRibbonVertex`] vertices emitted.
    pub vertex_count: usize,
    /// Total number of triangle indices (`u32`) emitted.
    pub index_count: usize,
    /// Arithmetic mean per-sample hot-path processing time in microseconds.
    pub mean_us_per_sample: f64,
    /// Median (`p50`) per-sample hot-path processing time in microseconds.
    pub p50_us_per_sample: f64,
    /// 99th-percentile (`p99`) per-sample hot-path processing time in microseconds.
    pub p99_us_per_sample: f64,
    /// Worst-case (`max`) per-sample hot-path processing time in microseconds.
    pub max_us_per_sample: f64,
    /// Pen-up finalization (`end_stroke` + `backAdjust` + final chunk tessellation) time in microseconds.
    pub pen_up_us: f64,
    /// Count of delayed force updates dropped because their sample was already frozen.
    pub late_force_updates: u32,
    /// Number of non-adjacent self-intersections detected across final closed outline rings.
    pub self_intersection_count: usize,
}

/// Full deterministic replay output including geometry buffers and numerical quality diagnostics.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReplayOutput {
    /// Performance and geometry summary report.
    pub report: PipelineBenchReport,
    /// Final simplified 24-byte [`StrokePoint`] stream emitted by online 3D RDP.
    pub kept_points: Vec<StrokePoint>,
    /// Final tessellated 24-byte [`InkRibbonVertex`] buffer.
    pub ribbon_vertices: Vec<InkRibbonVertex>,
    /// Final tessellated `u32` triangle index buffer.
    pub ribbon_indices: Vec<u32>,
    /// Maximum observed spatial width derivative `|dw/ds|` in `pt/pt` across kept points.
    pub max_width_derivative: f64,
    /// Count of backward width drops during the rising pressure ramp phase.
    pub non_monotonic_ramp_violations: usize,
    /// Number of delayed force updates successfully reconciled before freezing.
    pub reconciled_force_updates: u32,
    /// Number of `EstimatedForce` events whose delivery delay exceeded `real_force_wait_s`.
    pub injected_late_updates: u32,
}

// ============================================================================
// Deterministic Zero-Dependency PRNG (SplitMix64 + Xoshiro256++)
// ============================================================================

#[derive(Clone, Debug)]
struct DeterministicRng {
    s: [u64; 4],
}

impl DeterministicRng {
    fn from_seed(seed: u64) -> Self {
        let mut sm = seed;
        let s0 = splitmix64(&mut sm);
        let s1 = splitmix64(&mut sm);
        let s2 = splitmix64(&mut sm);
        let s3 = splitmix64(&mut sm);
        Self {
            s: [s0, s1, s2, s3],
        }
    }

    #[inline]
    fn next_u64(&mut self) -> u64 {
        let result = self.s[0]
            .wrapping_add(self.s[3])
            .rotate_left(23)
            .wrapping_add(self.s[0]);
        let t = self.s[1] << 17;
        self.s[2] ^= self.s[0];
        self.s[3] ^= self.s[1];
        self.s[1] ^= self.s[2];
        self.s[0] ^= self.s[3];
        self.s[2] ^= t;
        self.s[3] = self.s[3].rotate_left(45);
        result
    }

    /// Returns a deterministic uniform value in `[0.0, 1.0)`.
    #[inline]
    fn next_unit_f64(&mut self) -> f64 {
        let top53 = self.next_u64() >> 11;
        (top53 as f64) * (1.0 / 9_007_199_254_740_992.0)
    }

    /// Returns a deterministic uniform value in `[-1.0, 1.0)`.
    #[inline]
    fn next_signed_f64(&mut self) -> f64 {
        2.0_f64.mul_add(self.next_unit_f64(), -1.0)
    }

    /// Returns a deterministic uniform value in `[lo, hi)`.
    #[inline]
    fn range_f64(&mut self, lo: f64, hi: f64) -> f64 {
        (hi - lo).mul_add(self.next_unit_f64(), lo)
    }
}

#[inline]
const fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

// ============================================================================
// RFC 8259 JSON Serialization (Zero Dependencies, 100% serde_json Compatible)
// ============================================================================

fn push_json_escaped_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn push_json_f64(out: &mut String, val: f64) {
    let clean = if val.is_finite() {
        if val == 0.0 {
            0.0
        } else {
            val
        }
    } else {
        0.0
    };
    let start = out.len();
    let _ = write!(out, "{clean}");
    if let Some(written) = out.get(start..) {
        if !written.contains('.') && !written.contains('e') && !written.contains('E') {
            out.push_str(".0");
        }
    }
}

fn push_json_f32(out: &mut String, val: f32) {
    let clean = if val.is_finite() {
        if val == 0.0 {
            0.0
        } else {
            val
        }
    } else {
        0.0
    };
    let start = out.len();
    let _ = write!(out, "{clean}");
    if let Some(written) = out.get(start..) {
        if !written.contains('.') && !written.contains('e') && !written.contains('E') {
            out.push_str(".0");
        }
    }
}

fn push_raw_sample_json(out: &mut String, sample: &RawTouchSample) {
    out.push_str("{\"x\":");
    push_json_f32(out, sample.x);
    out.push_str(",\"y\":");
    push_json_f32(out, sample.y);
    out.push_str(",\"force\":");
    push_json_f32(out, sample.force);
    out.push_str(",\"altitude\":");
    push_json_f32(out, sample.altitude);
    out.push_str(",\"azimuth\":");
    push_json_f32(out, sample.azimuth);
    out.push_str(",\"roll_angle\":");
    push_json_f32(out, sample.roll_angle);
    out.push_str(",\"timestamp_sec\":");
    push_json_f64(out, sample.timestamp_sec);
    let _ = write!(
        out,
        ",\"estimation_update_index\":{},\"phase\":{},\"input_kind\":{},\"flags\":{},\"zoom_scale\":",
        sample.estimation_update_index, sample.phase, sample.input_kind, sample.flags
    );
    push_json_f32(out, sample.zoom_scale);
    out.push('}');
}

fn push_force_update_json(out: &mut String, update: &ForceUpdate) {
    let _ = write!(
        out,
        "{{\"estimation_update_index\":{},\"real_force\":",
        update.estimation_update_index
    );
    push_json_f32(out, update.real_force);
    out.push_str(",\"real_altitude\":");
    push_json_f32(out, update.real_altitude);
    out.push_str(",\"real_azimuth\":");
    push_json_f32(out, update.real_azimuth);
    let _ = write!(out, ",\"update_flags\":{}}}", update.update_flags);
}

/// Serializes a [`StrokeRecording`] to compact, human-readable RFC 8259 JSON (one event per line)
/// strictly compatible with `serde_json`.
#[must_use]
pub fn save_recording_json(recording: &StrokeRecording) -> String {
    let estimated_cap = recording
        .events
        .len()
        .saturating_mul(220)
        .saturating_add(256);
    let mut out = String::with_capacity(estimated_cap);

    let _ = writeln!(out, "{{");
    let _ = writeln!(out, "  \"format_version\": {},", recording.format_version);
    out.push_str("  \"name\": ");
    push_json_escaped_str(&mut out, &recording.name);
    out.push_str(",\n  \"sample_rate_hz\": ");
    push_json_f64(&mut out, recording.sample_rate_hz);
    out.push_str(",\n  \"device_label\": ");
    push_json_escaped_str(&mut out, &recording.device_label);
    out.push_str(",\n  \"events\": [");

    if recording.events.is_empty() {
        out.push_str("]\n");
    } else {
        out.push('\n');
        let last_idx = recording.events.len() - 1;
        for (idx, event) in recording.events.iter().enumerate() {
            out.push_str("    ");
            match event {
                RecordedEvent::Touch { sample } => {
                    out.push_str("{\"kind\":\"Touch\",\"sample\":");
                    push_raw_sample_json(&mut out, sample);
                    out.push('}');
                }
                RecordedEvent::EstimatedForce {
                    deliver_at_s,
                    update,
                } => {
                    out.push_str("{\"kind\":\"EstimatedForce\",\"deliver_at_s\":");
                    push_json_f64(&mut out, *deliver_at_s);
                    out.push_str(",\"update\":");
                    push_force_update_json(&mut out, update);
                    out.push('}');
                }
            }
            if idx < last_idx {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("  ]\n");
    }
    out.push_str("}\n");
    out
}

/// Serializes a [`PipelineBenchReport`] into a single-line RFC 8259 JSON object.
#[must_use]
pub fn report_to_json(report: &PipelineBenchReport) -> String {
    let mut out = String::with_capacity(384);
    out.push_str("{\"scenario_name\":");
    push_json_escaped_str(&mut out, report.scenario_name);
    let _ = write!(
        out,
        ",\"raw_sample_count\":{},\"kept_point_count\":{},\"vertex_count\":{},\"index_count\":{},\"mean_us_per_sample\":",
        report.raw_sample_count,
        report.kept_point_count,
        report.vertex_count,
        report.index_count
    );
    push_json_f64(&mut out, report.mean_us_per_sample);
    out.push_str(",\"p50_us_per_sample\":");
    push_json_f64(&mut out, report.p50_us_per_sample);
    out.push_str(",\"p99_us_per_sample\":");
    push_json_f64(&mut out, report.p99_us_per_sample);
    out.push_str(",\"max_us_per_sample\":");
    push_json_f64(&mut out, report.max_us_per_sample);
    out.push_str(",\"pen_up_us\":");
    push_json_f64(&mut out, report.pen_up_us);
    let _ = write!(
        out,
        ",\"late_force_updates\":{},\"self_intersection_count\":{}}}",
        report.late_force_updates, report.self_intersection_count
    );
    out
}

// ============================================================================
// Strict Zero-Dependency RFC 8259 JSON Parser
// ============================================================================

struct JsonParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn err(&self, msg: &str) -> String {
        format!("JSON parse error at byte {}: {msg}", self.pos)
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn expect_byte(&mut self, expected: u8) -> Result<(), String> {
        self.skip_ws();
        match self.bump() {
            Some(b) if b == expected => Ok(()),
            Some(other) => Err(self.err(&format!(
                "expected '{}', found '{}'",
                char::from(expected),
                char::from(other)
            ))),
            None => Err(self.err(&format!(
                "unexpected EOF while expecting '{}'",
                char::from(expected)
            ))),
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.skip_ws();
        if self.bump() != Some(b'"') {
            return Err(self.err("expected '\"' to start JSON string"));
        }
        let mut out = String::new();
        loop {
            let Some(b) = self.peek() else {
                return Err(self.err("unterminated JSON string"));
            };
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                self.pos += 1;
                let Some(esc) = self.bump() else {
                    return Err(self.err("unterminated escape sequence"));
                };
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{08}'),
                    b'f' => out.push('\u{0C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        let ch = if (0xD800..=0xDBFF).contains(&code) {
                            if self.bump() != Some(b'\\') || self.bump() != Some(b'u') {
                                return Err(self.err("missing low surrogate escape"));
                            }
                            let low = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err(self.err("invalid low surrogate code unit"));
                            }
                            let combined = 0x1_0000
                                + ((u32::from(code) - 0xD800) << 10)
                                + (u32::from(low) - 0xDC00);
                            char::from_u32(combined)
                                .ok_or_else(|| self.err("invalid Unicode surrogate pair"))?
                        } else {
                            char::from_u32(u32::from(code))
                                .ok_or_else(|| self.err("invalid Unicode scalar value"))?
                        };
                        out.push(ch);
                    }
                    _ => return Err(self.err("invalid JSON string escape")),
                }
                continue;
            }
            if b < 0x20 {
                return Err(self.err("unescaped control character in JSON string"));
            }
            // Fast path: scan UTF-8 chunk until quote, backslash, or control byte.
            let chunk_start = self.pos;
            while let Some(nb) = self.peek() {
                if nb == b'"' || nb == b'\\' || nb < 0x20 {
                    break;
                }
                self.pos += 1;
            }
            let slice = self
                .src
                .get(chunk_start..self.pos)
                .ok_or_else(|| self.err("invalid UTF-8 boundary in JSON string"))?;
            out.push_str(slice);
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        let mut val: u16 = 0;
        for _ in 0..4 {
            let Some(b) = self.bump() else {
                return Err(self.err("truncated \\uXXXX escape"));
            };
            let digit = match b {
                b'0'..=b'9' => u16::from(b - b'0'),
                b'a'..=b'f' => u16::from(b - b'a') + 10,
                b'A'..=b'F' => u16::from(b - b'A') + 10,
                _ => return Err(self.err("invalid hex digit in \\uXXXX escape")),
            };
            val = (val << 4) | digit;
        }
        Ok(val)
    }

    fn parse_number_slice(&mut self) -> Result<&'a str, String> {
        self.skip_ws();
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
            }
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(self.err("expected JSON number")),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.err("expected digit after decimal point"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.err("expected digit in exponent"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        self.src
            .get(start..self.pos)
            .ok_or_else(|| self.err("invalid number slice"))
    }

    fn parse_f64(&mut self) -> Result<f64, String> {
        let token = self.parse_number_slice()?;
        let v: f64 = token
            .parse()
            .map_err(|_| self.err(&format!("invalid f64 literal '{token}'")))?;
        if !v.is_finite() {
            return Err(self.err("non-finite f64 value"));
        }
        Ok(v)
    }

    fn parse_f32(&mut self) -> Result<f32, String> {
        let token = self.parse_number_slice()?;
        let v: f32 = token
            .parse()
            .map_err(|_| self.err(&format!("invalid f32 literal '{token}'")))?;
        if !v.is_finite() {
            return Err(self.err("non-finite f32 value"));
        }
        Ok(v)
    }

    fn parse_u64(&mut self) -> Result<u64, String> {
        let token = self.parse_number_slice()?;
        token
            .parse::<u64>()
            .map_err(|_| self.err(&format!("invalid u64 literal '{token}'")))
    }

    fn parse_u32(&mut self) -> Result<u32, String> {
        let token = self.parse_number_slice()?;
        token
            .parse::<u32>()
            .map_err(|_| self.err(&format!("invalid u32 literal '{token}'")))
    }

    fn parse_u16(&mut self) -> Result<u16, String> {
        let token = self.parse_number_slice()?;
        token
            .parse::<u16>()
            .map_err(|_| self.err(&format!("invalid u16 literal '{token}'")))
    }

    fn parse_u8(&mut self) -> Result<u8, String> {
        let token = self.parse_number_slice()?;
        token
            .parse::<u8>()
            .map_err(|_| self.err(&format!("invalid u8 literal '{token}'")))
    }

    fn parse_object<F>(&mut self, mut on_field: F) -> Result<(), String>
    where
        F: FnMut(&str, &mut Self) -> Result<(), String>,
    {
        self.expect_byte(b'{')?;
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(());
        }
        loop {
            let key = self.parse_string()?;
            self.expect_byte(b':')?;
            on_field(&key, self)?;
            self.skip_ws();
            match self.bump() {
                Some(b',') => {}
                Some(b'}') => return Ok(()),
                _ => return Err(self.err("expected ',' or '}' in JSON object")),
            }
        }
    }

    fn parse_raw_sample(&mut self) -> Result<RawTouchSample, String> {
        let mut x: Option<f32> = None;
        let mut y: Option<f32> = None;
        let mut force: Option<f32> = None;
        let mut altitude: Option<f32> = None;
        let mut azimuth: Option<f32> = None;
        let mut roll_angle: Option<f32> = None;
        let mut timestamp_sec: Option<f64> = None;
        let mut estimation_update_index: Option<u64> = None;
        let mut phase: Option<u8> = None;
        let mut input_kind: Option<u8> = None;
        let mut flags: Option<u16> = None;
        let mut zoom_scale: Option<f32> = None;

        self.parse_object(|key, p| match key {
            "x" => {
                x = Some(p.parse_f32()?);
                Ok(())
            }
            "y" => {
                y = Some(p.parse_f32()?);
                Ok(())
            }
            "force" => {
                force = Some(p.parse_f32()?);
                Ok(())
            }
            "altitude" => {
                altitude = Some(p.parse_f32()?);
                Ok(())
            }
            "azimuth" => {
                azimuth = Some(p.parse_f32()?);
                Ok(())
            }
            "roll_angle" => {
                roll_angle = Some(p.parse_f32()?);
                Ok(())
            }
            "timestamp_sec" => {
                timestamp_sec = Some(p.parse_f64()?);
                Ok(())
            }
            "estimation_update_index" => {
                estimation_update_index = Some(p.parse_u64()?);
                Ok(())
            }
            "phase" => {
                phase = Some(p.parse_u8()?);
                Ok(())
            }
            "input_kind" => {
                input_kind = Some(p.parse_u8()?);
                Ok(())
            }
            "flags" => {
                flags = Some(p.parse_u16()?);
                Ok(())
            }
            "zoom_scale" => {
                zoom_scale = Some(p.parse_f32()?);
                Ok(())
            }
            other => Err(p.err(&format!("unknown RawTouchSample field '{other}'"))),
        })?;

        let sample = RawTouchSample {
            x: x.ok_or_else(|| self.err("missing RawTouchSample.x"))?,
            y: y.ok_or_else(|| self.err("missing RawTouchSample.y"))?,
            force: force.ok_or_else(|| self.err("missing RawTouchSample.force"))?,
            altitude: altitude.ok_or_else(|| self.err("missing RawTouchSample.altitude"))?,
            azimuth: azimuth.ok_or_else(|| self.err("missing RawTouchSample.azimuth"))?,
            roll_angle: roll_angle.ok_or_else(|| self.err("missing RawTouchSample.roll_angle"))?,
            timestamp_sec: timestamp_sec
                .ok_or_else(|| self.err("missing RawTouchSample.timestamp_sec"))?,
            estimation_update_index: estimation_update_index
                .ok_or_else(|| self.err("missing RawTouchSample.estimation_update_index"))?,
            phase: phase.ok_or_else(|| self.err("missing RawTouchSample.phase"))?,
            input_kind: input_kind.ok_or_else(|| self.err("missing RawTouchSample.input_kind"))?,
            flags: flags.ok_or_else(|| self.err("missing RawTouchSample.flags"))?,
            zoom_scale: zoom_scale.ok_or_else(|| self.err("missing RawTouchSample.zoom_scale"))?,
        };
        if sample.zoom_scale <= 0.0 {
            return Err(self.err("RawTouchSample.zoom_scale must be > 0"));
        }
        Ok(sample)
    }

    fn parse_force_update(&mut self) -> Result<ForceUpdate, String> {
        let mut estimation_update_index: Option<u64> = None;
        let mut real_force: Option<f32> = None;
        let mut real_altitude: Option<f32> = None;
        let mut real_azimuth: Option<f32> = None;
        let mut update_flags: Option<u32> = None;

        self.parse_object(|key, p| match key {
            "estimation_update_index" => {
                estimation_update_index = Some(p.parse_u64()?);
                Ok(())
            }
            "real_force" => {
                real_force = Some(p.parse_f32()?);
                Ok(())
            }
            "real_altitude" => {
                real_altitude = Some(p.parse_f32()?);
                Ok(())
            }
            "real_azimuth" => {
                real_azimuth = Some(p.parse_f32()?);
                Ok(())
            }
            "update_flags" => {
                update_flags = Some(p.parse_u32()?);
                Ok(())
            }
            other => Err(p.err(&format!("unknown ForceUpdate field '{other}'"))),
        })?;

        Ok(ForceUpdate {
            estimation_update_index: estimation_update_index
                .ok_or_else(|| self.err("missing ForceUpdate.estimation_update_index"))?,
            real_force: real_force.ok_or_else(|| self.err("missing ForceUpdate.real_force"))?,
            real_altitude: real_altitude
                .ok_or_else(|| self.err("missing ForceUpdate.real_altitude"))?,
            real_azimuth: real_azimuth
                .ok_or_else(|| self.err("missing ForceUpdate.real_azimuth"))?,
            update_flags: update_flags
                .ok_or_else(|| self.err("missing ForceUpdate.update_flags"))?,
        })
    }

    fn parse_event(&mut self) -> Result<RecordedEvent, String> {
        let mut kind: Option<String> = None;
        let mut sample: Option<RawTouchSample> = None;
        let mut deliver_at_s: Option<f64> = None;
        let mut update: Option<ForceUpdate> = None;

        self.parse_object(|key, p| match key {
            "kind" => {
                kind = Some(p.parse_string()?);
                Ok(())
            }
            "sample" => {
                sample = Some(p.parse_raw_sample()?);
                Ok(())
            }
            "deliver_at_s" => {
                deliver_at_s = Some(p.parse_f64()?);
                Ok(())
            }
            "update" => {
                update = Some(p.parse_force_update()?);
                Ok(())
            }
            other => Err(p.err(&format!("unknown RecordedEvent field '{other}'"))),
        })?;

        match kind.as_deref() {
            Some("Touch") => {
                if deliver_at_s.is_some() || update.is_some() {
                    return Err(self.err("Touch event cannot carry EstimatedForce fields"));
                }
                Ok(RecordedEvent::Touch {
                    sample: sample.ok_or_else(|| self.err("missing Touch.sample"))?,
                })
            }
            Some("EstimatedForce") => {
                if sample.is_some() {
                    return Err(self.err("EstimatedForce event cannot carry Touch.sample"));
                }
                Ok(RecordedEvent::EstimatedForce {
                    deliver_at_s: deliver_at_s
                        .ok_or_else(|| self.err("missing EstimatedForce.deliver_at_s"))?,
                    update: update.ok_or_else(|| self.err("missing EstimatedForce.update"))?,
                })
            }
            Some(other) => Err(self.err(&format!("unknown RecordedEvent.kind '{other}'"))),
            None => Err(self.err("missing RecordedEvent.kind")),
        }
    }

    fn parse_events_array(&mut self) -> Result<Vec<RecordedEvent>, String> {
        self.expect_byte(b'[')?;
        self.skip_ws();
        let mut events = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(events);
        }
        loop {
            events.push(self.parse_event()?);
            self.skip_ws();
            match self.bump() {
                Some(b',') => {}
                Some(b']') => return Ok(events),
                _ => return Err(self.err("expected ',' or ']' in events array")),
            }
        }
    }

    fn parse_recording(&mut self) -> Result<StrokeRecording, String> {
        let mut format_version: Option<u32> = None;
        let mut name: Option<String> = None;
        let mut sample_rate_hz: Option<f64> = None;
        let mut device_label: Option<String> = None;
        let mut events: Option<Vec<RecordedEvent>> = None;

        self.parse_object(|key, p| match key {
            "format_version" => {
                format_version = Some(p.parse_u32()?);
                Ok(())
            }
            "name" => {
                name = Some(p.parse_string()?);
                Ok(())
            }
            "sample_rate_hz" => {
                sample_rate_hz = Some(p.parse_f64()?);
                Ok(())
            }
            "device_label" => {
                device_label = Some(p.parse_string()?);
                Ok(())
            }
            "events" => {
                events = Some(p.parse_events_array()?);
                Ok(())
            }
            other => Err(p.err(&format!("unknown StrokeRecording field '{other}'"))),
        })?;

        self.skip_ws();
        if self.pos != self.bytes.len() {
            return Err(self.err("trailing characters after JSON root object"));
        }

        let version = format_version.ok_or_else(|| self.err("missing format_version"))?;
        if version != RECORDING_FORMAT_VERSION {
            return Err(format!(
                "unsupported StrokeRecording format_version {version} (expected {RECORDING_FORMAT_VERSION})"
            ));
        }
        let rate = sample_rate_hz.ok_or_else(|| self.err("missing sample_rate_hz"))?;
        if !rate.is_finite() || rate <= 0.0 {
            return Err("StrokeRecording.sample_rate_hz must be finite and > 0".to_string());
        }

        Ok(StrokeRecording {
            format_version: version,
            name: name.ok_or_else(|| self.err("missing name"))?,
            sample_rate_hz: rate,
            device_label: device_label.ok_or_else(|| self.err("missing device_label"))?,
            events: events.ok_or_else(|| self.err("missing events"))?,
        })
    }
}

/// Strictly parses a [`StrokeRecording`] from RFC 8259 JSON matching the canonical schema.
pub fn load_recording_json(json: &str) -> Result<StrokeRecording, String> {
    let mut parser = JsonParser::new(json);
    parser.parse_recording()
}

// ============================================================================
// Freenotes-Compatible CSV Reader / Writer
// ============================================================================

/// Serializes all [`RecordedEvent::Touch`] events in `recording` to Freenotes-compatible CSV
/// (`phase,timestamp,force,location_x,location_y`) scaling normalized force by `max_force`.
#[must_use]
pub fn save_recording_csv(recording: &StrokeRecording, max_force: f32) -> String {
    let mut out = String::with_capacity(recording.events.len().saturating_mul(64) + 64);
    out.push_str("phase,timestamp,force,location_x,location_y\n");
    for event in &recording.events {
        if let RecordedEvent::Touch { sample } = event {
            let row = CsvStrokeRow::from_raw_sample(sample, max_force);
            let _ = write!(out, "{},", row.phase);
            push_json_f64(&mut out, row.timestamp_sec);
            out.push(',');
            push_json_f32(&mut out, row.force);
            out.push(',');
            push_json_f32(&mut out, row.location_x);
            out.push(',');
            push_json_f32(&mut out, row.location_y);
            out.push('\n');
        }
    }
    out
}

fn parse_csv_row(line: &str, line_num: usize) -> Result<CsvStrokeRow, String> {
    let mut cols = line.split(',');
    let phase_str = cols
        .next()
        .ok_or_else(|| format!("CSV line {line_num}: missing phase"))?
        .trim();
    let ts_str = cols
        .next()
        .ok_or_else(|| format!("CSV line {line_num}: missing timestamp"))?
        .trim();
    let force_str = cols
        .next()
        .ok_or_else(|| format!("CSV line {line_num}: missing force"))?
        .trim();
    let x_str = cols
        .next()
        .ok_or_else(|| format!("CSV line {line_num}: missing location_x"))?
        .trim();
    let y_str = cols
        .next()
        .ok_or_else(|| format!("CSV line {line_num}: missing location_y"))?
        .trim();
    if cols.next().is_some() {
        return Err(format!("CSV line {line_num}: expected exactly 5 columns"));
    }

    let phase: u8 = phase_str
        .parse()
        .map_err(|_| format!("CSV line {line_num}: invalid phase '{phase_str}'"))?;
    if TouchPhase::from_u8(phase).is_none() {
        return Err(format!(
            "CSV line {line_num}: out-of-range TouchPhase {phase}"
        ));
    }
    let timestamp_sec: f64 = ts_str
        .parse()
        .map_err(|_| format!("CSV line {line_num}: invalid timestamp '{ts_str}'"))?;
    let force: f32 = force_str
        .parse()
        .map_err(|_| format!("CSV line {line_num}: invalid force '{force_str}'"))?;
    let location_x: f32 = x_str
        .parse()
        .map_err(|_| format!("CSV line {line_num}: invalid location_x '{x_str}'"))?;
    let location_y: f32 = y_str
        .parse()
        .map_err(|_| format!("CSV line {line_num}: invalid location_y '{y_str}'"))?;

    if !timestamp_sec.is_finite()
        || !force.is_finite()
        || !location_x.is_finite()
        || !location_y.is_finite()
    {
        return Err(format!("CSV line {line_num}: non-finite numeric value"));
    }

    Ok(CsvStrokeRow {
        phase,
        timestamp_sec,
        force,
        location_x,
        location_y,
    })
}

fn estimate_sample_rate_hz(dts: &mut [f64]) -> f64 {
    if dts.is_empty() {
        return NOMINAL_SAMPLE_RATE_HZ;
    }
    dts.sort_by(f64::total_cmp);
    let med_dt = dts.get(dts.len() / 2).copied().unwrap_or(NOMINAL_DT_S);
    let hz = (1.0 / med_dt).clamp(1.0, 2000.0);
    if (hz - NOMINAL_SAMPLE_RATE_HZ).abs() <= 5.0 {
        NOMINAL_SAMPLE_RATE_HZ
    } else {
        hz
    }
}

/// Parses a Freenotes-compatible 5-column CSV (`phase,timestamp,force,location_x,location_y`)
/// into a [`StrokeRecording`], normalizing `force` by `max_force`.
pub fn load_recording_csv(csv_str: &str, max_force: f32) -> Result<StrokeRecording, String> {
    if !max_force.is_finite() || max_force <= 0.0 {
        return Err("max_force must be finite and > 0".to_string());
    }

    let mut events = Vec::new();
    let mut dts = Vec::new();
    let mut prev_ts: Option<f64> = None;

    for (line_idx, raw_line) in csv_str.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line_idx == 0 && line.to_ascii_lowercase().starts_with("phase,") {
            continue;
        }

        let row = parse_csv_row(line, line_idx + 1)?;
        if let Some(prev) = prev_ts {
            let dt = row.timestamp_sec - prev;
            if dt > 1e-6 && dt.is_finite() {
                dts.push(dt);
            }
        }
        prev_ts = Some(row.timestamp_sec);
        events.push(RecordedEvent::Touch {
            sample: row.to_raw_sample(max_force),
        });
    }

    if events.is_empty() {
        return Err("CSV input contains no stroke rows".to_string());
    }

    Ok(StrokeRecording {
        format_version: RECORDING_FORMAT_VERSION,
        name: "csv_recording".to_string(),
        sample_rate_hz: estimate_sample_rate_hz(&mut dts),
        device_label: "Freenotes CSV Import".to_string(),
        events,
    })
}

// ============================================================================
// Synthetic 240 Hz Apple Pencil Suite Generator (5 Canonical Fixtures)
// ============================================================================

#[inline]
fn round_f32_4(val: f64) -> f32 {
    ((val * 10_000.0).round() * 1e-4) as f32
}

#[inline]
fn round_f64_6(val: f64) -> f64 {
    (val * 1_000_000.0).round() * 1e-6
}

fn phase_for_index(idx: usize, count: usize) -> u8 {
    if idx == 0 {
        TouchPhase::Began as u8
    } else if idx + 1 >= count {
        TouchPhase::Ended as u8
    } else {
        TouchPhase::Moved as u8
    }
}

fn generate_rapid_circles(rng: &mut DeterministicRng) -> StrokeRecording {
    let count = 360_usize;
    let mut events = Vec::with_capacity(count);
    let mut prev_t = -1.0_f64;

    for idx in 0..count {
        let u = (idx as f64) / ((count - 1) as f64);
        let t_base = (idx as f64) * NOMINAL_DT_S;
        let t_jit = if idx == 0 || idx + 1 == count {
            0.0
        } else {
            rng.next_signed_f64() * 0.000_15
        };
        let t = round_f64_6((t_base + t_jit).max(prev_t + 0.000_5));
        prev_t = t;

        // 3 rapid tightening spiral revolutions around (220, 220).
        let theta = 6.0 * PI * u;
        let radius = 92.0 - 46.0 * u;
        let jx = if idx == 0 || idx + 1 == count {
            0.0
        } else {
            rng.next_signed_f64() * 0.30
        };
        let jy = if idx == 0 || idx + 1 == count {
            0.0
        } else {
            rng.next_signed_f64() * 0.30
        };
        let x = round_f32_4(radius.mul_add(theta.cos(), 220.0) + jx);
        let y = round_f32_4(radius.mul_add(theta.sin(), 220.0) + jy);
        let force = round_f32_4(0.45 + 0.25 * (3.0 * PI * u).sin());
        let roll = round_f32_4((theta * 0.5).rem_euclid(TAU));

        events.push(RecordedEvent::Touch {
            sample: RawTouchSample {
                x,
                y,
                force,
                altitude: 1.12,
                azimuth: round_f32_4((theta + FRAC_PI_2).rem_euclid(TAU) - PI),
                roll_angle: roll,
                timestamp_sec: t,
                estimation_update_index: 0,
                phase: phase_for_index(idx, count),
                input_kind: TouchInputKind::Stylus as u8,
                flags: touch_flags::HAS_ROLL,
                zoom_scale: 1.0,
            },
        });
    }

    StrokeRecording {
        format_version: RECORDING_FORMAT_VERSION,
        name: "rapid_circles_240hz".to_string(),
        sample_rate_hz: NOMINAL_SAMPLE_RATE_HZ,
        device_label: SYNTHETIC_DEVICE_LABEL.to_string(),
        events,
    }
}

fn generate_sharp_cursive_corners(rng: &mut DeterministicRng) -> StrokeRecording {
    // 8 crisp iPad-scale V / M / W cursive legs (~65 pt tall, sharp ~135°–140° turns, ~340 pt/s).
    const WAYPOINTS: [(f64, f64); 9] = [
        (40.0, 120.0),
        (64.0, 180.0),
        (88.0, 120.0),
        (110.0, 178.0),
        (132.0, 122.0),
        (154.0, 180.0),
        (178.0, 120.0),
        (202.0, 180.0),
        (226.0, 120.0),
    ];
    let seg_count = WAYPOINTS.len() - 1;
    let samples_per_seg = 45_usize;
    let total_samples = seg_count * samples_per_seg + 1;

    let mut events = Vec::with_capacity(total_samples);
    let mut prev_t = -1.0_f64;

    for idx in 0..total_samples {
        let seg_idx = (idx / samples_per_seg).min(seg_count - 1);
        let local_step = idx - seg_idx * samples_per_seg;
        let alpha = (local_step as f64) / (samples_per_seg as f64);
        let p0 = WAYPOINTS.get(seg_idx).copied().unwrap_or((40.0, 80.0));
        let p1 = WAYPOINTS.get(seg_idx + 1).copied().unwrap_or((415.0, 80.0));

        let is_vertex = local_step == 0 || idx + 1 == total_samples;
        let t_base = (idx as f64) * NOMINAL_DT_S;
        let t_jit = if is_vertex {
            0.0
        } else {
            rng.next_signed_f64() * 0.000_12
        };
        let t = round_f64_6((t_base + t_jit).max(prev_t + 0.000_5));
        prev_t = t;

        // Small micro-jitter well below 3D RDP tolerance so straight legs compress cleanly.
        let jx = if is_vertex {
            0.0
        } else {
            rng.next_signed_f64() * 0.06
        };
        let jy = if is_vertex {
            0.0
        } else {
            rng.next_signed_f64() * 0.06
        };

        let x = round_f32_4((p1.0 - p0.0).mul_add(alpha, p0.0) + jx);
        let y = round_f32_4((p1.1 - p0.1).mul_add(alpha, p0.1) + jy);
        let u = (idx as f64) / ((total_samples - 1) as f64);
        let force = round_f32_4(0.36 + 0.14 * (PI * u).sin());

        events.push(RecordedEvent::Touch {
            sample: RawTouchSample {
                x,
                y,
                force,
                altitude: 1.18,
                azimuth: 0.35,
                roll_angle: 0.0,
                timestamp_sec: t,
                estimation_update_index: 0,
                phase: phase_for_index(idx, total_samples),
                input_kind: TouchInputKind::Stylus as u8,
                flags: touch_flags::NONE,
                zoom_scale: 1.0,
            },
        });
    }

    StrokeRecording {
        format_version: RECORDING_FORMAT_VERSION,
        name: "sharp_cursive_corners_240hz".to_string(),
        sample_rate_hz: NOMINAL_SAMPLE_RATE_HZ,
        device_label: SYNTHETIC_DEVICE_LABEL.to_string(),
        events,
    }
}

fn generate_slow_pressure_ramp(rng: &mut DeterministicRng) -> StrokeRecording {
    let count = 480_usize;
    let rise_end = 300_usize;
    let min_force_norm = 0.333 / APPLE_PENCIL_MAX_FORCE; // ~0.07992
    let mut events = Vec::with_capacity(count);
    let mut prev_t = -1.0_f64;

    for idx in 0..count {
        let t_base = (idx as f64) * NOMINAL_DT_S;
        let t_jit = if idx == 0 || idx + 1 == count {
            0.0
        } else {
            rng.next_signed_f64() * 0.000_04
        };
        let t = round_f64_6((t_base + t_jit).max(prev_t + 0.001));
        prev_t = t;

        // Steady vertical travel at 96 pt/s (0.40 pt/sample > 0.2 pt merge spacing).
        let x = 120.0_f32;
        let y = round_f32_4(40.0 + 0.40 * (idx as f64));

        // Linear rising ramp 0.333 -> 4.1667 (normalized [0.08..1.0]), then smooth fall to 0.0.
        let force_norm = if idx <= rise_end {
            let u = (idx as f64) / (rise_end as f64);
            (1.0 - min_force_norm).mul_add(u, min_force_norm)
        } else {
            let v = ((idx - rise_end) as f64) / ((count - 1 - rise_end) as f64);
            (1.0 - v).max(0.0)
        };

        events.push(RecordedEvent::Touch {
            sample: RawTouchSample {
                x,
                y,
                force: round_f32_4(force_norm),
                altitude: 1.25,
                azimuth: 0.0,
                roll_angle: 0.0,
                timestamp_sec: t,
                estimation_update_index: 0,
                phase: phase_for_index(idx, count),
                input_kind: TouchInputKind::Stylus as u8,
                flags: touch_flags::NONE,
                zoom_scale: 1.0,
            },
        });
    }

    StrokeRecording {
        format_version: RECORDING_FORMAT_VERSION,
        name: "slow_pressure_ramp_240hz".to_string(),
        sample_rate_hz: NOMINAL_SAMPLE_RATE_HZ,
        device_label: SYNTHETIC_DEVICE_LABEL.to_string(),
        events,
    }
}

fn generate_delayed_force_jitter(rng: &mut DeterministicRng) -> StrokeRecording {
    let touch_count = 320_usize;
    let estimated_count = 280_usize; // Last 40 samples (~167 ms) finalize after all deliveries.
    let mut events = Vec::with_capacity(touch_count + estimated_count);
    let mut prev_t = -1.0_f64;

    for idx in 0..touch_count {
        let u = (idx as f64) / ((touch_count - 1) as f64);
        let t_base = (idx as f64) * NOMINAL_DT_S;
        let t_jit = if idx == 0 || idx + 1 == touch_count {
            0.0
        } else {
            rng.next_signed_f64() * 0.000_12
        };
        let t = round_f64_6((t_base + t_jit).max(prev_t + 0.000_5));
        prev_t = t;

        // Advance >= 1.2 pt/sample (>= 0.6 pt even with jitter) so no sample merges away its index.
        let jx = if idx == 0 || idx + 1 == touch_count {
            0.0
        } else {
            rng.next_signed_f64() * 0.15
        };
        let jy = if idx == 0 || idx + 1 == touch_count {
            0.0
        } else {
            rng.next_signed_f64() * 0.15
        };
        let x = round_f32_4(1.4_f64.mul_add(idx as f64, 40.0) + jx);
        let y = round_f32_4(55.0_f64.mul_add((2.0 * PI * u).sin(), 180.0) + jy);
        let real_force = round_f32_4(0.55 + 0.35 * (3.0 * PI * u).sin());
        let real_altitude = round_f32_4(1.15 + 0.10 * (PI * u).cos());
        let real_azimuth = round_f32_4(0.25 * (2.0 * PI * u).cos());

        if idx < estimated_count {
            let est_id = (idx + 1) as u64;
            events.push(RecordedEvent::Touch {
                sample: RawTouchSample {
                    x,
                    y,
                    force: round_f32_4(ESTIMATED_INITIAL_FORCE_NORM),
                    altitude: 1.0,
                    azimuth: 0.0,
                    roll_angle: 0.0,
                    timestamp_sec: t,
                    estimation_update_index: est_id,
                    phase: phase_for_index(idx, touch_count),
                    input_kind: TouchInputKind::Stylus as u8,
                    flags: touch_flags::ESTIMATED_FORCE | touch_flags::ESTIMATED_ALTITUDE,
                    zoom_scale: 1.0,
                },
            });

            // ~2% intentional late updates (135 ms > 120 ms wait barrier), well before Ended.
            let is_intentional_late = matches!(idx, 30 | 75 | 120 | 165 | 210 | 250);
            let delay_s = if is_intentional_late {
                0.135
            } else {
                rng.range_f64(0.015, 0.087)
            };
            let deliver_at_s = round_f64_6(t + delay_s);

            events.push(RecordedEvent::EstimatedForce {
                deliver_at_s,
                update: ForceUpdate {
                    estimation_update_index: est_id,
                    real_force,
                    real_altitude,
                    real_azimuth,
                    update_flags: force_update_flags::FORCE_FINAL
                        | force_update_flags::ALTITUDE_FINAL
                        | force_update_flags::AZIMUTH_FINAL,
                },
            });
        } else {
            events.push(RecordedEvent::Touch {
                sample: RawTouchSample {
                    x,
                    y,
                    force: real_force,
                    altitude: real_altitude,
                    azimuth: real_azimuth,
                    roll_angle: 0.0,
                    timestamp_sec: t,
                    estimation_update_index: 0,
                    phase: phase_for_index(idx, touch_count),
                    input_kind: TouchInputKind::Stylus as u8,
                    flags: touch_flags::NONE,
                    zoom_scale: 1.0,
                },
            });
        }
    }

    sort_events_chronologically(&mut events);

    StrokeRecording {
        format_version: RECORDING_FORMAT_VERSION,
        name: "delayed_force_jitter_240hz".to_string(),
        sample_rate_hz: NOMINAL_SAMPLE_RATE_HZ,
        device_label: SYNTHETIC_DEVICE_LABEL.to_string(),
        events,
    }
}

fn generate_high_speed_flick_taper(rng: &mut DeterministicRng) -> StrokeRecording {
    let count = 200_usize;
    let mut events = Vec::with_capacity(count);
    let mut prev_t = -1.0_f64;
    let mut cur_x = 40.0_f64;
    let mut cur_y = 260.0_f64;

    for idx in 0..count {
        let u = (idx as f64) / ((count - 1) as f64);
        let t_base = (idx as f64) * NOMINAL_DT_S;
        let t_jit = if idx == 0 || idx + 1 == count {
            0.0
        } else {
            rng.next_signed_f64() * 0.000_15
        };
        let t = round_f64_6((t_base + t_jit).max(prev_t + 0.000_5));
        let dt = if idx == 0 {
            0.0
        } else {
            (t - prev_t).max(0.000_5)
        };
        prev_t = t;

        // Realistic iPad pen flick: steady 260 pt/s entry accelerating into a crisp 2500-3400 pt/s
        // flick over the final ~115 ms (~450 pt total length, naturally fitting an iPad canvas).
        let flick_ramp = if u < 0.84 {
            0.0
        } else {
            let f = (u - 0.84) / 0.16;
            f * f
        };
        let speed_pts = 260.0 + 3140.0 * flick_ramp;
        let heading = -0.30 + 0.45 * (PI * u).sin();
        if idx > 0 {
            cur_x += speed_pts * dt * heading.cos();
            cur_y += speed_pts * dt * heading.sin();
        }

        let jx = if idx == 0 || idx + 1 == count {
            0.0
        } else {
            rng.next_signed_f64() * 0.35
        };
        let jy = if idx == 0 || idx + 1 == count {
            0.0
        } else {
            rng.next_signed_f64() * 0.35
        };

        // Calligraphic pressure taper: strong start -> rapid lift-off taper to 0.02.
        let force = round_f32_4((0.82 * (1.0 - u).powf(1.4)).max(0.02));

        events.push(RecordedEvent::Touch {
            sample: RawTouchSample {
                x: round_f32_4(cur_x + jx),
                y: round_f32_4(cur_y + jy),
                force,
                altitude: round_f32_4(1.05 - 0.35 * u),
                azimuth: round_f32_4(heading),
                roll_angle: 0.0,
                timestamp_sec: t,
                estimation_update_index: 0,
                phase: phase_for_index(idx, count),
                input_kind: TouchInputKind::Stylus as u8,
                flags: touch_flags::NONE,
                zoom_scale: 1.0,
            },
        });
    }

    StrokeRecording {
        format_version: RECORDING_FORMAT_VERSION,
        name: "high_speed_flick_taper_240hz".to_string(),
        sample_rate_hz: NOMINAL_SAMPLE_RATE_HZ,
        device_label: SYNTHETIC_DEVICE_LABEL.to_string(),
        events,
    }
}

/// Deterministically generates the canonical 5-fixture 240 Hz synthetic Apple Pencil suite from
/// `seed` (canonical default: [`DEFAULT_SYNTHETIC_SEED`]).
#[must_use]
pub fn generate_synthetic_suite(seed: u64) -> Vec<StrokeRecording> {
    let mut rng = DeterministicRng::from_seed(seed);
    vec![
        generate_rapid_circles(&mut rng),
        generate_sharp_cursive_corners(&mut rng),
        generate_slow_pressure_ramp(&mut rng),
        generate_delayed_force_jitter(&mut rng),
        generate_high_speed_flick_taper(&mut rng),
    ]
}

// ============================================================================
// 12-Scenario Single-Variable Ablation Matrix
// ============================================================================

fn default_ablation_brush() -> BrushConfigC {
    BrushConfigC {
        brush_kind: 0,
        width_source: 3, // ForceAndSpeed
        nib_rule: 1,     // DownStroke
        rotation_mode: 0,
        base_width: 2.5,
        min_width_mul: 0.40,
        max_width_mul: 2.02,
        nib_angle_rad: FRAC_PI_2 as f32,
        nib_thin: 0.60,
        streamline: 0.0,
        opacity: 1.0,
        rgba_packed: pack_premul_rgba8(18, 22, 28, 255),
        stamp_spacing: 0.0,
        flags: 0,
        reserved: 0,
    }
}

fn make_scenario(
    name: &'static str,
    options: &InkPipelineOptions,
    brush: BrushConfigC,
    zoom_override: Option<f32>,
) -> AblationScenario {
    AblationScenario {
        name,
        options: *options,
        brush,
        zoom_override,
    }
}

/// Returns the canonical 12-scenario ablation suite matching `T-006` (`Defaults`, `NoSmoothing`,
/// `OneEuroPosition`, `OneEuroForce`, `OneEuroSpeed`, `ForceOnlyWidth`, `SpeedOnlyWidth`,
/// `NibBroadEdgeWidth`, `NoForceWait`, `FoldsPatched`, `CubicCenterline`, `Zoom4x`).
#[must_use]
pub fn ablation_scenarios() -> [AblationScenario; 12] {
    let base_opts = InkPipelineOptions::default();
    let base_brush = default_ablation_brush();

    let mut no_smoothing = base_opts;
    no_smoothing.clean.position_mode = PositionSmoothing::Off;
    no_smoothing.clean.pressure_mode = ScalarSmoothing::Off;
    no_smoothing.clean.speed_mode = ScalarSmoothing::Off;

    let mut one_euro_pos = base_opts;
    one_euro_pos.clean.position_mode = PositionSmoothing::OneEuro;

    let mut one_euro_force = base_opts;
    one_euro_force.clean.pressure_mode = ScalarSmoothing::OneEuro;

    let mut one_euro_speed = base_opts;
    one_euro_speed.clean.speed_mode = ScalarSmoothing::OneEuro;

    let mut force_only = base_opts;
    force_only.width.source = WidthSource::Force;
    let force_only_brush = BrushConfigC {
        width_source: 1,
        ..base_brush
    };

    let mut speed_only = base_opts;
    speed_only.width.source = WidthSource::Speed;
    let speed_only_brush = BrushConfigC {
        width_source: 2,
        ..base_brush
    };

    let mut nib_broad = base_opts;
    nib_broad.width.source = WidthSource::Nib;
    nib_broad.width.nib_rule = NibRule::BroadEdge;
    nib_broad.width.nib_angle_deg = 45.0;
    nib_broad.width.nib_thin_ratio = 0.35;
    let nib_broad_brush = BrushConfigC {
        width_source: 4,
        nib_rule: 2,
        nib_angle_rad: FRAC_PI_4 as f32,
        nib_thin: 0.35,
        ..base_brush
    };

    let mut no_force_wait = base_opts;
    no_force_wait.width.waits_for_real_force = false;

    let mut folds_patched = base_opts;
    folds_patched.outline.fold_rule = FoldRule::Patch;

    let mut cubic_centerline = base_opts;
    cubic_centerline.centerline.curve = CentreLineCurve::Cubic;

    [
        make_scenario("Defaults", &base_opts, base_brush, None),
        make_scenario("NoSmoothing", &no_smoothing, base_brush, None),
        make_scenario("OneEuroPosition", &one_euro_pos, base_brush, None),
        make_scenario("OneEuroForce", &one_euro_force, base_brush, None),
        make_scenario("OneEuroSpeed", &one_euro_speed, base_brush, None),
        make_scenario("ForceOnlyWidth", &force_only, force_only_brush, None),
        make_scenario("SpeedOnlyWidth", &speed_only, speed_only_brush, None),
        make_scenario("NibBroadEdgeWidth", &nib_broad, nib_broad_brush, None),
        make_scenario("NoForceWait", &no_force_wait, base_brush, None),
        make_scenario("FoldsPatched", &folds_patched, base_brush, None),
        make_scenario("CubicCenterline", &cubic_centerline, base_brush, None),
        make_scenario("Zoom4x", &base_opts, base_brush, Some(4.0)),
    ]
}

// ============================================================================
// End-to-End 240 Hz Pipeline Replay & Numerical Diagnostics
// ============================================================================

#[inline]
fn event_time_s(event: &RecordedEvent) -> f64 {
    match event {
        RecordedEvent::Touch { sample } => sample.timestamp_sec,
        RecordedEvent::EstimatedForce { deliver_at_s, .. } => *deliver_at_s,
    }
}

#[inline]
fn event_kind_order(event: &RecordedEvent) -> u8 {
    match event {
        RecordedEvent::Touch { .. } => 0,
        RecordedEvent::EstimatedForce { .. } => 1,
    }
}

fn sort_events_chronologically(events: &mut [RecordedEvent]) {
    events.sort_by(|a, b| {
        event_time_s(a)
            .total_cmp(&event_time_s(b))
            .then_with(|| event_kind_order(a).cmp(&event_kind_order(b)))
    });
}

fn build_sorted_event_indices(events: &[RecordedEvent]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..events.len()).collect();
    order.sort_by(|&ia, &ib| match (events.get(ia), events.get(ib)) {
        (Some(a), Some(b)) => event_time_s(a)
            .total_cmp(&event_time_s(b))
            .then_with(|| event_kind_order(a).cmp(&event_kind_order(b)))
            .then_with(|| ia.cmp(&ib)),
        _ => Ordering::Equal,
    });
    order
}

fn count_injected_late_updates(events: &[RecordedEvent], wait_s: f64) -> u32 {
    let mut touch_times: Vec<(u64, f64)> = Vec::new();
    for ev in events {
        if let RecordedEvent::Touch { sample } = ev {
            if sample.estimation_update_index != 0 {
                touch_times.push((sample.estimation_update_index, sample.timestamp_sec));
            }
        }
    }
    if touch_times.is_empty() {
        return 0;
    }
    touch_times.sort_by_key(|&(id, _)| id);

    let mut late = 0_u32;
    for ev in events {
        if let RecordedEvent::EstimatedForce {
            deliver_at_s,
            update,
        } = ev
        {
            if let Ok(pos) =
                touch_times.binary_search_by_key(&update.estimation_update_index, |&(id, _)| id)
            {
                if let Some(&(_, touch_ts)) = touch_times.get(pos) {
                    if (*deliver_at_s - touch_ts) > wait_s {
                        late = late.saturating_add(1);
                    }
                }
            }
        }
    }
    late
}

struct ReplayWorkspace {
    kept_points: Vec<StrokePoint>,
    ribbon_vertices: Vec<InkRibbonVertex>,
    ribbon_indices: Vec<u32>,
    chunk_verts: Vec<InkRibbonVertex>,
    chunk_indices: Vec<u32>,
    live_tail_scratch: Vec<StrokePoint>,
    committed_cursor: usize,
    chunk_size: usize,
}

impl ReplayWorkspace {
    fn new(touch_estimate: usize, chunk_size: usize) -> Self {
        Self {
            kept_points: Vec::with_capacity(touch_estimate.max(64)),
            ribbon_vertices: Vec::with_capacity(touch_estimate.saturating_mul(16).max(1024)),
            ribbon_indices: Vec::with_capacity(touch_estimate.saturating_mul(48).max(3072)),
            chunk_verts: vec![InkRibbonVertex::default(); REPLAY_CHUNK_VERTEX_CAP],
            chunk_indices: vec![0_u32; REPLAY_CHUNK_INDEX_CAP],
            live_tail_scratch: Vec::with_capacity(LIVE_PREVIEW_MAX_POINTS + 4),
            committed_cursor: 0,
            chunk_size: chunk_size.max(4),
        }
    }

    fn drain_rdp(&mut self, pipeline: &mut LiveStrokePipeline) {
        let ring = &mut pipeline.scratch_mut().rdp_window;
        while let Some(pt) = ring.pop_front() {
            self.kept_points.push(pt);
        }
    }

    fn append_chunk(&mut self, pipeline: &mut LiveStrokePipeline, start: usize, end: usize) {
        let Some(points) = self.kept_points.get(start..end) else {
            return;
        };
        if points.is_empty() {
            return;
        }
        match pipeline.tessellate_ribbon_into(
            points,
            &mut self.chunk_verts,
            &mut self.chunk_indices,
        ) {
            Ok(counts) => {
                if counts.vertex_count == 0 || counts.index_count == 0 {
                    return;
                }
                let Ok(base_vertex) = u32::try_from(self.ribbon_vertices.len()) else {
                    return;
                };
                if let Some(vs) = self.chunk_verts.get(..counts.vertex_count) {
                    self.ribbon_vertices.extend_from_slice(vs);
                }
                if let Some(idxs) = self.chunk_indices.get(..counts.index_count) {
                    for &idx in idxs {
                        self.ribbon_indices.push(base_vertex.saturating_add(idx));
                    }
                }
            }
            Err(InkError::BufferTooSmall) => {
                let rgba = pipeline.brush().rgba_packed;
                let flags = pipeline.brush().flags;
                let mut tmp_v = Vec::new();
                let mut tmp_i = Vec::new();
                pipeline
                    .tessellator_mut()
                    .tessellate_ribbon(points, rgba, flags, &mut tmp_v, &mut tmp_i, None);
                let Ok(base_vertex) = u32::try_from(self.ribbon_vertices.len()) else {
                    return;
                };
                self.ribbon_vertices.extend_from_slice(&tmp_v);
                for idx in tmp_i {
                    self.ribbon_indices.push(base_vertex.saturating_add(idx));
                }
            }
            Err(_) => {}
        }
    }

    fn flush_ready_chunks(&mut self, pipeline: &mut LiveStrokePipeline) -> bool {
        let max_batch = self.chunk_size.clamp(2, INCREMENTAL_FLUSH_MAX_POINTS);
        let uncommitted = self.kept_points.len().saturating_sub(self.committed_cursor);
        if uncommitted < 2 {
            return false;
        }
        let mut flush_len = 0_usize;
        if uncommitted >= max_batch {
            flush_len = max_batch;
        } else {
            let mut arc = 0.0_f64;
            let anchor = self.committed_cursor.saturating_sub(1);
            if let Some(slice) = self.kept_points.get(anchor..) {
                for pair in slice.windows(2) {
                    if let (Some(a), Some(b)) = (pair.first(), pair.get(1)) {
                        arc += hypot(
                            f64::from(b.x) - f64::from(a.x),
                            f64::from(b.y) - f64::from(a.y),
                        );
                    }
                }
            }
            if arc >= INCREMENTAL_FLUSH_ARC_PT {
                flush_len = uncommitted;
            }
        }
        if flush_len == 0 {
            return false;
        }
        let start = self.committed_cursor.saturating_sub(1);
        let end = (self.committed_cursor + flush_len).min(self.kept_points.len());
        self.append_chunk(pipeline, start, end);
        self.committed_cursor = end;
        true
    }

    fn flush_remaining_chunks(&mut self, pipeline: &mut LiveStrokePipeline) {
        let max_batch = self.chunk_size.clamp(2, INCREMENTAL_FLUSH_MAX_POINTS);
        while self.committed_cursor < self.kept_points.len() {
            let start = self.committed_cursor.saturating_sub(1);
            let end = (self.committed_cursor + max_batch).min(self.kept_points.len());
            self.append_chunk(pipeline, start, end);
            self.committed_cursor = end;
        }
    }

    fn tessellate_live_tail(&mut self, pipeline: &mut LiveStrokePipeline) {
        self.live_tail_scratch.clear();
        let preview = pipeline.rdp_preview_tail();
        if preview.len() >= 2 {
            // Tessellate only the active live tip (last <= LIVE_PREVIEW_MAX_POINTS points)
            // so per-sample GPU preview cost stays strictly O(1) independent of stroke length.
            let take_start = preview.len().saturating_sub(LIVE_PREVIEW_MAX_POINTS);
            if let Some(tip) = preview.get(take_start..) {
                self.live_tail_scratch.extend_from_slice(tip);
            }
        } else if let Some(last_kept) = self.kept_points.last().copied() {
            self.live_tail_scratch.push(last_kept);
            if let Some(&tip) = preview.last() {
                if tip.x.to_bits() != last_kept.x.to_bits()
                    || tip.y.to_bits() != last_kept.y.to_bits()
                {
                    self.live_tail_scratch.push(tip);
                }
            }
        }
        if !self.live_tail_scratch.is_empty() {
            let _ = pipeline.tessellate_ribbon_into(
                &self.live_tail_scratch,
                &mut self.chunk_verts,
                &mut self.chunk_indices,
            );
        }
    }
}

fn summarize_sample_latencies(sample_durations_us: &mut [f64]) -> (f64, f64, f64, f64) {
    if sample_durations_us.is_empty() {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let sum: f64 = sample_durations_us.iter().copied().sum();
    let mean = sum / (sample_durations_us.len() as f64);
    sample_durations_us.sort_by(f64::total_cmp);
    let p50 = percentile_sorted(sample_durations_us, 0.50);
    let p99 = percentile_sorted(sample_durations_us, 0.99);
    let max = sample_durations_us.last().copied().unwrap_or(0.0);
    (mean, p50, p99, max)
}

fn percentile_sorted(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let last = sorted.len() - 1;
    let raw_idx = ((last as f64) * p.clamp(0.0, 1.0)).ceil() as usize;
    sorted.get(raw_idx.min(last)).copied().unwrap_or(0.0)
}

#[derive(Copy, Clone)]
struct SweepEdge {
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
    edge_idx: usize,
    a0: Vec2,
    a1: Vec2,
}

fn count_ring_self_intersections_fast(ring: &[[f64; 2]]) -> usize {
    let len = ring.len();
    if len < 4 {
        return 0;
    }

    let mut edges = Vec::with_capacity(len);
    for i in 0..len {
        let i_next = if i + 1 == len { 0 } else { i + 1 };
        let (Some(&p0), Some(&p1)) = (ring.get(i), ring.get(i_next)) else {
            continue;
        };
        let a0 = Vec2::new(p0[0], p0[1]);
        let a1 = Vec2::new(p1[0], p1[1]);
        edges.push(SweepEdge {
            min_x: a0.x.min(a1.x),
            max_x: a0.x.max(a1.x),
            min_y: a0.y.min(a1.y),
            max_y: a0.y.max(a1.y),
            edge_idx: i,
            a0,
            a1,
        });
    }

    edges.sort_by(|a, b| a.min_x.total_cmp(&b.min_x));

    let mut count = 0_usize;
    let eps = 1e-9;
    for i in 0..edges.len() {
        let Some(&ea) = edges.get(i) else {
            break;
        };
        for j in (i + 1)..edges.len() {
            let Some(&eb) = edges.get(j) else {
                break;
            };
            if eb.min_x > ea.max_x + eps {
                break;
            }
            if eb.min_y > ea.max_y + eps || ea.min_y > eb.max_y + eps {
                continue;
            }
            let diff = ea.edge_idx.abs_diff(eb.edge_idx);
            if diff <= 1 || diff + 1 == len {
                continue;
            }
            if intersect_segments(ea.a0, ea.a1, eb.a0, eb.a1).is_some() {
                count += 1;
            }
        }
    }
    count
}

fn compute_width_diagnostics(kept_points: &[StrokePoint]) -> (f64, usize) {
    if kept_points.len() < 2 {
        return (0.0, 0);
    }

    let mut max_dw_ds = 0.0_f64;
    let mut peak_force_idx = 0_usize;
    let mut peak_force = f32::NEG_INFINITY;

    for (idx, pt) in kept_points.iter().enumerate() {
        if pt.force > peak_force {
            peak_force = pt.force;
            peak_force_idx = idx;
        }
    }

    for pair in kept_points.windows(2) {
        let (Some(p0), Some(p1)) = (pair.first(), pair.get(1)) else {
            continue;
        };
        let ds = hypot(
            f64::from(p1.x) - f64::from(p0.x),
            f64::from(p1.y) - f64::from(p0.y),
        );
        if ds > 1e-4 {
            let dw = (f64::from(p1.width) - f64::from(p0.width)).abs();
            let rate = dw / ds;
            if rate.is_finite() && rate > max_dw_ds {
                max_dw_ds = rate;
            }
        }
    }

    let mut violations = 0_usize;
    if peak_force_idx >= 1 {
        if let Some(rising) = kept_points.get(..=peak_force_idx) {
            for pair in rising.windows(2) {
                let (Some(p0), Some(p1)) = (pair.first(), pair.get(1)) else {
                    continue;
                };
                if f64::from(p1.width) + 1e-4 < f64::from(p0.width) {
                    violations += 1;
                }
            }
        }
    }

    (max_dw_ds, violations)
}

fn build_replay_output(
    scenario_name: &'static str,
    pipeline: &mut LiveStrokePipeline,
    ws: ReplayWorkspace,
    sample_durations_us: &mut [f64],
    raw_sample_count: usize,
    pen_up_us: f64,
    injected_late_updates: u32,
) -> ReplayOutput {
    let metrics = pipeline.width_stage().metrics();
    let (mean_us, p50_us, p99_us, max_us) = summarize_sample_latencies(sample_durations_us);

    let mut rings = Vec::new();
    pipeline
        .tessellator_mut()
        .build_closed_outline_polygon(&ws.kept_points, &mut rings, None);
    let self_intersection_count = rings.iter().fold(0_usize, |acc, ring| {
        acc.saturating_add(count_ring_self_intersections_fast(ring))
    });
    let (max_width_derivative, non_monotonic_ramp_violations) =
        compute_width_diagnostics(&ws.kept_points);

    let report = PipelineBenchReport {
        scenario_name,
        raw_sample_count,
        kept_point_count: ws.kept_points.len(),
        vertex_count: ws.ribbon_vertices.len(),
        index_count: ws.ribbon_indices.len(),
        mean_us_per_sample: mean_us,
        p50_us_per_sample: p50_us,
        p99_us_per_sample: p99_us,
        max_us_per_sample: max_us,
        pen_up_us,
        late_force_updates: metrics.late_updates_dropped,
        self_intersection_count,
    };

    ReplayOutput {
        report,
        kept_points: ws.kept_points,
        ribbon_vertices: ws.ribbon_vertices,
        ribbon_indices: ws.ribbon_indices,
        max_width_derivative,
        non_monotonic_ramp_violations,
        reconciled_force_updates: metrics.resolved_updates,
        injected_late_updates,
    }
}

/// Replays `recording` chronologically through the full `T-002`..`T-005` pipeline configured by
/// `scenario` using pre-allocated slices and $O(1)$ incremental chunk tessellation.
#[must_use]
pub fn replay_recording(recording: &StrokeRecording, scenario: &AblationScenario) -> ReplayOutput {
    let Ok(mut pipeline) = LiveStrokePipeline::new(scenario.options) else {
        return ReplayOutput {
            report: PipelineBenchReport {
                scenario_name: scenario.name,
                ..PipelineBenchReport::default()
            },
            ..ReplayOutput::default()
        };
    };
    if pipeline.begin_stroke(1, 0, scenario.brush).is_err() {
        return ReplayOutput {
            report: PipelineBenchReport {
                scenario_name: scenario.name,
                ..PipelineBenchReport::default()
            },
            ..ReplayOutput::default()
        };
    }

    let sorted_indices = build_sorted_event_indices(&recording.events);
    let injected_late_updates =
        count_injected_late_updates(&recording.events, scenario.options.width.real_force_wait_s);
    let touch_estimate = recording
        .events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::Touch { .. }))
        .count();

    let mut ws = ReplayWorkspace::new(touch_estimate, scenario.options.chunk_size);
    let mut sample_durations_us: Vec<f64> = Vec::with_capacity(touch_estimate);
    let mut raw_sample_count = 0_usize;
    let mut pen_up_us = 0.0_f64;

    for ev_idx in sorted_indices {
        let Some(event) = recording.events.get(ev_idx) else {
            continue;
        };
        match event {
            RecordedEvent::EstimatedForce { update, .. } => {
                if pipeline.state() == PipelineState::Active {
                    let _ = pipeline.apply_force_update(*update);
                    ws.drain_rdp(&mut pipeline);
                }
            }
            RecordedEvent::Touch { sample } => {
                let mut s = *sample;
                if let Some(zoom) = scenario.zoom_override {
                    s.zoom_scale = zoom;
                }
                raw_sample_count += 1;
                if pipeline.state() != PipelineState::Active {
                    continue;
                }
                if s.phase == TouchPhase::Ended as u8 {
                    let t_up = Instant::now();
                    let _ = pipeline.push_sample(s);
                    let _ = pipeline.end_stroke();
                    ws.drain_rdp(&mut pipeline);
                    ws.flush_remaining_chunks(&mut pipeline);
                    pen_up_us = t_up.elapsed().as_secs_f64() * 1e6;
                } else {
                    let t0 = Instant::now();
                    let _ = pipeline.push_sample(s);
                    ws.drain_rdp(&mut pipeline);
                    if !ws.flush_ready_chunks(&mut pipeline) {
                        ws.tessellate_live_tail(&mut pipeline);
                    }
                    sample_durations_us.push(t0.elapsed().as_secs_f64() * 1e6);
                }
            }
        }
    }

    if pipeline.state() == PipelineState::Active {
        let t_up = Instant::now();
        let _ = pipeline.end_stroke();
        ws.drain_rdp(&mut pipeline);
        ws.flush_remaining_chunks(&mut pipeline);
        pen_up_us = t_up.elapsed().as_secs_f64() * 1e6;
    }

    build_replay_output(
        scenario.name,
        &mut pipeline,
        ws,
        &mut sample_durations_us,
        raw_sample_count,
        pen_up_us,
        injected_late_updates,
    )
}

/// Evaluates all 12 [`ablation_scenarios`] across every recording in `recordings`, returning one
/// detailed `(recording_name, PipelineBenchReport)` entry per `(recording, scenario)` pair.
#[must_use]
pub fn run_ablation_matrix_detailed(
    recordings: &[StrokeRecording],
) -> Vec<(String, PipelineBenchReport)> {
    let scenarios = ablation_scenarios();
    let mut out = Vec::with_capacity(recordings.len().saturating_mul(scenarios.len()));
    for rec in recordings {
        for scenario in &scenarios {
            let replay = replay_recording(rec, scenario);
            out.push((rec.name.clone(), replay.report));
        }
    }
    out
}

/// Evaluates all 12 [`ablation_scenarios`] across `recordings` and aggregates one
/// [`PipelineBenchReport`] per scenario (`len() == 12`).
#[must_use]
pub fn run_ablation_matrix(recordings: &[StrokeRecording]) -> Vec<PipelineBenchReport> {
    let scenarios = ablation_scenarios();
    let mut reports = Vec::with_capacity(scenarios.len());

    for scenario in &scenarios {
        let mut agg = PipelineBenchReport {
            scenario_name: scenario.name,
            ..PipelineBenchReport::default()
        };
        let mut weighted_mean_sum = 0.0_f64;
        let mut p50_sum = 0.0_f64;
        let mut rec_count = 0_usize;

        for rec in recordings {
            let r = replay_recording(rec, scenario).report;
            agg.raw_sample_count = agg.raw_sample_count.saturating_add(r.raw_sample_count);
            agg.kept_point_count = agg.kept_point_count.saturating_add(r.kept_point_count);
            agg.vertex_count = agg.vertex_count.saturating_add(r.vertex_count);
            agg.index_count = agg.index_count.saturating_add(r.index_count);
            agg.late_force_updates = agg.late_force_updates.saturating_add(r.late_force_updates);
            agg.self_intersection_count = agg
                .self_intersection_count
                .saturating_add(r.self_intersection_count);
            weighted_mean_sum += r.mean_us_per_sample * (r.raw_sample_count as f64);
            p50_sum += r.p50_us_per_sample;
            agg.p99_us_per_sample = agg.p99_us_per_sample.max(r.p99_us_per_sample);
            agg.max_us_per_sample = agg.max_us_per_sample.max(r.max_us_per_sample);
            agg.pen_up_us = agg.pen_up_us.max(r.pen_up_us);
            rec_count += 1;
        }

        if agg.raw_sample_count > 0 {
            agg.mean_us_per_sample = weighted_mean_sum / (agg.raw_sample_count as f64);
        }
        if rec_count > 0 {
            agg.p50_us_per_sample = p50_sum / (rec_count as f64);
        }
        reports.push(agg);
    }

    reports
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_suite_is_deterministic_and_has_exact_five_scenarios() {
        let suite_a = generate_synthetic_suite(DEFAULT_SYNTHETIC_SEED);
        let suite_b = generate_synthetic_suite(DEFAULT_SYNTHETIC_SEED);
        assert_eq!(suite_a, suite_b);
        assert_eq!(suite_a.len(), 5);

        let names: Vec<&str> = suite_a.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "rapid_circles_240hz",
                "sharp_cursive_corners_240hz",
                "slow_pressure_ramp_240hz",
                "delayed_force_jitter_240hz",
                "high_speed_flick_taper_240hz",
            ]
        );

        let other_seed = generate_synthetic_suite(DEFAULT_SYNTHETIC_SEED ^ 0x55AA);
        assert_ne!(suite_a[0].events, other_seed[0].events);
    }

    #[test]
    fn json_roundtrip_is_bit_exact_and_rejects_invalid_inputs() {
        let suite = generate_synthetic_suite(DEFAULT_SYNTHETIC_SEED);
        for rec in &suite {
            let json = save_recording_json(rec);
            let parsed = load_recording_json(&json).expect("valid recording JSON must parse");
            assert_eq!(parsed, *rec);
        }

        // Test string escaping and surrogate handling.
        let mut custom = suite[0].clone();
        custom.name = "esc \"quote\" \\slash\nline\t\u{0007}".to_string();
        let json = save_recording_json(&custom);
        let parsed = load_recording_json(&json).expect("escaped JSON must parse");
        assert_eq!(parsed, custom);

        // Strict error checks.
        assert!(load_recording_json("").is_err());
        assert!(load_recording_json("{}").is_err());
        assert!(load_recording_json(
            r#"{"format_version":99,"name":"a","sample_rate_hz":240.0,"device_label":"d","events":[]}"#
        )
        .is_err());
        assert!(load_recording_json(
            r#"{"format_version":1,"name":"a","sample_rate_hz":240.0,"device_label":"d","events":[]} trailing"#
        )
        .is_err());
        assert!(load_recording_json(
            r#"{"format_version":1,"name":"a","sample_rate_hz":0.0,"device_label":"d","events":[]}"#
        )
        .is_err());
    }

    #[test]
    fn csv_roundtrip_preserves_touch_rows_and_validates_errors() {
        let suite = generate_synthetic_suite(DEFAULT_SYNTHETIC_SEED);
        let ramp = &suite[2];
        let csv = save_recording_csv(ramp, 4.1667);
        let loaded = load_recording_csv(&csv, 4.1667).expect("CSV roundtrip must succeed");

        assert_eq!(loaded.format_version, RECORDING_FORMAT_VERSION);
        assert_eq!(loaded.events.len(), ramp.events.len());
        for (orig, dec) in ramp.events.iter().zip(loaded.events.iter()) {
            if let (RecordedEvent::Touch { sample: a }, RecordedEvent::Touch { sample: b }) =
                (orig, dec)
            {
                assert_eq!(a.phase, b.phase);
                assert!((a.timestamp_sec - b.timestamp_sec).abs() < 1e-6);
                assert!((a.x - b.x).abs() < 1e-4);
                assert!((a.y - b.y).abs() < 1e-4);
                assert!((a.force - b.force).abs() < 1e-4);
            }
        }

        assert!(load_recording_csv(&csv, 0.0).is_err());
        assert!(load_recording_csv(&csv, f32::NAN).is_err());
        assert!(load_recording_csv("phase,timestamp,force,location_x,location_y\n", 1.0).is_err());
        assert!(load_recording_csv("9,0.0,0.5,1.0,2.0\n", 1.0).is_err());
    }

    #[test]
    fn report_to_json_emits_valid_fields() {
        let report = PipelineBenchReport {
            scenario_name: "Defaults",
            raw_sample_count: 360,
            kept_point_count: 82,
            vertex_count: 1024,
            index_count: 3000,
            mean_us_per_sample: 12.5,
            p50_us_per_sample: 11.0,
            p99_us_per_sample: 28.25,
            max_us_per_sample: 44.0,
            pen_up_us: 65.5,
            late_force_updates: 6,
            self_intersection_count: 0,
        };
        let json = report_to_json(&report);
        assert!(json.contains("\"scenario_name\":\"Defaults\""));
        assert!(json.contains("\"raw_sample_count\":360"));
        assert!(json.contains("\"p50_us_per_sample\":11.0"));
        assert!(json.contains("\"self_intersection_count\":0"));
    }

    #[test]
    fn numerical_quality_gates_hold_for_synthetic_suite() {
        let suite = generate_synthetic_suite(DEFAULT_SYNTHETIC_SEED);
        let default_scenario = ablation_scenarios()[0];

        // 1. sharp_cursive_corners_240hz: 0 self-intersections, kept <= 40% of raw
        let corners_out = replay_recording(&suite[1], &default_scenario);
        assert_eq!(corners_out.report.self_intersection_count, 0);
        assert!(
            corners_out.report.kept_point_count * 100 <= corners_out.report.raw_sample_count * 40,
            "expected kept <= 40% of raw, got {}/{}",
            corners_out.report.kept_point_count,
            corners_out.report.raw_sample_count
        );

        // 2. slow_pressure_ramp_240hz: monotonic rising ramp & |dw/ds| <= 0.305
        let ramp_out = replay_recording(&suite[2], &default_scenario);
        assert_eq!(ramp_out.non_monotonic_ramp_violations, 0);
        assert!(
            ramp_out.max_width_derivative <= 0.305,
            "expected max |dw/ds| <= 0.305, got {}",
            ramp_out.max_width_derivative
        );

        // 3. delayed_force_jitter_240hz: 100% of 15-87 ms reconciled, late == injected_late > 0
        let jitter_out = replay_recording(&suite[3], &default_scenario);
        assert!(jitter_out.injected_late_updates > 0);
        assert_eq!(
            jitter_out.report.late_force_updates,
            jitter_out.injected_late_updates
        );
        let total_force_events = suite[3]
            .events
            .iter()
            .filter(|e| matches!(e, RecordedEvent::EstimatedForce { .. }))
            .count() as u32;
        assert_eq!(
            jitter_out.reconciled_force_updates + jitter_out.report.late_force_updates,
            total_force_events
        );

        // 4. Bit-exact determinism across consecutive replays
        for rec in &suite {
            let run1 = replay_recording(rec, &default_scenario);
            let run2 = replay_recording(rec, &default_scenario);
            assert_eq!(run1.kept_points, run2.kept_points);
            assert_eq!(run1.ribbon_vertices, run2.ribbon_vertices);
            assert_eq!(run1.ribbon_indices, run2.ribbon_indices);
            assert!(run1.report.vertex_count > 0);
            assert!(run1.report.index_count > 0);
        }
    }

    #[test]
    fn fixtures_on_disk_match_synthetic_generator() {
        let on_disk = [
            include_str!("../fixtures/rapid_circles_240hz.json"),
            include_str!("../fixtures/sharp_cursive_corners_240hz.json"),
            include_str!("../fixtures/slow_pressure_ramp_240hz.json"),
            include_str!("../fixtures/delayed_force_jitter_240hz.json"),
            include_str!("../fixtures/high_speed_flick_taper_240hz.json"),
        ];
        let expected = generate_synthetic_suite(DEFAULT_SYNTHETIC_SEED);
        assert_eq!(on_disk.len(), expected.len());
        for (raw_json, rec) in on_disk.iter().zip(expected.iter()) {
            let parsed = load_recording_json(raw_json).expect("fixture JSON must parse");
            assert_eq!(parsed, *rec);
            assert_eq!(raw_json.replace("\r\n", "\n"), save_recording_json(rec));
        }
    }

    #[test]
    fn ablation_matrix_covers_all_12_scenarios_without_nan_or_empty_geometry() {
        let suite = generate_synthetic_suite(DEFAULT_SYNTHETIC_SEED);
        let scenarios = ablation_scenarios();
        assert_eq!(scenarios.len(), 12);

        let subset = &suite[1..3];
        let reports = run_ablation_matrix(subset);
        assert_eq!(reports.len(), 12);
        for rep in &reports {
            assert!(rep.raw_sample_count > 0);
            assert!(rep.kept_point_count > 0);
            assert!(rep.vertex_count > 0);
            assert!(rep.index_count > 0);
            assert!(rep.mean_us_per_sample.is_finite());
            assert!(rep.p50_us_per_sample.is_finite());
            assert!(rep.p99_us_per_sample.is_finite());
            assert!(rep.max_us_per_sample.is_finite());
            assert!(rep.pen_up_us.is_finite());
        }

        let detailed = run_ablation_matrix_detailed(&suite[1..2]);
        assert_eq!(detailed.len(), 12);
    }
}
