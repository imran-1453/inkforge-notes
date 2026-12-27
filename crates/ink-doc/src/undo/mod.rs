//! Rust arena-backed 13-command Undo/Redo engine (`Spec 05`, `T-026`).
//!
//! Combines a `Zstd`-compressed generational [`PayloadArena`], reversible 13-variant
//! [`UndoCommand`] algebra with `CRDT`-ready [`OpId`]/[`HlcTimestamp`], transaction grouping
//! with `350 ms` coalescing, memory-bounded ring eviction, and atomic document execution.

pub mod apply;
pub mod arena;
pub mod command;
pub mod history;
pub mod transaction;

use std::collections::HashSet;
use std::io;

use crate::error::DocError;
use crate::manifest::StrokeId;
use crate::page::LayerRecord;

pub use apply::{
    apply_affine_to_stroke, apply_command_forward, apply_command_inverse, load_page_snapshot,
    store_page_snapshot, union_dirty_rect, InMemoryDocument, InMemoryLayer, InMemoryPage,
    InMemoryStroke,
};
pub use arena::{ArenaSlotId, PayloadArena, ARENA_COMPACTION_MIN_SLAB_BYTES};
pub use command::{
    Affine2D, HlcTimestamp, OpId, RecolorChange, TransactionLabel, UndoCommand, UndoEvent,
};
pub use history::{
    UndoHistory, DEFAULT_MAX_TRANSACTIONS, DEFAULT_UNDO_BUDGET_BYTES, SINGLE_TX_HARD_CAP_BYTES,
};
pub use transaction::{
    can_coalesce, coalesce_into, compose_affine, TransactionBuilder, UndoTransaction,
    DEFAULT_COALESCE_WINDOW_MS,
};

use apply::{apply_commands_forward_atomic, apply_commands_inverse_atomic};

/// Arena-backed transactional Undo/Redo engine (`Spec 05` §3–§4).
#[derive(Debug)]
pub struct UndoEngine {
    arena: PayloadArena,
    history: UndoHistory,
    active_tx: Option<UndoTransaction>,
    active_dirty_rect: Option<[f32; 4]>,
}

impl Default for UndoEngine {
    fn default() -> Self {
        Self::with_defaults()
    }
}

impl UndoEngine {
    /// Creates a new [`UndoEngine`] with the specified memory budget (`bytes`) and transaction cap.
    #[must_use]
    pub fn new(budget_bytes: usize, max_transactions: usize) -> Self {
        Self {
            arena: PayloadArena::new(),
            history: UndoHistory::new(budget_bytes, max_transactions),
            active_tx: None,
            active_dirty_rect: None,
        }
    }

    /// Creates a new [`UndoEngine`] with canonical `Spec 05` defaults (`64 MiB`, `200` steps).
    #[must_use]
    pub fn with_defaults() -> Self {
        Self::new(DEFAULT_UNDO_BUDGET_BYTES, DEFAULT_MAX_TRANSACTIONS)
    }

    /// Returns a shared reference to the underlying [`PayloadArena`].
    #[must_use]
    pub const fn arena(&self) -> &PayloadArena {
        &self.arena
    }

    /// Returns a mutable reference to the underlying [`PayloadArena`].
    pub fn arena_mut(&mut self) -> &mut PayloadArena {
        &mut self.arena
    }

    /// Returns a shared reference to the underlying [`UndoHistory`].
    #[must_use]
    pub const fn history(&self) -> &UndoHistory {
        &self.history
    }

    /// Configures the coalescing window (`ms`) for consecutive transform/recolor transactions.
    pub fn set_coalesce_window_ms(&mut self, window_ms: u64) {
        self.history.set_coalesce_window_ms(window_ms);
    }

    /// Returns `true` if a transaction is currently open and uncommitted.
    #[must_use]
    pub const fn has_active_transaction(&self) -> bool {
        self.active_tx.is_some()
    }

    /// Begins a new active transaction. Fails if another transaction is already active.
    pub fn begin_transaction(
        &mut self,
        hlc: HlcTimestamp,
        label: TransactionLabel,
    ) -> Result<(), DocError> {
        if self.active_tx.is_some() {
            return Err(invalid_input(
                "cannot begin_transaction while another transaction is already active",
            ));
        }
        self.active_tx = Some(UndoTransaction::new(hlc, label));
        self.active_dirty_rect = None;
        Ok(())
    }

    /// Appends a pre-built [`UndoCommand`] to the active transaction.
    ///
    /// Fails if no transaction is currently active.
    pub fn push_command(&mut self, cmd: UndoCommand) -> Result<(), DocError> {
        let Some(tx) = self.active_tx.as_mut() else {
            return Err(invalid_input(
                "cannot push_command without an active transaction",
            ));
        };
        tx.push_command(cmd);
        Ok(())
    }

