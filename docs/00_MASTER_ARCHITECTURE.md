# InkForge Notes — Ana Sistem Mimarisi (`00_MASTER_ARCHITECTURE.md`)

> **Durum:** Onaylı Temiz-Oda (*Clean-Room*) Referans Mimarisi (v1.0)  
> **Hedef Platform:** Minimum **iPadOS 17.0+** (iPadOS 18+ `UIUpdateLink` 1-kare hızlı yol, iPadOS 26+ `FoundationModels`/`SpeechTranscriber`, iPadOS 27+ `PKStrokeRecognizer` aşamalı zenginleştirme; Apple Silicon M1–M4 / A10–A17+) • Android 15–16 Hazır (`16 KB` ELF `PT_LOAD` + `CanvasRenderBackend`)  
> **Geliştirici Ekibi:** **Dev A (İmran / `@imran-1453`)** & **Dev B (Süleyman / `@Suleyman-k`)** — Her ikisi de **Windows PC + AI ajanları (Antigravity, Claude Code veya Codex; model: [`.agents/model-policy.json`](../.agents/model-policy.json))**  
> **Bağlı Sözleşme & Görev Belgeleri:** [`CONTRACTS.md`](./CONTRACTS.md) • [`TASKBOARD.md`](./TASKBOARD.md) • [`09_ui_ux_design_system.md`](./specs/09_ui_ux_design_system.md) • [`AGENTS.md`](../AGENTS.md)

---

## 1. Yönetici Özeti ve Stratejik Sentez

`inkforge-notes`, dijital not alma mühendisliğinde kanıtlanmış iki büyük tasarım felsefesinin en güçlü derslerini birleştiren, ancak bu sistemlerin yıllar içinde biriktirdiği tüm teknik borçları 1. günden sıfırlayan **%100 temiz-oda** bir platformdur:

1. **Yüksek Frekanslı Mürekkep & Belge Zarafeti (iPadOS-First Dersleri):**
   - iPadOS 18+ `UIUpdateLink` (`wantsLowLatencyEventDispatch`, `wantsImmediatePresentation`) ile **1 karelik (`<= 8.33 ms`)** cam-gecikmesi.
   - `120 ms` gerçek kuvvet uzlaştırma tamponu (`estimationUpdateIndex`), 3 kanallı bağımsız filtreleme (konumda sıfır-faz kuadratik `fit ±30 ms` + kuyrukta `OneEuro2D`, kuvvet/hızda simetrik `window ±20 ms`), 4 kaynaklı dinamik genişlik (`|dw/ds| <= 0.3`), çevrimiçi 3B `(x, y, r)` RDP, Centripetal Catmull-Rom (`α = 0.5`), `45°` keskin dönüş şerit bölmesi.
   - Tembel (`lazy`) `MetalCanvasView` tahsisi (`20–45 MB`/sayfa VRAM tasarrufu), çift-doku tek-geçişli Porter-Duff kompozitörü (`texBase + texActiveStroke`), `avail / 4` ve `16,384 px / 100 MP` bitmap zırhı, `Watchdog 0.4 s` ve `MainThreadTripwire`.
   - `minReader` kapılı `.lnote` `packageV2` belge konteyneri, `PdfPagePointer` tekilleştirme, `%100` çevrimdışı JS Office→PDF (`WKWebView` + `UIPrintPageRenderer`), sıfır gömülü ağırlıklı 4 katmanlı AI yönlendirmesi, 15 dakikalık (`900 s`) parçalı ses-vuruş senkronu + WidgetKit Live Activity, Anki `.apkg` & FSRS-5 bilgi kartları.
2. **Sistem Mühendisliği & Çapraz-Platform Disiplini (Android/Native Dersleri):**
   - Sıcak yolda sıfır kopya (`extern "C"` / `@CriticalNative`), `85°/75°` basınç konisi köşe sıçrama koruması, 3 turlu deterministik LCG kurşun kalem saçılımı (`a=3877, c=29573, m=139968`), `adaptiveSimpson` yay-uzunluğu örneklemesi ve 240 Hz sentetik CSV kalibrasyon test paketi.
   - Hassas vektör poligon silgi (saf Rust `i_overlay` Boolean Difference + `rstar` R*-Tree), Masking Tape çalışma fırçası, 0-CPU algısal OKLab/HSV Akıllı Gece Modu, `256 KiB` sabit tamponlu bantlı akışkan JPEG ihracı, Türkçe `1.08f` satır segmenteri, Zstd parça sıkıştırma, BYOC + **WebDAV** bulut özgürlüğü, 4 yönlü bölünmüş ekran + yüzen tarayıcı/video ve 6 aşamalı (ses+metin) Feynman aktif hatırlama modu.
