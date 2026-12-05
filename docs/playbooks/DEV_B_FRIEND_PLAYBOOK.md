# InkForge Notes — Dev B (Arkadaş) Antigravity Uygulama Playbook'u (`T-024` – `T-042`)

> **Sahibi:** **Dev B (Arkadaş)** — `.lnote` Belge Formatı, Kompakt Kodek, Undo/Redo, SQLite WAL/FTS5/LexoRank, Prosedürel Şablonlar & Şifreli Kasa, PDF/Çevrimdışı Office/Export, HLC+OR-Set CRDT, Çoklu Bulut & İşbirliği, Ses/STT, Hibrit OCR, 4-Katmanlı AI, CAS ve Öğrenci Ekosistemi.
>
> **Münhasır Dizinlerin (`.agents/rules/ownership.md`):**
> `crates/ink-doc/`, `crates/ink-storage/`, `crates/ink-crdt/`, `crates/ink-sync/`, `crates/ink-study/`, `apple/InkForgeApp/Workspace/`, `apple/InkForgeApp/PDF/`, `apple/InkForgeApp/OfficeConvert/`, `apple/InkForgeApp/AudioAI/`, `apple/InkForgeApp/Study/`, `apple/Extensions/`
> *(Paylaşımlı sözleşme: `crates/ink-contracts/` & `docs/CONTRACTS.md` — her iki geliştirici onayı gerekir.)*

---

## Paralel Çalışma Stratejisi: Dev A'yı Beklemeden %100 Hız ("Mock-Canvas" Kuralı)

Dev A (İmran) Sprint 1–4 boyunca `ink-math`, `ink-brushes`, `ink-eraser` ve Metal 3 katmanını geliştirirken **sen tek bir gün bile bloklanmayacaksın:**

1. **Sözleşme Kilidi (`T-001`):** Sprint 1'in ilk günü Dev A'nın `T-001` (`ink-contracts`) PR'ını inceleyip onayladıktan hemen sonra `StrokePoint`, `PdfPagePointer`, `HlcTimestamp` ve `.lnote` şemaları sabitlenir.
2. **Sahte (Mock) Tuval & Sentetik Vuruş Üreticisi:** `ink-doc`, `ink-storage`, `ink-crdt`, `ink-sync` ve `ink-study` testlerinde gerçek Apple Pencil veya Metal GPU gerekmez — `proptest` ile üretilmiş sentetik vuruş dizileri, geçici klasörler (`tempfile`) ve bellek-içi SQLite (`:memory:`) + sahte `MockCloudAdapter` kullanarak tüm mantığı Windows PC'nde `< 2 sn` içinde doğrulayabilirsin.
3. **Sıfır Çakışma:** Dev A'nın dizinlerine (`crates/ink-math`, `crates/ink-brushes`, `crates/ink-eraser`, `crates/ink-ffi`, `apple/InkForgeApp/{Canvas,Metal,Input}`) ASLA dokunma; yeni ortak bir alan gerekiyorsa `contract/TXXX-...` adıyla izole bir sözleşme PR'ı aç.

### Dev B Sprint Haritası Özeti

| Sprint | Görev Aralığı | Odak Alanı | Şartname (Spec) |
|---|---|---|---|
| **Sprint 1** | `T-024` – `T-026` | `.lnote` `packageV2`, ikili vuruş kodeki, Arena Undo/Redo | [`05_document_format_storage_and_undo.md`](../specs/05_document_format_storage_and_undo.md) |
| **Sprint 2** | `T-027` – `T-028` | SQLite WAL/FTS5/LexoRank + QuickLook, Prosedürel Şablon + Şifreli Kasa | [`05_document_format_storage_and_undo.md`](../specs/05_document_format_storage_and_undo.md) |
| **Sprint 3** | `T-029` – `T-032` | PDFKit + `PdfImageShrinker`, Çevrimdışı Office, Zengin Metin/LaTeX, Bantlı Export | [`06_pdf_offline_office_and_export.md`](../specs/06_pdf_offline_office_and_export.md) |
| **Sprint 4** | `T-033` – `T-036` | HLC+OR-Set CRDT (İşbirlikçi Undo!), CloudKit/WebDAV Delta Sync, WS & LAN HTTP | [`07_crdt_sync_cloud_and_collab.md`](../specs/07_crdt_sync_cloud_and_collab.md) |
| **Sprint 5** | `T-037` – `T-039` | 15-dk Ses + Live Activity, Cihaz İçi STT, Hibrit El Yazısı OCR + FTS5 | [`08_audio_ocr_ai_math_and_study.md`](../specs/08_audio_ocr_ai_math_and_study.md) |
| **Sprint 6** | `T-040` – `T-042` | 4-Katmanlı 0-Ağırlıklı AI, Sembolik Matematik CAS, FSRS/Anki/Feynman Ekosistemi | [`08_audio_ocr_ai_math_and_study.md`](../specs/08_audio_ocr_ai_math_and_study.md) |

---

## SPRINT 1 — Belge Formatı, Kompakt Kodek & Undo/Redo Motoru (`T-024` – `T-026`)

### `T-024` — Temiz-Oda `.lnote` `packageV2` Belge Konteyneri (`crates/ink-doc/`)

