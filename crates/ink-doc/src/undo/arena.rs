//! Slab-backed `Zstd`-compressed payload arena for Undo/Redo snapshots (`T-026`).
//!
//! Stores compressed deleted strokes, split originals, bit-exact transform snapshots,
//! page snapshots, and attachment `JSON` strings in a contiguous byte slab addressed by
//! generational [`ArenaSlotId`] handles. When freed dead bytes exceed 50% of a slab at
//! or above [`ARENA_COMPACTION_MIN_SLAB_BYTES`], compaction runs automatically to reclaim
//! memory without invalidating any live [`ArenaSlotId`].

use std::io::{self, Read, Write};

use ink_contracts::BRUSH_BLOB_V1_LEN;

use crate::codec::{
    decode_strokes_zstd, encode_strokes_zstd, BrushKind, StrokePoint, StrokeRecord,
    DEFAULT_ZSTD_LEVEL, MAX_DECOMPRESSED_BLOB_BYTES, MAX_POINTS_PER_STROKE, MAX_STROKES_PER_BLOB,
};
use crate::error::DocError;
use crate::manifest::StrokeId;

/// Minimum slab byte length before automatic dead-space compaction triggers (`4 KiB`).
pub const ARENA_COMPACTION_MIN_SLAB_BYTES: usize = 4096;

/// Magic header for bit-exact lossless stroke snapshots inside [`PayloadArena`].
const LOSSLESS_STROKES_MAGIC: [u8; 4] = *b"INKL";

/// Format version for bit-exact lossless stroke snapshots (`0x02` includes optional `brush_blob`).
const LOSSLESS_STROKES_VERSION: u8 = 0x02;

/// Initial capacity cap when decoding untrusted/corrupted counts (OOM guard).
const INITIAL_DECODE_ALLOC_CAP: usize = 4096;

/// Generational handle referencing a live payload slice inside a [`PayloadArena`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ArenaSlotId {
    pub index: u32,
    pub generation: u32,
    pub byte_len: u32,
}

#[derive(Debug, Clone, Copy)]
struct SlotEntry {
    offset: usize,
    len: usize,
    generation: u32,
    live: bool,
}

/// Slab-backed compressed byte pool for Undo/Redo command payloads (`Spec 05`, `T-026`).
#[derive(Debug, Default)]
pub struct PayloadArena {
    data: Vec<u8>,
    slots: Vec<SlotEntry>,
    free_indices: Vec<u32>,
    live_bytes: usize,
    dead_bytes: usize,
    live_slots: usize,
}

impl PayloadArena {
    /// Creates an empty [`PayloadArena`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Stores raw bytes in the slab and returns a generational [`ArenaSlotId`].
    ///
    /// Rejects payloads larger than `u32::MAX` bytes without panicking.
    pub fn alloc_raw(&mut self, bytes: &[u8]) -> Result<ArenaSlotId, DocError> {
        let byte_len = u32::try_from(bytes.len())
            .map_err(|_| invalid_input_error("arena payload length exceeds u32::MAX bytes"))?;

        let offset = self.data.len();

        if let Some(free_idx) = self.free_indices.pop() {
            let Some(entry) = self.slots.get_mut(free_idx as usize) else {
                return Err(invalid_data_error(
                    "arena free list referenced out-of-bounds slot index",
                ));
            };
            self.data.extend_from_slice(bytes);
            entry.offset = offset;
            entry.len = bytes.len();
            entry.live = true;
            self.live_bytes = self.live_bytes.saturating_add(bytes.len());
            self.live_slots = self.live_slots.saturating_add(1);
            return Ok(ArenaSlotId {
                index: free_idx,
                generation: entry.generation,
                byte_len,
            });
        }

        let index = u32::try_from(self.slots.len()).map_err(|_| {
            invalid_input_error("arena slot table capacity exceeds u32::MAX entries")
        })?;
        self.data.extend_from_slice(bytes);
        self.slots.push(SlotEntry {
            offset,
            len: bytes.len(),
            generation: 0,
            live: true,
        });
        self.live_bytes = self.live_bytes.saturating_add(bytes.len());
        self.live_slots = self.live_slots.saturating_add(1);

        Ok(ArenaSlotId {
            index,
            generation: 0,
            byte_len,
        })
    }