    /// Commits the active transaction into the undo ring, clears the redo stack, and enforces
    /// memory/depth budgets.
    ///
    /// If the active transaction contains zero commands, it is discarded cleanly and `Ok(None)`
    /// is returned without touching the undo/redo stacks.
    pub fn commit_transaction(&mut self) -> Result<Option<UndoEvent>, DocError> {
        let Some(mut tx) = self.active_tx.take() else {
            return Err(invalid_input(
                "cannot commit_transaction without an active transaction",
            ));
        };
        let dirty_rect_pt = self.active_dirty_rect.take();

        if tx.is_empty() {
            return Ok(None);
        }

        tx.recompute_arena_bytes();
        let affected_pages = tx.affected_pages();
        let emitted_op_ids = tx.emitted_op_ids();
        let label = tx.label;

        self.history.push_committed(tx, &mut self.arena);

        Ok(Some(UndoEvent {
            affected_pages,
            dirty_rect_pt,
            can_undo: self.can_undo(),
            can_redo: self.can_redo(),
            label,
            emitted_op_ids,
        }))
    }

    /// Aborts the currently active transaction (e.g., on palm-rejection `touchesCancelled`),
    /// rolling back every staged command on `doc` in reverse order, freeing all its arena slots,
    /// and leaving `undo_ring` and `redo_stack` completely untouched.
    pub fn abort_transaction(&mut self, doc: &mut InMemoryDocument) -> Result<(), DocError> {
        let Some(mut tx) = self.active_tx.take() else {
            return Ok(());
        };
        let prev_dirty = self.active_dirty_rect.take();

        if !tx.is_empty() {
            if let Err(err) = apply_commands_inverse_atomic(doc, &mut self.arena, &mut tx.commands)
            {
                self.active_tx = Some(tx);
                self.active_dirty_rect = prev_dirty;
                return Err(err);
            }
        }

        tx.free_all_slots(&mut self.arena);
        Ok(())
    }

    /// Page-switch lifecycle guard (`Spec 05` §6): never leave an open transaction across page
    /// switches. Commits when `commit == true`, or aborts and rolls back `doc` when `false`.
    pub fn flush_active_on_page_switch(
        &mut self,
        doc: &mut InMemoryDocument,
        commit: bool,
    ) -> Result<Option<UndoEvent>, DocError> {
        if self.active_tx.is_none() {
            return Ok(None);
        }
        if commit {
            self.commit_transaction()
        } else {
            self.abort_transaction(doc)?;
            Ok(None)
        }
    }

    /// Atomically undoes the latest committed transaction in reverse command order.
    ///
    /// On error, `doc`, the transaction, and all pre-existing arena slots remain completely
    /// unchanged.
    pub fn undo(&mut self, doc: &mut InMemoryDocument) -> Result<Option<UndoEvent>, DocError> {
        if self.active_tx.is_some() {
            return Err(invalid_input(
                "cannot undo while an uncommitted transaction is active",
            ));
        }

        let Some(mut tx) = self.history.pop_undo() else {
            return Ok(None);
        };

        let dirty_rect_pt =
            match apply_commands_inverse_atomic(doc, &mut self.arena, &mut tx.commands) {
                Ok(rect) => rect,
                Err(err) => {
                    self.history.restore_undo_without_eviction(tx);
                    return Err(err);
                }
            };

        tx.recompute_arena_bytes();
        let affected_pages = tx.affected_pages();
        let emitted_op_ids = tx.emitted_op_ids();
        let label = tx.label;

        self.history.push_redo(tx);

        Ok(Some(UndoEvent {
            affected_pages,
            dirty_rect_pt,
            can_undo: self.can_undo(),
            can_redo: self.can_redo(),
            label,
            emitted_op_ids,
        }))
    }

    /// Atomically redoes the most recently undone transaction in forward command order.
    ///
    /// On error, `doc`, the transaction, and all pre-existing arena slots remain completely
    /// unchanged.
    pub fn redo(&mut self, doc: &mut InMemoryDocument) -> Result<Option<UndoEvent>, DocError> {
        if self.active_tx.is_some() {
            return Err(invalid_input(
                "cannot redo while an uncommitted transaction is active",
            ));
        }

        let Some(mut tx) = self.history.pop_redo() else {
            return Ok(None);
        };

        let dirty_rect_pt =
            match apply_commands_forward_atomic(doc, &mut self.arena, &mut tx.commands) {
                Ok(rect) => rect,
                Err(err) => {
                    self.history.push_redo(tx);
                    return Err(err);
                }
            };

        tx.recompute_arena_bytes();
        let affected_pages = tx.affected_pages();
        let emitted_op_ids = tx.emitted_op_ids();
        let label = tx.label;

        self.history.push_undo_restored(tx, &mut self.arena);

        Ok(Some(UndoEvent {
            affected_pages,
            dirty_rect_pt,
            can_undo: self.can_undo(),
            can_redo: self.can_redo(),
            label,
            emitted_op_ids,
        }))
    }