- **Bağımlılık Kontrolü:** Dev A'nın `T-001` (`ink-contracts`) PR'ı `main` dalına merge edilmiş olmalı *(beklerken `T-001` PR incelemesini yapıp onaylayabilirsin)*.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev B (Arkadaş) olarak `T-024` görevini başlatıyorum.
Önce şu dosyaları sırayla oku:
1. `AGENTS.md`, `.agents/rules/architecture.md`, `.agents/rules/ownership.md`
2. `.agents/skills/test-driven-development/SKILL.md` ve `.agents/skills/verification-before-completion/SKILL.md`
3. `docs/CONTRACTS.md` (`.lnote` `packageV2` şema ve sözleşme bölümü)
4. `docs/specs/05_document_format_storage_and_undo.md` içindeki `T-024` bölümü

Adımlar:
- `main` dalından `feat/friend-T024` dalını aç (`git checkout -b feat/friend-T024`).
- Dev A'nın `ink-math` motorunu beklemeden mock/sentetik vuruş fikstürleri kullanarak `crates/ink-doc/` içinde `.lnote` `packageV2` konteynerini uygula:
  - `manifest.lnm` (`formatVersion`, ileriye uyumlu `minReader` kilidi, `writerVersion`, `writtenAt`, `pageCount`, `pdfCount`, `audioCount`).
  - `basenote.json` (sayfalara/PDF'lere dokunmadan hızlı kısmi metadata güncellemesi).
  - İçerik-adresli Zstd parçaları (`chunks/<sha256>.zst`), `pages/<ulid>.lpage`, tekilleştirilmiş `pdfs/<sha256>.pdf` (`PdfPagePointer(pdfHash, pageIndex)` — sayfa çoğaltmada sıfır PDF kopyası!).
  - `strokeCountBeforeSaving` yazma-bütünlük koruyucusu, atomik geçici-dosya + `fsync` + `rename` yazımları ve bozuk paket otomatik yedek kurtarma.
- TDD uygula: `minReader` reddi, yarım kalmış yazım kurtarma ve 0-PDF-kopya çoğaltma testlerini yaz.
- Tüm doğrulamalar geçince `docs/TASKBOARD.md`'de `T-024`'ü `In Review` yap ve `docs/HANDOFF_LOG.md`'ye paket API'sini not et.
```
- **Windows Doğrulama Komutu:**
```powershell
cargo fmt --all -- --check; cargo clippy -p ink-doc --all-targets -- -D warnings; cargo test -p ink-doc
```
- **Dev A'ya El Değiştirme Tetikleyicisi:** `T-024` merge edildiğinde Dev A'nın `T-021` (sayfa modeli / Extend Page) için kesin `basenote.json` ve `.lpage` şeması sabitlenir; `HANDOFF_LOG.md`'de özetle ve Dev A'dan PR incelemesi iste.

---

### `T-025` — Kompakt İkili Vuruş Kodeki (`crates/ink-doc/src/codec.rs`)

- **Bağımlılık Kontrolü:** `T-024` `main` dalına merge edilmiş olmalı (Dev A `T-003`/`T-007` ile pre-baked genişlik bayrağını onaylamışsa kontrol et; değilse `ink-contracts` bayrağı üzerinden devam et).
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev B (Arkadaş) olarak `T-025` görevini başlatıyorum.
Önce `.agents/skills/test-driven-development/SKILL.md`, `.agents/skills/verification-before-completion/SKILL.md`, `docs/CONTRACTS.md` ve `docs/specs/05_document_format_storage_and_undo.md` içindeki `T-025` bölümünü oku.

Adımlar:
- `main` dalından `feat/friend-T025` dalını aç.
- `crates/ink-doc/src/codec.rs` içinde delta-kodlu + Zstd sıkıştırmalı ikili vuruş kodeğini uygula:
  - Bellek-içi `24 B` `InkPoint` yapısını delta-kuantize kablo formatına sıkıştır.
  - Genişliği önceden hesaplanmış (pre-baked) vektör kalemlerde gereksiz `force`/`altitude`/`azimuth` kanallarını atlayarak %40–50 depolama tasarrufu sağla; dokulu fırçalarda (kurşun/kaligrafi/suluboya) tüm eğim/opaklık kanallarını koru.
- `proptest` ile binlerce rastgele vuruşta deterministik round-trip, bozuk byte akışı fuzz güvenliği ve sıkıştırma oranı (`>= 40%`) testlerini yaz.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows Doğrulama Komutu:**
```powershell
cargo clippy -p ink-doc --all-targets -- -D warnings; cargo test -p ink-doc codec
```
- **Dev A'ya El Değiştirme Tetikleyicisi:** Elde edilen bayt/nokta oranını ve fırça-tipi kanal bayraklarını `HANDOFF_LOG.md`'ye yaz (Dev A `T-012` `ink-sandbox` dışa/içe aktarımında doğrudan kullanır).

---

### `T-026` — Rust Arena Tabanlı Komut Undo/Redo Motoru (`crates/ink-doc/src/undo.rs`)

- **Bağımlılık Kontrolü:** `T-024` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev B (Arkadaş) olarak `T-026` görevini başlatıyorum.
Önce `.agents/skills/test-driven-development/SKILL.md`, `.agents/skills/verification-before-completion/SKILL.md`, `docs/CONTRACTS.md` ve `docs/specs/05_document_format_storage_and_undo.md` içindeki `T-026` bölümünü oku.

Adımlar:
- `main` dalından `feat/friend-T026` dalını aç.
- `crates/ink-doc/src/undo.rs` içinde Rust arena tabanlı, bellek-sınırlı halka tamponlu (ring buffer) Undo/Redo motorunu yaz:
  - En az 12 atomik geri alınabilir komut: `AddStroke`, `EraseStrokes`, `SplitStrokeByEraser`, `TransformStrokes`, `RecolorStrokes`, `AddLayer`, `DeleteLayer`, `ReorderLayer`, `MergeLayers`, `AddPage`, `DeletePage`, `ReorderPage`, `ModifyAttachment`.
  - İşlem gruplama (transaction grouping: tek bir silgi hareketiyle 40 vuruş kesmek = 1 Undo adımı).
  - `T-033` CRDT entegrasyonu için nedensel işlem kimlikleri (`OpId`).
- Rastgele komut dizileri üzerinde `apply -> undo -> redo` durum eşdeğerliğini `proptest` ile kanıtla.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows Doğrulama Komutu:**
```powershell
cargo clippy -p ink-doc --all-targets -- -D warnings; cargo test -p ink-doc undo
```
- **Dev A'ya El Değiştirme Tetikleyicisi:** **KRİTİK!** `SplitStrokeByEraser` ve katman komutlarının kesin Rust/FFI arayüzü hazır olur — Dev A'nın `T-020` (iki/üç parmak Undo/Redo) ve `T-022` (Çoklu Katman UI) görevlerinin kilidini açar; `HANDOFF_LOG.md`'de bildir.

---

## SPRINT 2 — SQLite Metadata, Prosedürel Şablonlar & Şifreli Kasa (`T-027` – `T-028`)

### `T-027` — Yerel Metadata Deposu (`crates/ink-storage/` — SQLite WAL/FTS5/LexoRank) & $O(1)$ QuickLook Uzantısı

- **Bağımlılık Kontrolü:** `T-024` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev B (Arkadaş) olarak `T-027` görevini başlatıyorum.
Önce `.agents/skills/test-driven-development/SKILL.md`, `.agents/skills/verification-before-completion/SKILL.md`, `docs/CONTRACTS.md` ve `docs/specs/05_document_format_storage_and_undo.md` içindeki `T-027` bölümünü oku.

Adımlar:
- `main` dalından `feat/friend-T027` dalını aç.
- `crates/ink-storage/` içinde `meta.sqlite` şemasını (`PRAGMA journal_mode=WAL;`, `folders`, `documents`, `pages`, `tags`, `bookmarks`, `ocr_fts5` sanal tablosu, `sync_state`) ve migrasyon sistemini kur.
- $O(1)$ sürükle-bırak sayfa/klasör sıralaması için **LexoRank / kesirli indeksleme (`order_key`)** motorunu uygula (çakışma ve yeniden dengeleme testleriyle!).
- 500 sayfalık sentetik defterde soğuk FTS5 aramasının `< 5 ms` sürdüğünü testle doğrula.
- `apple/InkForgeApp/Workspace/` (uyarlanabilir klasör/çöp/favori/toplu işlem UI sözleşmesi) ve `apple/Extensions/ThumbnailExtension/` ($O(1)$ QuickLook `ThumbnailProvider` — sayfaları veya PDF'i açmadan yalnızca `basenote.json`/`thumb.webp` okur) dosyalarını oluştur.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows Doğrulama Komutu:**
```powershell
cargo clippy -p ink-storage --all-targets -- -D warnings; cargo test -p ink-storage
```
- **Dev A'ya El Değiştirme Tetikleyicisi:** Çalışma Alanı (Workspace) belge seçici protokolü hazır olur; Dev A'nın `T-023` çoklu sekme & bölünmüş ekran (Split Screen) görevini açar.

---

### `T-028` — Prosedürel Vektör Kağıt Şablon Motoru & Kriptografik Not Kasası

- **Bağımlılık Kontrolü:** `T-027` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev B (Arkadaş) olarak `T-028` görevini başlatıyorum.
Önce `.agents/rules/architecture.md` (< 20 KB prosedürel şablon, gerçek AEAD şifreleme, 0 sabit anahtar!), `.agents/skills/test-driven-development/SKILL.md`, `.agents/skills/verification-before-completion/SKILL.md` ve `docs/specs/05_document_format_storage_and_undo.md` içindeki `T-028` bölümünü oku.

Adımlar:
- `main` dalından `feat/friend-T028` dalını aç.
- `crates/ink-storage/` içinde:
  1. **Prosedürel Vektör Kağıt Şablon Motoru (`< 20 KB`):** ISO 216 kesin PostScript noktaları (A3/A4/A5/Letter/Legal/Özel — sıfır 1-pt MediaBox hatası!), yönelim, arka plan rengi, ızgara/nokta/çizgi aralığı, kenar boşlukları, Cornell, McKinsey, 2/3 sütun, müzik portesi, altıgen/izometrik mühendislik ızgarası; isteğe bağlı kapak/çıkartma/font ODR yöneticisi.
  2. **Kriptografik Not Kasası (`crates/ink-storage/src/vault.rs`):** Argon2id KDF + parça başı benzersiz nonce ile ChaCha20-Poly1305 AEAD şifreleme, yanlış parola/kurcalanmış şifreli metin reddi + iOS Keychain/Secure Enclave (biyometrik kilit) köprü arayüzü.
- Şablon geometri doğrulaması + kriptografik round-trip / tamper-detection testlerini geçir.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows Doğrulama Komutu:**
```powershell
cargo clippy -p ink-storage --all-targets -- -D warnings; cargo test -p ink-storage vault template
```
- **Dev A'ya El Değiştirme Tetikleyicisi:** **KRİTİK!** Prosedürel şablon parametre struct'ını `HANDOFF_LOG.md`'ye ekle; Dev A `T-016` prosedürel kağıt Metal shader'ında birebir bu parametreleri GPU uniform'u olarak okuyacak!

---

## SPRINT 3 — PDF Motoru, Çevrimdışı Office, Zengin Metin & Bantlı Export (`T-029` – `T-032`)

### `T-029` — Yüksek Performanslı PDF Motoru & `PdfImageShrinker` OOM Kalkanı

- **Bağımlılık Kontrolü:** `T-024` `main` dalına merge edilmiş olmalı; Dev A'nın `T-014` Xcode projesi henüz oluşmadıysa önce Swift paket/modül dosyalarını + Rust `PdfEngineAdapter` sözleşmesini hazırla.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev B (Arkadaş) olarak `T-029` görevini başlatıyorum.
Önce `.agents/rules/architecture.md` (< 350 MB 500-sayfa PDF PSS hedefi!), `docs/CONTRACTS.md` ve `docs/specs/06_pdf_offline_office_and_export.md` içindeki `T-029` bölümünü oku.

Adımlar:
- `main` dalından `feat/friend-T029` dalını aç.
- `apple/InkForgeApp/PDF/` içinde iPadOS `PDFKit`/`CGPDFDocument` motorunu ve çapraz-platform `PdfEngineAdapter` protokolünü (gelecekte Android `PDFium` uyumlu) uygula:
  - Özel `PdfImageShrinker`: devasa 100 MP gömülü PDF XObject görsellerini render öncesi artımlı küçülterek iOS Jetsam OOM çökmesini önler (Dev A `T-018` `avail/4` bütçesine saygılı).
  - Parolalı PDF açma, İçindekiler (`PDFOutline`), tıklanabilir köprüler + önceki sayfaya dönüş (breadcrumb), metin seçimi & metin kutusu vurgusu, CJK/Unicode yedek font akışı.
- Birim testlerini ve (varsa) macOS CI derlemesini doğrula, `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows / macOS CI Doğrulama Komutu:**
```powershell
cargo test --workspace; gh run watch --exit-status
```
- **Dev A'ya El Değiştirme Tetikleyicisi:** PDF sayfa dokusu sağlayıcı protokolünü (`PdfTileProvider`) `HANDOFF_LOG.md`'ye yaz ki Dev A'nın `T-017` Tembel `MetalCanvasView` katmanı PDF arka planını sıfır kopyayla alt katman olarak gösterebilsin.

---

### `T-030` — %100 Çevrimdışı JS Office → PDF Dönüştürücü (`apple/InkForgeApp/OfficeConvert/`)

- **Bağımlılık Kontrolü:** `T-029` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev B (Arkadaş) olarak `T-030` görevini başlatıyorum.
Önce `.agents/rules/architecture.md` (sıfır bulut maliyeti, sıfır ağ sızıntısı, ArrayBuffer ile %60 az RAM!) ve `docs/specs/06_pdf_offline_office_and_export.md` içindeki `T-030` bölümünü oku.

Adımlar:
- `main` dalından `feat/friend-T030` dalını aç.
- `apple/InkForgeApp/OfficeConvert/` içinde %100 çevrimdışı Office→PDF dönüştürücüyü uygula:
  - `WKWebView` + `WKURLSchemeHandler` ham `ArrayBuffer` aktarımı (Base64 RAM şişmesini önle!) + `.docx`/`.pptx` çevrimdışı JS köprüsü + WebKit yerel `.doc`/`.ppt` yedeği.
  - Sıkı sıfır-ağ Content Security Policy: `default-src 'none'; script-src 'self' 'unsafe-inline';`
  - `UIPrintPageRenderer` / `UIGraphicsPDFRenderer` ile keskin çok sayfalı PDF üretimi + dönüştürme iptali ve zaman aşımı koruması.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **macOS CI Doğrulama Komutu:**
```powershell
gh run watch --exit-status
```
- **Dev A'ya El Değiştirme Tetikleyicisi:** Yok (üretilen PDF doğrudan `T-029` + `T-024` `PdfPagePointer` hattına girer).

---

### `T-031` — Zengin Metin Kutusu, Satır İçi KaTeX/LaTeX Matematik Kartları & `VisionKit` Belge Tarayıcı

- **Bağımlılık Kontrolü:** `T-024`, `T-026` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev B (Arkadaş) olarak `T-031` görevini başlatıyorum.
Önce `.agents/rules/architecture.md` (0 MB OS tarayıcı — 19.3 MB OpenCV YASAK!) ve `docs/specs/06_pdf_offline_office_and_export.md` içindeki `T-031` bölümünü oku.

Adımlar:
- `main` dalından `feat/friend-T031` dalını aç.
- `apple/InkForgeApp/Workspace/` ve ilgili modüllerde:
  - TextKit 2 / SwiftUI yerel Zengin Metin Kutusu (CommonMark Markdown + özel kullanıcı fontları + favori stiller).
  - Satır içi KaTeX/MathLive LaTeX matematik kartı (STEM boşluğunu tamamen kapatır!).
  - `VNDocumentCameraViewController` (0 MB OS belge tarayıcı), `VNGenerateForegroundInstanceMaskRequest` (konu/çıkartma kesimi) ve serbest/dikdörtgen görsel kırpıcı.
- Tüm ekleri `T-026` `ModifyAttachment` Undo komutuyla geri alınabilir bağla.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **macOS CI Doğrulama Komutu:**
```powershell
cargo test -p ink-doc; gh run watch --exit-status
```
- **Dev A'ya El Değiştirme Tetikleyicisi:** Sayfa üzerindeki metin/LaTeX/görsel eklerinin dikdörtgen hit-test sınırlarını Dev A'nın `T-019` `InkTouchView` dokunma yönlendiricisiyle paylaş (`HANDOFF_LOG.md`).

---

### `T-032` — OOM-Korumalı Bantlı Akış Export & Çok Formatlı İçe/Dışa Aktarım Merkezi

- **Bağımlılık Kontrolü:** `T-024`, `T-029` `main` dalına merge edilmiş olmalı (Dev A'nın `T-017` `SnapshotTarget` hazır değilse mock bant üreticisiyle Rust streaming çekirdeğini test et!).
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev B (Arkadaş) olarak `T-032` görevini başlatıyorum.
Önce `.agents/skills/test-driven-development/SKILL.md`, `.agents/skills/verification-before-completion/SKILL.md` ve `docs/specs/06_pdf_offline_office_and_export.md` içindeki `T-032` bölümünü oku.

Adımlar:
- `main` dalından `feat/friend-T032` dalını aç.
- `crates/ink-doc/` (Rust çekirdek) ve `apple/InkForgeApp/PDF/` içinde:
  - **OOM-Korumalı Bantlı Akış JPEG/PNG Exporter:** sabit `256 KiB` I/O tamponu ile satır-satır/bant-bant rasterleştirme (10 metrelik sonsuz tuvalde bile OOM olmaz!).
  - Vektör PDF Exporter (vektör mürekkep + köprüler + yer imleri + içindekiler + arka plan/ek açıklama aç-kapa).
  - OpenXML `.pptx` Slayt Exporter + `.lnote` sıkıştırılmış paylaşım arşivi + `ReceiveImport` merkezi (`PDF`, görseller, `.docx`/`.pptx`, `.lnote`).
- 10.000 px yüksekliğinde sentetik sonsuz tuvalde bellek tepe noktasının sabit kaldığını kanıtlayan test yaz.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows / macOS CI Doğrulama Komutu:**
```powershell
cargo clippy -p ink-doc --all-targets -- -D warnings; cargo test -p ink-doc export
```
- **Dev A'ya El Değiştirme Tetikleyicisi:** `BandRasterSource` trait'ini `HANDOFF_LOG.md`'de bildir; Dev A `T-017` `SnapshotTarget` hazır olduğunda tek satırda bağlar.

---

## SPRINT 4 — CRDT Motoru, Çoklu Bulut Sync & Gerçek Zamanlı İşbirliği (`T-033` – `T-036`)

### `T-033` — Rust HLC + OR-Set CRDT Motoru (Nedensel İşbirlikçi Undo/Redo ile!)

- **Bağımlılık Kontrolü:** `T-001`, `T-026` `main` dalına merge edilmiş olmalı. *(Tamamen Windows PC'de %100 saf Rust olarak geliştirilir ve kanıtlanır!)*
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev B (Arkadaş) olarak `T-033` görevini başlatıyorum.
Önce `.agents/skills/test-driven-development/SKILL.md`, `.agents/skills/verification-before-completion/SKILL.md`, `docs/CONTRACTS.md` ve `docs/specs/07_crdt_sync_cloud_and_collab.md` içindeki `T-033` bölümünü oku.

Adımlar:
- `main` dalından `feat/friend-T033` dalını aç.
- `crates/ink-crdt/` içinde:
  - Hybrid Logical Clock (`HlcTimestamp { wall_ms, logical, replica_id }`) — saat kaymasına (clock skew) dirençli kesin toplam sıralama.
  - Vuruşlar, katmanlar ve ekler için Observed-Remove Set (`OR-Set`) + sayfa sırası ve özellikler için LexoRank LWW-Map.
  - **Nedensel Kullanıcı-Bazlı İşbirlikçi Undo/Redo** (CollaNote'un işbirliğinde Undo'yu kapatma zaafını tamamen çözer: A kullanıcısı Geri Al dediğinde B'nin vuruşlarına dokunmadan yalnızca kendi son nedensel işlemini geri alır!).
- `proptest` ile 3+ düğüm, keyfi çevrimdışı bölünme, rastgele paket sırası bozulması ve çift teslimat altında **%100 Güçlü Nihai Yakınsama (Strong Eventual Consistency)** kanıtı yaz!
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows Doğrulama Komutu:**
```powershell
cargo clippy -p ink-crdt --all-targets -- -D warnings; cargo test -p ink-crdt -- --nocapture
```
- **Dev A'ya El Değiştirme Tetikleyicisi:** İşbirliği sırasında uzaktan gelen `StrokeAdd`/`StrokeTombstone` olaylarının tuvale canlı beslenmesi için `RemoteDeltaCallback` imzasını `HANDOFF_LOG.md`'de paylaş.

---

### `T-034` — Birleşik `CloudStorageAdapter` (`CKSyncEngine` + WebDAV + Drive + OneDrive)

- **Bağımlılık Kontrolü:** `T-024`, `T-033` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev B (Arkadaş) olarak `T-034` görevini başlatıyorum.
Önce `.agents/rules/architecture.md` (%100 TLS 1.3, 0 statik kimlik, iCloud Drive `code 1772` tuzağından kaçınmak için gerçek CloudKit `CKSyncEngine`!), `.agents/skills/test-driven-development/SKILL.md`, `docs/CONTRACTS.md` ve `docs/specs/07_crdt_sync_cloud_and_collab.md` içindeki `T-034` bölümünü oku.

Adımlar:
- `main` dalından `feat/friend-T034` dalını aç.
- `crates/ink-sync/` içinde tek bir içerik-adresli Zstd parça protokolünü (`head`, `get_chunk`, `put_chunk_if_absent`, `put_manifest_if_match`) tanımla:
  - Tam dosya yüklemesi YOK — yalnızca değişen `.lchunk` parçaları gönderilir (`> %90` bant genişliği tasarrufu!).
  - BYOC adaptörleri: **WebDAV / Nextcloud**, Google Drive, OneDrive, S3/MinIO + bellek-içi `MockCloudAdapter`.
  - iOS tarafında `CKSyncEngine` CloudKit taşıyıcı köprüsü.
- `MockCloudAdapter` üzerinde etag çakışması (`412 Precondition Failed`), yarım kesilen yükleme ve tekilleştirme testlerini yaz.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows Doğrulama Komutu:**
```powershell
cargo clippy -p ink-sync --all-targets -- -D warnings; cargo test -p ink-sync
```
- **Dev A'ya El Değiştirme Tetikleyicisi:** Yok (arka plan soğuk yol).

---

### `T-035` — Delta Senkronizasyon Durum Makinesi, Sürüm Geçmişi & Çakışma Çözüm UX'i

- **Bağımlılık Kontrolü:** `T-034` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev B (Arkadaş) olarak `T-035` görevini başlatıyorum.
Önce `.agents/skills/test-driven-development/SKILL.md`, `.agents/skills/verification-before-completion/SKILL.md` ve `docs/specs/07_crdt_sync_cloud_and_collab.md` içindeki `T-035` bölümünü oku.

Adımlar:
- `main` dalından `feat/friend-T035` dalını aç.
- `crates/ink-sync/` içinde:
  - Deterministik Delta Sync durum makinesi (offline kuyruk, üstel geri çekilme, `BGProcessingTask` / gelecek `WorkManager` zamanlayıcı kancaları).
  - Otomatik saatlik + elle adlandırılmış sürüm geçmişi (`5 otomatik + 3 sabit` anlık görüntü budama politikası).
  - Farklı sayfa/vuruşlardaki eşzamanlı düzenlemelerde %100 otomatik CRDT birleştirme; yalnızca indirgenemez metadata/PDF çakışmalarında temiz Çakışma Kartı (`onMergeBoth` dahil) UX modeli.
- Çevrimdışı-çevrimiçi geçiş ve sürüm geri yükleme senaryolarını `cargo test -p ink-sync` ile doğrula.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows Doğrulama Komutu:**
```powershell
cargo clippy -p ink-sync --all-targets -- -D warnings; cargo test -p ink-sync
```
- **Dev A'ya El Değiştirme Tetikleyicisi:** Senkronizasyon rozeti durumu (`SyncBadgeState`) enum'unu `HANDOFF_LOG.md`'de belgele.

---

### `T-036` — Gerçek Zamanlı İşbirliği WebSocket Protokolü, Sesli Odalar & `60 KB` Yerel Wi-Fi HTTP Aktarım

- **Bağımlılık Kontrolü:** `T-033`, `T-034` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev B (Arkadaş) olarak `T-036` görevini başlatıyorum.
Önce `.agents/rules/architecture.md` (yalnızca Audio-Only WebRTC — 12.4 MB video şişkinliği YASAK; LAN aktarımı için sıfır 3. parti sunucu SDK!), `docs/CONTRACTS.md` ve `docs/specs/07_crdt_sync_cloud_and_collab.md` içindeki `T-036` bölümünü oku.

Adımlar:
- `main` dalından `feat/friend-T036` dalını aç.
- `crates/ink-sync/` içinde ikili WebSocket delta çerçeve kodlayıcı/çözücüsünü (`StrokeAdd`, `StrokeTombstone`, `LaserCursor`, `PageOp`), geç katılanlar için nesne-deposu anlık görüntü bootstrap + otomatik delta yakalama protokolünü (5 dk tam yeniden indirme yok!) ve rol/anti-spam moderasyon kurallarını uygula.
- Opsiyonel Audio-Only LiveKit sesli çalışma odası + merkezi `AudioCoordinator` (kayıt-oda dışlaması) protokolünü tanımla.
- `apple/InkForgeApp/Workspace/` içine `60 KB` Yerel Wi-Fi HTTP Tarayıcı Aktarımı (`NWListener` + Bonjour `_http._tcp` + sürükle-bırak web arayüzü + `NSAllowsLocalNetworking`) kur.
- İkili çerçeve round-trip ve moderasyon testlerini geçir, `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows / macOS CI Doğrulama Komutu:**
```powershell
cargo clippy -p ink-sync --all-targets -- -D warnings; cargo test -p ink-sync collab
```
- **Dev A'ya El Değiştirme Tetikleyicisi:** `LaserCursor` geçici koordinat akışını Dev A'nın `T-015` lazer/geçici katman shader'ına bağlanacak şekilde `HANDOFF_LOG.md`'de paylaş.

---

## SPRINT 5 — Ses-Vuruş Senkronu, Cihaz İçi STT & El Yazısı OCR (`T-037` – `T-039`)

### `T-037` — Kesinti-Dirençli 15-dk Segmentli Ses Kaydı (`timeOffset`) & WidgetKit Live Activity

- **Bağımlılık Kontrolü:** `T-024`, `T-027` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev B (Arkadaş) olarak `T-037` görevini başlatıyorum.
Önce `docs/CONTRACTS.md` ve `docs/specs/08_audio_ocr_ai_math_and_study.md` içindeki `T-037` bölümünü oku.

Adımlar:
- `main` dalından `feat/friend-T037` dalını aç.
- `apple/InkForgeApp/AudioAI/` içinde:
  - **15 dakikalık (`900 s`) segmentli Opus/AAC kayıt motoru** (`AVAudioSession` çağrı/kesinti kurtarma + çökme sonrası yetim parça kurtarma + opsiyonel WebRTC AGC2 ses seviyeleme).
  - Her `InkPoint.timeOffset` zaman damgasına kilitli oynatma imleci (`CADisplayLink` ile ses çalarken ilgili vuruşları vurgulama), `0.5x..3.0x` oynatma hızı ve dalga formu üzerinde gezinme.
- `apple/Extensions/LiveActivityExtension/` içinde WidgetKit Live Activity & Dynamic Island (`RecordingActivity`, uygulamayı açmadan durduran `StopRecordingIntent(openAppWhenRun=false)`, `43200 s` / 12 saat tavanı ve sıfır-CPU `SystemClock` Pomodoro sayacı) kur.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **macOS CI Doğrulama Komutu:**
```powershell
cargo test --workspace; gh run watch --exit-status
```
- **Dev A'ya El Değiştirme Tetikleyicisi:** Aktif ses kaydı sırasında tuvaldeki her yeni noktaya yazılacak `activeAudioTimeOffsetMs()` sağlayıcısını `HANDOFF_LOG.md`'de Dev A'ya bildir.

---

### `T-038` — Cihaz İçi Konuşma-Metin (STT) & Sesli Not Stüdyosu

- **Bağımlılık Kontrolü:** `T-037` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev B (Arkadaş) olarak `T-038` görevini başlatıyorum.
Önce `.agents/rules/architecture.md` (0 MB gömülü ağırlık; ilk kurulum < 45 MB!) ve `docs/specs/08_audio_ocr_ai_math_and_study.md` içindeki `T-038` bölümünü oku.

Adımlar:
- `main` dalından `feat/friend-T038` dalını aç.
- `apple/InkForgeApp/AudioAI/` içinde:
  - 0 MB gömülü iPadOS yerel `Speech` / `DictationTranscriber` adaptörü.
  - Gelecek Android veya çevrimdışı Pro modunda isteğe bağlı indirilebilir/izole Sherpa-ONNX (VAD, konuşmacı ayrımı, noktalama) takılabilmesi için temiz `AsrBackend` protokolü.
  - Özel Sesli Not Stüdyosu ekranı (canlı dalga formu, zaman-kilitli transkript, karalama tuvali, AI özet bağlantısı, ses/Markdown dışa aktarım).
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **macOS CI Doğrulama Komutu:**
```powershell
gh run watch --exit-status
```
- **Dev A'ya El Değiştirme Tetikleyicisi:** Yok (Sesli Not Stüdyosu, Dev A'nın `MetalCanvasView` bileşenini salt-tüketici olarak gömer).

---

### `T-039` — Sıfır-Ağırlıklı Hibrit El Yazısı OCR & Arka Plan `ocrDirty` SQLite FTS5 İndeksleyici

- **Bağımlılık Kontrolü:** `T-027` (`meta.sqlite` FTS5) `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev B (Arkadaş) olarak `T-039` görevini başlatıyorum.
Önce `.agents/skills/test-driven-development/SKILL.md`, `.agents/skills/verification-before-completion/SKILL.md` ve `docs/specs/08_audio_ocr_ai_math_and_study.md` içindeki `T-039` bölümünü oku.

Adımlar:
- `main` dalından `feat/friend-T039` dalını aç.
- `crates/ink-study/` (veya şartnamedeki Rust OCR ön-işleme modülü) içinde saf Rust geometrik satır/blok bölücüyü uygula (`±30°` eğimli vadi-kesme algoritması + Türkçe el yazısı `1.08f` kelime-boşluğu katsayısı!).
- `apple/InkForgeApp/AudioAI/` içinde iPadOS yerel vektör `PKStrokeRecognizer` + `Vision` `VNRecognizeTextRequest` yedeği ve boş sayfayı 0 ms'de atlayan arka plan `ocrDirty` kuyruğunu kur; sonuçları doğrudan `T-027` `ocr_fts5` tablosuna indeksle.
- Türkçe ve İngilizce el yazısı satır bölme + kement "Metne Dönüştür" birim testlerini geçir.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows / macOS CI Doğrulama Komutu:**
```powershell
cargo clippy -p ink-study -p ink-storage --all-targets -- -D warnings; cargo test -p ink-study -p ink-storage
```
- **Dev A'ya El Değiştirme Tetikleyicisi:** Kement yüzen eylem çubuğundaki (`T-023`) "Metne Dönüştür" düğmesi için `recognizeStrokes(_:)` giriş noktasını `HANDOFF_LOG.md`'de Dev A ile paylaş.

---

## SPRINT 6 — 4-Katmanlı AI Asistanı, Sembolik Matematik CAS & Öğrenci Ekosistemi (`T-040` – `T-042`)

### `T-040` — Sıfır-Gömülü-Ağırlıklı 4-Katmanlı AI Asistanı & `AI Pen` Merkezi

- **Bağımlılık Kontrolü:** `T-039` (FTS5 yerel RAG indeksi) `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev B (Arkadaş) olarak `T-040` görevini başlatıyorum.
Önce `.agents/rules/architecture.md` (0 bayt gömülü sinir ağı ağırlığı, >150 tipli ağır REST SDK YASAK — ince 100 satırlık URLSession SSE istemcisi, ikili dosyada sabitlenmiş prompt YASAK!) ve `docs/specs/08_audio_ocr_ai_math_and_study.md` içindeki `T-040` bölümünü oku.

Adımlar:
- `main` dalından `feat/friend-T040` dalını aç.
- `apple/InkForgeApp/AudioAI/` içinde 4 katmanlı AI mimarisini uygula:
  - Birleşik `AI Pen` kement girişi (Açıkla / Özetle / Quiz / Metne Dönüştür / Matematik Çöz / Çıkartma Üret).
  - Katman 1: Zayıf-bağlı Apple `FoundationModels` (`permissiveContentTransformations`, `@Generable`, bağlam penceresi sıkıştırma + `SearchMyNotesTool` FTS5 kişisel RAG).
  - Katman 2: İnce BYOK / Bulut LLM SSE akış istemcisi (Markdown + canlı KaTeX/LaTeX render) + yapılandırma/sunucu sürümlü prompt şablonları.
  - OS `ImagePlayground` & `Translation` kancaları.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **macOS CI Doğrulama Komutu:**
```powershell
gh run watch --exit-status
```
- **Dev A'ya El Değiştirme Tetikleyicisi:** `AI Pen` kement seçim tetikleyicisini Dev A'nın `T-023` kement çubuğuna bağla (`HANDOFF_LOG.md`).

---

### `T-041` — İsteğe Bağlı Çevrimdışı Sembolik Matematik CAS & Bilimsel Hesap Makinesi

- **Bağımlılık Kontrolü:** `T-031` (LaTeX blokları) `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev B (Arkadaş) olarak `T-041` görevini başlatıyorum.
Önce `.agents/rules/architecture.md` (44.3 MB CPython şişkinliği KESİNLİKLE YASAK!), `.agents/skills/test-driven-development/SKILL.md` ve `docs/specs/08_audio_ocr_ai_math_and_study.md` içindeki `T-041` bölümünü oku.

Adımlar:
- `main` dalından `feat/friend-T041` dalını aç.
- `crates/ink-study/` içinde hafif saf Rust sembolik değerlendirici & sadeleştiriciyi uygula (aritmetik, cebir, temel türev, denklem çözümü, birim dönüşümü + önleyici zaman aşımı koruması `CalculationTimeout` + gerçek-tanım-kümesi kontrolü).
- `apple/InkForgeApp/Study/` içinde MathLive + KaTeX düzenleyici ve isteğe bağlı indirilebilir (on-demand) tam WASM/SymPy CAS paketi arayüzünü bağla.
- 50+ cebir/türev/zaman-aşımı birim testini Windows'ta geçir, `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows / macOS CI Doğrulama Komutu:**
```powershell
cargo clippy -p ink-study --all-targets -- -D warnings; cargo test -p ink-study cas
```
- **Dev A'ya El Değiştirme Tetikleyicisi:** Yok (kement "Matematik Çöz" eylemi `T-040` hub üzerinden akar).

---

### `T-042` — Öğrenci Aktif Çalışma Ekosistemi (`crates/ink-study/` + SwiftUI)

- **Bağımlılık Kontrolü:** `T-027`, `T-037`, `T-040` ve Dev A'nın `T-008` (Maskeleme Bandı) `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev B (Arkadaş) olarak `T-042` (son görev!) görevini başlatıyorum.
Önce `.agents/skills/test-driven-development/SKILL.md`, `.agents/skills/verification-before-completion/SKILL.md`, `docs/CONTRACTS.md` ve `docs/specs/08_audio_ocr_ai_math_and_study.md` içindeki `T-042` bölümünü oku.

Adımlar:
- `main` dalından `feat/friend-T042` dalını aç.
- `crates/ink-study/` içinde:
  - 5-durumlu **FSRS-5 Aralıklı Tekrar (Spaced-Repetition)** zamanlayıcısı ve not-içi bilgi kartı (flashcard) deposu.
  - **Anki `.apkg` (SQLite + medya + LaTeX/MathJax)** çift yönlü içe/dışa aktarıcısı.
  - **6-Aşamalı Hibrit Ses + Klavye Feynman Aktif Hatırlama Modu** (kütüphanede sessiz klavyeyle de çalışır!).
  - Çapraz belge & bölge köprüleri (`pageID + relativeRect` + geri dönüş hapı / back-stack), dijital planlayıcı şablonları ve etiket/filtre motoru.
- `apple/InkForgeApp/Study/` içinde çalışma arayüzlerini ve Dev A'nın `T-008` Maskeleme Bandı toplu gizle/göster entegrasyonunu tamamla.
- FSRS-5 matematiksel zamanlama + `.apkg` round-trip testlerini geçir, `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows / macOS CI Doğrulama Komutu:**
```powershell
cargo fmt --all -- --check; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace
```
- **Dev A'ya El Değiştirme Tetikleyicisi:** Dev B'nin tüm 19 görevi (`T-024`..`T-042`) tamamlanır! Dev A ile birlikte 42/42 görev tam entegrasyonunu, `size-gate` (`< 30 MB` iOS / `< 45 MB` Android) ve gerçek iPad TestFlight yayın kontrolünü yapın.
