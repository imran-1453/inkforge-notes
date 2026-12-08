//! Delayed real-force reconciliation and monotonic freeze-frontier tracking (`T-003`).
//!
//! Apple Pencil real stylus force often arrives 15–87 ms after initial touch delivery via
//! `touchesEstimatedPropertiesUpdated`. [`ForceReconciler`] maintains a fixed-capacity,
//! zero-heap open-addressed lookup table ([`PendingForceMap`]) mapping
//! `estimation_update_index -> sample_seq_id`, enforces a monotonic `120 ms` wait barrier
//! (`real_force_wait_s`), drops late updates targeting already-frozen samples without mutating
//! committed chunks, and emits fixed-size finalized geometry chunks (`chunk_size = 48`).

use crate::arena::FixedRing;
use crate::options::WidthOptions;

/// Default fixed capacity of [`PendingForceMap`] (zero heap allocation; >4x headroom at 240 Hz).
pub const DEFAULT_PENDING_FORCE_CAPACITY: usize = 128;

/// Fallback `real_force_wait_s` used if an invalid negative or non-finite duration is supplied.
const DEFAULT_REAL_FORCE_WAIT_S: f64 = 0.120;

/// Telemetry counters tracking delayed real-force reconciliation and chunk finalization.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct ReconcileMetrics {
    /// Number of samples currently awaiting a delayed real force update in [`PendingForceMap`].
    pub pending_force_count: usize,
    /// Number of delayed force updates dropped because their target sample was already frozen.
    pub late_updates_dropped: u32,
    /// Number of delayed force updates successfully resolved prior to freezing.
    pub resolved_updates: u32,
    /// Total number of monotonically frozen samples so far.
    pub frozen_point_count: usize,
    /// Total number of finalized frozen chunks emitted so far.
    pub emitted_chunk_count: usize,
}

/// Outcome of applying a delayed force update for a given `estimation_update_index`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ReconcileOutcome {
    /// Update matched an unfrozen pending sample that should be recomputed from `sample_seq_id`.
    Resolved {
        /// Sequence index of the unfrozen sample whose force was reconciled.
        sample_seq_id: usize,
    },
    /// Update matched a sample that was already frozen; dropped to preserve immutable chunks.
    LateDropped {
        /// Sequence index of the already-frozen sample.
        sample_seq_id: usize,
    },
    /// `estimation_update_index` was `0` or did not match any tracked pending or recently-frozen sample.
    UnknownIndex,
}

/// Contiguous sequence range `[start_seq, start_seq + len)` of finalized samples ready for chunking.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct FrozenChunkRange {
    /// Inclusive first sample sequence index in this finalized chunk.
    pub start_seq: usize,
    /// Number of finalized samples contained in this chunk.
    pub len: usize,
}

impl FrozenChunkRange {
    /// Returns the exclusive end sequence index (`start_seq + len`).
    #[must_use]
    pub const fn end_seq(&self) -> usize {
        self.start_seq.saturating_add(self.len)
    }

    /// Returns `true` if this chunk range contains zero samples.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum SlotState {
    Empty,
    Occupied,
    Tombstone,
}

#[derive(Copy, Clone, Debug)]
struct MapSlot {
    state: SlotState,
    key: u64,
    value: usize,
}

impl MapSlot {
    const EMPTY: Self = Self {
        state: SlotState::Empty,
        key: 0,
        value: 0,
    };
}

/// Fixed-size, stack-allocated, open-addressed linear-probing table mapping
/// `estimation_update_index: u64 -> sample_seq_id: usize`.
///
/// Guarantees zero heap allocation, zero panics (even when `N == 0`), and safe tombstone
/// handling so probe chains remain intact across arbitrary insert/remove/evict sequences.
#[derive(Clone, Debug)]
pub struct PendingForceMap<const N: usize = DEFAULT_PENDING_FORCE_CAPACITY> {
    slots: [MapSlot; N],
    len: usize,
    tombstones: usize,
}