    /// Clears all committed undo/redo history and reclaims every arena slot.
    ///
    /// Fails if an uncommitted transaction is currently active.
    pub fn clear_history(&mut self) -> Result<(), DocError> {
        if self.active_tx.is_some() {
            return Err(invalid_input(
                "cannot clear_history while an uncommitted transaction is active",
            ));
        }
        self.history.clear_all(&mut self.arena);
        Ok(())
    }

    /// Returns total live memory tracked by the engine: live compressed bytes in `arena` plus
    /// metadata bytes of committed undo/redo transactions and any active transaction.
    #[must_use]
    pub fn current_memory_bytes(&self) -> usize {
        let active_meta = self
            .active_tx
            .as_ref()
            .map_or(0, UndoTransaction::estimated_metadata_bytes);
        self.history
            .current_memory_bytes(&self.arena)
            .saturating_add(active_meta)
    }

    /// Returns `true` when at least one committed transaction can be undone.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    /// Returns `true` when at least one undone transaction can be redone.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Returns the number of committed transactions currently in the undo ring.
    #[must_use]
    pub fn undo_depth(&self) -> usize {
        self.history.undo_depth()
    }

    /// Returns the number of undone transactions currently on the redo stack.
    #[must_use]
    pub fn redo_depth(&self) -> usize {
        self.history.redo_depth()
    }

    // -----------------------------------------------------------------------
    // Ergonomic execute + record helpers for all 13 UndoCommand variants
    // -----------------------------------------------------------------------

    /// 1. Appends `stroke` to `(page_id, layer_id)` and records [`UndoCommand::AddStroke`].
    pub fn record_add_stroke(
        &mut self,
        doc: &mut InMemoryDocument,
        op_id: OpId,
        page_id: &str,
        layer_id: &str,
        stroke: InMemoryStroke,
    ) -> Result<(), DocError> {
        self.ensure_active_tx()?;
        let page = doc
            .page_mut(page_id)
            .ok_or_else(|| DocError::MissingPage(page_id.to_string()))?;
        let layer = page
            .layer_mut(layer_id)
            .ok_or_else(|| malformed_page(page_id, format!("layer '{layer_id}' not found")))?;
        if layer
            .strokes
            .iter()
            .any(|s| s.stroke_id == stroke.stroke_id)
        {
            return Err(malformed_page(
                page_id,
                format!(
                    "stroke '{}' already exists on layer '{layer_id}'",
                    stroke.stroke_id
                ),
            ));
        }
        let z_index = u32::try_from(layer.strokes.len())
            .map_err(|_| malformed_page(page_id, "layer stroke count exceeds u32::MAX"))?;
        let stroke_id = stroke.stroke_id.clone();
        let dirty = stroke.bounding_box_pt();
        layer.strokes.push(stroke);
        page.sync_metadata();

        self.active_dirty_rect = union_dirty_rect(self.active_dirty_rect, dirty);
        self.push_command(UndoCommand::AddStroke {
            op_id,
            page_id: page_id.to_string(),
            layer_id: layer_id.to_string(),
            stroke_id,
            z_index,
            payload: None,
        })
    }

