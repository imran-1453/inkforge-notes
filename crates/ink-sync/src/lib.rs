//! Unified `CloudStorageAdapter` (CloudKit/WebDAV/Drive/OneDrive), Zstd chunk delta sync & collab.
//!
//! Owned by Dev B (Süleyman). See `docs/specs/07_crdt_sync_cloud_and_collab.md` (`T-034`..`T-036`).

use sha2::{Digest, Sha256};

/// Computes the canonical lowercase hex SHA-256 content address for a compressed `.lchunk` blob.
#[must_use]
pub fn chunk_content_hash(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use core::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_chunk_hash_matches_sha256_spec() {
        assert_eq!(
            chunk_content_hash(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
