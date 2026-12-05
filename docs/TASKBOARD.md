# InkForge Notes — Ana Görev Tahtası (`TASKBOARD.md`)

> **Kanonik Görev Numaralandırması:** `T-001` .. `T-042` (**42 görev**)  
> **Sahiplik Bölümü:** **Dev A (İmran / `@imran`):** `T-001`..`T-023` (23 görev) • **Dev B (Süleyman / `@suleyman`):** `T-024`..`T-042` (19 görev)  
> **Kural:** Her `/swarm` görevi sonunda adanmış **`handoff-releaser`** ajanı (model: `gemini-4-neon-high`, beceri: `.agents/skills/swarm-handoff-sync/SKILL.md`) yalnızca kendi `T-XXX` satırını günceller (`Todo` -> `In Progress` -> `In Review` -> `Done`), [`docs/HANDOFF_LOG.md`](./HANDOFF_LOG.md) dosyasının en üstüne devir kaydı ekler ve `gh pr create` ile PR açar.

---

## 1. İlerleme Özeti

| Geliştirici | Görev Aralığı | Toplam | Done | In Review | In Progress | Todo | Playbook |
|---|---|---:|---:|---:|---:|---:|---|
| **Dev A (İmran)** | `T-001`..`T-023` | `23` | `0` | `0` | `0` | `23` | [`DEV_A_IMRAN_PLAYBOOK.md`](./playbooks/DEV_A_IMRAN_PLAYBOOK.md) |
| **Dev B (Süleyman)** | `T-024`..`T-042` | `19` | `0` | `0` | `0` | `19` | [`DEV_B_SULEYMAN_PLAYBOOK.md`](./playbooks/DEV_B_SULEYMAN_PLAYBOOK.md) |
| **TOPLAM** | **`T-001`..`T-042`** | **`42`** | **`0`** | **`0`** | **`0`** | **`42`** | [`CI_AND_WINDOWS_TO_IPAD_GUIDE.md`](./playbooks/CI_AND_WINDOWS_TO_IPAD_GUIDE.md) |

---

## 2. Dev A (İmran) Görevleri — `T-001`..`T-023` (Mürekkep Matematiği, Fırçalar, Silgi, FFI, Metal 3 & iPad UI)

### Spec 01 — Mürekkep Matematiği ve Sinyal İşleme ([`01_ink_math_signal_processing.md`](./specs/01_ink_math_signal_processing.md))

| ID | Görev Başlığı | Sprint | Bağımlılık | Crate / Hedef Dizin | Çıkış Kriteri (Özet) | Durum | PR |
|---|---|---|---|---|---|---|---|
| `T-001` | Rust Workspace, `ink-contracts` & Sıfır-Tahsis Arena Temeli | S1 | — | `crates/ink-contracts/`, `crates/ink-math/` | `#[repr(C)]` boyut/hizalama kilit testleri, `#[deny(clippy::indexing_slicing)]`, `cargo test` yeşil | `Todo` | — |
| `T-002` | 3-Kanallı `fit` (`±30 ms`) / `window` (`±20 ms`) Yumuşatma & Nokta Birleştirme | S1 | `T-001` | `crates/ink-math/` | Parabolde 0 faz gecikmesi, `OneEuro2D` kuyruk, `mergeSpacing=0.2 pt` + `mergeTimeLimit=100 ms` | `Todo` | — |
| `T-003` | `120 ms` Gecikmeli Kuvvet Uzlaştırma, 4-Kaynaklı Dinamik Genişlik & `\|dw/ds\|<=0.3` | S1 | `T-002` | `crates/ink-math/` | `realForceWait=120 ms`, `chunkSize=48`, `forceAndSpeed`, `downStroke`/`broadEdge`+`rollAngle`, `85°/75°` basınç konisi | `Todo` | — |
| `T-004` | Çevrimiçi 3B `(x, y, r)` Ramer–Douglas–Peucker Sadeleştirme | S1 | `T-003` | `crates/ink-math/` | `screenWhenZoomedIn` (`0.2 pt / max(1, zoom)`), basınç bükülme noktası koruma, `%60+` sıkıştırma | `Todo` | — |
| `T-005` | Centripetal Catmull-Rom / Kübik Bézier & `45°` Bölme / Katlanma Budamalı Şerit | S1 | `T-004` | `crates/ink-math/` | `α=0.5`, `reach=1/3`, `45°` keskin dönüş bölmesi, `FoldRule::trim`, öz-kesişimsiz şerit | `Todo` | — |
| `T-006` | Adaptif Simpson Yay-Uzunluğu & Sentetik 240 Hz CSV Benchmark Paketi | S1 | `T-005` | `crates/ink-math/` | Derinlik-10 Simpson, 240 Hz CSV/JSON fikstürleri, `criterion` `< 60 µs/sample` & `p99 < 250 µs` | `Todo` | — |