    /// Compresses `raw` using `Zstd` level 3 with frame `xxHash64` checksums and stores it in the slab.
    pub fn alloc_zstd(&mut self, raw: &[u8]) -> Result<ArenaSlotId, DocError> {
        let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), DEFAULT_ZSTD_LEVEL)?;
        encoder.include_checksum(true)?;
        encoder.set_pledged_src_size(Some(raw.len() as u64))?;
        encoder.write_all(raw)?;
        let compressed = encoder.finish()?;
        self.alloc_raw(&compressed)
    }

    /// Returns a borrowed slice of raw bytes for `slot` if it is live and matches generation & length.
    #[must_use]
    pub fn get_raw(&self, slot: ArenaSlotId) -> Option<&[u8]> {
        let entry = self.slots.get(slot.index as usize)?;
        if !entry.live || entry.generation != slot.generation || entry.len != slot.byte_len as usize
        {
            return None;
        }
        let end = entry.offset.checked_add(entry.len)?;
        self.data.get(entry.offset..end)
    }

    /// Decompresses a `Zstd`-framed slot with a `64 MiB` upper bound against decompression bombs.
    ///
    /// Returns [`DocError::Io`] on stale, corrupted, or oversized payloads and never panics.
    pub fn read_zstd(&self, slot: ArenaSlotId) -> Result<Vec<u8>, DocError> {
        let compressed = self.get_raw(slot).ok_or_else(|| stale_slot_error(slot))?;
        let decoder = zstd::stream::read::Decoder::with_buffer(compressed)?;
        let cap_plus_one = (MAX_DECOMPRESSED_BLOB_BYTES as u64).saturating_add(1);
        let mut limited = decoder.take(cap_plus_one);
        let mut decompressed = Vec::with_capacity(compressed.len().saturating_mul(4).min(262_144));
        limited.read_to_end(&mut decompressed)?;

        if decompressed.len() > MAX_DECOMPRESSED_BLOB_BYTES {
            return Err(invalid_data_error(
                "decompressed arena payload exceeds 64 MiB limit",
            ));
        }

        Ok(decompressed)
    }

    /// Frees `slot`, bumping its generation to invalidate stale handles.
    ///
    /// Automatically clears the slab when `live_bytes == 0` or triggers [`Self::compact`] when
    /// `dead_bytes * 2 > slab_bytes` and `slab_bytes >= ARENA_COMPACTION_MIN_SLAB_BYTES`.
    pub fn free(&mut self, slot: ArenaSlotId) -> bool {
        let Some(entry) = self.slots.get_mut(slot.index as usize) else {
            return false;
        };
        if !entry.live || entry.generation != slot.generation || entry.len != slot.byte_len as usize
        {
            return false;
        }

        let freed_len = entry.len;
        entry.live = false;
        entry.offset = 0;
        entry.len = 0;
        entry.generation = entry.generation.wrapping_add(1);
        self.free_indices.push(slot.index);
        self.live_bytes = self.live_bytes.saturating_sub(freed_len);
        self.dead_bytes = self.dead_bytes.saturating_add(freed_len);
        self.live_slots = self.live_slots.saturating_sub(1);

        if self.live_bytes == 0 {
            self.data.clear();
            self.data.shrink_to_fit();
            self.dead_bytes = 0;
            if self.live_slots > 0 {
                for slot_entry in &mut self.slots {
                    if slot_entry.live {
                        slot_entry.offset = 0;
                    }
                }
            }
        } else if self.dead_bytes.saturating_mul(2) > self.data.len()
            && self.data.len() >= ARENA_COMPACTION_MIN_SLAB_BYTES
        {
            self.compact();
        }

        true
    }

    /// Packs all live slots tightly into a fresh contiguous slab, resetting dead bytes to zero.
    pub fn compact(&mut self) {
        let mut compacted = Vec::with_capacity(self.live_bytes);
        for entry in &mut self.slots {
            if entry.live {
                let new_offset = compacted.len();
                if let Some(slice) = entry
                    .offset
                    .checked_add(entry.len)
                    .and_then(|end| self.data.get(entry.offset..end))
                {
                    compacted.extend_from_slice(slice);
                    entry.offset = new_offset;
                }
            }
        }
        self.live_bytes = compacted.len();
        self.data = compacted;
        self.data.shrink_to_fit();
        self.dead_bytes = 0;
    }

    /// Removes all slots and releases backing slab allocations.
    pub fn clear(&mut self) {
        self.data.clear();
        self.data.shrink_to_fit();
        self.slots.clear();
        self.slots.shrink_to_fit();
        self.free_indices.clear();
        self.free_indices.shrink_to_fit();
        self.live_bytes = 0;
        self.dead_bytes = 0;
        self.live_slots = 0;
    }

    /// Returns total live compressed byte count currently held in the arena.
    #[must_use]
    pub const fn live_bytes(&self) -> usize {
        self.live_bytes
    }

    /// Returns total freed-but-not-yet-compacted byte count in the slab.
    #[must_use]
    pub const fn dead_bytes(&self) -> usize {
        self.dead_bytes
    }

    /// Returns the active byte length of the backing slab (`live_bytes + dead_bytes`).
    #[must_use]
    pub fn slab_bytes(&self) -> usize {
        self.data.len()
    }

    /// Returns the number of currently live slots in the arena.
    #[must_use]
    pub const fn live_slot_count(&self) -> usize {
        self.live_slots
    }

    /// Serializes `(StrokeId, StrokeRecord)` pairs using exact `IEEE-754` `f32::to_bits()`
    /// representation and stores the `Zstd`-compressed bytes in the arena.
    ///
    /// Guarantees `0.0 pt` floating-point drift and bit-exact `SHA-256` equivalence across
    /// arbitrary Undo/Redo cycles (critical for `TransformStrokes`).
    pub fn store_strokes_lossless(
        &mut self,
        strokes: &[(StrokeId, StrokeRecord)],
    ) -> Result<ArenaSlotId, DocError> {
        let stroke_count = u32::try_from(strokes.len())
            .ok()
            .filter(|&count| count <= MAX_STROKES_PER_BLOB)
            .ok_or_else(|| {
                invalid_input_error("lossless stroke batch exceeds MAX_STROKES_PER_BLOB")
            })?;

        let estimated = 9usize.saturating_add(
            strokes
                .len()
                .min(INITIAL_DECODE_ALLOC_CAP)
                .saturating_mul(128),
        );
        let mut raw = Vec::with_capacity(estimated);
        raw.extend_from_slice(&LOSSLESS_STROKES_MAGIC);
        raw.push(LOSSLESS_STROKES_VERSION);
        raw.extend_from_slice(&stroke_count.to_le_bytes());

        for (stroke_id, record) in strokes {
            encode_lossless_stroke_entry(stroke_id, record, &mut raw)?;
        }

        self.alloc_zstd(&raw)
    }

    /// Loads bit-exact `(StrokeId, StrokeRecord)` pairs previously stored with
    /// [`Self::store_strokes_lossless`].
    pub fn load_strokes_lossless(
        &self,
        slot: ArenaSlotId,
    ) -> Result<Vec<(StrokeId, StrokeRecord)>, DocError> {
        let raw = self.read_zstd(slot)?;
        let mut cursor = raw.as_slice();

        let magic = read_array::<4>(&mut cursor, "lossless stroke magic")?;
        if magic != LOSSLESS_STROKES_MAGIC {
            return Err(invalid_data_error("invalid lossless stroke snapshot magic"));
        }
        let [version] = read_array::<1>(&mut cursor, "lossless stroke version")?;
        if version != LOSSLESS_STROKES_VERSION {
            return Err(invalid_data_error(
                "unsupported lossless stroke snapshot version",
            ));
        }

        let stroke_count = u32::from_le_bytes(read_array::<4>(&mut cursor, "stroke count")?);
        if stroke_count > MAX_STROKES_PER_BLOB {
            return Err(invalid_data_error(
                "lossless stroke count exceeds MAX_STROKES_PER_BLOB",
            ));
        }

        let count_usize = stroke_count as usize;
        let mut out = Vec::with_capacity(count_usize.min(INITIAL_DECODE_ALLOC_CAP));
        for _ in 0..count_usize {
            out.push(decode_lossless_stroke_entry(&mut cursor)?);
        }

        if !cursor.is_empty() {
            return Err(invalid_data_error(
                "trailing unread bytes in lossless stroke snapshot",
            ));
        }

        Ok(out)
    }

    /// Encodes `strokes` with the compact `T-025` `INKB` + `Zstd` binary codec and stores the
    /// resulting compressed blob in the arena.
    pub fn store_strokes_codec(
        &mut self,
        strokes: &[StrokeRecord],
    ) -> Result<ArenaSlotId, DocError> {
        let compressed = encode_strokes_zstd(strokes, DEFAULT_ZSTD_LEVEL)?;
        self.alloc_raw(&compressed)
    }

    /// Decodes a `T-025` `INKB` + `Zstd` stroke batch previously stored with
    /// [`Self::store_strokes_codec`].
    pub fn load_strokes_codec(&self, slot: ArenaSlotId) -> Result<Vec<StrokeRecord>, DocError> {
        let compressed = self.get_raw(slot).ok_or_else(|| stale_slot_error(slot))?;
        Ok(decode_strokes_zstd(compressed)?)
    }

    /// Compresses and stores a `UTF-8` `JSON` string (e.g., attachment payload) in the arena.
    pub fn store_json_string(&mut self, json: &str) -> Result<ArenaSlotId, DocError> {
        self.alloc_zstd(json.as_bytes())
    }

    /// Decompresses and validates a `UTF-8` `JSON` string stored via [`Self::store_json_string`].
    pub fn load_json_string(&self, slot: ArenaSlotId) -> Result<String, DocError> {
        let bytes = self.read_zstd(slot)?;
        String::from_utf8(bytes).map_err(|err| {
            DocError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("arena JSON payload is not valid UTF-8: {err}"),
            ))
        })
    }
}

