//! Zero-allocation hot-path arenas, fixed-capacity rings, and scratch buffers for 240 Hz ink input.
//!
//! All types in this module are designed to be pre-allocated once per stroke pipeline and reused
//! across every 240 Hz sample without triggering heap allocations, reallocations, or panics.

use ink_contracts::{CleanSample, InkRibbonVertex, InkVertex, RawTouchSample, StrokePoint};

use crate::InkError;

/// Default ring capacity for raw 240 Hz touch samples (~1.06 s at 240 Hz).
pub const RAW_TAIL_CAPACITY: usize = 256;

/// Default ring capacity for cleaned 3-channel samples.
pub const CLEAN_TAIL_CAPACITY: usize = 256;

/// Default ring capacity for the online 3D RDP window (`windowLimit = 64` + safety headroom).
pub const RDP_WINDOW_CAPACITY: usize = 128;

/// Pre-allocated capacity for left and right ribbon offset scratch contours.
pub const SCRATCH_SIDE_CAPACITY: usize = 512;

/// Pre-allocated capacity for lightweight 24-byte [`InkRibbonVertex`] scratch output.
pub const SCRATCH_RIBBON_VERTICES_CAPACITY: usize = 4096;

/// Pre-allocated capacity for full 56-byte [`InkVertex`] scratch output.
pub const SCRATCH_FULL_VERTICES_CAPACITY: usize = 2048;

/// Pre-allocated capacity for triangle index scratch output.
pub const SCRATCH_INDICES_CAPACITY: usize = 12_288;

/// Fixed-capacity, zero-heap, panic-free circular buffer for 240 Hz sliding windows.
///
/// Logical index `0` always addresses the oldest stored element, and `len() - 1` addresses the
/// newest element. All operations remain panic-free even when `CAP == 0`.
#[derive(Debug, Clone)]
pub struct FixedRing<T: Copy + Default, const CAP: usize> {
    buf: [T; CAP],
    head: usize,
    len: usize,
}

impl<T: Copy + Default, const CAP: usize> Default for FixedRing<T, CAP> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Copy + Default, const CAP: usize> FixedRing<T, CAP> {
    /// Creates an empty ring buffer initialized with `T::default()`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            buf: [T::default(); CAP],
            head: 0,
            len: 0,
        }
    }

    /// Creates an empty ring buffer with backing storage filled with `fill` in `const` contexts.
    #[must_use]
    pub const fn new_with(fill: T) -> Self {
        Self {
            buf: [fill; CAP],
            head: 0,
            len: 0,
        }
    }

    /// Returns the compile-time fixed capacity `CAP`.
    #[must_use]
    pub const fn capacity(&self) -> usize {
        CAP
    }

    /// Resets the ring to empty without touching heap memory.
    pub fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
    }

    /// Returns the number of currently stored elements (`<= CAP`).
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Returns `true` if no elements are stored.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Returns `true` if `len() == CAP`.
    #[must_use]
    pub const fn is_full(&self) -> bool {
        self.len == CAP
    }

    /// Maps a logical index (`0..self.len`) to a physical backing-array index without division or
    /// arithmetic overflow.
    #[inline]
    const fn physical_index(&self, logical_idx: usize) -> Option<usize> {
        if CAP == 0 || logical_idx >= self.len {
            return None;
        }
        let dist_to_end = CAP - self.head;
        let idx = if logical_idx < dist_to_end {
            self.head + logical_idx
        } else {
            logical_idx - dist_to_end
        };
        Some(idx)
    }

    /// Appends `item` to the back of the ring.
    ///
    /// If the ring is full (and `CAP > 0`), overwrites and returns the oldest element.
    /// If `CAP == 0`, does nothing and returns `None`.
    pub fn push_overwrite(&mut self, item: T) -> Option<T> {
        if CAP == 0 {
            return None;
        }
        if self.len == CAP {
            let slot = self.buf.get_mut(self.head)?;
            let evicted = *slot;
            *slot = item;
            self.head += 1;
            if self.head == CAP {
                self.head = 0;
            }
            Some(evicted)
        } else {
            let dist_to_end = CAP - self.head;
            let tail = if self.len < dist_to_end {
                self.head + self.len
            } else {
                self.len - dist_to_end
            };
            if let Some(slot) = self.buf.get_mut(tail) {
                *slot = item;
                self.len += 1;
            }
            None
        }
    }

    /// Returns a shared reference to the element at `logical_idx` (`0` = oldest).
    ///
    /// Returns `None` if `logical_idx >= self.len()` or `CAP == 0`.
    #[must_use]
    pub fn get(&self, logical_idx: usize) -> Option<&T> {
        let idx = self.physical_index(logical_idx)?;
        self.buf.get(idx)
    }

    /// Returns a mutable reference to the element at `logical_idx` (`0` = oldest).
    ///
    /// Returns `None` if `logical_idx >= self.len()` or `CAP == 0`.
    #[must_use]
    pub fn get_mut(&mut self, logical_idx: usize) -> Option<&mut T> {
        let idx = self.physical_index(logical_idx)?;
        self.buf.get_mut(idx)
    }

    /// Returns a shared reference to the oldest element, if any.
    #[must_use]
    pub fn first(&self) -> Option<&T> {
        self.get(0)
    }

    /// Returns a shared reference to the newest element, if any.
    #[must_use]
    pub fn last(&self) -> Option<&T> {
        self.len.checked_sub(1).and_then(|i| self.get(i))
    }

    /// Removes and returns the oldest element in FIFO order, or `None` if empty.
    pub fn pop_front(&mut self) -> Option<T> {
        if self.len == 0 || CAP == 0 {
            return None;
        }
        let item = *self.buf.get(self.head)?;
        self.head += 1;
        if self.head == CAP {
            self.head = 0;
        }
        self.len -= 1;
        if self.len == 0 {
            self.head = 0;
        }
        Some(item)
    }

    /// Iterates over stored elements in logical FIFO order (oldest to newest).
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        let first_len = self.len.min(CAP.saturating_sub(self.head));
        let second_len = self.len.saturating_sub(first_len);
        let first = self
            .buf
            .get(self.head..self.head + first_len)
            .unwrap_or(&[]);
        let second = self.buf.get(..second_len).unwrap_or(&[]);
        first.iter().chain(second.iter())
    }
}