### Spec 02 — Fırçalar, ML-siz Geometri, Poligon Silgi & Windows Sandbox ([`02_brushes_geometry_and_sandbox.md`](./specs/02_brushes_geometry_and_sandbox.md))

| ID | Görev Başlığı | Sprint | Bağımlılık | Crate / Hedef Dizin | Çıkış Kriteri (Özet) | Durum | PR |
|---|---|---|---|---|---|---|---|
| `T-007` | Birleşik Fırça Motoru (Fountain, Ballpoint, Calligraphy, Pencil+LCG, Highlighter, Dashed, Watercolor, Laser) | S2 | `T-005` | `crates/ink-brushes/` | 8+ fırça, 3-turlu LCG (`3877/29573/139968`), 5 dönüş modu, non-buildup highlighter bayrağı | `Todo` | — |
| `T-008` | Masking Tape Çalışma Fırçası (Gizle/Göster Bantlar & Toplu Çalışma Kipi) | S2 | `T-007` | `crates/ink-brushes/` | Doku/desen bantlar, tekil tap-to-toggle durum yönetimi, toplu gizle/göster API | `Todo` | — |
| `T-009` | 0-ms Saf Geometrik Otomatik Şekil Tanıma (`DrawnShape` + Hold-to-Snap) | S2 | `T-005` | `crates/ink-brushes/` | `450 ms` sabit kalem algılama, çizgi/ok/daire/elips/üçgen/dörtgen/çokgen/yay (`< 0.5 ms`, 0 ML) | `Todo` | — |
| `T-010` | 0-ms Saf Geometrik Karalama Silgisi (`ScribbleToErase` — 0 ML) | S2 | `T-005` | `crates/ink-brushes/` | PCA ekseni, `>= 5` geri-dönüş, mürekkep kesişim eşiği, el yazısı `m`/`w`/`e` üzerinde `0` yanlış pozitif | `Todo` | — |
| `T-011` | `i_overlay` Vektör Poligon Silgi & `rstar` R*-Tree Hit-Test / Kement | S2 | `T-005` | `crates/ink-eraser/` | `OverlayRule::Difference` hassas kesme, highlighter filtresi, `rstar < 10 µs` @ 100k, `proptest` 0 panik | `Todo` | — |
| `T-012` | Windows Canlı Çizim & A/B Tekrar Oynatma Laboratuvarı (`ink-sandbox`) | S2 | `T-007`, `T-011` | `crates/ink-sandbox/` | `egui`/`winit` Windows canlı tuval, 240 Hz CSV replay, debug katmanları (normal/fold/µs histogram) | `Todo` | — |

### Spec 03 — Sıfır-Kopya Rust C-ABI & Metal 3 Render Motoru ([`03_rust_c_abi_and_metal3_renderer.md`](./specs/03_rust_c_abi_and_metal3_renderer.md))