3. **1. Günden Kökten Tasfiye Edilen Teknik Borçlar:**
   - **Paket şişkinliği yok (`562 MB` / `244 MB` -> `< 45 MB`):** 324 statik PDF şablonu yerine `< 20 KB` prosedürel motor; `111 MB` `Assets.car` ve `235 MB` zorunlu font/kapak yerine Apple ODR / on-demand paketler; `19.3 MB` OpenCV yerine `0 MB` `VisionKit`; `44.3 MiB` CPython yerine `< 1–2.5 MB` JS/Rust CAS + on-demand SymPy; `1,560` tiplik LLM SDK yerine `~100` satırlık `URLSession` SSE istemcisi.
   - **Ana iş parçacığı ML donması yok (`1.5–8 s` CoreML -> `< 0.5 ms`):** `DrawnShape` ve `ScribbleToErase` `%100` saf geometridir.
   - **Kırılgan iCloud Drive `code 1772` & `UIDocument` veri kaybı yok:** Yerel çalışma kopyası atomik `.lnote` + SQLite WAL'da yaşar (`UIDocument`/`NSFilePresenter` yasak); iCloud senkronu atomik `CKSyncEngine` (`CKRecord` + `CKAsset`) ile yürür.
   - **İşbirliğinde kapalı Undo/Redo yok:** Rust HLC + OR-Set CRDT + kullanıcı-kapsamlı `ScopedUndoManager` ile canlı işbirliğinde tam yerel Undo/Redo çalışır.

| Temel Gösterge | Referans Sınıf A (562 MB) | Referans Sınıf B (244 MB) | `inkforge-notes` Hedefi |
|---|---|---|---|
| **İlk Kurulum Paket Boyutu** | `562.7 MB` XAPK | `244.6 MB` (`142.4 MiB` IPA) | **`< 45 MB`** (Faz 1 MVP `< 25 MB`) |
| **Cam-Gecikmesi (120 Hz)** | Ön tampon (`~8–14 ms`) | `UIUpdateLink` (`8.33 ms`, 1 kare) | **`<= 8.33 ms`** (1 kare, `~2–5 ns` FFI) |
| **Sıcak Yol CPU (p50 / p99)** | C++ `@CriticalNative` | Swift ARC/CoW (`~215 / 580 µs`) | **Rust NEON (`~175 / < 250 µs`, 0 CoW)** |
| **Vektör Poligon Silgi** | C++ `Clipper2` | C++/ObjC++ 4'lü kütüphane | **Saf Rust `i_overlay` + `rstar` (`< 300 µs`)** |
| **Gömülü ML Ağırlığı** | `105+ MB` `.so`/model | `0 MB` ML + `44.3 MiB` CPython | **`0 MB` ML ağırlığı** (OS + on-demand) |
| **İşbirliği + Undo/Redo** | Yok | Socket.IO (**Undo kapalı**) | **Rust HLC + OR-Set CRDT (Canlı Undo!)** |
| **Windows PC'de Geliştirme** | Android Gradle | `%18` (Swift UIKit/Metal yok) | **`%75–80` Rust + Canlı `ink-sandbox`!** |

---

## 2. Altı Katmanlı Modüler Sistem Mimarisi

`inkforge-notes`, tek yönlü bağımlılık grafiğine sahip **6 katman** üzerinde inşa edilir. Alt katmanlar üst katmanları asla bilmez; her sınır `docs/CONTRACTS.md` içinde tiplenmiştir.

