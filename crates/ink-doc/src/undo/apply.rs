//! Deterministic in-memory document state model and atomic forward/inverse execution
//! for all 13 `T-026` [`UndoCommand`] variants (`Spec 05` §3–§4).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io;

use ink_contracts::{Affine2D, StrokePoint, BRUSH_BLOB_V1_LEN};
use sha2::{Digest, Sha256};

use crate::codec::{BrushKind, StrokeRecord};
use crate::error::DocError;
use crate::manifest::{PageId, Sha256Hex, StrokeId};
use crate::page::{LayerRecord, PageRecord, PdfPagePointer};

use super::arena::{ArenaSlotId, PayloadArena};
use super::command::{RecolorChange, UndoCommand};

/// Fixed 4-byte magic for lossless `InMemoryPage` arena snapshots.
const PAGE_SNAPSHOT_MAGIC: [u8; 4] = *b"INPG";
/// Snapshot format version (`0x02` includes optional `brush_blob`).
const PAGE_SNAPSHOT_VERSION: u8 = 0x02;
/// Hard cap on pre-allocation when decoding vectors from arena snapshots.
const MAX_PREALLOC_ELEMS: usize = 4_096;

/// Single stroke stored inside an [`InMemoryLayer`].
#[derive(Debug, Clone, PartialEq)]
pub struct InMemoryStroke {
    pub stroke_id: StrokeId,
    pub record: StrokeRecord,
}

impl InMemoryStroke {
    /// Computes the axis-aligned bounding box `[min_x, min_y, max_x, max_y]` in PDF points
    /// (expanded by per-point half-width) for partial Metal tile invalidation.
    ///
    /// Returns `None` if the stroke has no finite points.
    #[must_use]
    pub fn bounding_box_pt(&self) -> Option<[f32; 4]> {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut any = false;

        for pt in &self.record.points {
            if !pt.x.is_finite() || !pt.y.is_finite() {
                continue;
            }
            let half_w = if pt.width.is_finite() && pt.width > 0.0 {
                pt.width * 0.5
            } else {
                0.0
            };
            min_x = min_x.min(pt.x - half_w);
            min_y = min_y.min(pt.y - half_w);
            max_x = max_x.max(pt.x + half_w);
            max_y = max_y.max(pt.y + half_w);
            any = true;
        }

        if any {
            Some([min_x, min_y, max_x, max_y])
        } else {
            None
        }
    }
}

/// Single drawing layer inside an [`InMemoryPage`].
#[derive(Debug, Clone, PartialEq)]
pub struct InMemoryLayer {
    pub meta: LayerRecord,
    pub strokes: Vec<InMemoryStroke>,
}

impl InMemoryLayer {
    /// Creates an empty layer with `meta.stroke_count` synchronized to `0`.
    #[must_use]
    pub fn new(mut meta: LayerRecord) -> Self {
        meta.stroke_count = 0;
        Self {
            meta,
            strokes: Vec::new(),
        }
    }

    /// Computes the union bounding box of all strokes on this layer.
    #[must_use]
    pub fn bounding_box_pt(&self) -> Option<[f32; 4]> {
        self.strokes
            .iter()
            .fold(None, |acc, s| union_dirty_rect(acc, s.bounding_box_pt()))
    }
}

/// Single editable page inside an [`InMemoryDocument`].
#[derive(Debug, Clone, PartialEq)]
pub struct InMemoryPage {
    pub page_id: PageId,
    pub order_key: String,
    pub meta: PageRecord,
    pub layers: Vec<InMemoryLayer>,
    pub attachments: BTreeMap<String, String>,
}

impl InMemoryPage {
    /// Synchronizes every `LayerRecord::stroke_count`, `PageRecord::layers`, and
    /// `PageRecord::stroke_count_before_saving` with the live in-memory strokes.
    pub fn sync_metadata(&mut self) {
        let mut total: u32 = 0;
        for layer in &mut self.layers {
            layer.meta.stroke_count = u32::try_from(layer.strokes.len()).unwrap_or(u32::MAX);
            total = total.saturating_add(layer.meta.stroke_count);
        }
        self.meta.layers = self.layers.iter().map(|l| l.meta.clone()).collect();
        self.meta.stroke_count_before_saving = total;
    }

    /// Computes the union bounding box of all strokes across all layers on this page.
    #[must_use]
    pub fn bounding_box_pt(&self) -> Option<[f32; 4]> {
        self.layers
            .iter()
            .fold(None, |acc, l| union_dirty_rect(acc, l.bounding_box_pt()))
    }

    /// Finds an immutable reference to a layer by `layer_id`.
    #[must_use]
    pub fn layer(&self, layer_id: &str) -> Option<&InMemoryLayer> {
        self.layers.iter().find(|l| l.meta.id == layer_id)
    }

    /// Finds a mutable reference to a layer by `layer_id`.
    #[must_use]
    pub fn layer_mut(&mut self, layer_id: &str) -> Option<&mut InMemoryLayer> {
        self.layers.iter_mut().find(|l| l.meta.id == layer_id)
    }
}

/// Deterministic, bit-exact hashable in-memory document state used by [`super::UndoEngine`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct InMemoryDocument {
    pub default_template: serde_json::Value,
    pub pages: Vec<InMemoryPage>,
}

impl InMemoryDocument {
    /// Keeps `pages` deterministically ordered by `(order_key, page_id)`.
    pub fn sort_pages(&mut self) {
        self.pages.sort_by(|a, b| {
            a.order_key
                .cmp(&b.order_key)
                .then_with(|| a.page_id.cmp(&b.page_id))
        });
    }

    /// Looks up a page by `page_id`.
    #[must_use]
    pub fn page(&self, page_id: &str) -> Option<&InMemoryPage> {
        self.pages.iter().find(|p| p.page_id == page_id)
    }

    /// Looks up a mutable page by `page_id`.
    #[must_use]
    pub fn page_mut(&mut self, page_id: &str) -> Option<&mut InMemoryPage> {
        self.pages.iter_mut().find(|p| p.page_id == page_id)
    }

    /// Computes a 100% deterministic, bit-exact `SHA-256` digest across every field of
    /// every page, layer, stroke, `StrokePoint` (using IEEE-754 `f32::to_bits()`), and attachment.
    #[must_use]
    pub fn state_sha256(&self) -> Sha256Hex {
        let mut hasher = Sha256::new();
        hash_json_value(&mut hasher, &self.default_template);
        hash_u64(&mut hasher, self.pages.len() as u64);

        for page in &self.pages {
            hash_str(&mut hasher, &page.page_id);
            hash_str(&mut hasher, &page.order_key);
            hash_page_record(&mut hasher, &page.meta);

            hash_u64(&mut hasher, page.layers.len() as u64);
            for layer in &page.layers {
                hash_layer_record(&mut hasher, &layer.meta);
                hash_u64(&mut hasher, layer.strokes.len() as u64);
                for stroke in &layer.strokes {
                    hash_str(&mut hasher, &stroke.stroke_id);
                    hash_stroke_record(&mut hasher, &stroke.record);
                }
            }

            hash_u64(&mut hasher, page.attachments.len() as u64);
            for (k, v) in &page.attachments {
                hash_str(&mut hasher, k);
                hash_str(&mut hasher, v);
            }
        }

        let digest = hasher.finalize();
        let mut hex = String::with_capacity(64);
        for byte in digest {
            let _ = write!(&mut hex, "{byte:02x}");
        }
        hex
    }
}

/// Applies a 2×3 affine transform matrix `(a*x + b*y + tx, c*x + d*y + ty)` to every point
/// in `record`.
pub fn apply_affine_to_stroke(record: &mut StrokeRecord, matrix: Affine2D) {
    for pt in &mut record.points {
        let nx = matrix.a * pt.x + matrix.b * pt.y + matrix.tx;
        let ny = matrix.c * pt.x + matrix.d * pt.y + matrix.ty;
        pt.x = nx;
        pt.y = ny;
    }
}

/// Computes the union of two optional `[min_x, min_y, max_x, max_y]` dirty rectangles.
#[must_use]
pub fn union_dirty_rect(a: Option<[f32; 4]>, b: Option<[f32; 4]>) -> Option<[f32; 4]> {
    match (a, b) {
        (None, None) => None,
        (Some(r), None) | (None, Some(r)) => Some(r),
        (Some(ra), Some(rb)) => Some([
            ra[0].min(rb[0]),
            ra[1].min(rb[1]),
            ra[2].max(rb[2]),
            ra[3].max(rb[3]),
        ]),
    }
}