| ID | Görev Başlığı | Sprint | Bağımlılık | Crate / Hedef Dizin | Çıkış Kriteri (Özet) | Durum | PR |
|---|---|---|---|---|---|---|---|
| `T-013` | Sıfır-Kopya `extern "C"` C-ABI, `cbindgen` & `InkCore.xcframework` Paketleme | S3 | `T-006`, `T-011` | `crates/ink-ffi/` | Tüm sıcak-yol C-ABI (`catch_unwind`), bit-paketli dönüş, `macos-15` `.xcframework`, 16 KB Android hazırlığı | `Todo` | — |
| `T-014` | Apple Silicon Üçlü Tamponlu `.storageModeShared` `MTLBuffer` Halkası | S3 | `T-013` | `apple/InkForgeApp/Metal/` | `DispatchSemaphore(value: 3)`, sıfır `memcpy` Rust doğrudan yazımı, `< 5 ns` FFI profili | `Todo` | — |
| `T-015` | Metal 3 Shader Paketi (Şerit AA, Instanced Damga `half4`, Çift-Doku Porter-Duff, Lazer) | S3 | `T-014` | `apple/InkForgeApp/Metal/` | `fwidth` AA şerit, `[[instance_id]]` `half4`, `texBase+texActiveStroke` (0 alfa yığılması + `is_null_texture`) | `Todo` | — |
| `T-016` | 0-CPU OKLab / HSV Akıllı Gece Modu Shader'ı & Prosedürel Kağıt Shader'ı | S3 | `T-015` | `apple/InkForgeApp/Metal/` | Ton-koruyucu OKLab ters çevirme (`isBitmapAllBlack` koruması) + keskin GPU prosedürel ızgara/çizgi/porte | `Todo` | — |
| `T-017` | Tembel (`Lazy`) `MetalCanvasView`, Çift-Katman Karo & `VectorTemporaryLayer` | S4 | `T-015` | `apple/InkForgeApp/Canvas/` | Yalnızca aktif/dokulu sayfada Metal tahsisi, `fadeDuration=0`, `16384 px / 100 MP` tavan, boş parlama yok | `Todo` | — |
| `T-018` | Deterministik Bellek Zırhı (`avail/4`), `Watchdog 0.4s`, `MainThreadTripwire` & Android GLES3 Paritesi | S4 | `T-017` | `apple/InkForgeApp/Metal/` | `increased-memory-limit`, `RenderCensus`/`MemoryCensus` HUD, `CanvasRenderBackend` trait paritesi | `Todo` | — |

### Spec 04 — iPadOS Dokunma, Pencil Pro, Görünümler & Çoklu Pencere ([`04_ipad_touch_ui_and_multiwindow.md`](./specs/04_ipad_touch_ui_and_multiwindow.md))

| ID | Görev Başlığı | Sprint | Bağımlılık | Crate / Hedef Dizin | Çıkış Kriteri (Özet) | Durum | PR |
|---|---|---|---|---|---|---|---|
| `T-019` | Doğrudan `UIResponder` `InkTouchView` & `UIUpdateLink` 1-Kare Düşük Gecikme Hattı | S4 | `T-014` | `apple/InkForgeApp/Input/` | 240 Hz `coalesced` + geçici `predicted` + `estimationUpdateIndex`, `<= 8.33 ms` cam gecikmesi | `Todo` | — |
| `T-020` | `PalmRejectionEngine` (`62/72/82 pt`) & Apple Pencil Pro Tam Entegrasyonu | S4 | `T-019` | `apple/InkForgeApp/Input/` | Avuç reddi, 2/3 parmak Undo/Redo, Squeeze `ArcMenuView`, Double-Tap, Hover, `rollAngle`, `DevicePpi` cetvel | `Todo` | — |
| `T-021` | 4 Görünüm/Kaydırma Modu, Sonsuz Tuval, Extend Page, Pull-to-Add & Zoom Kilidi | S5 | `T-017`, `T-019` | `apple/InkForgeApp/Canvas/` | Dikey/Yatay/Tek Sayfa (3B sayfa çevirme)/Sonsuz Tuval, PDF kenar boşluğu genişletme, Zoom Lock | `Todo` | — |
| `T-022` | Çoklu Katman Kompozitörü & Katman Yönetim Arayüzü | S5 | `T-017`, `T-026` | `apple/InkForgeApp/Canvas/` | Ekle/sırala/adlandır/gizle/opaklık/kilitle/birleştir/çoğalt, tüm katman işlemleri geri alınabilir | `Todo` | — |
| `T-023` | 4-Yönlü Uygulama İçi Bölünmüş Ekran, iPadOS Multi-Window & Yüzen Çalışma Tarayıcısı/Video PiP | S5 | `T-021`, `T-027` | `apple/InkForgeApp/Canvas/` | Aynı notta çift görünüm (Reading in Duplicate), Stage Manager multi-scene, kenara yaslanan tarayıcı/video PiP | `Todo` | — |