```mermaid
flowchart TB
    subgraph L6["Katman 6 — Sistem Uzantıları & Çalışma Ekosistemi"]
        EXT_QL["ThumbnailExtension.appex (O(1) basenote/thumb.webp)"]
        EXT_LA["LiveActivityExtension.appex (Kayıt + StopRecordingIntent + Pomodoro)"]
        STUDY["ink-study + Study UI (FSRS-5, Anki .apkg, 6-Aşamalı Feynman, Köprüler)"]
    end

    subgraph L5["Katman 5 — İnce SwiftUI / UIKit Uygulama Kabuğu (~%20 Kod)"]
        SHELL["Workspace, 4-Yönlü Split, iPadOS Multi-Window, Yüzen Tarayıcı/Video PiP"]
        PDF_OFF["PDFKit + PdfImageShrinker + %100 Çevrimdışı JS Office→PDF + VisionKit"]
        AI_AUD["Audio (900s Opus/AAC + AGC2) + STT + Hybrid OCR + 4-Katmanlı AI + CAS"]
    end

    subgraph L4["Katman 4 — Apple Silicon Metal 3 Render & 240 Hz Giriş Kabuğu"]
        INPUT["InkTouchView (UIResponder) + UIUpdateLink (1-Kare) + PalmRejection + Pencil Pro"]
        METAL["Metal 3 Renderer (.storageModeShared Triple Ring + Dual-Texture + OKLab + Prosedürel Kağıt)"]
        GUARD["Lazy MetalCanvasView + VectorTemporaryLayer + Watchdog 0.4s + MemoryBudgetGuard"]
    end

    subgraph L3["Katman 3 — Çift Kanallı FFI Sınırı (crates/ink-ffi)"]
        HOT["Sıcak Yol: Ham extern 'C' (~2-5 ns, 0 Kopya, catch_unwind, cbindgen)"]
        COLD["Soğuk Yol: UniFFI (Belge, Undo, Depolama, CRDT, Sync, FSRS)"]
    end

    subgraph L2["Katman 2 — Saf Rust Çekirdek Motorlar (%75-80 Kod • Windows %100 Test)"]
        INK["ink-math (3-Kanal Fit/Window, 120ms Force, 3D RDP, Catmull-Rom/Bézier)"]
        BRUSH["ink-brushes (8+ Fırça, Masking Tape, 0-ms DrawnShape & ScribbleToErase)"]
        ERASE["ink-eraser (i_overlay Poligon Silgi + rstar R*-Tree + Kement)"]
        DOC["ink-doc (.lnote packageV2, Binary Codec, Arena Undo/Redo, Banded Export)"]
        STOR["ink-storage (SQLite WAL/FTS5/R-Tree, LexoRank, Prosedürel Şablon, Argon2id Kasa)"]
        SYNC["ink-crdt + ink-sync (HLC + OR-Set, ScopedUndo, CloudStorageAdapter, LAN HTTP)"]
        SAND["ink-sandbox (Windows egui/winit Canlı Çizim & 240 Hz CSV Replay Lab)"]
    end

    subgraph L1["Katman 1 — Paylaşımlı Sözleşme Çekirdeği (Çift Onay Zorunlu)"]
        CON["crates/ink-contracts (#[repr(C)] Sıcak Yol + Soğuk Yol DTO + Hata Enumları)"]
    end

    L6 --> L5
    L5 --> COLD
    L4 -->|"240 Hz Sıcak Yol"| HOT
    HOT --> INK
    HOT --> BRUSH
    HOT --> ERASE
    COLD --> DOC
    COLD --> STOR
    COLD --> SYNC
    COLD --> STUDY
    SAND --> INK
    SAND --> BRUSH
    SAND --> ERASE
    INK --> CON
    BRUSH --> CON
    ERASE --> CON
    DOC --> CON
    STOR --> CON
    SYNC --> CON
    STUDY --> CON
```

### Katman Sorumluluk Özeti
1. **Katman 1 — `crates/ink-contracts`:** Sıfır bağımlılıklı (yalnızca `serde` + temel tipler) ortak tip çekirdeği. `#[repr(C)]` bellek yerleşimleri derleme ve birim testlerle bayt düzeyinde kilitlenir.
2. **Katman 2 — Saf Rust Çekirdek (`ink-math`, `ink-brushes`, `ink-eraser`, `ink-doc`, `ink-storage`, `ink-crdt`, `ink-sync`, `ink-study`, `ink-sandbox`):** Sıfır Apple/UIKit bağımlılığı. Tüm matematik, geometri, depolama, şifreleme, CRDT ve FSRS mantığı burada yaşar; Windows'ta `cargo test` ile `< 3 s` içinde doğrulanır.
3. **Katman 3 — `crates/ink-ffi`:** İki keskin şeritli köprü:
   - **Sıcak Şerit (`hot_path.rs`):** Yalnızca `extern "C"` + `#[repr(C)]` ham işaretçiler (`cbindgen` ile `ink_core.h` + `module.modulemap`). `UniFFI` kesinlikle yasaktır.
   - **Soğuk Şerit (`cold_path.rs`):** Belge CRUD, undo geçmişi, SQLite arama, CRDT delta paketleme, kasa kilidi ve FSRS için `UniFFI` ergonomisi.