/// Serializes an [`InMemoryPage`] losslessly (preserving exact IEEE-754 `f32` bit patterns)
/// and stores it `Zstd`-compressed inside `arena`.
pub fn store_page_snapshot(
    arena: &mut PayloadArena,
    page: &InMemoryPage,
) -> Result<ArenaSlotId, DocError> {
    let mut raw = Vec::new();
    raw.extend_from_slice(&PAGE_SNAPSHOT_MAGIC);
    raw.push(PAGE_SNAPSHOT_VERSION);

    write_string(&mut raw, &page.page_id)?;
    write_string(&mut raw, &page.order_key)?;
    write_page_record(&mut raw, &page.meta)?;

    write_len(&mut raw, page.layers.len())?;
    for layer in &page.layers {
        write_layer_record(&mut raw, &layer.meta)?;
        write_len(&mut raw, layer.strokes.len())?;
        for stroke in &layer.strokes {
            write_string(&mut raw, &stroke.stroke_id)?;
            write_stroke_record(&mut raw, &stroke.record)?;
        }
    }

    write_len(&mut raw, page.attachments.len())?;
    for (k, v) in &page.attachments {
        write_string(&mut raw, k)?;
        write_string(&mut raw, v)?;
    }

    arena.alloc_zstd(&raw)
}

/// Loads and reconstructs a bit-exact [`InMemoryPage`] from `slot` in `arena`.
pub fn load_page_snapshot(
    arena: &PayloadArena,
    slot: ArenaSlotId,
) -> Result<InMemoryPage, DocError> {
    let raw = arena.read_zstd(slot)?;
    let mut cursor = raw.as_slice();

    let magic = read_array::<4>(&mut cursor)?;
    if magic != PAGE_SNAPSHOT_MAGIC {
        return Err(invalid_data("invalid page snapshot magic"));
    }
    let version = read_u8(&mut cursor)?;
    if version != PAGE_SNAPSHOT_VERSION {
        return Err(invalid_data(format!(
            "unsupported page snapshot version {version}"
        )));
    }

    let page_id = read_string(&mut cursor)?;
    let order_key = read_string(&mut cursor)?;
    let meta = read_page_record(&mut cursor)?;

    let layer_count = read_len(&mut cursor)?;
    let mut layers = Vec::with_capacity(layer_count.min(MAX_PREALLOC_ELEMS));
    for _ in 0..layer_count {
        let layer_meta = read_layer_record(&mut cursor)?;
        let stroke_count = read_len(&mut cursor)?;
        let mut strokes = Vec::with_capacity(stroke_count.min(MAX_PREALLOC_ELEMS));
        for _ in 0..stroke_count {
            let stroke_id = read_string(&mut cursor)?;
            let record = read_stroke_record(&mut cursor)?;
            strokes.push(InMemoryStroke { stroke_id, record });
        }
        layers.push(InMemoryLayer {
            meta: layer_meta,
            strokes,
        });
    }

    let attachment_count = read_len(&mut cursor)?;
    let mut attachments = BTreeMap::new();
    for _ in 0..attachment_count {
        let key = read_string(&mut cursor)?;
        let value = read_string(&mut cursor)?;
        attachments.insert(key, value);
    }

    if !cursor.is_empty() {
        return Err(invalid_data("trailing bytes in page snapshot"));
    }

    Ok(InMemoryPage {
        page_id,
        order_key,
        meta,
        layers,
        attachments,
    })
}

/// Atomically applies a single [`UndoCommand`] in the **forward** (Redo) direction.
///
/// Guarantees zero partial mutation of `doc`, `cmd`, or `arena` if an error occurs.
pub fn apply_command_forward(
    doc: &mut InMemoryDocument,
    arena: &mut PayloadArena,
    cmd: &mut UndoCommand,
) -> Result<Option<[f32; 4]>, DocError> {
    let mut working_doc = doc.clone();
    let mut working_cmd = cmd.clone();
    let mut to_free = Vec::new();
    let mut allocated = Vec::new();

    match apply_forward_inner(
        &mut working_doc,
        arena,
        &mut working_cmd,
        &mut to_free,
        &mut allocated,
    ) {
        Ok(dirty) => {
            for slot in to_free {
                arena.free(slot);
            }
            *doc = working_doc;
            *cmd = working_cmd;
            Ok(dirty)
        }
        Err(err) => {
            for slot in allocated {
                arena.free(slot);
            }
            Err(err)
        }
    }
}

/// Atomically applies a single [`UndoCommand`] in the **inverse** (Undo) direction.
///
/// Guarantees zero partial mutation of `doc`, `cmd`, or `arena` if an error occurs.
pub fn apply_command_inverse(
    doc: &mut InMemoryDocument,
    arena: &mut PayloadArena,
    cmd: &mut UndoCommand,
) -> Result<Option<[f32; 4]>, DocError> {
    let mut working_doc = doc.clone();
    let mut working_cmd = cmd.clone();
    let mut to_free = Vec::new();
    let mut allocated = Vec::new();

    match apply_inverse_inner(
        &mut working_doc,
        arena,
        &mut working_cmd,
        &mut to_free,
        &mut allocated,
    ) {
        Ok(dirty) => {
            for slot in to_free {
                arena.free(slot);
            }
            *doc = working_doc;
            *cmd = working_cmd;
            Ok(dirty)
        }
        Err(err) => {
            for slot in allocated {
                arena.free(slot);
            }
            Err(err)
        }
    }
}

/// Atomically executes a slice of commands in **forward** order (`0..len`).
///
/// If any command fails, `doc`, `commands`, and all pre-existing `arena` slots remain
/// completely untouched and any tentatively allocated slots are reclaimed.
pub(crate) fn apply_commands_forward_atomic(
    doc: &mut InMemoryDocument,
    arena: &mut PayloadArena,
    commands: &mut [UndoCommand],
) -> Result<Option<[f32; 4]>, DocError> {
    let mut working_doc = doc.clone();
    let mut working_cmds = commands.to_vec();
    let mut to_free = Vec::new();
    let mut allocated = Vec::new();
    let mut dirty_rect = None;

    for cmd in &mut working_cmds {
        match apply_forward_inner(&mut working_doc, arena, cmd, &mut to_free, &mut allocated) {
            Ok(rect) => {
                dirty_rect = union_dirty_rect(dirty_rect, rect);
            }
            Err(err) => {
                for slot in allocated {
                    arena.free(slot);
                }
                return Err(err);
            }
        }
    }

    for slot in to_free {
        arena.free(slot);
    }
    *doc = working_doc;
    commands.clone_from_slice(&working_cmds);
    Ok(dirty_rect)
}

/// Atomically executes a slice of commands in **reverse** order (`(0..len).rev()`).
///
/// If any command fails, `doc`, `commands`, and all pre-existing `arena` slots remain
/// completely untouched and any tentatively allocated slots are reclaimed.
pub(crate) fn apply_commands_inverse_atomic(
    doc: &mut InMemoryDocument,
    arena: &mut PayloadArena,
    commands: &mut [UndoCommand],
) -> Result<Option<[f32; 4]>, DocError> {
    let mut working_doc = doc.clone();
    let mut working_cmds = commands.to_vec();
    let mut to_free = Vec::new();
    let mut allocated = Vec::new();
    let mut dirty_rect = None;

    for cmd in working_cmds.iter_mut().rev() {
        match apply_inverse_inner(&mut working_doc, arena, cmd, &mut to_free, &mut allocated) {
            Ok(rect) => {
                dirty_rect = union_dirty_rect(dirty_rect, rect);
            }
            Err(err) => {
                for slot in allocated {
                    arena.free(slot);
                }
                return Err(err);
            }
        }
    }

    for slot in to_free {
        arena.free(slot);
    }
    *doc = working_doc;
    commands.clone_from_slice(&working_cmds);
    Ok(dirty_rect)
}

// ---------------------------------------------------------------------------
// Internal per-command forward & inverse handlers (deferred arena frees)
// ---------------------------------------------------------------------------

fn apply_forward_inner(
    doc: &mut InMemoryDocument,
    arena: &mut PayloadArena,
    cmd: &mut UndoCommand,
    to_free: &mut Vec<ArenaSlotId>,
    _allocated: &mut Vec<ArenaSlotId>,
) -> Result<Option<[f32; 4]>, DocError> {
    match cmd {
        UndoCommand::AddStroke {
            page_id,
            layer_id,
            stroke_id,
            z_index,
            payload,
            ..
        } => forward_add_stroke(
            doc, arena, page_id, layer_id, stroke_id, *z_index, payload, to_free,
        ),
        UndoCommand::EraseStrokes {
            page_id,
            layer_id,
            erased,
            ..
        } => forward_erase_strokes(doc, page_id, layer_id, erased),
        UndoCommand::SplitStrokeByEraser {
            page_id,
            layer_id,
            original_id,
            original_z_index,
            replacement_ids,
            replacement_payloads,
            ..
        } => forward_split_stroke(
            doc,
            arena,
            page_id,
            layer_id,
            original_id,
            *original_z_index,
            replacement_ids,
            replacement_payloads,
            to_free,
        ),
        UndoCommand::TransformStrokes {
            page_id,
            layer_id,
            stroke_ids,
            after_snapshot,
            ..
        } => apply_transform_snapshot(doc, arena, page_id, layer_id, stroke_ids, *after_snapshot),
        UndoCommand::RecolorStrokes {
            page_id,
            layer_id,
            changes,
            ..
        } => apply_recolor(doc, page_id, layer_id, changes, true),
        other => apply_forward_structure(doc, arena, other, to_free),
    }
}