---

## 3. Dev B (Süleyman) Görevleri — `T-024`..`T-042` (Belge Formatı, Depolama, PDF/Office, Dışa Aktarım, CRDT, Bulut, Ses, OCR, AI & Çalışma)

### Spec 05 — Belge Formatı, Depolama, Undo/Redo, Şablon & Kasa ([`05_document_format_storage_and_undo.md`](./specs/05_document_format_storage_and_undo.md))

| ID | Görev Başlığı | Sprint | Bağımlılık | Crate / Hedef Dizin | Çıkış Kriteri (Özet) | Durum | PR |
|---|---|---|---|---|---|---|---|
| `T-024` | Temiz-Oda `.lnote` `packageV2` Belge Konteyneri (`manifest.lnm`, `basenote.json`, Zstd, `PdfPagePointer`) | S1 | `T-001` | `crates/ink-doc/` | `minReader` kapısı, `strokeCountBeforeSaving` bütünlük denetimi, atomik `fsync`+rename, otomatik kurtarma | `Todo` | — |
| `T-025` | Kompakt Binary Stroke Codec (`%40–50` Depolama Tasarrufu) | S1 | `T-001`, `T-024` | `crates/ink-doc/` | Vektör kalemlerde opsiyonel kuvvet/eğim atlama, 2. derece delta + ZigZag + Zstd, `proptest` round-trip | `Todo` | — |
| `T-026` | Rust Arena Tabanlı Komut Undo/Redo Motoru (11+ Atomik Komut) | S1 | `T-024` | `crates/ink-doc/` | 12+ geri alınabilir komut, işlem gruplama (1 silgi süpürmesi = 1 Undo), bellek tavanlı halka, CRDT-hazır ID | `Todo` | — |
| `T-027` | Yerel Üstveri Deposu (`meta.sqlite`: WAL + FTS5 + R-Tree + LexoRank) & $O(1)$ QuickLook Uzantısı | S2 | `T-024` | `crates/ink-storage/`, `apple/Extensions/ThumbnailExtension/` | `order_key` $O(1)$ sıralama, Türkçe FTS5 (`unicode61 remove_diacritics 2`), Pad/Phone çalışma alanı, `< 15 ms` QuickLook | `Todo` | — |
| `T-028` | Prosedürel Vektör Kağıt Şablon Motoru (`< 20 KB`) & Argon2id Şifreli Kasa | S2 | `T-027` | `crates/ink-storage/`, `apple/InkForgeApp/Workspace/` | Sıfır ISO-216 1-pt sapması, Cornell/porte/izometrik şablonlar, Keychain + Argon2id + ChaCha20-Poly1305 AEAD | `Todo` | — |

### Spec 06 — PDF, %100 Çevrimdışı Office, Zengin Metin & Bantlı Dışa Aktarım ([`06_pdf_offline_office_and_export.md`](./specs/06_pdf_offline_office_and_export.md))