4. **Katman 4 — Apple Silicon Metal 3 & 240 Hz Giriş Kabuğu (`apple/InkForgeApp/{Input,Metal,Canvas}`):** `UIResponder` dokunma yakalama, `UIUpdateLink`, üçlü `.storageModeShared` `MTLBuffer` halkası, MSL shader seti (şerit AA, instanced damga `half4`, çift-doku Porter-Duff, OKLab gece modu, prosedürel kağıt), `Lazy MetalCanvasView` ve bellek zırhı.
5. **Katman 5 — İnce SwiftUI Kabuğu, UI/UX Tasarım Sistemi & Platform Köprüleri (`apple/InkForgeApp/{HUD,Workspace,PDF,OfficeConvert,AudioAI,Study}`):** [`09_ui_ux_design_system.md`](./specs/09_ui_ux_design_system.md) standardına göre çift araç çubuğu (`Floating` [4-kenar snap, `~54pt` balon, opsiyonel inline 3 kalınlık + 5 renk uzantısı] vs. `TopSticky`), çoklu ön-yapılandırılmış `CustomPenCase` + 5 katmanlı prosedürel vektör `PenBarrelView`, 4 kanallı silgi ergonomisi, yerinde gezilen `~300pt` araç popover'ları (`BrushPreviewCanvas`), araç bazlı izole paletler + `PixelEyedropperOverlay`, editör içi 1-tık Görünüm & Göz Koruma popover'ı, `PDFKit` + `PdfImageShrinker`, çevrimdışı JS Office→PDF, `VisionKit`, `FoundationModels` + ince SSE, `Speech` STT, `AVAudioEngine` 900 s ses kaydı, `CKSyncEngine` + BYOC ağ taşıyıcıları, 4 yönlü bölünmüş ekran & iPadOS Multi-Window.
6. **Katman 6 — Sistem Uzantıları (`apple/Extensions/`):** `ThumbnailExtension.appex` (`O(1)` küçük resim) ve `LiveActivityExtension.appex` (Dynamic Island + Kilit Ekranı kayıt/Pomodoro).

---

## 3. Apple Silicon Unified Memory Sıfır-Kopya Mimarisi (240 Hz Sıcak Yol)

Apple Silicon çiplerinde (M1–M4 ve A-serisi) CPU ve GPU **aynı fiziksel RAM havuzunu** paylaşır. `inkforge-notes` bu donanım özelliğini **0 bayt kopya** ve **`~2–5 ns` FFI bedeliyle** değerlendirir:

```mermaid
sequenceDiagram
    participant PEN as "Apple Pencil (240 Hz)"
    participant VIEW as "InkTouchView (Swift UIResponder)"
    participant LINK as "UIUpdateLink (120 Hz, 1-Kare)"
    participant RUST as "Rust ink-ffi (extern 'C', ~3 ns)"
    participant RAM as "Triple MTLBuffer (.storageModeShared)"
    participant GPU as "Metal 3 GPU -> CAMetalLayer"

    PEN->>VIEW: "touchesMoved + coalescedTouches (2-4 örnek) + predictedTouches"
    VIEW->>RUST: "ink_push_samples(eng, ptr, len) [~3 ns, 0 heap]"
    Note over PEN,RUST: "15-87 ms sonra touchesEstimatedPropertiesUpdated gelirse:"
    PEN-->>VIEW: "estimationUpdateIndex + gerçek force"
    VIEW-->>RUST: "ink_update_force(eng, est_idx, real_force)"
    LINK->>VIEW: "VSync Düşük Gecikme Callback (<= 8.33 ms bütçe)"
    VIEW->>RAM: "frameSemaphore.wait() -> Aktif Dilim (N % 3)"
    VIEW->>RUST: "ink_tessellate_into(eng, vbuf.contents(), cap) -> packed (offset|count)"
    RUST->>RAM: "NEON SIMD doğrudan Unified RAM'e InkVertex / StampInstance yazar (0 memcpy!)"
    VIEW->>GPU: "setVertexBuffer(vbuf) + drawPrimitives (Dual-Texture + OKLab)"
    GPU-->>VIEW: "CommandBuffer Completed -> frameSemaphore.signal()"
    GPU-->>PEN: "1 Karede Foton Teslimi (~8.33 ms)"
```

