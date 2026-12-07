# Spec 05: Belge Biçimi (`.lnote`), İkili Vuruş Kodeki, Undo/Redo, SQLite Depolama, Şablonlar ve Şifreli Kasa (`T-024`..`T-028`)

> **Sahip:** Dev B (Süleyman / `@Suleyman-k` — Core Data, Storage, Sync, PDF & Study Lead)
> **Kapsam:** `T-024`, `T-025`, `T-026`, `T-027`, `T-028`
> **Hedef Modüller:** `crates/ink-doc/`, `crates/ink-storage/`, `crates/ink-ffi/src/cold_path.rs`, `apple/InkForgeApp/Workspace/`, `apple/Extensions/ThumbnailExtension/`
> **Ortak Sözleşmeler:** [CONTRACTS.md](../CONTRACTS.md) *(özellikle Bölüm 8 Soğuk Yol UI/UX Sözleşmeleri)* · [00_MASTER_ARCHITECTURE.md](../00_MASTER_ARCHITECTURE.md) · [TASKBOARD.md](../TASKBOARD.md) · [09_ui_ux_design_system.md](./09_ui_ux_design_system.md)
> **Temiz Oda (Clean-Room) İlkesi:** %100 özgün mimari ve kaynak tasarım. Harici ürünlere ait dekompile kod, paket/kaynak kimliği, gizli anahtar, telifli varlık veya yan yükleme artefaktı içermez.

---

## Genel Mimari ve Veri Akışı

Bu belirtim, **`inkforge-notes`** uygulamasının tüm kalıcılık, serileştirme, geri alma/ileri alma (Undo/Redo), yerel arama/indeksleme, prosedürel kağıt şablonları ve kriptografik kasa katmanlarını tanımlar. Tüm çekirdek iş mantığı **Rust** (`crates/ink-doc`, `crates/ink-storage`) üzerinde platformdan bağımsız yazılır; Windows PC'de `cargo test` ile uçtan uca doğrulanır ve soğuk yol (cold-path) **UniFFI** sözleşmesiyle ince Swift 6 / iPadOS kabuğuna (ve ileride Android/Kotlin'e) bağlanır.

```mermaid
flowchart TD
    subgraph SwiftUI["İnce Swift 6 Kabuğu (iPadOS HIG + Liquid Glass)"]
        WS["Adaptif Workspace & 5-Kategorili Ayarlar\n(CompositionalLayout / LazyVGrid + Alternate Icons)"]
        TPL_UI["50/50 CreateNoteDialog & Dual-CTA Switcher\n(Canlı Vektör Kağıt Önizleme + Sadece Bu / Tüm Sayfalar)"]
        QL["ThumbnailExtension.appex\n(O(1) QuickLook < 15 MB RAM)"]
        VUI["VaultUnlockSheet + Keychain/Enclave"]
    end

    subgraph RustStorage["crates/ink-storage + ink-ffi/cold_path (Rust)"]
        META["SQLite WAL + FTS5 + R-Tree + UI Tercihleri\n(meta.sqlite + LexoRank + Cold-Path UniFFI)"]
        TPL["Prosedürel Vektör Şablon Motoru\n(< 20 KB JSON -> Vektör Primitifleri)"]
        VAULT["Kriptografik Kasa\n(Argon2id + MEK/DEK + ChaCha20-Poly1305)"]
    end

    subgraph RustDoc["crates/ink-doc (Rust)"]
        PKG["LnotePackager (packageV2)\nmanifest.lnm + basenote.json + Atomic I/O"]
        CODEC["Kompakt İkili Vuruş Kodeki\n(SoA Delta + Varint + Zstd, %45+ tasarruf)"]
        UNDO["Arena Tabanlı Undo/Redo\n(13 Komut + Ring Buffer + CRDT OpId)"]
    end

    subgraph Disk["Disk / APFS Kapsayıcı (.lnote/)"]
        D_MAN["manifest.lnm (minReader kapısı)"]
        D_BASE["basenote.json + thumb.webp"]
        D_PAGE["pages/<ulid>.lpage"]
        D_CHUNK["chunks/<sha256>.zst (opsiyonel AEAD)"]
        D_PDF["pdfs/<sha256>.pdf (deduplicated)"]
    end

    WS <--> META
    TPL_UI <--> TPL
    WS <--> TPL
    VUI <--> VAULT
    WS --> PKG
    UNDO --> PKG
    PKG --> CODEC
    CODEC --> VAULT
    PKG --> D_MAN
    PKG --> D_BASE
    PKG --> D_PAGE
    PKG --> D_CHUNK
    PKG --> D_PDF
    QL -->|"O(1) doğrudan okuma"| D_BASE
```

### Görev Haritası ve Bağımlılıklar

| Görev ID | Başlık | Crate / Modül | Ön Koşul | Bağlı Sonraki Görevler |
| :--- | :--- | :--- | :--- | :--- |
| **`T-024`** | Clean-Room `.lnote` `packageV2` Belge Kapsayıcısı | `crates/ink-doc/` | — *(Day-0 `ink-contracts` kilitli)* | `T-021`, `T-025`, `T-026`, `T-027`, `T-029`, `T-031`, `T-032`, `T-033`, `T-034`, `T-037` |
| **`T-025`** | Kompakt İkili Vuruş Kodeki (Delta + Zstd) | `crates/ink-doc/src/codec/` | `T-024` | `T-026`, `T-032`, `T-036`, `T-037` |
| **`T-026`** | Rust Arena Tabanlı Komut Undo/Redo Motoru | `crates/ink-doc/src/undo/` | `T-024`, `T-025` | `T-022`, `T-031`, `T-033` |
| **`T-027`** | Yerel SQLite (WAL/FTS5/R-Tree/LexoRank), UI/Kalem Ergonomisi Kalıcılığı, Adaptif Workspace, 5-Kategorili Ayarlar & $O(1)$ QuickLook | `crates/ink-storage/`, `crates/ink-ffi/src/cold_path.rs`, `apple/InkForgeApp/Workspace/`, `apple/Extensions/ThumbnailExtension/` | `T-024` | `T-023`, `T-028`, `T-029`, `T-031`, `T-034`, `T-037`, `T-039`, `T-042` |
| **`T-028`** | Prosedürel Vektör Kağıt Şablon Motoru, 50/50 Canlı Önizlemeli Not Oluşturma, Dual-CTA Şablon Değiştirici & Şifreli Kasa | `crates/ink-storage/src/{template,vault}/`, `apple/InkForgeApp/Workspace/{Templates,Vault}/` | `T-027` | `T-032`, `T-042` |

---

## `T-024`: Clean-Room `.lnote` `packageV2` Belge Kapsayıcısı (`crates/ink-doc/`)

### 1. Görev Özeti & Kapsam

Tek dosyalı dev ZIP arşivleri her küçük kalem darbesinde yüzlerce megabaytlık gömülü PDF'leri yeniden sıkıştırmak zorunda bırakır, iCloud/bulut eşitlemesini hantallaştırır ve yazım sırasında elektrik/çökme anında tüm notu bozma riski taşır. **`T-024`**, Apple ekosisteminde tek belge gibi görünen (`com.apple.package`, tek kanonik UTI: **`com.inkforge.lnote`**) ve paylaşım/Android aktarımı için tek dosyalı `.lnotezip` ZIP zarfına sarılabilen temiz oda **`.lnote` `packageV2`** kapsayıcısını inşa eder.

**Kapsam:**
- **Dizin Paketi (`packageV2`) + Paylaşım Zarfı (`ZipEnvelope`):** Diskte klasör olarak duran atomik paket; paylaşım/AirDrop/Android aktarımı için ZIP zarfına tek çağrıda paketleme ve geri açma.
- **İleriye Dönük Uyumluluk Kapısı (`manifest.lnm`):** `formatVersion` ve `minReader` denetimi — eski bir uygulama sürümü daha yeni bir paket şemasını sessizce açıp veriyi bozamaz; açık `UnsupportedFormat { required_reader, max_supported }` hatası döner.
- **Hızlı Kısmi Üstveri Güncelleme (`basenote.json`):** Başlık, kapak, kilit durumu, favori veya küçük resim (`thumb.webp`) değiştiğinde sayfalara (`pages/`) ve PDF'lere (`pdfs/`) hiç dokunmadan yalnızca `basenote.json` atomik olarak güncellenir.
- **İçerik-Adresli (Content-Addressed) Depolama & PDF Tekilleştirme:** Tüm vuruş yığınları ve ek medya `chunks/<sha256>.zst` altında, içe aktarılan ham PDF'ler ise `pdfs/<sha256>.pdf` altında SHA-256 içerik adresiyle saklanır. Sayfalar PDF baytlarını kopyalamaz; yalnızca `PdfPagePointer { pdf_hash, page_index }` referansı tutar. 500 sayfalık bir PDF'ten 50 sayfa çoğaltılsa bile disk kullanımı `0 bayt` artar!
- **Yazım Doğrulama ve Kurtarma Zırhı:** Her sayfada `stroke_count_before_saving` bütünlük koruyucusu, atomik `temp -> write -> fsync -> rename -> dir_fsync` yazım protokolü, kayıt sonrası anlık sağlık doğrulaması (`verify_package_health`), yetersiz disk alanı ön kontrolü ve hasar durumunda otomatik yedek/kurtarma kopyası (`recovery/`).

### 2. Kesin Dosya & Modül Haritası

```text
crates/ink-doc/
├── Cargo.toml
└── src/
    ├── lib.rs              # Public crate facade & UniFFI cold-path export noktaları
    ├── error.rs            # DocError enum (15 deterministik hata durumu)
    ├── format.rs           # OnDiskFormat algılama (PackageV2 / ZipEnvelope / NotDownloaded / Invalid)
    ├── manifest.rs         # LnoteManifest (manifest.lnm) + minReader sürüm kapısı
    ├── basenote.rs         # BaseNote (basenote.json) + hızlı kısmi güncelleme
    ├── page.rs             # PageRecord (pages/<ulid>.lpage), LayerRecord, PdfPagePointer
    ├── chunk_store.rs      # Content-addressed chunks/<sha256>.zst & pdfs/<sha256>.pdf + GC
    ├── atomic_io.rs        # Atomik temp + fsync + rename + parent-dir fsync + disk-space guard
    ├── packager.rs         # LnotePackager: open, save_full, save_dirty_pages, save_basenote_only, verify
    ├── zip_envelope.rs     # PackageV2 <-> single-file .lnote ZIP zarfı (zip-slip & zip-bomb korumalı)
    └── recovery.rs         # Post-save sağlık kontrolü, spare-copy kurtarma, sayfa kurtarma tarayıcısı

crates/ink-doc/tests/
└── packager_tests.rs       # Atomik yazım, çökme simülasyonu, minReader, PDF dedup, zip-slip testleri
```

**Disk Üzerindeki `.lnote` `packageV2` Dizin Düzeni (Nesil-Damgalı Atomik Çok-Dosyalı Kayıt):**