fn encode_lossless_stroke_entry(
    stroke_id: &str,
    record: &StrokeRecord,
    out: &mut Vec<u8>,
) -> Result<(), DocError> {
    let id_len = u32::try_from(stroke_id.len())
        .map_err(|_| invalid_input_error("stroke_id byte length exceeds u32::MAX"))?;
    let point_count = u32::try_from(record.points.len())
        .ok()
        .filter(|&count| count <= MAX_POINTS_PER_STROKE)
        .ok_or_else(|| invalid_input_error("stroke point_count exceeds MAX_POINTS_PER_STROKE"))?;

    out.extend_from_slice(&id_len.to_le_bytes());
    out.extend_from_slice(stroke_id.as_bytes());
    out.extend_from_slice(&record.id);
    out.push(record.brush as u8);
    out.extend_from_slice(&record.color_rgba8.to_le_bytes());
    out.extend_from_slice(&record.base_width_pt.to_bits().to_le_bytes());
    out.extend_from_slice(&record.created_at_ms.to_le_bytes());
    out.extend_from_slice(&record.author_replica.to_le_bytes());
    out.push(record.shape_flags);
    match &record.brush_blob {
        None => out.push(0),
        Some(blob) => {
            out.push(1);
            out.extend_from_slice(blob);
        }
    }

    out.extend_from_slice(&point_count.to_le_bytes());
    for pt in &record.points {
        out.extend_from_slice(&pt.x.to_bits().to_le_bytes());
        out.extend_from_slice(&pt.y.to_bits().to_le_bytes());
        out.extend_from_slice(&pt.width.to_bits().to_le_bytes());
        out.extend_from_slice(&pt.force.to_bits().to_le_bytes());
        out.extend_from_slice(&pt.tilt_packed.to_le_bytes());
        out.extend_from_slice(&pt.dt_micros.to_le_bytes());
    }

    match &record.point_opacities {
        None => out.push(0),
        Some(opacities) => {
            let op_len = u32::try_from(opacities.len())
                .ok()
                .filter(|&count| count <= MAX_POINTS_PER_STROKE)
                .ok_or_else(|| {
                    invalid_input_error("point_opacities length exceeds MAX_POINTS_PER_STROKE")
                })?;
            out.push(1);
            out.extend_from_slice(&op_len.to_le_bytes());
            out.extend_from_slice(opacities);
        }
    }

    Ok(())
}