### Neden Bu Tasarım Saf Swift'i Bile Kararlılıkta Geçer?
1. **Sıfır ARC / CoW Sıçraması:** Swift `Array` kopyala-yaz (CoW) veya atomik retain/release fırtınaları sıcak yolda yoktur (`p99 < 250 µs` vs Saf Swift `~580 µs`).
2. **LLVM `noalias` + ARM64 NEON SIMD:** Rust `&mut [InkVertex]` dilimi LLVM'e mutlak örtüşmeme garantisi vererek 128-bit NEON otomatik vektörleştirmesi açar.
3. **Mutlak FFI Güvenliği:** Her `extern "C"` fonksiyon `std::panic::catch_unwind` ile sarılıdır; `null` veya yetersiz `out_cap` durumlarında tanımsız davranış yerine deterministik `InkFfiStatus` hata kodu döner.
4. **İki Ölümcül Tuzaktan Kaçınma:**
   - Sıcak yolda `UniFFI` / JSON kullanılmaz (`+50–300 µs` ve yoğun silgide kare düşüşü önlenir).
   - iPad'de `wgpu` / `Vello` kullanılmaz (`+1–2 kare` swapchain gecikmesi ve `+10–15 MB` boyut önlenir).

---

## 4. Çift Windows PC → Gerçek iPad Geliştirme & Derleme Stratejisi

Her iki geliştirici (**İmran / `@imran-1453`** ve **Süleyman / `@Suleyman-k`**) Windows PC kullanmaktadır. Apple'ın teknik gereksinimi gereği `UIKit`, `Metal`, `PDFKit` ve `Xcode` yalnızca macOS üzerinde derlenir. Bu kısıt, mimariyi zayıflatmak yerine **modüler ayrımı zorunlu kılarak avantaja dönüştürülür**:

```mermaid
flowchart LR
    subgraph WIN["2× Windows PC (%75-80 Günlük Geliştirme)"]
        A["Dev A: İmran (Windows + /swarm)\nink-math, ink-brushes, ink-eraser, ink-ffi, ink-sandbox"]
        B["Dev B: Süleyman (Windows + /swarm)\nink-doc, ink-storage, ink-crdt, ink-sync, ink-study"]
        LAB["cargo run -p ink-sandbox\n1.5 sn'de Windows Canlı Tuval & 240 Hz CSV Replay"]
        A --> LAB
    end

    subgraph GH["GitHub Private Monorepo + CI"]
        RCI["rust-ci.yml (windows + ubuntu)\nfmt + clippy -D warnings + cargo test"]
        MCI["ios-xcframework.yml (macos-15)\naarch64-apple-ios(+sim) + cbindgen -> InkCore.xcframework"]
    end

    subgraph MAC["macOS Test & Canlı Profilleme (Aşamalı Bütçe)"]
        S1["Aşama 1 (Hafta 1-6): GitHub macos-15 CI + TestFlight\n+ İhtiyaçta 1-Günlük Scaleway Mac mini M2 (~€4/gün)"]
        S2["Aşama 2 (Ay 3+): Ortak 2. El Mac mini M1/M2 (16 GB)\nTailscale + RustDesk + USB iPad Metal System Trace"]
    end

    subgraph IPAD["Gerçek iPad Pro (ProMotion 120 Hz + Pencil Pro 240 Hz)"]
        TEST["TestFlight / USB Canlı Doğrulama\n240 fps Ağır Çekim + RenderCensus + MemoryCensus"]
    end

    A --> RCI
    B --> RCI
    RCI --> MCI
    MCI --> S1
    MCI --> S2
    S1 --> TEST
    S2 --> TEST
```

- **Windows Süper Gücü (`crates/ink-sandbox`):** Dev A, `egui`/`winit` tabanlı `ink-sandbox` penceresinde fare veya grafik tabletle kalem fiziğini, `45°` şerit bölmeyi, `i_overlay` poligon silgiyi ve 240 Hz sentetik CSV kayıtlarını **Mac'e dokunmadan 1.5 saniyede görsel olarak** test eder.
- **Sıfır-Çakışmalı Paralellik:** Dev B, Dev A'yı beklemeden `crates/ink-contracts` tipleri üzerinde `.lnote` depolama, Arena Undo/Redo, SQLite FTS5, HLC/OR-Set CRDT ve FSRS/Anki motorlarını kendi Windows PC'sinde `%100` geliştirip `proptest` ile kanıtlar.

---

## 5. Depolama, Senkronizasyon, PDF/Office ve Zekâ Mimarisi Özeti

1. **`.lnote` `packageV2` Konteyneri (`T-024`..`T-028`):**
   - `manifest.lnm` (`formatVersion`, `minReader` ileri uyumluluk kapısı), `basenote.json` (`strokeCountBeforeSaving` bütünlük doğrulaması), `pages/<ulid>.lpage`, içerik-adresli Zstd `chunks/<sha256>.zst`, tekilleştirilmiş `pdfs/<sha256>.pdf` (`PdfPagePointer`), `thumb.webp` (`O(1)` QuickLook).
   - Kompakt binary stroke codec: Vektör kalemlerde önceden hesaplanmış `width` saklanıp `force`/`altitude`/`azimuth`/`roll` atlanarak **`%40–50`** depolama tasarrufu.
   - Merkezi `meta.sqlite` (SQLite WAL + FTS5 `unicode61 remove_diacritics 2` + R-Tree + LexoRank `order_key`).
   - Gerçek kriptografik kasa: Keychain / Secure Enclave + Argon2id + parça bazlı ChaCha20-Poly1305 AEAD.