| ID | Görev Başlığı | Sprint | Bağımlılık | Crate / Hedef Dizin | Çıkış Kriteri (Özet) | Durum | PR |
|---|---|---|---|---|---|---|---|
| `T-029` | Yüksek Performanslı PDF Motoru (`PDFKit` + `PdfImageShrinker` OOM Kalkanı + Anahat/Yer İmi/Köprü) | S3 | `T-024` | `apple/InkForgeApp/PDF/` | 300 MB PDF `< 600 MB` RAM, `> 24 MP` XObject küçültme, şifreli PDF, TOC/link/metin seçimi, Android `PdfEngineAdapter` | `Todo` | — |
| `T-030` | **%100 Çevrimdışı JS Office→PDF Dönüştürücü (`WKWebView` + `UIPrintPageRenderer`)** | S3 | `T-029` | `apple/InkForgeApp/OfficeConvert/` | `~2 MB` çevrimdışı `.docx`/`.pptx` JS + sıfır-ağ CSP + `WKURLSchemeHandler` ham `ArrayBuffer` (sıfır Base64 şişmesi) | `Todo` | — |
| `T-031` | Zengin Metin Kutusu, Satır İçi KaTeX/LaTeX Kartı & `VisionKit` Tarayıcı / Görsel Kırpıcı | S3 | `T-027` | `apple/InkForgeApp/PDF/` | TextKit 2 / CommonMark, satır içi LaTeX, `VNDocumentCameraViewController` (0 MB), konu kesme + serbest kırpma | `Todo` | — |
| `T-032` | Bantlı Akışkan JPEG İhracı (`256 KiB` Tampon), Vektör PDF, OpenXML `.pptx` & İçe Aktarım Merkezi | S4 | `T-025`, `T-029` | `crates/ink-doc/`, `apple/InkForgeApp/PDF/` | 10 m sonsuz tuvalde OOM-suz `256 KiB` akış JPEG, vektör PDF (vuruş+köprü+TOC), `.pptx` ve `.lnote` paylaşım | `Todo` | — |

### Spec 07 — CRDT Senkronizasyonu, Çoklu Bulut & Canlı İşbirliği ([`07_crdt_sync_cloud_and_collab.md`](./specs/07_crdt_sync_cloud_and_collab.md))

| ID | Görev Başlığı | Sprint | Bağımlılık | Crate / Hedef Dizin | Çıkış Kriteri (Özet) | Durum | PR |
|---|---|---|---|---|---|---|---|
| `T-033` | Rust HLC + OR-Set CRDT Motoru (Canlı İşbirlikçi Undo/Redo Dahil!) | S4 | `T-024`, `T-026` | `crates/ink-crdt/` | `HlcTimestamp`, `OR-Set`, LexoRank LWW-Map, `ScopedUndoManager`, `proptest` rastgele ayrılma/sıralamada `%100` yakınsama | `Todo` | — |
| `T-034` | Birleşik `CloudStorageAdapter` (`CKSyncEngine` CloudKit + **WebDAV** + Google Drive + OneDrive + S3) | S5 | `T-033` | `crates/ink-sync/` | `code 1772` bağışık `CKSyncEngine`, içerik-adresli Zstd parça protokolü, `> %90` bant genişliği tasarrufu | `Todo` | — |
| `T-035` | SHA-256 Delta Sync Durum Makinesi, Sürüm Geçmişi & Çakışma UX | S5 | `T-034` | `crates/ink-sync/` | `BGProcessingTask`/`WorkManager`, `5 oto + 3 sabitli` anlık görüntü geçmişi, otomatik CRDT birleştirme + temiz Çakışma Kartı | `Todo` | — |
| `T-036` | Canlı İşbirliği WebSocket/Snapshot Protokolü, Opsiyonel Sesli Oda & `60 KB` LAN Wi-Fi HTTP Aktarım | S5 | `T-033`, `T-035` | `crates/ink-sync/` | `0x01` 30 Hz geçici + `0x02` CRDT ikili WS, Audio-Only LiveKit ses odası, `Bonjour _http._tcp` tarayıcı dosya transferi | `Todo` | — |

### Spec 08 — Ses Senkronu, STT, OCR, 0-Ağırlıklı AI, CAS & Çalışma Ekosistemi ([`08_audio_ocr_ai_math_and_study.md`](./specs/08_audio_ocr_ai_math_and_study.md))

