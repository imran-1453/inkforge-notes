# InkForge Notes — Dev A (İmran) Playbook'u

İmran'ın (`@imran-1453`) kopyala-yapıştır promptları: `T-001`–`T-023` ve ortak `T-043`. Süleyman'ın görevleri: [`DEV_B_SULEYMAN_PLAYBOOK.md`](./DEV_B_SULEYMAN_PLAYBOOK.md).

Her görevde aynı olan kurallar (ajan sırası, modeller, testler, Git, PR, devir dosyası) promptlarda tekrarlanmaz; tek yerleri [`AGENTS.md`](../../AGENTS.md) ve [`swarm-task-execution`](../../.agents/skills/swarm-task-execution/SKILL.md) dosyasıdır.

## Hangi AI ile Çalıştıracağım?

Oturumu güçlü (`deep`) modelle aç; basit işler otomatik olarak `daily` modele verilir.

| Araç | Oturumu aç | Promptu yapıştırırken |
|---|---|---|
| **Antigravity (Gemini)** | Model: `gemini-4-neon-high` | Değişiklik yok |
| **Claude Code** | `claude --model claude-opus-5-6 --effort high` | Değişiklik yok |
| **Codex (GPT)** | `codex -m gpt-6.3-astra -c model_reasoning_effort=high` | Baştaki `/swarm` yerine `$swarm-task-execution` yaz |

Model tablosu: [`.agents/model-policy.json`](../../.agents/model-policy.json). Aynı görevi aynı anda iki araca verme; ikisi de aynı dosyaları değiştirir.

## Günlük Başlangıç

```text
/swarm Günlük başlangıç senkronizasyonu (Dev A — İmran): `.agents/skills/swarm-handoff-sync/SKILL.md` Bölüm B'yi uygula. Süleyman'ın (`@Suleyman-k`) açık PR'ı varsa `pr-reviewer` ile incele, incelemeyi GitHub'a yaz ve kararı bana bırak; onayım olmadan merge etme. Sonra `python tools/validate_tasks.py --next A` ile sıradaki görevi bul (açık PR'daki görevleri `--exclude T-XXX,...` ile çıkar). `WAIT` dönerse neyi beklediğimizi söyle; görev önerirse bu playbook'taki promptuyla başlat.
```

## Sıra

1. **Faz 1 (MVP):** `T-015` → `T-017` → `T-019` → **`T-043`** → `T-020`; `T-018`, `T-017`'den sonra herhangi bir anda yapılabilir.
2. **Faz 2 (Pro v1.0):** `T-016` → `T-021` → `T-022` → `T-023`.

`T-043` bitince uygulama ilk kez baştan sona kullanılabilir: not oluştur, çiz, kapat, yeniden aç. Ondan sonraki her özellik çalışan uygulamanın içinde denenir.

---

## Açık Görevler

### `T-015` — Metal 3 Shader Paketi (`apple/InkForgeApp/Metal/Shaders.metal`) [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-014` `main` dalına merge edilmiş olmalı.

```text
/swarm Dev A (İmran) — `T-015`: Metal 3 Shader Paketi (`apple/InkForgeApp/Metal/Shaders.metal`)
Önce `.agents/skills/swarm-task-execution/SKILL.md` dosyasını oku ve uygula; ortak kurallar oradadır.
Dal: `feat/imran-T015-metal3-shaders`
Oku (yalnızca `T-015` ile ilgili bölümler): `docs/specs/03_rust_c_abi_and_metal3_renderer.md`; `docs/CONTRACTS.md` içinde `InkVertex`, `InkRibbonVertex`, `StampInstance`.
İş bölümü:
1. `metal-shaders-msl`: Yalnızca `apple/InkForgeApp/Metal/ShaderTypes.h` ve `apple/InkForgeApp/Metal/Shaders.metal` dosyalarını yaz. 4 çekirdek shader boru hattını uygula: (1) `fwidth` analitik anti-aliased değişken genişlikli vektör şerit shader'ı, (2) donanım-instanced (`[[instance_id]]`) `half4` FP16 damga/nokta-sprite shader'ı (fragment UV döndürme), (3) çift-dokulu tek-geçişli Porter-Duff birleştirici (`texBase` + `texActiveStroke`, `is_null_texture` hızlı yolu ile 0 alfa yığılması), (4) geçici tahmin kuyruğu (predicted tail) & lazer izi shader'ı.
2. `metal-pipeline-cache`: Yalnızca `apple/InkForgeApp/Metal/PipelineLibrary.swift` dosyasını yaz. `MTLFunctionConstantValues` uzmanlaştırması, `MTLRenderPipelineState` önbelleği ve `ShaderTypes.h` buffer indeks eşleşmesini kur.
Denetimde özellikle bak: `ShaderTypes.h` ile sözleşme arasında bayt uyumu (`InkVertex` 56 B, `InkRibbonVertex` 24 B, `StampInstance` 32 B), `is_null_texture` koruması, uyarısız MSL derlemesi.
Ekranda dene: Uygulama ekranı henüz yok. Bir test dört shader'ı doku üzerine çizer ve resmi `XCTAttachment` olarak ekler: şerit kenarı pürüzsüz mü, yarı saydam vuruş kendi üstünde koyulaşmıyor mu, damga dönüyor mu? Bağlantı: `BAĞLANMADI`, `T-017`.
Devir notuna yaz: 4 shader hattının özeti, `T-016` ve `T-017` için hazır olan parçalar.
```

### `T-017` — Tembel `MetalCanvasView`, Çift Katmanlı Karo & `VectorTemporaryLayer` [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-015` `main` dalına merge edilmiş olmalı *(Faz 1 MVP doğrudan `T-015` üzerinde başlar; Faz 2 `T-016` OKLab Gece Modu & Prosedürel Kağıt shader'ı `T-017` Z-yığınına sonradan takılır)*.