2. **PDF, %100 Çevrimdışı Office & OOM-Korumalı Dışa Aktarım (`T-029`..`T-032`):**
   - `PDFKit` + `PdfImageShrinker` (dev `> 24 MP` / `/JPXDecode` XObject'leri `avail / 4` zırhı altında küçültme) + gelecek Android `PDFium` için ortak `PdfEngineAdapter` arayüzü.
   - **%100 Çevrimdışı Office→PDF:** Gömülü `~2 MB` JS paketi + sıfır-ağ CSP (`default-src 'none'`) + `WKURLSchemeHandler` ham `ArrayBuffer` (sıfır Base64 bellek şişmesi!) → `UIPrintPageRenderer` çok sayfalı PDF.
   - **Bantlı Akışkan Export (`256 KiB` sabit tampon):** 10 metrelik sonsuz tuvalde bile OOM olmadan satır-şerit JPEG/PNG ihracı + vektör PDF + OpenXML `.pptx`.
3. **CRDT İşbirliği & Çoklu Bulut (`T-033`..`T-036`):**
   - Rust HLC (`wall_ms`, `logical`, `replica_id`) + `OR-Set` CRDT + kullanıcı-kapsamlı `ScopedUndoManager`.
   - Tek `CloudStorageAdapter` protokolü (`head`, `get_chunk`, `put_chunk_if_absent`, `put_manifest_if_match`) üzerinde **`CKSyncEngine` (CloudKit)** + **WebDAV / Nextcloud** + Google Drive + OneDrive + S3/MinIO (`> %90` bant genişliği tasarrufu).
   - İki kanallı canlı işbirliği (`0x01` geçici 30 Hz önizleme/lazer, `0x02` kalıcı CRDT delta) + isteğe bağlı Audio-Only LiveKit sesli odalar + `60 KB` yerel LAN Wi-Fi HTTP tarayıcı aktarımı.
4. **Ses, OCR, 0-Ağırlıklı AI, CAS & Çalışma Ekosistemi (`T-037`..`T-042`):**
   - 15 dakikalık (`900 s`) parçalı Opus/AAC kayıt + monotonik `timeOffset` vuruş senkronu + WebRTC AGC2 + WidgetKit Live Activity (`StopRecordingIntent(openAppWhenRun=false)`).
   - Sıfır-ağırlıklı hibrit OCR (`PKStrokeRecognizer` / `Vision` + saf Rust Türkçe `1.08f` satır segmenteri) → arka plan `ocrDirty` FTS5 indeksleme (`< 5 ms` soğuk arama).
   - 4 katmanlı AI (`FoundationModels` + BYOK/Cloud ince SSE + `AI Pen` kement + `Translation`/`ImagePlayground`) + canlı KaTeX/LaTeX.
   - Hafif çevrimdışı MathLive/KaTeX + Rust CAS (`< 2.5 MB`) + isteğe bağlı on-demand tam SymPy/WASM (`CalculationTimeout` korumalı).
   - FSRS-5 bilgi kartları + çift yönlü Anki `.apkg` + 6 aşamalı (ses+metin) Feynman aktif hatırlama + Pomodoro + belgeler arası bölge köprüleri.
5. **Freenotes-İlhamlı iPadOS HIG UI/UX & Kalem Ergonomisi Katmanı ([`09_ui_ux_design_system.md`](./specs/09_ui_ux_design_system.md)):**
   - **Çift Araç Çubuğu & Çoklu Özel Kalem Kutusu:** 1 dokunuşla `Floating` (4-kenar kenetlenme, `~54pt` balon, opsiyonel inline mini hızlı şerit) ↔ `TopSticky` (Sol/Sağ bloklar + inline hızlı kalınlık/renk) geçişi; aynı türden birden fazla bağımsız slot (`maxSlots = 16`, minimum 1 kalem koruması), 5 katmanlı prosedürel vektör `PenBarrelView` ve Apple Pencil Pro Squeeze `ArcMenu` / `Barrel Roll` / `Hover`.
   - **4 Kanallı Silgi, Yerinde `~300pt` Popover'lar & İzole Paletler:** Taşınabilir silgi slotu + `autoDeselectAfterUse` + `eraseHighlighterOnly` + `eraseMaskingTapes`, Pencil Double-Tap/Squeeze, `Hold-to-Erase` ve 0-ms `ScribbleToErase`; canlı `BrushPreviewCanvas` + yerinde `Advanced`/`Palettes` geçişleri; araç bazlı izole renk paletleri + tam ekran `PixelEyedropperOverlay`; Kement için Apple-native 5-Birincil + `•••` bağlamsal şerit.
   - **Adaptif Çalışma Alanı, 1-Tık Göz Koruma & Liquid Glass Token'ları:** Stage Manager uyumlu `LazyVGrid(.adaptive(minimum: 150))`, 50/50 bölünmüş not oluşturma, çift-CTA şablon değiştirici (`Sadece Bu Sayfa` / `Tüm Sayfalar`), tek tık birleşik Görünüm & Göz Koruma (`System/Light/Dark` + bağımsız OKLab `Smart Dark Paper` + sürekli `paperWarmth` kaydırıcısı), temiz 5 kategorili `NavigationSplitView` Ayarlar + `8–10` yeniden başlatmasız alternatif ikon; katı `1:1 pt` ölçeklendirme, `≥ 44×44pt` dokunma hedefleri ve tek kaynak semantik Liquid Glass token'ları (`CONTRACTS.md` Bölüm 8).

---

## 6. Zorunlu CI Kalite Kapıları (Automated Architecture Guardrails)

1. **Rust Doğruluk & Sıcak Yol Kapısı (`rust-ci.yml`):** `ubuntu-latest` + `windows-latest` üzerinde `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` ve `cargo test --release -p ink-ffi` (sıfır uyarı, `#[repr(C)]` derleme-zamanı kilitleri, release `catch_unwind` panik bariyeri).
2. **Apple Cross-Compile, UniFFI & XcodeGen Kapısı (`ios-xcframework.yml`):** `macos-15` üzerinde `aarch64-apple-ios` + `aarch64-apple-ios-sim` release statik derleme (`opt-level = "s"`, `lto = "fat"`, `panic = "unwind"`, `strip = true`, evrensel `aarch64` ISA), `cbindgen` + `uniffi-bindgen` bağlamaları, `InkCore.xcframework` paketleme ve `xcodegen` + `xcodebuild` iPadOS Simulator derlemesi.
3. **Paket Boyutu Tavanı (`size-gate`):** Çıkarılmış iPadOS `.app` paketi **`< 45 MB`** (Faz 1 MVP **`< 25 MB`**); `.swiftmodule` / test artefaktı / `.mlmodelc` sızıntısı = kırmızı CI.
4. **Performans & Bellek Regresyon Kapısı:** `criterion` sıcak yol eşikleri (`< 60 µs/sample`, `p99 < 250 µs`), `i_overlay` fuzz `proptest` (`0` panik) ve `SIMULATED_AVAILABLE_MEMORY_MB` OOM güvenlik testleri.
5. **16 KB Android Hazırlık Kapısı:** `.cargo/config.toml` içindeki `max-page-size=16384` ayarı ve `crates/*` sıfır-Apple bağımlılık izolasyonu her PR'da korunur.
6. **Temiz-Oda & Gizli Anahtar Taraması:** API anahtarı, sertifika, DRM atlatma veya üçüncü parti kopya tespiti anında merge engeller.

---

## 7. 3-Fazlı Mühendislik Yol Haritası (`Faz 1 MVP` / `Faz 2 Pro v1.0` / `Faz 3 Ekosistem v2.0`)

Tüm **43 görev (`T-001`..`T-043`)**, paket boyutu tavanı ve UI/UX yüzeyleri 3 kademeli teslimat fazına ayrılmıştır (**`24 + 12 + 7 = 43`**):

| Faz | Zaman & Paket Tavanı | Görev Sayısı | Dev A (İmran) | Dev B (Süleyman) | Çıkış Kapısı (Exit Gate) |
|---|---|---:|---|---|---|
| **Faz 1: Çekirdek MVP** | Hf 1–8 · **`< 25 MB`** | **`24`** (`19` / `5`) | `T-001`..`T-007`, `T-009`..`T-015`, `T-017`..`T-020`, ortak `T-043` | `T-024`..`T-028` | Uygulamada not oluştur, çiz, kapat, yeniden aç (`T-043`), gerçek iPad `<= 8.33 ms` 1-kare çizim, `ink-math` `< 60 µs/sample`, `i_overlay` silgi, Windows `ink-sandbox`, `.lnote`/Undo/SQLite/FTS5/Kasa, `< 25 MB` paket |
| **Faz 2: Pro Tablet v1.0** | Hf 9–18 · **`< 45 MB`** | **`12`** (`4` / `8`) | `T-016`, `T-021`, `T-022`, `T-023` | `T-029`..`T-032`, `T-034`, `T-035`, `T-039`, `T-041` | OKLab Gece Modu, Katmanlar, 4-Yönlü Split/Multi-Window/PiP, PDF + %100 çevrimdışı Office→PDF + `256 KiB` Export, `CKSyncEngine`/WebDAV delta sync, TR `1.08f` OCR/FTS5, CAS, `< 45 MB` TestFlight RC |
| **Faz 3: Ekosistem v2.0** *(AI, Ses, Çalışma & CRDT)* | Hf 19–30 · **On-Demand** | **`7`** (`1` / `6`) | `T-008` | `T-033`, `T-036`, `T-037`, `T-038`, `T-040`, `T-042` | Maskeleme Bandı çalışma modu, Rust HLC+OR-Set CRDT (canlı işbirliği + Undo), 900 s ses/Live Activity, cihaz içi STT, 4-katmanlı `AI Pen`/RAG, 6-aşamalı Feynman & FSRS-5/Anki `.apkg` |

> **Faz 2 Senkronizasyon Ayrıştırması:** `T-034` (`CKSyncEngine` + WebDAV içerik-adresli delta sync) Faz 3 CRDT motorunu (`T-033`) beklemez (`Bağımlılık: T-024, T-027`). Faz 2'de içerik-adresli delta sync + temiz Çakışma Kartı (`T-035`) çalışır; Faz 3'te `T-033` geldiğinde otomatik CRDT birleştirme devreye girer.

### Fazlara Göre UI/UX Dağılımı ([`09_ui_ux_design_system.md`](./specs/09_ui_ux_design_system.md))

| Faz | Teslim Edilen UI/UX Bileşenleri & Bağlı Görevler |
|---|---|
| **Faz 1 — Çekirdek MVP Arayüzü** | • **`T-019`:** `InkTouchView` + `UIUpdateLink` 1-kare düşük gecikme hattı<br>• **`T-020`:** Çift `Floating`/`TopSticky` araç çubuğu, Çoklu Kalem Kutusu `CustomPenCase` + 5-katmanlı vektör `PenBarrelView`, 4-kanallı Silgi, 10 yerinde `~300pt` araç popover'ı + canlı `BrushPreviewCanvas`, araca izole Renk Paleti + `PixelEyedropperOverlay`, Apple Pencil Pro Squeeze `ArcMenu` + Barrel Roll<br>• **`T-027`:** Akışkan Çalışma Alanı (`Workspace Home`), `UiPreferencesApi`, 5-kategorili `NavigationSplitView` Ayarlar, 8–10 yeniden başlatmasız uygulama ikonu<br>• **`T-028`:** 50/50 canlı önizlemeli Not Oluşturma diyaloğu + Çift-CTA (`Sadece Bu Sayfa` / `Tüm Sayfalar`) şablon değiştirici + `< 20 KB` prosedürel kağıtlar |
| **Faz 2 — Pro Tablet v1.0 Arayüzü** | • **`T-016`:** 0-CPU OKLab Akıllı Gece Modu shader'ı<br>• **`T-021`:** Okuma/Odak Modu (`Exit Reading Mode`), Tek-Tık Birleşik Görünüm & Göz Koruma Popover'ı, Sonsuz Tuval `Sketch Locator`, Zoom Kilidi<br>• **`T-022`:** Çoklu Katman Kompozitörü & Katman Yönetim Paneli<br>• **`T-023`:** Çoklu Belge Sekme Şeridi, 4-Yönlü Split-Screen (`Reading in Duplicate`), 4-Sekmeli Kenar Çubuğu, Kenara Yaslanan Video PiP + Kare Yakala & Yüzen Tarayıcı, Apple-native `5+•••` Kement Aksiyon Çubuğu |
| **Faz 3 — Ekosistem v2.0 Arayüzü** | • **`T-008`:** Maskeleme Bandı (`All Hidden / All Display`) çalışma modu<br>• **`T-037`:** Yüzen Ses Kapsülü + `SegmentedSeekBar` + WidgetKit Live Activity<br>• **`T-040`:** `AI Pen` / El Yazısı Güzelleştirme Popover'ı & RAG paneli<br>• **`T-042`:** Yüzen Pomodoro Zamanlayıcı hapı, 6-aşamalı Feynman & FSRS-5/Anki çalışma arayüzü |
