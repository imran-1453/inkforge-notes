//! Undo transaction container, ergonomic [`TransactionBuilder`], and 350 ms coalescing.

use ink_contracts::{Affine2D, HlcTimestamp, OpId};

use crate::manifest::PageId;

use super::arena::PayloadArena;
use super::command::{TransactionLabel, UndoCommand};

/// Default time window (`350 ms`) for coalescing rapid consecutive transform or recolor edits.
pub const DEFAULT_COALESCE_WINDOW_MS: u64 = 350;

/// Atomic group of reversible [`UndoCommand`]s executed as a single user Undo/Redo step.
#[derive(Debug, Clone, PartialEq)]
pub struct UndoTransaction {
    pub tx_hlc: HlcTimestamp,
    pub label: TransactionLabel,
    pub commands: Vec<UndoCommand>,
    pub total_arena_bytes: usize,
}

impl UndoTransaction {
    /// Creates an empty transaction tagged with `tx_hlc` and `label`.
    #[must_use]
    pub const fn new(tx_hlc: HlcTimestamp, label: TransactionLabel) -> Self {
        Self {
            tx_hlc,
            label,
            commands: Vec::new(),
            total_arena_bytes: 0,
        }
    }

    /// Appends a command to the transaction and updates `total_arena_bytes`.
    pub fn push_command(&mut self, cmd: UndoCommand) {
        self.total_arena_bytes = self.total_arena_bytes.saturating_add(cmd.arena_bytes());
        self.commands.push(cmd);
    }

    /// Returns `true` when the transaction contains no commands.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    /// Returns the number of commands in the transaction.
    #[must_use]
    pub fn len(&self) -> usize {
        self.commands.len()
    }

    /// Recomputes `total_arena_bytes` from all currently referenced command arena slots.
    ///
    /// Call this after Undo/Redo populates or frees optional slots on commands.
    pub fn recompute_arena_bytes(&mut self) -> usize {
        let total = self
            .commands
            .iter()
            .fold(0usize, |acc, cmd| acc.saturating_add(cmd.arena_bytes()));
        self.total_arena_bytes = total;
        total
    }

    /// Returns the estimated heap and struct metadata bytes held by all commands (excluding arena bytes).
    #[must_use]
    pub fn estimated_metadata_bytes(&self) -> usize {
        self.commands.iter().fold(0usize, |acc, cmd| {
            acc.saturating_add(cmd.estimated_metadata_bytes())
        })
    }

    /// Returns `total_arena_bytes` plus the sum of `cmd.estimated_metadata_bytes()`.
    #[must_use]
    pub fn estimated_total_bytes(&self) -> usize {
        self.total_arena_bytes
            .saturating_add(self.estimated_metadata_bytes())
    }

    /// Returns the deduplicated list of affected page IDs, preserving first-seen order.
    #[must_use]
    pub fn affected_pages(&self) -> Vec<PageId> {
        let mut pages: Vec<PageId> = Vec::new();
        for cmd in &self.commands {
            let page_id = cmd.page_id();
            if !pages.iter().any(|existing| existing == page_id) {
                pages.push(page_id.to_owned());
            }
        }
        pages
    }

    /// Collects the causal [`OpId`] of every command in execution order.
    #[must_use]
    pub fn emitted_op_ids(&self) -> Vec<OpId> {
        self.commands.iter().map(UndoCommand::op_id).collect()
    }

    /// Frees every [`PayloadArena`] slot owned by this transaction's commands and zeroes `total_arena_bytes`.
    pub fn free_all_slots(&mut self, arena: &mut PayloadArena) {
        for cmd in &mut self.commands {
            cmd.free_arena_slots(arena);
        }
        self.total_arena_bytes = 0;
    }
}

/// Ergonomic builder around an active, uncommitted [`UndoTransaction`].
#[derive(Debug, Clone, PartialEq)]
pub struct TransactionBuilder {
    tx: UndoTransaction,
}