    /// 2. Removes `stroke_ids` from `(page_id, layer_id)`, stores them losslessly in the arena,
    ///    and records [`UndoCommand::EraseStrokes`].
    pub fn record_erase_strokes(
        &mut self,
        doc: &mut InMemoryDocument,
        op_id: OpId,
        page_id: &str,
        layer_id: &str,
        stroke_ids: &[StrokeId],
    ) -> Result<(), DocError> {
        self.ensure_active_tx()?;
        if stroke_ids.is_empty() {
            return Err(invalid_input(
                "record_erase_strokes requires >= 1 stroke_id",
            ));
        }

        let mut seen = HashSet::with_capacity(stroke_ids.len());
        let mut located: Vec<(usize, InMemoryStroke)> = Vec::with_capacity(stroke_ids.len());
        {
            let page = doc
                .page(page_id)
                .ok_or_else(|| DocError::MissingPage(page_id.to_string()))?;
            let layer = page
                .layer(layer_id)
                .ok_or_else(|| malformed_page(page_id, format!("layer '{layer_id}' not found")))?;
            for sid in stroke_ids {
                if !seen.insert(sid.as_str()) {
                    return Err(malformed_page(
                        page_id,
                        format!("duplicate stroke_id '{sid}' in record_erase_strokes"),
                    ));
                }
                let pos = layer
                    .strokes
                    .iter()
                    .position(|s| s.stroke_id == *sid)
                    .ok_or_else(|| {
                        malformed_page(
                            page_id,
                            format!("stroke '{sid}' not found on layer '{layer_id}'"),
                        )
                    })?;
                if let Some(stroke) = layer.strokes.get(pos) {
                    located.push((pos, stroke.clone()));
                }
            }
        }

        let mut erased: Vec<(StrokeId, u32, ArenaSlotId)> = Vec::with_capacity(located.len());
        let mut dirty = None;
        for (pos, stroke) in &located {
            let z = u32::try_from(*pos)
                .map_err(|_| malformed_page(page_id, "stroke z_index exceeds u32::MAX"))?;
            match self
                .arena
                .store_strokes_lossless(&[(stroke.stroke_id.clone(), stroke.record.clone())])
            {
                Ok(slot) => {
                    dirty = union_dirty_rect(dirty, stroke.bounding_box_pt());
                    erased.push((stroke.stroke_id.clone(), z, slot));
                }
                Err(err) => {
                    for (_, _, slot) in erased {
                        self.arena.free(slot);
                    }
                    return Err(err);
                }
            }
        }

        let page = doc
            .page_mut(page_id)
            .ok_or_else(|| DocError::MissingPage(page_id.to_string()))?;
        let layer = page
            .layer_mut(layer_id)
            .ok_or_else(|| malformed_page(page_id, format!("layer '{layer_id}' not found")))?;
        let mut remove_indices: Vec<usize> = located.iter().map(|(pos, _)| *pos).collect();
        remove_indices.sort_unstable_by(|a, b| b.cmp(a));
        for idx in remove_indices {
            layer.strokes.remove(idx);
        }
        page.sync_metadata();

        self.active_dirty_rect = union_dirty_rect(self.active_dirty_rect, dirty);
        self.push_command(UndoCommand::EraseStrokes {
            op_id,
            page_id: page_id.to_string(),
            layer_id: layer_id.to_string(),
            erased,
        })
    }

    /// 3. Replaces `original_id` with `0..K` `replacements` at its exact `z_index` and records
    ///    [`UndoCommand::SplitStrokeByEraser`].
    pub fn record_split_stroke_by_eraser(
        &mut self,
        doc: &mut InMemoryDocument,
        op_id: OpId,
        page_id: &str,
        layer_id: &str,
        original_id: &str,
        replacements: Vec<InMemoryStroke>,
    ) -> Result<(), DocError> {
        self.ensure_active_tx()?;

        let (orig_pos, orig_stroke) = {
            let page = doc
                .page(page_id)
                .ok_or_else(|| DocError::MissingPage(page_id.to_string()))?;
            let layer = page
                .layer(layer_id)
                .ok_or_else(|| malformed_page(page_id, format!("layer '{layer_id}' not found")))?;
            let pos = layer
                .strokes
                .iter()
                .position(|s| s.stroke_id == original_id)
                .ok_or_else(|| {
                    malformed_page(
                        page_id,
                        format!("stroke '{original_id}' not found on layer '{layer_id}'"),
                    )
                })?;

            let mut seen_repl = HashSet::with_capacity(replacements.len());
            for repl in &replacements {
                if !seen_repl.insert(repl.stroke_id.as_str()) {
                    return Err(malformed_page(
                        page_id,
                        format!("duplicate replacement stroke_id '{}'", repl.stroke_id),
                    ));
                }
                if repl.stroke_id != original_id
                    && layer.strokes.iter().any(|s| s.stroke_id == repl.stroke_id)
                {
                    return Err(malformed_page(
                        page_id,
                        format!("replacement stroke_id '{}' already exists", repl.stroke_id),
                    ));
                }
            }

            let Some(orig) = layer.strokes.get(pos) else {
                return Err(malformed_page(page_id, "original stroke vanished"));
            };
            (pos, orig.clone())
        };

        let original_z_index = u32::try_from(orig_pos)
            .map_err(|_| malformed_page(page_id, "original_z_index exceeds u32::MAX"))?;
        let original_payload = self.arena.store_strokes_lossless(&[(
            orig_stroke.stroke_id.clone(),
            orig_stroke.record.clone(),
        )])?;

        let mut dirty = orig_stroke.bounding_box_pt();
        let replacement_ids: Vec<StrokeId> = replacements
            .iter()
            .map(|r| {
                dirty = union_dirty_rect(dirty, r.bounding_box_pt());
                r.stroke_id.clone()
            })
            .collect();

        let page = doc
            .page_mut(page_id)
            .ok_or_else(|| DocError::MissingPage(page_id.to_string()))?;
        let layer = page
            .layer_mut(layer_id)
            .ok_or_else(|| malformed_page(page_id, format!("layer '{layer_id}' not found")))?;
        layer.strokes.remove(orig_pos);
        layer.strokes.splice(orig_pos..orig_pos, replacements);
        page.sync_metadata();

        self.active_dirty_rect = union_dirty_rect(self.active_dirty_rect, dirty);
        self.push_command(UndoCommand::SplitStrokeByEraser {
            op_id,
            page_id: page_id.to_string(),
            layer_id: layer_id.to_string(),
            original_id: original_id.to_string(),
            original_z_index,
            original_payload,
            replacement_ids,
            replacement_payloads: None,
        })
    }