impl<const N: usize> Default for PendingForceMap<N> {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
const fn mix_u64(mut x: u64) -> u64 {
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    x = x.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    x ^= x >> 33;
    x
}

impl<const N: usize> PendingForceMap<N> {
    /// Creates an empty fixed-capacity table with all slots initialized to empty.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            slots: [MapSlot::EMPTY; N],
            len: 0,
            tombstones: 0,
        }
    }

    /// Returns the compile-time fixed slot capacity `N`.
    #[must_use]
    pub const fn capacity(&self) -> usize {
        N
    }

    /// Returns the number of currently occupied entries.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Returns `true` if no entries are currently stored.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline]
    const fn start_index(key: u64) -> Option<usize> {
        if N == 0 {
            return None;
        }
        #[allow(clippy::cast_possible_truncation)]
        let idx = (mix_u64(key) % (N as u64)) as usize;
        Some(idx)
    }

    #[inline]
    const fn next_index(idx: usize) -> usize {
        let next = idx + 1;
        if next >= N {
            0
        } else {
            next
        }
    }

    /// Clears all entries and tombstones in place without heap allocation.
    pub fn clear(&mut self) {
        self.slots.fill(MapSlot::EMPTY);
        self.len = 0;
        self.tombstones = 0;
    }

    /// Rehashes occupied entries in place on the stack when tombstones exceed half the table
    /// capacity, preventing linear-probing degradation across long strokes with zero heap usage.
    fn maybe_compact(&mut self) {
        if self.len == 0 {
            if self.tombstones > 0 {
                self.clear();
            }
            return;
        }
        if N <= 512 && self.tombstones > N / 2 {
            let snapshot = self.slots;
            self.clear();
            for slot in snapshot {
                if slot.state == SlotState::Occupied {
                    let _ = self.insert(slot.key, slot.value);
                }
            }
        }
    }

    /// Inserts or updates `(estimation_update_index -> sample_seq_id)`.
    ///
    /// Returns `true` if inserted or updated in place, or `false` if the table is full or `N == 0`.
    pub fn insert(&mut self, estimation_update_index: u64, sample_seq_id: usize) -> bool {
        let Some(mut idx) = Self::start_index(estimation_update_index) else {
            return false;
        };
        let mut first_tombstone: Option<usize> = None;
        let mut first_empty: Option<usize> = None;

        for _ in 0..N {
            let Some(slot) = self.slots.get_mut(idx) else {
                return false;
            };
            match slot.state {
                SlotState::Empty => {
                    first_empty = Some(idx);
                    break;
                }
                SlotState::Tombstone => {
                    if first_tombstone.is_none() {
                        first_tombstone = Some(idx);
                    }
                }
                SlotState::Occupied => {
                    if slot.key == estimation_update_index {
                        slot.value = sample_seq_id;
                        return true;
                    }
                }
            }
            idx = Self::next_index(idx);
        }

        let Some(target_idx) = first_tombstone.or(first_empty) else {
            return false;
        };
        let Some(target) = self.slots.get_mut(target_idx) else {
            return false;
        };
        if target.state == SlotState::Tombstone {
            self.tombstones = self.tombstones.saturating_sub(1);
        }
        *target = MapSlot {
            state: SlotState::Occupied,
            key: estimation_update_index,
            value: sample_seq_id,
        };
        self.len += 1;
        true
    }

    /// Looks up the `sample_seq_id` associated with `estimation_update_index`, if present.
    #[must_use]
    pub fn get(&self, estimation_update_index: u64) -> Option<usize> {
        if self.len == 0 {
            return None;
        }
        let mut idx = Self::start_index(estimation_update_index)?;
        for _ in 0..N {
            let slot = self.slots.get(idx)?;
            match slot.state {
                SlotState::Empty => return None,
                SlotState::Occupied if slot.key == estimation_update_index => {
                    return Some(slot.value);
                }
                SlotState::Occupied | SlotState::Tombstone => {
                    idx = Self::next_index(idx);
                }
            }
        }
        None
    }

    /// Returns `true` if `estimation_update_index` is currently stored in the table.
    #[must_use]
    pub fn contains_key(&self, estimation_update_index: u64) -> bool {
        self.get(estimation_update_index).is_some()
    }

    /// Removes `estimation_update_index` from the table and returns its `sample_seq_id`, if present.
    pub fn remove(&mut self, estimation_update_index: u64) -> Option<usize> {
        if self.len == 0 {
            return None;
        }
        let mut idx = Self::start_index(estimation_update_index)?;
        for _ in 0..N {
            let slot = self.slots.get_mut(idx)?;
            match slot.state {
                SlotState::Empty => return None,
                SlotState::Occupied if slot.key == estimation_update_index => {
                    let value = slot.value;
                    slot.state = SlotState::Tombstone;
                    slot.key = 0;
                    slot.value = 0;
                    self.len = self.len.saturating_sub(1);
                    self.tombstones += 1;
                    self.maybe_compact();
                    return Some(value);
                }
                SlotState::Occupied | SlotState::Tombstone => {
                    idx = Self::next_index(idx);
                }
            }
        }
        None
    }

    /// Evicts all entries with `sample_seq_id < min_seq_id` and returns the number evicted.
    pub fn evict_below(&mut self, min_seq_id: usize) -> usize {
        self.evict_below_with(min_seq_id, |_, _| {})
    }

    /// Evicts all entries with `sample_seq_id < min_seq_id`, invoking `on_evict(key, seq_id)` for
    /// each evicted entry, and returns the total number evicted.
    pub fn evict_below_with(
        &mut self,
        min_seq_id: usize,
        mut on_evict: impl FnMut(u64, usize),
    ) -> usize {
        if self.len == 0 {
            return 0;
        }
        let mut evicted = 0_usize;
        for slot in &mut self.slots {
            if slot.state == SlotState::Occupied && slot.value < min_seq_id {
                let key = slot.key;
                let value = slot.value;
                slot.state = SlotState::Tombstone;
                slot.key = 0;
                slot.value = 0;
                self.len = self.len.saturating_sub(1);
                self.tombstones += 1;
                evicted += 1;
                on_evict(key, value);
            }
        }
        if evicted > 0 {
            self.maybe_compact();
        }
        evicted
    }
}

