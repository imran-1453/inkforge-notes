# InkForge Notes — Ana Görev Tahtası (`TASKBOARD.md`)

> **Kanonik Görev Numaralandırması:** `T-001` .. `T-043` (**43 görev**)
> **3-Fazlı Teslimat Bölümü:** **Faz 1 Çekirdek MVP (Hf 1–8, `< 25 MB`):** `24` görev • **Faz 2 Pro Tablet v1.0 (Hf 9–18, `< 45 MB`):** `12` görev • **Faz 3 Ekosistem v2.0 (Hf 19–30, On-Demand):** `7` görev (**Toplam = `43` görev**)
> **Sahiplik Bölümü:** **Dev A (İmran / `@imran-1453`):** `T-001`..`T-023` (23 görev: Faz 1 `18` / Faz 2 `4` / Faz 3 `1`) • **Ortak birleştirme:** `T-043` (Faz 1; Dev A yürütür, çift onay) • **Dev B (Süleyman / `@Suleyman-k`):** `T-024`..`T-042` (19 görev: Faz 1 `5` / Faz 2 `8` / Faz 3 `6`)
> **Sıfır-Çakışma Durum Modeli (`P-01` & `P-02`):** Bu dosyadaki Git-izli durum yalnızca **2 kesin değere** sahiptir: **`Todo`** ve **`Done`**. `handoff-releaser` (model: `.agents/model-policy.json`) görev PR'ının içinde yalnızca kendi `T-XXX` satırını `Done` yapar (böylece `main`'e yalnızca PR squash-merge edildiğinde `Done` olarak girer) ve yeni [`docs/handoff/T-XXX.md`](./handoff/README.md) dosyasını oluşturur. Canlı `In Progress` (Draft PR) ve `In Review` (Ready PR) durumunun tek kaynağı **`gh pr list --state open`** çıktısıdır.

---

## 0. 3-Fazlı Yönetici Özeti & UI/UX Yerleşim Tablosu (`24 + 12 + 7 = 43`)

| Faz | Zaman & Paket Tavanı | Görev Sayısı (Dev A / Dev B) | Görev Kapsamı (Tam 43 Görev) | Faz UI/UX Kapsamı ([`09_ui_ux_design_system.md`](./specs/09_ui_ux_design_system.md)) |
|---|---|---:|---|---|
| **Faz 1: Çekirdek MVP** | Hf 1–8 · **`< 25 MB`** | **`24`** (`19` / `5`) | **Dev A:** `T-001`..`T-007`, `T-009`..`T-015`, `T-017`..`T-020`<br>**Dev B:** `T-024`..`T-028`<br>**Ortak:** `T-043` | • **`T-043`:** Uygulama açılışı -> Çalışma Alanı -> çizim ekranı -> kaydet / yeniden aç<br>• **`T-019`:** `InkTouchView` + `UIUpdateLink` 1-kare düşük gecikme<br>• **`T-020`:** Çift `Floating`/`TopSticky` araç çubuğu, Çoklu Kalem Kutusu `CustomPenCase` + 5-katmanlı `PenBarrelView`, 4-kanallı Silgi, 10 yerinde `~300pt` araç popover'ı + canlı `BrushPreviewCanvas`, araca izole Renk Paleti + Piksel Damlalığı, Apple Pencil Pro Squeeze `ArcMenu` + Barrel Roll<br>• **`T-027`:** Akışkan Çalışma Alanı (`Workspace Home`), `UiPreferencesApi`, 5-kategorili `NavigationSplitView` Ayarlar, 8–10 yeniden başlatmasız uygulama ikonu<br>• **`T-028`:** 50/50 canlı önizlemeli Not Oluşturma diyaloğu + Çift-CTA (`Sadece Bu Sayfa` / `Tüm Sayfalar`) şablon değiştirici + `< 20 KB` prosedürel kağıtlar |
| **Faz 2: Pro Tablet v1.0** | Hf 9–18 · **`< 45 MB`** | **`12`** (`4` / `8`) | **Dev A:** `T-016`, `T-021`, `T-022`, `T-023`<br>**Dev B:** `T-029`..`T-032`, `T-034`, `T-035`, `T-039`, `T-041` | • **`T-016`:** 0-CPU OKLab Akıllı Gece Modu shader'ı<br>• **`T-021`:** Okuma/Odak Modu, Tek-Tık Birleşik Görünüm & Göz Koruma Popover'ı, Sonsuz Tuval `Sketch Locator`, Zoom Kilidi<br>• **`T-022`:** Çoklu Katman Kompozitörü & Katman Yönetim Paneli<br>• **`T-023`:** Çoklu Belge Sekme Şeridi, 4-Yönlü Split-Screen (`Reading in Duplicate`), 4-Sekmeli Kenar Çubuğu, Kenara Yaslanan Video PiP + Kare Yakala & Yüzen Tarayıcı, Apple-native `5+•••` Kement Aksiyon Çubuğu |
| **Faz 3: Ekosistem v2.0** *(AI, Ses, Çalışma & CRDT)* | Hf 19–30 · **On-Demand** | **`7`** (`1` / `6`) | **Dev A:** `T-008`<br>**Dev B:** `T-033`, `T-036`, `T-037`, `T-038`, `T-040`, `T-042` | • **`T-008`:** Maskeleme Bandı (`All Hidden / All Display`) çalışma modu<br>• **`T-037`:** Yüzen Ses Kapsülü + `SegmentedSeekBar` + WidgetKit Live Activity<br>• **`T-040`:** `AI Pen` / El Yazısı Güzelleştirme Popover'ı & RAG paneli<br>• **`T-042`:** Yüzen Pomodoro Zamanlayıcı hapı, 6-aşamalı Feynman & FSRS-5/Anki çalışma arayüzü |
| **Toplam** | **30 Hafta** | **`43`** (`24` / `19`) | **`T-001`..`T-043`** | Tüm UI yüzeyleri faz bazında kilitlidir |

