//! Reversible [`UndoCommand`] algebra, transaction labels, and [`UndoEvent`]
//! notifications (`Spec 05`, `T-026`).
//!
//! All causal identifiers ([`HlcTimestamp`], [`OpId`]) and 2D transforms ([`Affine2D`]) are
//! re-exported directly from `ink-contracts` (`docs/CONTRACTS.md` §6) so local Undo/Redo
//! commands map cleanly onto `T-033` collaborative CRDT operations.

use std::mem::size_of;

use ink_contracts::BRUSH_BLOB_V1_LEN;
pub use ink_contracts::{Affine2D, HlcTimestamp, OpId};

use crate::manifest::{LayerId, PageId, StrokeId};
use crate::page::LayerRecord;
use crate::undo::arena::{ArenaSlotId, PayloadArena};

/// Per-stroke entry in [`UndoCommand::RecolorStrokes`]:
/// `(stroke_id, old_rgba8, new_rgba8, old_base_width, new_base_width, old_brush_blob)`.
pub type RecolorChange = (
    StrokeId,
    u32,
    u32,
    f32,
    f32,
    Option<[u8; BRUSH_BLOB_V1_LEN]>,
);

/// User-facing category label describing an [`UndoCommand`] transaction group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TransactionLabel {
    DrawStroke,
    EraseSweep,
    TransformSelection,
    RecolorSelection,
    LayerEdit,
    PageEdit,
    AttachmentEdit,
    BatchComposite,
}

/// Complete reversible Undo/Redo command catalog (`Spec 05` §3).
#[derive(Debug, Clone, PartialEq)]
pub enum UndoCommand {
    /// Appends or restores a single stroke onto a page layer.
    AddStroke {
        op_id: OpId,
        page_id: PageId,
        layer_id: LayerId,
        stroke_id: StrokeId,
        z_index: u32,
        /// Compressed stroke payload populated on Undo so Redo can restore it losslessly.
        payload: Option<ArenaSlotId>,
    },
    /// Removes one or more whole strokes from a layer (object eraser).
    EraseStrokes {
        op_id: OpId,
        page_id: PageId,
        layer_id: LayerId,
        /// `(stroke_id, original_z_index, compressed_stroke_slot)`.
        erased: Vec<(StrokeId, u32, ArenaSlotId)>,
    },
    /// Replaces one stroke with `0..K` sub-strokes after precision polygon erasing (`T-011`).
    SplitStrokeByEraser {
        op_id: OpId,
        page_id: PageId,
        layer_id: LayerId,
        original_id: StrokeId,
        original_z_index: u32,
        original_payload: ArenaSlotId,
        replacement_ids: Vec<StrokeId>,
        /// Compressed replacement strokes populated on Undo so Redo can restore them losslessly.
        replacement_payloads: Option<ArenaSlotId>,
    },
    /// Transforms selected strokes with bit-exact before/after snapshots (`0.0 pt` drift).
    TransformStrokes {
        op_id: OpId,
        page_id: PageId,
        layer_id: LayerId,
        stroke_ids: Vec<StrokeId>,
        /// Bit-exact pre-transform strokes stored in [`PayloadArena`].
        before_snapshot: ArenaSlotId,
        /// Bit-exact post-transform strokes stored in [`PayloadArena`].
        after_snapshot: ArenaSlotId,
        /// 2x3 affine matrix retained for `T-033` CRDT broadcast and GPU preview.
        matrix: Affine2D,
    },
    /// Changes color and/or base stroke width on a set of strokes.
    RecolorStrokes {
        op_id: OpId,
        page_id: PageId,
        layer_id: LayerId,
        /// `(stroke_id, old_rgba8, new_rgba8, old_base_width, new_base_width, old_brush_blob)`.
        changes: Vec<RecolorChange>,
    },
    /// Inserts a new layer onto a page.
    AddLayer {
        op_id: OpId,
        page_id: PageId,
        layer_meta: LayerRecord,
        insert_index: usize,
    },
    /// Deletes a layer along with all of its strokes (stored compressed in the arena).
    DeleteLayer {
        op_id: OpId,
        page_id: PageId,
        layer_meta: LayerRecord,
        original_index: usize,
        strokes_payload: ArenaSlotId,
    },
    /// Reorders a layer within a page's layer stack.
    ReorderLayer {
        op_id: OpId,
        page_id: PageId,
        layer_id: LayerId,
        from_index: usize,
        to_index: usize,
    },
    /// Losslessly merges a source layer into a target layer.
    MergeLayers {
        op_id: OpId,
        page_id: PageId,
        source_layer: LayerRecord,
        source_original_index: usize,
        target_layer_id: LayerId,
        /// Stroke IDs moved from `source_layer` into `target_layer_id` in order.
        moved_stroke_ids: Vec<StrokeId>,
        target_insert_offset: usize,
    },
    /// Adds a page to the document at `order_key`.
    AddPage {
        op_id: OpId,
        page_id: PageId,
        order_key: String,
        /// Compressed full page snapshot populated on Undo for Redo.
        page_snapshot: Option<ArenaSlotId>,
    },
    /// Deletes a page and all of its layers/attachments from the document.
    DeletePage {
        op_id: OpId,
        page_id: PageId,
        order_key: String,
        page_snapshot: ArenaSlotId,
    },
    /// Updates a page's `LexoRank` `order_key`.
    ReorderPage {
        op_id: OpId,
        page_id: PageId,
        old_order_key: String,
        new_order_key: String,
    },
    /// Replaces a procedural page override. Only the first command carries the default.
    SetPageTemplate {
        op_id: OpId,
        page_id: PageId,
        before: Option<serde_json::Value>,
        after: Option<serde_json::Value>,
        default_change: Option<(serde_json::Value, serde_json::Value)>,
    },
    /// Adds, updates, or deletes a page attachment (`JSON` payload in [`PayloadArena`]).
    ModifyAttachment {
        op_id: OpId,
        page_id: PageId,
        attachment_id: String,
        /// `None` when the attachment is newly added.
        before_json: Option<ArenaSlotId>,
        /// `None` when the attachment is deleted.
        after_json: Option<ArenaSlotId>,
    },
}