/// Fixed-capacity pre-allocated contiguous slab backed by a single `Vec<T>`.
///
/// Once constructed via [`ScratchSlab::with_capacity`], all mutating operations strictly enforce
/// the initial capacity bound and return `Err(InkError::CapacityExceeded)` rather than
/// reallocating on the hot path.
#[derive(Debug)]
pub struct ScratchSlab<T: Copy + Default> {
    buf: Vec<T>,
    cap: usize,
}

impl<T: Copy + Default> Clone for ScratchSlab<T> {
    fn clone(&self) -> Self {
        let mut buf = Vec::with_capacity(self.cap);
        buf.extend_from_slice(&self.buf);
        Self { buf, cap: self.cap }
    }
}

impl<T: Copy + Default> ScratchSlab<T> {
    /// Pre-allocates a slab with fixed maximum capacity `cap`.
    #[must_use]
    pub fn with_capacity(cap: usize) -> Self {
        Self {
            buf: Vec::with_capacity(cap),
            cap,
        }
    }

    /// Clears all stored items while retaining the pre-allocated backing capacity.
    pub fn clear(&mut self) {
        self.buf.clear();
    }

    /// Returns the number of stored items.
    #[must_use]
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    /// Returns the fixed maximum capacity configured at construction.
    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.cap
    }

    /// Returns the number of additional elements that can be pushed without exceeding capacity.
    #[must_use]
    pub fn remaining(&self) -> usize {
        self.cap.saturating_sub(self.buf.len())
    }

    /// Returns `true` if no items are stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    /// Pushes `item` into the slab and returns its index, or returns
    /// `Err(InkError::CapacityExceeded)` if the slab is full (never reallocates).
    pub fn try_push(&mut self, item: T) -> Result<usize, InkError> {
        if self.buf.len() >= self.cap || self.buf.len() >= self.buf.capacity() {
            return Err(InkError::CapacityExceeded);
        }
        let idx = self.buf.len();
        self.buf.push(item);
        Ok(idx)
    }

    /// Appends all elements from `items` atomically if enough capacity remains, or returns
    /// `Err(InkError::CapacityExceeded)` without modifying the slab or reallocating.
    pub fn try_extend_from_slice(&mut self, items: &[T]) -> Result<(), InkError> {
        let effective_cap = self.cap.min(self.buf.capacity());
        let available = effective_cap.saturating_sub(self.buf.len());
        if items.len() > available {
            return Err(InkError::CapacityExceeded);
        }
        self.buf.extend_from_slice(items);
        Ok(())
    }

    /// Returns a shared slice of all stored items.
    #[must_use]
    pub fn as_slice(&self) -> &[T] {
        self.buf.as_slice()
    }

    /// Returns a mutable slice of all stored items.
    #[must_use]
    pub fn as_mut_slice(&mut self) -> &mut [T] {
        self.buf.as_mut_slice()
    }

    /// Returns a shared reference to the item at `idx`, or `None` if out of bounds.
    #[must_use]
    pub fn get(&self, idx: usize) -> Option<&T> {
        self.buf.get(idx)
    }

    /// Returns a mutable reference to the item at `idx`, or `None` if out of bounds.
    #[must_use]
    pub fn get_mut(&mut self, idx: usize) -> Option<&mut T> {
        self.buf.get_mut(idx)
    }

    /// Shortens the slab to at most `len` elements without changing its capacity.
    pub fn truncate(&mut self, len: usize) {
        self.buf.truncate(len);
    }
}