```text
/swarm Dev A (İmran) — `T-017`: Tembel `MetalCanvasView`, Çift Katmanlı Karo & `VectorTemporaryLayer`
Önce `.agents/skills/swarm-task-execution/SKILL.md` dosyasını oku ve uygula; ortak kurallar oradadır.
Dal: `feat/imran-T017-lazy-metal-canvas`
Oku (yalnızca `T-017` ile ilgili bölümler): `docs/specs/03_rust_c_abi_and_metal3_renderer.md`.
İş bölümü:
1. `lazy-metal-canvas`: Yalnızca `apple/InkForgeApp/Canvas/LazyMetalCanvasView.swift` ve `apple/InkForgeApp/Canvas/PageCanvasView.swift` dosyalarını yaz. Metal dokularını YALNIZCA aktif/dokulu mürekkebi olan görünür sayfalarda ayır; ekran dışına çıkan sayfaları tahliye ederek sayfa başına 20–45 MB VRAM kurtar; sayfa Z-yığınını (`PDF + Paper + Tiled + LazyMetal + Temp + Live`) koordine et.
2. `tiled-vector-bridge`: Yalnızca `apple/InkForgeApp/Canvas/ZeroFadeTiledLayer.swift` ve `apple/InkForgeApp/Canvas/VectorTemporaryLayer.swift` dosyalarını yaz. Ayrı opak vs. fosforlu karo katmanları (`fadeDuration = 0.0 s`) ve zoom/pan sırasında beyaz parlamayı yok eden `VectorTemporaryLayer` (`16.384 px` / `100 MP` sert güvenlik tavanı) uygula.
3. `snapshot-target`: Yalnızca `apple/InkForgeApp/Canvas/SnapshotTarget.swift` dosyasını yaz. Süleyman'ın `T-032` bantlı JPEG/PNG ve PDF export modülü için ekran-dışı yüksek çözünürlüklü Metal/CG şerit okuma hedefini uygula.
Denetimde özellikle bak: VRAM boşaltma yaşam döngüsü, `16.384 px / 100 MP` tavanı, ana iş parçacığı güvenliği.
Ekranda dene: Test, birkaç hazır vuruşlu sayfayı simülatörde açar ve resmini ekler: çizgiler doğru yerde mi, yakınlaştırırken beyaz parlama var mı? Bağlantı: `BAĞLANMADI`, `T-043`.
Devir notuna yaz: `SnapshotTarget` tam imzası ve Süleyman'ın `T-032` bantlı dışa aktarımı için çağrı örneği.
```

### `T-018` — Deterministik Bellek Zırhı, `Watchdog 0.4s`, `MainThreadTripwire` & Android GLES3 Paritesi [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-017` `main` dalına merge edilmiş olmalı.

