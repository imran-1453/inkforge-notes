//! Memory-bounded Undo/Redo transaction ring buffer (`undo_ring: VecDeque`, `redo_stack: Vec`).

use std::collections::VecDeque;

use super::arena::PayloadArena;
use super::command::TransactionLabel;
use super::transaction::{coalesce_into, UndoTransaction, DEFAULT_COALESCE_WINDOW_MS};

/// Default memory budget for Undo/Redo history (`64 MiB`, Spec 05 §4).
pub const DEFAULT_UNDO_BUDGET_BYTES: usize = 64 * 1024 * 1024;

/// Default maximum number of retained undo transactions (`200`, Spec 05 §4).
pub const DEFAULT_MAX_TRANSACTIONS: usize = 200;

/// Single-transaction hard cap reference (`32 MiB`, Spec 05 §4).
///
/// Even when a single giant transaction exceeds `budget_bytes`, eviction always preserves at
/// least the 1 newest undo transaction so the user can always undo their last action.
pub const SINGLE_TX_HARD_CAP_BYTES: usize = 32 * 1024 * 1024;

/// Memory- and depth-bounded ring buffer managing committed Undo and Redo transactions.
#[derive(Debug)]
pub struct UndoHistory {
    undo_ring: VecDeque<UndoTransaction>,
    redo_stack: Vec<UndoTransaction>,
    budget_bytes: usize,
    max_transactions: usize,
    coalesce_window_ms: u64,
}

impl Default for UndoHistory {
    fn default() -> Self {
        Self::new(DEFAULT_UNDO_BUDGET_BYTES, DEFAULT_MAX_TRANSACTIONS)
    }
}

impl UndoHistory {
    /// Creates an empty [`UndoHistory`] with the given byte budget and transaction depth cap.
    ///
    /// `max_transactions` is clamped to at least `1` so the newest committed action is always
    /// undoable.
    #[must_use]
    pub fn new(budget_bytes: usize, max_transactions: usize) -> Self {
        Self {
            undo_ring: VecDeque::new(),
            redo_stack: Vec::new(),
            budget_bytes,
            max_transactions: max_transactions.max(1),
            coalesce_window_ms: DEFAULT_COALESCE_WINDOW_MS,
        }
    }

    /// Configures the time window (`ms`) used for coalescing consecutive transform/recolor edits.
    ///
    /// Setting `window_ms` to `0` disables automatic coalescing.
    pub fn set_coalesce_window_ms(&mut self, window_ms: u64) {
        self.coalesce_window_ms = window_ms;
    }

    /// Returns the configured coalescing window in milliseconds.
    #[must_use]
    pub const fn coalesce_window_ms(&self) -> u64 {
        self.coalesce_window_ms
    }

    /// Commits a new transaction to the Undo history:
    /// 1. Clears `redo_stack` and frees all cleared redo arena slots.
    /// 2. Attempts to coalesce with the latest undo transaction if `coalesce_window_ms > 0`.
    /// 3. Enforces both `budget_bytes` and `max_transactions`, preserving at least 1 newest step.
    pub fn push_committed(&mut self, tx: UndoTransaction, arena: &mut PayloadArena) {
        self.clear_redo(arena);

        if self.coalesce_window_ms > 0 {
            if let Some(prev) = self.undo_ring.back_mut() {
                if let Err(unmerged) = coalesce_into(prev, tx, arena, self.coalesce_window_ms) {
                    self.undo_ring.push_back(unmerged);
                }
            } else {
                self.undo_ring.push_back(tx);
            }
        } else {
            self.undo_ring.push_back(tx);
        }

        let _ = self.enforce_budget(arena);
    }

    /// Pops the most recent transaction from the Undo ring for inverse execution.
    pub fn pop_undo(&mut self) -> Option<UndoTransaction> {
        self.undo_ring.pop_back()
    }

    /// Pushes an undone transaction onto the Redo stack.
    pub fn push_redo(&mut self, tx: UndoTransaction) {
        self.redo_stack.push(tx);
    }

    /// Pops the most recently undone transaction from the Redo stack for forward re-execution.
    pub fn pop_redo(&mut self) -> Option<UndoTransaction> {
        self.redo_stack.pop()
    }

