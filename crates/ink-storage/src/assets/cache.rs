use std::collections::{btree_map::Entry, BTreeMap};

use super::{AssetCatalog, AssetEntry, AssetError, AssetKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CacheBucket {
    Templates,
    Covers,
    Stickers,
    Fonts,
}

type BucketEntries = BTreeMap<(AssetKind, String), Vec<u8>>;

/// Verified, purgeable downloads. This cache holds bytes only and cannot access note files.
#[derive(Debug)]
pub struct AssetCache {
    catalog: AssetCatalog,
    buckets: BTreeMap<CacheBucket, BucketEntries>,
}

impl AssetCache {
    #[must_use]
    pub fn new(catalog: AssetCatalog) -> Self {
        Self {
            catalog,
            buckets: BTreeMap::new(),
        }
    }

    #[must_use]
    pub fn catalog(&self) -> &AssetCatalog {
        &self.catalog
    }

    /// Loads a browsable asset. Calls the supplied transport on a cache miss.
    pub fn request(
        &mut self,
        kind: AssetKind,
        id: &str,
        fetch: impl FnOnce(&AssetEntry) -> Result<Vec<u8>, AssetError>,
    ) -> Result<&[u8], AssetError> {
        if kind == AssetKind::Font {
            return Err(AssetError::FontSelectionRequired);
        }
        self.load(kind, id, fetch)
    }

    /// Loads the font file after the user selects it.
    pub fn select_font(
        &mut self,
        id: &str,
        fetch: impl FnOnce(&AssetEntry) -> Result<Vec<u8>, AssetError>,
    ) -> Result<&[u8], AssetError> {
        self.load(AssetKind::Font, id, fetch)
    }

    /// Drops a single bucket and returns the number of cached bytes released.
    pub fn purge(&mut self, bucket: CacheBucket) -> usize {
        self.buckets
            .remove(&bucket)
            .into_iter()
            .flatten()
            .map(|(_, bytes)| bytes.len())
            .sum()
    }

    fn load(
        &mut self,
        kind: AssetKind,
        id: &str,
        fetch: impl FnOnce(&AssetEntry) -> Result<Vec<u8>, AssetError>,
    ) -> Result<&[u8], AssetError> {
        let entry = self.catalog.find(kind, id).ok_or(AssetError::NotFound)?;
        let bucket = match kind {
            AssetKind::Template => CacheBucket::Templates,
            AssetKind::Cover => CacheBucket::Covers,
            AssetKind::Sticker => CacheBucket::Stickers,
            AssetKind::FontPreview | AssetKind::Font => CacheBucket::Fonts,
        };
        let bytes = self.buckets.entry(bucket).or_default();
        match bytes.entry((kind, id.to_owned())) {
            Entry::Occupied(slot) => Ok(slot.into_mut()),
            Entry::Vacant(slot) => {
                let bytes = fetch(entry)?;
                entry.verify(&bytes)?;
                Ok(slot.insert(bytes))
            }
        }
    }
}