fn apply_forward_structure(
    doc: &mut InMemoryDocument,
    arena: &PayloadArena,
    cmd: &mut UndoCommand,
    to_free: &mut Vec<ArenaSlotId>,
) -> Result<Option<[f32; 4]>, DocError> {
    match cmd {
        UndoCommand::AddLayer {
            page_id,
            layer_meta,
            insert_index,
            ..
        } => forward_add_layer(doc, page_id, layer_meta, *insert_index),
        UndoCommand::DeleteLayer {
            page_id,
            layer_meta,
            ..
        } => forward_delete_layer(doc, page_id, &layer_meta.id),
        UndoCommand::ReorderLayer {
            page_id,
            layer_id,
            from_index,
            to_index,
            ..
        } => apply_reorder_layer(doc, page_id, layer_id, *from_index, *to_index),
        UndoCommand::MergeLayers {
            page_id,
            source_layer,
            target_layer_id,
            moved_stroke_ids,
            target_insert_offset,
            ..
        } => forward_merge_layers(
            doc,
            page_id,
            &source_layer.id,
            target_layer_id,
            moved_stroke_ids,
            *target_insert_offset,
        ),
        UndoCommand::AddPage {
            page_id,
            order_key,
            page_snapshot,
            ..
        } => forward_add_page(doc, arena, page_id, order_key, page_snapshot, to_free),
        UndoCommand::DeletePage { page_id, .. } => forward_delete_page(doc, page_id),
        UndoCommand::SetPageTemplate {
            page_id,
            after,
            default_change,
            ..
        } => {
            page_mut_or_err(doc, page_id)?
                .meta
                .template_override
                .clone_from(after);
            if let Some((_, value)) = default_change {
                doc.default_template.clone_from(value);
            }
            Ok(None)
        }
        UndoCommand::ReorderPage {
            page_id,
            new_order_key,
            ..
        } => apply_reorder_page(doc, page_id, new_order_key),
        UndoCommand::ModifyAttachment {
            page_id,
            attachment_id,
            after_json,
            ..
        } => apply_modify_attachment(doc, arena, page_id, attachment_id, *after_json),
        UndoCommand::AddStroke { .. }
        | UndoCommand::EraseStrokes { .. }
        | UndoCommand::SplitStrokeByEraser { .. }
        | UndoCommand::TransformStrokes { .. }
        | UndoCommand::RecolorStrokes { .. } => {
            Err(invalid_data("stroke command routed to structure handler"))
        }
    }
}

fn apply_inverse_inner(
    doc: &mut InMemoryDocument,
    arena: &mut PayloadArena,
    cmd: &mut UndoCommand,
    to_free: &mut Vec<ArenaSlotId>,
    allocated: &mut Vec<ArenaSlotId>,
) -> Result<Option<[f32; 4]>, DocError> {
    match cmd {
        UndoCommand::AddStroke {
            page_id,
            layer_id,
            stroke_id,
            z_index,
            payload,
            ..
        } => inverse_add_stroke(
            doc, arena, page_id, layer_id, stroke_id, z_index, payload, to_free, allocated,
        ),
        UndoCommand::EraseStrokes {
            page_id,
            layer_id,
            erased,
            ..
        } => inverse_erase_strokes(doc, arena, page_id, layer_id, erased),
        UndoCommand::SplitStrokeByEraser {
            page_id,
            layer_id,
            original_id,
            original_z_index,
            original_payload,
            replacement_ids,
            replacement_payloads,
            ..
        } => inverse_split_stroke(
            doc,
            arena,
            page_id,
            layer_id,
            original_id,
            *original_z_index,
            *original_payload,
            replacement_ids,
            replacement_payloads,
            to_free,
            allocated,
        ),
        UndoCommand::TransformStrokes {
            page_id,
            layer_id,
            stroke_ids,
            before_snapshot,
            ..
        } => apply_transform_snapshot(doc, arena, page_id, layer_id, stroke_ids, *before_snapshot),
        UndoCommand::RecolorStrokes {
            page_id,
            layer_id,
            changes,
            ..
        } => apply_recolor(doc, page_id, layer_id, changes, false),
        other => apply_inverse_structure(doc, arena, other, to_free, allocated),
    }
}

fn apply_inverse_structure(
    doc: &mut InMemoryDocument,
    arena: &mut PayloadArena,
    cmd: &mut UndoCommand,
    to_free: &mut Vec<ArenaSlotId>,
    allocated: &mut Vec<ArenaSlotId>,
) -> Result<Option<[f32; 4]>, DocError> {
    match cmd {
        UndoCommand::AddLayer {
            page_id,
            layer_meta,
            ..
        } => inverse_add_layer(doc, page_id, &layer_meta.id),
        UndoCommand::DeleteLayer {
            page_id,
            layer_meta,
            original_index,
            strokes_payload,
            ..
        } => inverse_delete_layer(
            doc,
            arena,
            page_id,
            layer_meta,
            *original_index,
            *strokes_payload,
        ),
        UndoCommand::ReorderLayer {
            page_id,
            layer_id,
            from_index,
            to_index,
            ..
        } => apply_reorder_layer(doc, page_id, layer_id, *to_index, *from_index),
        UndoCommand::MergeLayers {
            page_id,
            source_layer,
            source_original_index,
            target_layer_id,
            moved_stroke_ids,
            target_insert_offset,
            ..
        } => inverse_merge_layers(
            doc,
            page_id,
            source_layer,
            *source_original_index,
            target_layer_id,
            moved_stroke_ids,
            *target_insert_offset,
        ),
        UndoCommand::AddPage {
            page_id,
            page_snapshot,
            ..
        } => inverse_add_page(doc, arena, page_id, page_snapshot, to_free, allocated),
        UndoCommand::DeletePage {
            page_id,
            order_key,
            page_snapshot,
            ..
        } => inverse_delete_page(doc, arena, page_id, order_key, *page_snapshot),
        UndoCommand::SetPageTemplate {
            page_id,
            before,
            default_change,
            ..
        } => {
            page_mut_or_err(doc, page_id)?
                .meta
                .template_override
                .clone_from(before);
            if let Some((value, _)) = default_change {
                doc.default_template.clone_from(value);
            }
            Ok(None)
        }
        UndoCommand::ReorderPage {
            page_id,
            old_order_key,
            ..
        } => apply_reorder_page(doc, page_id, old_order_key),
        UndoCommand::ModifyAttachment {
            page_id,
            attachment_id,
            before_json,
            ..
        } => apply_modify_attachment(doc, arena, page_id, attachment_id, *before_json),
        UndoCommand::AddStroke { .. }
        | UndoCommand::EraseStrokes { .. }
        | UndoCommand::SplitStrokeByEraser { .. }
        | UndoCommand::TransformStrokes { .. }
        | UndoCommand::RecolorStrokes { .. } => {
            Err(invalid_data("stroke command routed to structure handler"))
        }
    }
}

// --- 1. AddStroke ---

#[allow(clippy::too_many_arguments)]
fn forward_add_stroke(
    doc: &mut InMemoryDocument,
    arena: &PayloadArena,
    page_id: &str,
    layer_id: &str,
    stroke_id: &str,
    z_index: u32,
    payload: &mut Option<ArenaSlotId>,
    to_free: &mut Vec<ArenaSlotId>,
) -> Result<Option<[f32; 4]>, DocError> {
    let slot = (*payload).ok_or_else(|| {
        malformed_page(
            page_id,
            "AddStroke forward requires a populated payload slot",
        )
    })?;
    let mut decoded = arena.load_strokes_lossless(slot)?;
    if decoded.len() != 1 {
        return Err(malformed_page(
            page_id,
            format!(
                "AddStroke payload expected 1 stroke, found {}",
                decoded.len()
            ),
        ));
    }
    let (sid, record) = decoded.remove(0);
    if sid != stroke_id {
        return Err(malformed_page(
            page_id,
            format!("AddStroke payload id '{sid}' does not match '{stroke_id}'"),
        ));
    }

    let page = page_mut_or_err(doc, page_id)?;
    let layer = layer_mut_or_err(page, page_id, layer_id)?;
    if layer.strokes.iter().any(|s| s.stroke_id == stroke_id) {
        return Err(malformed_page(
            page_id,
            format!("stroke '{stroke_id}' already exists on layer '{layer_id}'"),
        ));
    }
    let idx = z_index as usize;
    if idx > layer.strokes.len() {
        return Err(malformed_page(
            page_id,
            format!(
                "AddStroke z_index {idx} out of bounds for layer len {}",
                layer.strokes.len()
            ),
        ));
    }

    let stroke = InMemoryStroke {
        stroke_id: sid,
        record,
    };
    let dirty = stroke.bounding_box_pt();
    layer.strokes.insert(idx, stroke);
    page.sync_metadata();

    if let Some(old) = payload.take() {
        to_free.push(old);
    }
    Ok(dirty)
}

