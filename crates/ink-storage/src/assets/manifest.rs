use ink_doc::chunk_store::sha256_hex;
use ink_doc::manifest::{is_safe_id, is_valid_sha256_hex};
use serde::{Deserialize, Serialize};

use super::AssetError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AssetKind {
    Template,
    Cover,
    Sticker,
    FontPreview,
    Font,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct AssetEntry {
    pub id: String,
    pub kind: AssetKind,
    pub sha256: String,
}

/// Metadata for on-demand assets. Font previews and font files can share an ID.
#[derive(Debug)]
pub struct AssetCatalog(Vec<AssetEntry>);

impl AssetCatalog {
    /// Parses a JSON array of catalog entries.
    pub fn from_json(json: &str) -> Result<Self, AssetError> {
        Self::new(serde_json::from_str(json)?)
    }

    pub fn new(mut entries: Vec<AssetEntry>) -> Result<Self, AssetError> {
        entries.sort_unstable_by(|a, b| a.key().cmp(&b.key()));
        let mut previous = None;
        for entry in &entries {
            let key = entry.key();
            if previous == Some(key)
                || !is_safe_id(&entry.id)
                || !is_valid_sha256_hex(&entry.sha256)
            {
                return Err(AssetError::InvalidEntry(entry.id.clone()));
            }
            previous = Some(key);
        }
        Ok(Self(entries))
    }

    #[must_use]
    pub fn entries(&self) -> &[AssetEntry] {
        &self.0
    }

    pub(super) fn find(&self, kind: AssetKind, id: &str) -> Option<&AssetEntry> {
        let index = self
            .0
            .binary_search_by(|entry| entry.key().cmp(&(kind, id)))
            .ok()?;
        self.0.get(index)
    }
}

impl AssetEntry {
    fn key(&self) -> (AssetKind, &str) {
        (self.kind, &self.id)
    }

    /// Checks the catalog digest and image container policy without decoding pixels.
    pub(super) fn verify(&self, bytes: &[u8]) -> Result<(), AssetError> {
        if sha256_hex(bytes) != self.sha256 {
            return Err(AssetError::ChecksumMismatch);
        }

        match self.kind {
            AssetKind::Sticker => check_sticker(bytes).ok_or(AssetError::InvalidImage),
            AssetKind::FontPreview => check_preview(bytes).ok_or(AssetError::InvalidImage),
            _ => Ok(()),
        }
    }
}

fn check_sticker(bytes: &[u8]) -> Option<()> {
    let (size, chunks) = bytes.strip_prefix(b"RIFF")?.split_first_chunk::<4>()?;
    if usize::try_from(u32::from_le_bytes(*size)).ok()? != chunks.len() {
        return None;
    }

    let mut chunks = chunks.strip_prefix(b"WEBP")?;
    let mut canvas = None;
    let mut image = None;
    while !chunks.is_empty() {
        let (tag, rest) = chunks.split_first_chunk::<4>()?;
        let (size, rest) = rest.split_first_chunk::<4>()?;
        let size = usize::try_from(u32::from_le_bytes(*size)).ok()?;
        let payload = rest.get(..size)?;
        chunks = rest.get(size.checked_add(size % 2)?..)?;
        match (tag, payload) {
            (
                b"VP8X",
                &[flags, 0, 0, 0, width_lo, width_mid, width_hi, height_lo, height_mid, height_hi],
            ) if image.is_none() && canvas.is_none() && flags & 0xc3 == 0 => {
                canvas = Some((
                    u32::from_le_bytes([width_lo, width_mid, width_hi, 0]),
                    u32::from_le_bytes([height_lo, height_mid, height_hi, 0]),
                ));
            }
            (b"VP8L", &[0x2f, a, b, c, d, _, ..]) if image.is_none() && d >> 5 == 0 => {
                let size = u32::from_le_bytes([a, b, c, d]);
                image = Some((size & 0x3fff, (size >> 14) & 0x3fff));
            }
            (b"ICCP" | b"EXIF" | b"XMP ", _) if canvas.is_some() => (),
            _ => return None,
        }
    }
    let (width_minus_one, height_minus_one) = image?;
    (width_minus_one < 512
        && height_minus_one < 512
        && canvas.is_none_or(|size| Some(size) == image))
    .then_some(())
}

fn check_preview(bytes: &[u8]) -> Option<()> {
    let header = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR")?;
    let (width, rest) = header.split_first_chunk::<4>()?;
    let (height, _) = rest.split_first_chunk::<4>()?;
    if !(1..=16_384).contains(&u32::from_be_bytes(*width)) || u32::from_be_bytes(*height) != 64 {
        return None;
    }

    let mut chunks = header.get(17..)?; // IHDR payload and CRC.
    let mut has_data = false;
    loop {
        let (size, rest) = chunks.split_first_chunk::<4>()?;
        let (tag, rest) = rest.split_first_chunk::<4>()?;
        let size = usize::try_from(u32::from_be_bytes(*size)).ok()?;
        chunks = rest.get(size.checked_add(4)?..)?;
        match tag {
            b"acTL" | b"fcTL" | b"fdAT" => return None,
            b"IDAT" => has_data |= size > 0,
            b"IEND" => return (has_data && size == 0 && chunks.is_empty()).then_some(()),
            _ => (),
        }
    }
}