```text
DersNotlari.lnote/                                  # Kanonik UTI: com.inkforge.lnote (com.apple.package)
├── manifest.lnm                                    # JSON (camelCase): formatVersion, minReader, activeGeneration (ATOMİK COMMIT NOKTASI!)
├── basenote.v{gen}.json                            # Nesil-damgalı hafif üstveri (eski/legacy paketlerde basenote.json okuma uyumlu)
├── thumb.webp                                      # O(1) QuickLook önizleme görseli (<= 512x512 px, < 40 KB)
├── pages/
│   ├── p<ulid>.v{gen}.lpage                        # Nesil-damgalı sayfa üstverisi + katmanlar + chunk SHA-256 referansları
│   └── ...                                         # (eski/legacy paketlerde <ulid>.lpage geri-okuma uyumlu)
├── chunks/
│   ├── 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08.zst  # T-025 değişmez ikili vuruş/medya
│   └── ...
├── pdfs/
│   └── e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855.pdf  # Değiştirilmez kaynak PDF
└── audio/
    └── 01J9X7M0...laudio                           # T-037 ses kaydı üstverisi + segment manifesti
```
*(Not: `crates/ink-doc/Cargo.toml` içinde `[dev-dependencies]` altında `tempfile` kilidi hazırdır. `zip_envelope.rs` ek harici crate gerektirmemek için saf Rust stored-ZIP + CRC-32 zarfı kullanır veya ek `zip` bağımlılığı gerekirse ayrı çift onaylı paylaşımlı `Cargo.toml`/`Cargo.lock` ön-PR'ıyla eklenir.)*

### 3. Tam Rust / JSON / Swift Veri Yapıları & API Sözleşmeleri

#### 3.1 Rust Çekirdek Veri Yapıları (`crates/ink-doc/src/`)

```rust
use serde::{Deserialize, Serialize};

pub const CURRENT_FORMAT_VERSION: u32 = 2;
pub const MAX_READABLE_FORMAT_VERSION: u32 = 2;
pub const MIN_WRITER_READER_VERSION: u32 = 2;

/// 26 karakterlik Crockford Base32 ULID sarmalayıcısı (ink-contracts ile paylaşılır)
pub type DocId = String;
pub type PageId = String;
pub type LayerId = String;
pub type StrokeId = String;
pub type Sha256Hex = String; // 64 küçük harfli hex karakter

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnDiskFormat {
    PackageV2,
    ZipEnvelope,
    NotDownloaded, // .icloud yer tutucu veya indirilmemiş bulut dosyası
    MissingOrInvalid,
}

/// Kanonik `manifest.lnm` yapısı — `crates/ink-doc/src/lib.rs` ve `CONTRACTS.md` §5.2 ile %100 hizalı!
/// JSON anahtarları kesin `camelCase`'tir; `schemaChecksum` ve `activeGeneration` geriye dönük opsiyoneldir.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PackageManifest {
    pub format: String,              // Sabit: "lnote-packageV2" (CONTRACTS.md §5.2)
    pub format_version: u32,         // 2
    pub min_reader: u32,             // İleri uyumluluk kapısı (2)
    pub writer_version: String,      // Örn: "inkforge-0.1.0"
    pub document_id: DocId,          // ULID
    pub written_at: String,          // ISO-8601 UTC (örn. "2026-12-05T13:00:00Z")
    pub page_count: u32,
    pub pdf_count: u32,
    pub audio_count: u32,
    pub encrypted_vault: bool,       // true ise chunks/* T-028 Vault AEAD zarflıdır
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_checksum: Option<Sha256Hex>, // Opsiyonel: basenote + sıralı page ID listesi SHA-256 özeti
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_generation: Option<u64>,     // Some(g) -> basenote.v{g}.json + pages/p{id}.v{g}.lpage (None -> legacy basenote.json)
}

pub type LnoteManifest = PackageManifest;

/// Hafif üstveri kaydı — `basenote.v{gen}.json` (CONTRACTS.md §5.3 BaseNoteMeta ile uyumlu)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BaseNoteMeta {
    pub document_id: DocId,
    pub title: String,
    pub doc_kind: DocumentKind,
    pub folder_id: Option<String>,
    pub order_key: String,               // T-027 LexoRank anahtarı
    pub cover_id: Option<String>,
    pub tags: Vec<String>,
    /// Yazım öncesi belge düzeyinde bütünlük bekçisi (CONTRACTS.md §5.3)
    pub stroke_count_before_saving: u64,
    pub page_order: Vec<PageId>,         // ULID listesi (LexoRank ile tutarlı)
    /// Her sayfanın etkin nesil numarası (yalnızca kirli sayfalar yeni v{gen} yazar; dokunulmayan sayfalar eski v{old} kalır!)
    #[serde(default)]
    pub page_generations: std::collections::BTreeMap<PageId, u64>,
    pub default_template: serde_json::Value, // T-028 PaperTemplateSpec
    pub thumb_file: Option<String>,      // Varsayılan: Some("thumb.webp")
    pub is_locked: bool,
    pub vault_header_chunk: Option<Sha256Hex>,
    pub scroll_bookmark: Option<ScrollState>,
    pub created_at_ms: i64,
    pub updated_hlc: ink_contracts::HlcTimestamp,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum DocumentKind {
    Notebook,
    QuickNote,
    Whiteboard,
    VoiceNote,
    FlashcardDeck,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PageOrderEntry {
    pub page_id: PageId,
    pub order_key: String, // T-027 LexoRank anahtarı
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScrollState {
    pub page_id: PageId,
    pub offset_x: f32,
    pub offset_y: f32,
    pub zoom_scale: f32,
}

/// PDF baytlarını çoğaltmadan sayfa bazlı kaynak PDF işaretçisi.
/// KRİTİK SÖZLEŞME KİLİDİ: Yeniden tanımlanmaz — doğrudan `crates/ink-contracts/src/lib.rs` içinden
/// yeniden ihraç edilir! JSON serileştirmesi kesin **`snake_case`** (`pdf_hash`, `page_index`) biçimindedir
/// (CONTRACTS.md §5.3 ve `crates/ink-contracts/src/lib.rs:355-359` ile %100 bit-birebir!).
pub use ink_contracts::PdfPagePointer;
// Kanonik JSON örneği (`manifest.lnm` camelCase vs. `PdfPagePointer` snake_case):
// manifest.lnm:
//   {"format":"lnote-packageV2","formatVersion":2,"minReader":2,"writerVersion":"inkforge-0.1.0",
//    "documentId":"01JFX9Q8A2K7M4P3R6V8W0Y2Z4","writtenAt":"2026-12-05T13:00:00Z",
//    "pageCount":1,"pdfCount":1,"audioCount":0,"encryptedVault":false,"activeGeneration":3}
// pdfPointer alanı (PageRecord içinde):
//   {"pdf_hash":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855","page_index":0}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PageRecord {
    pub id: PageId,
    pub width_pt: f32,
    pub height_pt: f32,
    pub rotation_deg: u16,                    // Yalnızca {0, 90, 180, 270}
    pub template_override: Option<serde_json::Value>,
    pub pdf_pointer: Option<PdfPagePointer>,
    pub expand_margins_pt: [f32; 4],          // [left, top, right, bottom]
    pub layers: Vec<LayerRecord>,
    pub attachment_chunk: Option<Sha256Hex>,  // chunks/<hash>.zst (T-031 ekleri)
    /// Yazım bütünlük bekçisi: diskten okunan toplam vuruş sayısı buna eşit olmalıdır!
    pub stroke_count_before_saving: u32,
    pub ocr_dirty: bool,
    pub edited_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LayerRecord {
    pub id: LayerId,
    pub name: String,
    pub visible: bool,
    pub locked: bool,
    pub opacity: f32,                         // [0.0, 1.0]
    pub stroke_chunk: Option<Sha256Hex>,      // chunks/<hash>.zst (T-025 ikili akışı)
    pub stroke_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageHealthReport {
    pub healthy: bool,
    pub missing_pages: Vec<PageId>,
    pub missing_chunks: Vec<Sha256Hex>,
    pub missing_pdfs: Vec<Sha256Hex>,
    pub stroke_count_mismatches: Vec<(PageId, u32, u32)>, // (page_id, expected, actual)
    pub orphan_chunks: Vec<Sha256Hex>,
}

#[derive(Debug, thiserror::Error)]
pub enum DocError {
    #[error("unsupported format: package requires minReader >= {required_reader}, supported <= {max_supported}")]
    UnsupportedFormat { required_reader: u32, max_supported: u32 },
    #[error("missing manifest.lnm")]
    MissingManifest,
    #[error("malformed manifest: {0}")]
    MalformedManifest(String),
    #[error("missing basenote.json")]
    MissingBaseNote,
    #[error("malformed basenote: {0}")]
    MalformedBaseNote(String),
    #[error("missing page file: {0}")]
    MissingPage(PageId),
    #[error("malformed page {0}: {1}")]
    MalformedPage(PageId, String),
    #[error("missing content-addressed chunk: {0}")]
    MissingChunk(Sha256Hex),
    #[error("chunk integrity mismatch for {hash}: expected sha256 did not match payload")]
    ChunkChecksumMismatch { hash: Sha256Hex },
    #[error("missing deduplicated PDF blob: {0}")]
    MissingPdf(Sha256Hex),
    #[error("stroke count mismatch on page {page_id}: expected {expected}, decoded {actual}")]
    StrokeCountMismatch { page_id: PageId, expected: u32, actual: u32 },
    #[error("insufficient disk space: free={free_bytes} B, required={required_bytes} B")]
    InsufficientDiskSpace { free_bytes: u64, required_bytes: u64 },
    #[error("zip security violation: {0}")]
    ZipSecurityViolation(String),
    #[error("post-save verification failed; spare recovery copy written to {recovery_path}")]
    PostSaveVerificationFailed { recovery_path: String, reason: String },
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

// Soğuk-yol UniFFI sınırında DocError -> ink_contracts::InkCoreError eşlemesi (CONTRACTS.md §7):
// UnsupportedFormat  -> InkCoreError::UnsupportedMinReader { required, current }
// StrokeCountMismatch -> InkCoreError::IntegrityMismatch { expected_strokes, actual_strokes }
// ChunkChecksumMismatch / Malformed* / Missing* -> InkCoreError::CorruptPackage { detail }
// Io / InsufficientDiskSpace -> InkCoreError::StorageIo { detail }
```

#### 3.2 `LnotePackager` API Sözleşmesi

```rust
pub struct LnotePackager;

impl LnotePackager {
    pub fn detect_format(path: &std::path::Path) -> OnDiskFormat;
    pub fn create_empty(package_dir: &std::path::Path, base: &BaseNoteMeta, first_page: &PageRecord) -> Result<LnoteManifest, DocError>;
    pub fn open_manifest(package_dir: &std::path::Path) -> Result<LnoteManifest, DocError>;
    pub fn open_basenote(package_dir: &std::path::Path) -> Result<BaseNoteMeta, DocError>;
    pub fn load_page(package_dir: &std::path::Path, page_id: &str) -> Result<PageRecord, DocError>;

    /// Yalnızca değişen (dirty) sayfaları + yeni chunk'ları yazar; değişmeyen sayfa ve PDF'lere dokunmaz!
    pub fn save_dirty_pages(
        package_dir: &std::path::Path,
        base: &BaseNoteMeta,
        dirty_pages: &[PageRecord],
        new_chunks: &[(Sha256Hex, Vec<u8>)],
        recovery_dir: &std::path::Path,
    ) -> Result<LnoteManifest, DocError>;

    /// Hızlı kısmi üstveri yazımı: yalnızca basenote.json + manifest.lnm güncellenir (< 2 ms)
    pub fn save_basenote_only(package_dir: &std::path::Path, base: &BaseNoteMeta) -> Result<LnoteManifest, DocError>;

    /// Ham PDF baytlarını SHA-256 ile tekilleştirerek pdfs/<sha256>.pdf altına kaydeder
    pub fn put_pdf_dedup(package_dir: &std::path::Path, pdf_bytes: &[u8]) -> Result<Sha256Hex, DocError>;

    /// Referanssız chunks/ ve pdfs/ dosyalarını güvenli çöp toplama (GC) ile temizler
    pub fn gc_unreferenced_blobs(package_dir: &std::path::Path) -> Result<usize, DocError>;

    /// Paket bütünlüğünü ve strokeCountBeforeSaving sayacını doğrular
    pub fn verify_health(package_dir: &std::path::Path, verify_chunk_hashes: bool) -> Result<PackageHealthReport, DocError>;

    /// Paylaşım/Android için tek dosyalı ZIP zarfına paketle ve geri aç
    pub fn export_zip_envelope(package_dir: &std::path::Path, out_zip_path: &std::path::Path) -> Result<u64, DocError>;
    pub fn import_zip_envelope(zip_path: &std::path::Path, dest_package_dir: &std::path::Path) -> Result<LnoteManifest, DocError>;
}
```

#### 3.3 Apple `Info.plist` UTI Beyanı (Swift Kabuğu — `apple/InkForgeApp/Info.plist` İle Birebir!)

> **Tek Kanonik UTI Kuralı:** Uygulama ve QuickLook uzantısı boyunca yalnızca **`com.inkforge.lnote`** kullanılır (`apple/InkForgeApp/Info.plist:56-88` ile %100 hizalı; eski `com.inkforge.notes.lnote` veya `com.inkforge.notes.lnote-zip` varyantları KULLANILMAZ). Tek dosyalı `.lnotezip` paylaşım zarfı `LnotePackager::detect_format` ve `ReceiveImportHub` tarafından dosya uzantısı + ZIP sihirli baytlarıyla (`PK\x03\x04`) algılanır.

```xml
<key>UTExportedTypeDeclarations</key>
<array>
  <dict>
    <key>UTTypeIdentifier</key><string>com.inkforge.lnote</string>
    <key>UTTypeDescription</key><string>InkForge Note Package</string>
    <key>UTTypeConformsTo</key>
    <array><string>com.apple.package</string></array>
    <key>UTTypeTagSpecification</key>
    <dict><key>public.filename-extension</key><array><string>lnote</string></array></dict>
  </dict>
</array>
```

### 4. Adım Adım Algoritma, Sabitler & Uç Durumlar

**Sabitler:**
- `ZSTD_COMPRESSION_LEVEL = 3` (yüksek açma hızı `> 400 MB/s`, iyi sıkıştırma oranı).
- `MIN_FREE_SPACE_FLOOR_BYTES = 50 * 1024 * 1024` (`50 MiB`).
- `ZIP_UNPACK_SPACE_MULTIPLIER = 2.0` (arşiv boyutunun en az 2× boş alan şartı).
- `MAX_ZIP_EXPANSION_RATIO = 100` (zip-bomb koruması).
- `MAX_ZIP_ENTRIES = 100_000`.

**Atomik Yazım Protokolü (`atomic_io::write_atomic`):**
1. Hedef dosya ile **aynı dosya sistemi bölümünde** (`parent_dir`) geçici dosya aç: `.<filename>.tmp.<ulid>`.
2. Tüm baytları yaz ve `file.sync_all()` (`fsync` / Windows `FlushFileBuffers`) çağır.
3. Geçici dosyayı kapat, ardından `std::fs::rename(tmp_path, target_path)` ile atomik değiştir.
4. POSIX (macOS/iOS/Linux/Android) üzerinde `parent_dir` klasör tanıtıcısına `fsync()` çağırarak dizin girişini kalıcılaştır.
5. Hata oluşursa `.tmp` dosyasını sil; eski sağlam dosya **asla** yarı-yazılı kalmaz.

**`save_dirty_pages` Nesil-Damgalı Atomik Çok-Dosyalı Kayıt Protokolü & Sağlık Doğrulama Sırası:**
> **Neden Sabit İsimli Üzerine Yazma Yasaktır?** `pages/<id>.lpage` ve `basenote.json` sabit isimle yerinde değiştirilirse `manifest.lnm` yazılmadan önce güç kesildiğinde eski manifest yeni sayfaların yarısıyla kalır ve belge tutarsızlaşır! Bunun yerine **nesil-damgalı kopyala-ve-değiştir (*copy-on-write generation swap*)** kullanılır:
1. **Ön Disk Alanı Denetimi & Yeni Nesil Numarası:** Yazılacak toplam bayt + `50 MiB` boş alan yoksa `Err(DocError::InsufficientDiskSpace)` dön. Mevcut `manifest.lnm` içindeki `active_generation.unwrap_or(0)` değerinden `new_gen = old_gen + 1` belirle.
2. **İçerik-Adresli Parçalar (Önce Değişmez Yapraklar!):** Her yeni `(sha256_hex, raw_payload)` için Zstd sıkıştır (eğer kasa açıksa `T-028` AEAD zarfıyla şifrele), dosya zaten `chunks/<sha256>.zst` olarak varsa **tekrar yazma (dedup!)**, yoksa `write_atomic` ile yaz (`fsync` + `dir_fsync`).
3. **Kirli Sayfalar (Yeni Nesil Dosyalarına!):** Eski `pages/p{id}.v{old}.lpage` dosyalarına **ASLA dokunulmaz**! Her kirli `PageRecord` için `stroke_count_before_saving = page.layers.iter().map(|l| l.stroke_count).sum()` değerini kilitle ve **`pages/p{id}.v{new_gen}.lpage`** dosyasına `write_atomic` ile yaz (`fsync` + `pages/` `dir_fsync`). `base.page_generations[page_id] = new_gen` güncelle (değişmeyen sayfalar eski `v{prev}` neslini korur!).
4. **Yeni Nesil Üstveri (`basenote.v{new_gen}.json`):** Eski `basenote.v{old_gen}.json` dosyasına **ASLA dokunulmaz**! Güncel `BaseNoteMeta` kaydı **`basenote.v{new_gen}.json`** dosyasına `write_atomic` ile yazılır (`fsync` + `dir_fsync`).
5. **Tek Atomik Commit Noktası (`manifest.lnm` Swap):** `active_generation = Some(new_gen)` ve güncel sayaçları taşıyan `manifest.lnm` en son `write_atomic` (`tmp -> fsync -> rename -> dir_fsync`) ile değiştirilir!
   - **Adım 5 öncesinde herhangi bir noktada güç kesilirse:** `manifest.lnm` hâlâ `old_gen` gösterir → okuyucu `basenote.v{old_gen}.json` ve tüm eski `pages/p{id}.v{old}.lpage` dosyalarını açarak **%100 eksiksiz eski belgeyi** kurtarır (yetim `v{new_gen}` dosyaları yok sayılır ve sonraki açılış/kayıtta temizlenir).
   - **Adım 5 sonrasında güç kesilirse:** tüm `chunks/`, yeni `pages/p{id}.v{new_gen}.lpage` ve `basenote.v{new_gen}.json` dosyaları zaten `fsync` ile kalıcılaştırılmıştır → okuyucu **%100 eksiksiz yeni belgeyi** açar!
6. **Commit Sonrası Eski Nesil Temizliği & Read-Back Doğrulama:** Adım 5 `dir_fsync` tamamlandıktan sonra artık `active_generation` ve `page_generations` tarafından referans verilmeyen eski `basenote.v{old}.json` ve eski `pages/p{id}.v{old}.lpage` dosyaları güvenle silinir. Ardından `manifest.lnm`, etkin `basenote.v{new_gen}.json` ve az önce yazılan kirli `pages/p{id}.v{new_gen}.lpage` dosyaları diskten geri okunur; her kirli sayfanın `stroke_count_before_saving` değeri ve chunk varlığı teyit edilir. Herhangi bir uyuşmazlık saptanırsa bellek içi sağlam anlık görüntü derhal `recovery_dir/<doc_id>_<timestamp>.lnote/` altına yedek kopya olarak yazılır ve `DocError::PostSaveVerificationFailed` dönülür — kullanıcının çizimi **asla sessizce kaybolmaz**.
   - *(Geriye dönük uyumluluk: `active_generation == None` olan legacy paketlerde okuyucu `basenote.json` ve `pages/<page_id>.lpage` yollarını okur; ilk kayıtta `activeGeneration: 1` düzenine atomik yükseltir.)*

**`minReader` İleriye Dönük Uyumluluk Kapısı:**
- `open_manifest()` ilk iş olarak `manifest.min_reader > MAX_READABLE_FORMAT_VERSION` koşulunu kontrol eder. True ise `basenote.json` veya sayfa ayrıştırmasına **hiç girmeden** `DocError::UnsupportedFormat` döner.

**Zip-Slip & Zip-Bomb Koruması (`zip_envelope.rs`):**
- Her ZIP girdisinin normalize edilmiş göreli yolu `..` bileşeni, kök `/` veya Windows sürücü öneki (`C:`) içeriyorsa derhal `Err(DocError::ZipSecurityViolation)` fırlatır.
- Toplam açılan bayt `archive_size * MAX_ZIP_EXPANSION_RATIO` veya boş disk alanını aşarsa akış kesilir ve kısmi geçici klasör silinir.

### 5. TDD Test Planı & Kabul Kriterleri

**Çalıştırma Komutu:**
```powershell
cargo test -p ink-doc --test packager_tests
```

| Test Adı | Senaryo | Kabul Kriteri |
| :--- | :--- | :--- |
| `test_package_v2_roundtrip` | Boş paket oluştur, 5 sayfa + 2 katman + chunk ekle, kapat ve geri aç | Tüm alanlar bit-birebir eşit; `verify_health().healthy == true` |
| `test_min_reader_forward_compat_gate` | `manifest.lnm` içinde `minReader: 99` yaz ve `open_manifest` çağır | `Err(DocError::UnsupportedFormat { required_reader: 99, max_supported: 2 })` |
| `test_pdf_deduplication_zero_growth` | 5 MB PDF ekle (`put_pdf_dedup`), 100 sayfaya `PdfPagePointer` ata | `pdfs/` klasöründe **tam 1 dosya**, disk kullanımı `+0 B` |
| `test_basenote_partial_save_speed` | 50 sayfalı pakette yalnızca başlık değiştir (`save_basenote_only`) | `.lpage` ve `.pdf` dosyalarının `mtime` değeri değişmez; süre `< 5 ms` |
| `test_stroke_count_mismatch_detection` | Bir `.lpage` dosyasındaki `strokeCountBeforeSaving` değerini manuel boz | `verify_health` uyuşmazlığı yakalar (`healthy == false`) |
| `test_chunk_sha256_tamper_detection` | `chunks/<hash>.zst` içinde 1 bayt değiştir ve oku | `Err(DocError::ChunkChecksumMismatch)` |
| `test_manifest_and_pdf_pointer_canonical_json` | Kanonik `CONTRACTS.md` §5.2 `manifest.lnm` (`schemaChecksum` olmadan) + `ink_contracts::PdfPagePointer` (`pdf_hash`/`page_index` `snake_case`) JSON sabiti | Her iki sabit de sıfır hata ile çözülür ve serileştirildiğinde alan adları birebir korunur |
| `test_atomic_multifile_crash_at_every_boundary` | `tempfile` üzerinde `v1` sağlam belge varken (a) yeni chunk sonrası, (b) `pages/p{id}.v2.lpage` sonrası, (c) `basenote.v2.json` sonrası ve (d) `manifest.lnm` swap sonrası güç kesintisi simüle et | (a)–(c) kesintilerinde okuyucu **%100 eksiksiz `v1`**, (d) sonrasında **%100 eksiksiz `v2`** belgesini açar; yarım/karışık nesil ASLA oluşmaz ve eski nesil commit sonrası temizlenir |
| `test_zip_envelope_roundtrip_and_zipslip` | `packageV2 -> .lnotezip -> packageV2` + `../../evil.txt` içeren sahte ZIP | Normal akış tam eşleşir; kötü niyetli ZIP `ZipSecurityViolation` ile reddedilir |

### 6. Hata Tuzakları & Yapılmayacaklar

- **ASLA yerel notlar için iOS `UIDocument` / `NSFilePresenter` kaydı bırakma:** Birden fazla açık file presenter aynı paketi izlediğinde sessiz veri kaybı yarış koşulları oluşur; yerel disk I/O tamamen Rust `LnotePackager` + tekil `DocActor` üzerinden seri yönetilir.
- **ASLA `MainThread` üzerinde JSON/Zstd kodlama veya çözme yapma:** Swift köprüsü tüm `LnotePackager` çağrılarını arka plan `Task.detached(priority: .userInitiated)` veya Rust worker havuzunda yürütür.
- **ASLA sayfaları çoğaltırken veya sıralarken PDF baytlarını kopyalama:** Her zaman `PdfPagePointer(pdf_hash, page_index)` kullan.
- **ASLA mevcut dosya üzerine doğrudan `File::create` ile yazma:** Her zaman `temp -> fsync -> rename` kullan.

---

## `T-025`: Kompakt İkili Vuruş Kodeki (`crates/ink-doc/src/codec/`)

### 1. Görev Özeti & Kapsam

240 Hz Apple Pencil akışıyla dolu 50 sayfalık bir ders notunda ham JSON vuruşları onlarca megabayt yer tutar ve açılışta yüzlerce milisaniye ayrıştırma gecikmesi yaratır. **`T-025`**, bellekteki 24 baytlık `#[repr(C)]` `StrokePoint` (`CONTRACTS.md` §2.2) dizilerini **Structure-of-Arrays (SoA) 2. derece delta tahmini + ZigZag/LEB128 varint + Zstd** ikili akışına kodlar.

**Kritik Alan Tasarrufu İlkesi (%40–50 Tasarruf):**
- **Vektör Kalemler** (`Ballpoint`, `Fountain`, `Calligraphy`, `Highlighter`, `Dashed`, `MaskingTape`): Basınç (`force`) ve eğim (`altitude`/`azimuth`/`roll`) yalnızca çizim anında nihai genişliği (`width`) hesaplamak için kullanılır; `width` zaten `StrokePoint` içinde pişirilmiş olarak saklandığı için **`FORCE`, `TILT_AZIMUTH`, `ROLL` ve `OPACITY` kanalları diskte 0 bayt** yer tutar (`ChannelMask` bitleri kapalıdır).
- **Dokulu / Eğim-Duyarlı Fırçalar** (`Pencil`, `Watercolor`): `ChannelMask` üzerinden gerekli kanallar (`FORCE`, `TILT_AZIMUTH`, `ROLL`, `OPACITY`) seçici olarak aktif edilir ve `tilt_packed` (`altitude_u10 | azimuth_u11 | roll_u11`) ile `force` kayıpsız delta olarak saklanır.
- **Ses-Mürekkep Senkronu Garantisi (`T-037`):** `AUDIO_OFFSET` (`dt_micros`, önceki noktadan geçen mikrosaniye) kanalı korunur; böylece ses kaydı oynatılırken her vuruşun her noktası mikrosaniye hassasiyetinde canlandırılabilir.

### 2. Kesin Dosya & Modül Haritası

```text
crates/ink-doc/src/codec/
├── mod.rs              # Public encode_strokes_zstd / decode_strokes_zstd & sabitler
├── header.rs           # Kanonik INKS v1 başlığı (CONTRACTS.md §5.4: ofset 5 = channel_mask) + INKB v1 çoklu vuruş zarfı
├── varint.rs           # ZigZag (i32/i64 -> u32/u64) + dal-sız (branch-light) LEB128 kodlayıcı/çözücü
├── quantize.rs         # 0.01 pt sabit noktalı kuantizasyon & 2. derece delta tahmincisi
└── stroke_codec.rs     # SoA sütun paketleme, ChannelMask seçimi, Zstd (level 3) çerçeveleme

crates/ink-doc/tests/
└── codec_proptest.rs   # proptest 10.000 rastgele vuruş round-trip + bozuk tampon fuzz + boyut kıyaslaması
```

### 3. Tam Rust Veri Yapıları & API Sözleşmeleri

```rust
/// Bellekte tam 24 bayt hizalı kalıcı vuruş noktası (CONTRACTS.md §2.2 StrokePoint ile bit-birebir)
pub use ink_contracts::StrokePoint;
// #[repr(C)]
// pub struct StrokePoint {
//     pub x: f32,           // 4 B — Sayfa uzayı (PDF pt)
//     pub y: f32,           // 4 B — Sayfa uzayı (PDF pt)
//     pub width: f32,       // 4 B — Önceden pişirilmiş çizgi kalınlığı (pt)
//     pub force: f32,       // 4 B — [0.0, 1.0] (vektör kalemde disk codec'te atlanır)
//     pub tilt_packed: u32, // 4 B — Paketli (altitude_u10 | azimuth_u11 | roll_u11)
//     pub dt_micros: u32,   // 4 B — Önceki noktadan geçen mikrosaniye (ses timeOffset & delta codec)
// }
// const _: () = assert!(std::mem::size_of::<StrokePoint>() == 24);

/// İkili akışta hangi kanalların serileştirildiğini belirleyen 8-bit maske (CONTRACTS.md §5.4 ile birebir)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelMask(pub u8);

impl ChannelMask {
    pub const WIDTH: u8        = 1 << 0; // bit0: width_deltas (0.01 pt ZigZag varint)
    pub const FORCE: u8        = 1 << 1; // bit1: dokulu/basınç-yeniden-çizimli fırçalar
    pub const TILT_AZIMUTH: u8 = 1 << 2; // bit2: altitude_u10 + azimuth_u11
    pub const ROLL: u8         = 1 << 3; // bit3: Apple Pencil Pro barrel roll_u11
    pub const OPACITY: u8      = 1 << 4; // bit4: nokta bazlı alfa (Watercolor)
    pub const AUDIO_OFFSET: u8 = 1 << 5; // bit5: dt_micros (T-037 ses senkronu)

    pub fn for_brush(brush: BrushKind) -> Self {
        match brush {
            BrushKind::Ballpoint | BrushKind::Fountain | BrushKind::Technical
            | BrushKind::Highlighter | BrushKind::Dashed | BrushKind::MaskingTape => {
                Self(Self::WIDTH | Self::AUDIO_OFFSET)
            }
            BrushKind::Calligraphy => {
                Self(Self::WIDTH | Self::TILT_AZIMUTH | Self::ROLL | Self::AUDIO_OFFSET)
            }
            BrushKind::Pencil => {
                Self(Self::WIDTH | Self::FORCE | Self::TILT_AZIMUTH | Self::ROLL | Self::OPACITY | Self::AUDIO_OFFSET)
            }
            BrushKind::Watercolor => {
                Self(Self::WIDTH | Self::FORCE | Self::OPACITY | Self::AUDIO_OFFSET)
            }
        }
    }
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BrushKind {
    Fountain = 0,
    Ballpoint = 1,
    Technical = 2,
    Calligraphy = 3,
    Pencil = 4,
    Highlighter = 5,
    Watercolor = 6,
    Dashed = 7,
    MaskingTape = 9,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StrokeRecord {
    pub id: [u8; 16],           // 128-bit ham ULID/UUID baytları
    pub brush: BrushKind,
    pub color_rgba8: u32,       // 0xAABBGGRR (ink_contracts::pack_premul_rgba8 — [r, g, b, a] LE premultiplied)
    pub base_width_pt: f32,
    pub created_at_ms: i64,     // Mutlak UTC zaman damgası (ses senkronu tabanı)
    pub author_replica: u64,    // CRDT / işbirliği yazarı (HlcTimestamp.replica_id ile uyumlu)
    pub shape_flags: u8,        // bit0: is_outline_shape, bit1: is_filled_shape, bit2: closed_path
    pub points: Vec<StrokePoint>,
    /// Opsiyonel nokta bazlı opaklık (yalnızca ChannelMask::OPACITY açıkken dolu, u8 [0..255])
    pub point_opacities: Option<Vec<u8>>,
}

pub const INKS_MAGIC: [u8; 4] = *b"INKS"; // Tekil vuruş akışı (CONTRACTS.md §5.4 ile %100 bit-birebir!)
pub const INKS_CODEC_VERSION: u8 = 0x01;
pub const INKB_MAGIC: [u8; 4] = *b"INKB"; // Çoklu vuruş katman yığını zarfı (her öğe içinde kanonik INKS v1 taşır)
pub const INKB_BATCH_VERSION: u8 = 0x01;
pub const MAX_STROKES_PER_BLOB: u32 = 250_000;
pub const MAX_POINTS_PER_STROKE: u32 = 262_144;

/// Kanonik `INKS` v1 Tekil Vuruş Başlığı (6 bayt + point_count varint — `CONTRACTS.md` §5.4 ile %100 BİREBİR!).
///
/// Tek ve belirsizliğe kapalı bayt ofset tablosu (`codec_points_zst` ve tek-vuruş akışı):
///   Ofset 0..4 : `magic`          = `b"INKS"` (`[0x49, 0x4E, 0x4B, 0x53]`)
///   Ofset 4    : `codec_version`  = `0x01`
///   Ofset 5    : `channel_mask`   = `u8` (`bit0=WIDTH, bit1=FORCE, bit2=TILT_AZIMUTH, bit3=ROLL, bit4=OPACITY, bit5=AUDIO_OFFSET; bits6..7=0`)
///   Ofset 6..  : `point_count`    = `LEB128 varint (u32)`
///   Devamı     : SoA `x_deltas`, `y_deltas` (ZigZag varint, 0.01 pt), ardından `channel_mask` bitlerine göre
///                `width_deltas` (bit0), `dt_micros` (bit5), `force` (bit1), `tilt_azimuth` (bit2), `roll` (bit3), `opacity` (bit4).
///   Dış Zarf   : Zstd (seviye 3, `content_checksum = true`) -> bütünlük Zstd content checksum + `chunks/<sha256>.zst` SHA-256 ile kilitlenir.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InksStrokeHeader {
    pub magic: [u8; 4],        // Ofset 0..4: b"INKS"
    pub codec_version: u8,     // Ofset 4:    0x01
    pub channel_mask: u8,      // Ofset 5:    ChannelMask bitleri (CONTRACTS.md §5.4!)
}

/// Çoklu Vuruş Katman Yığını Başlığı (`b"INKB"` v1 — 10 bayt sabit başlık; `b"INKS"` ile asla çakışmaz!).
///   Ofset 0..4  : `magic`         = `b"INKB"` (`[0x49, 0x4E, 0x4B, 0x42]`)
///   Ofset 4     : `batch_version` = `0x01`
///   Ofset 5     : `reserved`      = `0x00` (sıfır değilse UnsupportedVersion)
///   Ofset 6..10 : `stroke_count`  = `u32` Little-Endian
///   Devamı      : `stroke_count` adet kayıt: üstveri + `inks_len (varint u32)` + kanonik ham `INKS` v1 baytları.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InkbBatchHeader {
    pub magic: [u8; 4],        // Ofset 0..4:  b"INKB"
    pub batch_version: u8,     // Ofset 4:     0x01
    pub reserved: u8,          // Ofset 5:     0x00
    pub stroke_count: u32,     // Ofset 6..10: u32 LE
}

#[derive(Debug, thiserror::Error)]
pub enum CodecError {
    #[error("invalid magic header")]
    InvalidMagic,
    #[error("unsupported codec version: {0}")]
    UnsupportedVersion(u8),
    #[error("invalid channel_mask reserved bits: {0:#04x}")]
    InvalidChannelMask(u8),
    #[error("unexpected EOF while decoding {context}")]
    UnexpectedEof { context: &'static str },
    #[error("varint overflow")]
    VarintOverflow,
    #[error("limit exceeded: {0}")]
    LimitExceeded(&'static str),
    #[error("unknown brush kind: {0}")]
    UnknownBrushKind(u8),
    #[error("zstd error: {0}")]
    Zstd(String),
}

/// Tekil vuruş noktalarını doğrudan kanonik `CONTRACTS.md` §5.4 `INKS` v1 formatına kodlar/çözer
/// (`StrokeOpKind::Add::codec_points_zst` ile %100 uyumlu!).
pub fn encode_stroke_points_inks(
    points: &[StrokePoint],
    channel_mask: ChannelMask,
    point_opacities: Option<&[u8]>,
) -> Result<Vec<u8>, CodecError>;
pub fn decode_stroke_points_inks(raw_inks: &[u8]) -> Result<(ChannelMask, Vec<StrokePoint>, Option<Vec<u8>>), CodecError>;

/// Çoklu vuruş katman yığınını `INKB` v1 (içinde kanonik `INKS` v1 akışları) + Zstd (level 3, content_checksum=true) olarak kodlar/çözer.
pub fn encode_strokes_zstd(strokes: &[StrokeRecord], zstd_level: i32) -> Result<Vec<u8>, CodecError>;
pub fn decode_strokes_zstd(compressed: &[u8]) -> Result<Vec<StrokeRecord>, CodecError>;
```

### 4. Adım Adım Algoritma, Sabitler & Uç Durumlar

**Kuantizasyon Sabitleri (`CONTRACTS.md` §5.4 ile Kesin Hizalama):**
- `COORD_SCALE = 100.0` (`0.01 pt` nicemleme — max yuvarlama hatası `<= 0.005 pt`, 3× Retina ekranda pikselin %1.5'i!).
- `WIDTH_SCALE = 100.0` (`0.01 pt` nicemleme — kaligrafi geçişlerinde sıfır basamaklanma; max hata `<= 0.005 pt`).
- `FORCE_SCALE = 65535.0` (16-bit sabit noktalı delta, yalnızca `ChannelMask::FORCE` açıkken).
- `dt_micros`: doğrudan işaretsiz mikrosaniye (`u32` varint; 240 Hz örneklerde `~4167 µs` → 2 bayt, Zstd altında `< 0.6 B`).

**Kodlama Algoritması (`encode_stroke_points_inks` & `encode_strokes_zstd`):**
1. **Girdi Temizleme:** Her noktadaki `NaN`/`Inf` değerleri sonlu aralığa kelepçelenir (`[-1_000_000.0, 1_000_000.0]` pt, `width ∈ [0.0, 512.0]`, `force ∈ [0.0, 1.0]`).
2. **Kanonik Tekil `INKS` v1 Akışı (`CONTRACTS.md` §5.4):**
   - `0..4`: `b"INKS"` (`49 4E 4B 53`)
   - `4`: `0x01` (`codec_version`)
   - `5`: `channel_mask` (`u8`, ör. vektör `Fountain` kalemde `WIDTH | AUDIO_OFFSET = 0x21`; `bits 6..7` mutlaka `0`)
   - `6..`: `point_count` (`LEB128 varint u32`)
   - **Structure-of-Arrays (SoA) Sütun Kodlaması (Nokta Bazlı):**
     - `x` ve `y` için **2. derece doğrusal tahmin** (`0.01 pt` nicemli; hız sabitken 2. fark `0` veya `±1` çıkar → tek baytlık LEB128!):
       - `i == 0`: `q[0] = round(x[0] * 100.0)` (`i32` zigzag varint)
       - `i == 1`: `d1 = q[1] - q[0]` (zigzag varint)
       - `i >= 2`: `pred = 2 * q[i-1] - q[i-2]`, `residual = q[i] - pred` (zigzag varint)
     - `width` (`ChannelMask::WIDTH` açık ise): 1. derece delta `q_w[i] - q_w[i-1]` (`round(w * 100.0)`).
     - `dt_micros` (`ChannelMask::AUDIO_OFFSET` açık ise): doğrudan `varint(u32)` sütunu.
     - Opsiyonel kanallar (`FORCE`, `TILT_AZIMUTH`, `ROLL`, `OPACITY`): yalnızca ilgili bit `1` ise 1. derece zigzag delta olarak yazılır; vektör kalemlerde **0 bayt** yazılır!
   - **Sabit Altın İkili Vektör (1 Nokta: `x=1.00, y=2.00, w=0.50, dt=0`, `mask=0x21`):**
     `49 4E 4B 53 01 21 01 C8 01 90 03 64 00` (`b"INKS"`, `v1`, `mask=WIDTH|AUDIO_OFFSET`, `n=1`, `zigzag(100)=200`, `zigzag(200)=400`, `zigzag(50)=100`, `dt=0`) — hem Dev A hem Dev B okuyucularında testle kilitlenir!
3. **Çoklu Vuruş Katman Yığını (`INKB` v1 + Zstd Çerçeveleme):**
   - `InkbBatchHeader` (`b"INKB"`, `0x01`, `0x00`, `stroke_count: u32 LE`) yazılır.
   - Her vuruş için `id (16 B)`, `brush (1 B)`, `shape_flags (1 B)`, `color_rgba8 (4 B LE)`, `base_width_c01 (varint u32)`, `created_at_ms (zigzag varint i64)`, `author_replica (varint u64)` ve ardından `inks_len (varint u32)` + yukarıdaki kanonik `INKS` v1 baytları yazılır.
   - Tüm `INKB` gövdesi Zstd (`level = 3`, `content_checksum = true`) ile sıkıştırılır; böylece Zstd dahili xxHash64 çerçeve doğrulaması + `chunks/<sha256>.zst` SHA-256 doğrulaması eksiksiz bütünlük sağlar.

**Güvenlik & Uç Durum Korumaları:**
- **0 ve 1 Noktalı Vuruşlar:** `point_count == 0` için sütun bloğu atlanır; `point_count == 1` için yalnızca `q[0]` okunur (dizi sınır taşması olmaz).
- **Güvensiz Kapasite Tahsisi Koruması (OOM DoS):** `decode_strokes_zstd`, başlıkta gelen `stroke_count` veya `point_count` değeriyle doğrudan `Vec::with_capacity(point_count)` çağırmaz! Önce `stroke_count <= MAX_STROKES_PER_BLOB`, `point_count <= MAX_POINTS_PER_STROKE` ve `point_count <= remaining_bytes * 2` denetimi yapar, kapasiteyi en fazla `min(point_count, 4096)` ile başlatıp büyütür.
- **Zstd Açma Üst Sınırı:** `MAX_DECOMPRESSED_BLOB_BYTES = 64 * 1024 * 1024` (`64 MiB`) tavanı ile Zstd bombası engellenir.

### 5. TDD Test Planı & Kabul Kriterleri

**Çalıştırma Komutu:**
```powershell
cargo test -p ink-doc --test codec_proptest -- --nocapture
```

| Test Adı | Senaryo | Kabul Kriteri |
| :--- | :--- | :--- |
| `prop_vector_pen_roundtrip_10k` | `proptest`: 10.000 rastgele vektör kalem vuruşu (0..500 nokta) | `|x - x'| <= 0.005 pt`, `|w - w'| <= 0.005 pt`, `dt_micros` **%100 bit-birebir**, `force == 0.0` & `tilt_packed == 0` (atlandı) |
| `prop_pencil_full_channels_roundtrip` | `proptest`: 2.000 rastgele `Pencil` & `Watercolor` vuruşu | `tilt_packed` (`altitude_u10 \| azimuth_u11 \| roll_u11`) ve `point_opacities` **%100 bit-birebir**, `|force - force'| <= 1/65535` |
| `test_storage_savings_vs_protobuf_baseline` | 1.000 sentetik 240 Hz el yazısı vuruşu (~40.000 nokta, `Fountain` kalem) | `inks.zst` boyutu ham 24 B/pt dizisinden **>= %80**, Protobuf3 (`x,y,w,t` float+double) tabanından **>= %45 daha küçük**; çözme süresi `< 2.5 ms` |
| `test_fuzz_truncated_and_corrupted_inputs` | 5.000 rastgele mutasyonlu/kesilmiş bayt dizisi | **0 panic**, **0 OOM**, tümü deterministik `Err(CodecError::*)` döner |
| `test_golden_inks_v1_byte_vector` | Sabit altın vektör `49 4E 4B 53 01 21 01 C8 01 90 03 64 00` ile `encode_stroke_points_inks` / `decode_stroke_points_inks` | Bayt ofsetleri `CONTRACTS.md` §5.4 ile bit-birebir eşleşir (ofset 5 = `channel_mask`); `bits 6..7 != 0` reddedilir |
| `test_nan_and_inf_sanitization` | `f32::NAN`, `f32::INFINITY` içeren bozuk girdi | Güvenle kelepçelenir, sonsuz döngü veya panik oluşmaz |

### 6. Hata Tuzakları & Yapılmayacaklar

- **ASLA vuruş noktalarını JSON dizisi veya ham `f64` olarak saklama.**
- **ASLA AoS (Array-of-Structures) sırasıyla yazma:** `[x0,y0,w0,t0, x1,y1,w1,t1]` dizilimi Zstd'nin ardışık sıfır/küçük farkları sıkıştırmasını %15–25 kötüleştirir; daima **SoA** sütun sırası kullan.
- **ASLA `dt_micros` (`AUDIO_OFFSET`) kanalını vektör kalemlerden çıkarma:** `T-037` ses kaydı senkronizasyonu her noktanın zaman ofsetine dayanır.
- **ASLA güvenilmez bir dosyadan okunan `point_count` ile doğrudan `Vec::with_capacity` yapma.**

---

## `T-026`: Rust Arena Tabanlı Komut Undo/Redo Motoru (`crates/ink-doc/src/undo/`)

### 1. Görev Özeti & Kapsam

Her kalem darbesinde veya silgi sürüklemesinde tüm sayfanın kopyasını (snapshot) almak birkaç dakikalık çizimde yüzlerce megabayt RAM tüketir. **`T-026`**, bellek bütçesiyle sınırlı, **13 atomik tersine çevrilebilir komutu**, sıkıştırılmış bayt arenasında (`StrokePayloadArena`) saklayan, çoklu darbeleri tek kullanıcı hareketinde gruplayan (`Transaction`) ve her komutu **`HlcTimestamp` tabanlı nedensel `OpId`** ile damgalayarak `T-033` gerçek zamanlı işbirliği Undo/Redo motoruna doğrudan köprü kuran Rust Undo/Redo çekirdeğini tanımlar.

**Desteklenen 13 Atomik Komut:**
1. `AddStroke` — Tek vuruş ekleme
2. `EraseStrokes` — Bütün vuruş silme (nesne silgisi)
3. `SplitStrokeByEraser` — Kısmi vektör silgi (`T-011` `i_overlay`) ile 1 vuruşu `0..K` parçaya bölme
4. `TransformStrokes` — Kement (lasso) taşıma / ölçekleme / döndürme
5. `RecolorStrokes` — Kement renk / kalınlık değiştirme
6. `AddLayer` — Yeni katman ekleme
7. `DeleteLayer` — Katman ve içindeki tüm vuruşları silme
8. `ReorderLayer` — Katman Z-sırası değiştirme
9. `MergeLayers` — Kaynak katmanı hedef katmana kayıpsız birleştirme
10. `AddPage` — Belgeye yeni sayfa ekleme (LexoRank `order_key` ile)
11. `DeletePage` — Sayfayı tüm katman/ekleriyle silme
12. `ReorderPage` — Sayfa LexoRank `order_key` güncellemesi
13. `ModifyAttachment` — Zengin metin / LaTeX / görsel / bağlantı ekleme, güncelleme veya silme

### 2. Kesin Dosya & Modül Haritası

```text
crates/ink-doc/src/undo/
├── mod.rs              # Public UndoEngine & UndoEvent
├── arena.rs            # PayloadArena: T-025 sıkıştırılmış silinmiş/eski vuruş bayt havuzu (slab + reclaim)
├── command.rs          # 13 varyantlı UndoCommand enum + bellek boyutu hesabı
├── transaction.rs      # TransactionBuilder, TransactionLabel, 350 ms birleştirme (coalescing)
├── history.rs          # Bellek-sınırlı ring buffer (undo_ring: VecDeque, redo_stack: Vec)
└── apply.rs            # Belge durumuna forward/inverse uygulama + DirtyRegion bildirimi

crates/ink-doc/tests/
└── undo_tests.rs       # 13 komut proptest model kontrolü, bellek tavanı, 0-drift transform testleri
```

### 3. Tam Rust Veri Yapıları & API Sözleşmeleri

```rust
/// CRDT (T-033) ile birebir uyumlu Hibrit Mantıksal Saat, OpId ve Affine2D (CONTRACTS.md §6)
pub use ink_contracts::{Affine2D, HlcTimestamp, OpId};
// HlcTimestamp { pub wall_ms: u64, pub logical: u16, pub replica_id: u64 }
// OpId         { pub timestamp: HlcTimestamp, pub actor_id: u64, pub seq: u64 }
// Affine2D     { pub a: f32, pub b: f32, pub c: f32, pub d: f32, pub tx: f32, pub ty: f32 }

/// PayloadArena içindeki Zstd sıkıştırılmış vuruş/sayfa yükü tanıtıcısı
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArenaSlotId {
    pub index: u32,
    pub generation: u32,
    pub byte_len: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransactionLabel {
    DrawStroke,
    EraseSweep,
    TransformSelection,
    RecolorSelection,
    LayerEdit,
    PageEdit,
    AttachmentEdit,
    BatchComposite,
}

#[derive(Debug, Clone)]
pub enum UndoCommand {
    AddStroke {
        op_id: OpId,
        page_id: PageId,
        layer_id: LayerId,
        stroke_id: StrokeId,
        z_index: u32,
        /// Redo sırasında vuruşu yeniden kurmak için sıkıştırılmış yük (Undo sonrası doldurulur)
        payload: Option<ArenaSlotId>,
    },
    EraseStrokes {
        op_id: OpId,
        page_id: PageId,
        layer_id: LayerId,
        /// (stroke_id, original_z_index, compressed_stroke_slot)
        erased: Vec<(StrokeId, u32, ArenaSlotId)>,
    },
    SplitStrokeByEraser {
        op_id: OpId,
        page_id: PageId,
        layer_id: LayerId,
        original_id: StrokeId,
        original_z_index: u32,
        original_payload: ArenaSlotId,
        replacement_ids: Vec<StrokeId>,
        replacement_payloads: Option<ArenaSlotId>, // Undo sonrası Redo için doldurulur
    },
    TransformStrokes {
        op_id: OpId,
        page_id: PageId,
        layer_id: LayerId,
        stroke_ids: Vec<StrokeId>,
        /// Sıfır kayan-nokta kayması (0-drift) için: önce/sonra noktaları arena'da Zstd saklanır
        before_snapshot: ArenaSlotId,
        after_snapshot: ArenaSlotId,
        matrix: Affine2D, // CRDT yayını (T-033 StrokeOpKind::Transform) ve hızlı GPU önizlemesi için
    },
    RecolorStrokes {
        op_id: OpId,
        page_id: PageId,
        layer_id: LayerId,
        /// (stroke_id, old_rgba8, new_rgba8, old_base_width, new_base_width)
        changes: Vec<(StrokeId, u32, u32, f32, f32)>,
    },
    AddLayer {
        op_id: OpId,
        page_id: PageId,
        layer_meta: LayerRecord,
        insert_index: usize,
    },
    DeleteLayer {
        op_id: OpId,
        page_id: PageId,
        layer_meta: LayerRecord,
        original_index: usize,
        strokes_payload: ArenaSlotId,
    },
    ReorderLayer {
        op_id: OpId,
        page_id: PageId,
        layer_id: LayerId,
        from_index: usize,
        to_index: usize,
    },
    MergeLayers {
        op_id: OpId,
        page_id: PageId,
        source_layer: LayerRecord,
        source_original_index: usize,
        target_layer_id: LayerId,
        /// Kaynak katmandan taşınan vuruş kimlikleri ve hedef katmandaki eklenme başlangıç indeksi
        moved_stroke_ids: Vec<StrokeId>,
        target_insert_offset: usize,
    },
    AddPage {
        op_id: OpId,
        page_id: PageId,
        order_key: String,
        page_snapshot: Option<ArenaSlotId>, // Undo sonrası Redo için
    },
    DeletePage {
        op_id: OpId,
        page_id: PageId,
        order_key: String,
        page_snapshot: ArenaSlotId,
    },
    ReorderPage {
        op_id: OpId,
        page_id: PageId,
        old_order_key: String,
        new_order_key: String,
    },
    ModifyAttachment {
        op_id: OpId,
        page_id: PageId,
        attachment_id: String,
        before_json: Option<ArenaSlotId>, // None => yeni ekleme
        after_json: Option<ArenaSlotId>,  // None => silme
    },
}

#[derive(Debug, Clone)]
pub struct UndoTransaction {
    pub tx_hlc: HlcTimestamp,
    pub label: TransactionLabel,
    pub commands: Vec<UndoCommand>,
    pub total_arena_bytes: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UndoEvent {
    pub affected_pages: Vec<PageId>,
    pub dirty_rect_pt: Option<[f32; 4]>, // [min_x, min_y, max_x, max_y] Metal kısmi yeniden çizim için
    pub can_undo: bool,
    pub can_redo: bool,
    pub label: TransactionLabel,
    /// T-033 CRDT motoruna aktarılacak eşdeğer nedensel işlem kimlikleri
    pub emitted_op_ids: Vec<OpId>,
}

pub struct UndoEngine {
    arena: PayloadArena,
    undo_ring: std::collections::VecDeque<UndoTransaction>,
    redo_stack: Vec<UndoTransaction>,
    active_tx: Option<UndoTransaction>,
    budget_bytes: usize,       // Varsayılan: 64 * 1024 * 1024 (64 MiB)
    max_transactions: usize,   // Varsayılan: 200
}

impl UndoEngine {
    pub fn new(budget_bytes: usize, max_transactions: usize) -> Self;
    pub fn begin_transaction(&mut self, hlc: HlcTimestamp, label: TransactionLabel) -> Result<(), DocError>;
    pub fn push_command(&mut self, cmd: UndoCommand) -> Result<(), DocError>;
    pub fn commit_transaction(&mut self) -> Result<Option<UndoEvent>, DocError>;
    pub fn abort_transaction(&mut self, doc: &mut InMemoryDocument) -> Result<(), DocError>;
    pub fn undo(&mut self, doc: &mut InMemoryDocument) -> Result<Option<UndoEvent>, DocError>;
    pub fn redo(&mut self, doc: &mut InMemoryDocument) -> Result<Option<UndoEvent>, DocError>;
    pub fn current_memory_bytes(&self) -> usize;
    pub fn can_undo(&self) -> bool;
    pub fn can_redo(&self) -> bool;
}
```

### 4. Adım Adım Algoritma, Sabitler & Uç Durumlar

**Sabitler:**
- `DEFAULT_UNDO_BUDGET_BYTES = 64 * 1024 * 1024` (`64 MiB`).
- `DEFAULT_MAX_TRANSACTIONS = 200`.
- `SINGLE_TX_HARD_CAP_BYTES = 32 * 1024 * 1024` (tek bir devasa toplu silme işlemi bile tavanı aşarsa en az 1 adımlık geri alma garantisi korunur; eski işlemler tahliye edilir).

**İşlem Gruplama (Transaction Grouping):**
- Kullanıcı kısmi silgiyi 2 saniye boyunca 18 vuruşun üzerinden sürüklediğinde:
  - `touchesBegan` → `begin_transaction(hlc, TransactionLabel::EraseSweep)`.
  - Her kesişen vuruşta `push_command(SplitStrokeByEraser { ... })` çağrılır.
  - `touchesEnded` → `commit_transaction()` tüm 18 `SplitStrokeByEraser` komutunu tek bir `UndoTransaction` olarak `undo_ring` sonuna ekler.
  - Kullanıcı `Undo` bastığında tüm 18 komut **ters sırada `(0..18).rev()`** geri alınır → tek dokunuşta 18 orijinal vuruş eksiksiz geri döner!
  - `touchesCancelled` (ör. avuç içi reddi!) → `abort_transaction(doc)` henüz commit edilmemiş kısmi komutları anında geri sarar.

**Bellek-Sınırlı Ring Buffer Tahliyesi (`enforce_budget`):**
1. Yeni bir `UndoTransaction` commit edildiğinde önce `redo_stack` temizlenir ve tüm redo slotları `arena.free(slot_id)` ile derhal geri kazanılır.
2. `while (self.current_memory_bytes() > self.budget_bytes || self.undo_ring.len() > self.max_transactions) && self.undo_ring.len() > 1`:
   - `let evicted = self.undo_ring.pop_front().unwrap();`
   - `evicted` içindeki tüm `ArenaSlotId` yuvaları `arena.free(...)` ile serbest bırakılır.
   - `arena` üzerindeki serbest alan oranı `%50`'yi aşarsa kompaktlaştırma (compaction) çalışır.

**0-Drift `TransformStrokes` Kuralı:**
- Yalnızca ters matris `M^-1` çarpmak 50 kez Undo/Redo yapıldığında IEEE-754 yuvarlama kaymasına ve tekil matriste (`scale == 0`) `NaN` bozulmasına yol açar. Bu nedenle `TransformStrokes` hem `matrix: Affine2D` matrisini (CRDT/GPU için) hem de `before_snapshot` / `after_snapshot` `T-025` Zstd sıkıştırılmış nokta kopyasını arena'da tutar → 1.000 kez Undo/Redo yapılsa bile **0.0 pt kayma**.

**CRDT İşbirliği Köprüsü (`T-033` Uyumluluğu):**
- `UndoEngine`, gerçek zamanlı işbirliği oturumunda (`T-033`) yerel kullanıcının kendi `replica_id` işlemlerini geri alırken geçmişi silmez; `UndoCommand` tersinden yeni bir `HlcTimestamp` ile telafi edici CRDT işlemi (`StrokeTombstone` veya `StrokeResurrect`) üretir. Bu nedenle her komut zorunlu olarak `OpId` taşır.

### 5. TDD Test Planı & Kabul Kriterleri

**Çalıştırma Komutu:**
```powershell
cargo test -p ink-doc --test undo_tests
```

| Test Adı | Senaryo | Kabul Kriteri |
| :--- | :--- | :--- |
| `prop_all_13_commands_model_equivalence` | `proptest`: 13 komuttan oluşan 500 rastgele işlem + rastgele Undo/Redo dizisi | Her adımdan sonra belge SHA-256 durumu referans kopya modeliyle **%100 bit-birebir** eşleşir |
| `test_eraser_sweep_single_undo_transaction` | Tek `EraseSweep` işleminde 25 `SplitStrokeByEraser` komutu | Tek `undo()` ile 25 orijinal vuruş geri gelir; tek `redo()` ile tekrar bölünür |
| `test_memory_budget_eviction_and_arena_reclaim` | `budget = 1 MiB` ile 300 büyük vuruş silme işlemi gönder | `current_memory_bytes() <= 1 MiB`, arena sızıntısı `== 0`, en yeni işlemler geri alınabilir |
| `test_transform_100x_undo_redo_zero_drift` | 50 vuruşu döndür + ölçekle, 100 kez Undo/Redo uygula | Tüm noktalarda `max(|x - x0|, |y - y0|) == 0.0` |
| `test_merge_layers_lossless_undo` | Katman B'yi Katman A'ya birleştir (`MergeLayers`), sonra Undo yap | Katman B orijinal indeksi, opaklığı ve tüm vuruşlarıyla eksiksiz geri döner |
| `test_abort_transaction_on_palm_cancel` | Aktif işlemde 5 komut ekle, ardından `abort_transaction` çağır | Belge işlem öncesi durumuna birebir döner; `undo_ring` uzunluğu değişmez |

### 6. Hata Tuzakları & Yapılmayacaklar

- **ASLA sayfa değişiminde açık `active_tx` bırakma:** Sayfa geçişinden önce açık işlem varsa otomatik commit veya abort edilmelidir.
- **ASLA `Undo` içinde `doc` mutasyonunu kısmi bırakma:** Bir komut başarısız olursa tüm işlem bütünlüğü korunmalıdır.
- **ASLA sıkıştırılmamış ham `Vec<StrokePoint>` kopyalarını sınırsız `Vec<UndoCommand>` içinde biriktirme:** Daima `PayloadArena` (Zstd + `budget_bytes`) kullan.

---

## `T-027`: Yerel Üstveri Deposu (`crates/ink-storage/` — SQLite WAL + FTS5 + R-Tree + LexoRank), UI/Kalem Ergonomisi Kalıcılığı (`UniFFI`), Adaptif Çalışma Alanı, 5-Kategorili Ayarlar & $O(1)$ QuickLook Uzantısı

### 1. Görev Özeti & Kapsam

Binlerce not ve on binlerce sayfadan oluşan bir öğrenci kütüphanesinde klasör açılışının `< 16 ms` sürmesi, sürükle-bırak sıralamanın tek satır güncellemesiyle (`O(1)`) çalışması, el yazısı/PDF metinlerinin Türkçe karakter duyarsız tam metin aramayla (`FTS5`) milisaniyede bulunması, Dev A (`İmran`)'ın editör içi çoklu kalem kutusu / araç çubuğu / silgi / palet / görünüm tercihlerinin doğrudan SQLite bağımlılığı olmadan soğuk yol `UniFFI` üzerinden okunup yazılması ve iOS Dosyalar (Files) uygulamasının 300 MB'lık bir `.lnote` paketinden `< 15 MB` RAM bütçesiyle anında önizleme üretmesi gerekir. Bu görev kanonik tasarım sistemi [09_ui_ux_design_system.md](./09_ui_ux_design_system.md) ve [CONTRACTS.md](../CONTRACTS.md) Bölüm 8 ile birebir hizalıdır.

**Kapsam:**
- **`crates/ink-storage/` (`meta.sqlite`):** Gömülü SQLite (`rusqlite` `bundled` SQLite 3.49+, WAL + FTS5 + R-Tree + Foreign Keys).
- **UI & Kalem Ergonomisi Kalıcılığı (`meta.sqlite` + `crates/ink-ffi/src/cold_path.rs` `UniFFI`):** [CONTRACTS.md](../CONTRACTS.md) Bölüm 8'deki kanonik soğuk-yol UI şemalarının tamamı (`CustomPenCaseConfig`, `PenSlotConfig`, `ToolbarLayoutConfig`, `EraserPreferences`, `ToolPaletteLibrary`, `AppearanceEyeCareConfig`, `LassoFilterMask`) `meta.sqlite` üzerinde sürümlemeli olarak saklanır ve `ink-ffi/src/cold_path.rs` üzerinden `UniFFI` ile ihraç edilir; böylece Dev A (`İmran`)'ın Editör UI katmanı (`T-019`..`T-023`) hiçbir doğrudan SQLite bağımlılığı taşımadan tüm kalem kutusu, hızlı kalınlık/renk, silgi, izole palet ve görünüm tercihlerini tüketir:
  - `CustomPenCaseConfig` & `PenSlotConfig`: sıralı çoklu ön-yapılandırılmış kalem slotları (her slotta 49 baytlık `BrushConfigC` / `brush_blob` parametreleri + 3 hızlı kalınlık ön ayarı `[f32; 3]` + dinamik hızlı renk şeridi `Vec<u32>`, minimum 1 kalem silme kilidi ve yapılandırılabilir maksimum slot tavanı `MAX_PEN_SLOTS = 16`).
  - `ToolbarLayoutConfig`: çift araç çubuğu stili (`Float` vs `TopSticky`), sol/sağ özelleştirilmiş fonksiyon çubuğu araç sırası, gizlenen/`•••` taşma araçları, yüzer mod satır içi hızlı şerit bayrağı, kenar yapışma yönü (`top` / `bottom` / `leading` / `trailing`), `~54pt` balona daraltma durumu ve yan panel konumu (`leading` / `trailing`).
  - `EraserPreferences` & `LassoFilterMask`: 3 silgi modu (`Stroke` / `Precision` / `Lasso`), boyut, `auto_deselect_after_use` (kalem kalkışında önceki aktif kaleme otomatik dönüş), `erase_highlighter_only`, `erase_masking_tapes`, uzun basma / basınç geçici silgi hassasiyeti ve 5 nesne filtreli `LassoFilterMask` (`Handwriting`, `Highlighter`, `Images`, `TextBoxes`, `MaskingTapes`).
  - **Araç Bazlı İzole `ToolPaletteLibrary`:** Her `BrushKind` için birbirinden tamamen izole aktif renk paletleri (ör. Fosforlu Kalem için pastel kartela, Dolma Kalem için derin mürekkep kartelası — araç değiştirmek diğer aracın renklerini asla kirletmez!) + küratörlü yerleşik ve kullanıcı tanımlı özel adlandırılmış paletler + `.json` palet içe/dışa aktarımı (`import_palette_json` / `export_palette_json`).
  - `AppearanceEyeCareConfig`: global görünüm (`System` / `Light` / `Dark`), hafif vurgu teması kimliği, bağımsız `smart_dark_paper` (OKLab ton-korumalı akıllı koyu kağıt/mürekkep tersleme), kesintisiz kağıt renk sıcaklığı (`paper_warmth: f32`, `0.0 = Saf Beyaz #FFFFFF` ↔ `1.0 = Sıcak Krem #FFFEEA`), `export_original_light_paper` anahtarı ve seçili alternatif uygulama ikonu kimliği.
- **LexoRank / Kesirli İndeksleme (`order_key`):** Klasör ve sayfa sürükle-bırak sıralamasında $O(1)$ satır güncellemesi ve CRDT çakışmasız sıralama.
- **Akıcı Adaptif Çalışma Alanı (`apple/InkForgeApp/Workspace/`):** Sabit dar `112pt` kart genişliği hilelerini ve iç içe kaydırma kaplarını (`ScrollView` içinde yatay listeler) kesinlikle yasaklayan `UICollectionViewCompositionalLayout` / `LazyVGrid(columns: [GridItem(.adaptive(minimum: 150, maximum: 220), spacing: 16)])` mimarisi; iPad tam ekran, Stage Manager, Split View ve kompakt iPhone boyut sınıflarına kesintisiz uyum (iPhone'da alt başparmak erişim bölgesinde `+ Yeni Not` + `Sesli Kayıt` yüzen kapsülü ve uyarlanabilir oluşturma alt sayfası); sol klasör ağacı (`NavigationSplitView`), Favoriler, semantik `#etiketler`, anlık `FTS5` arama, 4 kriterli sıralama + Klasörleri Üstte Sabitle, 8 eylemli toplu seçim çubuğu, **kilitli klasör silme koruması**, gerçek `1:1 pt` ölçekleme (`0.84×` küçültme çarpanı YASAK), tüm etkileşim hedeflerinde **`≥ 44×44pt` Apple HIG** dokunma alanı, `Dynamic Type` (`UIFontMetrics`) ve tek kaynaklı semantik **Liquid Glass** token sistemi.
- **Yalın 5 Kategorili `NavigationSplitView` Ayarlar & 8–10 Yeniden Başlatmasız Uygulama İkonu (`apple/InkForgeApp/Workspace/Settings/`):** (1) `Appearance & Icons` (Görünüm, Göz Koruma & İkonlar), (2) `Pen Case & Apple Pencil Pro` (Kalem Kutusu, Squeeze `ArcMenu`, Barrel Roll & Silgi Kanalları), (3) `Paper & Defaults` (Kağıt & Varsayılanlar), (4) `Cloud & Sync` (Bulut & Senkronizasyon), (5) `Privacy & Vault` (Gizlilik, Şifreli Kasa & Önbellek) — Ayarlar üstünü kapatan **SIFIR promosyon banner'ı**, **SIFIR geliştirici/debug dizesi** ve `UIApplication.shared.setAlternateIconName(_:)` ile **uygulamayı yeniden başlatmadan** anında değişen **8–10 küratörlü alternatif uygulama ikonu**.
- **$O(1)$ QuickLook Uzantısı (`apple/Extensions/ThumbnailExtension/`):** `.lnote` (`packageV2`) için doğrudan `thumb.webp` okuma; `.lnotezip` için tüm arşivi açmadan yalnızca merkezi dizinden `thumb.webp` tek-girdi okuma; `.icloud` yer tutucularını indirmeye zorlamama koruması.

### 2. Kesin Dosya & Modül Haritası

```text
crates/ink-storage/
├── Cargo.toml
└── src/
    ├── lib.rs              # StorageEngine facade (UniFFI soğuk-yol köprüsüyle bütünleşik)
    ├── db.rs               # SQLite WAL havuzu, PRAGMA ayarları, migration yürütücü
    ├── migrations.rs       # PRAGMA user_version tabanlı ileri göçler (v1 DDL + UI tercih tabloları)
    ├── lexorank.rs         # Base-36 kesirli indeksleme (between, mid, rebalance)
    ├── folder_repo.rs      # Klasör CRUD, renk paleti (maks. 50 örnek), kilitli klasör silme koruması
    ├── doc_repo.rs         # Belge listeleme, APFS inode/mtime/size önbellek doğrulama, toplu işlemler
    ├── page_repo.rs        # Sayfa sırası, bookmark, tag, ocr_dirty kuyruğu
    ├── search_repo.rs      # FTS5 Türkçe duyarsız arama + R-Tree uzamsal bölge sorguları
    ├── trash_repo.rs       # Çöp Kutusu soft-delete, geri yükleme, 30 günlük otomatik temizlik
    ├── sync_repo.rs        # sync_state tablosu (T-034 / T-035 için)
    └── ui_prefs_repo.rs    # CONTRACTS.md §8 UI/Kalem/Araç Çubuğu/Silgi/Palet/Görünüm kalıcılığı + JSON palet I/O

crates/ink-ffi/src/
└── cold_path.rs            # UniFFI soğuk-yol ihracı: DocumentSessionApi + UiPreferencesApi (Dev A sıfır-SQLite köprüsü)

apple/InkForgeApp/Workspace/
├── WorkspaceRootView.swift # NavigationSplitView (iPad Stage Manager/Split View) + kompakt iPhone alt başparmak kapsülü
├── FolderSidebarView.swift # Hiyerarşik klasör ağacı, Favoriler, Çöp Kutusu, #Etiketler (>= 44x44pt HIG)
├── NoteGridView.swift      # UICollectionViewCompositionalLayout / LazyVGrid(.adaptive(minimum: 150)), LexoRank drag-drop
├── PhoneQuickCreatePill.swift # Kompakt iPhone alt-orta yüzen Yeni Not + Sesli Kayıt kapsülü & adaptif alt sayfa
├── BatchActionBar.swift    # 8 toplu işlem (Tümünü Seç, Birleştir, Dışa Aktar, Kopyala, Taşı, Kurtar, Sil, Kapat)
├── WorkspaceViewModel.swift# @Observable durum yöneticisi + tek kaynaklı Liquid Glass semantik token bağlantısı
└── Settings/
    ├── WorkspaceSettingsSplitView.swift # 5 kategorili yalın NavigationSplitView Ayarlar (0 promosyon banner, 0 debug dizesi)
    └── AlternateIconPickerView.swift    # 8-10 küratörlü alternatif ikon seçici (setAlternateIconName — yeniden başlatmasız)

apple/Extensions/ThumbnailExtension/
├── Info.plist              # com.apple.quicklook.thumbnail + QLThumbnailSupportedContentTypes: [com.inkforge.lnote]
├── ThumbnailProvider.swift # QLThumbnailProvider alt sınıfı
└── PackageThumbReader.swift# O(1) thumb.webp / basenote.json okuyucu + .icloud koruması
```
> **XcodeGen Hedef Ön-PR'ı (`apple/project.yml` — Çift Onay Zorunlu!):** `apple/Extensions/ThumbnailExtension/` altına kaynak dosya eklemek tek başına `.appex` hedefi üretmez; `apple/project.yml` ortak altyapı dosyasıdır. Bu nedenle `ThumbnailExtension` (`type: app-extension`, `InkForgeApp` içine `PlugIns` olarak gömülü, UTI: `com.inkforge.lnote`) hedefini `apple/project.yml`'e ekleme işlemi **`T-027` öncesinde/yanında küçük ve izole çift onaylı `contract/T027-quicklook-target` ön-PR'ı** ile yapılır ve `.app/PlugIns/ThumbnailExtension.appex` paketlemesi doğrulanır!

### 3. Tam SQL / Rust / Swift Veri Yapıları & API Sözleşmeleri

#### 3.1 `meta.sqlite` Eksiksiz SQL DDL (`PRAGMA user_version = 1`)

```sql
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;
PRAGMA busy_timeout = 5000;
PRAGMA temp_store = MEMORY;
PRAGMA mmap_size = 67108864; -- 64 MiB bellek eşlemeli okuma

CREATE TABLE IF NOT EXISTS folders (
    id            TEXT PRIMARY KEY,              -- ULID
    parent_id     TEXT REFERENCES folders(id) ON DELETE RESTRICT,
    name          TEXT NOT NULL,
    order_key     TEXT NOT NULL,                 -- LexoRank (örn. "0|hzzzzz:")
    color_hex     TEXT NOT NULL DEFAULT '#3B82F6',
    icon_name     TEXT NOT NULL DEFAULT 'folder.fill',
    cover_path    TEXT,
    is_pinned     INTEGER NOT NULL DEFAULT 0,
    trashed_at_ms INTEGER,                       -- NULL => aktif
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS documents (
    id               TEXT PRIMARY KEY,           -- ULID
    folder_id        TEXT REFERENCES folders(id) ON DELETE SET NULL,
    title            TEXT NOT NULL,
    doc_kind         INTEGER NOT NULL DEFAULT 0, -- 0:Notebook,1:Quick,2:Whiteboard,3:Voice,4:Flashcard
    package_rel_path TEXT NOT NULL UNIQUE,       -- Kök belge dizinine göreli yol
    order_key        TEXT NOT NULL,              -- LexoRank
    page_count       INTEGER NOT NULL DEFAULT 1,
    cover_ref        TEXT,
    thumb_rel_path   TEXT,
    is_favorite      INTEGER NOT NULL DEFAULT 0,
    is_locked        INTEGER NOT NULL DEFAULT 0,
    vault_key_id     TEXT,
    stamp_mtime_ms   INTEGER NOT NULL,           -- Dosya sistemi değişiklik zamanı
    stamp_size       INTEGER NOT NULL DEFAULT 0, -- Paket bayt boyutu
    stamp_file_id    INTEGER NOT NULL DEFAULT 0, -- APFS fileResourceIdentifier / inode
    trashed_at_ms    INTEGER,                    -- NULL => aktif; dolu => Çöp Kutusu
    created_at_ms    INTEGER NOT NULL,
    updated_at_ms    INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS pages (
    id             TEXT PRIMARY KEY,             -- ULID
    document_id    TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    order_key      TEXT NOT NULL,                -- LexoRank (O(1) sayfa sıralama)
    width_pt       REAL NOT NULL,
    height_pt      REAL NOT NULL,
    rotation_deg   INTEGER NOT NULL DEFAULT 0,
    template_json  TEXT,
    pdf_hash       TEXT,                         -- 64-hex SHA-256 (opsiyonel)
    pdf_page_index INTEGER,
    stroke_count   INTEGER NOT NULL DEFAULT 0,
    ocr_dirty      INTEGER NOT NULL DEFAULT 1,   -- 1 => T-039 arka plan OCR kuyruğunda
    updated_at_ms  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS tags (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE COLLATE NOCASE,
    color_hex  TEXT NOT NULL DEFAULT '#64748B'
);

CREATE TABLE IF NOT EXISTS document_tags (
    document_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    tag_id      TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY (document_id, tag_id)
);

CREATE TABLE IF NOT EXISTS bookmarks (
    id            TEXT PRIMARY KEY,
    document_id   TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    page_id       TEXT NOT NULL REFERENCES pages(id) ON DELETE CASCADE,
    title         TEXT NOT NULL,
    color_hex     TEXT NOT NULL DEFAULT '#F59E0B',
    icon_name     TEXT NOT NULL DEFAULT 'bookmark.fill',
    rel_x         REAL NOT NULL DEFAULT 0.0,     -- [0.0..1.0] bölge duyarlı yer imi!
    rel_y         REAL NOT NULL DEFAULT 0.0,
    rel_w         REAL NOT NULL DEFAULT 1.0,
    rel_h         REAL NOT NULL DEFAULT 1.0,
    created_at_ms INTEGER NOT NULL
);

-- Tam metin arama (başlık + PDF metni + T-039 el yazısı OCR + T-038 ses transkripti)
CREATE VIRTUAL TABLE IF NOT EXISTS ocr_fts5 USING fts5(
    document_id UNINDEXED,
    page_id     UNINDEXED,
    source_kind UNINDEXED, -- 'title' | 'handwriting' | 'pdf' | 'richtext' | 'transcript'
    content,
    tokenize = 'unicode61 remove_diacritics 2'
);

-- 2B uzamsal indeks (OCR kelime kutuları, yer imi bölgeleri, bağlantılar)
CREATE VIRTUAL TABLE IF NOT EXISTS spatial_regions USING rtree(
    region_id,             -- INTEGER PRIMARY KEY (spatial_region_meta.id ile eşleşir)
    min_x, max_x,
    min_y, max_y
);

CREATE TABLE IF NOT EXISTS spatial_region_meta (
    region_id   INTEGER PRIMARY KEY AUTOINCREMENT,
    page_id     TEXT NOT NULL REFERENCES pages(id) ON DELETE CASCADE,
    kind        TEXT NOT NULL, -- 'ocr_word' | 'bookmark' | 'hyperlink' | 'attachment'
    ref_id      TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sync_state (
    document_id       TEXT PRIMARY KEY REFERENCES documents(id) ON DELETE CASCADE,
    provider          TEXT NOT NULL, -- 'cloudkit' | 'webdav' | 'gdrive' | 'onedrive' | 's3'
    remote_id         TEXT,
    remote_etag       TEXT,
    last_synced_hlc   TEXT,          -- "wall_ms:logical:replica_id"
    pending_chunks    TEXT NOT NULL DEFAULT '[]',
    conflict_status   INTEGER NOT NULL DEFAULT 0, -- 0:clean, 1:conflict, 2:error
    last_error        TEXT,
    updated_at_ms     INTEGER NOT NULL
);

-- UI, Kalem Kutusu, Araç Çubuğu, Silgi, İzole Renk Paletleri & Görünüm Kalıcılığı (CONTRACTS.md §8.6 ile birebir)
CREATE TABLE IF NOT EXISTS ui_preferences (
    pref_key        TEXT PRIMARY KEY NOT NULL, -- "toolbar_layout" | "pen_case" | "eraser_prefs" | "palette_library" | "appearance_eye_care" | "lasso_filter"
    schema_version  INTEGER NOT NULL,
    payload_json    TEXT NOT NULL,             -- Kanonik serde JSON (CONTRACTS.md §8.1–8.5 şemaları)
    updated_unix_ms INTEGER NOT NULL
);

-- Kritik performans indeksleri
CREATE INDEX IF NOT EXISTS idx_folders_parent_order   ON folders(parent_id, trashed_at_ms, order_key);
CREATE INDEX IF NOT EXISTS idx_docs_folder_order      ON documents(folder_id, trashed_at_ms, order_key);
CREATE INDEX IF NOT EXISTS idx_docs_updated           ON documents(trashed_at_ms, updated_at_ms DESC);
CREATE INDEX IF NOT EXISTS idx_docs_favorite          ON documents(is_favorite, trashed_at_ms);
CREATE INDEX IF NOT EXISTS idx_pages_doc_order        ON pages(document_id, order_key);
CREATE INDEX IF NOT EXISTS idx_pages_ocr_dirty        ON pages(ocr_dirty) WHERE ocr_dirty = 1;
CREATE INDEX IF NOT EXISTS idx_bookmarks_doc          ON bookmarks(document_id, page_id);
CREATE INDEX IF NOT EXISTS idx_spatial_meta_page      ON spatial_region_meta(page_id, kind);
```

#### 3.2 LexoRank & Depolama API'si (`crates/ink-storage/src/lexorank.rs`)

```rust
pub const LEXO_ALPHABET: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
pub const LEXO_INITIAL: &str = "0|hzzzzz:";
pub const LEXO_MAX_LEN: usize = 32; // Bu uzunluk aşılırsa kapsam-içi rebalance tetiklenir

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct LexoRank(String);

impl LexoRank {
    /// prev ve next arasında kesinlikle (prev < mid < next) sağlayan O(1) yeni anahtar üretir
    pub fn between(prev: Option<&str>, next: Option<&str>) -> Result<Self, StorageError>;
    pub fn needs_rebalance(&self) -> bool { self.0.len() >= LEXO_MAX_LEN }
    /// Bir klasör veya belgedeki N öğe için eşit aralıklı temiz anahtarlar üretir
    pub fn generate_balanced(count: usize) -> Vec<Self>;
    pub fn as_str(&self) -> &str { &self.0 }
}

#[derive(Debug, Clone, Copy)]
pub enum SortBy {
    ModifiedDesc,
    ModifiedAsc,
    CreatedDesc,
    CreatedAsc,
    TitleAsc,
    TitleDesc,
    CustomOrderKey,
}

#[derive(Debug, Clone)]
pub struct SearchQuery {
    pub text: String,
    pub folder_id: Option<String>,
    pub include_locked: bool, // Varsayılan: false (gizlilik koruması!)
    pub limit: u32,
}
```

#### 3.2b Soğuk Yol UI & Kalem Ergonomisi Kalıcılık Köprüsü (`ui_prefs_repo.rs` + `crates/ink-ffi/src/cold_path.rs` `UiPreferencesApi`)

[CONTRACTS.md](../CONTRACTS.md) Bölüm 8'de tanımlanan `ToolbarLayoutConfig`, `CustomPenCaseConfig`, `PenSlotConfig`, `EraserPreferences`, `ToolPaletteLibrary` (`NamedColorPalette`), `AppearanceEyeCareConfig` ve `LassoFilterMask` şemaları `crates/ink-storage/src/ui_prefs_repo.rs` tarafından `meta.sqlite::ui_preferences` tablosunda şema doğrulamalı olarak saklanır ve `crates/ink-ffi/src/cold_path.rs` üzerinde kanonik `UiPreferencesApi` `UniFFI` nesnesi olarak Dev A (`İmran`)'ın Editör arayüzüne sunulur:

```rust
/// crates/ink-ffi/src/cold_path.rs — CONTRACTS.md §8.6 ile birebir uyumlu UniFFI soğuk-yol köprüsü.
/// Dev A (T-019..T-023) bu trait sayesinde SQLite/rusqlite bağımlılığı olmadan tüm UI tercihlerini okur ve günceller.
pub trait UiPreferencesApi: Send + Sync {
    /// CONTRACTS.md §8.6 kanonik anahtar-değer erişimi ("toolbar_layout" | "pen_case" | "eraser_prefs" | "palette_library" | "appearance_eye_care" | "lasso_filter").
    fn get_ui_preference_json(&self, key: String) -> Result<Option<String>, InkCoreError>;
    /// Şema sürümü, min-1-kalem / max-slot (16) ve max-50-swatch kurallarını doğrulayarak atomik yazar.
    fn set_ui_preference_json(&self, key: String, schema_version: u16, payload_json: String) -> Result<(), InkCoreError>;
    /// Tüm UI tercihlerini fabrika varsayılanlarına sıfırlar.
    fn reset_ui_preferences(&self) -> Result<(), InkCoreError>;

    /// İsimlendirilmiş palet (.json) içe/dışa aktarım yardımcıları (NamedColorPalette doğrulamalı).
    fn export_palette_json(&self, palette_id: String) -> Result<String, InkCoreError>;
    fn import_palette_json(&self, raw_json: String) -> Result<String, InkCoreError>;
}
```

#### 3.3 $O(1)$ QuickLook `ThumbnailProvider` (`apple/Extensions/ThumbnailExtension/`)

```swift
import QuickLookThumbnailing
import UIKit

final class ThumbnailProvider: QLThumbnailProvider {
    override func provideThumbnail(
        for request: QLFileThumbnailRequest,
        _ handler: @escaping (QLThumbnailReply?, Error?) -> Void
    ) {
        let fileURL = request.fileURL
        let maxSize = request.maximumSize
        let reply = QLThumbnailReply(contextSize: maxSize) { () -> Bool in
            // 1. iCloud yer tutucu koruması: indirilmemiş dosyayı zorla indirme!
            if PackageThumbReader.isICloudPlaceholder(fileURL) {
                return PackageThumbReader.drawPlaceholderIcon(in: maxSize)
            }
            // 2. O(1) doğrudan thumb.webp (PackageV2) veya tek-girdi ZIP okuması
            guard let img = PackageThumbReader.readThumbnailImage(at: fileURL) else {
                return PackageThumbReader.drawPlaceholderIcon(in: maxSize)
            }
            // 3. Orantılı sığdırma ve ortalama (0.5 * (maxSize - scaledSize))
            PackageThumbReader.drawAspectFitCentered(img, in: maxSize)
            return true
        }
        handler(reply, nil)
    }
}
```

### 4. Adım Adım Algoritma, Sabitler & Uç Durumlar

1. **Base-36 LexoRank Orta Nokta Hesabı (`between`):**
   - `prev = None, next = None` → `"0|hzzzzz:"`.
   - `prev = None, next = Some(b)` → `b` ile en küçük sınır `"0|000000:"` arasının orta noktası alınır.
   - `prev = Some(a), next = None` → `a`'nın son basamağına sabit adım (`+8` base-36) eklenir (sona eklemede uzunluk patlaması önlenir!).
   - `prev = Some(a), next = Some(b)` (`a < b` şartı doğrulanır; eşitlik veya ters sıra gelirse `Err(StorageError::InvalidRankOrder)`):
     - Her iki gövde eşit uzunluğa sağdan `'0'` ile doldurulur, base-36 tamsayı orta noktası `mid = (A + B) / 2` hesaplanır.
     - Eğer `mid == A` (ardışık değerler, ör. `"a"` ve `"b"`), sonuna `'i'` (base-36 orta karakteri `18/36`) eklenerek `"ai"` üretilir.
     - Üretilen anahtar `LEXO_MAX_LEN = 32` sınırına ulaşırsa repo katmanı tek SQLite işlemi (`BEGIN IMMEDIATE`) içinde o klasörün veya belgenin sıralı öğelerini `generate_balanced(n)` ile yeniden dağıtır.
2. **Kilitli Klasör & Gizlilik Korumaları:**
   - `delete_folder(folder_id)` çağrısı, alt klasörler dahil (`WITH RECURSIVE folder_tree`) herhangi bir `is_locked = 1` belge bulunursa `Err(StorageError::FolderContainsLockedNotes)` ile silmeyi reddeder!
   - `search_fts5(query)` içinde `query.include_locked == false` iken `JOIN documents d ON d.id = ocr_fts5.document_id WHERE d.is_locked = 0 AND d.trashed_at_ms IS NULL` filtresi zorunlu uygulanır.
   - Kilitli notların `ocr_fts5` satırları, kullanıcı "Kilitli Notları Aramada Göster" seçeneğini açıkça açmadıkça veritabanına düz metin olarak **yazılmaz**.
3. **Çöp Kutusu (Trash Bin) 30 Gün Politikası:**
   - Silinen belge/klasör diskte hemen yok edilmez; `trashed_at_ms = now_ms` atanır.
   - Uygulama açılışında arka plan görevi `trashed_at_ms < now_ms - 30 * 86_400_000` olan öğeleri kalıcı siler (`purge_expired_trash`).
4. **QuickLook $O(1)$ Okuma Yolu:**
   - `packageV2` dizininde: doğrudan `<url>/thumb.webp` okunur (`Data(contentsOf:)`). Yoksa yalnızca `<url>/basenote.json` okunup yedek ikon çizilir; `pages/`, `chunks/`, `pdfs/` dizinlerine **asla** dokunulmaz!
   - `ZipEnvelope` (`.lnotezip`) tek dosyasında: ZIP merkezi dizininden (Central Directory) yalnızca `"thumb.webp"` girdisi akışla okunur (200 MB PDF içeren arşivde bile `< 50 KB` bellek tüketimi).
   - `ImageIO` (`CGImageSourceCreateThumbnailAtIndex` + `kCGImageSourceThumbnailMaxPixelSize`) ile dekode boyutunu `max(maxSize.w, maxSize.h) * scale` sınırında tutarak 30 MB extension bellek tavanının çok altında (`< 15 MB`) kalır.
5. **UI/Kalem Tercihleri Kalıcılığı, Adaptif Çalışma Alanı ve 5-Kategorili Ayarlar Kuralları ([09_ui_ux_design_system.md](./09_ui_ux_design_system.md)):**
   - **İlk Açılış Tohumlama (`seed_default_ui_preferences`):** Veritabanı ilk kez oluşturulduğunda varsayılan `CustomPenCaseConfig` (örn. `0.4mm Siyah Dolma Kalem`, `0.6mm Mavi Tükenmez`, `Pastel Sarı Fosforlu`, `Silgi`, `Kement`), `ToolbarLayoutConfig`, `EraserPreferences`, `AppearanceEyeCareConfig` ve her `BrushKind` için birbirinden izole başlangıç `ToolPaletteLibrary` kartelaları (Dolma/Tükenmez için yüksek kontrastlı mürekkepler, Fosforlu için pastel vurgu tonları, Maskeleme Bandı için çalışma renkleri) tek işlemde tohumlanır.
   - **Kalem Kutusu Sınır Korumaları:** `save_pen_case` içinde `slots.is_empty()` ise son kalemin silinmesini engelleyen `InkCoreError::InvalidArgument` döner; `slots.len() > MAX_PEN_SLOTS` (`16`) ise üst sınır hatası döner.
   - **Akıcı Izgara & Apple HIG Ölçek Disiplini:** `NoteGridView` üzerinde sabit `112pt` kart genişliği veya `ScrollView` içine gömülü çoklu yatay kaydırma şeritleri **kesinlikle yasaktır**; `UICollectionViewCompositionalLayout` / `LazyVGrid(.adaptive(minimum: 150, maximum: 220))` ile iPad tam ekran, Stage Manager, Split View ve kompakt iPhone genişliklerine akıcı uyum sağlanır. Görsel ikonlar `20–24pt` olsa dahi her düğme, renk dairesi ve sıralama/filtre çipinin dokunma alanı (`contentShape(Rectangle())`) **`≥ 44×44pt`** olmalı ve tüm metinler `Dynamic Type` (`UIFontMetrics`) desteklemelidir.
   - **Yalın 5-Kategorili Ayarlar & Yeniden Başlatmasız İkon Değişimi:** `WorkspaceSettingsSplitView` yalnızca 5 net kategori (`Appearance & Icons`, `Pen Case & Apple Pencil Pro`, `Paper & Defaults`, `Cloud & Sync`, `Privacy & Vault`) sunar; promosyon banner'ları ve unutulmuş debug satırları barındırmaz. Editör üst çubuğundaki **Tek Tık Birleşik Görünüm & Göz Koruma Popover'ı** ile Ayarlar'daki `Appearance & Icons` sekmesi aynı `AppearanceEyeCareConfig` kaydını paylaşır (6–7 dokunuşluk kopukluk sıfırlanır!). `AlternateIconPickerView` `8–10` küratörlü ikonu `UIApplication.shared.setAlternateIconName(_:)` ile **uygulamayı yeniden başlatmadan** anında uygular.

### 5. TDD Test Planı & Kabul Kriterleri

**Çalıştırma Komutu:**
```powershell
cargo test -p ink-storage --test storage_tests
```

| Test Adı | Senaryo | Kabul Kriteri |
| :--- | :--- | :--- |
| `test_lexorank_10k_head_tail_middle_inserts` | Başa 3.000, sona 3.000, ortaya 4.000 ardışık ekleme | Her adımda kesin `r[i] < r[i+1]`, otomatik rebalance hatasız çalışır |
| `test_fts5_turkish_diacritic_search` | `"İstanbul'da Öğrenci Çözümleri"` indeksle, `"istanbul"`, `"cozum"`, `"ogrenci"` ara | 3 sorgunun tamamı belgeyi `< 5 ms` içinde döndürür |
| `test_rtree_spatial_region_lookup` | 1.000 OCR kutusu ekle, dikdörtgen sorgu yap | Yalnızca kesişen kutular döner, doğruluk `%100` |
| `test_locked_folder_delete_blocked` | Alt klasörde 1 kilitli not varken kök klasörü silmeyi dene | `Err(StorageError::FolderContainsLockedNotes)` döner; hiçbir satır silinmez |
| `test_locked_note_excluded_from_fts5_search` | `is_locked = 1` belge varken `include_locked = false` arama yap | Sonuç listesi `0` kilitli belge içerir |
| `test_ui_prefs_pen_case_and_min_one_pen_guard` | `CustomPenCaseConfig` (çoklu `PenSlotConfig` + 3 kalınlık + hızlı renkler), `ToolbarLayoutConfig`, `EraserPreferences` ve `AppearanceEyeCareConfig` kaydet/oku; `0` kalemli kutuyu kaydetmeyi dene | Tüm alanlar bit-birebir geri okunur; son kalem silinmek istendiğinde deterministik hata döner |
| `test_tool_palette_isolation_and_json_roundtrip` | `Fountain` ve `Highlighter` için farklı aktif palet ata, özel paleti `.json` dışa/içe aktar | Bir aracın paletini değiştirmek diğer `BrushKind` paletini etkilemez; JSON round-trip %100 kayıpsızdır |
| `test_sqlite_wal_concurrent_read_write` | 4 okuyucu + 1 yazıcı iş parçacığı eşzamanlı 500 işlem | `0` `SQLITE_BUSY` hatası, tüm veri tutarlı |
| `test_quicklook_o1_200mb_fixture` (iOS XCTest) | 200 MB sahte PDF içeren `.lnote` paketi üzerinde `PackageThumbReader` | Süre `< 25 ms`, pik RSS `< 15 MB`, PDF dosyası `open()` edilmez |

### 6. Hata Tuzakları & Yapılmayacaklar

- **ASLA sayfa sıralamasında `0, 1, 2, ...` tamsayı `order_index` kullanma:** Tek sürükle-bırakta yüzlerce satırı günceller ve `T-033` CRDT senkronizasyonunda sıralama çakışmaları üretir.
- **ASLA Dev A'nın Editör UI katmanından doğrudan SQLite dosyası açtırma:** Tüm kalem kutusu, araç çubuğu, silgi, palet ve göz koruma tercihleri yalnızca `crates/ink-ffi/src/cold_path.rs` (`UiPreferencesApi`) üzerinden okunup yazılmalıdır.
- **ASLA Çalışma Alanında sabit `112pt` kart genişliği, iç içe `ScrollView`, `0.84×` küçültme ölçeği veya `< 44×44pt` dokunma hedefi kullanma.**
- **ASLA Ayarlar ekranına promosyon banner'ı koyma, unutulmuş debug satırı bırakma veya uygulama ikonu değişiminde yeniden başlatma zorunluluğu getirme.**
- **ASLA `ThumbnailExtension` içinde tüm `.lnotezip` arşivini diske açma veya `PDFDocument` başlatma:** iOS QuickLook eklentisini anında Jetsam OOM ile öldürür.
- **ASLA iCloud yer tutucusu (`.icloud`) dosyasını `ThumbnailProvider` içinde senkron okumaya zorlama:** Sistem arayüzünü bloklar ve gereksiz hücresel veri harcar.
- **ASLA `PRAGMA foreign_keys = ON` açmayı unutma:** SQLite'da varsayılan olarak kapalıdır; her bağlantıda açıkça etkinleştirilmelidir.

---

## `T-028`: Prosedürel Vektör Kağıt Şablon Motoru (`< 20 KB`), 50/50 Canlı Önizlemeli Not Oluşturma, Dual-CTA Şablon Değiştirici & Şifreli Not Kasası (`crates/ink-storage/` + `Workspace/`)

### 1. Görev Özeti & Kapsam

Geleneksel not uygulamalarında yüzlerce statik PDF şablon dosyasıyla (`~5 MB`) taşınan eğitim ve çalışma kağıtlarının tamamı (ve daha fazlası), **`T-028`** içinde **`< 20 KB` toplam boyuta sahip parametrik JSON + prosedürel vektör çizim motoru** ile üretilir. Aynı `PaperTemplateSpec` tanımı hem ekranda Metal/Canvas (`T-016`) hem Yeni Not / Şablon Değiştirme canlı önizlemesinde hem de vektör PDF dışa aktarımında (`T-032`) piksel-kesin ISO 216 / US boyutlarıyla (sıfır 1-pt `A3` MediaBox sapması!), sonsuz arka plan/çizgi rengi ve kesintisiz satır aralığıyla çizilir.

Arayüz katmanında ([09_ui_ux_design_system.md](./09_ui_ux_design_system.md) Bölüm 7 ile tam uyumlu):
- **50/50 Bölünmüş iPad Not Oluşturma Diyaloğu (`CreateNoteDialogView.swift`):** Sol yarıda her parametre değişimine 60/120 Hz hızında anında tepki veren **canlı prosedürel kağıt ve kapak önizlemesi (`LivePaperPreviewCanvas`)**; sağ yarıda ise yapışkan kategori çipleriyle tek temiz kaydırma kabında şablon kategorileri (`Blank`, `Ruled`, `Grid`, `DotGrid`, `Cornell`, `MusicStaff`, `Isometric`, `Planner` + sütunlu/McKinsey düzenler), kağıt arka plan rengi + **Göz Koruma Sıcak Krem (`Warm Cream #FFFEEA`)** tonu, çizgi rengi, **kesintisiz satır aralığı kaydırıcısı (`spacing_pt` + `±` ince adım düğmeleri)**, sayfa boyutu (`A4`/`A5`/`Letter`/`Custom` vb.) ve dikey/yatay (`Portrait`/`Landscape`) yön seçici yer alır.
- **Editör İçi Çift Hedefli (`Dual-CTA`) Şablon Değiştirici (`TemplateSwitcherSheet.swift`):** Mevcut bir defterin kağıt şablonu değiştirilirken canlı vektör önizlemenin yanında kullanıcıya belirsizliğe yer bırakmayan iki açık onay düğmesi sunulur: **`Sadece Bu Sayfa` (`Current Page`)** vs. **`Tüm Sayfalar` (`All Pages`)**.

Üçüncü sütun olarak **`T-028`**, yalnızca arayüzde gizlenen zayıf bir parola kapısı yerine **gerçek uçtan uca kriptografik Not Kasası (`crates/ink-storage/src/vault/`)** kurar: **Argon2id** anahtar türetme + iki katmanlı **MEK/DEK** anahtar hiyerarşisi + parça başına **ChaCha20-Poly1305 AEAD** şifreleme + iOS Keychain / Secure Enclave biyometrik bağlama + `zeroize` bellek silme garantisi!

### 2. Kesin Dosya & Modül Haritası

```text
crates/ink-storage/src/
├── template/
│   ├── mod.rs              # TemplateEngine public API + Dual-CTA uygulama yardımcıları
│   ├── paper_size.rs       # Kesin ISO 216 & US boyut tablosu (f32 pt)
│   ├── schema.rs           # PaperTemplateSpec, TemplateStyle (16 stil — Planner dahil), Orientation, TemplateApplyScope
│   ├── generator.rs        # Deterministik vektör primitif üreticisi (Line, Dot, FillRect, StrokeRect) + kağıt sıcaklığı harmanlama
│   └── presets.rs          # Dahili < 20 KB hazır JSON şablon kataloğu
├── assets/
│   ├── mod.rs              # Cover / Sticker / Font On-Demand varlık yöneticisi
│   ├── manifest.rs         # Varlık kataloğu, SHA-256 doğrulama, WebP/64px font önizleme kuralları
│   └── cache.rs            # 4 kovalı önbellek temizleyici (Templates, Covers, Stickers, Fonts)
└── vault/
    ├── mod.rs              # VaultManager & VaultError
    ├── kdf.rs              # Argon2id (m=65536 KiB, t=3, p=4) + parola güç politikası
    ├── aead.rs             # ChaCha20-Poly1305 per-chunk şifreleme/çözme (AAD bağlı!)
    ├── header.rs           # INKV ikili/JSON kasa başlığı (MEK/DEK sarma)
    └── session.rs          # ZeroizeOnDrop bellek içi anahtar oturumu + otomatik kilit zaman aşımı

apple/InkForgeApp/Workspace/
├── Templates/
│   ├── CreateNoteDialogView.swift  # iPad 50/50 yatay bölünmüş (iPhone dikey uyarlanabilir) Yeni Not diyaloğu (>= 44x44pt, Dynamic Type)
│   ├── LivePaperPreviewCanvas.swift# generate_template_primitives tabanlı 60/120 Hz canlı prosedürel kağıt & kapak önizleme görünümü
│   └── TemplateSwitcherSheet.swift # Editör içi şablon değiştirici: açık "Sadece Bu Sayfa" vs "Tüm Sayfalar" Dual-CTA
└── Vault/
    ├── KeychainEnclaveBridge.swift # SecAccessControl (.biometryCurrentSet) + LAContext FaceID/TouchID
    └── VaultUnlockSheet.swift      # Parola + Biyometrik kilit açma & Kurtarma Anahtarı ekranı
```

### 3. Tam Rust / JSON / Swift Veri Yapıları & API Sözleşmeleri

#### 3.1 Prosedürel Kağıt Şablon Motoru

```rust
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PaperSize {
    A3,      // 841.89 x 1190.55 pt (ISO 216: 297 x 420 mm)
    A4,      // 595.28 x 841.89 pt  (ISO 216: 210 x 297 mm)
    A5,      // 419.53 x 595.28 pt  (ISO 216: 148 x 210 mm)
    A6,      // 297.64 x 419.53 pt  (ISO 216: 105 x 148 mm)
    Letter,  // 612.00 x 792.00 pt  (8.5 x 11 in)
    Legal,   // 612.00 x 1008.00 pt (8.5 x 14 in)
    Tabloid, // 792.00 x 1224.00 pt (11 x 17 in)
    Custom { width_pt: f32, height_pt: f32 },
}

impl PaperSize {
    /// Kesin ISO 216 (1 pt = 25.4 / 72 mm) ve US boyutları — sıfır 1-pt yuvarlama hatası!
    pub fn dimensions_pt(&self, orientation: Orientation) -> (f32, f32) {
        let (w, h) = match *self {
            Self::A3 => (841.89, 1190.55),
            Self::A4 => (595.28, 841.89),
            Self::A5 => (419.53, 595.28),
            Self::A6 => (297.64, 419.53),
            Self::Letter => (612.0, 792.0),
            Self::Legal => (612.0, 1008.0),
            Self::Tabloid => (792.0, 1224.0),
            Self::Custom { width_pt, height_pt } => (width_pt.clamp(72.0, 14400.0), height_pt.clamp(72.0, 14400.0)),
        };
        match orientation {
            Orientation::Portrait => (w, h),
            Orientation::Landscape => (h, w),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Orientation { Portrait, Landscape }

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TemplateStyle {
    Blank,
    Ruled,
    CollegeRule,
    Grid,
    DotGrid,
    CornellRuled,
    CornellGrid,
    McKinsey,
    SingleColumnMargin,
    TwoColumnEqual,
    TwoColumnLeft,
    ThreeColumn,
    MusicStaff,
    IsometricGrid,
    HexGrid,
    EbbinghausReview,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PaperTemplateSpec {
    pub schema_version: u16,            // 1
    pub id: String,
    pub style: TemplateStyle,
    pub paper_size: PaperSize,
    pub orientation: Orientation,
    pub background_rgba: u32,           // Örn: 0xFFFDF8FF (göz yormayan krem)
    pub primary_line_rgba: u32,         // Örn: 0xD1D5DBFF
    pub accent_line_rgba: u32,          // Örn: 0xEF444499 (marj / Cornell ayırıcı)
    pub spacing_pt: f32,                // Varsayılan: 22.68 pt (8 mm)
    pub line_width_pt: f32,             // Varsayılan: 0.5 pt
    pub margins_pt: [f32; 4],           // [left, top, right, bottom]
}

/// Editör içi şablon değiştiricide kullanıcının seçtiği açık uygulama kapsamı (Dual-CTA)
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TemplateApplyScope {
    /// "Sadece Bu Sayfa" (Current Page): yalnızca aktif PageRecord.template_override güncellenir
    CurrentPage,
    /// "Tüm Sayfalar" (All Pages): BaseNoteMeta.default_template güncellenir ve sayfa bazlı override'lar hizalanır
    AllPages,
}

/// Hem Metal GPU shader/renderer (T-016), hem 50/50 CreateNoteDialog canlı önizlemesi hem de Vector PDF Exporter (T-032) tarafından tüketilen saf çizim listesi
#[derive(Debug, Clone, PartialEq)]
pub enum VectorPrimitive {
    FillRect { x: f32, y: f32, w: f32, h: f32, rgba: u32 },
    Line { x0: f32, y0: f32, x1: f32, y1: f32, width_pt: f32, rgba: u32 },
    Dot { cx: f32, cy: f32, radius_pt: f32, rgba: u32 },
    StrokeRect { x: f32, y: f32, w: f32, h: f32, width_pt: f32, rgba: u32 },
}

pub fn generate_template_primitives(spec: &PaperTemplateSpec) -> Vec<VectorPrimitive>;

/// Saf Beyaz (0xFFFFFFFF) ile Göz Koruyucu Sıcak Krem (0xFFFEEAFF) arasında kesintisiz kağıt sıcaklığı enterpolasyonu
pub fn blend_paper_warmth_rgba(base_rgba: u32, warmth_0_to_1: f32) -> u32;
```

#### 3.2 Kriptografik Not Kasası (`crates/ink-storage/src/vault/`)

```rust
use zeroize::{Zeroize, ZeroizeOnDrop};

pub const VAULT_MAGIC: [u8; 4] = *b"INKV";
pub const VAULT_VERSION: u16 = 1;
pub const ARGON2_M_COST_KIB: u32 = 65_536; // 64 MiB bellek sertliği
pub const ARGON2_T_COST: u32 = 3;          // 3 iterasyon
pub const ARGON2_P_COST: u32 = 4;          // 4 paralellik şeridi

#[derive(Zeroize, ZeroizeOnDrop)]
pub struct SecretKey256(pub [u8; 32]);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VaultKeyHeader {
    pub magic: [u8; 4],            // b"INKV"
    pub version: u16,              // 1
    pub argon2_m_kib: u32,         // 65536
    pub argon2_t: u32,             // 3
    pub argon2_p: u32,             // 4
    pub kdf_salt: [u8; 32],        // CSPRNG benzersiz tuz
    pub mek_wrap_nonce: [u8; 12],  // ChaCha20-Poly1305 nonce (KEK -> MEK)
    pub wrapped_mek: Vec<u8>,      // 32 B MEK + 16 B Poly1305 etiketi = 48 B
    pub recovery_salt: [u8; 32],   // 24-bayt kurtarma anahtarı için ayrı KEK tuzu
    pub recovery_nonce: [u8; 12],
    pub recovery_wrapped_mek: Vec<u8>, // 48 B
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NoteDekHeader {
    pub doc_id: String,
    pub key_version: u32,
    pub dek_wrap_nonce: [u8; 12],  // MEK -> DEK sarma nonce
    pub wrapped_dek: Vec<u8>,      // 32 B DEK + 16 B Poly1305 etiketi = 48 B
}

/// chunks/<sha256>.zst içindeki AEAD şifreli ikili zarf
/// Disk düzeni: [magic: "INKE" (4B)] [ver: u16 (2B)] [nonce: 12B] [ciphertext || poly1305_tag(16B)]
pub const CHUNK_AEAD_MAGIC: [u8; 4] = *b"INKE";

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("weak passphrase: must be >= 8 chars with >= 2 character classes")]
    WeakPassphrase,
    #[error("authentication failed (wrong passphrase or tampered ciphertext/AAD)")]
    AuthenticationFailed,
    #[error("vault is locked")]
    VaultLocked,
    #[error("kdf failure: {0}")]
    KdfError(String),
    #[error("malformed vault envelope")]
    MalformedEnvelope,
}

pub struct VaultSession {
    mek: SecretKey256,
    unlocked_at_ms: i64,
    auto_lock_timeout_ms: i64, // Varsayılan: 300_000 (5 dk) veya 0 (hemen kilitle)
}

impl VaultSession {
    pub fn unlock_with_passphrase(header: &VaultKeyHeader, passphrase: &str, now_ms: i64) -> Result<Self, VaultError>;
    pub fn unlock_with_enclave_mek(raw_mek: SecretKey256, now_ms: i64) -> Self;
    pub fn wrap_new_note_dek(&self, doc_id: &str) -> Result<(SecretKey256, NoteDekHeader), VaultError>;
    pub fn unwrap_note_dek(&self, header: &NoteDekHeader) -> Result<SecretKey256, VaultError>;
    pub fn encrypt_chunk(dek: &SecretKey256, doc_id: &str, plain_zst: &[u8]) -> Result<Vec<u8>, VaultError>;
    pub fn decrypt_chunk(dek: &SecretKey256, doc_id: &str, envelope: &[u8]) -> Result<Vec<u8>, VaultError>;
    pub fn is_expired(&self, now_ms: i64) -> bool;
}
```

### 4. Adım Adım Algoritma, Sabitler & Uç Durumlar

**Prosedürel Şablon Geometri Kuralları (`generator.rs`):**
- **Koordinat Sistemi:** Sol-üst `(0, 0)`, sağ-alt `(W, H)` punto (`pt`) cinsinden (PDF export sırasında `y_pdf = H - y` dönüşümü uygulanır).
- **`CornellRuled` / `CornellGrid`:**
  - Üst başlık bölgesi: `y_header = margins.top + 0.10 * (H - margins.top - margins.bottom)`.
  - Alt özet bölgesi: `y_summary = H - margins.bottom - 0.15 * (H - margins.top - margins.bottom)`.
  - Sol ipucu (Cue) sütunu ayırıcısı: `x_cue = margins.left + 0.28 * (W - margins.left - margins.right)`.
  - `accent_line_rgba` ile `1.0 pt` kalınlıkta 3 yapısal ayırıcı çizilir; ana çalışma alanı (`x_cue..W-margins.right`, `y_header..y_summary`) `spacing_pt` aralıklı çizgi veya kare ile doldurulur.
- **`McKinsey`:** Üstte `0.12 * usable_h` yükseklikte kalın çerçeveli "Ana Mesaj / Action Title" kutusu + altında `2` veya `3` sütunlu analiz ızgarası.
- **`MusicStaff`:** Her porte 5 yatay çizgiden oluşur (`staff_line_gap = 6.0 pt`, toplam porte yüksekliği `24.0 pt`, porteler arası boşluk `36.0 pt`, sol/sağ dikey kapatma çizgisi).
- **`IsometricGrid`:** `30°` ve `150°` açılı paralel çizgiler (`tan(30°) = 0.57735027`) + dikey çizgiler `dx = spacing_pt * cos(30°)`.
- **`HexGrid`:** Düz-üst (flat-top) altıgen merkezleri `dx = 1.5 * R`, `dy = sqrt(3) * R`, tek sütunlar `dy / 2` kaydırılır (`R = spacing_pt`).
- **`EbbinghausReview` / `Planner`:** Üstte tarih/konu başlık şeridi, sağda `1 / 2 / 4 / 7 / 15 / 30` gün aralıklı tekrar onay kutuları sütunu ve solda noktalı/çizgili aktif not alanı.

**50/50 Bölünmüş Not Oluşturma & Dual-CTA Şablon Değiştirici UX Kuralları ([09_ui_ux_design_system.md](./09_ui_ux_design_system.md) §7):**
- **iPad 50/50 Yatay Bölünmüş `CreateNoteDialogView`:**
  - **Sol Yarı (`LivePaperPreviewCanvas`):** Seçili kapak veya `generate_template_primitives(&spec)` çıktısını CoreGraphics/Canvas üzerinde gerçek zamanlı çizer; kağıt rengi, göz koruma sıcak krem (`warmth`), çizgi rengi, `spacing_pt` satır aralığı, sayfa boyutu veya `Portrait`/`Landscape` yönü değiştirildiği anda `0` gecikmeyle güncellenir.
  - **Sağ Yarı (Yapılandırıcı Sütun):** Başlık alanı (`Dynamic Type` uyumlu — sabit `pt`/`dp` metin boyutu hatası yasak!), tek dikey kapsayıcı içinde yapışkan kategori çipleri (`Blank`, `Ruled`, `Grid`, `DotGrid`, `Cornell`, `MusicStaff`, `Isometric`, `Planner`), kağıt zemin renk seçici (`Saf Beyaz #FFFFFF`, `Sıcak Krem #FFFEEA`, `Akıllı Koyu #0E0F0F` + özel renk/damlalık), çizgi rengi örnekleri + özel renk, **kesintisiz satır aralığı kaydırıcısı** (`12.0..48.0 pt` + `±` ince adım butonları), boyut (`A4`/`A5`/`Letter`/`A3`/`Custom`) & yön seçici ve birincil `Oluştur` CTA düğmesi. Tüm renk noktaları ve boyut/yön kontrolleri **`≥ 44×44pt`** etkileşim alanına sahiptir; dikey kaydırma içine çoklu yatay karusel gömülmez.
- **Editör İçi `TemplateSwitcherSheet` (`Dual-CTA`):**
  - Açık bir defter içinde şablon değiştirilirken üst/alt onay barında tek muğlak "Onayla" yerine yan yana iki açık hedef CTA sunulur:
    1. **`Sadece Bu Sayfa` (`TemplateApplyScope::CurrentPage`):** Yalnızca aktif `PageRecord.template_override` alanını günceller ve `T-026` Undo yığınına tek sayfalık geri alınabilir işlem yazar.
    2. **`Tüm Sayfalar` (`TemplateApplyScope::AllPages`):** `BaseNoteMeta.default_template` değerini günceller, sayfa override'larını atomik hizalar ve tek adımda geri alınabilir toplu işlem kaydeder.

**On-Demand Varlık & Önbellek Politikası (`assets/`):**
- Ana uygulama ikilisi `< 45 MB` bütçesini korumak için temel paket yalnızca `< 20 KB` prosedürel şablon JSON'ları ve minimal UI fontu taşır.
- Çıkartmalar kayıpsız **WebP** (`<= 512×512 px`), indirilebilir el yazısı fontları ise **64 px yükseklikli statik PNG önizlemelerle** listelenir; font dosyası yalnızca kullanıcı seçtiğinde indirilir/yüklenir.
- Önbellek yöneticisi 4 bağımsız temizleme kovası sunar (`templates`, `covers`, `stickers`, `fonts`) — aktif notlara asla dokunmaz.

**Kriptografik Kasa (Encrypted Vault) Protokolü:**
1. **Parola Politikası:** En az `8` karakter ve en az `2` farklı karakter sınıfı (küçük harf, büyük harf, rakam, sembol). Zayıf parola `VaultError::WeakPassphrase` ile reddedilir.
2. **Anahtar Hiyerarşisi:**
   - `KEK = Argon2id(passphrase, kdf_salt, m=65536 KiB, t=3, p=4) -> 32 B`.
   - `MEK` (256-bit CSPRNG rastgele anahtar), `KEK` ile `ChaCha20-Poly1305` kullanılarak sarılır (`AAD = b"inkforge:vault:mek:v1"`). Böylece kullanıcı parolasını değiştirdiğinde tüm notları yeniden şifrelemek gerekmez — yalnızca `48 B` `wrapped_mek` yeniden sarılır!
   - Her kilitli not kendi rastgele 256-bit `DEK` anahtarına sahiptir; `DEK`, `MEK` ile sarılır (`AAD = format!("inkforge:vault:dek:v1:{doc_id}")`).
3. **Parça Başına AEAD (`encrypt_chunk`):**
   - Her şifrelemede işletim sistemi CSPRNG'sinden (`getrandom`) taze 96-bit (`12 B`) rastgele nonce üretilir.
   - `AAD = format!("inkforge:chunk:v1:{doc_id}")` eklenerek bir belgenin şifreli parçasının başka bir belgeye kopyalanıp yerleştirilmesi (chunk-substitution attack) kriptografik olarak imkansız kılınır!
   - Zstd sıkıştırması şifrelemeden **önce** yapılır (`plain -> Zstd -> ChaCha20-Poly1305`), çünkü şifreli veri sıkıştırılamaz.
4. **iOS Biyometrik Köprü (`KeychainEnclaveBridge.swift`):**
   - Kullanıcı FaceID/TouchID kilidini açtığında, `MEK` baytları iOS Keychain'e `kSecAttrAccessibleWhenUnlockedThisDeviceOnly` + `SecAccessControlCreateWithFlags(..., .biometryCurrentSet, ...)` ile kaydedilir. Cihazda yeni bir parmak izi/yüz eklendiğinde Keychain öğesi işletim sistemi tarafından otomatik geçersiz kılınır ve parola zorunlu olur.
5. **Otomatik Kilit & Bellek Temizliği:** Uygulama arka plana geçtiğinde (`scenePhase == .background`) veya `auto_lock_timeout_ms` dolduğunda `VaultSession` bırakılır (`Drop` -> `zeroize()` RAM'deki `MEK` ve tüm açık `DEK`'leri sıfırlar!).

### 5. TDD Test Planı & Kabul Kriterleri

**Çalıştırma Komutu:**
```powershell
cargo test -p ink-storage --test template_vault_tests
```

| Test Adı | Senaryo | Kabul Kriteri |
| :--- | :--- | :--- |
| `test_presets_total_json_under_20kb` | Tüm 16 dahili şablon önayarını JSON'a serileştir | Toplam boyut `< 20_480` bayt |
| `test_iso216_exact_dimensions` | `A3`, `A4`, `A5`, `A6`, `Letter`, `Legal`, `Tabloid` (Dikey & Yatay) | `|A4.w - 595.28| < 0.01`, `|A3.w - 841.89| < 0.01`, tüm primitifler sayfa sınırları içinde |
| `test_all_16_template_styles_non_empty` | 16 stilin her biri için `generate_template_primitives` çağır | `Blank` hariç tümü geçerli sonlu koordinatlı primitifler üretir (`0` NaN/Inf) |
| `test_paper_warmth_and_dual_cta_apply_scope` | `blend_paper_warmth_rgba` (`0.0 -> #FFFFFF`, `1.0 -> #FFFEEA`) ve 5 sayfalı belgede `CurrentPage` vs `AllPages` şablon değişimi + `Undo` | `CurrentPage` yalnızca hedef sayfayı, `AllPages` tüm belgeyi günceller ve tek `Undo` ile eksiksiz geri döner |
| `test_vault_argon2id_chacha20_roundtrip` | Parola ile kasa oluştur, `DEK` üret, 64 KB chunk şifrele ve çöz | Çözülen baytlar girdiyle bit-birebir eşit; şifreli çıktı düz metin içermiyor |
| `test_vault_tamper_ciphertext_nonce_and_aad` | (a) 1 bit ciphertext çevir, (b) 1 bit nonce çevir, (c) farklı `doc_id` ile çözmeyi dene | 3 senaryonun tamamı `Err(VaultError::AuthenticationFailed)` döner |
| `test_vault_passphrase_change_no_reencrypt` | Parolayı değiştir (`rewrap_mek`), mevcut `NoteDekHeader` ile eski chunk'ı çöz | Eski chunk yeniden şifrelenmeden başarıyla çözülür |
| `test_vault_weak_password_rejected` | `"1234567"`, `"abcdefgh"` (tek sınıf) dene | `Err(VaultError::WeakPassphrase)` |

### 6. Hata Tuzakları & Yapılmayacaklar

- **ASLA şablonlar için yüzlerce statik PDF paketleme:** Tüm temel, Cornell, McKinsey, sütun, müzik porte ve mühendislik ızgaraları prosedürel motordan üretilir.
- **ASLA parola türetmek için çıplak SHA-256 / MD5 / PBKDF2-1000 kullanma:** Mutlaka bellek-sert **Argon2id** (`64 MiB`) kullan.
- **ASLA aynı `(DEK, nonce)` çiftini ikinci kez kullanma:** Her `encrypt_chunk` çağrısı CSPRNG'den taze 96-bit nonce üretmelidir.
- **ASLA yalnızca UI bayrağı (`isLocked = true`) ile yetinme:** Kilitli notların `chunks/*.zst` ve `basenote` hassas alanları diskte ve bulut senkronizasyonunda (`T-034`) gerçekten AEAD şifreli olmalıdır.
- **ASLA kurtarma veya kilit parolasını buluta düz metin gönderme:** Parola yalnızca cihazda Argon2id'den geçer; parola unutulursa yalnızca kullanıcının sakladığı 24-baytlık yerel Kurtarma Anahtarı (`recovery_wrapped_mek`) kasayı açabilir.
