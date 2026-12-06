//! Hybrid Logical Clock (HLC) + OR-Set CRDT engine with causal per-user collaborative Undo/Redo.
//!
//! Owned by Dev B (Süleyman). See `docs/specs/07_crdt_sync_cloud_and_collab.md` (`T-033`).

use ink_contracts::{HlcTimestamp, InkCoreError};

/// Maximum tolerated forward clock drift (60 seconds) from a remote replica.
pub const MAX_HLC_DRIFT_MS: u64 = 60_000;

/// Advances a local Hybrid Logical Clock strictly monotonically given current wall-clock ms.
///
/// Returns [`InkCoreError::CrdtMergeError`] if the 16-bit logical counter overflows (`u16::MAX`)
/// while wall-clock time has not advanced.
pub fn tick_hlc(prev: HlcTimestamp, now_wall_ms: u64) -> Result<HlcTimestamp, InkCoreError> {
    if now_wall_ms > prev.wall_ms {
        Ok(HlcTimestamp {
            wall_ms: now_wall_ms,
            logical: 0,
            replica_id: prev.replica_id,
        })
    } else {
        let Some(next_logical) = prev.logical.checked_add(1) else {
            return Err(InkCoreError::CrdtMergeError {
                detail: format!(
                    "HLC logical counter overflow at wall_ms={} for replica_id={}",
                    prev.wall_ms, prev.replica_id
                ),
            });
        };
        Ok(HlcTimestamp {
            wall_ms: prev.wall_ms,
            logical: next_logical,
            replica_id: prev.replica_id,
        })
    }
}

/// Merges a remote [`HlcTimestamp`] into the local clock while enforcing [`MAX_HLC_DRIFT_MS`]
/// and strict monotonicity.
pub fn receive_hlc(
    local: HlcTimestamp,
    remote: HlcTimestamp,
    now_wall_ms: u64,
) -> Result<HlcTimestamp, InkCoreError> {
    if remote.wall_ms > now_wall_ms.saturating_add(MAX_HLC_DRIFT_MS) {
        let remote_wall = remote.wall_ms;
        let detail = format!("remote HLC drift > {MAX_HLC_DRIFT_MS} ms ({remote_wall})");
        return Err(InkCoreError::CrdtMergeError { detail });
    }

    let max_wall = local.wall_ms.max(remote.wall_ms).max(now_wall_ms);
    let next_logical = if max_wall == local.wall_ms && max_wall == remote.wall_ms {
        local.logical.max(remote.logical).checked_add(1)
    } else if max_wall == local.wall_ms {
        local.logical.checked_add(1)
    } else if max_wall == remote.wall_ms {
        remote.logical.checked_add(1)
    } else {
        Some(0)
    };

    let Some(logical) = next_logical else {
        return Err(InkCoreError::CrdtMergeError {
            detail: format!("HLC logical counter overflow during receive at wall_ms={max_wall}"),
        });
    };

    Ok(HlcTimestamp {
        wall_ms: max_wall,
        logical,
        replica_id: local.replica_id,
    })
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
        let skewed = tick_hlc(initial, 900).expect("skewed tick should succeed");
        assert!(skewed > initial);
        assert_eq!(skewed.wall_ms, 1_000);
        assert_eq!(skewed.logical, 1);
    }

    #[test]
    fn hlc_tick_rejects_logical_counter_overflow() {
        let saturated = HlcTimestamp {
            wall_ms: 5_000,
            logical: u16::MAX,
            replica_id: 3,
        };
        assert!(matches!(
            tick_hlc(saturated, 5_000),
            Err(InkCoreError::CrdtMergeError { .. })
        ));
    }

    #[test]
    fn hlc_receive_advances_on_ahead_remote_clock() {
        let local = HlcTimestamp {
            wall_ms: 10_000,
            logical: 2,
            replica_id: 1,
        };
        let remote = HlcTimestamp {
            wall_ms: 12_500,
            logical: 4,
            replica_id: 2,
        };
        let merged = receive_hlc(local, remote, 10_100).expect("within drift budget");
        assert_eq!(merged.wall_ms, 12_500);
        assert_eq!(merged.logical, 5);
        assert_eq!(merged.replica_id, 1);
    }

    #[test]
    fn hlc_receive_rejects_excessive_future_drift() {
        let local = HlcTimestamp {
            wall_ms: 10_000,
            logical: 0,
            replica_id: 1,
        };
        let far_future = HlcTimestamp {
            wall_ms: 10_000 + MAX_HLC_DRIFT_MS + 1,
            logical: 0,
            replica_id: 9,
        };
        assert!(matches!(
            receive_hlc(local, far_future, 10_000),
            Err(InkCoreError::CrdtMergeError { .. })
        ));
    }

    #[test]
    fn hlc_receive_merges_equal_wall_clocks_monotonically() {
        let local = HlcTimestamp {
            wall_ms: 20_000,
            logical: 3,
            replica_id: 1,
        };
        let remote = HlcTimestamp {
            wall_ms: 20_000,
            logical: 8,
            replica_id: 2,
        };
        let merged = receive_hlc(local, remote, 19_950).expect("equal wall merge");
        assert_eq!(merged.wall_ms, 20_000);
        assert_eq!(merged.logical, 9);
        assert_eq!(merged.replica_id, 1);
    }
}