impl TransactionBuilder {
    /// Starts building a new transaction with `tx_hlc` and `label`.
    #[must_use]
    pub const fn new(tx_hlc: HlcTimestamp, label: TransactionLabel) -> Self {
        Self {
            tx: UndoTransaction::new(tx_hlc, label),
        }
    }

    /// Appends a command to the active transaction.
    pub fn push(&mut self, cmd: UndoCommand) {
        self.tx.push_command(cmd);
    }

    /// Returns the transaction's [`TransactionLabel`].
    #[must_use]
    pub const fn label(&self) -> TransactionLabel {
        self.tx.label
    }

    /// Returns the transaction's [`HlcTimestamp`].
    #[must_use]
    pub const fn tx_hlc(&self) -> HlcTimestamp {
        self.tx.tx_hlc
    }

    /// Returns `true` if no commands have been pushed yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tx.is_empty()
    }

    /// Returns the number of commands currently staged in this builder.
    #[must_use]
    pub fn len(&self) -> usize {
        self.tx.len()
    }

    /// Returns a shared slice of all staged commands.
    #[must_use]
    pub fn commands(&self) -> &[UndoCommand] {
        &self.tx.commands
    }

    /// Returns a mutable reference to the staged command vector.
    pub fn commands_mut(&mut self) -> &mut Vec<UndoCommand> {
        &mut self.tx.commands
    }

    /// Returns estimated metadata bytes for commands currently staged in this builder.
    #[must_use]
    pub fn estimated_metadata_bytes(&self) -> usize {
        self.tx.estimated_metadata_bytes()
    }

    /// Recomputes `total_arena_bytes` and finishes into a committed-ready [`UndoTransaction`].
    #[must_use]
    pub fn finish(mut self) -> UndoTransaction {
        self.tx.recompute_arena_bytes();
        self.tx
    }

    /// Consumes the builder and returns the inner [`UndoTransaction`] as-is.
    #[must_use]
    pub fn into_inner(self) -> UndoTransaction {
        self.tx
    }
}

/// Composes two 2x3 affine matrices (`outer * inner`), applying `inner` first and then `outer`.
///
/// For point `(x, y)` transformed via `(a*x + b*y + tx, c*x + d*y + ty)`:
/// `apply(compose_affine(outer, inner), p) == apply(outer, apply(inner, p))`.
#[must_use]
pub fn compose_affine(outer: Affine2D, inner: Affine2D) -> Affine2D {
    Affine2D {
        a: outer.a * inner.a + outer.b * inner.c,
        b: outer.a * inner.b + outer.b * inner.d,
        c: outer.c * inner.a + outer.d * inner.c,
        d: outer.c * inner.b + outer.d * inner.d,
        tx: outer.a * inner.tx + outer.b * inner.ty + outer.tx,
        ty: outer.c * inner.tx + outer.d * inner.ty + outer.ty,
    }
}