#[allow(clippy::too_many_arguments)]
fn inverse_add_stroke(
    doc: &mut InMemoryDocument,
    arena: &mut PayloadArena,
    page_id: &str,
    layer_id: &str,
    stroke_id: &str,
    z_index: &mut u32,
    payload: &mut Option<ArenaSlotId>,
    to_free: &mut Vec<ArenaSlotId>,
    allocated: &mut Vec<ArenaSlotId>,
) -> Result<Option<[f32; 4]>, DocError> {
    let page = page_mut_or_err(doc, page_id)?;
    let layer = layer_mut_or_err(page, page_id, layer_id)?;
    let pos = layer
        .strokes
        .iter()
        .position(|s| s.stroke_id == stroke_id)
        .ok_or_else(|| {
            malformed_page(
                page_id,
                format!("AddStroke inverse: stroke '{stroke_id}' not found on layer '{layer_id}'"),
            )
        })?;

    let removed = layer.strokes.remove(pos);
    let dirty = removed.bounding_box_pt();
    *z_index = u32::try_from(pos).map_err(|_| malformed_page(page_id, "z_index overflow"))?;

    let new_slot = arena.store_strokes_lossless(&[(removed.stroke_id, removed.record)])?;
    allocated.push(new_slot);
    if let Some(old) = payload.replace(new_slot) {
        to_free.push(old);
    }

    page.sync_metadata();
    Ok(dirty)
}

// --- 2. EraseStrokes ---

fn forward_erase_strokes(
    doc: &mut InMemoryDocument,
    page_id: &str,
    layer_id: &str,
    erased: &[(StrokeId, u32, ArenaSlotId)],
) -> Result<Option<[f32; 4]>, DocError> {
    let page = page_mut_or_err(doc, page_id)?;
    let layer = layer_mut_or_err(page, page_id, layer_id)?;
    let mut dirty = None;

    for (sid, _, _) in erased {
        let pos = layer
            .strokes
            .iter()
            .position(|s| s.stroke_id == *sid)
            .ok_or_else(|| {
                malformed_page(
                    page_id,
                    format!("EraseStrokes forward: stroke '{sid}' not found on layer '{layer_id}'"),
                )
            })?;
        let removed = layer.strokes.remove(pos);
        dirty = union_dirty_rect(dirty, removed.bounding_box_pt());
    }

    page.sync_metadata();
    Ok(dirty)
}

fn inverse_erase_strokes(
    doc: &mut InMemoryDocument,
    arena: &PayloadArena,
    page_id: &str,
    layer_id: &str,
    erased: &[(StrokeId, u32, ArenaSlotId)],
) -> Result<Option<[f32; 4]>, DocError> {
    let mut ordered: Vec<(u32, &str, ArenaSlotId)> = erased
        .iter()
        .map(|(sid, z, slot)| (*z, sid.as_str(), *slot))
        .collect();
    ordered.sort_by_key(|(z, _, _)| *z);

    let page = page_mut_or_err(doc, page_id)?;
    let layer = layer_mut_or_err(page, page_id, layer_id)?;
    let mut dirty = None;

    for (z_index, expected_sid, slot) in ordered {
        let mut decoded = arena.load_strokes_lossless(slot)?;
        if decoded.len() != 1 {
            return Err(malformed_page(
                page_id,
                format!(
                    "EraseStrokes slot expected 1 stroke, found {}",
                    decoded.len()
                ),
            ));
        }
        let (sid, record) = decoded.remove(0);
        if sid != expected_sid {
            return Err(malformed_page(
                page_id,
                format!("EraseStrokes slot id '{sid}' does not match '{expected_sid}'"),
            ));
        }
        if layer.strokes.iter().any(|s| s.stroke_id == sid) {
            return Err(malformed_page(
                page_id,
                format!("EraseStrokes inverse: duplicate stroke '{sid}' on layer '{layer_id}'"),
            ));
        }
        let idx = z_index as usize;
        if idx > layer.strokes.len() {
            return Err(malformed_page(
                page_id,
                format!(
                    "EraseStrokes inverse: z_index {idx} out of bounds for layer len {}",
                    layer.strokes.len()
                ),
            ));
        }
        let stroke = InMemoryStroke {
            stroke_id: sid,
            record,
        };
        dirty = union_dirty_rect(dirty, stroke.bounding_box_pt());
        layer.strokes.insert(idx, stroke);
    }

    page.sync_metadata();
    Ok(dirty)
}

// --- 3. SplitStrokeByEraser ---

#[allow(clippy::too_many_arguments)]
fn forward_split_stroke(
    doc: &mut InMemoryDocument,
    arena: &PayloadArena,
    page_id: &str,
    layer_id: &str,
    original_id: &str,
    original_z_index: u32,
    replacement_ids: &[StrokeId],
    replacement_payloads: &mut Option<ArenaSlotId>,
    to_free: &mut Vec<ArenaSlotId>,
) -> Result<Option<[f32; 4]>, DocError> {
    let replacements: Vec<InMemoryStroke> = if replacement_ids.is_empty() {
        Vec::new()
    } else {
        let slot = (*replacement_payloads).ok_or_else(|| {
            malformed_page(
                page_id,
                "SplitStrokeByEraser forward requires replacement_payloads slot",
            )
        })?;
        let decoded = arena.load_strokes_lossless(slot)?;
        if decoded.len() != replacement_ids.len() {
            return Err(malformed_page(
                page_id,
                format!(
                    "SplitStrokeByEraser replacement count mismatch: expected {}, got {}",
                    replacement_ids.len(),
                    decoded.len()
                ),
            ));
        }
        let mut out = Vec::with_capacity(decoded.len());
        for (expected, (sid, record)) in replacement_ids.iter().zip(decoded) {
            if sid != *expected {
                return Err(malformed_page(
                    page_id,
                    format!("SplitStrokeByEraser replacement id '{sid}' != '{expected}'"),
                ));
            }
            out.push(InMemoryStroke {
                stroke_id: sid,
                record,
            });
        }
        out
    };

    let page = page_mut_or_err(doc, page_id)?;
    let layer = layer_mut_or_err(page, page_id, layer_id)?;
    let pos = layer
        .strokes
        .iter()
        .position(|s| s.stroke_id == original_id)
        .ok_or_else(|| {
            malformed_page(
                page_id,
                format!(
                    "SplitStrokeByEraser forward: original stroke '{original_id}' not found on layer '{layer_id}'"
                ),
            )
        })?;
    let removed = layer.strokes.remove(pos);
    let mut dirty = removed.bounding_box_pt();

    let insert_at = original_z_index as usize;
    if insert_at > layer.strokes.len() {
        return Err(malformed_page(
            page_id,
            format!(
                "SplitStrokeByEraser forward: insert index {insert_at} out of bounds for len {}",
                layer.strokes.len()
            ),
        ));
    }

    for (offset, repl) in replacements.into_iter().enumerate() {
        if layer.strokes.iter().any(|s| s.stroke_id == repl.stroke_id) {
            return Err(malformed_page(
                page_id,
                format!(
                    "SplitStrokeByEraser forward: duplicate replacement stroke '{}'",
                    repl.stroke_id
                ),
            ));
        }
        dirty = union_dirty_rect(dirty, repl.bounding_box_pt());
        layer.strokes.insert(insert_at + offset, repl);
    }

    if let Some(old) = replacement_payloads.take() {
        to_free.push(old);
    }

    page.sync_metadata();
    Ok(dirty)
}