> **Faz 2 Senkronizasyon Ayrıştırması (`T-034`):** `T-034` (`CKSyncEngine` + WebDAV içerik-adresli delta sync) artık Faz 3 CRDT motorunu (`T-033`) beklemez; bağımlılığı `T-024`, `T-027` olarak ayrıştırılmıştır. Faz 2'de içerik-adresli delta sync + temiz Çakışma Kartı (`T-035`) tam çalışır; Faz 3'te `T-033` (HLC + OR-Set CRDT) eklendiğinde otomatik çakışmasız CRDT birleştirme devreye girer.

---

## 1. Geliştirici Kapsamı ve Playbook Bağlantıları

| Geliştirici | Görev Aralığı | Toplam Görev | Playbook & Rehber |
|---|---|---:|---|
| **Dev A (İmran / `@imran-1453`)** | `T-001`..`T-023` | `23` | [`DEV_A_IMRAN_PLAYBOOK.md`](./playbooks/DEV_A_IMRAN_PLAYBOOK.md) |
| **Ortak birleştirme (Dev A yürütür, çift onay)** | `T-043` | `1` | [`DEV_A_IMRAN_PLAYBOOK.md`](./playbooks/DEV_A_IMRAN_PLAYBOOK.md) |
| **Dev B (Süleyman / `@Suleyman-k`)** | `T-024`..`T-042` | `19` | [`DEV_B_SULEYMAN_PLAYBOOK.md`](./playbooks/DEV_B_SULEYMAN_PLAYBOOK.md) |
| **Ortak Altyapı, Tasarım Sistemi & CI/CD** | `T-001`..`T-043` | `43` | [`09_ui_ux_design_system.md`](./specs/09_ui_ux_design_system.md) • [`CI_AND_WINDOWS_TO_IPAD_GUIDE.md`](./playbooks/CI_AND_WINDOWS_TO_IPAD_GUIDE.md) • [`docs/handoff/`](./handoff/README.md) |

---

## 2. Dev A (İmran) Görevleri — `T-001`..`T-023` (Mürekkep Matematiği, Fırçalar, Silgi, FFI, Metal 3 & iPad UI)

### Spec 01 — Mürekkep Matematiği ve Sinyal İşleme ([`01_ink_math_signal_processing.md`](./specs/01_ink_math_signal_processing.md))