    /// 4. Applies `matrix` to `stroke_ids`, stores lossless `before_snapshot` and `after_snapshot`
    ///    for `0.0 pt` drift, and records [`UndoCommand::TransformStrokes`].
    pub fn record_transform_strokes(
        &mut self,
        doc: &mut InMemoryDocument,
        op_id: OpId,
        page_id: &str,
        layer_id: &str,
        stroke_ids: &[StrokeId],
        matrix: Affine2D,
    ) -> Result<(), DocError> {
        self.ensure_active_tx()?;
        if stroke_ids.is_empty() {
            return Err(invalid_input(
                "record_transform_strokes requires >= 1 stroke_id",
            ));
        }

        let mut seen = HashSet::with_capacity(stroke_ids.len());
        let mut before_pairs: Vec<(StrokeId, crate::codec::StrokeRecord)> =
            Vec::with_capacity(stroke_ids.len());
        let mut after_pairs: Vec<(StrokeId, crate::codec::StrokeRecord)> =
            Vec::with_capacity(stroke_ids.len());
        let mut dirty = None;

        {
            let page = doc
                .page(page_id)
                .ok_or_else(|| DocError::MissingPage(page_id.to_string()))?;
            let layer = page
                .layer(layer_id)
                .ok_or_else(|| malformed_page(page_id, format!("layer '{layer_id}' not found")))?;

            for sid in stroke_ids {
                if !seen.insert(sid.as_str()) {
                    return Err(malformed_page(
                        page_id,
                        format!("duplicate stroke_id '{sid}' in record_transform_strokes"),
                    ));
                }
                let stroke = layer
                    .strokes
                    .iter()
                    .find(|s| s.stroke_id == *sid)
                    .ok_or_else(|| {
                        malformed_page(
                            page_id,
                            format!("stroke '{sid}' not found on layer '{layer_id}'"),
                        )
                    })?;
                dirty = union_dirty_rect(dirty, stroke.bounding_box_pt());
                before_pairs.push((stroke.stroke_id.clone(), stroke.record.clone()));

                let mut transformed = stroke.clone();
                apply_affine_to_stroke(&mut transformed.record, matrix);
                dirty = union_dirty_rect(dirty, transformed.bounding_box_pt());
                after_pairs.push((transformed.stroke_id, transformed.record));
            }
        }

        let before_snapshot = self.arena.store_strokes_lossless(&before_pairs)?;
        let after_snapshot = match self.arena.store_strokes_lossless(&after_pairs) {
            Ok(slot) => slot,
            Err(err) => {
                self.arena.free(before_snapshot);
                return Err(err);
            }
        };

        let page = doc
            .page_mut(page_id)
            .ok_or_else(|| DocError::MissingPage(page_id.to_string()))?;
        let layer = page
            .layer_mut(layer_id)
            .ok_or_else(|| malformed_page(page_id, format!("layer '{layer_id}' not found")))?;
        for (sid, transformed_rec) in after_pairs {
            if let Some(stroke) = layer.strokes.iter_mut().find(|s| s.stroke_id == sid) {
                stroke.record = transformed_rec;
            }
        }

        self.active_dirty_rect = union_dirty_rect(self.active_dirty_rect, dirty);
        self.push_command(UndoCommand::TransformStrokes {
            op_id,
            page_id: page_id.to_string(),
            layer_id: layer_id.to_string(),
            stroke_ids: stroke_ids.to_vec(),
            before_snapshot,
            after_snapshot,
            matrix,
        })
    }