/// Summary notification emitted after a transaction commit, undo, or redo (`Spec 05` §3).
#[derive(Debug, Clone, PartialEq)]
pub struct UndoEvent {
    pub affected_pages: Vec<PageId>,
    /// Union dirty bounding box `[min_x, min_y, max_x, max_y]` in PDF points for partial redraw.
    pub dirty_rect_pt: Option<[f32; 4]>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub label: TransactionLabel,
    /// Equivalent causal `OpId` list for `T-033` collaborative CRDT synchronization.
    pub emitted_op_ids: Vec<OpId>,
}

impl UndoCommand {
    /// Returns the causal [`OpId`] stamped onto this command.
    #[must_use]
    pub const fn op_id(&self) -> OpId {
        match self {
            Self::AddStroke { op_id, .. }
            | Self::EraseStrokes { op_id, .. }
            | Self::SplitStrokeByEraser { op_id, .. }
            | Self::TransformStrokes { op_id, .. }
            | Self::RecolorStrokes { op_id, .. }
            | Self::AddLayer { op_id, .. }
            | Self::DeleteLayer { op_id, .. }
            | Self::ReorderLayer { op_id, .. }
            | Self::MergeLayers { op_id, .. }
            | Self::AddPage { op_id, .. }
            | Self::DeletePage { op_id, .. }
            | Self::SetPageTemplate { op_id, .. }
            | Self::ReorderPage { op_id, .. }
            | Self::ModifyAttachment { op_id, .. } => *op_id,
        }
    }

    /// Returns the target `page_id` affected by this command.
    #[must_use]
    pub fn page_id(&self) -> &str {
        match self {
            Self::AddStroke { page_id, .. }
            | Self::EraseStrokes { page_id, .. }
            | Self::SplitStrokeByEraser { page_id, .. }
            | Self::TransformStrokes { page_id, .. }
            | Self::RecolorStrokes { page_id, .. }
            | Self::AddLayer { page_id, .. }
            | Self::DeleteLayer { page_id, .. }
            | Self::ReorderLayer { page_id, .. }
            | Self::MergeLayers { page_id, .. }
            | Self::AddPage { page_id, .. }
            | Self::DeletePage { page_id, .. }
            | Self::SetPageTemplate { page_id, .. }
            | Self::ReorderPage { page_id, .. }
            | Self::ModifyAttachment { page_id, .. } => page_id.as_str(),
        }
    }