    /// Pushes a transaction back onto the Undo ring (e.g. after Redo) and enforces memory/depth budgets.
    pub fn push_undo_restored(&mut self, tx: UndoTransaction, arena: &mut PayloadArena) {
        self.undo_ring.push_back(tx);
        let _ = self.enforce_budget(arena);
    }

    /// Restores a popped transaction back onto the Undo ring without running budget eviction.
    ///
    /// Used when rolling back a failed `undo()` so unrelated older undo entries and pre-existing
    /// arena slots are never evicted or freed as a side effect of an error.
    pub fn restore_undo_without_eviction(&mut self, tx: UndoTransaction) {
        self.undo_ring.push_back(tx);
    }

    /// Clears all Redo transactions and immediately frees their [`PayloadArena`] slots.
    pub fn clear_redo(&mut self, arena: &mut PayloadArena) {
        for mut tx in self.redo_stack.drain(..) {
            tx.free_all_slots(arena);
        }
    }

    /// Clears both Undo and Redo histories and immediately frees every referenced [`PayloadArena`] slot.
    pub fn clear_all(&mut self, arena: &mut PayloadArena) {
        for mut tx in self.undo_ring.drain(..) {
            tx.free_all_slots(arena);
        }
        self.clear_redo(arena);
    }

    /// Evicts oldest transactions from `undo_ring` and frees their arena slots until both
    /// `budget_bytes` and `max_transactions` are satisfied, always preserving at least 1 newest
    /// transaction.
    ///
    /// Returns the number of evicted transactions.
    pub fn enforce_budget(&mut self, arena: &mut PayloadArena) -> usize {
        let mut evicted_count = 0usize;
        while (self.current_memory_bytes(arena) > self.budget_bytes
            || self.undo_ring.len() > self.max_transactions)
            && self.undo_ring.len() > 1
        {
            if let Some(mut evicted) = self.undo_ring.pop_front() {
                evicted.free_all_slots(arena);
                evicted_count = evicted_count.saturating_add(1);
            } else {
                break;
            }
        }
        evicted_count
    }

    /// Computes total memory tracked by the history: live compressed bytes in `arena` plus
    /// estimated metadata bytes of all transactions in `undo_ring` and `redo_stack`.
    #[must_use]
    pub fn current_memory_bytes(&self, arena: &PayloadArena) -> usize {
        let undo_meta = self.undo_ring.iter().fold(0usize, |acc, tx| {
            acc.saturating_add(tx.estimated_metadata_bytes())
        });
        let redo_meta = self.redo_stack.iter().fold(0usize, |acc, tx| {
            acc.saturating_add(tx.estimated_metadata_bytes())
        });
        arena
            .live_bytes()
            .saturating_add(undo_meta)
            .saturating_add(redo_meta)
    }

    /// Returns `true` when at least one transaction can be undone.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo_ring.is_empty()
    }

    /// Returns `true` when at least one transaction can be redone.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Returns the number of transactions currently in the Undo ring.
    #[must_use]
    pub fn undo_depth(&self) -> usize {
        self.undo_ring.len()
    }

    /// Returns the number of transactions currently on the Redo stack.
    #[must_use]
    pub fn redo_depth(&self) -> usize {
        self.redo_stack.len()
    }

    /// Returns the [`TransactionLabel`] of the next transaction that would be undone, if any.
    #[must_use]
    pub fn last_undo_label(&self) -> Option<TransactionLabel> {
        self.undo_ring.back().map(|tx| tx.label)
    }

    /// Returns the configured memory budget in bytes.
    #[must_use]
    pub const fn budget_bytes(&self) -> usize {
        self.budget_bytes
    }

    /// Returns the configured maximum number of retained undo transactions.
    #[must_use]
    pub const fn max_transactions(&self) -> usize {
        self.max_transactions
    }
}

#[cfg(test)]
mod tests {
    use ink_contracts::{Affine2D, HlcTimestamp, OpId};

    use super::*;
    use crate::undo::command::UndoCommand;

    fn hlc(wall_ms: u64) -> HlcTimestamp {
        HlcTimestamp {
            wall_ms,
            logical: 0,
            replica_id: 1,
        }
    }