/// Delayed real-force reconciler, monotonic freeze-frontier tracker, and fixed-size chunk emitter.
#[derive(Clone, Debug)]
pub struct ForceReconciler {
    real_force_wait_s: f64,
    waits_for_real_force: bool,
    chunk_size: usize,
    frozen_point_count: usize,
    emitted_point_count: usize,
    emitted_frozen_chunks: usize,
    pending: PendingForceMap<DEFAULT_PENDING_FORCE_CAPACITY>,
    recently_frozen: FixedRing<(u64, usize), DEFAULT_PENDING_FORCE_CAPACITY>,
    metrics: ReconcileMetrics,
}

impl Default for ForceReconciler {
    fn default() -> Self {
        Self::from_options(&WidthOptions::default())
    }
}

impl ForceReconciler {
    /// Constructs a new [`ForceReconciler`] from explicit wait and chunking parameters.
    #[must_use]
    pub fn new(waits_for_real_force: bool, real_force_wait_s: f64, chunk_size: usize) -> Self {
        let sanitized_wait = if real_force_wait_s.is_finite() && real_force_wait_s >= 0.0 {
            real_force_wait_s
        } else {
            DEFAULT_REAL_FORCE_WAIT_S
        };
        Self {
            real_force_wait_s: sanitized_wait,
            waits_for_real_force,
            chunk_size: chunk_size.max(1),
            frozen_point_count: 0,
            emitted_point_count: 0,
            emitted_frozen_chunks: 0,
            pending: PendingForceMap::new(),
            recently_frozen: FixedRing::new(),
            metrics: ReconcileMetrics::default(),
        }
    }

    /// Constructs a new [`ForceReconciler`] configured from [`WidthOptions`].
    #[must_use]
    pub fn from_options(opts: &WidthOptions) -> Self {
        Self::new(
            opts.waits_for_real_force,
            opts.real_force_wait_s,
            opts.chunk_size,
        )
    }

    /// Updates reconciliation wait and chunking settings in place without heap allocation.
    pub fn reconfigure(&mut self, opts: &WidthOptions) {
        self.waits_for_real_force = opts.waits_for_real_force;
        self.real_force_wait_s =
            if opts.real_force_wait_s.is_finite() && opts.real_force_wait_s >= 0.0 {
                opts.real_force_wait_s
            } else {
                DEFAULT_REAL_FORCE_WAIT_S
            };
        self.chunk_size = opts.chunk_size.max(1);
    }

    /// Returns the configured maximum wait window (seconds) for delayed real force updates.
    #[must_use]
    pub const fn real_force_wait_s(&self) -> f64 {
        self.real_force_wait_s
    }

    /// Returns whether the freeze barrier waits for pending real force updates.
    #[must_use]
    pub const fn waits_for_real_force(&self) -> bool {
        self.waits_for_real_force
    }

    /// Returns the configured fixed finalized chunk size (default `48`).
    #[must_use]
    pub const fn chunk_size(&self) -> usize {
        self.chunk_size
    }

    /// Returns the monotonically frozen sample count.
    #[must_use]
    pub const fn frozen_point_count(&self) -> usize {
        self.frozen_point_count
    }

    /// Returns the total number of finalized samples already emitted in chunks.
    #[must_use]
    pub const fn emitted_point_count(&self) -> usize {
        self.emitted_point_count
    }

    /// Returns the total number of frozen chunks emitted so far.
    #[must_use]
    pub const fn emitted_frozen_chunks(&self) -> usize {
        self.emitted_frozen_chunks
    }

    /// Returns the number of currently tracked unfrozen pending force entries.
    #[must_use]
    pub const fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// Returns a snapshot of the current [`ReconcileMetrics`].
    #[must_use]
    pub const fn metrics(&self) -> ReconcileMetrics {
        self.metrics
    }

    /// Looks up an unfrozen pending sample sequence ID by `estimation_update_index`.
    #[must_use]
    pub fn lookup_pending(&self, estimation_update_index: u64) -> Option<usize> {
        if estimation_update_index == 0 {
            return None;
        }
        self.pending.get(estimation_update_index)
    }

    /// Registers a pending sample awaiting real force (`estimation_update_index != 0`).
    ///
    /// Returns `true` if inserted into the active pending table, or `false` if the index is `0`,
    /// the sample is already frozen, or the fixed-capacity table is full.
    pub fn register_pending(&mut self, estimation_update_index: u64, sample_seq_id: usize) -> bool {
        if estimation_update_index == 0 {
            return false;
        }
        if sample_seq_id < self.frozen_point_count {
            let _ = self
                .recently_frozen
                .push_overwrite((estimation_update_index, sample_seq_id));
            return false;
        }
        let inserted = self.pending.insert(estimation_update_index, sample_seq_id);
        self.metrics.pending_force_count = self.pending.len();
        inserted
    }

