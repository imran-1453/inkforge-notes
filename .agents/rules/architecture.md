---
description: Always-on architectural guardrails for inkforge-notes (120Hz budget, zero-copy C-ABI, no wgpu/Vello on iPad, <45MB bundle cap, 16KB ELF alignment, strict clean-room).
---

# Mimari Güvenlik Korkulukları (`architecture.md`)

Bu kurallar **her zaman aktiftir** ve hiçbir görevde (`T-001`..`T-043`) ihlal edilemez.

## 1. 120 Hz ProMotion & 240 Hz Sıcak Yol Bütçesi (`< 8.33 ms`)
- **Toplam Kare Bütçesi:** `1 / 120 s = 8.333 ms` (`8,333 µs`). Minimum dağıtım hedefi **iPadOS 17.0** (`CADisplayLink` yedeği), iPadOS 18+ `UIUpdateLink` (`wantsLowLatencyEventDispatch = true`, `wantsImmediatePresentation = true`) ile **1 karelik** cam-gecikmesi korunur.
- **CPU Sıcak Yol SLA:**
  - Dokunma örneği işleme + tessellation: `p50 < 175 µs`, `p99 < 250 µs` (tek örnek `< 60 µs`).
  - Poligon silgi (`i_overlay` + `rstar`): `p99 < 300 µs`.
- **Sıcak Yolda Sıfır Heap Tahsisi:** `ink-math`, `ink-brushes`, `ink-eraser` ve `ink-ffi` sıcak yol fonksiyonları önceden ayrılmış arena tamponları veya doğrudan hedef dilimler (`&mut [InkVertex]`) üzerinde çalışır.
- **Sıcak Yolda `UniFFI` / JSON / Protobuf KESİNLİKLE YASAKTIR:** 240 Hz dokunma, tahmin, silgi ve kement önizleme akışı yalnızca `#[repr(C)]` + ham `extern "C"` C-ABI (`~2–5 ns`) ile çalışır. `UniFFI` yalnızca **soğuk yolda** (dosya açma/kaydetme, klasör listesi, CRDT delta paketleme, ayarlar, FSRS) kullanılır.

