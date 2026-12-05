//! Clean-room `.lnote` (`packageV2`) document container, compact binary stroke codec & Undo/Redo.
//!
//! Owned by Dev B (Süleyman). See `docs/specs/05_document_format_storage_and_undo.md` (`T-024`..`T-026`).

use serde::{Deserialize, Serialize};

/// Current `.lnote` container schema version.
pub const FORMAT_VERSION: u32 = 2;

/// Minimum reader version required to open a package without silent data loss.
pub const MIN_READER_VERSION: u32 = 2;

/// Top-level `manifest.lnm` guard written inside every `.lnote` container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageManifest {
    pub format_version: u32,
    pub min_reader: u32,
    pub writer_version: String,
    pub page_count: u32,
    pub pdf_count: u32,
    pub audio_count: u32,
}

impl PackageManifest {
    /// Checks whether a reader supporting `reader_version` can safely open this container.
    #[must_use]
    pub const fn is_readable_by(&self, reader_version: u32) -> bool {
        reader_version >= self.min_reader
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn min_reader_gate_blocks_outdated_clients() {
        let manifest = PackageManifest {
            format_version: FORMAT_VERSION,
            min_reader: MIN_READER_VERSION,
            writer_version: "0.1.0".to_string(),
            page_count: 1,
            pdf_count: 0,
            audio_count: 0,
        };
        assert!(!manifest.is_readable_by(1));
        assert!(manifest.is_readable_by(2));
    }
}