fn decode_lossless_stroke_entry(cursor: &mut &[u8]) -> Result<(StrokeId, StrokeRecord), DocError> {
    let id_len = u32::from_le_bytes(read_array::<4>(cursor, "stroke_id length")?) as usize;
    let id_bytes = read_slice(cursor, id_len, "stroke_id bytes")?;
    let stroke_id = String::from_utf8(id_bytes.to_vec()).map_err(|err| {
        DocError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid UTF-8 stroke_id in arena snapshot: {err}"),
        ))
    })?;

    let id = read_array::<16>(cursor, "stroke uuid")?;
    let [brush_raw] = read_array::<1>(cursor, "brush kind")?;
    let brush = BrushKind::try_from(brush_raw)?;
    let color_rgba8 = u32::from_le_bytes(read_array::<4>(cursor, "color_rgba8")?);
    let base_width_pt = f32::from_bits(u32::from_le_bytes(read_array::<4>(
        cursor,
        "base_width_pt",
    )?));
    let created_at_ms = i64::from_le_bytes(read_array::<8>(cursor, "created_at_ms")?);
    let author_replica = u64::from_le_bytes(read_array::<8>(cursor, "author_replica")?);
    let [shape_flags] = read_array::<1>(cursor, "shape_flags")?;
    let [has_brush_blob] = read_array::<1>(cursor, "brush_blob tag")?;
    let brush_blob = match has_brush_blob {
        0 => None,
        1 => Some(read_array::<BRUSH_BLOB_V1_LEN>(cursor, "brush_blob bytes")?),
        _ => {
            return Err(invalid_data_error(
                "invalid brush_blob discriminant in lossless stroke snapshot",
            ));
        }
    };

    let point_count = u32::from_le_bytes(read_array::<4>(cursor, "point_count")?);
    if point_count > MAX_POINTS_PER_STROKE {
        return Err(invalid_data_error(
            "lossless stroke point_count exceeds MAX_POINTS_PER_STROKE",
        ));
    }
    let point_count_usize = point_count as usize;
    let required_point_bytes = point_count_usize
        .checked_mul(24)
        .ok_or_else(|| invalid_data_error("point byte length overflow"))?;
    if cursor.len() < required_point_bytes {
        return Err(invalid_data_error(
            "unexpected EOF while decoding lossless stroke points",
        ));
    }

    let mut points = Vec::with_capacity(point_count_usize.min(INITIAL_DECODE_ALLOC_CAP));
    for _ in 0..point_count_usize {
        let x = f32::from_bits(u32::from_le_bytes(read_array::<4>(cursor, "point.x")?));
        let y = f32::from_bits(u32::from_le_bytes(read_array::<4>(cursor, "point.y")?));
        let width = f32::from_bits(u32::from_le_bytes(read_array::<4>(cursor, "point.width")?));
        let force = f32::from_bits(u32::from_le_bytes(read_array::<4>(cursor, "point.force")?));
        let tilt_packed = u32::from_le_bytes(read_array::<4>(cursor, "point.tilt_packed")?);
        let dt_micros = u32::from_le_bytes(read_array::<4>(cursor, "point.dt_micros")?);
        points.push(StrokePoint {
            x,
            y,
            width,
            force,
            tilt_packed,
            dt_micros,
        });
    }

    let [has_opacities] = read_array::<1>(cursor, "point_opacities tag")?;
    let point_opacities = match has_opacities {
        0 => None,
        1 => {
            let op_len = u32::from_le_bytes(read_array::<4>(cursor, "point_opacities length")?);
            if op_len > MAX_POINTS_PER_STROKE {
                return Err(invalid_data_error(
                    "lossless point_opacities length exceeds MAX_POINTS_PER_STROKE",
                ));
            }
            let op_slice = read_slice(cursor, op_len as usize, "point_opacities bytes")?;
            Some(op_slice.to_vec())
        }
        _ => {
            return Err(invalid_data_error(
                "invalid point_opacities discriminant in lossless stroke snapshot",
            ));
        }
    };

    Ok((
        stroke_id,
        StrokeRecord {
            id,
            brush,
            color_rgba8,
            base_width_pt,
            created_at_ms,
            author_replica,
            shape_flags,
            brush_blob,
            points,
            point_opacities,
        },
    ))
}