/// Zero-heap stack-allocated fixed-size chunk buffer for incremental stroke chunking.
#[derive(Debug, Clone)]
pub struct ChunkBuffer<T: Copy + Default, const CHUNK_SIZE: usize> {
    buf: [T; CHUNK_SIZE],
    len: usize,
}

impl<T: Copy + Default, const CHUNK_SIZE: usize> Default for ChunkBuffer<T, CHUNK_SIZE> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Copy + Default, const CHUNK_SIZE: usize> ChunkBuffer<T, CHUNK_SIZE> {
    /// Creates an empty chunk buffer initialized with `T::default()`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            buf: [T::default(); CHUNK_SIZE],
            len: 0,
        }
    }

    /// Resets the chunk buffer length to zero.
    pub fn clear(&mut self) {
        self.len = 0;
    }

    /// Returns the number of elements currently buffered.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Returns the fixed chunk capacity `CHUNK_SIZE`.
    #[must_use]
    pub const fn capacity(&self) -> usize {
        CHUNK_SIZE
    }

    /// Returns `true` if no elements are buffered.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Returns `true` if `len() == CHUNK_SIZE`.
    #[must_use]
    pub const fn is_full(&self) -> bool {
        self.len == CHUNK_SIZE
    }

    /// Appends `item` to the chunk, or returns `Err(InkError::CapacityExceeded)` if full.
    pub fn try_push(&mut self, item: T) -> Result<(), InkError> {
        let Some(slot) = self.buf.get_mut(self.len) else {
            return Err(InkError::CapacityExceeded);
        };
        *slot = item;
        self.len += 1;
        Ok(())
    }

    /// Returns a slice of the currently buffered elements.
    #[must_use]
    pub fn as_slice(&self) -> &[T] {
        self.buf.get(..self.len).unwrap_or(&[])
    }

    /// Drains up to `out.len()` elements from the front of the buffer into `out` in FIFO order,
    /// compacting any remaining elements to the front. Returns the number of drained elements.
    pub fn drain_into(&mut self, out: &mut [T]) -> usize {
        let count = self.len.min(out.len());
        if count == 0 {
            return 0;
        }
        if let (Some(src), Some(dst)) = (self.buf.get(..count), out.get_mut(..count)) {
            dst.copy_from_slice(src);
        }
        let remaining = self.len - count;
        if remaining > 0 {
            if let Some(valid) = self.buf.get_mut(..self.len) {
                valid.copy_within(count.., 0);
            }
        }
        self.len = remaining;
        count
    }
}