    /// Appends every [`ArenaSlotId`] currently referenced by this command into `out`.
    pub fn collect_arena_slots(&self, out: &mut Vec<ArenaSlotId>) {
        match self {
            Self::AddStroke { payload, .. } => {
                if let Some(slot) = *payload {
                    out.push(slot);
                }
            }
            Self::EraseStrokes { erased, .. } => {
                for (_, _, slot) in erased {
                    out.push(*slot);
                }
            }
            Self::SplitStrokeByEraser {
                original_payload,
                replacement_payloads,
                ..
            } => {
                out.push(*original_payload);
                if let Some(slot) = *replacement_payloads {
                    out.push(slot);
                }
            }
            Self::TransformStrokes {
                before_snapshot,
                after_snapshot,
                ..
            } => {
                out.push(*before_snapshot);
                out.push(*after_snapshot);
            }
            Self::DeleteLayer {
                strokes_payload, ..
            } => {
                out.push(*strokes_payload);
            }
            Self::AddPage { page_snapshot, .. } => {
                if let Some(slot) = *page_snapshot {
                    out.push(slot);
                }
            }
            Self::DeletePage { page_snapshot, .. } => {
                out.push(*page_snapshot);
            }
            Self::ModifyAttachment {
                before_json,
                after_json,
                ..
            } => {
                if let Some(slot) = *before_json {
                    out.push(slot);
                }
                if let Some(slot) = *after_json {
                    out.push(slot);
                }
            }
            Self::RecolorStrokes { .. }
            | Self::AddLayer { .. }
            | Self::ReorderLayer { .. }
            | Self::MergeLayers { .. }
            | Self::SetPageTemplate { .. }
            | Self::ReorderPage { .. } => {}
        }
    }

    /// Returns the total compressed byte length of all arena slots owned by this command.
    #[must_use]
    pub fn arena_bytes(&self) -> usize {
        match self {
            Self::AddStroke { payload, .. } => slot_opt_bytes(*payload),
            Self::EraseStrokes { erased, .. } => erased.iter().fold(0usize, |acc, (_, _, slot)| {
                acc.saturating_add(slot.byte_len as usize)
            }),
            Self::SplitStrokeByEraser {
                original_payload,
                replacement_payloads,
                ..
            } => (original_payload.byte_len as usize)
                .saturating_add(slot_opt_bytes(*replacement_payloads)),
            Self::TransformStrokes {
                before_snapshot,
                after_snapshot,
                ..
            } => {
                (before_snapshot.byte_len as usize).saturating_add(after_snapshot.byte_len as usize)
            }
            Self::DeleteLayer {
                strokes_payload, ..
            } => strokes_payload.byte_len as usize,
            Self::AddPage { page_snapshot, .. } => slot_opt_bytes(*page_snapshot),
            Self::DeletePage { page_snapshot, .. } => page_snapshot.byte_len as usize,
            Self::ModifyAttachment {
                before_json,
                after_json,
                ..
            } => slot_opt_bytes(*before_json).saturating_add(slot_opt_bytes(*after_json)),
            Self::RecolorStrokes { .. }
            | Self::AddLayer { .. }
            | Self::ReorderLayer { .. }
            | Self::MergeLayers { .. }
            | Self::SetPageTemplate { .. }
            | Self::ReorderPage { .. } => 0,
        }
    }