#[allow(clippy::too_many_arguments)]
fn inverse_split_stroke(
    doc: &mut InMemoryDocument,
    arena: &mut PayloadArena,
    page_id: &str,
    layer_id: &str,
    original_id: &str,
    original_z_index: u32,
    original_payload: ArenaSlotId,
    replacement_ids: &[StrokeId],
    replacement_payloads: &mut Option<ArenaSlotId>,
    to_free: &mut Vec<ArenaSlotId>,
    allocated: &mut Vec<ArenaSlotId>,
) -> Result<Option<[f32; 4]>, DocError> {
    let mut decoded_orig = arena.load_strokes_lossless(original_payload)?;
    if decoded_orig.len() != 1 {
        return Err(malformed_page(
            page_id,
            format!(
                "SplitStrokeByEraser original payload expected 1 stroke, found {}",
                decoded_orig.len()
            ),
        ));
    }
    let (orig_sid, orig_record) = decoded_orig.remove(0);
    if orig_sid != original_id {
        return Err(malformed_page(
            page_id,
            format!("SplitStrokeByEraser original payload id '{orig_sid}' != '{original_id}'"),
        ));
    }

    let page = page_mut_or_err(doc, page_id)?;
    let layer = layer_mut_or_err(page, page_id, layer_id)?;
    let mut dirty = None;
    let mut removed_replacements: Vec<(StrokeId, StrokeRecord)> =
        Vec::with_capacity(replacement_ids.len());

    for repl_id in replacement_ids {
        let pos = layer
            .strokes
            .iter()
            .position(|s| s.stroke_id == *repl_id)
            .ok_or_else(|| {
                malformed_page(
                    page_id,
                    format!(
                        "SplitStrokeByEraser inverse: replacement '{repl_id}' not found on layer '{layer_id}'"
                    ),
                )
            })?;
        let removed = layer.strokes.remove(pos);
        dirty = union_dirty_rect(dirty, removed.bounding_box_pt());
        removed_replacements.push((removed.stroke_id, removed.record));
    }

    if !removed_replacements.is_empty() {
        let new_slot = arena.store_strokes_lossless(&removed_replacements)?;
        allocated.push(new_slot);
        if let Some(old) = replacement_payloads.replace(new_slot) {
            to_free.push(old);
        }
    } else if let Some(old) = replacement_payloads.take() {
        to_free.push(old);
    }

    if layer.strokes.iter().any(|s| s.stroke_id == original_id) {
        return Err(malformed_page(
            page_id,
            format!("SplitStrokeByEraser inverse: original stroke '{original_id}' already exists"),
        ));
    }
    let idx = original_z_index as usize;
    if idx > layer.strokes.len() {
        return Err(malformed_page(
            page_id,
            format!(
                "SplitStrokeByEraser inverse: original_z_index {idx} out of bounds for len {}",
                layer.strokes.len()
            ),
        ));
    }

    let orig_stroke = InMemoryStroke {
        stroke_id: orig_sid,
        record: orig_record,
    };
    dirty = union_dirty_rect(dirty, orig_stroke.bounding_box_pt());
    layer.strokes.insert(idx, orig_stroke);

    page.sync_metadata();
    Ok(dirty)
}

// --- 4. TransformStrokes (0-drift snapshot restore) ---

fn apply_transform_snapshot(
    doc: &mut InMemoryDocument,
    arena: &PayloadArena,
    page_id: &str,
    layer_id: &str,
    stroke_ids: &[StrokeId],
    snapshot: ArenaSlotId,
) -> Result<Option<[f32; 4]>, DocError> {
    let decoded = arena.load_strokes_lossless(snapshot)?;
    if decoded.len() != stroke_ids.len() {
        return Err(malformed_page(
            page_id,
            format!(
                "TransformStrokes snapshot count mismatch: expected {}, got {}",
                stroke_ids.len(),
                decoded.len()
            ),
        ));
    }

    let page = page_mut_or_err(doc, page_id)?;
    let layer = layer_mut_or_err(page, page_id, layer_id)?;
    let mut dirty = None;

    for (expected_sid, (sid, record)) in stroke_ids.iter().zip(decoded) {
        if sid != *expected_sid {
            return Err(malformed_page(
                page_id,
                format!("TransformStrokes snapshot id '{sid}' != '{expected_sid}'"),
            ));
        }
        let stroke = layer
            .strokes
            .iter_mut()
            .find(|s| s.stroke_id == sid)
            .ok_or_else(|| {
                malformed_page(
                    page_id,
                    format!("TransformStrokes: stroke '{sid}' not found on layer '{layer_id}'"),
                )
            })?;
        dirty = union_dirty_rect(dirty, stroke.bounding_box_pt());
        stroke.record = record;
        dirty = union_dirty_rect(dirty, stroke.bounding_box_pt());
    }

    page.sync_metadata();
    Ok(dirty)
}

// --- 5. RecolorStrokes ---

fn apply_recolor(
    doc: &mut InMemoryDocument,
    page_id: &str,
    layer_id: &str,
    changes: &[RecolorChange],
    forward: bool,
) -> Result<Option<[f32; 4]>, DocError> {
    let page = page_mut_or_err(doc, page_id)?;
    let layer = layer_mut_or_err(page, page_id, layer_id)?;
    let mut dirty = None;

    for &(ref sid, old_rgba, new_rgba, old_w, new_w, old_brush_blob) in changes {
        let stroke = layer
            .strokes
            .iter_mut()
            .find(|s| s.stroke_id == *sid)
            .ok_or_else(|| {
                malformed_page(
                    page_id,
                    format!("RecolorStrokes: stroke '{sid}' not found on layer '{layer_id}'"),
                )
            })?;
        dirty = union_dirty_rect(dirty, stroke.bounding_box_pt());
        if forward {
            stroke.record.set_color_and_width(new_rgba, new_w)?;
        } else {
            stroke.record.color_rgba8 = old_rgba;
            stroke.record.base_width_pt = old_w;
            stroke.record.brush_blob = old_brush_blob;
        }
        dirty = union_dirty_rect(dirty, stroke.bounding_box_pt());
    }

    Ok(dirty)
}

// --- 6. AddLayer ---

fn forward_add_layer(
    doc: &mut InMemoryDocument,
    page_id: &str,
    layer_meta: &LayerRecord,
    insert_index: usize,
) -> Result<Option<[f32; 4]>, DocError> {
    let page = page_mut_or_err(doc, page_id)?;
    if page.layers.iter().any(|l| l.meta.id == layer_meta.id) {
        return Err(malformed_page(
            page_id,
            format!("AddLayer forward: layer '{}' already exists", layer_meta.id),
        ));
    }
    if insert_index > page.layers.len() {
        return Err(malformed_page(
            page_id,
            format!(
                "AddLayer forward: insert_index {insert_index} out of bounds for len {}",
                page.layers.len()
            ),
        ));
    }

    page.layers
        .insert(insert_index, InMemoryLayer::new(layer_meta.clone()));
    page.sync_metadata();
    Ok(None)
}

fn inverse_add_layer(
    doc: &mut InMemoryDocument,
    page_id: &str,
    layer_id: &str,
) -> Result<Option<[f32; 4]>, DocError> {
    let page = page_mut_or_err(doc, page_id)?;
    let pos = page
        .layers
        .iter()
        .position(|l| l.meta.id == layer_id)
        .ok_or_else(|| {
            malformed_page(
                page_id,
                format!("AddLayer inverse: layer '{layer_id}' not found"),
            )
        })?;
    if let Some(layer) = page.layers.get(pos) {
        if !layer.strokes.is_empty() {
            return Err(malformed_page(
                page_id,
                format!(
                    "AddLayer inverse: refusing to remove non-empty layer '{layer_id}' ({} strokes)",
                    layer.strokes.len()
                ),
            ));
        }
    }
    page.layers.remove(pos);
    page.sync_metadata();
    Ok(None)
}

// --- 7. DeleteLayer ---

fn forward_delete_layer(
    doc: &mut InMemoryDocument,
    page_id: &str,
    layer_id: &str,
) -> Result<Option<[f32; 4]>, DocError> {
    let page = page_mut_or_err(doc, page_id)?;
    let pos = page
        .layers
        .iter()
        .position(|l| l.meta.id == layer_id)
        .ok_or_else(|| {
            malformed_page(
                page_id,
                format!("DeleteLayer forward: layer '{layer_id}' not found"),
            )
        })?;
    let removed = page.layers.remove(pos);
    let dirty = removed.bounding_box_pt();
    page.sync_metadata();
    Ok(dirty)
}

fn inverse_delete_layer(
    doc: &mut InMemoryDocument,
    arena: &PayloadArena,
    page_id: &str,
    layer_meta: &LayerRecord,
    original_index: usize,
    strokes_payload: ArenaSlotId,
) -> Result<Option<[f32; 4]>, DocError> {
    let decoded = arena.load_strokes_lossless(strokes_payload)?;
    let page = page_mut_or_err(doc, page_id)?;
    if page.layers.iter().any(|l| l.meta.id == layer_meta.id) {
        return Err(malformed_page(
            page_id,
            format!(
                "DeleteLayer inverse: layer '{}' already exists",
                layer_meta.id
            ),
        ));
    }
    if original_index > page.layers.len() {
        return Err(malformed_page(
            page_id,
            format!(
                "DeleteLayer inverse: original_index {original_index} out of bounds for len {}",
                page.layers.len()
            ),
        ));
    }

    let mut strokes = Vec::with_capacity(decoded.len());
    let mut dirty = None;
    for (stroke_id, record) in decoded {
        let stroke = InMemoryStroke { stroke_id, record };
        dirty = union_dirty_rect(dirty, stroke.bounding_box_pt());
        strokes.push(stroke);
    }

    page.layers.insert(
        original_index,
        InMemoryLayer {
            meta: layer_meta.clone(),
            strokes,
        },
    );
    page.sync_metadata();
    Ok(dirty)
}

// --- 8. ReorderLayer ---