    fn op(wall_ms: u64, seq: u64) -> OpId {
        OpId {
            timestamp: hlc(wall_ms),
            actor_id: 1,
            seq,
        }
    }

    fn make_erase_tx(
        arena: &mut PayloadArena,
        wall_ms: u64,
        seq: u64,
        incompressible_len: usize,
    ) -> UndoTransaction {
        // Deterministic pseudo-random bytes so Zstd cannot shrink payload to near zero.
        let mut raw = Vec::with_capacity(incompressible_len);
        let mut state: u64 = seq.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(1);
        for _ in 0..incompressible_len {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            raw.push((state & 0xFF) as u8);
        }
        let slot = arena.alloc_zstd(&raw).expect("alloc_zstd");

        let mut tx = UndoTransaction::new(hlc(wall_ms), TransactionLabel::EraseSweep);
        tx.push_command(UndoCommand::EraseStrokes {
            op_id: op(wall_ms, seq),
            page_id: "p1".to_string(),
            layer_id: "l1".to_string(),
            erased: vec![(format!("s{seq}"), 0, slot)],
        });
        tx
    }

    #[test]
    fn constants_match_spec_05() {
        assert_eq!(DEFAULT_UNDO_BUDGET_BYTES, 64 * 1024 * 1024);
        assert_eq!(DEFAULT_MAX_TRANSACTIONS, 200);
        assert_eq!(SINGLE_TX_HARD_CAP_BYTES, 32 * 1024 * 1024);
    }

    #[test]
    fn max_transactions_is_clamped_to_at_least_one() {
        let history = UndoHistory::new(1024, 0);
        assert_eq!(history.max_transactions(), 1);
        assert_eq!(history.budget_bytes(), 1024);
        assert!(!history.can_undo());
        assert!(!history.can_redo());
        assert_eq!(history.last_undo_label(), None);
    }

    #[test]
    fn push_committed_clears_redo_and_frees_redo_slots() {
        let mut arena = PayloadArena::new();
        let mut history = UndoHistory::default();

        let tx1 = make_erase_tx(&mut arena, 1000, 1, 2048);
        let tx2 = make_erase_tx(&mut arena, 2000, 2, 2048);
        history.push_committed(tx1, &mut arena);
        history.push_committed(tx2, &mut arena);
        assert_eq!(history.undo_depth(), 2);
        assert_eq!(arena.live_slot_count(), 2);

        let popped = history.pop_undo().expect("pop undo");
        history.push_redo(popped);
        assert_eq!(history.undo_depth(), 1);
        assert_eq!(history.redo_depth(), 1);
        assert!(history.can_redo());

        // Committing a new transaction must clear redo_stack and free its arena slot.
        let tx3 = make_erase_tx(&mut arena, 3000, 3, 2048);
        history.push_committed(tx3, &mut arena);
        assert_eq!(history.redo_depth(), 0);
        assert!(!history.can_redo());
        assert_eq!(history.undo_depth(), 2);
        assert_eq!(arena.live_slot_count(), 2);

        history.clear_all(&mut arena);
        assert_eq!(history.undo_depth(), 0);
        assert_eq!(history.redo_depth(), 0);
        assert_eq!(arena.live_slot_count(), 0);
        assert_eq!(arena.live_bytes(), 0);
        assert_eq!(history.current_memory_bytes(&arena), 0);
    }

    #[test]
    fn enforce_budget_evicts_oldest_and_preserves_at_least_one_newest() {
        let mut arena = PayloadArena::new();
        let budget = 16 * 1024;
        let mut history = UndoHistory::new(budget, 50);

        for i in 1..=20u64 {
            let tx = make_erase_tx(&mut arena, i * 1000, i, 4096);
            history.push_committed(tx, &mut arena);
            assert!(history.current_memory_bytes(&arena) <= budget);
            assert!(history.undo_depth() >= 1);
        }

        assert_eq!(arena.live_slot_count(), history.undo_depth());

        // Single giant transaction exceeding budget still stays as the 1 newest undo step.
        let giant = make_erase_tx(&mut arena, 99_000, 99, budget * 2);
        history.push_committed(giant, &mut arena);
        assert_eq!(history.undo_depth(), 1);
        assert_eq!(arena.live_slot_count(), 1);
        assert_eq!(
            history.last_undo_label(),
            Some(TransactionLabel::EraseSweep)
        );
    }