    /// Estimates the non-arena heap + inline struct memory footprint of this command in bytes.
    #[must_use]
    pub fn estimated_metadata_bytes(&self) -> usize {
        let heap = match self {
            Self::AddStroke {
                page_id,
                layer_id,
                stroke_id,
                ..
            } => sum_caps(&[page_id, layer_id, stroke_id]),
            Self::EraseStrokes {
                page_id,
                layer_id,
                erased,
                ..
            } => sum_caps(&[page_id, layer_id]).saturating_add(erased_vec_heap_bytes(erased)),
            Self::SplitStrokeByEraser {
                page_id,
                layer_id,
                original_id,
                replacement_ids,
                ..
            } => sum_caps(&[page_id, layer_id, original_id])
                .saturating_add(string_vec_heap_bytes(replacement_ids)),
            Self::TransformStrokes {
                page_id,
                layer_id,
                stroke_ids,
                ..
            } => sum_caps(&[page_id, layer_id]).saturating_add(string_vec_heap_bytes(stroke_ids)),
            Self::RecolorStrokes {
                page_id,
                layer_id,
                changes,
                ..
            } => sum_caps(&[page_id, layer_id]).saturating_add(recolor_vec_heap_bytes(changes)),
            Self::AddLayer {
                page_id,
                layer_meta,
                ..
            }
            | Self::DeleteLayer {
                page_id,
                layer_meta,
                ..
            } => page_id
                .capacity()
                .saturating_add(layer_record_heap_bytes(layer_meta)),
            Self::ReorderLayer {
                page_id, layer_id, ..
            } => sum_caps(&[page_id, layer_id]),
            Self::MergeLayers {
                page_id,
                source_layer,
                target_layer_id,
                moved_stroke_ids,
                ..
            } => sum_caps(&[page_id, target_layer_id])
                .saturating_add(layer_record_heap_bytes(source_layer))
                .saturating_add(string_vec_heap_bytes(moved_stroke_ids)),
            Self::AddPage {
                page_id, order_key, ..
            }
            | Self::DeletePage {
                page_id, order_key, ..
            } => sum_caps(&[page_id, order_key]),
            Self::SetPageTemplate {
                page_id,
                before,
                after,
                default_change,
                ..
            } => {
                let bytes = |v: &serde_json::Value| v.to_string().len();
                page_id.capacity()
                    + before.as_ref().map_or(0, bytes)
                    + after.as_ref().map_or(0, bytes)
                    + default_change
                        .as_ref()
                        .map_or(0, |(a, b)| bytes(a) + bytes(b))
            }
            Self::ReorderPage {
                page_id,
                old_order_key,
                new_order_key,
                ..
            } => sum_caps(&[page_id, old_order_key, new_order_key]),
            Self::ModifyAttachment {
                page_id,
                attachment_id,
                ..
            } => sum_caps(&[page_id, attachment_id]),
        };

        size_of::<Self>().saturating_add(heap)
    }

    /// Frees every [`ArenaSlotId`] referenced by this command from `arena` and clears optional slots.
    pub fn free_arena_slots(&mut self, arena: &mut PayloadArena) {
        match self {
            Self::AddStroke { payload, .. } => {
                if let Some(slot) = payload.take() {
                    arena.free(slot);
                }
            }
            Self::EraseStrokes { erased, .. } => {
                for (_, _, slot) in erased {
                    arena.free(*slot);
                }
            }
            Self::SplitStrokeByEraser {
                original_payload,
                replacement_payloads,
                ..
            } => {
                arena.free(*original_payload);
                if let Some(slot) = replacement_payloads.take() {
                    arena.free(slot);
                }
            }
            Self::TransformStrokes {
                before_snapshot,
                after_snapshot,
                ..
            } => {
                arena.free(*before_snapshot);
                arena.free(*after_snapshot);
            }
            Self::DeleteLayer {
                strokes_payload, ..
            } => {
                arena.free(*strokes_payload);
            }
            Self::AddPage { page_snapshot, .. } => {
                if let Some(slot) = page_snapshot.take() {
                    arena.free(slot);
                }
            }
            Self::DeletePage { page_snapshot, .. } => {
                arena.free(*page_snapshot);
            }
            Self::ModifyAttachment {
                before_json,
                after_json,
                ..
            } => {
                if let Some(slot) = before_json.take() {
                    arena.free(slot);
                }
                if let Some(slot) = after_json.take() {
                    arena.free(slot);
                }
            }
            Self::RecolorStrokes { .. }
            | Self::AddLayer { .. }
            | Self::ReorderLayer { .. }
            | Self::MergeLayers { .. }
            | Self::SetPageTemplate { .. }
            | Self::ReorderPage { .. } => {}
        }
    }
}

#[inline]
const fn slot_opt_bytes(slot: Option<ArenaSlotId>) -> usize {
    match slot {
        Some(s) => s.byte_len as usize,
        None => 0,
    }
}

#[inline]
fn sum_caps(strings: &[&String]) -> usize {
    strings
        .iter()
        .fold(0usize, |acc, s| acc.saturating_add(s.capacity()))
}