/// Pre-allocated hot-path scratch workspace reused across every 240 Hz sample and stroke.
///
/// Allocated once before a stroke begins via [`HotPathScratch::new`]. Calling [`HotPathScratch::reset`]
/// and the capacity-guarded `try_push_*` helpers guarantees zero heap allocations during live
/// drawing.
#[derive(Debug)]
pub struct HotPathScratch {
    /// Sliding ring of raw 240 Hz input samples (~1.06 s at 240 Hz).
    pub raw_tail: FixedRing<RawTouchSample, RAW_TAIL_CAPACITY>,
    /// Sliding ring of cleaned 3-channel samples.
    pub clean_tail: FixedRing<CleanSample, CLEAN_TAIL_CAPACITY>,
    /// Sliding window of stroke points for online 3D RDP simplification.
    pub rdp_window: FixedRing<StrokePoint, RDP_WINDOW_CAPACITY>,
    /// Pre-allocated left ribbon contour points (`capacity = 512`).
    pub scratch_left: Vec<[f64; 2]>,
    /// Pre-allocated right ribbon contour points (`capacity = 512`).
    pub scratch_right: Vec<[f64; 2]>,
    /// Pre-allocated lightweight 24-byte ribbon vertices (`capacity = 4096`).
    pub scratch_vertices_ribbon: Vec<InkRibbonVertex>,
    /// Pre-allocated full 56-byte GPU vertices (`capacity = 2048`).
    pub scratch_vertices_full: Vec<InkVertex>,
    /// Pre-allocated triangle index buffer (`capacity = 12288`).
    pub scratch_indices: Vec<u32>,
}

impl Default for HotPathScratch {
    fn default() -> Self {
        Self::new()
    }
}

impl HotPathScratch {
    /// Allocates all hot-path scratch buffers once with their canonical capacities.
    #[must_use]
    pub fn new() -> Self {
        Self {
            raw_tail: FixedRing::new(),
            clean_tail: FixedRing::new(),
            rdp_window: FixedRing::new(),
            scratch_left: Vec::with_capacity(SCRATCH_SIDE_CAPACITY),
            scratch_right: Vec::with_capacity(SCRATCH_SIDE_CAPACITY),
            scratch_vertices_ribbon: Vec::with_capacity(SCRATCH_RIBBON_VERTICES_CAPACITY),
            scratch_vertices_full: Vec::with_capacity(SCRATCH_FULL_VERTICES_CAPACITY),
            scratch_indices: Vec::with_capacity(SCRATCH_INDICES_CAPACITY),
        }
    }

    /// Clears all ring buffers and scratch vectors while preserving their allocated capacities.
    pub fn reset(&mut self) {
        self.raw_tail.clear();
        self.clean_tail.clear();
        self.rdp_window.clear();
        self.scratch_left.clear();
        self.scratch_right.clear();
        self.scratch_vertices_ribbon.clear();
        self.scratch_vertices_full.clear();
        self.scratch_indices.clear();
    }

    /// Pushes a left-contour point without reallocating.
    pub fn try_push_left(&mut self, point: [f64; 2]) -> Result<(), InkError> {
        try_push_within_cap(&mut self.scratch_left, SCRATCH_SIDE_CAPACITY, point)
    }

    /// Pushes a right-contour point without reallocating.
    pub fn try_push_right(&mut self, point: [f64; 2]) -> Result<(), InkError> {
        try_push_within_cap(&mut self.scratch_right, SCRATCH_SIDE_CAPACITY, point)
    }

    /// Pushes a lightweight 24-byte [`InkRibbonVertex`] without reallocating.
    pub fn try_push_ribbon_vertex(&mut self, vertex: InkRibbonVertex) -> Result<(), InkError> {
        try_push_within_cap(
            &mut self.scratch_vertices_ribbon,
            SCRATCH_RIBBON_VERTICES_CAPACITY,
            vertex,
        )
    }

    /// Pushes a full 56-byte [`InkVertex`] without reallocating.
    pub fn try_push_full_vertex(&mut self, vertex: InkVertex) -> Result<(), InkError> {
        try_push_within_cap(
            &mut self.scratch_vertices_full,
            SCRATCH_FULL_VERTICES_CAPACITY,
            vertex,
        )
    }

    /// Pushes a triangle vertex index without reallocating.
    pub fn try_push_index(&mut self, index: u32) -> Result<(), InkError> {
        try_push_within_cap(&mut self.scratch_indices, SCRATCH_INDICES_CAPACITY, index)
    }
}