fn apply_reorder_layer(
    doc: &mut InMemoryDocument,
    page_id: &str,
    layer_id: &str,
    from_index: usize,
    to_index: usize,
) -> Result<Option<[f32; 4]>, DocError> {
    let page = page_mut_or_err(doc, page_id)?;
    let len = page.layers.len();
    if from_index >= len || to_index >= len {
        return Err(malformed_page(
            page_id,
            format!(
                "ReorderLayer indices ({from_index} -> {to_index}) out of bounds for len {len}"
            ),
        ));
    }
    let matches_id = page
        .layers
        .get(from_index)
        .is_some_and(|l| l.meta.id == layer_id);
    if !matches_id {
        return Err(malformed_page(
            page_id,
            format!("ReorderLayer: layer at index {from_index} does not match '{layer_id}'"),
        ));
    }
    let layer = page.layers.remove(from_index);
    let dirty = layer.bounding_box_pt();
    page.layers.insert(to_index, layer);
    page.sync_metadata();
    Ok(dirty)
}

// --- 9. MergeLayers ---

fn forward_merge_layers(
    doc: &mut InMemoryDocument,
    page_id: &str,
    source_layer_id: &str,
    target_layer_id: &str,
    moved_stroke_ids: &[StrokeId],
    target_insert_offset: usize,
) -> Result<Option<[f32; 4]>, DocError> {
    if source_layer_id == target_layer_id {
        return Err(malformed_page(
            page_id,
            "MergeLayers: source and target layers must differ",
        ));
    }
    let page = page_mut_or_err(doc, page_id)?;
    let src_pos = page
        .layers
        .iter()
        .position(|l| l.meta.id == source_layer_id)
        .ok_or_else(|| {
            malformed_page(
                page_id,
                format!("MergeLayers forward: source layer '{source_layer_id}' not found"),
            )
        })?;
    let source = page.layers.remove(src_pos);
    if source.strokes.len() != moved_stroke_ids.len()
        || !source
            .strokes
            .iter()
            .zip(moved_stroke_ids)
            .all(|(s, expected)| s.stroke_id == *expected)
    {
        return Err(malformed_page(
            page_id,
            format!(
                "MergeLayers forward: source layer '{source_layer_id}' stroke list does not match moved_stroke_ids"
            ),
        ));
    }

    let dirty = source.bounding_box_pt();
    let target = layer_mut_or_err(page, page_id, target_layer_id)?;
    if target_insert_offset > target.strokes.len() {
        return Err(malformed_page(
            page_id,
            format!(
                "MergeLayers forward: target_insert_offset {target_insert_offset} out of bounds for len {}",
                target.strokes.len()
            ),
        ));
    }
    target
        .strokes
        .splice(target_insert_offset..target_insert_offset, source.strokes);
    page.sync_metadata();
    Ok(dirty)
}

fn inverse_merge_layers(
    doc: &mut InMemoryDocument,
    page_id: &str,
    source_layer: &LayerRecord,
    source_original_index: usize,
    target_layer_id: &str,
    moved_stroke_ids: &[StrokeId],
    target_insert_offset: usize,
) -> Result<Option<[f32; 4]>, DocError> {
    if source_layer.id == target_layer_id {
        return Err(malformed_page(
            page_id,
            "MergeLayers inverse: source and target layers must differ",
        ));
    }
    let page = page_mut_or_err(doc, page_id)?;
    if page.layers.iter().any(|l| l.meta.id == source_layer.id) {
        return Err(malformed_page(
            page_id,
            format!(
                "MergeLayers inverse: source layer '{}' already exists",
                source_layer.id
            ),
        ));
    }
    if source_original_index > page.layers.len() {
        return Err(malformed_page(
            page_id,
            format!(
                "MergeLayers inverse: source_original_index {source_original_index} out of bounds for len {}",
                page.layers.len()
            ),
        ));
    }

    let target = layer_mut_or_err(page, page_id, target_layer_id)?;
    let end = target_insert_offset.saturating_add(moved_stroke_ids.len());
    let contiguous_match = target
        .strokes
        .get(target_insert_offset..end)
        .is_some_and(|slice| {
            slice.len() == moved_stroke_ids.len()
                && slice
                    .iter()
                    .zip(moved_stroke_ids)
                    .all(|(s, expected)| s.stroke_id == *expected)
        });

    let extracted: Vec<InMemoryStroke> = if contiguous_match {
        target.strokes.drain(target_insert_offset..end).collect()
    } else {
        let mut out = Vec::with_capacity(moved_stroke_ids.len());
        for sid in moved_stroke_ids {
            let pos = target
                .strokes
                .iter()
                .position(|s| s.stroke_id == *sid)
                .ok_or_else(|| {
                    malformed_page(
                        page_id,
                        format!(
                            "MergeLayers inverse: moved stroke '{sid}' not found on target layer '{target_layer_id}'"
                        ),
                    )
                })?;
            out.push(target.strokes.remove(pos));
        }
        out
    };

    let dirty = extracted
        .iter()
        .fold(None, |acc, s| union_dirty_rect(acc, s.bounding_box_pt()));

    page.layers.insert(
        source_original_index,
        InMemoryLayer {
            meta: source_layer.clone(),
            strokes: extracted,
        },
    );
    page.sync_metadata();
    Ok(dirty)
}

// --- 10. AddPage ---

fn forward_add_page(
    doc: &mut InMemoryDocument,
    arena: &PayloadArena,
    page_id: &str,
    order_key: &str,
    page_snapshot: &mut Option<ArenaSlotId>,
    to_free: &mut Vec<ArenaSlotId>,
) -> Result<Option<[f32; 4]>, DocError> {
    let slot = (*page_snapshot).ok_or_else(|| {
        malformed_page(
            page_id,
            "AddPage forward requires a populated page_snapshot",
        )
    })?;
    if doc.page(page_id).is_some() {
        return Err(malformed_page(
            page_id,
            format!("AddPage forward: page '{page_id}' already exists"),
        ));
    }
    let mut page = load_page_snapshot(arena, slot)?;
    if page.page_id != page_id {
        return Err(malformed_page(
            page_id,
            format!("AddPage snapshot page_id '{}' != '{page_id}'", page.page_id),
        ));
    }
    page.order_key = order_key.to_string();
    let dirty = page.bounding_box_pt();
    doc.pages.push(page);
    doc.sort_pages();

    if let Some(old) = page_snapshot.take() {
        to_free.push(old);
    }
    Ok(dirty)
}

fn inverse_add_page(
    doc: &mut InMemoryDocument,
    arena: &mut PayloadArena,
    page_id: &str,
    page_snapshot: &mut Option<ArenaSlotId>,
    to_free: &mut Vec<ArenaSlotId>,
    allocated: &mut Vec<ArenaSlotId>,
) -> Result<Option<[f32; 4]>, DocError> {
    let pos = doc
        .pages
        .iter()
        .position(|p| p.page_id == page_id)
        .ok_or_else(|| DocError::MissingPage(page_id.to_string()))?;
    let removed = doc.pages.remove(pos);
    let dirty = removed.bounding_box_pt();

    let new_slot = store_page_snapshot(arena, &removed)?;
    allocated.push(new_slot);
    if let Some(old) = page_snapshot.replace(new_slot) {
        to_free.push(old);
    }
    Ok(dirty)
}

// --- 11. DeletePage ---

fn forward_delete_page(
    doc: &mut InMemoryDocument,
    page_id: &str,
) -> Result<Option<[f32; 4]>, DocError> {
    let pos = doc
        .pages
        .iter()
        .position(|p| p.page_id == page_id)
        .ok_or_else(|| DocError::MissingPage(page_id.to_string()))?;
    let removed = doc.pages.remove(pos);
    Ok(removed.bounding_box_pt())
}

fn inverse_delete_page(
    doc: &mut InMemoryDocument,
    arena: &PayloadArena,
    page_id: &str,
    order_key: &str,
    page_snapshot: ArenaSlotId,
) -> Result<Option<[f32; 4]>, DocError> {
    if doc.page(page_id).is_some() {
        return Err(malformed_page(
            page_id,
            format!("DeletePage inverse: page '{page_id}' already exists"),
        ));
    }
    let mut page = load_page_snapshot(arena, page_snapshot)?;
    if page.page_id != page_id {
        return Err(malformed_page(
            page_id,
            format!(
                "DeletePage snapshot page_id '{}' != '{page_id}'",
                page.page_id
            ),
        ));
    }
    page.order_key = order_key.to_string();
    let dirty = page.bounding_box_pt();
    doc.pages.push(page);
    doc.sort_pages();
    Ok(dirty)
}

// --- 12. ReorderPage ---

fn apply_reorder_page(
    doc: &mut InMemoryDocument,
    page_id: &str,
    target_order_key: &str,
) -> Result<Option<[f32; 4]>, DocError> {
    let page = page_mut_or_err(doc, page_id)?;
    page.order_key = target_order_key.to_string();
    doc.sort_pages();
    Ok(None)
}

// --- 13. ModifyAttachment ---