#[inline]
fn erased_vec_heap_bytes(erased: &[(StrokeId, u32, ArenaSlotId)]) -> usize {
    let vec_buf = erased
        .len()
        .saturating_mul(size_of::<(StrokeId, u32, ArenaSlotId)>());
    let ids = erased.iter().fold(0usize, |acc, (sid, _, _)| {
        acc.saturating_add(sid.capacity())
    });
    vec_buf.saturating_add(ids)
}

#[inline]
fn recolor_vec_heap_bytes(changes: &[RecolorChange]) -> usize {
    let vec_buf = changes.len().saturating_mul(size_of::<RecolorChange>());
    let ids = changes.iter().fold(0usize, |acc, (sid, _, _, _, _, _)| {
        acc.saturating_add(sid.capacity())
    });
    vec_buf.saturating_add(ids)
}

#[inline]
fn string_vec_heap_bytes(values: &[String]) -> usize {
    let vec_buf = values.len().saturating_mul(size_of::<String>());
    let inner = values
        .iter()
        .fold(0usize, |acc, item| acc.saturating_add(item.capacity()));
    vec_buf.saturating_add(inner)
}

#[inline]
fn layer_record_heap_bytes(layer: &LayerRecord) -> usize {
    layer
        .id
        .capacity()
        .saturating_add(layer.name.capacity())
        .saturating_add(layer.stroke_chunk.as_ref().map_or(0, String::capacity))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(seq: u64) -> OpId {
        OpId {
            timestamp: HlcTimestamp {
                wall_ms: 1_765_000_000_000 + seq,
                logical: 0,
                replica_id: 7,
            },
            actor_id: 1,
            seq,
        }
    }

    fn layer(id: &str) -> LayerRecord {
        LayerRecord {
            id: id.to_string(),
            name: format!("Layer {id}"),
            visible: true,
            locked: false,
            opacity: 1.0,
            stroke_chunk: None,
            stroke_count: 0,
        }
    }

    fn build_stroke_commands(arena: &mut PayloadArena) -> Vec<UndoCommand> {
        let s_add = arena.alloc_raw(b"add-stroke").expect("alloc add");
        let s_erase1 = arena.alloc_raw(b"erase-1").expect("alloc erase1");
        let s_erase2 = arena.alloc_raw(b"erase-22").expect("alloc erase2");
        let s_split_orig = arena.alloc_raw(b"split-orig").expect("alloc split orig");
        let s_split_rep = arena.alloc_raw(b"split-rep").expect("alloc split rep");
        let s_tx_before = arena.alloc_raw(b"tx-before").expect("alloc tx before");
        let s_tx_after = arena.alloc_raw(b"tx-after-1").expect("alloc tx after");

        vec![
            UndoCommand::AddStroke {
                op_id: op(1),
                page_id: "p1".to_string(),
                layer_id: "l1".to_string(),
                stroke_id: "st1".to_string(),
                z_index: 0,
                payload: Some(s_add),
            },
            UndoCommand::EraseStrokes {
                op_id: op(2),
                page_id: "p1".to_string(),
                layer_id: "l1".to_string(),
                erased: vec![
                    ("st1".to_string(), 0, s_erase1),
                    ("st2".to_string(), 1, s_erase2),
                ],
            },
            UndoCommand::SplitStrokeByEraser {
                op_id: op(3),
                page_id: "p1".to_string(),
                layer_id: "l1".to_string(),
                original_id: "st3".to_string(),
                original_z_index: 2,
                original_payload: s_split_orig,
                replacement_ids: vec!["st3a".to_string(), "st3b".to_string()],
                replacement_payloads: Some(s_split_rep),
            },
            UndoCommand::TransformStrokes {
                op_id: op(4),
                page_id: "p1".to_string(),
                layer_id: "l1".to_string(),
                stroke_ids: vec!["st4".to_string()],
                before_snapshot: s_tx_before,
                after_snapshot: s_tx_after,
                matrix: Affine2D {
                    a: 1.0,
                    b: 0.0,
                    c: 0.0,
                    d: 1.0,
                    tx: 10.0,
                    ty: -5.0,
                },
            },
            UndoCommand::RecolorStrokes {
                op_id: op(5),
                page_id: "p1".to_string(),
                layer_id: "l1".to_string(),
                changes: vec![("st4".to_string(), 0xFF00_0000, 0xFF00_00FF, 2.0, 4.0, None)],
            },
        ]
    }

    fn build_layer_and_page_commands(arena: &mut PayloadArena) -> Vec<UndoCommand> {
        let s_del_layer = arena.alloc_raw(b"del-layer").expect("alloc del layer");
        let s_add_page = arena.alloc_raw(b"add-page").expect("alloc add page");
        let s_del_page = arena.alloc_raw(b"del-page").expect("alloc del page");
        let s_att_before = arena.alloc_raw(b"att-before").expect("alloc att before");
        let s_att_after = arena.alloc_raw(b"att-after").expect("alloc att after");

        vec![
            UndoCommand::AddLayer {
                op_id: op(6),
                page_id: "p1".to_string(),
                layer_meta: layer("l2"),
                insert_index: 1,
            },
            UndoCommand::DeleteLayer {
                op_id: op(7),
                page_id: "p1".to_string(),
                layer_meta: layer("l2"),
                original_index: 1,
                strokes_payload: s_del_layer,
            },
            UndoCommand::ReorderLayer {
                op_id: op(8),
                page_id: "p1".to_string(),
                layer_id: "l1".to_string(),
                from_index: 0,
                to_index: 1,
            },
            UndoCommand::MergeLayers {
                op_id: op(9),
                page_id: "p1".to_string(),
                source_layer: layer("l2"),
                source_original_index: 1,
                target_layer_id: "l1".to_string(),
                moved_stroke_ids: vec!["st9".to_string()],
                target_insert_offset: 3,
            },
            UndoCommand::AddPage {
                op_id: op(10),
                page_id: "p2".to_string(),
                order_key: "b".to_string(),
                page_snapshot: Some(s_add_page),
            },
            UndoCommand::DeletePage {
                op_id: op(11),
                page_id: "p2".to_string(),
                order_key: "b".to_string(),
                page_snapshot: s_del_page,
            },
            UndoCommand::ReorderPage {
                op_id: op(12),
                page_id: "p2".to_string(),
                old_order_key: "b".to_string(),
                new_order_key: "a0".to_string(),
            },
            UndoCommand::ModifyAttachment {
                op_id: op(13),
                page_id: "p2".to_string(),
                attachment_id: "att-1".to_string(),
                before_json: Some(s_att_before),
                after_json: Some(s_att_after),
            },
            UndoCommand::SetPageTemplate {
                op_id: op(14),
                page_id: "p2".to_string(),
                before: None,
                after: Some(serde_json::json!({"id":"blank"})),
                default_change: None,
            },
        ]
    }

    #[test]
    fn all_command_variants_report_op_id_page_id_slots_and_free_without_leaks() {
        let mut arena = PayloadArena::new();
        let mut commands = build_stroke_commands(&mut arena);
        commands.extend(build_layer_and_page_commands(&mut arena));

        assert_eq!(commands.len(), 14);
        let mut all_slots = Vec::new();
        let mut total_arena_bytes = 0usize;

        for (idx, cmd) in commands.iter().enumerate() {
            assert_eq!(cmd.op_id(), op((idx + 1) as u64));
            assert!(cmd.page_id() == "p1" || cmd.page_id() == "p2");
            assert!(cmd.estimated_metadata_bytes() >= size_of::<UndoCommand>());
            cmd.collect_arena_slots(&mut all_slots);
            total_arena_bytes += cmd.arena_bytes();
        }

        assert_eq!(all_slots.len(), 12);
        assert_eq!(arena.live_slot_count(), 12);
        assert_eq!(total_arena_bytes, arena.live_bytes());

        for cmd in &mut commands {
            cmd.free_arena_slots(&mut arena);
        }

        assert_eq!(arena.live_slot_count(), 0);
        assert_eq!(arena.live_bytes(), 0);
        assert_eq!(arena.slab_bytes(), 0);
    }

    #[test]
    fn undo_event_equality_and_debug_work() {
        let evt = UndoEvent {
            affected_pages: vec!["p1".to_string()],
            dirty_rect_pt: Some([1.0, 2.0, 10.0, 20.0]),
            can_undo: true,
            can_redo: false,
            label: TransactionLabel::DrawStroke,
            emitted_op_ids: vec![op(1)],
        };
        assert_eq!(evt.clone(), evt);
        assert!(format!("{evt:?}").contains("DrawStroke"));
    }
}