    /// Reconciles an incoming delayed force update for `estimation_update_index`.
    ///
    /// - Returns [`ReconcileOutcome::Resolved`] and increments `resolved_updates` if the target
    ///   sample is still unfrozen.
    /// - Returns [`ReconcileOutcome::LateDropped`] and increments `late_updates_dropped` if the
    ///   target sample has already crossed the freeze frontier.
    /// - Returns [`ReconcileOutcome::UnknownIndex`] if the index is `0` or unrecognized.
    pub fn apply_update(&mut self, estimation_update_index: u64) -> ReconcileOutcome {
        if estimation_update_index == 0 {
            return ReconcileOutcome::UnknownIndex;
        }

        if let Some(sample_seq_id) = self.pending.remove(estimation_update_index) {
            self.metrics.pending_force_count = self.pending.len();
            if sample_seq_id < self.frozen_point_count {
                self.metrics.late_updates_dropped =
                    self.metrics.late_updates_dropped.saturating_add(1);
                return ReconcileOutcome::LateDropped { sample_seq_id };
            }
            self.metrics.resolved_updates = self.metrics.resolved_updates.saturating_add(1);
            return ReconcileOutcome::Resolved { sample_seq_id };
        }

        let ring_len = self.recently_frozen.len();
        for offset in (0..ring_len).rev() {
            let matched = self
                .recently_frozen
                .get(offset)
                .is_some_and(|&(key, _)| key == estimation_update_index);
            if matched {
                if let Some(entry) = self.recently_frozen.get_mut(offset) {
                    let sample_seq_id = entry.1;
                    entry.0 = 0;
                    self.metrics.late_updates_dropped =
                        self.metrics.late_updates_dropped.saturating_add(1);
                    return ReconcileOutcome::LateDropped { sample_seq_id };
                }
            }
        }

        ReconcileOutcome::UnknownIndex
    }

    fn advance_frontier_to(&mut self, new_frontier: usize) {
        if new_frontier <= self.frozen_point_count {
            return;
        }
        self.frozen_point_count = new_frontier;
        self.metrics.frozen_point_count = new_frontier;
        let recently_frozen = &mut self.recently_frozen;
        let _ = self.pending.evict_below_with(new_frontier, |key, seq_id| {
            let _ = recently_frozen.push_overwrite((key, seq_id));
        });
        self.metrics.pending_force_count = self.pending.len();
    }

    /// Advances the monotonic freeze frontier while `seq < min(total_samples, clean_frozen_count)`
    /// and each sample either does not await real force, waiting is disabled, or
    /// `(latest_timestamp_s - sample_ts) >= real_force_wait_s`.
    ///
    /// Stops strictly at the first unready sample, evicts pending entries `< frozen_point_count`,
    /// and returns the updated `frozen_point_count`.
    pub fn compute_freeze_frontier(
        &mut self,
        total_samples: usize,
        clean_frozen_count: usize,
        latest_timestamp_s: f64,
        sample_meta: impl Fn(usize) -> Option<(f64, bool)>,
    ) -> usize {
        let limit = total_samples.min(clean_frozen_count);
        let mut frontier = self.frozen_point_count;

        while frontier < limit {
            let Some((sample_ts, awaits_force)) = sample_meta(frontier) else {
                break;
            };
            let ready = if !awaits_force || !self.waits_for_real_force {
                true
            } else if !latest_timestamp_s.is_finite() || !sample_ts.is_finite() {
                false
            } else {
                (latest_timestamp_s - sample_ts) >= self.real_force_wait_s
            };

            if ready {
                frontier += 1;
            } else {
                break;
            }
        }

        self.advance_frontier_to(frontier);
        self.frozen_point_count
    }

    /// Advances the freeze frontier monotonically to `total_samples` (used on stroke end) and
    /// evicts all pending entries below the new frontier.
    pub fn freeze_all(&mut self, total_samples: usize) -> usize {
        self.advance_frontier_to(total_samples);
        self.frozen_point_count
    }

    /// Emits the next full finalized chunk of `chunk_size` points if enough frozen points are ready.
    pub fn pop_ready_chunk(&mut self) -> Option<FrozenChunkRange> {
        let available = self
            .frozen_point_count
            .saturating_sub(self.emitted_point_count);
        if available < self.chunk_size {
            return None;
        }
        let range = FrozenChunkRange {
            start_seq: self.emitted_point_count,
            len: self.chunk_size,
        };
        self.emitted_point_count = self.emitted_point_count.saturating_add(self.chunk_size);
        self.emitted_frozen_chunks = self.emitted_frozen_chunks.saturating_add(1);
        self.metrics.emitted_chunk_count = self.emitted_frozen_chunks;
        Some(range)
    }