/// Returns `true` when `next` can be coalesced into `prev` within `window_ms`.
///
/// Only single-command [`TransactionLabel::TransformSelection`] (`TransformStrokes`) and
/// [`TransactionLabel::RecolorSelection`] (`RecolorStrokes`) edits from the same replica targeting
/// the exact same page, layer, and ordered stroke IDs within `window_ms` are coalescable.
/// All other labels (`DrawStroke`, `EraseSweep`, `LayerEdit`, `PageEdit`, `AttachmentEdit`,
/// `BatchComposite`) never auto-coalesce across separate committed transactions.
#[must_use]
pub fn can_coalesce(prev: &UndoTransaction, next: &UndoTransaction, window_ms: u64) -> bool {
    if prev.label != next.label || prev.tx_hlc.replica_id != next.tx_hlc.replica_id {
        return false;
    }

    let Some(elapsed_ms) = next.tx_hlc.wall_ms.checked_sub(prev.tx_hlc.wall_ms) else {
        return false;
    };
    if elapsed_ms > window_ms {
        return false;
    }

    let ([prev_cmd], [next_cmd]) = (prev.commands.as_slice(), next.commands.as_slice()) else {
        return false;
    };

    match (prev.label, prev_cmd, next_cmd) {
        (
            TransactionLabel::TransformSelection,
            UndoCommand::TransformStrokes {
                page_id: p1,
                layer_id: l1,
                stroke_ids: s1,
                ..
            },
            UndoCommand::TransformStrokes {
                page_id: p2,
                layer_id: l2,
                stroke_ids: s2,
                ..
            },
        ) => p1 == p2 && l1 == l2 && s1 == s2,
        (
            TransactionLabel::RecolorSelection,
            UndoCommand::RecolorStrokes {
                page_id: p1,
                layer_id: l1,
                changes: c1,
                ..
            },
            UndoCommand::RecolorStrokes {
                page_id: p2,
                layer_id: l2,
                changes: c2,
                ..
            },
        ) => {
            p1 == p2
                && l1 == l2
                && c1.len() == c2.len()
                && c1.iter().zip(c2.iter()).all(|(a, b)| a.0 == b.0)
        }
        _ => false,
    }
}