## 2. Apple Silicon Unified Memory Sıfır-Kopya Köprüsü
- Swift katmanı başlangıçta **üçlü tamponlu (triple-buffered)** `.storageModeShared` `MTLBuffer` halkası ayırır (`DispatchSemaphore(value: 3)` + command-buffer completion handler ile senkronize edilir).
- Swift, aktif dilimin `buffer.contents()` ham işaretçisini doğrudan Rust `extern "C"` fonksiyonuna geçirir; Rust üçgen/damga verilerini **doğrudan GPU'nun okuyacağı paylaşımlı RAM'e** yazar (`0 memcpy`, `0 ARC`, `0 CoW`).
- Her `extern "C"` sınırı `std::panic::catch_unwind` ile sarılır ve `out_cap` sınırını açıkça doğrular; panik C-ABI sınırını ASLA aşamaz (`[profile.release]` `panic = "unwind"` -> yakalanıp `InkFfiStatus::InternalPanic = -99` döndürülür; ek savunma derinliği olarak sıcak yol crate'lerinde `#![cfg_attr(not(test), deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used))]` zorunludur).

## 3. iPadOS GPU Kuralı: `wgpu` / `Vello` KESİNLİKLE YASAKTIR
- iPadOS ve iOS üzerinde render motoru doğrudan **Swift 6 + Metal 3 (`MTLRenderCommandEncoder`, `CAMetalLayer`, `UIUpdateLink`)** olarak kalır.
- `wgpu`, `Vello` veya çapraz-platform swapchain soyutlamaları iPadOS'ta `+1–2 kare` (`+8.33–16.67 ms`) gecikme ve `+8–15 MB` boyut eklediği için **yasaktır**.
- `crates/ink-sandbox` yalnızca Windows geliştirici laboratuvarı (`egui`/`winit`) içindir; iOS ikilisine bağlanmaz.

## 4. Paket Boyutu (`< 45 MB`) & Sıfır Gömülü ML Ağırlığı
- **Çıkarılmış Uygulama Paketi Tavanı:** `< 45 MB` (Faz 1–3 çekirdek hedefi `< 25 MB`). Tek bir PR paket boyutunu `> 500 KB` büyütüyorsa mimari gerekçe ve çift onay şarttır.
- **0 Bayt Gömülü Nöral Ağırlık:** Ana pakette `.mlmodelc`, `.gguf`, `.onnx` veya gömülü `CPython`/`SymPy` (`44 MiB`) bulunamaz.
  - Şekil tanıma (`DrawnShape`) ve karalama silgisi (`ScribbleToErase`) **`%100` saf geometri** (`< 0.5 ms`) ile yazılır — CoreML donmaları (1.5–8 s) yasaktır.
  - AI, OCR, STT ve Çeviri için öncelik Apple yerel OS çerçevelerindedir (`FoundationModels` [iOS 26+], `PKStrokeRecognizer` [iOS 27+] / `Vision` [iOS 17+], `SpeechAnalyzer`+`SpeechTranscriber` [iOS 26+] / `SFSpeechRecognizer` [iOS 17+], `Translation`) + ince `URLSession` SSE istemcisi (ağır 3. parti LLM SDK'ları yasak; iOS 26+/27+ API'leri daima `#available` + SDK derleme korumasıyla sarılır).
  - Ağır ASR/CAS/font/kapak/çıkartma paketleri yalnızca **On-Demand Resources (ODR) / isteğe bağlı indirme** ile gelir.
- **Prosedürel Şablonlar:** Statik yüzlerce PDF kağıt şablonu gömmek yasaktır; tüm kağıt şablonları `< 20 KB` prosedürel vektör/shader motoruyla üretilir.

## 5. Bellek Zırhı, Ana İş Parçacığı ve Depolama Güvenliği
- **Bitmap Güvenlik Tavanı:** Tekil raster tahsisi `os_proc_available_memory() / 4` ve `16,384 px / 100 MP` sınırını geçemez; PDF sayfalarında `MetalCanvasView` tembel (`lazy`) tahsis edilir ve ekran dışı sayfalar boşaltılır.
- **Ana İş Parçacığı Koruması:** `Watchdog` (`0.4 s` eşik) ve `MainThreadTripwire` 1. fazdan itibaren açıktır. Disk I/O, SQLite, PDF XObject küçültme ve OCR daima arka plan aktör/kuyruklarındadır.
- **iCloud `code 1772` & `UIDocument` Yasağı:** Aktif çalışma belgeleri yerel sandbox'ta atomik `.lnote` + SQLite WAL ile tutulur (`UIDocument`/`NSFilePresenter` kullanılmaz); kişisel iCloud eşitlemesi yalnızca atomik `CKSyncEngine` (`CKRecord` + `CKAsset`) üzerinden yürütülür.

## 6. Gelecek Android & Çapraz-Platform Hazırlığı
- Tüm çekirdek Rust crate'leri (`ink-contracts`, `ink-math`, `ink-brushes`, `ink-eraser`, `ink-doc`, `ink-storage`, `ink-crdt`, `ink-sync`, `ink-study`, `ink-ffi`) sıfır Apple/UIKit bağımlılığıyla derlenir.
- Gelecek Android ARM64 `cdylib` hedefleri için **16 KB (`0x4000`) ELF `PT_LOAD` sayfa hizalaması** (`-C link-arg=-Wl,-z,max-page-size=16384`) `.cargo/config.toml` içinde korunur ve render sınırı `CanvasRenderBackend` soyutlamasına uyar.

## 7. %100 Clean-Room & Gizlilik Hijyeni
- Üçüncü parti uygulamalardan kopya kaynak/ikili kod, tescilli varlık, DRM/lisans atlatma mantığı, karantina/sideload bileşeni veya sabit kodlanmış gizli anahtar/token **KESİNLİKLE YASAKTIR**.
- Tüm kriptografik kasalar gerçek standartlarla (Keychain/Secure Enclave + Argon2id + ChaCha20-Poly1305 AEAD) kurulur; düz metin HTTP (`NSAllowsArbitraryLoads` / `usesCleartextTraffic`) yalnızca yerel kullanıcı onaylı LAN Wi-Fi aktarımıyla sınırlandırılır.

## 8. Freenotes-İlhamlı iPadOS HIG Arayüz ve Kalem Ergonomisi Kuralları
Tüm SwiftUI/UIKit editör, çalışma alanı ve ayar ekranları `docs/specs/09_ui_ux_design_system.md` ile `docs/CONTRACTS.md` Bölüm 8 kurallarına uymak zorundadır:
- **Katı `1:1 pt` Ölçeklendirme & `≥ 44×44pt` Dokunma Hedefi:** Küresel boyut küçültme çarpanı (ör. `0.84×`) veya yazı boyutunda sabit `dp`/`px` kullanımı **yasaktır**. Görsel ikonlar `20–24pt` kalsa bile her etkileşimli düğme, renk noktası ve kalınlık dairesi `.frame(minWidth: 44, minHeight: 44)` / eşdeğer `≥ 44×44pt` dokunma alanına ve Dynamic Type desteğine sahip olmalıdır.
- **Tek Kaynak Semantik Liquid Glass Token'ları:** Çoklu tema kuşağı veya yüzlerce tema özniteliğini kopyalamak **yasaktır**. Nötr yüzeyler, gölgeler ve iPadOS `.ultraThinMaterial` / iOS 26 `glassEffect` materyalleri tek semantik token sisteminden gelir; renkli vurgu temaları yalnızca 4–6 vurgu token'ını geçersiz kılar.
- **Çift Araç Çubuğu (`Floating` / `TopSticky`) & Çoklu Özel Kalem Kutusu:** Araç çubuğu 1 dokunuşla `Floating` (4-kenar snap, `~54pt` balon, opsiyonel 3 kalınlık + 5 renk mini uzantısı) ve `TopSticky` (Sol/Sağ özelleştirilebilir bloklar + inline hızlı kalınlık/renk şeridi) arasında geçiş yapar. Kalem kutusu aynı türden birden fazla bağımsız slot destekler (`maxSlots = 16`, minimum 1 yazı kalemi koruması) ve gövdeler **%100 prosedürel 5 katmanlı vektör `PenBarrelView`** ile çizilir (raster PNG yığını yasak).
- **4 Kanallı Silgi & Yerinde `~300pt` Popover Disiplini:** Silgi kalem kutusunda taşınabilir/kaldırılabilir bir slottur; `Stroke`/`Precision`/`Lasso` modları, `autoDeselectAfterUse`, `eraseHighlighterOnly`, `eraseMaskingTapes`, Pencil Double-Tap/Squeeze, `Hold-to-Erase` ve 0-ms `ScribbleToErase` ile 4 paralel kanalda çalışır. Araç popover'ları (`~300pt`) üstte canlı `BrushPreviewCanvas` taşır ve `Advanced` / `Palettes` görünümlerine modal yığmadan **yerinde (in-place)** geçer.
- **Araç Bazlı İzole Paletler, Ekran Damlalığı & 1-Tık Görünüm/Göz Koruma:** Her araç türü kendi izole renk paletini korur (`ToolPaletteLibrary`) ve tam ekran `PixelEyedropperOverlay` destekler. Editör üst çubuğundaki tek bir **Görünüm & Göz Koruma** popover'ı `System/Light/Dark` + bağımsız OKLab `Smart Dark Paper` + kesintisiz `paperWarmth` (Saf Beyaz ↔ Sıcak Krem) + `exportWithOriginalLightPaper` anahtarını bir arada sunar (çok adımlı ayar kopukluğu yasak).
- **Temiz Adaptif Çalışma Alanı & 5 Kategorili Ayarlar:** Çalışma alanı sabit kart genişliği yerine `LazyVGrid(.adaptive(minimum: 150))` / `UICollectionViewCompositionalLayout` ile Stage Manager ve Split View'a uyum sağlar; Ayarlar ekranı promosyon banner'sız temiz 5 kategorili `NavigationSplitView` + `8–10` yeniden başlatmasız `setAlternateIconName` ikonu sunar.