    #[test]
    fn max_transactions_eviction_and_coalesce_toggle() {
        let mut arena = PayloadArena::new();
        let mut history = UndoHistory::new(DEFAULT_UNDO_BUDGET_BYTES, 3);

        for i in 1..=5u64 {
            let tx = make_erase_tx(&mut arena, i * 1000, i, 512);
            history.push_committed(tx, &mut arena);
        }
        assert_eq!(history.undo_depth(), 3);
        assert_eq!(arena.live_slot_count(), 3);

        // Coalescing merges consecutive TransformSelection edits within 350 ms into 1 step.
        history.clear_all(&mut arena);
        let make_transform = |arena: &mut PayloadArena, wall_ms: u64, seq: u64| {
            let before = arena.alloc_zstd(b"before").expect("before");
            let after = arena.alloc_zstd(b"after").expect("after");
            let mut tx = UndoTransaction::new(hlc(wall_ms), TransactionLabel::TransformSelection);
            tx.push_command(UndoCommand::TransformStrokes {
                op_id: op(wall_ms, seq),
                page_id: "p1".to_string(),
                layer_id: "l1".to_string(),
                stroke_ids: vec!["s1".to_string()],
                before_snapshot: before,
                after_snapshot: after,
                matrix: Affine2D {
                    a: 1.0,
                    b: 0.0,
                    c: 0.0,
                    d: 1.0,
                    tx: 5.0,
                    ty: 0.0,
                },
            });
            tx
        };

        let t1 = make_transform(&mut arena, 1000, 1);
        let t2 = make_transform(&mut arena, 1200, 2);
        history.push_committed(t1, &mut arena);
        history.push_committed(t2, &mut arena);
        assert_eq!(history.undo_depth(), 1);
        assert_eq!(arena.live_slot_count(), 2);

        // Disabling coalescing keeps consecutive transforms separate.
        history.set_coalesce_window_ms(0);
        let t3 = make_transform(&mut arena, 1250, 3);
        history.push_committed(t3, &mut arena);
        assert_eq!(history.undo_depth(), 2);
        assert_eq!(arena.live_slot_count(), 4);
    }

    #[test]
    fn push_undo_restored_reapplies_budget_cap() {
        let mut arena = PayloadArena::new();
        let mut history = UndoHistory::new(DEFAULT_UNDO_BUDGET_BYTES, 2);

        let tx1 = make_erase_tx(&mut arena, 1000, 1, 256);
        let tx2 = make_erase_tx(&mut arena, 2000, 2, 256);
        let tx3 = make_erase_tx(&mut arena, 3000, 3, 256);

        history.push_undo_restored(tx1, &mut arena);
        history.push_undo_restored(tx2, &mut arena);
        history.push_undo_restored(tx3, &mut arena);

        assert_eq!(history.undo_depth(), 2);
        assert_eq!(arena.live_slot_count(), 2);
    }

    #[test]
    fn restore_undo_without_eviction_preserves_history_when_over_budget() {
        let mut arena = PayloadArena::new();
        let budget = 8 * 1024;
        let mut history = UndoHistory::new(budget, 10);

        let tx1 = make_erase_tx(&mut arena, 1000, 1, 2048);
        let tx2 = make_erase_tx(&mut arena, 2000, 2, 2048);
        history.push_committed(tx1, &mut arena);
        history.push_committed(tx2, &mut arena);
        assert_eq!(history.undo_depth(), 2);
        assert_eq!(arena.live_slot_count(), 2);

        // Simulate a large redo entry pushing total live memory over `budget`.
        let big_redo = make_erase_tx(&mut arena, 3000, 3, budget * 2);
        history.push_redo(big_redo);
        assert!(history.current_memory_bytes(&arena) > budget);

        let popped = history.pop_undo().expect("pop undo");
        let slots_before = arena.live_slot_count();
        let live_bytes_before = arena.live_bytes();

        history.restore_undo_without_eviction(popped);

        assert_eq!(history.undo_depth(), 2);
        assert_eq!(history.redo_depth(), 1);
        assert_eq!(arena.live_slot_count(), slots_before);
        assert_eq!(arena.live_bytes(), live_bytes_before);
    }
}