```text
/swarm Dev A (İmran) — `T-018`: Deterministik Bellek Zırhı, `Watchdog 0.4s`, `MainThreadTripwire` & Android GLES3 Paritesi
Önce `.agents/skills/swarm-task-execution/SKILL.md` dosyasını oku ve uygula; ortak kurallar oradadır.
Dal: `feat/imran-T018-memory-watchdog`
Oku (yalnızca `T-018` ile ilgili bölümler): `docs/specs/03_rust_c_abi_and_metal3_renderer.md`.
İş bölümü:
1. `memory-budget-armor`: Yalnızca `apple/InkForgeApp/Metal/MemoryBudgetGuard.swift` dosyasını yaz (`com.apple.developer.kernel.increased-memory-limit` Day-0 `apple/InkForgeApp/InkForgeApp.entitlements` içinde zaten tanımlıdır!). `os_proc_available_memory() / 4` dinamik bitmap tavanı, 3 kademeli tahliye ve `MemoryBudgetProvider` protokolünü uygula.
2. `watchdog-tripwire-hud`: Yalnızca `apple/InkForgeApp/Metal/{MainThreadWatchdog.swift, MainThreadTripwire.swift, TelemetryHUD.swift}` dosyalarını yaz. `0.4 s` ana-thread donma dedektörü + MetricKit toplayıcı, `#if DEBUG` off-main `CALayer`/`UIView` yakalayıcı ve `RenderCensus`/`MemoryCensus` canlı telemetri HUD'unu uygula.
3. `render-backend-parity` (ÖN-KOŞUL İZOLE `contract/T018-render-backend` PR'ı!): `CanvasRenderBackend` parite trait'i `crates/ink-contracts/` altında olduğu için önce ayrı, küçük `contract/T018-render-backend` dalında (`@Suleyman-k` + `@imran-1453` çift onayıyla!) `crates/ink-contracts/src/render_backend.rs` eklenir; bu `feat/imran-T018-memory-watchdog` dalında yalnızca `apple/InkForgeApp/Metal/` içindeki Metal 3 uyarlaması yapılır.
Denetimde özellikle bak: Bellek boşaltma eşikleri ve tanılama araçlarının yalnızca `#if DEBUG` altında çalışması.
Ekranda dene: `T-043` bittiyse uygulamada `TelemetryHUD`'u aç ve yapay `0.4 s` donmanın yakalandığını gör; bitmediyse testte göster ve `BAĞLANMADI`, `T-043` yaz.
Devir notuna yaz: `MemoryBudgetProvider` çağrı örneği (Süleyman'ın `T-029` `PdfImageShrinker` ve `T-032` dışa aktarımı için) ve `render_backend.rs` çift onay durumu.
```

### `T-019` — Doğrudan `UIResponder` `InkTouchView` & iOS 18+ `UIUpdateLink` 1-Kare Düşük Gecikme Hattı [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-014` ve `T-017` `main` dalına merge edilmiş olmalı.

```text
/swarm Dev A (İmran) — `T-019`: Doğrudan `UIResponder` `InkTouchView` & iOS 18+ `UIUpdateLink` 1-Kare Düşük Gecikme Hattı
Önce `.agents/skills/swarm-task-execution/SKILL.md` dosyasını oku ve uygula; ortak kurallar oradadır.
Dal: `feat/imran-T019-ink-touch-updatelink`
Oku (yalnızca `T-019` ile ilgili bölümler): `docs/specs/04_ipad_touch_ui_and_multiwindow.md`; `docs/CONTRACTS.md` içinde `RawTouchSample`, `EraserPreferences`, `AUTO_DESELECT_HINT` (bit 12); `docs/specs/09_ui_ux_design_system.md` silgi bölümü.
İş bölümü:
1. `touch-responder-packer`: Yalnızca `apple/InkForgeApp/Input/InkTouchView.swift` ve `apple/InkForgeApp/Input/TouchSamplePacker.swift` dosyalarını yaz (`CADisableMinimumFrameDurationOnPhone = true` Day-0 `apple/InkForgeApp/Info.plist` içinde zaten tanımlıdır!). `UIGestureRecognizer` gecikmesini tamamen atlayan doğrudan `UIResponder` yakalayıcı, 240 Hz `coalescedTouches` toplu `RawTouchSample` (48 B) yığın FFI aktarımı, yalnızca geçici katmana çizilip ASLA belgeye kaydedilmeyen `predictedTouches`, `touchesEstimatedPropertiesUpdated` (`estimationUpdateIndex`) → Rust `update_force()`, **yüzer araç çubuğu / `CustomPenCase` / açık popup dokunma izolasyonu** (HUD temasları tuvale sızmaz) ve **`EraserPreferences` uzun-basma / basınçlı geçici silgi + `AUTO_DESELECT_HINT` tek-vuruş sonrası otomatik kaleme dönüş kancasını** uygula.
2. `frame-driver-telemetry`: Yalnızca `apple/InkForgeApp/Input/LowLatencyFrameDriver.swift` ve `apple/InkForgeApp/Input/LatencyTelemetryTracker.swift` dosyalarını yaz. `if #available(iOS 18.0, *)` ile `UIUpdateLink` (`wantsLowLatencyEventDispatch = true`, `wantsImmediatePresentation = true`, `CAFrameRateRange(80..120)`), iPadOS 17 için `CADisplayLink` geriye dönük yedeği ve sample-to-glass p50/p90/p99/`lateFrames` telemetrisini uygula.
Denetimde özellikle bak: `predictedTouches` hiçbir zaman kaydedilmez, 48 B `RawTouchSample` paketleme, HUD dokunma izolasyonu, geçici silgi ve `AUTO_DESELECT_HINT` dönüşü, iOS 17/18 yolları, `<= 8.33 ms` kare bütçesi.
Ekranda dene: Bu görev çizim girdisini yazar; uygulama ekranını `T-043` açar. Test, `InkTouchView`'a sentetik kalem dokunuşu gönderir ve çizilen sayfanın resmini ekler. Bağlantı: `BAĞLANMADI`, `T-043`. Gerçek gecikme ölçümü `T-043` sonrası fiziksel iPad'de yapılır (Metal System Trace + 240 fps çekim).
Devir notuna yaz: `InkTouchView` delege çağrı örneği, gecikme ölçüm alanı ve `T-043` için bağlanacak giriş noktaları.
```

### `T-043` — Ortak: Uygulamayı Birleştirme (Aç, Not Oluştur, Çiz, Kapat, Yeniden Aç) [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-019`, `T-025` ve `T-027` `main` dalına merge edilmiş olmalı.

```text
/swarm Dev A (İmran) — `T-043`: Uygulamayı Birleştirme (Aç, Not Oluştur, Çiz, Kapat, Yeniden Aç)
Önce `.agents/skills/swarm-task-execution/SKILL.md` dosyasını oku ve uygula; ortak kurallar oradadır.
Dal: `integration/T043-app-wiring`
Oku (yalnızca `T-043` ile ilgili bölümler): `docs/specs/04_ipad_touch_ui_and_multiwindow.md`; `docs/CONTRACTS.md` §4.2 ve §5; `docs/handoff/T-027.md`, `docs/handoff/T-017.md`, `docs/handoff/T-019.md`.
Not: İki tarafın dosyalarına dokunur; başlamadan Süleyman'a haber ver, PR'ı o da onaylar. Önce `contract/T043-document-session` PR'ı ile `DocumentSessionApi`'ye belge oluşturma ve sayfa vuruşlarını okuma/yazma imzaları eklenir; o birleşmeden bu dala başlama.
İş bölümü:
1. `document-session-bridge` (`impl-arch`): Yalnızca `crates/ink-ffi/src/cold_path.rs`. Sözleşmedeki belge oturumu için `UniFFI` nesnesini yaz: oluştur, aç, sayfaları listele, sayfa vuruşlarını oku/yaz, kaydet. `LnotePackager`, `ink_doc::codec` ve `StorageEngine` kullan; ikinci bir dosya biçimi yazma. Oluştur -> yaz -> kapat -> aç testi Windows'ta geçmeli.
2. `workspace-persistence` (`impl`): Yalnızca `apple/InkForgeApp/Workspace/WorkspaceViewModel.swift` ve `apple/InkForgeTests/DevB/WorkspacePersistenceTests.swift`. Not/klasör oluşturma, silme, adlandırma ve sıralamayı depoya yaz, açılışta depodan oku. `defaultNotes()` / `defaultFolders()` yalnızca önizleme ve testte kalsın.
3. `app-shell-editor` (`impl-arch`): Yalnızca `apple/InkForgeApp/InkForgeApp.swift` ve `apple/InkForgeApp/App/{AppEnvironment.swift, AppDocumentRouter.swift, EditorScreen.swift, EditorSession.swift}`. Açılışta `WorkspaceRootView` göster; notu `EditorScreen` içinde aç; `T-017` tuvalini ve `T-019` `InkTouchView`'ı barındır; vuruş bitince, geri dönünce ve arka plana geçince kaydet.
4. `app-flow-tests` (`impl`): Yalnızca `apple/project.yml` (UI test hedefi) ve `apple/InkForgeUITests/AppFlowUITests.swift`. `testCreateDrawCloseReopenKeepsInk` akışını ve üç ekran görüntüsünü yaz.
Denetimde özellikle bak: Açılış ekranında örnek veri kalmadı, disk işi ana iş parçacığında değil, 240 Hz yolu `UniFFI`'ye dokunmuyor, kaydetme sırasında kapanınca önceki sürüm açılıyor, `UnsupportedMinReader` belgenin üzerine yazılmıyor, boşa basılan düğme yok.
Ekranda dene: Temiz kurulumda uygulamayı aç, not oluştur, çiz, geri dön, uygulamayı kapat, yeniden aç: not listede ve çizim aynı yerde olmalı. Üç ekran görüntüsüne bak. `Uygulamaya Bağlantı` satırı `BAĞLANDI` olmak zorunda.
Devir notuna yaz: Yeni özelliklerin ana ekrana ve çizim ekranına nasıl takılacağı (`AppDocumentRouter`, `EditorScreen`), belge oturumu çağrı örneği, fiziksel iPad'de ölçülen gecikme.
```

### `T-020` — `PalmRejectionEngine`, Apple Pencil Pro, Çift Araç Çubuğu (`Float`/`TopSticky`), Çoklu `CustomPenCase`, 10 Araç Popup'ı & Renk/Damlalık Sistemi [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-019` ve `T-043` `main` dalına merge edilmiş olmalı (araç çubuğu, `T-043`'ün açtığı çizim ekranına takılır).

```text
/swarm Dev A (İmran) — `T-020`: `PalmRejectionEngine`, Apple Pencil Pro, Çift Araç Çubuğu (`Float`/`TopSticky`), Çoklu `CustomPenCase`, 10 Araç Popup'ı & Renk/Damlalık Sistemi
Önce `.agents/skills/swarm-task-execution/SKILL.md` dosyasını oku ve uygula; ortak kurallar oradadır.
Dal: `feat/imran-T020-palm-pencil-toolbar`
Oku (yalnızca `T-020` ile ilgili bölümler): `docs/specs/04_ipad_touch_ui_and_multiwindow.md`; `docs/specs/09_ui_ux_design_system.md`; `docs/CONTRACTS.md` içinde `BrushConfigC::flags` bit 3..12 ve Bölüm 8 (`ToolbarLayoutConfig`, `CustomPenCaseConfig`, `PenSlotConfig`, `EraserPreferences`, `ToolPaletteLibrary`, `LassoFilterMask`, `UiPreferencesApi`).
Not: Bu iş tek PR için büyük. Dört işçinin parçalarını sırayla ayrı PR olarak aç (`feat/imran-T020a-...`, `T020b`, `T020c`, `T020d`); görev satırı son parçayla `Done` olur.
İş bölümü:
1. `palm-undo-ruler`: Yalnızca `apple/InkForgeApp/Input/{PalmRejectionEngine.swift, MultiFingerUndoGestures.swift, DevicePpi.swift, PhysicalRulerView.swift}` dosyalarını yaz. `62/72/82 pt` `majorRadius` eşikleri, otomatik `isPencilSeen` parmak kilidi, 2-parmak Undo / 3-parmak Redo (`TouchType` + `majorRadius` korumalı), M4 iPad Pro dahil `hw.machine` → PPI tablosuyla 1:1 cm/inç cetvel ve `STRAIGHT_SNAP` kenar yapışmasını uygula.
2. `pencil-pro-arc`: Yalnızca `apple/InkForgeApp/Input/{PencilProCoordinator.swift, ArcMenuView.swift, HoverPreviewView.swift}` dosyalarını yaz. `UIPencilInteractionDelegate` (Double-Tap silgi/son-araç + **Apple Pencil Pro Squeeze** → kalem ucunda açılan `safeAreaInsets` sınırlı radyal **`ArcMenuView`**: favori `PenSlotConfig` slotları + 3 kalınlık + 5 renk + silgi + geri al, her öğede `>= 44×44 pt` dokunma alanı), **Hover** (`UIHoverGestureRecognizer` canlı uç/eğim önizlemesi) ve **`rollAngle`** canlı fıçı dönüşü aktarımını uygula.
3. `toolbar-pencase-hud`: Yalnızca `apple/InkForgeApp/HUD/{ThemeTokens.swift, EditorToolbarHostView.swift, FloatingToolBarView.swift, StickyTopFunctionBar.swift, ToolbarCustomizationSheet.swift, CustomPenCaseView.swift, PenBarrelView.swift, QuickStripViews.swift, AddToolSheet.swift}` dosyalarını yaz. **Çift Araç Çubuğu (`Float` vs `TopSticky`, `ToolbarLayoutConfig`):** 1-tık geçiş, kenara yapışan sürüklenebilir Floating Pen Box (`~54 pt` balon daraltma + isteğe bağlı açılır/kapanır 3 kalınlık + 5 renk mini uzantısı), TopSticky Left/Right özelleştirilebilir bloklar (sürükle-sırala, gizle/taşma, solak yer değişimi, sıfırla) + bağlamsal `QuickThicknessStrip` (3 daire + çizgi stili) & dinamik kaydırılabilir `QuickColorStrip` (`+` ekle / sürükle-sırala / düzenle-sil). **Çoklu `CustomPenCase` & 5-Katmanlı `PenBarrelView`:** `AddToolSheet` (`Brush Types`/`Current`/`Other Tools`) ile aynı türden çoklu kalem slotu ekleme, sürükle-sırala, min-1-kalem & max-slot korumaları, taşınabilir/kaldırılabilir Silgi slotu dahil 5 katmanlı prosedürel gövde (`nib`, `collar/eraser badge`, `ink color band`, `shaded barrel`, `pattern badge`).
4. `tool-popups-colors`: Yalnızca `apple/InkForgeApp/HUD/{ToolPopoverShell.swift, ToolPopupContents.swift, BrushPreviewCanvas.swift, ToolAdvancedSettingsView.swift, ColorPickerSheet.swift, PaletteManagerView.swift, PixelEyedropperOverlay.swift}` dosyalarını yaz. **Yerinde `~300 pt` 10 Araç Popup'ı:** Tek kart kabuğu (`Reset | Title | Advanced`), dikey kapsül sürgüler + `±` (`>= 44×44 pt` hit slop), canlı `BrushPreviewCanvas`, yerinde `Advanced` (tüm kalemlere uygulanan küresel `Stability` + `Streamline` + 5 kaligrafi his ön ayarı) & `Palettes` geçişi (Dolma `10..3000` + bipolar `-100..+100` uç, Tükenmez `Solid/Dotted/Dashed`, Kurşun, Fosforlu `Draw in Straight Line` + 4 blend, Bant `Freehand/Line/Rect` + `All Hidden/All Display`, Teknik 5 desen + 2 dinamik sürgü + `Horizontal Lock`, Kaligrafi/Suluboya, Lazer `Dot/Tail` `0.5s–5.0s`, Silgi 3 mod + 4 anahtar + `Clear Current Layer`, Kement `Freehand/Boxed` + 5 `LassoFilterMask`). **Araç Bazlı İzole Paletler (`ToolPaletteLibrary`) & Damlalık:** Sayfalı Kartela ↔ HSV Karesi + 360° Hue + `#HEX` + Undo, tam ekran büyüteçli `PixelEyedropperOverlay` ve adlandırılmış palet içe/dışa aktarımı.
Denetimde özellikle bak: Temiz-oda isimlendirme (üçüncü parti paket veya Android XML/Java adı yok), `1:1 pt` düzen (`0.84×` küçültme yok), her düğme ve renk/kalınlık noktasında `>= 44×44 pt` dokunma alanı, Dynamic Type, `#047AFF` Liquid Glass token'ları, sözleşme tipleriyle uyum, 4 kanallı silgi, 5 katmanlı `PenBarrelView`, 10 araç popup'ı.
Ekranda dene: `T-043` çizim ekranında: iki araç çubuğu stili arasında geç, kalem ekle/sırala/sil, 10 popup'ı tek tek aç ve bir ayarın çizgiyi değiştirdiğini gör, silginin 3 modunu dene, damlalıkla renk al, uygulamayı kapatıp açınca ayarlar duruyor mu bak. Avuç reddi, Squeeze, Hover ve `rollAngle` için fiziksel iPad gerekir.
Devir notuna yaz: Undo/Redo tetikleyicilerinin `T-026` komut yığınına bağlantısı, `ArcMenuView` aksiyonları, `UiPreferencesApi` için dört ayar tipinin JSON örnekleri.
```

### `T-016` — 0-CPU OKLab/HSV Akıllı Gece Modu & Prosedürel Kağıt Metal Shader'ı [Faz 2 · Pro v1.0]

- **Bağımlılık Kontrolü:** `T-015` `main` dalına merge edilmiş olmalı; **Dev B (Süleyman)**'in `T-028` prosedürel şablon parametre sözleşmesi okunmuş olmalı.

```text
/swarm Dev A (İmran) — `T-016`: 0-CPU OKLab/HSV Akıllı Gece Modu & Prosedürel Kağıt Metal Shader'ı
Önce `.agents/skills/swarm-task-execution/SKILL.md` dosyasını oku ve uygula; ortak kurallar oradadır.
Dal: `feat/imran-T016-smart-dark-paper`
Oku (yalnızca `T-016` ile ilgili bölümler): `docs/specs/03_rust_c_abi_and_metal3_renderer.md`; Süleyman'ın `T-028` kağıt parametreleri.
İş bölümü:
1. `darkmode-paper-msl`: Yalnızca `apple/InkForgeApp/Metal/DarkModePaperShaders.metal` dosyasını yaz. 0-CPU OKLab/HSV ton-koruyucu Akıllı Gece Modu shader'ı (kağıdı/siyah mürekkebi terslerken kırmızı/mavi/yeşil vurguları korur), prosedürel vektör kağıt şablon shader'ı (ızgara, nokta, çizgili, Cornell, müzik portesi, izometrik — her zoom'da 0 bulanıklık) ve `AllBlack` GPU compute kernel'ini uygula.
2. `darkmode-paper-swift`: Yalnızca `apple/InkForgeApp/Metal/{SmartDarkModeController.swift, ProceduralPaperConfig.swift, BlackFrameGuard.swift}` dosyalarını yaz. `PaperTemplateUniforms` yapısını Süleyman'ın `T-028` şablon sözleşmesiyle eşle, PDF/mürekkep muafiyet bayraklarını ve `isBitmapAllBlack` siyah-kare güvenlik korumasını kur.
Denetimde özellikle bak: OKLab ters çevirme referans değerleri, `PaperTemplateUniforms` 16 bayt Metal hizası ve `T-028` ile birebir eşleşmesi.
Ekranda dene: Uygulamada gece modunu aç/kapat: kağıt ve siyah mürekkep ters dönmeli, kırmızı/mavi/yeşil renkler tanınmalı. Altı kağıt şablonunu %50 ve %400 yakınlıkta bulanıklık için kontrol et.
Devir notuna yaz: `T-028` parametreleriyle `PaperTemplateUniforms` eşleşmesi ve GPU çizim çağrı örneği.
```

### `T-021` — 4 Görünüm/Kaydırma Modu, Sonsuz Tuval (`SketchLocator`), Okuma Modu, 1-Tık Görünüm & Göz Koruma Popover'ı, `ExtendPage` & `ZoomLock` [Faz 2 · Pro v1.0]

- **Bağımlılık Kontrolü:** `T-017`, `T-019` ve **Dev B (Süleyman)**'in `T-024` (`.lnote` sayfa modeli) `main` dalına merge edilmiş olmalı.

```text
/swarm Dev A (İmran) — `T-021`: 4 Görünüm/Kaydırma Modu, Sonsuz Tuval (`SketchLocator`), Okuma Modu, 1-Tık Görünüm & Göz Koruma Popover'ı, `ExtendPage` & `ZoomLock`
Önce `.agents/skills/swarm-task-execution/SKILL.md` dosyasını oku ve uygula; ortak kurallar oradadır.
Dal: `feat/imran-T021-view-modes-infinite-canvas`
Oku (yalnızca `T-021` ile ilgili bölümler): `docs/specs/04_ipad_touch_ui_and_multiwindow.md`; `docs/specs/09_ui_ux_design_system.md`; `docs/CONTRACTS.md` Bölüm 8 `AppearanceEyeCareConfig`.
İş bölümü:
1. `camera-appearance-hud`: Yalnızca `apple/InkForgeApp/Canvas/{ViewportCamera2D.swift, PageLayoutEngine.swift}` ve `apple/InkForgeApp/HUD/{ZoomLockView.swift, PageIndicatorView.swift, ReadingFocusController.swift, AppearanceEyeCarePopover.swift}` dosyalarını yaz. Tekil Metal bağlamı üzerinde 4 görünüm/kaydırma modu yerleşimini, `ZoomLock` + ön ayarlarını (`%100`, `Fit Width`, `Fit Page`), `PageIndicatorView` (`< 3/24 >` + PDF bağlantı geri dönüş hapı), **Okuma/Odak Modunu** (tüm araç çubuklarını gizleyip üstte `>= 44 pt` hit hedefli `"Okuma Modundan Çık"` hapını bırakır) ve **1-Tık Birleşik Görünüm & Göz Koruma Popover'ını** (`AppearanceEyeCareConfig`: `System/Light/Dark` + bağımsız `Smart Dark Paper` `T-016` OKLab ters çevirme + sürekli Kağıt Sıcaklığı Sürgüsü `Pure White #FFFFFF ↔ Warm Cream #FFFEEA` + `Export with Original Light Paper`) uygula.
2. `infinite-extend-canvas`: Yalnızca `apple/InkForgeApp/Canvas/{InfiniteCanvasTileGrid.swift, ExtendPageEditorView.swift}` ve `apple/InkForgeApp/HUD/SketchLocatorPopover.swift` dosyalarını yaz. Sonsuz tuval sanal karo koordinatörü (orijin sıfırlama + bölge indeksi), **`SketchLocatorPopover`** (`Latest / Earliest / Previous / Next Region`) ve tahribatsız Sayfa Kenar Genişletme (`ExtendPage`: PDF'leri bozmadan etrafına ek not boşluğu, `pageInsets`) uygula.
3. `pull-add-leaf3d`: Yalnızca `apple/InkForgeApp/Canvas/PullToAddPageIndicator.swift` ve `apple/InkForgeApp/Canvas/NoteBookLeaf3DPass.swift` dosyalarını yaz. Yaylı overscroll Pull-to-Add-Page (dikey & yatay) göstergesi ve opsiyonel 3B sayfa çevirme Metal geçişini uygula.
Denetimde özellikle bak: Dört mod arasında koordinat tutarlılığı, `ExtendPage` PDF ofseti, `AppearanceEyeCareConfig` ile `T-016` shader bağlantısı, `"Okuma Modundan Çık"` `>= 44 pt` alanı, `SketchLocatorPopover`, `ZoomLock`.
Ekranda dene: Çizili bir notta dört modu sırayla aç ve çizimin aynı yerde kaldığını gör; okuma moduna girip çık; kağıt sıcaklığını sürükle; sonuna kadar kaydırıp sayfa ekle; yakınlaştırmayı kilitle.
Devir notuna yaz: `pageInsets` ve sonsuz tuval sınırlarının `T-024` `basenote.json`/`.lpage` alanlarıyla eşleşmesi, `exportWithOriginalLightPaper` bilgisinin `T-032` dışa aktarımına iletilmesi.
```

### `T-022` — Çoklu Katman Birleştirici, Geri Alınabilir `Clear Current Layer` & Hızlı Görünürlük Filtresi [Faz 2 · Pro v1.0]

- **Bağımlılık Kontrolü:** `T-017` ve **Dev B (Süleyman)**'in `T-026` (Undo/Redo `AddLayer`/`MergeLayers`) `main` dalına merge edilmiş olmalı.

```text
/swarm Dev A (İmran) — `T-022`: Çoklu Katman Birleştirici, Geri Alınabilir `Clear Current Layer` & Hızlı Görünürlük Filtresi
Önce `.agents/skills/swarm-task-execution/SKILL.md` dosyasını oku ve uygula; ortak kurallar oradadır.
Dal: `feat/imran-T022-layers`
Oku (yalnızca `T-022` ile ilgili bölümler): `docs/specs/04_ipad_touch_ui_and_multiwindow.md`; `docs/specs/09_ui_ux_design_system.md`; `docs/CONTRACTS.md` içinde `LayerSpecRecord`.
İş bölümü:
1. `layer-stack-compositor`: Yalnızca `apple/InkForgeApp/Canvas/LayerStackManager.swift` ve `apple/InkForgeApp/Canvas/PingPongLayerCompositor.swift` dosyalarını yaz. Sayfa başı çoklu katman yığını (PDF alt katmanı + kullanıcı mürekkep katmanları), 2 ping-pong `MTLTexture` ile sınırsız görünür katman GPU birleştiricisi, gizli katman VRAM tahliyesi, Z-sırası koruyucu `MergeDown` ve **Silgi popup'ındaki "Aktif Katmanı Temizle" (`ClearCurrentLayer`, `T-011` `prepare_clear_layer` kancalı) dahil 12 Undo/Redo komutu** yönetimini uygula.
2. `layer-panel-thumbs`: Yalnızca `apple/InkForgeApp/Canvas/LayerThumbnailGenerator.swift` ve `apple/InkForgeApp/HUD/{LayerPanelView.swift, LayerVisibilityFilterPopover.swift}` dosyalarını yaz. SwiftUI katman yönetimi arayüzü (ekle, sürükle-sırala, yeniden adlandır, görünürlük aç/kapa, opaklık kaydırıcısı, kilitle, alta birleştir/merge-down, çoğalt/duplicate, `Clear Current Layer` onay diyaloğu), tek-tık `LayerVisibilityFilterPopover` (`"Tümünü Geri Yükle"`) ve 60×60 pt @2x (120×120 px) asenkron katman önizleme üreticisini uygula.
Denetimde özellikle bak: `ClearCurrentLayer` dahil 12 katman komutunun geri/ileri alınması, aktif katmanı silme/kilitleme koruması, gizli katman VRAM boşaltması, `>= 44×44 pt` dokunma alanı.
Ekranda dene: İki katmana farklı renkle çiz; gizle, sırala, birleştir, temizle ve her birini geri al. Kapatıp açınca katmanlar aynı olmalı.
Devir notuna yaz: Katman birleştirme/temizleme/sıralama olaylarının `T-033` CRDT katman kimlikleriyle uyumu ve `LayerStackManager` çağrı örneği.
```

### `T-023` — 4-Yönlü Bölünmüş Ekran, Multi-Window, 4-Sekmeli Yan Panel, Kenara Katlanan PiP/Zamanlayıcı & 5+`•••` Kement Çubuğu [Faz 2 · Pro v1.0]

- **Bağımlılık Kontrolü:** `T-021`, `T-022` ve **Dev B (Süleyman)**'in `T-027` Çalışma Alanı (Workspace) `main` dalına merge edilmiş olmalı.

```text
/swarm Dev A (İmran) — `T-023`: 4-Yönlü Bölünmüş Ekran, Multi-Window, 4-Sekmeli Yan Panel, Kenara Katlanan PiP/Zamanlayıcı & 5+`•••` Kement Çubuğu
Önce `.agents/skills/swarm-task-execution/SKILL.md` dosyasını oku ve uygula; ortak kurallar oradadır.
Dal: `feat/imran-T023-split-multiwindow`
Oku (yalnızca `T-023` ile ilgili bölümler): `docs/specs/04_ipad_touch_ui_and_multiwindow.md`; `docs/specs/09_ui_ux_design_system.md`; `docs/CONTRACTS.md` Bölüm 8 `LassoFilterMask`.
Not: `InkForgeApp.swift` çoklu pencere sahnesi (`WindowGroup(for: NoteWindowRoute.self)`) ayrı `integration/T023-window-scenes` dalında bağlanır. Üç işçinin parçalarını sırayla ayrı PR olarak aç.
İş bölümü:
1. `split-tabs-sidebar`: Yalnızca `apple/InkForgeApp/Canvas/{SplitWorkspaceView.swift, DocumentSessionRegistry.swift}` ve `apple/InkForgeApp/HUD/{DocumentTabBarView.swift, DocumentNavigationSidebar.swift}` dosyalarını yaz (`UIApplicationSupportsMultipleScenes = true` Day-0 `Info.plist` içinde, kök sahne bağlantısı ise çift onaylı ortak `InkForgeApp.swift` içinde tanımlıdır). 4-yönlü yatay/dikey bölünmüş ekran (aynı belgeyi 2 bölmede açan "Reading in Duplicate" + ilk temasta tüketilmeden otomatik kalem odağı + referans sayımlı paylaşımlı `DocumentSession`), 36 pt çoklu sekme çubuğu (kilit rozeti, `Close` / `Split Right` / `Split Bottom` / `Duplicate View` / `Move to` / `Close Other Tabs`), Stage Manager multi-window ve **yeniden boyutlandırılabilir 4-sekmeli Sol/Sağ Yan Paneli** (`Thumbnails` toplu işlem, `Outline` ağaç + sayfaya göre sırala, `Bookmarks` canlı arama, `Notes Filter` + Sol/Sağ konum seçici) uygula.
2. `floating-study-pip`: Yalnızca `apple/InkForgeApp/Canvas/{FloatingStudyBrowserView.swift, FloatingStudyVideoView.swift, YouTubeStudyBridge.html}` ve `apple/InkForgeApp/HUD/FloatingStudyTimerPill.swift` dosyalarını yaz. Sürüklenebilir/ekran kenarına katlanabilir (**`~20×80 pt` Edge-Tuck kulakçığı**) Yüzen Çalışma Tarayıcısı (`WKWebView` + kapatınca bellek tahliyesi), Yüzen Video/YouTube IFrame PiP oynatıcısı (8 hız `0.5x..3.0x`, **1-tık zaman damgalı video karesini tuvale yakalama `CaptureFrameWithTimestamp`**) ve **`44 pt` Yüzen Zamanlayıcı/Kronometre Hapını** (`Timer`/`Stopwatch` + `T-042` Pomodoro kancası) uygula.
3. `lasso-floating-bar`: Yalnızca `apple/InkForgeApp/HUD/LassoFloatingActionBar.swift` dosyasını yaz. **Apple-native 5-Birincil + `•••` `UIMenu` Kement Bağlam Eylem Çubuğunu** (`Renk`, `Çoğalt`, `Sil`, `Kes/Kopyala`, `AI / Metne Çevir` + `•••` menüde `Ekran Görüntüsü`, `Görsel Kopyala`, `Materyal Kaydet`, `Katmana Taşı`, `Boyutlandır`) ve aynı belgenin 2 bölmesinde eşzamanlı çizim yapıldığında bellek/CRDT yarış koşulu olmadığını doğrulayan senkronizasyon testlerini uygula.
Denetimde özellikle bak: Temiz-oda isimlendirme, `>= 44×44 pt` dokunma alanları, 5 birincil + `•••` kement çubuğu, 4 sekmeli yan panel, `~20×80 pt` kenara katlama, zaman damgalı kare yakalama, zamanlayıcı hapı, iki bölmede aynı anda çizimde veri yarışı, Stage Manager sahne yaşam döngüsü, `WKWebView` bellek sızıntısı.
Ekranda dene: Aynı notu iki bölmede aç ve birinde çizerken diğerinde göründüğünü gör; sekme taşı; ikinci pencere aç; yan panelin dört sekmesini gez; videoyu kenara katla; kementle seçip çubuktaki her aksiyonu dene.
Devir notuna yaz: `DocumentSessionRegistry` ve `FloatingStudyTimerPill` `T-042` kanca örneği, birlikte yapılacak TestFlight + 240 fps kabul testi (`<= 8.33 ms`, `< 45 MB`).
```

---

## Biten Görevler

Promptları Git geçmişindedir; ne yapıldığı devir dosyalarında yazar. Aşağıdaki satırları `tools/validate_tasks.py` okur.

### `T-001` — `ink-math` Sıfır-Tahsis Arena Temeli (`FixedRing`, `ScratchSlab`, `ChunkBuffer`, `Vec2`) [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** Yok *(Day-0'da kilitli `crates/ink-contracts/` sayesinde Dev A ve Dev B 1. dakikada %100 paralel başlar; öncesinde [CI & Windows Kurulum Rehberi](./CI_AND_WINDOWS_TO_IPAD_GUIDE.md) Adım 1 tamamlanmış olmalı)*.
- **Devir dosyası:** [`T-001.md`](../handoff/T-001.md)

### `T-002` — 3-Kanallı Sinyal Yumuşatma & Ekran-Uzayı Örnek Birleştirme [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-001` `main` dalına merge edilmiş olmalı.
- **Devir dosyası:** [`T-002.md`](../handoff/T-002.md)

### `T-003` — Gecikmeli Gerçek Basınç Uzlaştırma, 4-Kaynaklı Dinamik Genişlik & Çift Uç Fiziği [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-002` `main` dalına merge edilmiş olmalı.
- **Devir dosyası:** [`T-003.md`](../handoff/T-003.md)

### `T-004` — Çevrimiçi 3B `(x, y, r)` Ramer–Douglas–Peucker Sadeleştirme [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-003` `main` dalına merge edilmiş olmalı.
- **Devir dosyası:** [`T-004.md`](../handoff/T-004.md)

### `T-005` — Merkez Eğri Uydurma & Öz-Kesişimsiz Değişken Genişlikli Şerit Üçgenleme [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-004` `main` dalına merge edilmiş olmalı.
- **Devir dosyası:** [`T-005.md`](../handoff/T-005.md)

### `T-006` — Sentetik 240 Hz Kalibrasyon & `criterion` Regresyon Benchmark Paketi [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-005` `main` dalına merge edilmiş olmalı.
- **Devir dosyası:** [`T-006.md`](../handoff/T-006.md)

### `T-007` — Birleşik Fırça Motoru (`crates/ink-brushes/`) [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-005` `main` dalına merge edilmiş olmalı.
- **Devir dosyası:** [`T-007.md`](../handoff/T-007.md)

### `T-008` — Maskeleme Bandı Çalışma Fırçası [Faz 3 · Ekosistem v2.0]

- **Bağımlılık Kontrolü:** `T-007` `main` dalına merge edilmiş olmalı.
- **Devir dosyası:** [`T-008.md`](../handoff/T-008.md)

### `T-009` — 0-ms Saf Geometrik Otomatik Şekil Tanıma (`DrawnShape`) [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-005` `main` dalına merge edilmiş olmalı.
- **Devir dosyası:** [`T-009.md`](../handoff/T-009.md)

### `T-010` — 0-ms Saf Geometrik Karala-Sil (`ScribbleToErase`) [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-005` `main` dalına merge edilmiş olmalı.
- **Devir dosyası:** [`T-010.md`](../handoff/T-010.md)

### `T-011` — `i_overlay` Vektör Poligon Silgi & `rstar` R*-Tree Uzamsal İndeks / Kement [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-005` `main` dalına merge edilmiş olmalı.
- **Devir dosyası:** [`T-011.md`](../handoff/T-011.md)

### `T-012` — Windows Canlı Çizim & A/B Tekrar Oynatma Laboratuvarı (`crates/ink-sandbox/`) [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-007`, `T-011` `main` dalına merge edilmiş olmalı *(erken görsel doğrulama için `T-006`/`T-009`/`T-010` beklenmez; mevcut oldukça opsiyonel katman olarak bağlanır)*.
- **Devir dosyası:** [`T-012.md`](../handoff/T-012.md)

### `T-013` — Sıfır-Kopya `extern "C"` C-ABI (`crates/ink-ffi/`) & `.xcframework` Paketleme [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-006`, `T-007`, `T-011` `main` dalına merge edilmiş olmalı.
- **Devir dosyası:** [`T-013.md`](../handoff/T-013.md)

### `T-014` — Apple Silicon Birleşik Bellek Üçlü-Tamponlu `.storageModeShared` `MTLBuffer` Halkası [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-013` `main` dalına merge edilmiş ve `ios-xcframework.yml` yeşil olmalı. *(Bu görevden itibaren Scaleway 1-günlük Mac mini veya ortak Mac mini M1/M2 üzerinden Xcode doğrulaması yapılır.)*
- **Devir dosyası:** [`T-014.md`](../handoff/T-014.md)