    /// 5. Updates `(color_rgba8, base_width_pt)` for each `(stroke_id, new_rgba8, new_base_width)`
    ///    and records [`UndoCommand::RecolorStrokes`].
    pub fn record_recolor_strokes(
        &mut self,
        doc: &mut InMemoryDocument,
        op_id: OpId,
        page_id: &str,
        layer_id: &str,
        updates: &[(StrokeId, u32, f32)],
    ) -> Result<(), DocError> {
        self.ensure_active_tx()?;
        if updates.is_empty() {
            return Err(invalid_input("record_recolor_strokes requires >= 1 update"));
        }

        let page = doc
            .page_mut(page_id)
            .ok_or_else(|| DocError::MissingPage(page_id.to_string()))?;
        let layer = page
            .layer_mut(layer_id)
            .ok_or_else(|| malformed_page(page_id, format!("layer '{layer_id}' not found")))?;

        let mut seen = HashSet::with_capacity(updates.len());
        let mut staged: Vec<(usize, crate::codec::StrokeRecord)> =
            Vec::with_capacity(updates.len());
        let mut changes = Vec::with_capacity(updates.len());
        for &(ref sid, new_rgba, new_w) in updates {
            if !seen.insert(sid.as_str()) {
                return Err(malformed_page(
                    page_id,
                    format!("duplicate stroke_id '{sid}' in record_recolor_strokes"),
                ));
            }
            let pos = layer
                .strokes
                .iter()
                .position(|s| s.stroke_id == *sid)
                .ok_or_else(|| {
                    malformed_page(
                        page_id,
                        format!("stroke '{sid}' not found on layer '{layer_id}'"),
                    )
                })?;
            let Some(stroke) = layer.strokes.get(pos) else {
                return Err(malformed_page(page_id, "stroke vanished during recolor"));
            };
            let mut updated_record = stroke.record.clone();
            updated_record.set_color_and_width(new_rgba, new_w)?;
            changes.push((
                sid.clone(),
                stroke.record.color_rgba8,
                new_rgba,
                stroke.record.base_width_pt,
                new_w,
                stroke.record.brush_blob,
            ));
            staged.push((pos, updated_record));
        }

        let mut dirty = None;
        for (pos, updated_record) in staged {
            if let Some(stroke) = layer.strokes.get_mut(pos) {
                dirty = union_dirty_rect(dirty, stroke.bounding_box_pt());
                stroke.record = updated_record;
                dirty = union_dirty_rect(dirty, stroke.bounding_box_pt());
            }
        }

        self.active_dirty_rect = union_dirty_rect(self.active_dirty_rect, dirty);
        self.push_command(UndoCommand::RecolorStrokes {
            op_id,
            page_id: page_id.to_string(),
            layer_id: layer_id.to_string(),
            changes,
        })
    }

    /// 6. Inserts a new empty layer at `insert_index` and records [`UndoCommand::AddLayer`].
    pub fn record_add_layer(
        &mut self,
        doc: &mut InMemoryDocument,
        op_id: OpId,
        page_id: &str,
        mut layer_meta: LayerRecord,
        insert_index: usize,
    ) -> Result<(), DocError> {
        self.ensure_active_tx()?;
        let page = doc
            .page_mut(page_id)
            .ok_or_else(|| DocError::MissingPage(page_id.to_string()))?;
        if page.layers.iter().any(|l| l.meta.id == layer_meta.id) {
            return Err(malformed_page(
                page_id,
                format!("layer '{}' already exists", layer_meta.id),
            ));
        }
        if insert_index > page.layers.len() {
            return Err(malformed_page(
                page_id,
                format!(
                    "insert_index {insert_index} out of bounds for len {}",
                    page.layers.len()
                ),
            ));
        }

        layer_meta.stroke_count = 0;
        page.layers
            .insert(insert_index, InMemoryLayer::new(layer_meta.clone()));
        page.sync_metadata();

        self.push_command(UndoCommand::AddLayer {
            op_id,
            page_id: page_id.to_string(),
            layer_meta,
            insert_index,
        })
    }