/// Attempts to merge `next` into `prev` within `window_ms`, freeing superseded [`PayloadArena`] slots.
///
/// Returns `Ok(())` if coalescing succeeded with zero slot leaks, or `Err(next)` unchanged if the
/// two transactions cannot be coalesced.
pub fn coalesce_into(
    prev: &mut UndoTransaction,
    mut next: UndoTransaction,
    arena: &mut PayloadArena,
    window_ms: u64,
) -> Result<(), UndoTransaction> {
    if !can_coalesce(prev, &next, window_ms) {
        return Err(next);
    }

    let (Some(prev_cmd), Some(next_cmd)) = (prev.commands.first_mut(), next.commands.first())
    else {
        return Err(next);
    };

    match (prev_cmd, next_cmd) {
        (
            UndoCommand::TransformStrokes {
                op_id: prev_op_id,
                before_snapshot: prev_before,
                after_snapshot: prev_after,
                matrix: prev_matrix,
                ..
            },
            UndoCommand::TransformStrokes {
                op_id: next_op_id,
                before_snapshot: next_before,
                after_snapshot: next_after,
                matrix: next_matrix,
                ..
            },
        ) => {
            let old_after = *prev_after;
            let superseded_next_before = *next_before;
            let kept_before = *prev_before;
            let kept_after = *next_after;

            *prev_op_id = *next_op_id;
            *prev_after = kept_after;
            *prev_matrix = compose_affine(*next_matrix, *prev_matrix);

            if old_after != kept_before && old_after != kept_after {
                arena.free(old_after);
            }
            if superseded_next_before != kept_before
                && superseded_next_before != kept_after
                && superseded_next_before != old_after
            {
                arena.free(superseded_next_before);
            }

            prev.tx_hlc = next.tx_hlc;
            prev.recompute_arena_bytes();
            next.commands.clear();
            next.total_arena_bytes = 0;
            Ok(())
        }
        (
            UndoCommand::RecolorStrokes {
                op_id: prev_op_id,
                changes: prev_changes,
                ..
            },
            UndoCommand::RecolorStrokes {
                op_id: next_op_id,
                changes: next_changes,
                ..
            },
        ) => {
            *prev_op_id = *next_op_id;
            for (prev_entry, next_entry) in prev_changes.iter_mut().zip(next_changes.iter()) {
                // Keep prev's original old_rgba (.1), old_base_width (.3), and old_brush_blob (.5);
                // advance only new_rgba (.2) and new_base_width (.4).
                prev_entry.2 = next_entry.2;
                prev_entry.4 = next_entry.4;
            }

            prev.tx_hlc = next.tx_hlc;
            prev.recompute_arena_bytes();
            next.commands.clear();
            next.total_arena_bytes = 0;
            Ok(())
        }
        _ => Err(next),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hlc(wall_ms: u64, replica_id: u64) -> HlcTimestamp {
        HlcTimestamp {
            wall_ms,
            logical: 0,
            replica_id,
        }
    }

    fn op(wall_ms: u64, seq: u64) -> OpId {
        OpId {
            timestamp: hlc(wall_ms, 1),
            actor_id: 7,
            seq,
        }
    }

    fn apply_point(m: Affine2D, x: f32, y: f32) -> (f32, f32) {
        (m.a * x + m.b * y + m.tx, m.c * x + m.d * y + m.ty)
    }

    #[test]
    fn compose_affine_matches_sequential_application() {
        let inner = Affine2D {
            a: 2.0,
            b: 0.0,
            c: 0.0,
            d: 3.0,
            tx: 10.0,
            ty: -4.0,
        };
        let outer = Affine2D {
            a: 0.0,
            b: -1.0,
            c: 1.0,
            d: 0.0,
            tx: 5.0,
            ty: 7.0,
        };
        let composed = compose_affine(outer, inner);

        let (x1, y1) = apply_point(inner, 3.5, -2.25);
        let (expected_x, expected_y) = apply_point(outer, x1, y1);
        let (actual_x, actual_y) = apply_point(composed, 3.5, -2.25);

        assert!((actual_x - expected_x).abs() < 1e-5);
        assert!((actual_y - expected_y).abs() < 1e-5);
    }

    #[test]
    fn builder_and_transaction_helpers_track_pages_ops_and_bytes() {
        let mut arena = PayloadArena::new();
        let slot = arena
            .alloc_zstd(b"stroke-payload-for-test")
            .expect("alloc slot");

        let mut builder = TransactionBuilder::new(hlc(1000, 1), TransactionLabel::BatchComposite);
        assert!(builder.is_empty());
        assert_eq!(builder.label(), TransactionLabel::BatchComposite);
        assert_eq!(builder.tx_hlc(), hlc(1000, 1));

        builder.push(UndoCommand::AddStroke {
            op_id: op(1000, 1),
            page_id: "p2".to_string(),
            layer_id: "l1".to_string(),
            stroke_id: "s1".to_string(),
            z_index: 0,
            payload: Some(slot),
        });
        builder.push(UndoCommand::ReorderPage {
            op_id: op(1000, 2),
            page_id: "p1".to_string(),
            old_order_key: "a0".to_string(),
            new_order_key: "a2".to_string(),
        });
        builder.push(UndoCommand::ReorderLayer {
            op_id: op(1000, 3),
            page_id: "p2".to_string(),
            layer_id: "l1".to_string(),
            from_index: 0,
            to_index: 1,
        });

        assert_eq!(builder.commands().len(), 3);
        let mut tx = builder.finish();
        assert!(!tx.is_empty());
        assert_eq!(tx.total_arena_bytes, slot.byte_len as usize);
        assert_eq!(
            tx.affected_pages(),
            vec!["p2".to_string(), "p1".to_string()]
        );
        assert_eq!(
            tx.emitted_op_ids(),
            vec![op(1000, 1), op(1000, 2), op(1000, 3)]
        );
        assert!(tx.estimated_total_bytes() > tx.total_arena_bytes);

        tx.free_all_slots(&mut arena);
        assert_eq!(tx.total_arena_bytes, 0);
        assert_eq!(arena.live_slot_count(), 0);
        assert_eq!(arena.live_bytes(), 0);
    }

    #[test]
    fn coalesce_transform_within_window_frees_superseded_slots_and_composes_matrix() {
        let mut arena = PayloadArena::new();
        let s0 = arena.alloc_zstd(b"before-0").expect("s0");
        let s1 = arena.alloc_zstd(b"after-1").expect("s1");
        let s1_copy = arena.alloc_zstd(b"before-2").expect("s1_copy");
        let s2 = arena.alloc_zstd(b"after-2").expect("s2");

        let mut prev = UndoTransaction::new(hlc(1000, 42), TransactionLabel::TransformSelection);
        prev.push_command(UndoCommand::TransformStrokes {
            op_id: op(1000, 1),
            page_id: "p1".to_string(),
            layer_id: "l1".to_string(),
            stroke_ids: vec!["s1".to_string(), "s2".to_string()],
            before_snapshot: s0,
            after_snapshot: s1,
            matrix: Affine2D {
                a: 1.0,
                b: 0.0,
                c: 0.0,
                d: 1.0,
                tx: 10.0,
                ty: 0.0,
            },
        });

        let mut next = UndoTransaction::new(hlc(1350, 42), TransactionLabel::TransformSelection);
        next.push_command(UndoCommand::TransformStrokes {
            op_id: op(1350, 2),
            page_id: "p1".to_string(),
            layer_id: "l1".to_string(),
            stroke_ids: vec!["s1".to_string(), "s2".to_string()],
            before_snapshot: s1_copy,
            after_snapshot: s2,
            matrix: Affine2D {
                a: 2.0,
                b: 0.0,
                c: 0.0,
                d: 2.0,
                tx: 3.0,
                ty: -5.0,
            },
        });

        assert!(can_coalesce(&prev, &next, DEFAULT_COALESCE_WINDOW_MS));
        assert!(coalesce_into(&mut prev, next, &mut arena, DEFAULT_COALESCE_WINDOW_MS).is_ok());

        assert_eq!(prev.tx_hlc, hlc(1350, 42));
        assert_eq!(arena.live_slot_count(), 2);
        assert!(arena.get_raw(s0).is_some());
        assert!(arena.get_raw(s2).is_some());
        assert!(arena.get_raw(s1).is_none());
        assert!(arena.get_raw(s1_copy).is_none());
        assert_eq!(prev.total_arena_bytes, (s0.byte_len + s2.byte_len) as usize);

        match &prev.commands[0] {
            UndoCommand::TransformStrokes {
                op_id,
                before_snapshot,
                after_snapshot,
                matrix,
                ..
            } => {
                assert_eq!(*op_id, op(1350, 2));
                assert_eq!(*before_snapshot, s0);
                assert_eq!(*after_snapshot, s2);
                assert_eq!(matrix.a.to_bits(), 2.0_f32.to_bits());
                assert_eq!(matrix.d.to_bits(), 2.0_f32.to_bits());
                assert_eq!(matrix.tx.to_bits(), 23.0_f32.to_bits());
                assert_eq!(matrix.ty.to_bits(), (-5.0_f32).to_bits());
            }
            other => panic!("unexpected command variant: {other:?}"),
        }
    }

    #[test]
    fn coalesce_recolor_keeps_original_old_and_takes_latest_new() {
        let mut arena = PayloadArena::new();
        let orig_blob_1 = [0x11u8; ink_contracts::BRUSH_BLOB_V1_LEN];
        let mid_blob_1 = [0x22u8; ink_contracts::BRUSH_BLOB_V1_LEN];
        let mut prev = UndoTransaction::new(hlc(5000, 9), TransactionLabel::RecolorSelection);
        prev.push_command(UndoCommand::RecolorStrokes {
            op_id: op(5000, 1),
            page_id: "p1".to_string(),
            layer_id: "l1".to_string(),
            changes: vec![
                (
                    "s1".to_string(),
                    0xFF00_0001,
                    0xFF00_0002,
                    2.0,
                    3.0,
                    Some(orig_blob_1),
                ),
                ("s2".to_string(), 0xFF00_0003, 0xFF00_0004, 1.5, 2.5, None),
            ],
        });

        let mut next = UndoTransaction::new(hlc(5200, 9), TransactionLabel::RecolorSelection);
        next.push_command(UndoCommand::RecolorStrokes {
            op_id: op(5200, 2),
            page_id: "p1".to_string(),
            layer_id: "l1".to_string(),
            changes: vec![
                (
                    "s1".to_string(),
                    0xFF00_0002,
                    0xFF00_0009,
                    3.0,
                    5.0,
                    Some(mid_blob_1),
                ),
                ("s2".to_string(), 0xFF00_0004, 0xFF00_000A, 2.5, 4.0, None),
            ],
        });

        assert!(coalesce_into(&mut prev, next, &mut arena, DEFAULT_COALESCE_WINDOW_MS).is_ok());

        match &prev.commands[0] {
            UndoCommand::RecolorStrokes { changes, .. } => {
                assert_eq!(
                    changes.as_slice(),
                    &[
                        (
                            "s1".to_string(),
                            0xFF00_0001,
                            0xFF00_0009,
                            2.0,
                            5.0,
                            Some(orig_blob_1)
                        ),
                        ("s2".to_string(), 0xFF00_0003, 0xFF00_000A, 1.5, 4.0, None),
                    ]
                );
            }
            other => panic!("unexpected command variant: {other:?}"),
        }
    }

    #[test]
    fn coalesce_rejects_outside_window_different_replica_or_non_coalescable_labels() {
        let mut arena = PayloadArena::new();
        let make_recolor = |wall_ms: u64, replica: u64, strokes: &[&str]| {
            let mut tx =
                UndoTransaction::new(hlc(wall_ms, replica), TransactionLabel::RecolorSelection);
            tx.push_command(UndoCommand::RecolorStrokes {
                op_id: op(wall_ms, 1),
                page_id: "p1".to_string(),
                layer_id: "l1".to_string(),
                changes: strokes
                    .iter()
                    .map(|s| ((*s).to_string(), 1, 2, 1.0, 2.0, None))
                    .collect(),
            });
            tx
        };

        let mut prev = make_recolor(1000, 1, &["s1"]);
        // 351 ms > 350 ms window
        let too_late = make_recolor(1351, 1, &["s1"]);
        assert!(!can_coalesce(&prev, &too_late, DEFAULT_COALESCE_WINDOW_MS));
        assert!(
            coalesce_into(&mut prev, too_late, &mut arena, DEFAULT_COALESCE_WINDOW_MS).is_err()
        );

        // Different replica
        let diff_replica = make_recolor(1100, 2, &["s1"]);
        assert!(!can_coalesce(
            &prev,
            &diff_replica,
            DEFAULT_COALESCE_WINDOW_MS
        ));

        // Backwards timestamp
        let backwards = make_recolor(900, 1, &["s1"]);
        assert!(!can_coalesce(&prev, &backwards, DEFAULT_COALESCE_WINDOW_MS));

        // Different stroke selection
        let diff_strokes = make_recolor(1100, 1, &["s2"]);
        assert!(!can_coalesce(
            &prev,
            &diff_strokes,
            DEFAULT_COALESCE_WINDOW_MS
        ));

        // Non-coalescable label (DrawStroke)
        let mut draw_a = UndoTransaction::new(hlc(1000, 1), TransactionLabel::DrawStroke);
        draw_a.push_command(UndoCommand::AddStroke {
            op_id: op(1000, 1),
            page_id: "p1".to_string(),
            layer_id: "l1".to_string(),
            stroke_id: "s1".to_string(),
            z_index: 0,
            payload: None,
        });
        let mut draw_b = UndoTransaction::new(hlc(1050, 1), TransactionLabel::DrawStroke);
        draw_b.push_command(UndoCommand::AddStroke {
            op_id: op(1050, 2),
            page_id: "p1".to_string(),
            layer_id: "l1".to_string(),
            stroke_id: "s2".to_string(),
            z_index: 1,
            payload: None,
        });
        assert!(!can_coalesce(&draw_a, &draw_b, DEFAULT_COALESCE_WINDOW_MS));
    }
}