| ID | Faz | Görev Başlığı | Sprint | Bağımlılık | Crate / Hedef Dizin | Çıkış Kriteri (Özet) | Durum | PR |
|---|---|---|---|---|---|---|---|---|
| `T-001` | **Faz 1** | `ink-math` Sıfır-Tahsis Arena Temeli (`FixedRing`, `ScratchSlab`, `ChunkBuffer`, `Vec2`) | S1 | — | `crates/ink-math/` | Sıfır heap tahsisli arena yapıları, `#![deny(clippy::indexing_slicing)]`, `cargo test` yeşil *(Not: `ink-contracts` Day-0'da kilitlidir)* | `Done` | `feat/imran-T001-math-arena` |
| `T-002` | **Faz 1** | 3-Kanallı `fit` (`±30 ms`) / `window` (`±20 ms`) Yumuşatma & Nokta Birleştirme | S1 | `T-001` | `crates/ink-math/` | Parabolde 0 faz gecikmesi, `OneEuro2D` kuyruk, `mergeSpacing=0.2 pt` + `mergeTimeLimit=100 ms` | `Done` | `feat/imran-T002-signal-smoothing` |
| `T-003` | **Faz 1** | `120 ms` Gecikmeli Kuvvet Uzlaştırma, 4-Kaynaklı Dinamik Genişlik & `\|dw/ds\|<=0.3` | S1 | `T-002` | `crates/ink-math/` | `realForceWait=120 ms`, `chunkSize=48`, `forceAndSpeed`, `downStroke`/`broadEdge`+`rollAngle`, `85°/75°` basınç konisi | `Done` | `feat/imran-T003-force-width-physics` |
| `T-004` | **Faz 1** | Çevrimiçi 3B `(x, y, r)` Ramer–Douglas–Peucker Sadeleştirme | S1 | `T-003` | `crates/ink-math/` | `screenWhenZoomedIn` (`0.2 pt / max(1, zoom)`), basınç bükülme noktası koruma, `%60+` sıkıştırma | `Done` | `feat/imran-T004-online-rdp-3d` |
| `T-005` | **Faz 1** | Centripetal Catmull-Rom / Kübik Bézier & `45°` Bölme / Katlanma Budamalı Şerit | S2 | `T-004` | `crates/ink-math/` | `α=0.5`, `reach=1/3`, `45°` keskin dönüş bölmesi, `FoldRule::trim`, öz-kesişimsiz şerit | `Done` | `feat/imran-T005-centerline-ribbon` |
| `T-006` | **Faz 1** | Adaptif Simpson Yay-Uzunluğu & Sentetik 240 Hz CSV Benchmark Paketi | S2 | `T-005` | `crates/ink-math/` | Derinlik-10 Simpson, 240 Hz CSV/JSON fikstürleri, `criterion` `< 60 µs/sample` & `p99 < 250 µs` | `Done` | `feat/imran-T006-simpson-bench-240hz` |

### Spec 02 — Fırçalar, ML-siz Geometri, Poligon Silgi & Windows Sandbox ([`02_brushes_geometry_and_sandbox.md`](./specs/02_brushes_geometry_and_sandbox.md))

| ID | Faz | Görev Başlığı | Sprint | Bağımlılık | Crate / Hedef Dizin | Çıkış Kriteri (Özet) | Durum | PR |
|---|---|---|---|---|---|---|---|---|
| `T-007` | **Faz 1** | Birleşik Fırça Motoru (Fountain, Ballpoint, Calligraphy, Pencil+LCG, Highlighter, Dashed, Watercolor, Laser) | S2 | `T-005` | `crates/ink-brushes/` | 8+ fırça, bipolar `tip_sharpness` (`-100..+100`), 3-turlu LCG (`3877/29573/139968`), Fosforlu 4 harmanlama (`Auto`/`Normal`/`Multiply`/`Screen`) + non-buildup, Teknik 5 desen (`Single`/`Dashed`/`Wave`/`ZigZag`/`Double`) + `HorizontalLock`, Lazer `Dot`/`Tail` (`0.5–5s`) | `Done` | `feat/imran-T007-unified-brushes` |
| `T-008` | **Faz 3** | Masking Tape Çalışma Fırçası (Gizle/Göster Bantlar & Toplu Çalışma Kipi) | S2 | `T-007` | `crates/ink-brushes/` | 3 çizim modu (`Freehand`/`Line`/`Rect`), doku/desen bantlar, tekil tap-to-toggle, global `All Hidden / All Display` çalışma anahtarı | `Done` | `feat/imran-T008` |
| `T-009` | **Faz 1** | 0-ms Saf Geometrik Otomatik Şekil Tanıma (`DrawnShape` + Hold-to-Snap) | S3 | `T-005` | `crates/ink-brushes/` | `450 ms` sabit kalem algılama, çizgi/ok/daire/elips/üçgen/dörtgen/çokgen/yay (`< 0.5 ms`, 0 ML) | `Done` | `feat/imran-T009-drawn-shape` |
| `T-010` | **Faz 1** | 0-ms Saf Geometrik Karalama Silgisi (`ScribbleToErase` — 0 ML) | S3 | `T-005` | `crates/ink-brushes/` | PCA ekseni, `>= 5` geri-dönüş, mürekkep kesişim eşiği, el yazısı `m`/`w`/`e` üzerinde `0` yanlış pozitif | `Done` | `feat/imran-T010-scribble-erase` |
| `T-011` | **Faz 1** | `i_overlay` Vektör Poligon Silgi & `rstar` R*-Tree Hit-Test / Kement | S3 | `T-005` | `crates/ink-eraser/` | 3 silgi modu (`Stroke`/`Precision`/`Lasso`), `OverlayRule::Difference`, `HighlighterOnly` & `EraseTapes` filtresi, Kement 5 nesne filtresi (`LassoFilterMask`), `rstar < 10 µs` @ 100k, `proptest` 0 panik | `Done` | `feat/imran-T011-polygon-eraser-rtree` |
| `T-012` | **Faz 1** | Windows Canlı Çizim & A/B Tekrar Oynatma Laboratuvarı (`ink-sandbox`) | S3 | `T-007`, `T-011` | `crates/ink-sandbox/` | `egui`/`winit` Windows canlı tuval, 240 Hz CSV replay, debug katmanları (normal/fold/µs histogram) | `Done` | `feat/imran-T012-windows-sandbox` |

### Spec 03 — Sıfır-Kopya Rust C-ABI & Metal 3 Render Motoru ([`03_rust_c_abi_and_metal3_renderer.md`](./specs/03_rust_c_abi_and_metal3_renderer.md))

| ID | Faz | Görev Başlığı | Sprint | Bağımlılık | Crate / Hedef Dizin | Çıkış Kriteri (Özet) | Durum | PR |
|---|---|---|---|---|---|---|---|---|
| `T-013` | **Faz 1** | Sıfır-Kopya `extern "C"` C-ABI Tam Uygulama, `cbindgen` & `InkCore.xcframework` Paketleme | S4 | `T-006`, `T-007`, `T-011` | `crates/ink-ffi/src/hot_path.rs`, `scripts/` | Tüm sıcak-yol C-ABI (`ink_stroke_begin`/`end` + `StrokeNotActive` + `catch_unwind`), R*-Tree hidrasyon & split drain, `macos-15` `.xcframework`, 16 KB Android hazırlığı | `Done` | `feat/imran-T013-c-abi-xcframework` |
| `T-014` | **Faz 1** | Apple Silicon Üçlü Tamponlu `.storageModeShared` `MTLBuffer` Halkası | S4 | `T-013` | `apple/InkForgeApp/Metal/` | `DispatchSemaphore(value: 3)`, sıfır `memcpy` Rust doğrudan yazımı, `< 5 ns` FFI profili | `Done` | `feat/imran-T014-triple-mtlbuffer` |
| `T-015` | **Faz 1** | Metal 3 Shader Paketi (Şerit AA, Instanced Damga `half4`, Çift-Doku Porter-Duff, Lazer) | S4 | `T-014` | `apple/InkForgeApp/Metal/` | `fwidth` AA şerit, `[[instance_id]]` `half4`, `texBase+texActiveStroke` (0 alfa yığılması + `is_null_texture`) | `Done` | `feat/imran-T015-metal3-shaders` |
| `T-016` | **Faz 2** | 0-CPU OKLab / HSV Akıllı Gece Modu Shader'ı & Prosedürel Kağıt Shader'ı | S4 | `T-015` | `apple/InkForgeApp/Metal/` | Ton-koruyucu OKLab ters çevirme (`isBitmapAllBlack` koruması) + keskin GPU prosedürel ızgara/çizgi/porte | `Todo` | — |
| `T-017` | **Faz 1** | Tembel (`Lazy`) `MetalCanvasView`, Çift-Katman Karo & `VectorTemporaryLayer` | S5 | `T-015` | `apple/InkForgeApp/Canvas/` | Yalnızca aktif/dokulu sayfada Metal tahsisi, `fadeDuration=0`, `16384 px / 100 MP` tavan, boş parlama yok | `Done` | `feat/imran-T017c-page-canvas` |
| `T-018` | **Faz 1** | Deterministik Bellek Zırhı (`avail/4`), `Watchdog 0.4s`, `MainThreadTripwire` & Android GLES3 Paritesi | S5 | `T-017` | `apple/InkForgeApp/Metal/` *(ön-PR: `contract/T018-render-backend`)* | `increased-memory-limit`, `RenderCensus`/`MemoryCensus` HUD, `CanvasRenderBackend` trait paritesi | `Done` | `integration/T018-memory-watchdog` |

### Spec 04 — iPadOS Dokunma, Pencil Pro, Görünümler & Çoklu Pencere ([`04_ipad_touch_ui_and_multiwindow.md`](./specs/04_ipad_touch_ui_and_multiwindow.md))

| ID | Faz | Görev Başlığı | Sprint | Bağımlılık | Crate / Hedef Dizin | Çıkış Kriteri (Özet) | Durum | PR |
|---|---|---|---|---|---|---|---|---|
| `T-019` | **Faz 1** | Doğrudan `UIResponder` `InkTouchView` & `UIUpdateLink` 1-Kare Düşük Gecikme Hattı | S5 | `T-014`, `T-017` | `apple/InkForgeApp/Input/` | 240 Hz `coalesced` + geçici `predicted` + `estimationUpdateIndex`, iOS 17 `CADisplayLink` yedeği, `<= 8.33 ms` | `Done` | `feat/imran-T019-ink-touch-updatelink` |
| `T-043` | **Faz 1** | **Ortak:** Uygulamayı Birleştirme — aç, not oluştur, çiz, kapat, yeniden aç | S5 | `T-019`, `T-025`, `T-027` | `apple/InkForgeApp/InkForgeApp.swift`, `apple/InkForgeApp/App/`, `crates/ink-ffi/src/cold_path.rs`, `apple/InkForgeApp/Workspace/` *(dal: `integration/T043-*`, ön-PR: `contract/T043-document-session`)* | Tanılama ekranı yerine Çalışma Alanı açılır; not ve çizim diske yazılır, uygulama kapanıp açılınca ikisi de yerindedir; aynı akış simülatörde UI testi + ekran görüntüsüyle kanıtlanır. `T-027`'nin bağlı olmayan ekranını ve kalıcı olmayan notlarını kapatır | `Done` | `integration/T043g-app-start` |
| `T-020` | **Faz 1** | `PalmRejectionEngine` (`62/72/82 pt`) & Apple Pencil Pro Tam Entegrasyonu | S5 | `T-019`, `T-043` | `apple/InkForgeApp/Input/`, `apple/InkForgeApp/HUD/` | Avuç reddi, 2/3 parmak Undo/Redo, çift araç çubuğu (`Floating`/`TopSticky`), çoklu `CustomPenCase` + 5 katmanlı vektör `PenBarrelView`, 4 kanallı silgi, 10 yerinde `~300pt` popover + `BrushPreviewCanvas`, izole paletler + `PixelEyedropperOverlay`, Squeeze `ArcMenuView`, `Hover`, `rollAngle`, `DevicePpi` cetvel | `Done` | `integration/T020-input` |
| `T-021` | **Faz 2** | 4 Görünüm/Kaydırma Modu, Sonsuz Tuval, Extend Page, Pull-to-Add & Zoom Kilidi | S6 | `T-017`, `T-019`, `T-024` | `apple/InkForgeApp/Canvas/` | Dikey/Yatay/Tek Sayfa (3B sayfa çevirme)/Sonsuz Tuval + `SketchRegionLocator` minimap, PDF kenar genişletme, `ZoomLockPill`, `PageIndicatorPill`, Okuma Modu (`Exit Reading Mode`) & 1-tık `AppearanceEyeCarePopover` | `Todo` | — |
| `T-022` | **Faz 2** | Çoklu Katman Kompozitörü & Katman Yönetim Arayüzü | S6 | `T-017`, `T-026` | `apple/InkForgeApp/Canvas/` | Ekle/sırala/adlandır/gizle/opaklık/kilitle/birleştir/çoğalt, tüm katman işlemleri geri alınabilir | `Todo` | — |
| `T-023` | **Faz 2** | 4-Yönlü Uygulama İçi Bölünmüş Ekran, iPadOS Multi-Window & Yüzen Çalışma Tarayıcısı/Video PiP | S6 | `T-021`, `T-022`, `T-027` | `apple/InkForgeApp/Canvas/` | Çoklu belge sekme şeridi, 4 sekmeli Sol/Sağ yeniden boyutlandırılabilir yan panel, `Reading in Duplicate`, Stage Manager multi-scene, `~20×80pt` kenara katlanan Video/YouTube PiP (+ 1-tık Frame Capture), yüzen tarayıcı & Apple-native `5+•••` Kement Aksiyon Çubuğu | `Todo` | — |

---

## 3. Dev B (Süleyman) Görevleri — `T-024`..`T-042` (Belge Formatı, Depolama, PDF/Office, Dışa Aktarım, CRDT, Bulut, Ses, OCR, AI & Çalışma)

### Spec 05 — Belge Formatı, Depolama, Undo/Redo, Şablon & Kasa ([`05_document_format_storage_and_undo.md`](./specs/05_document_format_storage_and_undo.md))

| ID | Faz | Görev Başlığı | Sprint | Bağımlılık | Crate / Hedef Dizin | Çıkış Kriteri (Özet) | Durum | PR |
|---|---|---|---|---|---|---|---|---|
| `T-024` | **Faz 1** | Temiz-Oda `.lnote` `packageV2` Belge Konteyneri (`manifest.lnm`, `basenote.json`, Zstd, `PdfPagePointer`) | S1 | — | `crates/ink-doc/` | `minReader` kapısı, `strokeCountBeforeSaving` bütünlük denetimi, atomik `fsync`+rename, otomatik kurtarma | `Done` | `feat/suleyman-T024-lnote-container` |
| `T-025` | **Faz 1** | Kompakt Binary Stroke Codec (`%40–50` Depolama Tasarrufu) | S1 | `T-024` | `crates/ink-doc/` | Vektör kalemlerde opsiyonel kuvvet/eğim atlama, 2. derece delta + ZigZag + Zstd, `proptest` round-trip | `Done` | `feat/suleyman-T025-binary-stroke-codec` |
| `T-026` | **Faz 1** | Rust Arena Tabanlı Komut Undo/Redo Motoru (11+ Atomik Komut) | S1 | `T-024`, `T-025` | `crates/ink-doc/` | 12+ geri alınabilir komut, işlem gruplama (1 silgi süpürmesi = 1 Undo), bellek tavanlı halka, CRDT-hazır ID | `Done` | `feat/suleyman-T026-arena-undo-redo` |
| `T-027` | **Faz 1** | Yerel Üstveri Deposu (`meta.sqlite`: WAL + FTS5 + R-Tree + LexoRank) & $O(1)$ QuickLook Uzantısı | S2 | `T-024` | `crates/ink-storage/`, `apple/InkForgeApp/Workspace/`, `apple/Extensions/ThumbnailExtension/` | `order_key` $O(1)$ sıralama, Türkçe FTS5 (`unicode61 remove_diacritics 2`), `ui_preferences` + `UiPreferencesApi` kalıcılığı, adaptif `LazyVGrid(.adaptive(minimum: 150))` çalışma alanı, temiz 5-kategorili `NavigationSplitView` Ayarlar + `8–10` `setAlternateIconName`, `< 15 ms` QuickLook | `Done` | `feat/suleyman-T027-sqlite-workspace-quicklook` |
| `T-028` | **Faz 1** | Prosedürel Vektör Kağıt Şablon Motoru (`< 20 KB`) & Argon2id Şifreli Kasa | S2 | `T-027` | `crates/ink-storage/`, `apple/InkForgeApp/Workspace/` | Sıfır ISO-216 sapma, 50/50 iPad not oluşturma + canlı önizleme, çift-CTA şablon değiştirici (`Current Page`/`All Pages`), Argon2id/ChaCha20-Poly1305 kasa | `Done` | `integration/T028-templates-vault` |

### Spec 06 — PDF, %100 Çevrimdışı Office, Zengin Metin & Bantlı Dışa Aktarım ([`06_pdf_offline_office_and_export.md`](./specs/06_pdf_offline_office_and_export.md))

| ID | Faz | Görev Başlığı | Sprint | Bağımlılık | Crate / Hedef Dizin | Çıkış Kriteri (Özet) | Durum | PR |
|---|---|---|---|---|---|---|---|---|
| `T-029` | **Faz 2** | Yüksek Performanslı PDF Motoru (`PDFKit` + `PdfImageShrinker` OOM Kalkanı + Anahat/Yer İmi/Köprü) | S3 | `T-024`, `T-027` | `apple/InkForgeApp/PDF/` | 300 MB PDF `< 600 MB` RAM, `> 24 MP` XObject küçültme, şifreli PDF, TOC/link/metin seçimi, Android `PdfEngineAdapter` | `Todo` | — |
| `T-030` | **Faz 2** | **%100 Çevrimdışı JS Office→PDF Dönüştürücü (`WKWebView` + `UIPrintPageRenderer`)** | S3 | `T-029` | `apple/InkForgeApp/OfficeConvert/` | `~2 MB` çevrimdışı `.docx`/`.pptx` JS + sıfır-ağ CSP + `WKURLSchemeHandler` ham `ArrayBuffer` (sıfır Base64 şişmesi) | `Todo` | — |
| `T-031` | **Faz 2** | Zengin Metin Kutusu, Satır İçi KaTeX/LaTeX Kartı & `VisionKit` Tarayıcı / Görsel Kırpıcı | S3 | `T-024`, `T-026`, `T-027` | `apple/InkForgeApp/Workspace/Attachments/`, `crates/ink-doc/` | TextKit 2 / CommonMark, satır içi LaTeX, `VNDocumentCameraViewController` (0 MB), konu kesme + serbest kırpma | `Todo` | — |
| `T-032` | **Faz 2** | Bantlı Akışkan JPEG İhracı (`256 KiB` Tampon), Vektör PDF, OpenXML `.pptx` & İçe Aktarım Merkezi | S3 | `T-024`, `T-025`, `T-028`, `T-029`, `T-030`, `T-031` | `crates/ink-doc/`, `apple/InkForgeApp/PDF/` | 10 m sonsuz tuvalde OOM-suz `256 KiB` akış JPEG, vektör PDF (vuruş+köprü+TOC), `.pptx` ve `.lnote` paylaşım | `Todo` | — |

### Spec 07 — CRDT Senkronizasyonu, Çoklu Bulut & Canlı İşbirliği ([`07_crdt_sync_cloud_and_collab.md`](./specs/07_crdt_sync_cloud_and_collab.md))

| ID | Faz | Görev Başlığı | Sprint | Bağımlılık | Crate / Hedef Dizin | Çıkış Kriteri (Özet) | Durum | PR |
|---|---|---|---|---|---|---|---|---|
| `T-033` | **Faz 3** | Rust HLC + OR-Set CRDT Motoru (Canlı İşbirlikçi Undo/Redo Dahil!) | S4 | `T-024`, `T-026` | `crates/ink-crdt/` | `HlcTimestamp`, `OR-Set`, LexoRank LWW-Map, `ScopedUndoManager`, `proptest` rastgele ayrılma/sıralamada `%100` yakınsama | `Todo` | — |
| `T-034` | **Faz 2** | Birleşik `CloudStorageAdapter` (`CKSyncEngine` CloudKit + **WebDAV** + Google Drive + OneDrive + S3) | S4 | `T-024`, `T-027` | `crates/ink-sync/` | `code 1772` bağışık `CKSyncEngine`, içerik-adresli Zstd parça protokolü, `> %90` bant genişliği tasarrufu *(Faz 2'de delta sync bağımsız çalışır; Faz 3 `T-033` ile CRDT birleştirme eklenir)* | `Todo` | — |
| `T-035` | **Faz 2** | SHA-256 Delta Sync Durum Makinesi, Sürüm Geçmişi & Çakışma UX | S4 | `T-034` | `crates/ink-sync/` | `BGProcessingTask`/`WorkManager`, `5 oto + 3 sabitli` anlık görüntü geçmişi, Faz 2 içerik-adresli delta sync + temiz Çakışma Kartı *(Faz 3 `T-033` ile otomatik CRDT birleştirme)* | `Todo` | — |
| `T-036` | **Faz 3** | Canlı İşbirliği WebSocket/Snapshot Protokolü, Opsiyonel Sesli Oda & `60 KB` LAN Wi-Fi HTTP Aktarım | S4 | `T-025`, `T-032`, `T-033`, `T-034`, `T-035` | `crates/ink-sync/`, `apple/InkForgeApp/{Collab,TransferViaHTTP}/` | `0x01` 30 Hz geçici + `0x02` CRDT ikili WS, Audio-Only LiveKit ses odası, `Bonjour _http._tcp` tarayıcı dosya transferi | `Todo` | — |

### Spec 08 — Ses Senkronu, STT, OCR, 0-Ağırlıklı AI, CAS & Çalışma Ekosistemi ([`08_audio_ocr_ai_math_and_study.md`](./specs/08_audio_ocr_ai_math_and_study.md))

| ID | Faz | Görev Başlığı | Sprint | Bağımlılık | Crate / Hedef Dizin | Çıkış Kriteri (Özet) | Durum | PR |
|---|---|---|---|---|---|---|---|---|
| `T-037` | **Faz 3** | 15 Dakikalık (`900 s`) Parçalı Ses Kaydı, `timeOffset` Vuruş Senkronu, AGC2 & WidgetKit Live Activity | S5 | `T-024`, `T-025`, `T-027` | `apple/InkForgeApp/AudioAI/`, `apple/Extensions/LiveActivityExtension/` | Kesinti/çökme kurtarma, $O(\log N)$ oynatma vurgusu, yüzen ses kapsülü + `SegmentedSeekBar` (`0.5x..3.0x`), `StopRecordingIntent(openAppWhenRun=false)` + 12 saat tavan | `Todo` | — |
| `T-038` | **Faz 3** | Cihaz İçi Konuşmadan Metne (STT) & Sesli Not Stüdyosu | S5 | `T-037` | `apple/InkForgeApp/AudioAI/` | 0 MB iOS 26+ `SpeechAnalyzer`/`SpeechTranscriber` (uzun ders) + iOS 17–25 `SFSpeechRecognizer` yedeği, `#available` + SDK koruması | `Todo` | — |
| `T-039` | **Faz 2** | Sıfır-Ağırlıklı Hibrit El Yazısı OCR & Arka Plan `ocrDirty` FTS5 İndeksleyici (TR `1.08f` Dahil) | S5 | `T-011`, `T-027` | `crates/ink-study/`, `apple/InkForgeApp/AudioAI/` | `PKStrokeRecognizer` (iOS 27+) / `Vision` (iOS 17+) + saf Rust `±30°` Türkçe `1.08f` satır kesici, 500 sayfada `< 5 ms` soğuk FTS5 arama | `Todo` | — |
| `T-040` | **Faz 3** | Sıfır-Ağırlıklı 4-Katmanlı AI Asistanı & `AI Pen` Merkezi (`FoundationModels` + BYOK SSE + LaTeX) | S6 | `T-031`, `T-039`, `T-041` | `apple/InkForgeApp/AudioAI/` | `0` gömülü ağırlık, `FoundationModels` (iOS 26+) + `SearchMyNotesTool` RAG + ~100 satır SSE + `AI Pen` / El Yazısı Güzelleştirme popover'ı + canlı KaTeX/LaTeX + sürüm kontrollü prompt | `Todo` | — |
| `T-041` | **Faz 2** | İsteğe Bağlı Çevrimdışı Sembolik Matematik CAS & Bilimsel Hesap Makinesi (MathLive/KaTeX + Rust CAS) | S6 | `T-031` | `crates/ink-study/`, `apple/InkForgeApp/AudioAI/` | `< 2.5 MB` çekirdek + Rust cebir/türev + isteğe bağlı indirilebilir tam CAS (`CalculationTimeout` korumalı) | `Todo` | — |
| `T-042` | **Faz 3** | Öğrenci Çalışma Ekosistemi (6-Aşamalı Ses+Metin Feynman, FSRS-5, **Anki `.apkg`**, Pomodoro & Köprüler) | S6 | `T-008`, `T-027`, `T-028`, `T-032`, `T-037`, `T-038`, `T-040` | `crates/ink-study/`, `apple/InkForgeApp/Study/` | Ses + klavye Feynman, FSRS-5 bilgi kartları, çift yönlü Anki `.apkg`, yüzen `FloatingTimerPill` (Pomodoro/Kronometre), belgeler arası bölge köprüsü + bağlantı geri dönüş ekmek kırıntısı | `Todo` | — |

---

## 4. 3-Fazlı Kritik Yol ve Senkronizasyon Akışı (`Faz 1 -> Faz 2 -> Faz 3`)

```mermaid
flowchart LR
    D0["Day-0 (Kilitli: ink-contracts v1 + XcodeGen + UniFFI)"]

    subgraph F1["Faz 1: Çekirdek MVP (Hf 1-8 · < 25 MB · 24 Görev)"]
        direction TB
        F1A1["Dev A: T-001..T-006 (ink-math)"] --> F1A2["Dev A: T-007, T-009..T-012 (Fırça, Geometri, Silgi, Sandbox)"]
        F1A2 --> F1A3["Dev A: T-013..T-015, T-017..T-019 (C-ABI, Metal 3, InkTouchView)"]
        F1B1["Dev B: T-024..T-026 (.lnote, Binary Codec, Arena Undo)"] --> F1B2["Dev B: T-027..T-028 (SQLite/FTS5, Workspace Home, 50/50 Oluşturma, Şablon, Kasa)"]
        F1J["Ortak: T-043 (Aç, not oluştur, çiz, kapat, yeniden aç)"]
        F1A4["Dev A: T-020 (Çift Araç Çubuğu & Pencil Pro)"]
        F1G["Faz 1 Çıkış Kapısı: < 25 MB, <= 8.33 ms MVP"]
        F1A3 --> F1J
        F1B1 --> F1J
        F1J --> F1A4
        F1A4 --> F1G
        F1B2 --> F1G
    end

    subgraph F2["Faz 2: Pro Tablet v1.0 (Hf 9-18 · < 45 MB · 12 Görev)"]
        direction TB
        F2A["Dev A: T-016, T-021..T-023 (OKLab Gece, Odak/Göz Koruma, Katmanlar, Split/PiP/Kement)"]
        F2B1["Dev B: T-029..T-032 (PDF, Çevrimdışı Office, Rich Text/VisionKit, Bantlı Export)"]
        F2B2["Dev B: T-034..T-035, T-039, T-041 (CKSyncEngine/WebDAV Delta Sync, TR OCR/FTS5, CAS)"]
        F2G["Faz 2 Çıkış Kapısı: Pro Tablet v1.0 (< 45 MB, TestFlight RC)"]
        F2A --> F2G
        F2B1 --> F2G
        F2B2 --> F2G
    end

    subgraph F3["Faz 3: Ekosistem v2.0 (Hf 19-30 · On-Demand · 7 Görev)"]
        direction TB
        F3A["Dev A: T-008 (Maskeleme Bandı Çalışma Modu)"]
        F3B1["Dev B: T-033, T-036 (HLC + OR-Set CRDT, Canlı İşbirliği & LAN HTTP)"]
        F3B2["Dev B: T-037..T-038, T-040, T-042 (Ses/Live Activity, STT, AI Pen/RAG, Feynman/FSRS/Anki/Pomodoro)"]
        F3G["Faz 3 Çıkış Kapısı: Ekosistem v2.0 (Tam AI, Ses, Çalışma & CRDT)"]
        F3A --> F3G
        F3B1 --> F3G
        F3B2 --> F3G
    end

    D0 --> F1A1
    D0 --> F1B1
    F1G --> F2A
    F1G --> F2B1
    F1G --> F2B2
    F2G --> F3A
    F2G --> F3B1
    F2G --> F3B2
```

> **İlk Gün Kuralı (`P-03`) & Paralel Süreklilik (Küresel Faz Kilidi YOK!):** `crates/ink-contracts/` v1, `apple/project.yml` ve birleşik `crates/ink-ffi/` Day-0 itibarıyla `main`'de kilitlenmiştir. **Dev A (`T-001`)** ve **Dev B (`T-024`)** 1. günün 1. dakikasından itibaren birbirini beklemeden `%100` paralel başlar! Dev B (Süleyman) 5 Faz 1 görevini (`T-024`..`T-028`) Dev A'nın Faz 1 görevlerinden önce bitirdiğinde küresel bir faz kilidine takılmaz; bağımlılıkları `Done` olan Faz 2 görevlerine (`T-029`..`T-032`, `T-034`, `T-035`, `T-041`) anında devam eder. Çevrimdışı doğrulama ve kilitsiz sıradaki görev önerisi için `python tools/validate_tasks.py` (`--next A` / `--next B`) kullanılır.