    /// 7. Deletes `layer_id`, saves all of its strokes losslessly in the arena, and records
    ///    [`UndoCommand::DeleteLayer`].
    pub fn record_delete_layer(
        &mut self,
        doc: &mut InMemoryDocument,
        op_id: OpId,
        page_id: &str,
        layer_id: &str,
    ) -> Result<(), DocError> {
        self.ensure_active_tx()?;
        let (original_index, layer_meta, stroke_pairs, dirty) = {
            let page = doc
                .page(page_id)
                .ok_or_else(|| DocError::MissingPage(page_id.to_string()))?;
            let pos = page
                .layers
                .iter()
                .position(|l| l.meta.id == layer_id)
                .ok_or_else(|| malformed_page(page_id, format!("layer '{layer_id}' not found")))?;
            let Some(layer) = page.layers.get(pos) else {
                return Err(malformed_page(page_id, "layer vanished"));
            };
            let pairs: Vec<(StrokeId, crate::codec::StrokeRecord)> = layer
                .strokes
                .iter()
                .map(|s| (s.stroke_id.clone(), s.record.clone()))
                .collect();
            (pos, layer.meta.clone(), pairs, layer.bounding_box_pt())
        };

        let strokes_payload = self.arena.store_strokes_lossless(&stroke_pairs)?;

        let page = doc
            .page_mut(page_id)
            .ok_or_else(|| DocError::MissingPage(page_id.to_string()))?;
        page.layers.remove(original_index);
        page.sync_metadata();

        self.active_dirty_rect = union_dirty_rect(self.active_dirty_rect, dirty);
        self.push_command(UndoCommand::DeleteLayer {
            op_id,
            page_id: page_id.to_string(),
            layer_meta,
            original_index,
            strokes_payload,
        })
    }

    /// 8. Moves a layer from `from_index` to `to_index` and records [`UndoCommand::ReorderLayer`].
    pub fn record_reorder_layer(
        &mut self,
        doc: &mut InMemoryDocument,
        op_id: OpId,
        page_id: &str,
        from_index: usize,
        to_index: usize,
    ) -> Result<(), DocError> {
        self.ensure_active_tx()?;
        let page = doc
            .page_mut(page_id)
            .ok_or_else(|| DocError::MissingPage(page_id.to_string()))?;
        let len = page.layers.len();
        if from_index >= len || to_index >= len {
            return Err(malformed_page(
                page_id,
                format!(
                    "ReorderLayer indices ({from_index} -> {to_index}) out of bounds for len {len}"
                ),
            ));
        }

        let layer = page.layers.remove(from_index);
        let layer_id = layer.meta.id.clone();
        let dirty = layer.bounding_box_pt();
        page.layers.insert(to_index, layer);
        page.sync_metadata();

        self.active_dirty_rect = union_dirty_rect(self.active_dirty_rect, dirty);
        self.push_command(UndoCommand::ReorderLayer {
            op_id,
            page_id: page_id.to_string(),
            layer_id,
            from_index,
            to_index,
        })
    }

    /// 9. Losslessly merges `source_layer_id` into `target_layer_id` and records
    ///    [`UndoCommand::MergeLayers`].
    pub fn record_merge_layers(
        &mut self,
        doc: &mut InMemoryDocument,
        op_id: OpId,
        page_id: &str,
        source_layer_id: &str,
        target_layer_id: &str,
    ) -> Result<(), DocError> {
        self.ensure_active_tx()?;
        if source_layer_id == target_layer_id {
            return Err(malformed_page(page_id, "cannot merge a layer into itself"));
        }

        let page = doc
            .page_mut(page_id)
            .ok_or_else(|| DocError::MissingPage(page_id.to_string()))?;
        let source_original_index = page
            .layers
            .iter()
            .position(|l| l.meta.id == source_layer_id)
            .ok_or_else(|| {
                malformed_page(
                    page_id,
                    format!("source layer '{source_layer_id}' not found"),
                )
            })?;
        if !page.layers.iter().any(|l| l.meta.id == target_layer_id) {
            return Err(malformed_page(
                page_id,
                format!("target layer '{target_layer_id}' not found"),
            ));
        }

        let source = page.layers.remove(source_original_index);
        let source_layer = source.meta.clone();
        let moved_stroke_ids: Vec<StrokeId> =
            source.strokes.iter().map(|s| s.stroke_id.clone()).collect();
        let dirty = source.bounding_box_pt();

        let target = page
            .layer_mut(target_layer_id)
            .ok_or_else(|| malformed_page(page_id, "target layer vanished"))?;
        let target_insert_offset = target.strokes.len();
        target.strokes.extend(source.strokes);
        page.sync_metadata();

        self.active_dirty_rect = union_dirty_rect(self.active_dirty_rect, dirty);
        self.push_command(UndoCommand::MergeLayers {
            op_id,
            page_id: page_id.to_string(),
            source_layer,
            source_original_index,
            target_layer_id: target_layer_id.to_string(),
            moved_stroke_ids,
            target_insert_offset,
        })
    }

