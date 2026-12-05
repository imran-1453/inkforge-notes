//! Hybrid Logical Clock (HLC) + OR-Set CRDT engine with causal per-user collaborative Undo/Redo.
//!
//! Owned by Dev B (Süleyman). See `docs/specs/07_crdt_sync_cloud_and_collab.md` (`T-033`).

use ink_contracts::HlcTimestamp;

/// Advances a local Hybrid Logical Clock given current wall-clock milliseconds.
#[must_use]
pub fn tick_hlc(prev: HlcTimestamp, now_wall_ms: u64) -> HlcTimestamp {
    if now_wall_ms > prev.wall_ms {
        HlcTimestamp {
            wall_ms: now_wall_ms,
            logical: 0,
            replica_id: prev.replica_id,
        }
    } else {
        HlcTimestamp {
            wall_ms: prev.wall_ms,
            logical: prev.logical.saturating_add(1),
            replica_id: prev.replica_id,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hlc_tick_is_strictly_monotonic_even_on_clock_skew() {
        let initial = HlcTimestamp {
            wall_ms: 1_000,
            logical: 0,
            replica_id: 7,
        };
        let skewed = tick_hlc(initial, 900);
        assert!(skewed > initial);
        assert_eq!(skewed.wall_ms, 1_000);
        assert_eq!(skewed.logical, 1);
    }
}