#[inline]
fn try_push_within_cap<T>(vec: &mut Vec<T>, nominal_cap: usize, item: T) -> Result<(), InkError> {
    if vec.len() >= nominal_cap || vec.len() >= vec.capacity() {
        return Err(InkError::CapacityExceeded);
    }
    vec.push(item);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_ring_wraparound_and_zero_panic() {
        let mut ring = FixedRing::<u32, 4>::new();
        assert_eq!(ring.capacity(), 4);
        assert!(ring.is_empty());
        assert!(!ring.is_full());
        assert_eq!(ring.first(), None);
        assert_eq!(ring.last(), None);
        assert_eq!(ring.pop_front(), None);
        assert_eq!(ring.get(0), None);
        assert_eq!(ring.get(usize::MAX), None);

        for i in 0_u32..10_000 {
            let evicted = ring.push_overwrite(i);
            if i < 4 {
                assert_eq!(evicted, None);
            } else {
                assert_eq!(evicted, Some(i - 4));
            }
            assert_eq!(ring.get(usize::MAX), None);
        }

        assert!(ring.is_full());
        assert_eq!(ring.len(), 4);
        assert_eq!(ring.first(), Some(&9996));
        assert_eq!(ring.last(), Some(&9999));

        let collected: Vec<u32> = ring.iter().copied().collect();
        assert_eq!(collected, vec![9996, 9997, 9998, 9999]);

        if let Some(slot) = ring.get_mut(1) {
            *slot = 42;
        }
        assert_eq!(ring.get(1), Some(&42));

        assert_eq!(ring.pop_front(), Some(9996));
        assert_eq!(ring.pop_front(), Some(42));
        assert_eq!(ring.push_overwrite(10_000), None);
        assert_eq!(ring.len(), 3);
        let remaining: Vec<u32> = ring.iter().copied().collect();
        assert_eq!(remaining, vec![9998, 9999, 10_000]);

        assert_eq!(ring.pop_front(), Some(9998));
        assert_eq!(ring.pop_front(), Some(9999));
        assert_eq!(ring.pop_front(), Some(10_000));
        assert_eq!(ring.pop_front(), None);
        assert!(ring.is_empty());

        // Zero-capacity ring must never panic or divide by zero.
        let mut zero_ring = FixedRing::<u32, 0>::new_with(7);
        assert_eq!(zero_ring.capacity(), 0);
        assert!(zero_ring.is_empty());
        assert!(zero_ring.is_full());
        assert_eq!(zero_ring.push_overwrite(1), None);
        assert_eq!(zero_ring.len(), 0);
        assert_eq!(zero_ring.get(0), None);
        assert_eq!(zero_ring.get_mut(0), None);
        assert_eq!(zero_ring.get(usize::MAX), None);
        assert_eq!(zero_ring.first(), None);
        assert_eq!(zero_ring.last(), None);
        assert_eq!(zero_ring.pop_front(), None);
        assert_eq!(zero_ring.iter().count(), 0);
        zero_ring.clear();
        assert!(zero_ring.is_empty());
    }

    #[test]
    fn scratch_slab_capacity_and_zero_realloc() {
        let mut slab = ScratchSlab::<u32>::with_capacity(4);
        assert_eq!(slab.capacity(), 4);
        assert_eq!(slab.remaining(), 4);
        assert!(slab.is_empty());

        let ptr_before = slab.as_slice().as_ptr();
        assert_eq!(slab.try_push(10), Ok(0));
        assert_eq!(slab.try_push(20), Ok(1));
        assert_eq!(slab.remaining(), 2);

        // Exceeding remaining capacity fails atomically without modifying length or reallocating.
        assert_eq!(
            slab.try_extend_from_slice(&[30, 40, 50]),
            Err(InkError::CapacityExceeded)
        );
        assert_eq!(slab.len(), 2);
        assert_eq!(slab.as_slice(), &[10, 20]);

        assert_eq!(slab.try_extend_from_slice(&[30, 40]), Ok(()));
        assert_eq!(slab.remaining(), 0);
        assert_eq!(slab.try_push(50), Err(InkError::CapacityExceeded));
        assert_eq!(slab.as_slice().as_ptr(), ptr_before);

        if let Some(v) = slab.get_mut(2) {
            *v = 35;
        }
        assert_eq!(slab.get(2), Some(&35));
        assert_eq!(slab.get(99), None);

        slab.truncate(2);
        assert_eq!(slab.as_slice(), &[10, 20]);

        let mut cloned = slab.clone();
        assert_eq!(cloned.capacity(), 4);
        assert_eq!(cloned.try_push(30), Ok(2));

        slab.clear();
        assert!(slab.is_empty());
        assert_eq!(slab.remaining(), 4);
        assert_eq!(slab.as_slice().as_ptr(), ptr_before);
    }

    #[test]
    fn chunk_buffer_capacity_and_fifo_drain() {
        let mut chunk = ChunkBuffer::<u32, 4>::new();
        assert_eq!(chunk.capacity(), 4);
        assert!(chunk.is_empty());
        assert!(!chunk.is_full());

        for v in 1_u32..=4 {
            assert_eq!(chunk.try_push(v), Ok(()));
        }
        assert!(chunk.is_full());
        assert_eq!(chunk.try_push(5), Err(InkError::CapacityExceeded));
        assert_eq!(chunk.as_slice(), &[1, 2, 3, 4]);

        let mut out = [0_u32; 2];
        assert_eq!(chunk.drain_into(&mut out), 2);
        assert_eq!(out, [1, 2]);
        assert_eq!(chunk.as_slice(), &[3, 4]);

        let mut empty_out: [u32; 0] = [];
        assert_eq!(chunk.drain_into(&mut empty_out), 0);
        assert_eq!(chunk.as_slice(), &[3, 4]);

        let mut larger_out = [0_u32; 5];
        assert_eq!(chunk.drain_into(&mut larger_out), 2);
        assert_eq!(larger_out[..2], [3, 4]);
        assert!(chunk.is_empty());

        // Zero-sized chunk buffer never panics.
        let mut zero_chunk = ChunkBuffer::<u32, 0>::new();
        assert!(zero_chunk.is_empty());
        assert!(zero_chunk.is_full());
        assert_eq!(zero_chunk.try_push(1), Err(InkError::CapacityExceeded));
        assert_eq!(zero_chunk.drain_into(&mut out), 0);
    }

    #[test]
    fn hot_path_scratch_preserves_capacities_and_guards_overflow() {
        let mut scratch = HotPathScratch::new();
        assert!(scratch.scratch_left.capacity() >= SCRATCH_SIDE_CAPACITY);
        assert!(scratch.scratch_right.capacity() >= SCRATCH_SIDE_CAPACITY);
        assert!(scratch.scratch_vertices_ribbon.capacity() >= SCRATCH_RIBBON_VERTICES_CAPACITY);
        assert!(scratch.scratch_vertices_full.capacity() >= SCRATCH_FULL_VERTICES_CAPACITY);
        assert!(scratch.scratch_indices.capacity() >= SCRATCH_INDICES_CAPACITY);

        let left_ptr = scratch.scratch_left.as_ptr();
        for i in 0..SCRATCH_SIDE_CAPACITY {
            assert_eq!(scratch.try_push_left([i as f64, 0.0]), Ok(()));
        }
        assert_eq!(
            scratch.try_push_left([0.0, 0.0]),
            Err(InkError::CapacityExceeded)
        );
        assert_eq!(scratch.scratch_left.as_ptr(), left_ptr);

        assert_eq!(scratch.try_push_right([1.0, 2.0]), Ok(()));
        assert_eq!(
            scratch.try_push_ribbon_vertex(InkRibbonVertex::default()),
            Ok(())
        );
        assert_eq!(scratch.try_push_full_vertex(InkVertex::default()), Ok(()));
        assert_eq!(scratch.try_push_index(0), Ok(()));
        scratch.raw_tail.push_overwrite(RawTouchSample::default());

        scratch.reset();
        assert!(scratch.raw_tail.is_empty());
        assert!(scratch.clean_tail.is_empty());
        assert!(scratch.rdp_window.is_empty());
        assert_eq!(scratch.scratch_left.len(), 0);
        assert_eq!(scratch.scratch_right.len(), 0);
        assert_eq!(scratch.scratch_vertices_ribbon.len(), 0);
        assert_eq!(scratch.scratch_vertices_full.len(), 0);
        assert_eq!(scratch.scratch_indices.len(), 0);
        assert_eq!(scratch.scratch_left.as_ptr(), left_ptr);
    }
}