    /// Finalizes all remaining samples up to `total_samples` on stroke end and emits any remaining
    /// un-emitted tail as a final chunk (or `None` if all samples were already emitted).
    pub fn flush_final_chunk(&mut self, total_samples: usize) -> Option<FrozenChunkRange> {
        self.advance_frontier_to(total_samples);
        let remaining = self
            .frozen_point_count
            .saturating_sub(self.emitted_point_count);
        if remaining == 0 {
            return None;
        }
        let range = FrozenChunkRange {
            start_seq: self.emitted_point_count,
            len: remaining,
        };
        self.emitted_point_count = self.frozen_point_count;
        self.emitted_frozen_chunks = self.emitted_frozen_chunks.saturating_add(1);
        self.metrics.emitted_chunk_count = self.emitted_frozen_chunks;
        Some(range)
    }

    /// Resets all per-stroke state and counters in place with zero heap allocation.
    pub fn reset(&mut self) {
        self.frozen_point_count = 0;
        self.emitted_point_count = 0;
        self.emitted_frozen_chunks = 0;
        self.pending.clear();
        self.recently_frozen.clear();
        self.metrics = ReconcileMetrics::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_barrier_120ms_holds_then_releases_frozen_frontier() {
        let mut reconciler = ForceReconciler::default();
        assert!((reconciler.real_force_wait_s() - 0.120).abs() < 1e-12);
        assert!(reconciler.waits_for_real_force());
        assert_eq!(reconciler.chunk_size(), 48);

        assert!(reconciler.register_pending(101, 0));
        assert_eq!(reconciler.pending_count(), 1);
        assert_eq!(reconciler.metrics().pending_force_count, 1);

        // At 65 ms (< 120 ms), sample 0 awaits real force -> frontier must remain 0.
        let meta = |seq: usize| match seq {
            0 => Some((0.000, true)),
            1 => Some((0.004, false)),
            2 => Some((0.008, false)),
            _ => None,
        };
        assert_eq!(reconciler.compute_freeze_frontier(3, 3, 0.065, meta), 0);
        assert_eq!(reconciler.frozen_point_count(), 0);
        assert_eq!(reconciler.pending_count(), 1);

        // At 119.9 ms (< 120 ms), still blocked.
        assert_eq!(reconciler.compute_freeze_frontier(3, 3, 0.1199, meta), 0);
        assert_eq!(reconciler.frozen_point_count(), 0);

        // At 120.0 ms (>= 120 ms), sample 0 and subsequent clean-frozen samples freeze!
        assert_eq!(reconciler.compute_freeze_frontier(3, 3, 0.120, meta), 3);
        assert_eq!(reconciler.frozen_point_count(), 3);
        assert_eq!(reconciler.metrics().frozen_point_count, 3);
        assert_eq!(reconciler.pending_count(), 0);
        assert_eq!(reconciler.metrics().pending_force_count, 0);
    }

    #[test]
    fn monotonic_frontier_blocks_behind_oldest_pending_sample() {
        let mut reconciler = ForceReconciler::default();
        // Sample 0 ready, sample 1 ready, sample 2 pending at t = 0.010, samples 3..5 ready.
        assert!(reconciler.register_pending(202, 2));

        let samples = [
            (0.000, false),
            (0.005, false),
            (0.010, true),
            (0.015, false),
            (0.020, false),
        ];
        let meta = |seq: usize| samples.get(seq).copied();

        // At t = 0.080, sample 2 age is 70 ms < 120 ms -> frontier stops strictly at 2!
        let f1 = reconciler.compute_freeze_frontier(5, 5, 0.080, meta);
        assert_eq!(f1, 2);

        // Even if clean_frozen_count shrinks or timestamp moves backward, frontier is monotonic.
        let f2 = reconciler.compute_freeze_frontier(5, 1, 0.050, meta);
        assert_eq!(f2, 2);

        // Once t = 0.130 (age 120 ms for sample 2), samples 2, 3, 4 all freeze.
        let f3 = reconciler.compute_freeze_frontier(5, 5, 0.130, meta);
        assert_eq!(f3, 5);
        assert_eq!(reconciler.pending_count(), 0);
    }

    #[test]
    fn late_force_update_after_freeze_drops_and_counts() {
        let mut reconciler = ForceReconciler::default();
        assert!(reconciler.register_pending(42, 0));

        // Freeze sample 0 after 150 ms.
        let frozen = reconciler.compute_freeze_frontier(1, 1, 0.150, |seq| {
            if seq == 0 {
                Some((0.0, true))
            } else {
                None
            }
        });
        assert_eq!(frozen, 1);
        assert_eq!(reconciler.pending_count(), 0);

        // Late ForceUpdate arrives at 155 ms -> must be LateDropped and increment counter.
        assert_eq!(
            reconciler.apply_update(42),
            ReconcileOutcome::LateDropped { sample_seq_id: 0 }
        );
        assert_eq!(reconciler.metrics().late_updates_dropped, 1);
        assert_eq!(reconciler.metrics().resolved_updates, 0);

        // Duplicate late update for same already-consumed index is UnknownIndex.
        assert_eq!(reconciler.apply_update(42), ReconcileOutcome::UnknownIndex);
        assert_eq!(reconciler.metrics().late_updates_dropped, 1);
    }

    #[test]
    fn resolved_update_before_freeze_clears_pending_and_allows_early_freeze() {
        let mut reconciler = ForceReconciler::default();
        assert!(reconciler.register_pending(77, 0));

        let mut awaits = [true, false];
        // At 65 ms, blocked.
        let f_before = reconciler.compute_freeze_frontier(2, 2, 0.065, |seq| {
            awaits.get(seq).map(|&a| (seq as f64 * 0.004, a))
        });
        assert_eq!(f_before, 0);

        // Real force arrives at 65 ms -> Resolved!
        assert_eq!(
            reconciler.apply_update(77),
            ReconcileOutcome::Resolved { sample_seq_id: 0 }
        );
        assert_eq!(reconciler.metrics().resolved_updates, 1);
        assert_eq!(reconciler.metrics().late_updates_dropped, 0);
        assert_eq!(reconciler.pending_count(), 0);
        awaits[0] = false;

        // Now at 66 ms (< 120 ms), sample 0 no longer awaits force -> freezes immediately!
        let f_after = reconciler.compute_freeze_frontier(2, 2, 0.066, |seq| {
            awaits.get(seq).map(|&a| (seq as f64 * 0.004, a))
        });
        assert_eq!(f_after, 2);
    }

    #[test]
    fn pending_force_map_linear_probing_tombstones_and_reuse() {
        // Small table N = 4 guarantees hash collisions and tombstone probing.
        let mut map = PendingForceMap::<4>::new();
        assert_eq!(map.capacity(), 4);
        assert!(map.is_empty());

        assert!(map.insert(10, 100));
        assert!(map.insert(20, 200));
        assert!(map.insert(30, 300));
        assert_eq!(map.len(), 3);

        // Remove middle key -> creates tombstone; remaining keys must still be reachable!
        assert_eq!(map.remove(20), Some(200));
        assert_eq!(map.len(), 2);
        assert_eq!(map.get(20), None);
        assert_eq!(map.get(10), Some(100));
        assert_eq!(map.get(30), Some(300));

        // Updating an existing key located past a tombstone must NOT duplicate it!
        assert!(map.insert(30, 305));
        assert_eq!(map.len(), 2);
        assert_eq!(map.get(30), Some(305));

        // Inserting new keys reuses tombstones and fills to exact capacity.
        assert!(map.insert(40, 400));
        assert!(map.insert(50, 500));
        assert_eq!(map.len(), 4);
        // Full table rejects additional distinct keys cleanly without panic.
        assert!(!map.insert(60, 600));
        assert_eq!(map.len(), 4);
        // Updating an existing key when full still succeeds!
        assert!(map.insert(50, 505));
        assert_eq!(map.get(50), Some(505));

        // Repeated insert/remove churn across 500 iterations must never degrade or break lookup.
        let mut churn = PendingForceMap::<8>::new();
        for round in 0_u64..500 {
            let k1 = round * 3 + 1;
            let k2 = round * 3 + 2;
            let k3 = round * 3 + 3;
            assert!(churn.insert(k1, round as usize));
            assert!(churn.insert(k2, round as usize + 1));
            assert!(churn.insert(k3, round as usize + 2));
            assert_eq!(churn.get(k2), Some(round as usize + 1));
            assert_eq!(churn.remove(k1), Some(round as usize));
            assert_eq!(churn.get(k3), Some(round as usize + 2));
            assert_eq!(churn.remove(k2), Some(round as usize + 1));
            assert_eq!(churn.remove(k3), Some(round as usize + 2));
            assert!(churn.is_empty());
        }
    }

    #[test]
    fn pending_force_map_evict_below_and_zero_capacity_safe() {
        let mut map = PendingForceMap::<16>::new();
        for seq in 0..10_usize {
            assert!(map.insert((seq as u64) + 1000, seq));
        }
        assert_eq!(map.len(), 10);

        let evicted = map.evict_below(6);
        assert_eq!(evicted, 6);
        assert_eq!(map.len(), 4);
        for seq in 0..6_usize {
            assert_eq!(map.get((seq as u64) + 1000), None);
        }
        for seq in 6..10_usize {
            assert_eq!(map.get((seq as u64) + 1000), Some(seq));
        }

        // Zero-capacity map must never panic or divide by zero.
        let mut zero_map = PendingForceMap::<0>::new();
        assert_eq!(zero_map.capacity(), 0);
        assert!(zero_map.is_empty());
        assert!(!zero_map.insert(1, 0));
        assert_eq!(zero_map.get(1), None);
        assert_eq!(zero_map.remove(1), None);
        assert_eq!(zero_map.evict_below(10), 0);
        zero_map.clear();
        assert!(zero_map.is_empty());
    }

    #[test]
    fn chunk_emission_fixed_48_and_final_partial_flush() {
        let mut reconciler = ForceReconciler::default();
        assert_eq!(reconciler.chunk_size(), 48);

        // Advance frontier to 47 -> not enough for a full 48-point chunk yet.
        let f1 = reconciler
            .compute_freeze_frontier(47, 47, 1.0, |seq| Some((seq as f64 * 0.004, false)));
        assert_eq!(f1, 47);
        assert_eq!(reconciler.pop_ready_chunk(), None);

        // Advance frontier to 100 -> emits two full 48-point chunks (0..48, 48..96).
        let f2 = reconciler
            .compute_freeze_frontier(100, 100, 1.0, |seq| Some((seq as f64 * 0.004, false)));
        assert_eq!(f2, 100);
        assert_eq!(
            reconciler.pop_ready_chunk(),
            Some(FrozenChunkRange {
                start_seq: 0,
                len: 48
            })
        );
        assert_eq!(
            reconciler.pop_ready_chunk(),
            Some(FrozenChunkRange {
                start_seq: 48,
                len: 48
            })
        );
        assert_eq!(reconciler.pop_ready_chunk(), None);
        assert_eq!(reconciler.emitted_frozen_chunks(), 2);
        assert_eq!(reconciler.metrics().emitted_chunk_count, 2);

        // Stroke ends with 110 total samples -> final partial chunk covers 96..110 (len 14).
        let final_chunk = reconciler.flush_final_chunk(110);
        assert_eq!(
            final_chunk,
            Some(FrozenChunkRange {
                start_seq: 96,
                len: 14
            })
        );
        assert_eq!(final_chunk.map(|c| c.end_seq()), Some(110));
        assert_eq!(reconciler.frozen_point_count(), 110);
        assert_eq!(reconciler.emitted_frozen_chunks(), 3);
        assert_eq!(reconciler.metrics().emitted_chunk_count, 3);

        // Calling flush again is idempotent -> None.
        assert_eq!(reconciler.flush_final_chunk(110), None);
    }

    #[test]
    fn zero_index_unknown_index_and_reset_semantics() {
        let mut reconciler = ForceReconciler::default();

        // Index 0 is reserved for "no estimation update" and must be ignored.
        assert!(!reconciler.register_pending(0, 0));
        assert_eq!(reconciler.lookup_pending(0), None);
        assert_eq!(reconciler.apply_update(0), ReconcileOutcome::UnknownIndex);
        assert_eq!(reconciler.apply_update(999), ReconcileOutcome::UnknownIndex);
        assert_eq!(reconciler.metrics(), ReconcileMetrics::default());

        // Populate state, then reset in place.
        assert!(reconciler.register_pending(55, 0));
        assert_eq!(
            reconciler.apply_update(55),
            ReconcileOutcome::Resolved { sample_seq_id: 0 }
        );
        let _ = reconciler.flush_final_chunk(10);
        assert_eq!(reconciler.frozen_point_count(), 10);
        assert_eq!(reconciler.emitted_frozen_chunks(), 1);

        reconciler.reset();
        assert_eq!(reconciler.frozen_point_count(), 0);
        assert_eq!(reconciler.emitted_point_count(), 0);
        assert_eq!(reconciler.emitted_frozen_chunks(), 0);
        assert_eq!(reconciler.pending_count(), 0);
        assert_eq!(reconciler.metrics(), ReconcileMetrics::default());
        assert_eq!(reconciler.apply_update(55), ReconcileOutcome::UnknownIndex);
    }

    #[test]
    fn waits_for_real_force_disabled_and_non_finite_timestamps() {
        // When waits_for_real_force == false, pending samples freeze immediately on clean freeze.
        let mut no_wait = ForceReconciler::new(false, 0.120, 48);
        assert!(no_wait.register_pending(88, 0));
        let frozen = no_wait.compute_freeze_frontier(2, 2, 0.005, |_| Some((0.0, true)));
        assert_eq!(frozen, 2);
        assert_eq!(no_wait.pending_count(), 0);

        // Non-finite timestamps must halt the frontier safely rather than freezing prematurely.
        let mut waiting = ForceReconciler::default();
        assert!(waiting.register_pending(99, 0));
        assert_eq!(
            waiting.compute_freeze_frontier(1, 1, f64::NAN, |_| Some((0.0, true))),
            0
        );
        assert_eq!(
            waiting.compute_freeze_frontier(1, 1, 1.0, |_| Some((f64::NAN, true))),
            0
        );
    }

    #[test]
    fn out_of_order_resolution_advances_frontier_monotonically() {
        let mut reconciler = ForceReconciler::default();
        assert!(reconciler.register_pending(1001, 0));
        assert!(reconciler.register_pending(1002, 1));
        assert!(reconciler.register_pending(1003, 2));
        assert_eq!(reconciler.pending_count(), 3);

        let mut awaits = [true, true, true];
        let ts = [0.000, 0.004, 0.008];

        // Resolve sample 2 first (out of order) -> frontier must stay 0 because sample 0 awaits.
        assert_eq!(
            reconciler.apply_update(1003),
            ReconcileOutcome::Resolved { sample_seq_id: 2 }
        );
        awaits[2] = false;
        assert_eq!(
            reconciler.compute_freeze_frontier(3, 3, 0.050, |i| Some((ts[i], awaits[i]))),
            0
        );

        // Resolve sample 0 next -> frontier advances to 1 and stops at sample 1.
        assert_eq!(
            reconciler.apply_update(1001),
            ReconcileOutcome::Resolved { sample_seq_id: 0 }
        );
        awaits[0] = false;
        assert_eq!(
            reconciler.compute_freeze_frontier(3, 3, 0.050, |i| Some((ts[i], awaits[i]))),
            1
        );

        // Resolve sample 1 -> samples 1 and 2 both freeze immediately!
        assert_eq!(
            reconciler.apply_update(1002),
            ReconcileOutcome::Resolved { sample_seq_id: 1 }
        );
        awaits[1] = false;
        assert_eq!(
            reconciler.compute_freeze_frontier(3, 3, 0.050, |i| Some((ts[i], awaits[i]))),
            3
        );
        assert_eq!(reconciler.metrics().resolved_updates, 3);
        assert_eq!(reconciler.metrics().late_updates_dropped, 0);
        assert_eq!(reconciler.pending_count(), 0);
    }

    #[test]
    fn chunk_edge_cases_exact_multiple_tap_empty_and_freeze_all() {
        // Exact multiple of 48 -> flush_final_chunk returns None after two pop_ready_chunk calls.
        let mut exact = ForceReconciler::default();
        assert_eq!(exact.freeze_all(96), 96);
        assert_eq!(
            exact.pop_ready_chunk(),
            Some(FrozenChunkRange {
                start_seq: 0,
                len: 48
            })
        );
        assert_eq!(
            exact.pop_ready_chunk(),
            Some(FrozenChunkRange {
                start_seq: 48,
                len: 48
            })
        );
        assert_eq!(exact.pop_ready_chunk(), None);
        assert_eq!(exact.flush_final_chunk(96), None);
        assert_eq!(exact.emitted_frozen_chunks(), 2);

        // Single-point tap stroke.
        let mut tap = ForceReconciler::default();
        assert_eq!(
            tap.flush_final_chunk(1),
            Some(FrozenChunkRange {
                start_seq: 0,
                len: 1
            })
        );
        assert_eq!(tap.flush_final_chunk(1), None);

        // Empty stroke.
        let mut empty = ForceReconciler::default();
        assert_eq!(empty.flush_final_chunk(0), None);
        assert_eq!(empty.emitted_frozen_chunks(), 0);

        // Sanitized invalid options (NaN wait, chunk_size = 0) never panic or stall.
        let mut bad = ForceReconciler::new(true, f64::NAN, 0);
        assert!((bad.real_force_wait_s() - 0.120).abs() < 1e-12);
        assert_eq!(bad.chunk_size(), 1);
        bad.reconfigure(&WidthOptions {
            waits_for_real_force: false,
            real_force_wait_s: -5.0,
            chunk_size: 0,
            ..WidthOptions::default()
        });
        assert!(!bad.waits_for_real_force());
        assert!((bad.real_force_wait_s() - 0.120).abs() < 1e-12);
        assert_eq!(bad.chunk_size(), 1);
    }

    #[test]
    fn pending_force_map_128_full_capacity_and_compaction_integrity() {
        let mut map = PendingForceMap::<128>::new();
        for i in 0..128_usize {
            assert!(map.insert((i as u64) + 1, i));
        }
        assert_eq!(map.len(), 128);
        assert!(!map.insert(9999, 128));

        // Remove 80 entries (> 64 tombstones) -> triggers stack compaction while keeping 48 intact.
        for i in 0..80_usize {
            assert_eq!(map.remove((i as u64) + 1), Some(i));
        }
        assert_eq!(map.len(), 48);
        for i in 80..128_usize {
            assert_eq!(map.get((i as u64) + 1), Some(i));
        }
        // Re-fill the freed 80 slots with brand-new keys.
        for i in 0..80_usize {
            assert!(map.insert((i as u64) + 5000, i + 500));
        }
        assert_eq!(map.len(), 128);
        for i in 0..80_usize {
            assert_eq!(map.get((i as u64) + 5000), Some(i + 500));
        }
        for i in 80..128_usize {
            assert_eq!(map.get((i as u64) + 1), Some(i));
        }
    }
}