| ID | Görev Başlığı | Sprint | Bağımlılık | Crate / Hedef Dizin | Çıkış Kriteri (Özet) | Durum | PR |
|---|---|---|---|---|---|---|---|
| `T-037` | 15 Dakikalık (`900 s`) Parçalı Ses Kaydı, `timeOffset` Vuruş Senkronu, AGC2 & WidgetKit Live Activity | S6 | `T-024` | `apple/InkForgeApp/AudioAI/`, `apple/Extensions/LiveActivityExtension/` | Kesinti/çökme kurtarma, $O(\log N)$ oynatma vurgusu, `0.5x..3.0x`, `StopRecordingIntent(openAppWhenRun=false)` + 12 saat tavan | `Todo` | — |
| `T-038` | Cihaz İçi Konuşmadan Metne (STT) & Sesli Not Stüdyosu | S6 | `T-037` | `apple/InkForgeApp/AudioAI/` | 0 MB iPadOS `Speech`/`DictationTranscriber`, isteğe bağlı izole Sherpa-ONNX `AsrBackend` arayüzü, canlı dalga+transkript | `Todo` | — |
| `T-039` | Sıfır-Ağırlıklı Hibrit El Yazısı OCR & Arka Plan `ocrDirty` FTS5 İndeksleyici (TR `1.08f` Dahil) | S6 | `T-027` | `crates/ink-study/`, `apple/InkForgeApp/AudioAI/` | `PKStrokeRecognizer`/`Vision` + saf Rust `±30°` Türkçe `1.08f` satır kesici, 500 sayfada `< 5 ms` soğuk FTS5 arama | `Todo` | — |
| `T-040` | Sıfır-Ağırlıklı 4-Katmanlı AI Asistanı & `AI Pen` Merkezi (`FoundationModels` + BYOK SSE + LaTeX) | S6 | `T-031`, `T-039` | `apple/InkForgeApp/AudioAI/` | `0` gömülü ağırlık, `FoundationModels` + `SearchMyNotesTool` RAG + ~100 satır SSE + canlı KaTeX/LaTeX + sürüm kontrollü prompt | `Todo` | — |
| `T-041` | İsteğe Bağlı Çevrimdışı Sembolik Matematik CAS & Bilimsel Hesap Makinesi (MathLive/KaTeX + Rust CAS) | S6 | `T-031` | `crates/ink-study/`, `apple/InkForgeApp/AudioAI/` | `< 2.5 MB` çekirdek + Rust cebir/türev + isteğe bağlı indirilebilir tam CAS (`CalculationTimeout` korumalı) | `Todo` | — |
| `T-042` | Öğrenci Çalışma Ekosistemi (6-Aşamalı Ses+Metin Feynman, FSRS-5, **Anki `.apkg`**, Pomodoro & Köprüler) | S6 | `T-027`, `T-040` | `crates/ink-study/`, `apple/InkForgeApp/Study/` | Ses + klavye Feynman, FSRS-5 bilgi kartları, çift yönlü Anki `.apkg`, Pomodoro, belgeler arası bölge köprüsü | `Todo` | — |

---

## 4. Çapraz Bağımlılık Kritik Yolu (Senkronizasyon Noktaları)

```mermaid
flowchart LR
    T001["T-001 (Ortak: ink-contracts)"] --> T002["T-002..T-006 (Dev A: ink-math)"]
    T001 --> T024["T-024..T-026 (Dev B: .lnote + Undo)"]
    T002 --> T007["T-007..T-012 (Dev A: Fırça, Silgi, Sandbox)"]
    T024 --> T027["T-027..T-028 (Dev B: SQLite/FTS5, Şablon, Kasa)"]
    T007 --> T013["T-013..T-018 (Dev A: C-ABI + Metal 3)"]
    T027 --> T029["T-029..T-032 (Dev B: PDF, Office, Export)"]
    T013 --> T019["T-019..T-023 (Dev A: UIUpdateLink, Pencil Pro, Split)"]
    T024 --> T033["T-033..T-036 (Dev B: CRDT, CKSyncEngine/WebDAV, Collab)"]
    T027 --> T037["T-037..T-042 (Dev B: Ses, OCR, AI, CAS, Study)"]
    T019 --> RC["S6 Entegrasyon & TestFlight RC (< 45 MB, <= 8.33 ms)"]
    T033 --> RC
    T037 --> RC
```

> **İlk Gün Kuralı:** `T-001` (`crates/ink-contracts/` + `Cargo.toml` doğrulaması) ilk merge edilen PR olur; bundan sonra Dev A (`T-002`..`T-023`) ve Dev B (`T-024`..`T-042`) **haftalarca sıfır çakışmayla tam paralel** ilerler!
