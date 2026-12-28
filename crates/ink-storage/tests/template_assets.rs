use ink_doc::chunk_store::sha256_hex;
use ink_storage::assets::{
    AssetCache, AssetCatalog, AssetEntry, AssetError, AssetKind, CacheBucket,
};

const STICKER: &[u8] =
    b"RIFF\x1a\0\0\0WEBPVP8L\x0d\0\0\0\x2f\0\0\0\x10\x07\x10\x11\x11\x88\x88\xfe\x07\0";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x01\0\0\0\x40\x08\0\0\0\0\xfe\x7a\x42\x9c\
    \0\0\0\x0cIDAT\x78\x9c\x63\x60\x18\x58\0\0\0\x80\0\x01\xf4\x12\xea\x19\0\0\0\0IEND\xae\x42\x60\x82";

fn entry(kind: AssetKind, bytes: &[u8]) -> AssetEntry {
    AssetEntry {
        id: "sample".into(),
        kind,
        sha256: sha256_hex(bytes),
    }
}

#[test]
fn catalog_rejects_bad_digests_and_duplicate_keys() {
    let cover = entry(AssetKind::Cover, b"cover");
    let mut invalid = cover.clone();
    invalid.sha256 = "xyz".into();
    assert!(AssetCatalog::new(vec![invalid]).is_err());
    assert!(AssetCatalog::new(vec![cover.clone(), cover]).is_err());
}

#[test]
fn rejected_payload_is_not_cached() {
    let catalog = AssetCatalog::new(vec![entry(AssetKind::Cover, b"cover")]).unwrap();
    let mut cache = AssetCache::new(catalog);
    assert!(matches!(
        cache.request(AssetKind::Cover, "sample", |_| Ok(b"corrupt".to_vec())),
        Err(AssetError::ChecksumMismatch)
    ));
    let verified = cache
        .request(AssetKind::Cover, "sample", |_| Ok(b"cover".to_vec()))
        .unwrap();
    assert_eq!(verified, b"cover");
}

#[test]
fn checks_image_container_dimensions_and_lossless_sticker_codec() {
    use AssetKind::{FontPreview, Sticker};
    let mut oversized = STICKER.to_vec();
    oversized[22] = 2; // Width minus one is 512.
    let mut lossy = STICKER.to_vec();
    lossy[15] = b' ';
    let mut short_preview = PNG.to_vec();
    short_preview[23] = 63;

    for (kind, bytes, valid) in [
        (Sticker, STICKER, true),
        (Sticker, oversized.as_slice(), false),
        (Sticker, lossy.as_slice(), false),
        (Sticker, &STICKER[..22], false),
        (FontPreview, PNG, true),
        (FontPreview, short_preview.as_slice(), false),
    ] {
        let catalog = AssetCatalog::new(vec![entry(kind, bytes)]).unwrap();
        let mut cache = AssetCache::new(catalog);
        assert_eq!(
            cache
                .request(kind, "sample", |_| Ok(bytes.to_vec()))
                .is_ok(),
            valid
        );
    }
}

#[test]
fn font_selection_and_each_cache_bucket_are_independent() {
    use AssetKind::{Cover, Font, FontPreview, Sticker, Template};
    let assets = [
        (Template, b"template".as_slice()),
        (Cover, b"cover".as_slice()),
        (Sticker, STICKER),
        (FontPreview, PNG),
        (Font, b"font".as_slice()),
    ];
    let entries: Vec<_> = assets
        .iter()
        .map(|&(kind, data)| entry(kind, data))
        .collect();
    let json = serde_json::to_string(&entries).unwrap();
    let catalog = AssetCatalog::from_json(&json).unwrap();
    let mut cache = AssetCache::new(catalog);

    assert!(matches!(
        cache.request(Font, "sample", |_| panic!(
            "browsing triggered a font download"
        )),
        Err(AssetError::FontSelectionRequired)
    ));
    for &(kind, bytes) in &assets[..4] {
        cache
            .request(kind, "sample", |_| Ok(bytes.to_vec()))
            .unwrap();
    }
    cache
        .select_font("sample", |_| Ok(b"font".to_vec()))
        .unwrap();

    for (bucket, bytes, kind) in [
        (CacheBucket::Stickers, STICKER, Sticker),
        (CacheBucket::Templates, b"template".as_slice(), Template),
        (CacheBucket::Covers, b"cover".as_slice(), Cover),
    ] {
        assert_eq!(cache.purge(bucket), bytes.len());
        assert!(cache
            .request(kind, "sample", |_| Err(AssetError::Unavailable))
            .is_err());
        cache
            .request(FontPreview, "sample", |_| {
                panic!("purge evicted the preview")
            })
            .unwrap();
        cache
            .select_font("sample", |_| panic!("purge evicted the font"))
            .unwrap();
    }
    assert_eq!(cache.purge(CacheBucket::Fonts), PNG.len() + b"font".len());
}