fn apply_modify_attachment(
    doc: &mut InMemoryDocument,
    arena: &PayloadArena,
    page_id: &str,
    attachment_id: &str,
    target_json: Option<ArenaSlotId>,
) -> Result<Option<[f32; 4]>, DocError> {
    let value = match target_json {
        Some(slot) => Some(arena.load_json_string(slot)?),
        None => None,
    };
    let page = page_mut_or_err(doc, page_id)?;
    if let Some(json) = value {
        page.attachments.insert(attachment_id.to_string(), json);
    } else {
        page.attachments.remove(attachment_id);
    }
    Ok(None)
}

// ---------------------------------------------------------------------------
// Error & lookup helpers
// ---------------------------------------------------------------------------

fn page_mut_or_err<'a>(
    doc: &'a mut InMemoryDocument,
    page_id: &str,
) -> Result<&'a mut InMemoryPage, DocError> {
    doc.page_mut(page_id)
        .ok_or_else(|| DocError::MissingPage(page_id.to_string()))
}

fn layer_mut_or_err<'a>(
    page: &'a mut InMemoryPage,
    page_id: &str,
    layer_id: &str,
) -> Result<&'a mut InMemoryLayer, DocError> {
    page.layer_mut(layer_id)
        .ok_or_else(|| malformed_page(page_id, format!("layer '{layer_id}' not found")))
}

fn malformed_page(page_id: &str, detail: impl Into<String>) -> DocError {
    DocError::MalformedPage(page_id.to_string(), detail.into())
}

fn invalid_data(detail: impl Into<String>) -> DocError {
    DocError::Io(io::Error::new(io::ErrorKind::InvalidData, detail.into()))
}

// ---------------------------------------------------------------------------
// Deterministic SHA-256 hashing helpers (IEEE-754 to_bits() for all f32s)
// ---------------------------------------------------------------------------

fn hash_u8(h: &mut Sha256, v: u8) {
    h.update([v]);
}

fn hash_bool(h: &mut Sha256, v: bool) {
    hash_u8(h, u8::from(v));
}

fn hash_u16(h: &mut Sha256, v: u16) {
    h.update(v.to_le_bytes());
}

fn hash_u32(h: &mut Sha256, v: u32) {
    h.update(v.to_le_bytes());
}

fn hash_u64(h: &mut Sha256, v: u64) {
    h.update(v.to_le_bytes());
}

fn hash_i64(h: &mut Sha256, v: i64) {
    h.update(v.to_le_bytes());
}

fn hash_f32(h: &mut Sha256, v: f32) {
    hash_u32(h, v.to_bits());
}

fn hash_str(h: &mut Sha256, s: &str) {
    hash_u64(h, s.len() as u64);
    h.update(s.as_bytes());
}

fn hash_opt_str(h: &mut Sha256, opt: Option<&str>) {
    match opt {
        None => hash_u8(h, 0),
        Some(s) => {
            hash_u8(h, 1);
            hash_str(h, s);
        }
    }
}

fn hash_json_value(h: &mut Sha256, value: &serde_json::Value) {
    match value {
        serde_json::Value::Null => hash_u8(h, 0),
        serde_json::Value::Bool(b) => {
            hash_u8(h, 1);
            hash_bool(h, *b);
        }
        serde_json::Value::Number(n) => {
            hash_u8(h, 2);
            hash_str(h, &n.to_string());
        }
        serde_json::Value::String(s) => {
            hash_u8(h, 3);
            hash_str(h, s);
        }
        serde_json::Value::Array(arr) => {
            hash_u8(h, 4);
            hash_u64(h, arr.len() as u64);
            for item in arr {
                hash_json_value(h, item);
            }
        }
        serde_json::Value::Object(map) => {
            hash_u8(h, 5);
            let mut entries: Vec<(&String, &serde_json::Value)> = map.iter().collect();
            entries.sort_by_key(|(a, _)| *a);
            hash_u64(h, entries.len() as u64);
            for (k, v) in entries {
                hash_str(h, k);
                hash_json_value(h, v);
            }
        }
    }
}

fn hash_layer_record(h: &mut Sha256, layer: &LayerRecord) {
    hash_str(h, &layer.id);
    hash_str(h, &layer.name);
    hash_bool(h, layer.visible);
    hash_bool(h, layer.locked);
    hash_f32(h, layer.opacity);
    hash_opt_str(h, layer.stroke_chunk.as_deref());
    hash_u32(h, layer.stroke_count);
}

fn hash_page_record(h: &mut Sha256, meta: &PageRecord) {
    hash_str(h, &meta.id);
    hash_f32(h, meta.width_pt);
    hash_f32(h, meta.height_pt);
    hash_u16(h, meta.rotation_deg);
    match &meta.template_override {
        None => hash_u8(h, 0),
        Some(val) => {
            hash_u8(h, 1);
            hash_json_value(h, val);
        }
    }
    match &meta.pdf_pointer {
        None => hash_u8(h, 0),
        Some(ptr) => {
            hash_u8(h, 1);
            hash_str(h, &ptr.pdf_hash);
            hash_u32(h, ptr.page_index);
        }
    }
    for margin in meta.expand_margins_pt {
        hash_f32(h, margin);
    }
    hash_u64(h, meta.layers.len() as u64);
    for layer in &meta.layers {
        hash_layer_record(h, layer);
    }
    hash_opt_str(h, meta.attachment_chunk.as_deref());
    hash_u32(h, meta.stroke_count_before_saving);
    hash_bool(h, meta.ocr_dirty);
    hash_i64(h, meta.edited_at_ms);
}

fn hash_stroke_record(h: &mut Sha256, rec: &StrokeRecord) {
    h.update(rec.id);
    hash_u8(h, rec.brush as u8);
    hash_u32(h, rec.color_rgba8);
    hash_f32(h, rec.base_width_pt);
    hash_i64(h, rec.created_at_ms);
    hash_u64(h, rec.author_replica);
    hash_u8(h, rec.shape_flags);
    match &rec.brush_blob {
        None => hash_u8(h, 0),
        Some(blob) => {
            hash_u8(h, 1);
            h.update(blob);
        }
    }
    hash_u64(h, rec.points.len() as u64);
    for pt in &rec.points {
        hash_f32(h, pt.x);
        hash_f32(h, pt.y);
        hash_f32(h, pt.width);
        hash_f32(h, pt.force);
        hash_u32(h, pt.tilt_packed);
        hash_u32(h, pt.dt_micros);
    }
    match &rec.point_opacities {
        None => hash_u8(h, 0),
        Some(opacities) => {
            hash_u8(h, 1);
            hash_u64(h, opacities.len() as u64);
            h.update(opacities);
        }
    }
}

// ---------------------------------------------------------------------------
// Lossless binary serialization helpers for InMemoryPage snapshots
// ---------------------------------------------------------------------------

fn write_len(out: &mut Vec<u8>, len: usize) -> Result<(), DocError> {
    let v = u32::try_from(len).map_err(|_| invalid_data("snapshot sequence length exceeds u32"))?;
    out.extend_from_slice(&v.to_le_bytes());
    Ok(())
}

fn write_string(out: &mut Vec<u8>, s: &str) -> Result<(), DocError> {
    write_len(out, s.len())?;
    out.extend_from_slice(s.as_bytes());
    Ok(())
}

fn write_opt_string(out: &mut Vec<u8>, opt: Option<&str>) -> Result<(), DocError> {
    match opt {
        None => out.push(0),
        Some(s) => {
            out.push(1);
            write_string(out, s)?;
        }
    }
    Ok(())
}

fn write_layer_record(out: &mut Vec<u8>, layer: &LayerRecord) -> Result<(), DocError> {
    write_string(out, &layer.id)?;
    write_string(out, &layer.name)?;
    out.push(u8::from(layer.visible));
    out.push(u8::from(layer.locked));
    out.extend_from_slice(&layer.opacity.to_bits().to_le_bytes());
    write_opt_string(out, layer.stroke_chunk.as_deref())?;
    out.extend_from_slice(&layer.stroke_count.to_le_bytes());
    Ok(())
}

fn write_page_record(out: &mut Vec<u8>, meta: &PageRecord) -> Result<(), DocError> {
    write_string(out, &meta.id)?;
    out.extend_from_slice(&meta.width_pt.to_bits().to_le_bytes());
    out.extend_from_slice(&meta.height_pt.to_bits().to_le_bytes());
    out.extend_from_slice(&meta.rotation_deg.to_le_bytes());
    match &meta.template_override {
        None => out.push(0),
        Some(val) => {
            out.push(1);
            let json = serde_json::to_string(val)
                .map_err(|e| invalid_data(format!("template_override encode failed: {e}")))?;
            write_string(out, &json)?;
        }
    }
    match &meta.pdf_pointer {
        None => out.push(0),
        Some(ptr) => {
            out.push(1);
            write_string(out, &ptr.pdf_hash)?;
            out.extend_from_slice(&ptr.page_index.to_le_bytes());
        }
    }
    for margin in meta.expand_margins_pt {
        out.extend_from_slice(&margin.to_bits().to_le_bytes());
    }
    write_len(out, meta.layers.len())?;
    for layer in &meta.layers {
        write_layer_record(out, layer)?;
    }
    write_opt_string(out, meta.attachment_chunk.as_deref())?;
    out.extend_from_slice(&meta.stroke_count_before_saving.to_le_bytes());
    out.push(u8::from(meta.ocr_dirty));
    out.extend_from_slice(&meta.edited_at_ms.to_le_bytes());
    Ok(())
}

