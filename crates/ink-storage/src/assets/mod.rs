//! On-demand assets fetched through the caller's transport and cached in memory.

mod cache;
mod manifest;

pub use cache::{AssetCache, CacheBucket};
pub use manifest::{AssetCatalog, AssetEntry, AssetKind};

#[derive(Debug, thiserror::Error)]
pub enum AssetError {
    #[error("invalid catalog JSON: {0}")]
    InvalidJson(#[from] serde_json::Error),
    #[error("invalid or duplicate asset catalog entry: {0}")]
    InvalidEntry(String),
    #[error("asset is absent from the catalog")]
    NotFound,
    #[error("asset could not be downloaded")]
    Unavailable,
    #[error("downloading a font requires an explicit selection")]
    FontSelectionRequired,
    #[error("asset checksum does not match the catalog")]
    ChecksumMismatch,
    #[error("asset does not satisfy the catalog image policy")]
    InvalidImage,
}