fn read_array<const N: usize>(
    cursor: &mut &[u8],
    context: &'static str,
) -> Result<[u8; N], DocError> {
    let Some((head, tail)) = cursor.split_first_chunk::<N>() else {
        return Err(DocError::Io(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            format!("unexpected EOF while reading {context} from arena payload"),
        )));
    };
    *cursor = tail;
    Ok(*head)
}

fn read_slice<'a>(
    cursor: &mut &'a [u8],
    len: usize,
    context: &'static str,
) -> Result<&'a [u8], DocError> {
    if cursor.len() < len {
        return Err(DocError::Io(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            format!("unexpected EOF while reading {context} from arena payload"),
        )));
    }
    let (head, tail) = cursor.split_at(len);
    *cursor = tail;
    Ok(head)
}

fn stale_slot_error(slot: ArenaSlotId) -> DocError {
    DocError::Io(io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "stale or invalid arena slot (index={}, generation={}, byte_len={})",
            slot.index, slot.generation, slot.byte_len
        ),
    ))
}

fn invalid_input_error(msg: &'static str) -> DocError {
    DocError::Io(io::Error::new(io::ErrorKind::InvalidInput, msg))
}

fn invalid_data_error(msg: &'static str) -> DocError {
    DocError::Io(io::Error::new(io::ErrorKind::InvalidData, msg))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_stroke(seed: u8, with_opacities: bool) -> (StrokeId, StrokeRecord) {
        let points = vec![
            StrokePoint {
                x: 12.345_678 + f32::from(seed),
                y: -98.765_43 + f32::from(seed) * 0.125,
                width: 2.345_678_9,
                force: 0.777_777_8,
                tilt_packed: 0x1234_5678,
                dt_micros: 4167,
            },
            StrokePoint {
                x: 13.000_001 + f32::from(seed),
                y: -97.111_11 + f32::from(seed),
                width: 1.987_654_3,
                force: 0.333_333_34,
                tilt_packed: 0x0ABC_DEF0,
                dt_micros: 8333,
            },
        ];
        let point_opacities = with_opacities.then(|| vec![210, 145]);
        let brush = if with_opacities {
            BrushKind::Pencil
        } else {
            BrushKind::Fountain
        };
        let color_rgba8 = 0xFF11_2233;
        let base_width_pt = 3.123_456_7;
        let cfg = ink_contracts::BrushConfigC {
            brush_kind: brush as u8,
            width_source: 1,
            nib_rule: 0,
            rotation_mode: 0,
            base_width: base_width_pt,
            min_width_mul: 0.4,
            max_width_mul: 1.6,
            nib_angle_rad: 0.25,
            nib_thin: 0.3,
            streamline: 0.5,
            opacity: 0.9,
            rgba_packed: color_rgba8,
            stamp_spacing: 0.1,
            flags: u32::from(seed),
            reserved: 0,
        };
        let record = StrokeRecord {
            id: [seed; 16],
            brush,
            color_rgba8,
            base_width_pt,
            created_at_ms: 1_765_000_000_000 + i64::from(seed),
            author_replica: 42 + u64::from(seed),
            shape_flags: 0b0000_0101,
            brush_blob: Some(ink_contracts::encode_brush_blob(&cfg)),
            points,
            point_opacities,
        };
        (format!("stroke-{seed:02}"), record)
    }

    #[test]
    fn alloc_raw_and_generational_reuse_invalidates_stale_handles() {
        let mut arena = PayloadArena::new();
        let slot_a = arena.alloc_raw(b"alpha").expect("alloc alpha");
        let slot_b = arena.alloc_raw(b"beta-payload").expect("alloc beta");

        assert_eq!(arena.live_slot_count(), 2);
        assert_eq!(arena.live_bytes(), 5 + 12);
        assert_eq!(arena.dead_bytes(), 0);
        assert_eq!(arena.get_raw(slot_a), Some(b"alpha".as_slice()));
        assert_eq!(arena.get_raw(slot_b), Some(b"beta-payload".as_slice()));

        assert!(arena.free(slot_a));
        // Double free must safely return false.
        assert!(!arena.free(slot_a));
        assert_eq!(arena.get_raw(slot_a), None);
        assert_eq!(arena.live_slot_count(), 1);
        assert_eq!(arena.live_bytes(), 12);
        assert_eq!(arena.dead_bytes(), 5);

        // Next allocation reuses slot_a's index with incremented generation.
        let slot_c = arena.alloc_raw(b"gamma").expect("alloc gamma");
        assert_eq!(slot_c.index, slot_a.index);
        assert_eq!(slot_c.generation, slot_a.generation + 1);
        assert_eq!(arena.get_raw(slot_a), None);
        assert_eq!(arena.get_raw(slot_c), Some(b"gamma".as_slice()));

        // Tampering with byte_len must fail validation.
        let mut wrong_len = slot_c;
        wrong_len.byte_len += 1;
        assert_eq!(arena.get_raw(wrong_len), None);
        assert!(!arena.free(wrong_len));
    }

    #[test]
    fn zstd_roundtrip_and_corrupt_or_stale_slot_errors_without_panic() {
        let mut arena = PayloadArena::new();
        let payload = vec![b'X'; 8192];
        let slot = arena.alloc_zstd(&payload).expect("alloc zstd");
        assert!(slot.byte_len < payload.len() as u32);
        assert_eq!(arena.read_zstd(slot).expect("read zstd"), payload);

        // Corrupt raw bytes stored directly as non-zstd data.
        let bad_slot = arena.alloc_raw(b"not-valid-zstd-frame").expect("alloc bad");
        assert!(matches!(arena.read_zstd(bad_slot), Err(DocError::Io(_))));

        // Free and ensure stale slot returns error without panicking.
        assert!(arena.free(slot));
        assert!(matches!(arena.read_zstd(slot), Err(DocError::Io(_))));
    }

    #[test]
    fn auto_compaction_reclaims_dead_bytes_above_fifty_percent_threshold() {
        let mut arena = PayloadArena::new();
        let big = vec![0xAB; 3000];
        let keep = vec![0xCD; 2000];

        let s1 = arena.alloc_raw(&big).expect("alloc s1");
        let s2 = arena.alloc_raw(&keep).expect("alloc s2");
        assert_eq!(arena.slab_bytes(), 5000);
        assert!(arena.slab_bytes() >= ARENA_COMPACTION_MIN_SLAB_BYTES);

        // Freeing s1 creates 3000 dead bytes out of 5000 (> 50%) -> triggers auto compaction!
        assert!(arena.free(s1));
        assert_eq!(arena.dead_bytes(), 0);
        assert_eq!(arena.live_bytes(), 2000);
        assert_eq!(arena.slab_bytes(), 2000);
        assert_eq!(arena.live_slot_count(), 1);
        assert_eq!(arena.get_raw(s2), Some(keep.as_slice()));

        // Freeing last live slot empties slab completely.
        assert!(arena.free(s2));
        assert_eq!(arena.live_bytes(), 0);
        assert_eq!(arena.dead_bytes(), 0);
        assert_eq!(arena.slab_bytes(), 0);
        assert_eq!(arena.live_slot_count(), 0);
    }

    #[test]
    fn lossless_stroke_roundtrip_is_bit_exact_for_all_fields() {
        let mut arena = PayloadArena::new();
        let input = vec![sample_stroke(1, false), sample_stroke(2, true)];
        let slot = arena
            .store_strokes_lossless(&input)
            .expect("store lossless strokes");
        let decoded = arena
            .load_strokes_lossless(slot)
            .expect("load lossless strokes");

        assert_eq!(decoded.len(), input.len());
        for ((id_a, rec_a), (id_b, rec_b)) in input.iter().zip(decoded.iter()) {
            assert_eq!(id_a, id_b);
            assert_eq!(rec_a.id, rec_b.id);
            assert_eq!(rec_a.brush, rec_b.brush);
            assert_eq!(rec_a.color_rgba8, rec_b.color_rgba8);
            assert_eq!(rec_a.base_width_pt.to_bits(), rec_b.base_width_pt.to_bits());
            assert_eq!(rec_a.created_at_ms, rec_b.created_at_ms);
            assert_eq!(rec_a.author_replica, rec_b.author_replica);
            assert_eq!(rec_a.shape_flags, rec_b.shape_flags);
            assert_eq!(rec_a.brush_blob, rec_b.brush_blob);
            assert_eq!(rec_a.point_opacities, rec_b.point_opacities);
            assert_eq!(rec_a.points.len(), rec_b.points.len());
            for (pa, pb) in rec_a.points.iter().zip(rec_b.points.iter()) {
                assert_eq!(pa.x.to_bits(), pb.x.to_bits());
                assert_eq!(pa.y.to_bits(), pb.y.to_bits());
                assert_eq!(pa.width.to_bits(), pb.width.to_bits());
                assert_eq!(pa.force.to_bits(), pb.force.to_bits());
                assert_eq!(pa.tilt_packed, pb.tilt_packed);
                assert_eq!(pa.dt_micros, pb.dt_micros);
            }
        }
    }

    #[test]
    fn codec_and_json_helpers_roundtrip_cleanly() {
        let mut arena = PayloadArena::new();
        let (_, record) = sample_stroke(7, true);
        let codec_slot = arena
            .store_strokes_codec(std::slice::from_ref(&record))
            .expect("store codec");
        let decoded = arena.load_strokes_codec(codec_slot).expect("load codec");
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].id, record.id);
        assert_eq!(decoded[0].brush, record.brush);
        assert_eq!(decoded[0].points.len(), record.points.len());

        let json = r#"{"kind":"latex","expr":"\\int_0^1 x^2 dx","x":120.5}"#;
        let json_slot = arena.store_json_string(json).expect("store json");
        assert_eq!(arena.load_json_string(json_slot).expect("load json"), json);

        // Non-UTF-8 bytes stored via alloc_zstd fail gracefully on load_json_string.
        let bad_utf8 = arena
            .alloc_zstd(&[0xFF, 0xFE, 0xFD])
            .expect("alloc bad utf8");
        assert!(matches!(
            arena.load_json_string(bad_utf8),
            Err(DocError::Io(_))
        ));

        arena.clear();
        assert_eq!(arena.live_slot_count(), 0);
        assert_eq!(arena.live_bytes(), 0);
        assert_eq!(arena.dead_bytes(), 0);
        assert_eq!(arena.slab_bytes(), 0);
    }
}