fn write_stroke_record(out: &mut Vec<u8>, rec: &StrokeRecord) -> Result<(), DocError> {
    out.extend_from_slice(&rec.id);
    out.push(rec.brush as u8);
    out.extend_from_slice(&rec.color_rgba8.to_le_bytes());
    out.extend_from_slice(&rec.base_width_pt.to_bits().to_le_bytes());
    out.extend_from_slice(&rec.created_at_ms.to_le_bytes());
    out.extend_from_slice(&rec.author_replica.to_le_bytes());
    out.push(rec.shape_flags);
    match &rec.brush_blob {
        None => out.push(0),
        Some(blob) => {
            out.push(1);
            out.extend_from_slice(blob);
        }
    }
    write_len(out, rec.points.len())?;
    for pt in &rec.points {
        out.extend_from_slice(&pt.x.to_bits().to_le_bytes());
        out.extend_from_slice(&pt.y.to_bits().to_le_bytes());
        out.extend_from_slice(&pt.width.to_bits().to_le_bytes());
        out.extend_from_slice(&pt.force.to_bits().to_le_bytes());
        out.extend_from_slice(&pt.tilt_packed.to_le_bytes());
        out.extend_from_slice(&pt.dt_micros.to_le_bytes());
    }
    match &rec.point_opacities {
        None => out.push(0),
        Some(opacities) => {
            out.push(1);
            write_len(out, opacities.len())?;
            out.extend_from_slice(opacities);
        }
    }
    Ok(())
}

fn read_array<const N: usize>(cursor: &mut &[u8]) -> Result<[u8; N], DocError> {
    let Some((head, tail)) = cursor.split_first_chunk::<N>() else {
        return Err(invalid_data("unexpected EOF in page snapshot"));
    };
    *cursor = tail;
    Ok(*head)
}

fn read_u8(cursor: &mut &[u8]) -> Result<u8, DocError> {
    Ok(read_array::<1>(cursor)?[0])
}

fn read_bool(cursor: &mut &[u8]) -> Result<bool, DocError> {
    match read_u8(cursor)? {
        0 => Ok(false),
        1 => Ok(true),
        other => Err(invalid_data(format!(
            "invalid boolean tag {other} in page snapshot"
        ))),
    }
}

fn read_u16(cursor: &mut &[u8]) -> Result<u16, DocError> {
    Ok(u16::from_le_bytes(read_array::<2>(cursor)?))
}

fn read_u32(cursor: &mut &[u8]) -> Result<u32, DocError> {
    Ok(u32::from_le_bytes(read_array::<4>(cursor)?))
}

fn read_u64(cursor: &mut &[u8]) -> Result<u64, DocError> {
    Ok(u64::from_le_bytes(read_array::<8>(cursor)?))
}

fn read_i64(cursor: &mut &[u8]) -> Result<i64, DocError> {
    Ok(i64::from_le_bytes(read_array::<8>(cursor)?))
}

fn read_f32(cursor: &mut &[u8]) -> Result<f32, DocError> {
    Ok(f32::from_bits(read_u32(cursor)?))
}

fn read_len(cursor: &mut &[u8]) -> Result<usize, DocError> {
    Ok(read_u32(cursor)? as usize)
}

fn read_bytes<'a>(cursor: &mut &'a [u8], len: usize) -> Result<&'a [u8], DocError> {
    let Some((head, tail)) = cursor.split_at_checked(len) else {
        return Err(invalid_data(
            "unexpected EOF reading byte slice in snapshot",
        ));
    };
    *cursor = tail;
    Ok(head)
}

fn read_string(cursor: &mut &[u8]) -> Result<String, DocError> {
    let len = read_len(cursor)?;
    let bytes = read_bytes(cursor, len)?;
    std::str::from_utf8(bytes)
        .map(ToOwned::to_owned)
        .map_err(|e| invalid_data(format!("invalid UTF-8 in page snapshot: {e}")))
}

fn read_opt_string(cursor: &mut &[u8]) -> Result<Option<String>, DocError> {
    match read_u8(cursor)? {
        0 => Ok(None),
        1 => Ok(Some(read_string(cursor)?)),
        other => Err(invalid_data(format!(
            "invalid option tag {other} in page snapshot"
        ))),
    }
}

fn read_layer_record(cursor: &mut &[u8]) -> Result<LayerRecord, DocError> {
    let id = read_string(cursor)?;
    let name = read_string(cursor)?;
    let visible = read_bool(cursor)?;
    let locked = read_bool(cursor)?;
    let opacity = read_f32(cursor)?;
    let stroke_chunk = read_opt_string(cursor)?;
    let stroke_count = read_u32(cursor)?;
    Ok(LayerRecord {
        id,
        name,
        visible,
        locked,
        opacity,
        stroke_chunk,
        stroke_count,
    })
}

fn read_page_record(cursor: &mut &[u8]) -> Result<PageRecord, DocError> {
    let id = read_string(cursor)?;
    let width_pt = read_f32(cursor)?;
    let height_pt = read_f32(cursor)?;
    let rotation_deg = read_u16(cursor)?;
    let template_override = match read_u8(cursor)? {
        0 => None,
        1 => {
            let json = read_string(cursor)?;
            let parsed = serde_json::from_str(&json)
                .map_err(|e| invalid_data(format!("template_override decode failed: {e}")))?;
            Some(parsed)
        }
        other => {
            return Err(invalid_data(format!(
                "invalid template_override tag {other}"
            )));
        }
    };
    let pdf_pointer = match read_u8(cursor)? {
        0 => None,
        1 => {
            let pdf_hash = read_string(cursor)?;
            let page_index = read_u32(cursor)?;
            Some(PdfPagePointer {
                pdf_hash,
                page_index,
            })
        }
        other => return Err(invalid_data(format!("invalid pdf_pointer tag {other}"))),
    };
    let expand_margins_pt = [
        read_f32(cursor)?,
        read_f32(cursor)?,
        read_f32(cursor)?,
        read_f32(cursor)?,
    ];
    let layer_count = read_len(cursor)?;
    let mut layers = Vec::with_capacity(layer_count.min(MAX_PREALLOC_ELEMS));
    for _ in 0..layer_count {
        layers.push(read_layer_record(cursor)?);
    }
    let attachment_chunk = read_opt_string(cursor)?;
    let stroke_count_before_saving = read_u32(cursor)?;
    let ocr_dirty = read_bool(cursor)?;
    let edited_at_ms = read_i64(cursor)?;

    Ok(PageRecord {
        id,
        width_pt,
        height_pt,
        rotation_deg,
        template_override,
        pdf_pointer,
        expand_margins_pt,
        layers,
        attachment_chunk,
        stroke_count_before_saving,
        ocr_dirty,
        edited_at_ms,
    })
}

fn read_stroke_record(cursor: &mut &[u8]) -> Result<StrokeRecord, DocError> {
    let id = read_array::<16>(cursor)?;
    let brush = BrushKind::try_from(read_u8(cursor)?)?;
    let color_rgba8 = read_u32(cursor)?;
    let base_width_pt = read_f32(cursor)?;
    let created_at_ms = read_i64(cursor)?;
    let author_replica = read_u64(cursor)?;
    let shape_flags = read_u8(cursor)?;
    let brush_blob = match read_u8(cursor)? {
        0 => None,
        1 => Some(read_array::<BRUSH_BLOB_V1_LEN>(cursor)?),
        other => {
            return Err(invalid_data(format!("invalid brush_blob tag {other}")));
        }
    };
    let point_count = read_len(cursor)?;
    let mut points = Vec::with_capacity(point_count.min(MAX_PREALLOC_ELEMS));
    for _ in 0..point_count {
        points.push(StrokePoint {
            x: read_f32(cursor)?,
            y: read_f32(cursor)?,
            width: read_f32(cursor)?,
            force: read_f32(cursor)?,
            tilt_packed: read_u32(cursor)?,
            dt_micros: read_u32(cursor)?,
        });
    }
    let point_opacities = match read_u8(cursor)? {
        0 => None,
        1 => {
            let len = read_len(cursor)?;
            let bytes = read_bytes(cursor, len)?;
            Some(bytes.to_vec())
        }
        other => {
            return Err(invalid_data(format!("invalid point_opacities tag {other}")));
        }
    };

    Ok(StrokeRecord {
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
    })
}