    /// 10. Adds `page` into `doc` (sorted by `(order_key, page_id)`) and records
    ///     [`UndoCommand::AddPage`].
    pub fn record_add_page(
        &mut self,
        doc: &mut InMemoryDocument,
        op_id: OpId,
        mut page: InMemoryPage,
    ) -> Result<(), DocError> {
        self.ensure_active_tx()?;
        if doc.page(&page.page_id).is_some() {
            return Err(malformed_page(
                &page.page_id,
                format!("page '{}' already exists", page.page_id),
            ));
        }

        page.sync_metadata();
        let page_id = page.page_id.clone();
        let order_key = page.order_key.clone();
        let dirty = page.bounding_box_pt();

        doc.pages.push(page);
        doc.sort_pages();

        self.active_dirty_rect = union_dirty_rect(self.active_dirty_rect, dirty);
        self.push_command(UndoCommand::AddPage {
            op_id,
            page_id,
            order_key,
            page_snapshot: None,
        })
    }

    /// 11. Deletes `page_id`, stores a lossless full page snapshot in the arena, and records
    ///     [`UndoCommand::DeletePage`].
    pub fn record_delete_page(
        &mut self,
        doc: &mut InMemoryDocument,
        op_id: OpId,
        page_id: &str,
    ) -> Result<(), DocError> {
        self.ensure_active_tx()?;
        let pos = doc
            .pages
            .iter()
            .position(|p| p.page_id == page_id)
            .ok_or_else(|| DocError::MissingPage(page_id.to_string()))?;
        let Some(page_ref) = doc.pages.get(pos) else {
            return Err(DocError::MissingPage(page_id.to_string()));
        };
        let order_key = page_ref.order_key.clone();
        let dirty = page_ref.bounding_box_pt();
        let page_snapshot = store_page_snapshot(&mut self.arena, page_ref)?;

        doc.pages.remove(pos);

        self.active_dirty_rect = union_dirty_rect(self.active_dirty_rect, dirty);
        self.push_command(UndoCommand::DeletePage {
            op_id,
            page_id: page_id.to_string(),
            order_key,
            page_snapshot,
        })
    }

    /// 12. Updates `page_id`'s `LexoRank` `order_key`, re-sorts pages, and records
    ///     [`UndoCommand::ReorderPage`].
    pub fn record_reorder_page(
        &mut self,
        doc: &mut InMemoryDocument,
        op_id: OpId,
        page_id: &str,
        new_order_key: String,
    ) -> Result<(), DocError> {
        self.ensure_active_tx()?;
        let page = doc
            .page_mut(page_id)
            .ok_or_else(|| DocError::MissingPage(page_id.to_string()))?;
        let old_order_key = std::mem::replace(&mut page.order_key, new_order_key.clone());
        doc.sort_pages();

        self.push_command(UndoCommand::ReorderPage {
            op_id,
            page_id: page_id.to_string(),
            old_order_key,
            new_order_key,
        })
    }

    /// 13. Adds, updates (`Some`), or removes (`None`) an attachment on `page_id` and records
    ///     [`UndoCommand::ModifyAttachment`].
    pub fn record_modify_attachment(
        &mut self,
        doc: &mut InMemoryDocument,
        op_id: OpId,
        page_id: &str,
        attachment_id: String,
        new_json: Option<String>,
    ) -> Result<(), DocError> {
        self.ensure_active_tx()?;
        let before_str = {
            let page = doc
                .page(page_id)
                .ok_or_else(|| DocError::MissingPage(page_id.to_string()))?;
            page.attachments.get(&attachment_id).cloned()
        };

        let before_json = match before_str.as_deref() {
            Some(s) => Some(self.arena.store_json_string(s)?),
            None => None,
        };
        let after_json = match new_json.as_deref() {
            Some(s) => match self.arena.store_json_string(s) {
                Ok(slot) => Some(slot),
                Err(err) => {
                    if let Some(slot) = before_json {
                        self.arena.free(slot);
                    }
                    return Err(err);
                }
            },
            None => None,
        };

        let page = doc
            .page_mut(page_id)
            .ok_or_else(|| DocError::MissingPage(page_id.to_string()))?;
        if let Some(json) = new_json {
            page.attachments.insert(attachment_id.clone(), json);
        } else {
            page.attachments.remove(&attachment_id);
        }

        self.push_command(UndoCommand::ModifyAttachment {
            op_id,
            page_id: page_id.to_string(),
            attachment_id,
            before_json,
            after_json,
        })
    }

    fn ensure_active_tx(&self) -> Result<(), DocError> {
        if self.active_tx.is_none() {
            return Err(invalid_input("no active transaction in UndoEngine"));
        }
        Ok(())
    }
}

fn malformed_page(page_id: &str, detail: impl Into<String>) -> DocError {
    DocError::MalformedPage(page_id.to_string(), detail.into())
}

fn invalid_input(msg: &'static str) -> DocError {
    DocError::Io(io::Error::new(io::ErrorKind::InvalidInput, msg))
}
