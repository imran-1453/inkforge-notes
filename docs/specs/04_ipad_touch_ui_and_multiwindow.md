# Teknik Şartname 04: iPadOS 240 Hz Dokunma Hattı, Apple Pencil Pro, Çift Araç Çubuğu/Kalem Kutusu, Çoklu Katman ve Çoklu Pencere (`T-019` – `T-023`)

> **Sahip:** Dev A (İmran) — `apple/InkForgeApp/Input/`, `apple/InkForgeApp/Canvas/`, `apple/InkForgeApp/HUD/`
> **Mimari İlke:** `UIGestureRecognizer` gecikmesini atlayan doğrudan `UIResponder` + iPadOS 18+ `UIUpdateLink` **1-kare (~8,33 ms)** cam-gecikmesi, eksiksiz Apple Pencil Pro entegrasyonu (`Squeeze` `ArcMenuView`, `Hover`, `Double-Tap`, `rollAngle`), Çift Araç Çubuğu (`Float` vs `TopSticky`), 5 katmanlı `PenBarrelView` çoklu kalem kutusu, yerinde `~300pt` araç popup'ları, araç bazlı paletler + damlalık, 1-tık Birleşik Görünüm & Göz Koruma popover'ı, 4 görünüm modlu tekil kamera, 11+ komutlu Çoklu Katman yığını, 4 sekmeli kenar çubuğu ve kenara katlanan PiP / çoklu pencere katmanları.
> **Kanonik Tasarım & Sözleşme Referansları:** Tüm token'lar, yerleşim ölçüleri (`1:1 pt`, `0.84×` ölçek hilesi **YOK**, minimum **`44×44 pt`** Apple HIG dokunma hedefi, Dynamic Type, `#047AFF` Liquid Glass semantik token'ları) [`09_ui_ux_design_system.md`](./09_ui_ux_design_system.md) ile; kalıcı UI tercih yapıları (`ToolbarLayoutConfig`, `CustomPenCaseConfig`, `PenSlotConfig`, `EraserPreferences`, `ToolPaletteLibrary`, `AppearanceEyeCareConfig`, `LassoFilterMask`) ise [`CONTRACTS.md`](../CONTRACTS.md) Bölüm 8 Soğuk Yol Sözleşmeleriyle bit-birebir uyumludur.
> **Temiz-Oda Bildirimi:** Bu şartname, Freenotes ve CollaNote saha derslerinden sentezlenen %100 özgün, temiz-oda (`clean-room`) iPadOS 18+ / Swift 6 mühendislik tasarımıdır.

---

## İçindekiler ve Görev Haritası

| Görev ID | Başlık | Ana Dizin / Modül | Birincil SLA / Hedef |
| :--- | :--- | :--- | :--- |
| **`T-019`** | Doğrudan `UIResponder` `InkTouchView`, `UIUpdateLink` 1-Kare Hattı & Geçici Silgi Tetikleyicisi | `apple/InkForgeApp/Input/InkTouchView.swift` | 240 Hz `coalesced`, `UIUpdateLink` ≤ 8,33 ms (1 kare), `predicted` kalıcı değil, HUD dokunma izolasyonu |
| **`T-043`** | Ortak: Uygulamayı Birleştirme (aç, not oluştur, çiz, kapat, yeniden aç) | `apple/InkForgeApp/App/` & `InkForgeApp.swift` | Not ve çizim uygulama kapanıp açılınca yerinde |
| **`T-020`** | `PalmRejectionEngine`, Apple Pencil Pro (`ArcMenuView`), Çift Araç Çubuğu, Çoklu `CustomPenCase`, 10 Yerinde Araç Popup'ı & Renk/Damlalık Sistemi | `apple/InkForgeApp/Input/` & `apple/InkForgeApp/HUD/` | `62/72/82 pt` eşik, `Float`/`TopSticky`, 5 katmanlı `PenBarrelView`, 4-kanallı silgi, `~300pt` popup'lar, `≥ 44×44pt` HIG |
| **`T-021`** | 4 Viewport/Kaydırma Modu, Sonsuz Tuval (`SketchLocator`), Okuma/Odak Modu, 1-Tık Görünüm & Göz Koruma Popover'ı, `ExtendPage` & `ZoomLock` | `apple/InkForgeApp/Canvas/` & `apple/InkForgeApp/HUD/` | Tekil Metal bağlamıyla 4 mod, `Smart Dark Paper` + Sıcaklık sürgüsü, `"Okuma Modundan Çık"`, `PullToAdd` |
| **`T-022`** | Çoklu Katman Kompozitörü, Geri Alınabilir `Clear Current Layer` & Hızlı Görünürlük Filtresi | `apple/InkForgeApp/Canvas/LayerStackManager.swift` | 12 Undo/Redo komutu (`Clear Current Layer` dahil), Z-sıralı birleştirme, gizli katman VRAM tahliyesi |
| **`T-023`** | 4 Yönlü Bölünmüş Ekran, Multi-Window, 4 Sekmeli Yan Panel, Kenara Katlanan PiP/Tarayıcı/Zamanlayıcı & 5+`•••` Kement Çubuğu | `apple/InkForgeApp/Canvas/` & `apple/InkForgeApp/HUD/` | "Reading in Duplicate", Stage Manager, 4-tab Sidebar (`Left/Right`), `~20×80pt` PiP + Kare Yakalama, Timer Pill |

---

## `T-019`: Doğrudan `UIResponder` `InkTouchView` ve iOS 18+ `UIUpdateLink` 1-Kare Düşük Gecikme Hattı

### 1. Görev Özeti & Kapsam
Standart `UIPanGestureRecognizer`, kalem dokunduktan sonra ~10 pt hareket eşiği bekleyerek 1–2 kare gecikme ekler ve ilk noktaları yutar. Standart `CADisplayLink` ise UIKit çift tamponlaması nedeniyle dokunma anından ekrandaki cama ulaşana kadar **2 kare (~16,67 ms @ 120 Hz)** gecikme üretir (`CollaNote DK2LivePanel` donanım ölçümü).
- **Kapsam:**
  1. `UIGestureRecognizer` katmanını tamamen atlayan doğrudan `UIResponder` alt sınıfı **`InkTouchView`** (`touchesBegan`, `touchesMoved`, `touchesEnded`, `touchesCancelled`, **`touchesEstimatedPropertiesUpdated`**).
  2. Tüm **240 Hz `coalescedTouches`** örneklerinin (`preciseLocation`, `force`, `altitude`, `azimuth`, `roll_angle`, `timestamp_sec`, `estimation_update_index`, `zoom_scale`) sıfır-kopya yığın tamponu (`InlineTouchBatch`) ile toplanıp `ink_push_samples` + `ink_tessellate_ribbon_into` / `ink_tessellate_into` / `ink_tessellate_stamps_into` C-ABI çağrılarıyla sıfır-kopya işlenmesi.
  3. **`predictedTouches`** örneklerinin yalnızca geçici tahmin katmanına (`ink_set_predicted_samples` / `ink_clear_predicted`) yönlendirilmesi ve **asla kalıcı veri modeline kaydedilmemesi**.
  4. **`touchesEstimatedPropertiesUpdated(_:)`** geri çağırımından `15–90 ms` gecikmeyle gelen gerçek Apple Pencil kuvvet/eğim verilerinin `estimation_update_index` anahtarıyla Rust `ink_update_force` fonksiyonuna iletilmesi.
  5. iPadOS 18+ **`UIUpdateLink`** (`wantsLowLatencyEventDispatch = true`, `wantsImmediatePresentation = true`, `CAFrameRateRange(minimum: 80, maximum: 120, preferred: 120)`) ile **1-kare (~8,33 ms)** sunum + iPadOS 17 için otomatik `CADisplayLink` geri dönüşü + `Info.plist` `CADisableMinimumFrameDurationOnPhone = true`.
  6. Gerçek zamanlı **örnekten-cama (sample-to-glass)** gecikme telemetrisi (`glassMillis`, `lateFrames`, `longestFrameGap`, p50/p90/p99).
  7. **4-Kanal Silgi Uzun-Basma / Basınçlı Geçici Silgi & `AUTO_DESELECT_HINT` Kancası:** `EraserPreferences.pressureEraserEnabled` açıkken `InkTouchView`, aktif yazı kalemiyle tuvalde hareketsiz uzun basmayı (`press-and-hold` ~380 ms) veya kuvvet eşiğini (`pressureEraserSensitivity: 0..100`) yakalayıp geçici silgi moduna geçer, kalem kalkınca anında önceki kaleme döner; ayrıca silgi slotunda `autoDeselectAfterUse` (`BrushConfigC::flags` `AUTO_DESELECT_HINT`, bit 12) aktifse tek silme vuruşu bitiminde (`touchesEnded`) otomatik olarak son yazı kalemine geçiş tetiklenir.
  8. **Yüzer HUD & Kalem Kutusu Dokunma İzolasyonu:** `FloatingToolBarView`, `FloatingPenCaseView` ve açık `~300pt` popup'lar üzerindeki temaslar SwiftUI/UIKit hit-testing tarafından yutulur ve asla altındaki `InkTouchView` tuvaline vuruş olarak sızmaz (`ToolbarLayoutConfig` konumuyla koordineli).

### 2. Kesin Dosya & Modül Haritası

```text
apple/InkForgeApp/
├── Info.plist                             # CADisableMinimumFrameDurationOnPhone = true
└── Input/
    ├── InkTouchView.swift                 # UIResponder sıcak yol yakalayıcı (0 GestureRecognizer gecikmesi)
    ├── LowLatencyFrameDriver.swift        # UIUpdateLink (iOS 18+) / CADisplayLink (< iOS 18) sürücüsü
    ├── TouchSamplePacker.swift            # UITouch -> RawTouchSample (48 B) yığın tamponu dönüştürücüsü
    └── LatencyTelemetryTracker.swift      # Sample-to-glass ms, p50/p90/p99, lateFrames, longestFrameGap
```

### 3. Tam Struct / Protocol / Class Sözleşmeleri

```swift
import UIKit
import QuartzCore
import InkCoreFFI

/// 240 Hz sıcak yolda heap tahsisatsız yığın tamponu (en fazla 32 coalesced + 8 predicted / çağrı).
public struct InlineTouchBatch {
    public static let maxCoalesced = 32
    public static let maxPredicted = 8
    // Swift 6 UnsafeMutableBufferPointer (start'ta 1 kez ayrılır, her karede yeniden kullanılır)
}

/// Düşük gecikme kare sürücüsü soyutlaması (UIUpdateLink vs CADisplayLink).
@MainActor
public protocol FrameDriverDelegate: AnyObject {
    func frameDriverDidTick(
        modelTime: CFTimeInterval,
        targetPresentationTime: CFTimeInterval,
        frameInterval: CFTimeInterval
    )
}

@MainActor
public final class LowLatencyFrameDriver {
    public weak var delegate: FrameDriverDelegate?
    public var lowLatencyEnabled: Bool = true { didSet { reconfigure() } }
    public private(set) var isActive: Bool = false

    /// iOS 18+ UIUpdateLink: wantsLowLatencyEventDispatch = true, wantsImmediatePresentation = true
    /// < iOS 18: CADisplayLink (preferredFrameRateRange = 80..120, preferred 120)
    public init(hostView: UIView)
    public func setDrawingActive(_ active: Bool) // Kalem ekrandayken 120 Hz, boşta duraklatılır!
}

/// Doğrudan UIResponder yakalayıcı.
public final class InkTouchView: UIView {
    public weak var renderDelegate: InkTouchRenderDelegate?
    public let palmRejection: PalmRejectionEngine
    public let latencyTracker = LatencyTelemetryTracker()

    private var activeTouch: UITouch?
    private var coalescedScratch: UnsafeMutableBufferPointer<RawTouchSample>
    private var predictedScratch: UnsafeMutableBufferPointer<RawTouchSample>
    private var currentZoomScale: CGFloat = 1.0
    private var canvasOriginOffset: CGPoint = .zero

    public override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?)
    public override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?)
    public override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?)
    public override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?)
    public override func touchesEstimatedPropertiesUpdated(_ touches: Set<UITouch>)
}

public struct LatencyMetricsSnapshot: Sendable {
    public let sampleCount: UInt64
    public let p50GlassMillis: Double
    public let p90GlassMillis: Double
    public let p99GlassMillis: Double
    public let penDownFrames: UInt64
    public let lateFrames: UInt64          // dt > frameInterval * 1.35
    public let longestFrameGapMillis: Double
    public let lateEstimatedForceUpdates: UInt64
}
```

### 4. Adım Adım Algoritma, Sabitler & Uç Durumlar

```mermaid
sequenceDiagram
    participant AP as "Apple Pencil (240 Hz)"
    participant TV as "InkTouchView (UIResponder)"
    participant UL as "UIUpdateLink (120 Hz Low-Latency)"
    participant RUST as "crates/ink-ffi (~3 ns)"
    participant MTL as "Metal 3 + CAMetalLayer"

    AP->>TV: "touchesMoved + coalescedTouches (2-4 örnek) + predictedTouches"
    TV->>TV: "PalmRejection & Multi-touch kontrolü -> coalescedScratch[] (0 heap)"
    TV->>RUST: "ink_push_samples + ink_tessellate_ribbon_into(..., mtlBufferPtr)"
    TV->>RUST: "ink_set_predicted_samples(...) -> ephemeral MTLBuffer"
    AP-->>TV: "15-90 ms sonra: touchesEstimatedPropertiesUpdated (estimation_update_index)"
    TV->>RUST: "ink_update_force(eng, idx, realForce, alt, azi) + ink_tessellate_ribbon_into"
    UL->>MTL: "wantsLowLatencyEventDispatch + wantsImmediatePresentation -> 1 karede cama sun!"
    MTL-->>TV: "LatencyTelemetryTracker: targetPresentationTime - newestSampleTime (~8.3 ms)"
```

1. **Tek-Kare `UIUpdateLink` Konfigürasyonu (`LowLatencyFrameDriver.swift`):**
   ```swift
   if #available(iOS 18.0, *) {
       let link = UIUpdateLink(for: hostView)
       link.requiresContinuousUpdates = false // Yalnızca aktif vuruş/animasyonda çalışır
       link.wantsLowLatencyEventDispatch = lowLatencyEnabled
       link.wantsImmediatePresentation = lowLatencyEnabled
       link.preferredFrameRateRange = CAFrameRateRange(minimum: 80, maximum: 120, preferred: 120)
       link.addAction { [weak self] _, info in
           self?.delegate?.frameDriverDidTick(
               modelTime: info.modelTime,
               targetPresentationTime: info.estimatedPresentationTime,
               frameInterval: 1.0 / Double(UIScreen.main.maximumFramesPerSecond)
           )
       }
       link.isEnabled = true
   }
   ```
2. **`UITouch` → `RawTouchSample` Dönüşüm Kuralları (`TouchSamplePacker.swift`):**
   - Konum: Daima `touch.preciseLocation(in: pageCoordinateView)` kullanılır (`location(in:)` tam piksele yuvarlar ve 240 Hz eğri kalitesini bozar!).
   - Kuvvet: `touch.maximumPossibleForce > 0 ? Float(touch.force / touch.maximumPossibleForce) : 0.5`.
   - Gecikmeli Güncelleme Bayrağı: `let awaitsForce = touch.estimatedPropertiesExpectingUpdates.contains(.force)`; `flags |= awaitsForce ? 1 : 0` (`ESTIMATED_FORCE`); `estimation_update_index = touch.estimationUpdateIndex?.uint64Value ?? 0`; `zoom_scale = Float(currentZoomScale)`.
   - `roll_angle`: `#available(iOS 17.5, *)` ile `Float(touch.rollAngle)` okunur (`flags |= (1 << 2)` `HAS_ROLL`), eski cihazlarda `0.0`.
   - `isMultipleTouchEnabled = true`: İkinci parmak ekrana değdiğinde `touchesBegan` içinde `touches.count > 1 || (activeTouch != nil && activeTouch != incoming && incoming.type == .direct)` algılanır → aktif parmak vuruşu henüz `< 60 ms` ise **`ink_stroke_cancel`** ile temizce iptal edilip kontrol `UIScrollView` pinch/pan tanıyıcısına devredilir! (Ancak aktif dokunma `.pencil` ise avuç/parmak teması kalemi kesmez!)
3. **Sample-to-Glass Telemetrisi (`LatencyTelemetryTracker`):**
   - Her karede `glassMillis = (targetPresentationTime - newestRealSampleTimestamp) * 1000.0` (1024 elemanlı dairesel tamponda saklanır).
   - `lateFrame`: ardışık iki `penDown` karesi arasındaki fark `dt > frameInterval * 1.35` (`11,25 ms @ 120 Hz`) ise `lateFrames += 1`.
   - Hedef SLA: 120 Hz iPad Pro'da `p50GlassMillis <= 9.5 ms`, `lateFrames / penDownFrames < 0.005` (`%0,5`).
4. **Uç Durumlar:**
   - **Sistem Hareketi Kesintisi (`touchesCancelled`):** Ekran kenarından Control Center/Multitasking çekildiğinde `ink_stroke_cancel` yerine eğer vuruş `> 120 ms` sürmüşse ve `.pencil` ise vuruş korunup `ink_stroke_end` çağrılır (kullanıcının uzun cümlesi kaybolmaz); `< 120 ms` kazara kenar teması ise iptal edilir.
   - **Düşük Güç Modu (`ProcessInfo.processInfo.isLowPowerModeEnabled`):** ProMotion 60 Hz'e (`16,67 ms`) iner; `frameInterval` dinamik okunduğu için `lateFrames` yanlış alarm vermez.

### 5. Test Planı & Kabul Kriterleri
- **Birim & Entegrasyon Testleri:**
  1. `testCoalescedOrderIsStrictlyMonotonic`: 4 coalesced örnekli sentetik `UIEvent` tek çağrıda kronolojik sırayla `coalescedScratch` içine paketlenir ve 0 heap tahsisi doğrulanır.
  2. `testPredictedTouchesNeverEnterPersistentStroke`: 50 `predicted` örnekten sonra `ink_stroke_end` çağrıldığında kalıcı vuruş noktalarının hiçbiri `predicted` koordinat içermez.
  3. `testEstimatedForceUpdatesUnfrozenTail`: `estimation_update_index = 42`, `force = 0.333` ile gelen örnekten 50 ms sonra `touchesEstimatedPropertiesUpdated` (`force = 0.85`) geldiğinde `ink_update_force` `InkFfiStatus.Ok` ve ardından `ink_tessellate_ribbon_into` `count > 0` döner.
  4. `testTwoFingerPinchCancelsShortFingerStrokeButNeverCancelsPencil`: `< 60 ms` parmak çizimi 2. parmak gelince iptal edilir; `.pencil` çizimi sırasında parmak/avuç gelince kesilmez.
- **Mac CI Komutu:**
  ```bash
  xcodebuild test -project apple/InkForgeApp.xcodeproj -scheme InkForgeApp \
    -destination 'platform=iOS Simulator,name=iPad Pro 13-inch (M4)' \
    -only-testing:InkForgeAppTests/InkTouchViewTests
  ```

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** Çizim yakalama için `UIPanGestureRecognizer` kullanma — ilk ~10 pt hareket gecikmesi ve `touchesEstimatedPropertiesUpdated` kaybı yaşarsın.
- **YAPMA:** `UIUpdateLink.requiresContinuousUpdates = true` bırakıp kalem ekranda değilken de 120 Hz çalıştırma — iPad pilini 2 saatte tüketir!
- **YAPMA:** `touch.location(in:)` kullanma; her zaman alt-piksel hassasiyetli `touch.preciseLocation(in:)` kullan.

---

## `T-043`: Uygulamayı Birleştirme — Aç, Not Oluştur, Çiz, Kapat, Yeniden Aç (Ortak)

### 1. Neden Ayrı Bir Görev?
Bugün `InkForgeApp.swift` yalnızca `BootstrapDiagnosticsView` gösterir. `WorkspaceRootView` (`T-027`) hiçbir yerden açılmaz, `WorkspaceViewModel` notları bellekte tutar ve örnek veriyle (`defaultNotes()`, `defaultFolders()`) başlar. `cold_path.rs` içinde yalnızca `UiPreferencesStore` vardır; belge açma/kaydetme köprüsü yoktur. Tuval İmran'ın, belge ve çalışma alanı Süleyman'ın dizinindedir; iki tarafı bağlayan dosyalara tek başına hiçbir `feat/*` dalı dokunamaz. Bu görev o boşluğu kapatır.

### 2. Sıra ve Dallar
1. **`contract/T043-document-session` (önce, çift onay):** `docs/CONTRACTS.md` §4.2 `DocumentSessionApi` belge oluşturma ile sayfa vuruşlarını okuma/yazma işlemlerini tanımlamıyor. Eksik imzaları ekle.
2. **`integration/T043-app-wiring` (çift onay):** Aşağıdaki dosyalar. Bu dal türü iki geliştiricinin uygulama dosyalarına birlikte dokunabilir; `docs/CONTRACTS.md`, `crates/ink-contracts/`, Cargo dosyaları ve talimat dosyalarına dokunamaz.

### 3. Dosyalar
| Parça | Dosyalar | İş |
|---|---|---|
| Çalışma Alanı | `apple/InkForgeApp/Workspace/WorkspaceViewModel.swift`, `crates/ink-ffi/src/cold_path.rs` | `WorkspaceStoreApi` mevcut `WorkspaceViewModel` ile `ink_storage::StorageEngine` arasında UniFFI köprüsü kurar. Açılışta çöp kutusu dahil klasörleri ve belgeleri yükler. Klasör oluşturur, aynı üst klasördeki kardeşleri sıralar ve klasörü tüm alt ağacıyla çöpe taşır. Belgelerin adını değiştirir, belgeleri topluca taşır, sıralar, favori durumunu değiştirir ve çöpe taşır. Örnek veriler yalnızca önizleme ve testlerde kalır. |
| Çöp kutusundan geri yükleme | `crates/ink-ffi/src/cold_path.rs`, `crates/ink-storage/src/trash_repo.rs`, `crates/ink-storage/tests/storage_tests.rs` | `WorkspaceStoreApi.restore_folder` seçilen klasörü tüm alt klasörleri ve belgeleriyle geri yükler. Depodaki `restore_document` şu anda belgenin klasörünü değiştirmiyor. T-043 bütünleştirmesinde `trash_repo.rs` içindeki geri yükleme sorgusu tek bir `UPDATE` ile çöp zamanını temizler ve klasör hâlâ çöpteyse belgeyi köke taşır (`folder_id = NULL`). Etkin klasördeki belgenin `folder_id` değeri korunur. Testler klasör ağacının geri yüklenmesini ve tek belge için her iki durumu doğrular. |
| Belge oturumu | `crates/ink-ffi/src/cold_path.rs` | `DocumentSessionApi` üzerinden belge oluşturulur, `doc_id` ile açılır, sayfaları listelenir ve sayfa vuruşları okunup yazılır. `ink_doc::LnotePackager` belgeyi atomik kaydeder. Her başarılı kayıttan sonra oturum açık kalır ve kaydedilen sayfa vuruşlarının nokta belleğini serbest bırakır. Kayıt başarısızsa noktalar yeniden denemek için korunur. |
| Vuruş biçimi | `crates/ink-doc/src/codec/{header.rs, stroke_codec.rs, mod.rs}`, `crates/ink-doc/src/lib.rs`, `crates/ink-doc/tests/codec_proptest.rs` | `INKB` v2 her vuruşun tam fırça ayarlarını ve rengini 49 baytlık `brush_blob` ile yazar. Okuyucu v1 ve v2'yi destekler. V1'de eksik fırça ayarları `cold_path.rs` içinde varsayılanlardan türetilebilir. `INKS` v1 biçimi ve v1 altın test vektörleri korunur. Testler v2 kaydının aynı fırçayla açıldığını ve eski kayıtların okunabildiğini doğrular. |
| Paket uyumluluğu | `crates/ink-doc/src/{manifest.rs, packager.rs, recovery.rs}`, `crates/ink-doc/tests/packager_tests.rs` | Katmanlara ait vuruş parçaları mevcut `.lnote` paketine bağlanır. `INKB` v2 içeren paketlerde `minReader = 3` yazılır ve kurtarma sırasında korunur. Testler eski okuyucunun paketin üzerine yazamadığını doğrular. Kayıt atomik manifest geçişinden önce kesilirse eski nesil, geçişten sonra kesilirse yeni nesil açılır. |
| Kayıtlı vuruşların çizimi | `crates/ink-ffi/src/hot_path.rs`, `crates/ink-ffi/tests/hot_path_ffi_tests.rs` | `ink_page_upsert_stroke` yalnızca vuruşu dizine ekler veya günceller. `ink_page_render_ribbon_into` ve `ink_page_render_stamps_into` mevcut `BrushEngine::render_persisted_stroke` işlevini C-ABI'ye bağlar. İkisi de canlı çizimdeki `stroke_id_lo ^ stroke_id_hi.rotate_left(17)` tohumunu kullanır. Testler şerit ve damga çıktılarını ve boş işaretçi davranışını doğrular. |
| Kayıtlı vuruşlarda tampon sınırları | `crates/ink-ffi/src/hot_path.rs`, `crates/ink-ffi/tests/hot_path_ffi_tests.rs`, `apple/InkForgeApp/App/EditorSession.swift`, `apple/InkForgeTests/DevA/EditorSessionTests.swift` | Şerit ve damga çiziminde yalnızca çağıranın `out_cap` değeri yetersizse `last_error` değeri `BufferTooSmall (-2)` olur. Çağıran hedef tamponu büyütüp aynı çağrıyı yineler. Motorun önceden ayırdığı alan yetmezse (`BrushRenderError::BufferTooSmall`, `max_vertex_capacity` veya `max_stamp_capacity` sınırı) `last_error` değeri `OutOfMemory (-5)` olur. Testler her iki çizim işlevinde hata kodlarını, `-2` sonrasında daha büyük tamponla başarılı çizimi ve `-5` sonrasında çağrının yinelenmediğini doğrular. |
| Köprü üretimi | `crates/ink-ffi/cbindgen.toml`, `scripts/build_xcframework.sh` | Üretilen `ink_core.h` içinde iki çizim işlevinin, `InkColdBridge` içinde iki UniFFI arayüzünün erişilebilir olduğu doğrulanır. |
| Oturum ve depo testleri | `crates/ink-ffi/src/cold_path.rs`, `crates/ink-storage/tests/storage_tests.rs`, `apple/InkForgeTests/DevB/WorkspaceQuickLookTests.swift` | Testler yeniden açılışta çalışma alanı ve çöp kutusu içeriğini, vuruşların katman ve sırasını doğrular. Her başarılı kayıttan sonra nokta belleğinin bırakıldığı, aynı oturumda çalışmaya devam edilebildiği ve hata durumunda kaydın yeniden denenebildiği sınanır. |
| Uygulama kabuğu | `apple/InkForgeApp/InkForgeApp.swift`, `apple/InkForgeApp/App/{AppEnvironment.swift, AppDocumentRouter.swift, EditorScreen.swift, EditorSession.swift}` | Açılışta `WorkspaceRootView` gösterilir. `WorkspaceDocumentRouter` notu `EditorScreen` içinde açar. `EditorScreen` T-017 tuvalini ve T-019 `InkTouchView` bileşenini barındırır. `EditorSession` açılışta vuruşları dizine yükler ve şerit veya damga olarak çizer. Vuruş bitince, geri dönünce ve uygulama arka plana geçince kaydeder. |
| Uçtan uca test | `apple/InkForgeUITests/AppFlowUITests.swift`, `apple/project.yml` (UI test hedefi + şema) | Aşağıdaki kabul akışı. Ekran görüntüleri `XCTAttachment` (`lifetime = .keepAlways`) ile eklenir; CI bunları `ipad-screenshots` içine çıkarır. |

- Disk ve SQLite işi ana iş parçacığında çalışmaz. 240 Hz yolu `UniFFI`'ye dokunmaz: vuruş bittikten sonra noktalar `ink_stroke_export_points` ile alınır, açılışta `ink_page_upsert_stroke` ile motora yüklenir.
- Henüz yazılmamış özelliğe giden düğme (ses, dışa aktarma, birleştirme) gizlenir veya pasif olur; boşa basılan düğme bırakılmaz.
- Araç çubuğu bu görevin işi değildir (`T-020`). Varsayılan kalem ve geri tuşu yeterlidir.

### 4. Kabul Kriterleri
1. `testCreateDrawCloseReopenKeepsInk`: temiz kurulumda uygulama Çalışma Alanı ile açılır; not oluşturulur, üzerine çizilir, geri dönülür, uygulama sonlandırılıp yeniden açılır; not listededir ve çizim aynı yerdedir.
2. Aynı akışın üç ekran görüntüsü (Çalışma Alanı, çizim, yeniden açılış) `ipad-screenshots` CI çıktısındadır ve gerçekten bakılmıştır.
3. Kaydetme sırasında uygulama kapatılırsa önceki sürüm açılır (`T-024` atomik yazım garantisi korunur).
4. Bilinmeyen/yeni sürüm belge (`UnsupportedMinReader`) üzerine yazılmaz, kullanıcıya anlaşılır mesaj gösterilir.
5. Devir dosyasında `Uygulamaya Bağlantı` satırı `BAĞLANDI` ile başlar.

---

## `T-020`: `PalmRejectionEngine`, Apple Pencil Pro, Çift Araç Çubuğu (`Float`/`TopSticky`), Çoklu `CustomPenCase`, 10 Araç Popup'ı & Renk Sistemi

### 1. Görev Özeti & Kapsam
Apple Pencil kullanıcılarının %90'ı elinin kenarını doğrudan ekrana yaslayarak yazar; kalemle parmak arasında akıcı geçiş, Apple Pencil Pro donanım özelliklerinin (`Squeeze` `ArcMenuView`, `Hover`, `Double-Tap`, `rollAngle`) eksiksiz desteği ve kullanıcının not alma tarzına göre uyarlanan **çift araç çubuğu + çoklu özel kalem kutusu + yerinde araç popup'ları** birincil iPadOS ergonomisi standardını oluşturur.
- **Kapsam & Sentezlenen Mimari ([`09_ui_ux_design_system.md`](./09_ui_ux_design_system.md) + [`CONTRACTS.md`](../CONTRACTS.md) Bölüm 8):**
  1. **Avuç Reddi, 2/3-Parmak Jestleri, Pencil Pro & 1:1 Cetvel:**
     - Kesin doğrulanmış 3 kademeli `majorRadius` eşikleri: **`62.0 pt` (Yüksek)**, **`72.0 pt` (Orta — varsayılan)**, **`82.0 pt` (Düşük)**.
     - Otomatik **`isPencilSeen`** kilidi, 2-parmak Undo / 3-parmak Redo (`majorRadius` korumalı), **`UIPencilInteractionDelegate`** (`Double-Tap` + **Apple Pencil Pro `Squeeze` → radyal `ArcMenuView`** favori kalem slotları + 3 kalınlık + 5 renk + silgi + geri al ile sıfır-krom erişim!), **`rollAngle`** canlı uç döndürme, **`HoverPreviewView`** ve **`DevicePpi` + `PhysicalRulerView`** fiziksel 1:1 cm/inç cetvel.
  2. **Çift Araç Çubuğu Modu (`ToolbarStyle`: `.floating` vs `.topSticky` — `ToolbarLayoutConfig`):**
     - Tek dokunuşla `Float` ↔ `TopSticky` geçişi.
     - **Yüzer Mod (`FloatingToolBarView` + `FloatingPenCaseView`):** Sürüklenebilir, 4 kenara yapışabilen (yatay üst/alt & dikey sol/sağ kenar çizgili) yüzer kalem kutusu; **`~54×54 pt`** tek balona daralabilir (`PenCaseBubbleView`) ve Freenotes'taki yüzer-mod eksikliğini aşmak için **isteğe bağlı açılır/kapanır 3 kalınlık + 5 hızlı renk uzantısı** taşır.
     - **Üstte Sabit Mod (`StickyTopFunctionBar` + `DockedPenCaseBar`):** Tam genişlikli üst fonksiyon çubuğu (Sol `leadingToolIds` / Sağ `trailingToolIds` özelleştirilebilir bloklar, sürükle-sırala, gizle/taşma `hiddenToolIds`, solak yer değişimi, fabrika sıfırlama; soğuk yol kalıcılığı `UiPreferencesApi` üzerinden) + bitişik kalem kutusu ve bağlamsal hızlı şerit (**3 hızlı kalınlık dairesi `QuickThicknessStrip` + çizgi stili seçici** + **dinamik kaydırılabilir `QuickColorStrip`** [`+` ekle / sürükle-sırala / düzenle-sil] + silgi/bant/kement seçiliyken anlık mod düğmeleri).
  3. **Çoklu Ön-Yapılandırılmış Kalem Kutusu (`CustomPenCase` & 5 Katmanlı `PenBarrelView`):**
     - `CustomPenCaseConfig` & `PenSlotConfig`: Aynı `BrushKind` türünden bile farklı renk/kalınlık/uç ayarlarına sahip birden fazla bağımsız kalem slotu eklenebilir (`+` → **`AddToolSheet`**: `Brush Types` / `Current` / `Other Tools`), sürükleyerek sıralanır; **en az 1 kalem kalmalı** alt sınırı ve **maksimum slot limiti** uyarısı ile korunur.
     - **5 Katmanlı Prosedürel `PenBarrelView`:**
       - *Katman 0 (`LaserGlowHead`):* Lazer işaretçi parlak uç başlığı.
       - *Katman 1 (`NibTip`):* Araç tipine özgü uç geometrisi (`Fountain`, `Ballpoint`, `Pencil`, `Highlighter`, `Technical`, `Eraser`, `Lasso`, `Ruler`).
       - *Katman 2 (`CollarOrEraserBadge`):* Konik yaka / silgide aktif filtre rozeti.
       - *Katman 3 (`InkColorBand`):* Seçili mürekkep rengini gösteren halka.
       - *Katman 4 (`ShadedBarrel` + `PatternBadge`):* Gölgeli silindirik gövde ve Teknik/Tükenmez kalemlerde canlı çizgi deseni önizlemesi.
  4. **4 Kanallı Silgi Ergonomisi (`EraserPreferences`):**
     - (a) `CustomPenCase` içinde taşınabilir/kaldırılabilir Silgi slotu (`Stroke` / `Precision` / `Lasso`, `autoDeselectAfterUse`, `eraseHighlighterOnly`, `eraseMaskingTapes`, geri alınabilir `Clear Current Layer`), (b) Apple Pencil Double-Tap / Squeeze geçişi (silgi kaldırılmışsa açıklayıcı toast), (c) Tuval içi uzun-basma / basınçlı geçici silgi (`0..100` hassasiyet), (d) 0-ms `ScribbleToErase` (`T-010`).
  5. **Birleşik Yerinde `~300 pt` Araç Popup'ları (`ToolPopoverShell` — 10 Araç):**
     - Ortak kart kabuğu (`300 pt` genişlik, `24 pt` köşe yarıçapı, `48 pt` başlık: `Reset | Title | Advanced`), dikey kapsül sürgüler + `±` ince ayar butonları, canlı **`BrushPreviewCanvas`** (`~250×66 pt`), yeni modal yığmadan yerinde (`in-place` geri oku ile) açılan **`Advanced`** (`Stability` + `Streamline` + 5 kaligrafi his ön ayarı) ve **`Palettes`** alt görünümleri.
  6. **Araç Bazlı İzole Renk Paletleri & Tam Ekran Piksel Damlalığı (`ToolPaletteLibrary`):**
     - Her araç (`Fountain`, `Ballpoint`, `Pencil`, `Highlighter`, `Laser`, `Tape`, `TextBox`, `Template`) kendi bağımsız paletine sahiptir (`ToolPaletteLibrary` sözleşmesi); Sayfalı Kartela ↔ HSV Karesi (`160 pt`) + `360°` Hue + `#HEX` + Geri Al seçicisi, büyüteçli tam ekran **`PixelEyedropperOverlay`** ve adlandırılmış palet içe/dışa aktarımı sunar.
  7. **Katı Apple HIG & Liquid Glass Uyumu:**
     - Gerçek **`1:1 pt`** düzen (`0.84×` ölçek küçültmesi ASLA kullanılmaz!), görsel nokta `20–24 pt` olsa bile tüm etkileşimli hedeflerde **`≥ 44×44 pt`** dokunma alanı (`contentShape(Rectangle())`), Dynamic Type ölçeklemesi ve tek kaynaklı Liquid Glass token'ları (`#047AFF` vurgu, `.ultraThinMaterial` / iOS 26 Glass Effect).

### 2. Kesin Dosya & Modül Haritası

```text
apple/InkForgeApp/
├── Input/
│   ├── PalmRejectionEngine.swift       # 62/72/82 pt eşikleri, isPencilSeen pencere takibi, el-yazısı jest filtresi
│   ├── MultiFingerUndoGestures.swift   # 2-parmak Undo / 3-parmak Redo (TouchType + majorRadius korumalı)
│   ├── PencilProCoordinator.swift      # UIPencilInteractionDelegate (Double-Tap + Squeeze) + UIHoverGestureRecognizer
│   ├── ArcMenuView.swift               # Apple Pencil Pro Squeeze radyal araç/kalınlık/renk yay menüsü
│   ├── HoverPreviewView.swift          # Damla imleç, canlı fırça ucu / eğim / rollAngle / damga önizlemesi
│   ├── DevicePpi.swift                 # hw.machine -> fiziksel PPI tablosu (M4 iPad Pro dahil)
│   └── PhysicalRulerView.swift         # Fiziksel 1:1 cm/inch cetvel + kenar yapışma (STRAIGHT_SNAP)
└── HUD/
    ├── ThemeTokens.swift               # 09_ui_ux_design_system.md tek-kaynak Liquid Glass & #047AFF token'ları
    ├── EditorToolbarHostView.swift     # Float <-> TopSticky 1-tık geçiş yöneticisi (ToolbarLayoutConfig)
    ├── FloatingToolBarView.swift       # Yüzer fonksiyon kapsülü & kenar-yapışan (edge-snapping) dock
    ├── StickyTopFunctionBar.swift      # Sol/Sağ bloklu sabit üst çubuk (leadingToolIds / trailingToolIds)
    ├── ToolbarCustomizationSheet.swift # Araç çubuğu sürükle-sırala, gizle/taşma, solak dağılım & sıfırlama
    ├── CustomPenCaseView.swift         # Hibrit çoklu kalem kutusu + 54pt balon daraltma + min/max korumaları
    ├── PenBarrelView.swift             # 5 katmanlı prosedürel kalem gövdesi & çizgi deseni rozeti
    ├── QuickStripViews.swift           # 3 hızlı kalınlık dairesi + dinamik kaydırılabilir renk şeridi + bağlamsal modlar
    ├── AddToolSheet.swift              # '+' aracı ekleme penceresi (Brush Types / Current / Other Tools)
    ├── ToolPopoverShell.swift          # Ortak ~300pt yerinde (in-place) kart kabuğu + ± ince düğmeler
    ├── ToolPopupContents.swift         # Tüm 10 araç ayar içeriği (Dolma -100..+100, Fosforlu 4 blend, Teknik 5 desen...)
    ├── BrushPreviewCanvas.swift        # Popup içi canlı Rust/Metal fırça önizleme tuvali (~250x66pt)
    ├── ToolAdvancedSettingsView.swift  # Yerinde Stability (tüm kalemler) + Streamline + 5 kaligrafi ön ayarı
    ├── ColorPickerSheet.swift          # Sayfalı Kartela <-> HSV Karesi + 360° Hue + #HEX + Undo
    ├── PaletteManagerView.swift        # Araç bazlı izole paletler (ToolPaletteLibrary), Create/Import/Export
    └── PixelEyedropperOverlay.swift    # Tam ekran büyüteçli (loupe) PDF/görsel/mürekkep piksel damlalığı
```

### 3. Tam Enum / Struct / Class Sözleşmeleri

```swift
import UIKit

public enum PalmRejectionSensitivity: Int, CaseIterable, Codable, Sendable {
    case high   = 0  // majorRadius >= 62.0 pt reddedilir
    case medium = 1  // majorRadius >= 72.0 pt reddedilir (varsayılan)
    case low    = 2  // majorRadius >= 82.0 pt reddedilir

    public var radiusThresholdPt: CGFloat {
        switch self {
        case .high:   return 62.0
        case .medium: return 72.0
        case .low:    return 82.0
        }
    }
}

public enum TouchDecision: Equatable, Sendable {
    case drawStroke
    case scrollOrPan
    case rejectAsPalm
}

@MainActor
public final class PalmRejectionEngine {
    public static let defaultsKey = "inkforge.palmRejection.sensitivity"

    public var sensitivity: PalmRejectionSensitivity = .medium
    public var allowDrawWithFinger: Bool = false
    public private(set) var isPencilSeenInSession: Bool = false
    public private(set) var lastPencilContactTime: CFTimeInterval = 0
    /// Kalem kalktıktan sonraki 350 ms içinde el bileği dokunuşlarını ek koruma ile reddeder
    public static let postPencilCooldownSec: CFTimeInterval = 0.35

    public func classify(_ touch: UITouch, allTouchesCount: Int, now: CFTimeInterval) -> TouchDecision
    public func resetPencilSeenForTesting()
}

public enum PencilDoubleTapAction: Int, Codable, Sendable {
    case switchPenAndEraser = 0
    case switchLastTool     = 1
    case showArcMenu        = 2
    case showColorPalette   = 3
    case ignore             = 4
}

public enum OverArcType: Equatable, Sendable {
    case none
    case widthSlider(minPt: CGFloat, maxPt: CGFloat, currentPt: CGFloat)
    case colorPicker(palette: [UIColor], selectedIndex: Int)
}

/// Apple Pencil Pro Squeeze radyal menü bileşeni (favori kalem slotları + 3 kalınlık + 5 renk + silgi + geri al).
public final class ArcMenuView: UIView {
    public struct ToolSlot {
        public let id: UUID
        public let brushKind: UInt8
        public let iconName: String
        public let tint: UIColor
        public let isSelected: Bool
    }
    public var onSelectSlot: ((UUID) -> Void)?
    public var onSelectQuickThickness: ((Int) -> Void)? // 0..2 (3 ön ayarlı kalınlık)
    public var onWidthChanged: ((CGFloat) -> Void)?
    public var onColorSelected: ((UIColor) -> Void)?
    public var onToggleEraser: (() -> Void)?
    public var onUndo: (() -> Void)?

    /// Sıkma konumunda (safeAreaInsets içinde, >= 44x44pt hit hedefleriyle) yay menüyü açar.
    public func present(
        at pointInContainer: CGPoint,
        in container: UIView,
        slots: [ToolSlot],
        quickColors: [UIColor], // 5 hızlı renk
        overArc: OverArcType
    )
    public func dismiss(animated: Bool)
}

/// 5 katmanlı prosedürel kalem gövdesi SwiftUI bileşeni (min 44x44pt dokunma alanı).
public struct PenBarrelView: View {
    public let slot: PenSlotConfig
    public let isSelected: Bool
    public let orientation: Axis // .horizontal (üst/alt) veya .vertical (sol/sağ dock)
    // Katmanlar: 0=LaserGlowHead, 1=NibTip, 2=CollarOrEraserBadge, 3=InkColorBand, 4=ShadedBarrel+PatternBadge
}

/// Ortak ~300pt yerinde (in-place) araç ayar kartı kabuğu.
public struct ToolPopoverShell<Content: View>: View {
    public static let cardWidthPt: CGFloat = 300.0
    public static let headerHeightPt: CGFloat = 48.0
    public static let minHitTargetPt: CGFloat = 44.0

    public let title: String
    public let showsAdvancedButton: Bool
    public let onReset: (() -> Void)?
    public let content: () -> Content
    // Dahili navigation: .main <-> .advanced <-> .palettes (modal yığmadan geri ok ile yerinde geçiş)
}

public enum HoverCursorStyle: Int, Codable, Sendable {
    case toolTipOutline = 0  // Gerçek fırça çapı + nibAngle/rollAngle elipsi
    case dropletIcon    = 1  // Seçili araç simgeli damla imleç
    case laserDot       = 2  // Kırmızı çekirdekli lazer nokta
    case rainbowRing    = 3  // Animasyonlu gökkuşağı halka
    case stampPreview   = 4  // Dekoratif/dokulu damga önizleme
}

public final class HoverPreviewView: UIView {
    public var cursorStyle: HoverCursorStyle = .toolTipOutline
    public func updateHover(
        location: CGPoint,
        zOffset: CGFloat,      // 0.0 (cam) .. 1.0 (uzak ~12 mm)
        altitudeRad: CGFloat,
        azimuthRad: CGFloat,
        rollAngleRad: CGFloat,
        brushWidthPt: CGFloat,
        zoomScale: CGFloat,
        brushColor: UIColor,
        stampImage: UIImage?
    )
    public func hide()
}

/// Fiziksel 1:1 cetvel için donanım PPI çözümleyicisi.
public enum DevicePpi {
    public enum LookupResult: Sendable {
        case known(ppi: CGFloat)
        case unknownFallback(ppi: CGFloat, machineId: String) // Varsayılan 264.0 pt-uyumlu iPad PPI
    }
    public static func current() -> LookupResult
    /// 1 fiziksel santimetre kaç UIKit ekran noktasına (pt) eşittir?
    public static func pointsPerCentimeter(screenScale: CGFloat) -> CGFloat
    /// 1 fiziksel inç kaç UIKit ekran noktasına eşittir?
    public static func pointsPerInch(screenScale: CGFloat) -> CGFloat
}
```

### 4. Adım Adım Algoritma, Sabitler & Uç Durumlar

1. **Avuç İçi Reddi Karar Ağacı (`PalmRejectionEngine.classify`):**
   1. Eğer `touch.type == .pencil`: `isPencilSeenInSession = true`, `lastPencilContactTime = now` → daima `.drawStroke`.
   2. Eğer `touch.majorRadius >= sensitivity.radiusThresholdPt` (`62 / 72 / 82 pt`): anında `.rejectAsPalm` (tüm parmak/jest işlemleri reddedilir).
   3. Eğer `allTouchesCount >= 2`: `.scrollOrPan` (veya 2/3-parmak tap adayı).
   4. Eğer `isPencilSeenInSession && !allowDrawWithFinger`:
      - `(now - lastPencilContactTime) < 0.35`: `.rejectAsPalm` (kalem kalktıktan hemen sonraki bilek sürtünmesini yok eder).
      - Aksi halde: `.scrollOrPan` (tek parmakla sayfa kaydırma).
   5. Eğer `!isPencilSeenInSession || allowDrawWithFinger`: `.drawStroke`.
2. **İki Parmak Undo / Üç Parmak Redo (`MultiFingerUndoGestures`):**
   - Her iki `UITapGestureRecognizer` için `allowedTouchTypes = [NSNumber(value: UITouch.TouchType.direct.rawValue)]` (yalnızca parmak, Apple Pencil tetiklemez!).
   - `gestureRecognizer(_:shouldReceive touch:)`: `touch.majorRadius < palmRejection.sensitivity.radiusThresholdPt` şartı zorunlu — böylece avuç içi 2 temas noktası oluşturduğunda yanlışlıkla `Undo` çalışmaz!
   - Maksimum dokunma süresi `<= 0.25 s`, maksimum kayma `<= 14 pt`.
3. **Apple Pencil Pro Squeeze & `ArcMenuView`:**
   - `pencilInteraction(_:didReceiveSqueeze squeeze:)`:
     - `.ended` fazında (`squeeze.hoverPose?.location(in: containerView)` varsa orada, yoksa son kalem konumunda) `ArcMenuView` açılır.
     - Kenar kelepçelemesi: Merkez koordinat `safeAreaInsets` + `menuRadius (118 pt)` içine çekilir ki menü ekran dışına taşmasın.
     - Kullanıcı yay üzerinde kalınlık (`ArcSliderView`, logaritmik `0.5 pt..60 pt`) veya renk (`colorPicker`) seçtiğinde hafif `UISelectionFeedbackGenerator` haptik geri bildirimi verilir.
4. **`HoverPreviewView` & `rollAngle` Gölgelendirme:**
   - `UIHoverGestureRecognizer` (iPadOS 16.4+ `altitudeAngle`, `azimuthAngle`, `zOffset`; iPadOS 17.5+ `rollAngle`).
   - Kaligrafi (`broadEdge`) veya eğimli kurşun kalemde önizleme halkası gerçek `(brushWidthPt * zoomScale)` genişliğinde ve `(nibAngle + rollAngle)` açısında elips/dikdörtgen olarak döner; `zOffset` büyüdükçe imleç hafifçe saydamlaşır (`alpha = 1.0 - 0.55 * zOffset`) ve kalem gölgesi `azimuthAngle` yönünde kaydırılır.
5. **Fiziksel 1:1 Cetvel (`DevicePpi` + `PhysicalRulerView`):**
   - `sysctlbyname("hw.machine")` ile model okunur:
     - `iPad16,3..6` (M4 iPad Pro 11"/13"), `iPad14,3..11` (M2 Pro/Air), `iPad13,*` → `264.0 PPI`.
     - `iPad14,1..2`, `iPad16,1..2` (iPad mini 6/7) → `326.0 PPI`.
     - `iPhone15..17,*` (OLED ProMotion) → `460.0 PPI`.
   - `pointsPerInch = ppi / screenScale` (`264 / 2.0 = 132.0 pt/inç`), `pointsPerCm = pointsPerInch / 2.54` (`51.9685 pt/cm`).
   - Kullanıcı cetvel kenarına `<= 12 pt` yakınlıktan çizdiğinde Swift tarafında koordinat cetvelin doğrusuna dik izdüşümlenir ve aktif `BrushConfigC.flags |= 1` (`STRAIGHT_SNAP`) ile Rust şerit motoruna düz çizgi modu bildirilir!

6. **Tüm 10 Araç Popup Matrisi (`ToolPopoverShell` `300 pt` Kart) & Bağlamsal Şerit:**
   Her aracın popup'ı `~300 pt` genişlik, `24 pt` köşe yarıçapı, dikey kapsül sürgü + `±` (`44×44 pt` hit slop) ve yerinde `Palettes` / `Advanced` geçişi kullanır:

   | # | Araç (`BrushKind` / Mod) | Başlık & `Advanced` | Kalınlık & Özel Sürgüler | Özel Anahtar / Mod Seçici |
   |---|---|---|---|---|
   | 1 | **Dolma Kalem** (`Fountain`) | `Reset \| Dolma Kalem \| Advanced` | `10..3000` logaritmik + Saydamlık `10..100` + Basınç `0..100` + **Bipolar Uç (`-100..+100`)** | Canlı `BrushPreviewCanvas` (`250×66 pt`), `Handwriting Prediction`, 5 kaligrafi his ön ayarı |
   | 2 | **Tükenmez** (`Ballpoint`) | `Reset \| Tükenmez \| Advanced` | `1..150` + Saydamlık `10..100` | `Solid / Dotted / Dashed` (`LINE_PATTERN`), `Handwriting Prediction` |
   | 3 | **Kurşun Kalem** (`GraphitePencil`) | `Reset \| Kurşun Kalem` | `10..150` + Saydamlık `10..100` + Basınç `0..100` | Eğim-gölgeleme + 3-turlu LCG doku önizlemesi |
   | 4 | **Fosforlu** (`Highlighter`) | `Reset \| Fosforlu \| Advanced` | `1..300` + Saydamlık `0..100` | `Draw in Straight Line` (`STRAIGHT_SNAP`), `Solid/Dotted/Dashed`, **4 Blend (`Auto/Normal/Multiply/Screen`)** |
   | 5 | **Maskeleme Bandı** (`MaskingTape`) | `Reset \| Maskeleme Bandı` | Bant kalınlığı sürgüsü + `±` | 3 Mod (`Freehand / Line / Rect` `TAPE_MODE`), prosedürel doku/renk karuseli, **`All Hidden / All Display`** |
   | 6 | **Teknik / Alt Çizgi** (`TechnicalUnderline`) | `Reset \| Teknik Kalem` | `1..150` + Saydamlık `10..100` + **2 Dinamik Parametrik Sürgü** (`pattern_amplitude` / `pattern_spacing`) | **5 Desen** (`Single/Dashed/Wave/ZigZag/Double`), **`Horizontal Lock`** (`HORIZONTAL_LOCK`) |
   | 7 | **Kaligrafi / Suluboya** (`ItalicCalligraphy` / `Watercolor`) | `Reset \| Kaligrafi/Suluboya` | `1..300` + Saydamlık + `CellOpacity` | 5 rotasyon modu (`Fixed/Random/Ahead/Period/Fluid`), `rollAngle` canlı uç açısı |
   | 8 | **Lazer İşaretçi** (`LaserPointer`) | `Lazer İşaretçi` | `1..150` + **Süre Sürgüsü (`0.5 s – 5.0 s`)** | `Dot` vs `Tail` (`LASER_TAIL`, bit 10) — belgeye asla kaydedilmez |
   | 9 | **Silgi** (`Eraser`) | `Reset \| Silgi` | `0..600` + Hassasiyet `0..100` (`Lasso` seçiliyken gizlenir) | 3 Mod (`Stroke/Precision/Lasso`), `Auto deselect`, `Highlighter Only`, `Erase Tapes`, `Pressure/Long-Press`, **`Clear Current Layer`** |
   | 10 | **Kement** (`Lasso`) | `Reset \| Kement` | Yok | 2 Geometri (`Freehand / Boxed`) + **5 Nesne Filtresi (`LassoFilterMask`)**: `Handwriting`, `Highlighter`, `Images`, `TextBoxes`, `MaskingTapes` |

7. **Çift Araç Çubuğu (`Float` vs `TopSticky`) & Kalem Kutusu Kenar-Yapışma Kuralları:**
   - **Floating (`ToolbarStyle.floating`):** `FloatingPenCaseView` sürüklenip ekranın 4 kenarından birine (`<= 72 pt`) yaklaştığında dikey (sol/sağ) veya yatay (üst/alt) kenara `0.5 pt` ayırıcıyla yapışır; tek dokunuşla `54×54 pt` balona daralır. Sağ ucunda isteğe bağlı açılır/kapanır **3 kalınlık + 5 renk** kompakt uzantı kapsülü bulunur.
   - **Top/Sticky (`ToolbarStyle.topSticky`):** `StickyTopFunctionBar` sol ve sağ araç bloklarını (`ToolbarLayoutConfig`) barındırır; altındaki `DockedPenCaseBar` sağında bağlamsal `QuickStripViews` şeridini gösterir (kalemlerde 3 kalınlık + çizgi deseni + dinamik kaydırılabilir hızlı renkler; silgi/bant/kement seçiliyken doğrudan mod düğmeleri).
   - **44×44 pt HIG Kuralı:** Görsel renk dairesi `22 pt`, kalınlık dairesi `22 pt`, sekme yüksekliği `36 pt` olsa dahi her tıklanabilir eleman `.frame(minWidth: 44, minHeight: 44)` veya `contentShape(Rectangle().inset(by: -11))` ile minimum **`44×44 pt`** dokunma alanına genişletilir.

### 5. Test Planı & Kabul Kriterleri
- **Birim Testleri:**
  1. `testPalmRejectionThresholds`: `sensitivity = .high` iken `majorRadius = 62.0` → `.rejectAsPalm`, `61.9` → `.drawStroke` (kalem görülmemişse); `.medium` (`72.0`) ve `.low` (`82.0`) doğrulanır.
  2. `testPencilSeenLocksSingleFingerDrawing`: İlk `.pencil` sonrası tek parmak (`radius = 20`) `.scrollOrPan` döner; `allowDrawWithFinger = true` yapılınca `.drawStroke` döner.
  3. `testPostPencilCooldownRejectsWristDrop`: Kalem kalkışından `200 ms` sonra gelen parmak dokunuşu `.rejectAsPalm`, `400 ms` sonra gelen `.scrollOrPan` döner.
  4. `testDevicePpiPhysicalCentimeterMath`: `264 PPI`, `@2x` ekranda `10 cm == 519.685 pt ± 0.05 pt`; `326 PPI`, `@2x` iPad mini'de `10 cm == 641.732 pt ± 0.05 pt`.
  5. `testArcMenuClampsInsideSafeArea`: `(5, 5)` köşesinde squeeze tetiklendiğinde `ArcMenuView.frame` tamamen `safeAreaLayoutGuide` içinde kalır ve her slot hit-target `>= 44×44 pt` olur.
  6. `testPenCaseMinOneGuardAndDualToolbarSwitch`: Son kalem silinmeye çalışıldığında `CustomPenCase` reddeder; `Float <-> TopSticky` geçişi aktif kalem slotunu ve araç sırasını `ToolbarLayoutConfig` içinde korur.
  7. `testToolIsolatedPalettesAndAll10Popups`: `Fountain` paletine eklenen rengin `Highlighter` paletini değiştirmediği ve `LassoFilterMask` 5 anahtarının bağımsız çalıştığı doğrulanır.

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** `UITouch.force` üzerinde Objective-C method swizzling yapma (`CollaNote` eski PencilKit borcu) — kendi `InkTouchView` katmanında basınç hassasiyeti basit bir `Bool` bayrakla Rust'a aktarılır.
- **YAPMA:** İki parmak `Undo` jestini `majorRadius` denetimi olmadan bağlama — avuç içi ekrana iki noktadan temas edince notu silmeye başlar!
- **YAPMA:** `UIHoverGestureRecognizer`'ı iPadOS 16 altı veya hover donanımı olmayan iPad'lerde korumasız `zOffset`/`rollAngle` okuyarak çökertme (`#available` + `responds(to:)` kullan).

---

## `T-021`: 4 Viewport/Kaydırma Modu, Sonsuz Tuval (`SketchLocator`), Okuma/Odak Modu, 1-Tık Görünüm & Göz Koruma Popover'ı, `ExtendPage` & `ZoomLock`

### 1. Görev Özeti & Kapsam
Freenotes üç ayrı kaydırma modu için üç ayrı alt-kapsayıcı sarmalayıcısı kullandığı için jest çakışması ve mod değişiminde GPU bağlamı kaybı riski doğurur; ayrıca Global Gece Modu ile tuval içi koyu kağıt modunu ayrı ekranlara ayırıp 6–7 dokunuşluk sürtünme yaratır. Biz tüm **4 görünüm modunu tek bir matematiksel `PageLayoutEngine` + tek bir `ViewportCamera2D` + tek bir Metal/ScrollView ev sahibi** üzerinden yönetip, üstüne tek dokunuşlu **Birleşik Görünüm & Göz Koruma Popover'ı** ve **Okuma/Odak Modu** ekliyoruz!
- **Kapsam:**
  1. **4 Görünüm Modu (`ViewportMode`):**
     - `verticalContinuous`: Dikey sürekli sayfa akışı (`pageGapPt = 16 pt`).
     - `horizontalContinuous`: Yatay sürekli sayfa akışı (RTL uyumlu).
     - `singlePage(pageCurl3D: Bool)`: Sayfa-sayfa geçiş + opsiyonel **3D fiziksel sayfa çevirme okuyucu modu** (`NoteBookLeaf` Metal shader'ı: çift yüzlü doku + Lambertian ışık + yükseklik gölgesi + `fwidth` kenar AA).
     - `infiniteCanvas`: Sınırsız sanal koordinat uzayı (`[-1_000_000, +1_000_000] pt`), 512×512 sanal karo indeksi, çift tıkla orijine sıfırlama ve **`SketchLocatorPopover`** (`Latest Region`, `Earliest Region`, `Previous Region`, `Next Region` — sonsuz tuvalde kaybolmayı önleyen bölge atlama aracı).
  2. **Okuma / Odak Modu (`ReadingFocusController`):** Tüm fonksiyon çubuklarını ve `CustomPenCase` dokunuşlarını gizler; üst ortada yalnızca **`"Okuma Modundan Çık"`** hapını (`44 pt` hit hedefli kompakt kapsül) bırakarak %100 dikkatsiz okuma ve PDF inceleme alanı açar.
  3. **Tek-Tık Birleşik Editör Görünüm & Göz Koruma Popover'ı (`AppearanceEyeCarePopover` — `AppearanceEyeCareConfig`):**
     - Üst araç çubuğundan tek dokunuşla açılır: **Tema (`System` / `Light` / `Dark`)** + bağımsız **`Smart Dark Paper`** anahtarı (`T-016` 0-CPU OKLab mürekkep/kağıt ters çevirme shader'ını doğrudan sürer) + sürekli **Kağıt Sıcaklığı Sürgüsü (`Pure White #FFFFFF ↔ Warm Cream #FFFEEA`)** + **`Export with Original Light Paper`** anahtarı (karanlık modda çalışırken bile dışa aktarımda orijinal açık kağıt korunur!).
  4. **Sayfa Kenar Boşluğu Genişletme (`ExtendPageConfig`):** Mevcut PDF veya şablon sayfalarının Sol / Sağ / İki Yön / Üst / Alt kenarlarına **tahribatsız** ekstra not alma alanı ekleme (kendi prosedürel şablonu, çizgi/kağıt rengi ve kapsamı: bu sayfa / tüm sayfalar; kapak sayfası koruması).
  5. **Çek-ve-Sayfa-Ekle (`PullToAddPageController`):** Son sayfanın sınır ötesinde yaylı çekme göstergesi (`CircularProgressView` `0.0 → 1.0`, `70×70 pt`, `2 pt` halka, eşikte `UIImpactFeedbackGenerator(.medium)` haptik tık) — bırakınca önceki şablonla veya varsayılan şablonla yeni sayfa ekler.
  6. **Zoom Kilidi, Sayfa Göstergesi & Bağlantı Geri Dönüşü (`ZoomLockView` & `PageIndicatorView`):** Canlı `%` göstergesi, tek dokunuşlu kilit (pinch-zoom'u engeller, pan serbest kalır), hazır ön ayarlar (`Fit Width`, `Fit Page`, `100%`, `150%`, `200%`, `300%`), `strokeScaleWithCanvas` anahtarı, sağ-üst `< 3/24 >` `PageIndicatorView` ve PDF içi köprüye atladıktan sonra tek tıkla geri döndüren **`LinkReturnBreadcrumb`** hapı.

### 2. Kesin Dosya & Modül Haritası

```text
apple/InkForgeApp/
├── Canvas/
│   ├── ViewportCamera2D.swift          # Pan, zoom, min/max zoom, ZoomLock, animated zoom presets
│   ├── PageLayoutEngine.swift          # 4 modun 2B dünya koordinatı yerleştirmesi & görünür sayfa sorgusu
│   ├── InfiniteCanvasTileGrid.swift    # Sonsuz tuval sanal karo koordinatörü + orijin sıfırlama + bölge indeksi
│   ├── ExtendPageEditorView.swift      # Tahribatsız kenar boşluğu sürükleme kolu + şablon/renk seçici
│   ├── PullToAddPageIndicator.swift    # Yaylı overscroll dairesel ilerleme halkası (dikey & yatay)
│   └── NoteBookLeaf3DPass.swift        # Opsiyonel 3D fiziksel sayfa çevirme Metal geçişi
└── HUD/
    ├── ZoomLockView.swift              # Canlı "%100" hapı + kilit ikonu + ön ayar pop-over menüsü
    ├── PageIndicatorView.swift         # Sağ-üst "< 3/24 >" sayacı + PDF bağlantı geri dönüş hapı
    ├── SketchLocatorPopover.swift      # Sonsuz tuval Latest/Earliest/Prev/Next bölge atlama menüsü
    ├── ReadingFocusController.swift    # Okuma/Odak modu durum yöneticisi & "Okuma Modundan Çık" hapı
    └── AppearanceEyeCarePopover.swift  # 1-tık System/Light/Dark + Smart Dark Paper + Kağıt Sıcaklığı sürgüsü
```

### 3. Tam Struct / Enum / Class Sözleşmeleri

```swift
import CoreGraphics
import UIKit

public enum ViewportMode: Equatable, Codable, Sendable {
    case verticalContinuous
    case horizontalContinuous
    case singlePage(use3DPageCurl: Bool)
    case infiniteCanvas
}

public struct ExtendPageMargins: Equatable, Codable, Sendable {
    public var leftPt: CGFloat = 0
    public var rightPt: CGFloat = 0
    public var topPt: CGFloat = 0
    public var bottomPt: CGFloat = 0
    public var marginTemplateKind: UInt32 = 1   // 0=Plain, 1=Ruled, 2=Grid, 3=Dot
    public var marginPaperColorRGBA: UInt32 = 0xFFFF_FFFF
    public var marginLineColorRGBA: UInt32  = 0xFFDC_E1E8
    public var applyToAllPages: Bool = false

    public var isExtended: Bool { leftPt > 0 || rightPt > 0 || topPt > 0 || bottomPt > 0 }
}

public struct PageWorldRect: Equatable, Sendable {
    public let pageIndex: Int
    public let pageId: UUID
    public let contentRect: CGRect       // Orijinal PDF / kağıt dikdörtgeni (dünya uzayı)
    public let extendedRect: CGRect      // ExtendPageMargins dahil toplam yazılabilir alan
}

public enum ZoomPreset: Equatable, Sendable {
    case fitWidth
    case fitPage
    case percent(CGFloat) // 1.0, 1.5, 2.0, 3.0
}

@MainActor
public final class ViewportCamera2D {
    public var mode: ViewportMode = .verticalContinuous
    public var panOffsetWorld: CGPoint = .zero
    public var zoomScale: CGFloat = 1.0
    public var minZoomScale: CGFloat = 0.25
    public var maxZoomScale: CGFloat = 8.0      // %800 yakınlaştırma
    public var isZoomLocked: Bool = false
    public var strokeScaleWithCanvas: Bool = false

    /// Sayfa uzayı <-> Ekran noktası dönüşümleri (64-bit CGFloat, Metal'e 32-bit float4x4)
    public func viewProjectionMatrix(forViewportSizePt size: CGSize) -> simd_float4x4
    public func inverseViewProjectionMatrix(forViewportSizePt size: CGSize) -> simd_float4x4
    public func applyPinch(scaleDelta: CGFloat, anchorInView: CGPoint) // isZoomLocked ise no-op!
    public func animate(to preset: ZoomPreset, pageRect: CGRect, viewportSize: CGSize)
}

public final class PageLayoutEngine {
    public var pageGapPt: CGFloat = 16.0
    public var isRightToLeft: Bool = false

    /// O(N) yerleşim üretir (N <= 10.000 sayfa için < 0.2 ms)
    public func computeLayout(
        pages: [(id: UUID, baseSizePt: CGSize, margins: ExtendPageMargins)],
        mode: ViewportMode
    ) -> [PageWorldRect]

    /// Görünür görünüm alanı (visibleWorldRect) ile kesişen sayfaları ikili arama ile O(log N + k) döner
    public func visiblePages(in visibleWorldRect: CGRect, layout: [PageWorldRect], prefetchMarginPages: Int = 1) -> [PageWorldRect]
}
```

### 4. Adım Adım Algoritma, Sabitler & Uç Durumlar

1. **Mod Değişiminde Sıfır Bağlam Kaybı:**
   - Kullanıcı Dikey Sürekli'den Yatay Sürekli'ye veya Tek Sayfa'ya geçtiğinde, mevcut aktif sayfanın merkez noktası kaydedilir, `PageLayoutEngine.computeLayout` yeniden hesaplanır ve `ViewportCamera2D.panOffsetWorld` aynı sayfayı ekranın merkezinde tutacak şekilde güncellenir — Metal `MTLDevice`, `TripleBufferRing` ve önbellekler asla yeniden oluşturulmaz!
2. **Tahribatsız `ExtendPageMargins` Koordinat Sistemi:**
   - Orijinal PDF / kağıt sol-üst köşesi daima `(0, 0)` olarak kalır!
   - Sol genişletme `leftPt > 0` eklendiğinde yeni yazılabilir X aralığı `[-leftPt, baseWidth + rightPt]` olur. **Kritik Kazanım:** Orijinal PDF üzerine daha önce alınmış tüm el yazısı vuruşlarının `(x, y)` koordinatları **tek bir piksel bile kaymaz**, PDF bağlantıları (`CGPDFDictionary`) ve metin seçimi bozulmaz!
   - Genişletilmiş kenar boşlukları `fragment_procedural_paper` ile kendi şablonu ve renkleriyle çizilir; kapak sayfasında (`pageIndex == 0 && doc.hasCover`) genişletme iptali/çakışması `coverGuard` ile korunur.
3. **Pull-to-Add-Page (`PullToAddPageIndicator`):**
   - `triggerDistancePt = 92.0 pt`.
   - Overscroll miktarı `overscrollPt = max(0, scrollOffset - maxContentOffset)`.
   - `progress = min(1.0, overscrollPt / triggerDistancePt)` (`CircularProgressView` yayı `0..2π * progress`).
   - `progress` ilk kez `1.0` eşiğini geçtiğinde `UIImpactFeedbackGenerator(style: .medium).impactOccurred()` tetiklenir ve ok/etiket *"Bırakarak yeni sayfa ekle"* durumuna geçer; kullanıcı parmağını bıraktığında `InsertPageCommand` yürütülür ve yeni sayfaya yumuşak kaydırılır.
   - `singlePage` ve `infiniteCanvas` modlarında `PullToAddPage` devre dışıdır (`infiniteCanvas` zaten sınırsızdır).
4. **Zoom Lock & `%300` Önerilen Yazım Ön Ayarı:**
   - `ZoomLockView`, yakınlaştırma değiştiğinde görünür (`fade-in 150 ms`), `isZoomLocked == false` ise `2.5 s` hareketsizlikte gizlenir; `isZoomLocked == true` iken kilit ikonu görünür kalır ve `applyPinch` çağrılarını yoksayar.
   - `strokeScaleWithCanvas == true` iken `BrushConfigC.base_width` Rust'a `userWidthPt / zoomScale` olarak aktarılır (yakınlaştırılmış küçük PDF kenar notları için ekran-sabit ince uç).
5. **Sonsuz Tuval (`infiniteCanvas`) & `SketchLocatorPopover`:**
   - Çizimler sanal `512 × 512 pt` karo anahtarlarına (`struct TileKey { let tx: Int32; let ty: Int32 }`) bölünür; yalnızca görünür `TileKey`'ler çizilir.
   - Kullanıcı boş alanda kaybolursa yüzen `Reset View` hapına tek dokunuş `%100` yakınlaştırmaya, çift dokunuş `(0, 0)` başlangıç konumuna döner; `SketchLocatorPopover` (`Latest`, `Earliest`, `Previous`, `Next Region`) kümelenmiş bölgeler arasında anında zıplar.
6. **Okuma/Odak Modu & 1-Tık Birleşik Görünüm/Göz Koruma Popover'ı (`AppearanceEyeCareConfig`):**
   - `ReadingFocusController.isActive = true` olduğunda tüm araç çubukları ve `CustomPenCase` gizlenir; üstte `≥ 44 pt` hit hedefli `"Okuma Modundan Çık"` hapı kalır.
   - `AppearanceEyeCarePopover` tek kartta `System / Light / Dark`, `smartDarkPaperEnabled` (`T-016` OKLab ters çevirme), sürekli **Kağıt Sıcaklığı Sürgüsü (`0.0 = #FFFFFF ↔ 1.0 = #FFFEEA`)** ve `exportWithOriginalLightPaper` anahtarını yönetir.

### 5. Test Planı & Kabul Kriterleri
- **Birim Testleri:**
  1. `testExtendMarginsPreserveOriginalPdfCoordinates`: Sol marj `200 pt` eklendiğinde orijinal sayfa üzerindeki `(50, 100)` vuruşu hâlâ `(50, 100)` noktasındadır; `extendedRect.minX == -200`.
  2. `testZoomLockBlocksPinchAllowsPan`: `isZoomLocked = true` iken `applyPinch(scaleDelta: 2.0)` sonrası `zoomScale` değişmez; `panOffsetWorld` güncellenir.
  3. `testPageLayoutBinarySearchMatchesBruteForce`: 1.000 sayfalık belgede dikey ve yatay modda `visiblePages()` çıktısı kaba-kuvvet kesişimle %100 aynıdır ve `< 50 µs` sürer.
  4. `testPullToAddTriggersOnlyAtFullThreshold`: `overscroll = 80 pt` (`progress = 0.87`) bırakıldığında sayfa eklenmez; `overscroll = 96 pt` (`progress = 1.0`) bırakıldığında tam 1 sayfa eklenir.
  5. `testUnifiedAppearancePopoverAndReadingMode`: `AppearanceEyeCareConfig` üzerinden `smartDarkPaperEnabled` + sıcaklık sürgüsü değişimi `T-016` shader uniform'larını anında günceller; `ReadingFocusController` aktifken yalnızca `"Okuma Modundan Çık"` hapı görünür.

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** Dikey/Yatay/Tek-Sayfa modları için 3 ayrı `UIViewController` / `UIPageViewController` yaratıp mod geçişinde Metal yüzeylerini yıkıp yeniden kurma.
- **YAPMA:** Sol marj genişletmesinde mevcut tüm vuruşların `x` değerlerini `+leftPt` kaydırarak veriyi kirletme — negatif koordinatlı tahribatsız `extendedRect` kullan.
- **YAPMA:** Sayfa döndürmede (`90°/180°/270°`) yalnızca arka plan şablonunu döndürüp el yazısını sabit bırakma (Freenotes'un kullanıcı şikayeti üreten hatası!); dönüşüm sayfanın tüm katmanlarına atomik uygulanmalıdır.

---

## `T-022`: Çoklu Katman Kompozitörü ve Katman Yönetimi Arayüzü

### 1. Görev Özeti & Kapsam
Profesyonel not alma ve teknik çizimde kullanıcılar PDF üzerine çözümlerini ayrı bir katmanda yazıp sınav öncesi tek tıkla gizlemek, çalışma kâğıdı katmanları oluşturmak veya katmanları kilitlemek ister.
- **Dersler (Freenotes Çoklu Katman Mimarisi — Bölüm 02.7):**
  - Ana katman (`Layer 1`) silinemez.
  - **Tam 12 katman işlemi** geri alınabilir (`Undo/Redo` Command Pattern): `Add`, `Insert`, `Remove`, `Rename`, `Reorder (Move)`, `ToggleVisibility`, `SetOpacity`, `ToggleLock`, `Duplicate`, **`ClearCurrentLayer` (`ClearPage` / `ClearAllPages` — Silgi popup'ındaki "Aktif Katmanı Temizle" eylemi doğrudan buna bağlanır!)**, `MergeDown`, `MoveSelectionToLayer`, `SwitchActiveLayer`.
  - **Hızlı Katman Görünürlük Filtresi (`LayerVisibilityFilterPopover`):** Araç çubuğu veya yan panelden tek dokunuşla açılan kompakt filtre menüsü; katman göz anahtarları ve tek tıkla `"Tümünü Geri Yükle"` (`restoreAllVisibility`) içerir.
  - **Freenotes'un İki Zayıflığını Aşma:**
    1. Freenotes'ta `Merge Layers` resim/metin eklerini her zaman el yazısının altına düşürüyordu → Biz her öğeye (vuruş, resim, metin kutusu, çıkartma, bant) katman içinde monoton `zIndex: u64` vererek birleştirmede görsel Z-sırasını **%100 koruyoruz**!
    2. Freenotes `GL_MAX_TEXTURE_IMAGE_UNITS` sınırı nedeniyle eşzamanlı görünür katman sayısını sert biçimde kısıtlıyordu → Biz Metal'de **2 adet ping-pong offscreen `MTLTexture`** ile alttan üste sıralı kompozisyon yaparak donanım texture-unit sınırına takılmadan sınırsız görünür katmanı sabit bellek bütçesinde birleştiriyoruz!

### 2. Kesin Dosya & Modül Haritası

```text
apple/InkForgeApp/
├── Canvas/
│   ├── LayerStackManager.swift         # Katman listesi durumu, 12 Undo/Redo komutu (Clear Current Layer dahil), aktif katman koruması
│   ├── PingPongLayerCompositor.swift   # 2 ping-pong MTLTexture ile sınırsız görünür katman GPU birleştirici
│   └── LayerThumbnailGenerator.swift   # 60x60 pt @2x (120x120 px) asenkron katman önizleme üreticisi
└── HUD/
    ├── LayerPanelView.swift            # SwiftUI yüzen/docked katman yöneticisi (sürükle-sırala, opaklık, göz, kilit, Clear Layer)
    └── LayerVisibilityFilterPopover.swift # Tek tık hızlı görünürlük göz filtreleri & "Tümünü Geri Yükle"
```

### 3. Tam Veri Modeli & Protocol Sözleşmeleri

```swift
import Foundation
import Metal
import SwiftUI

public enum LayerKind: UInt8, Codable, Sendable {
    case pdfOrPaperBase = 0  // Z=0 sabit alt katman (silinemez, üzerine doğrudan mürekkep yazılmaz)
    case inkAndObjects  = 1  // Kullanıcı katmanı (vuruş + ekler ortak zIndex ile)
}

public struct CanvasLayerModel: Identifiable, Equatable, Codable, Sendable {
    public let id: UUID
    public var numericId: UInt32          // Rust FFI layer_id eşlemesi
    public var name: String               // Varsayılan "Layer 1", "Layer 2"...
    public var kind: LayerKind
    public var isMainLayer: Bool          // true -> silinemez rozeti
    public var isVisible: Bool            // false -> GPU FBO/doku tahliye edilir, çizim atlanır
    public var isLocked: Bool             // true -> yazma/silme/kement engellenir
    public var opacity: Float             // 0.0 ... 1.0 (varsayılan 1.0)
    public var blendMode: UInt8           // 0=Normal (SourceOver), 1=Multiply
    public var orderKey: String           // LexoRank kesirli sıralama anahtarı (CRDT uyumlu!)
}

/// 11+ geri alınabilir katman komutu (Dev B'nin Rust Undo/Redo Arena'sına bağlanır).
public enum LayerCommand: Sendable {
    case add(layer: CanvasLayerModel, atIndex: Int)
    case remove(layerId: UUID)
    case rename(layerId: UUID, oldName: String, newName: String)
    case reorder(layerId: UUID, fromIndex: Int, toIndex: Int)
    case setVisibility(layerId: UUID, isVisible: Bool)
    case setOpacity(layerId: UUID, oldOpacity: Float, newOpacity: Float)
    case setLocked(layerId: UUID, isLocked: Bool)
    case duplicate(sourceLayerId: UUID, duplicatedLayer: CanvasLayerModel)
    case mergeDown(topLayerId: UUID, bottomLayerId: UUID)
    case clear(layerId: UUID, scopeAllPages: Bool)
    case moveSelectionToLayer(itemIds: [UUID], fromLayerId: UUID, toLayerId: UUID)
    case switchActiveLayer(fromLayerId: UUID, toLayerId: UUID)
}

@MainActor
public protocol LayerCompositorProtocol {
    /// Alttan üste tüm görünür katmanları 2 ping-pong MTLTexture üzerinde birleştirir.
    func compositeVisibleLayers(
        layers: [CanvasLayerModel],
        layerTextures: [UUID: MTLTexture],
        activeStrokeLayerId: UUID?,
        activeStrokeTexture: MTLTexture?,
        targetTexture: MTLTexture,
        commandBuffer: MTLCommandBuffer
    )
}
```

### 4. Adım Adım Algoritma, Sabitler & Uç Durumlar

1. **Ping-Pong GPU Kompozitör Algoritması (`PingPongLayerCompositor`):**
   - Yalnızca görünür (`isVisible == true && opacity > 0.004`) katmanlar Z-sırasıyla filtrelenir.
   - `visibleLayers.count <= 2` ve aktif katman dışında efekt yoksa ping-pong kullanılmadan doğrudan `fragment_dual_compositor` ile hedefe çizilir (sıfır ekstra geçiş!).
   - `visibleLayers.count > 2` için iki adet `.storageModePrivate` `MTLTexture` (`ping`, `pong`) dönüşümlü okunup yazılır:
     - `for layer in visibleLayers`: `src = readTex`, `dst = writeTex`; katman opaklığı `layer.opacity` uniform ile çarpılarak `SourceOver` / `Multiply` birleştirilir; eğer `layer.id == activeStrokeLayerId` ise aynı geçişte `texActiveStroke` da birleştirilir; `swap(&readTex, &writeTex)`.
   - Gizli yapılan (`isVisible = false`) her katmanın önbelleklenmiş Metal dokusu anında serbest bırakılır (`MemoryCensus` güncellenir).
2. **Aktif Katman Koruma Kuralları:**
   - Kullanıcı gizli bir katmana yazmaya kalkarsa çizim engellenir ve müdahalesiz üst bildirim (*toast*) gösterilir: *"Aktif katman gizli — yazmak için görünür yapın veya başka katman seçin."* (Tek tıkla *"Görünür Yap"* aksiyonu ile).
   - Kilitli bir katmana (`isLocked == true`) yazma veya silme girişiminde kısa kilit sallanma animasyonu + toast gösterilir.
   - Tüm katmanlar gizlenirse *"Tüm katmanlar gizli"* bilgi hapı gösterilir.
   - Ana katman (`isMainLayer == true`) silme düğmesi pasiftir ve `LayerCommand.remove` motor düzeyinde reddedilir.
3. **Z-Sırası Koruyucu `MergeDown`:**
   - Üst katmandaki tüm öğeler (vuruş + resim + metin kutusu) alt katmana aktarılırken `mergedZ = bottomMaxZ + 1 + relativeTopOrder` atanır → üst katmandaki bir resim alt katmandaki el yazısının **üstünde** kalmaya devam eder (Freenotes'taki *"resimler hep alta düşer"* sorunu tamamen çözülür!).
4. **Arama Sonucu Gizli Katman Entegrasyonu:**
   - El yazısı/metin araması `isVisible == false` bir katmanda eşleşme bulursa kullanıcıya *"Sonuç gizli katmanda: `<Katman Adı>`"* rozeti + tek tıkla **"Katmanı Göster"** düğmesi sunulur.

### 5. Test Planı & Kabul Kriterleri
- **Birim Testleri:**
  1. `testMainLayerCannotBeDeleted`: `isMainLayer == true` katmanda `remove` hata döner, katman listesi değişmez.
  2. `testAll12LayerCommandsRoundtripUndoRedo`: `ClearCurrentLayer` (`LayerCommand.clear`) dahil 12 komutun her biri uygulanıp `undo` + `redo` yapıldığında katman listesi, öğe `zIndex` değerleri ve aktif katman ID'si bit-birebir eski haline döner; `LayerVisibilityFilterPopover` `"Tümünü Geri Yükle"` tüm gözleri açar.
  3. `testMergeDownPreservesMixedAttachmentZOrder`: Alt katmanda vuruş (`z=1`), üst katmanda resim (`z=1`) + vuruş (`z=2`) birleştirildiğinde yeni sıralama `[altVuruş(1), üstResim(2), üstVuruş(3)]` olur.
  4. `testHiddenLayerEvictsMetalTexture`: Katman gizlendiğinde `MemoryCensus.textureCount` ve `textureBytes` düşer; tekrar açıldığında yeniden üretilir.
  5. `testPingPongCompositorSupports16VisibleLayers`: 16 görünür katmanla sabit bellek (yalnızca 2 ping-pong doku) ile 120 Hz bütçesinde (`< 1,5 ms` GPU) doğru kompozisyon üretilir.

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** Her katman için kalıcı tam-ekran `MTLTexture` ayırıp 10 katmanda 200+ MB VRAM yakma — yalnızca görünür & Metal mürekkebi olan katmanlar için doku tut, vektör katmanları paylaşımlı karo havuzunda çiz.
- **YAPMA:** Katman gizleme/sıralama/aktif değiştirme işlemlerini Undo yığınının dışında bırakma (yanlışlıkla bir katmanı birleştiren veya temizleyen kullanıcı anında geri alabilmelidir).

---

## `T-023`: 4 Yönlü Uygulama İçi Bölünmüş Ekran, iPadOS Multi-Window ve Kayan Çalışma Araçları

### 1. Görev Özeti & Kapsam
Öğrenciler ders PDF'i okurken yan tarafta boş deftere not alır, aynı kitabın soru sayfasıyla cevap anahtarını yan yana açar ("Reading in Duplicate") veya ders videosunu/web kaynağını izlerken not alır.
- **Mimari Sentez (Çoklu Pencere, Bölünmüş Ekran & Çalışma PiP):**
  1. **4 Yönlü Uygulama İçi Bölünmüş Ekran (`SplitWorkspaceView`):** Sol/Sağ veya Üst/Alt bölmeler, `26 pt` sürüklenebilir ayırıcı (`0.25..0.75` oranı), bölme yeri değiştir (`swapPanes`), eksen çevir (`flipAxis`), kenar çubuğundan sürükle-bırak önizleme (`DropZoneHighlight`), dar ekranda en-boy oranı koruması.
  2. **İlk Temasta Kesintisiz Kalem Odağı:** Kalem aktif olmayan bölmeye değdiği anda (`touchesBegan`) aktif odak + paylaşımlı araç çubuğu + Undo yığını o bölmeye geçer, **ancak `touchesBegan` olayı tüketilmez** → kullanıcı fazladan odaklama dokunuşu yapmadan 1. milisaniyede yazmaya başlar!
  3. **"Reading in Duplicate" (Aynı Belgeyi Çift Açma):** İki bölme aynı `DocumentSession` nesnesine iki bağımsız `ViewportHandle` (farklı sayfa, farklı zoom/scroll) ile bağlanır → 0 disk kilidi çakışması ve 0 ms anlık vuruş yansıması!
  4. **Çoklu Sekme Çubuğu (`DocumentTabBarView`):** Üst şerit (`36 pt` görsel yükseklik, butonlarda `44×44 pt` HIG hit slop), sürükle-sırala, kilit rozeti, `Close Tab`, `Split Right`, `Split Bottom`, `Duplicate View`, `Move to`, `Close Other Tabs`.
  5. **Yeniden Boyutlandırılabilir 4-Sekmeli Sol/Sağ Yan Panel (`DocumentNavigationSidebar`):** Tek `NavigationSplitView` / yan çekmece yuvasında 4 sekme:
     - **Küçük Resimler (`Thumbnails`):** Toplu düzenleme (`Select All`, `Copy`, `Rotate`, `Export`, `Delete`).
     - **İçindekiler (`Outline`):** Hiyerarşik genişletilebilir ağaç + `"Sayfa Numarasına Göre Sırala"`.
     - **Yer İmleri (`Bookmarks`):** Canlı içerik araması + sonuç sayacı.
     - **Not Filtresi (`Notes Filter`):** Yalnızca el yazısı/açıklama içeren sayfalar.
     Alt çubukta sürüklenebilir genişlik tutamacı (`SidebarResizeHandle`) + **Sol (`Left`) / Sağ (`Right`) kenar değiştiricisi** (solak kullanıcı ergonomisi!).
  6. **iPadOS Yerel Çoklu Pencere (`UIApplicationSupportsMultipleScenes = true`):** SwiftUI `WindowGroup(for: NoteWindowRoute.self)` + Stage Manager + OS Split View; zaten açık olan bir notu tekrar açmaya çalışınca mevcut `UIWindowScene` öne getirilir; `MemoryBudgetGuard` açık pencere sayısını (`openWindowCount`) canlı izler.
  7. **Kenara Katlanan Çalışma Araçları (PiP Video, Tarayıcı & Zamanlayıcı Hapı):**
     - **Kayan Çalışma Tarayıcısı (`FloatingStudyBrowserView` — `WKWebView`):** Adres/arama çubuğu, Hızlı Erişim, gruplanmış geçmiş, boyutlandırma tutamacı, *"Video Listesine Ekle"* köprüsü.
     - **Kayan Video / YouTube Oynatıcısı (`FloatingStudyVideoView`):** `AVPlayer` (yerel/doğrudan akış) + `WKWebView` YouTube IFrame JS köprüsü (`PLAYING` iken 100 ms zaman yoklaması, `PAUSED` iken zamanlayıcı kapalı!), 8 oynatma hızı (`0.5x..3.0x` + uzun basışta anlık `3x`), `±10 s` atlama, çok bölümlü ders listesi, **1-tık Video Karesi Tuvale Yakalama (`CaptureFrameWithTimestamp`: zaman damgasıyla görsel eki oluşturur!)**, **Ekran Kenarına Katlama (`Edge-Tuck` `~20×80 pt` kulakçık)** (ses arka planda çalarken tuval %100 açılır!).
     - **Yüzen Kronometre / Zamanlayıcı Hapı (`FloatingStudyTimerPill`):** `44 pt` kapsül (`Başlat/Durdur`, `00:00:00`, `Sıfırla`, `Kapat`) + `Timer` / `Stopwatch` seçicisi (`T-042` Pomodoro ile entegre kanca).
  8. **Apple-Native 5-Birincil + `•••` Kement Eylem Çubuğu (`LassoFloatingActionBar`):** Kement sınır kutusunun üstüne akıllı konumlanan hap menü — en sık kullanılan **5 birincil aksiyon** doğrudan görünür (`Renk`, `Çoğalt`, `Sil`, `Kes/Kopyala`, `AI / Metne Çevir`), ikincil aksiyonlar (`Ekran Görüntüsü`, `Görsel Kopyala`, `Materyal Kaydet`, `Katmana Taşı`, `Boyutlandır`) ise tek bir Apple-native **`•••` `UIMenu`** içinde temizce gruplanır!

### 2. Kesin Dosya & Modül Haritası

```text
apple/InkForgeApp/
├── Info.plist                              # UIApplicationSupportsMultipleScenes = true
├── InkForgeApp.swift                       # SwiftUI @main WindowGroup(for: NoteWindowRoute.self)
├── Canvas/
│   ├── SplitWorkspaceView.swift            # 4 yönlü bölünmüş ekran + 26 pt ayırıcı + drag-drop önizleme
│   ├── DocumentSessionRegistry.swift       # Referans sayımlı paylaşımlı DocumentSession ("Reading in Duplicate")
│   ├── FloatingStudyBrowserView.swift      # Sürüklenebilir/boyutlanabilir WKWebView çalışma tarayıcısı
│   ├── FloatingStudyVideoView.swift        # PiP AVPlayer + YouTube IFrame köprüsü + 8 hız + Edge-Tuck (~20x80pt) + Frame Capture
│   └── YouTubeStudyBridge.html             # Minimal, güvenli WKScriptMessageHandler YouTube IFrame köprüsü
└── HUD/
    ├── DocumentTabBarView.swift            # Üst belge sekme şeridi (36 pt, kilit, Split Right/Bottom/Duplicate)
    ├── DocumentNavigationSidebar.swift     # Yeniden boyutlanabilir 4 sekmeli (Thumbnails/Outline/Bookmarks/Filter) Left/Right yan panel
    ├── FloatingStudyTimerPill.swift        # 44pt yüzen kronometre/zamanlayıcı hapı (Timer / Stopwatch)
    └── LassoFloatingActionBar.swift        # Apple-native 5-Birincil + '•••' UIMenu kement bağlam çubuğu
```

### 3. Tam Struct / Enum / Class Sözleşmeleri

```swift
import SwiftUI
import UIKit
import WebKit
import AVFoundation

/// iPadOS Multi-Window (Stage Manager / Split View) sahne rotası.
public struct NoteWindowRoute: Hashable, Codable, Sendable {
    public let windowId: UUID
    public var openTabDocumentIds: [UUID]
    public var primaryDocumentId: UUID?
    public var secondaryDocumentId: UUID? // Bölünmüş ekranda 2. bölme (aynı ID = "Reading in Duplicate")
    public var splitAxis: SplitAxis = .none
    public var splitFraction: Double = 0.5
}

public enum SplitAxis: UInt8, Hashable, Codable, Sendable {
    case none = 0
    case verticalSideBySide = 1   // Sol | Sağ
    case horizontalTopBottom = 2  // Üst / Alt
}

public enum SplitDropEdge: Equatable, Sendable {
    case left, right, top, bottom
}

/// "Reading in Duplicate" için tek doğruluk kaynağı kayıt defteri.
@MainActor
public final class DocumentSessionRegistry {
    public static let shared = DocumentSessionRegistry()

    /// Aynı documentId birden çok bölmede veya pencerede açıldığında AYNI DocumentSession döner;
    /// her bölme kendi bağımsız ViewportHandle(pageIndex, camera2D) örneğini tutar.
    public func acquireSession(for documentId: UUID) -> DocumentSession
    public func releaseSession(for documentId: UUID)
    public var activeWindowSceneCount: Int { UIApplication.shared.connectedScenes.filter { $0.activationState == .foregroundActive }.count }
}

public final class SplitPaneController: ObservableObject {
    public static let minPaneFraction: CGFloat = 0.25
    public static let maxPaneFraction: CGFloat = 0.75
    public static let dividerThicknessPt: CGFloat = 26.0
    public static let minSplitWindowWidthPt: CGFloat = 580.0 // Dar Slide Over'da bölmeyi engelle

    @Published public var axis: SplitAxis = .none
    @Published public var splitFraction: CGFloat = 0.5
    @Published public var activePaneIndex: Int = 0 // 0 = Birincil, 1 = İkincil

    /// Kalem ilk temasında olayı TÜKETMEDEN (return false) aktif odak ve araç çubuğunu geçirir.
    public func handleStylusContactOnPane(_ paneIndex: Int)
    public func swapPanes()
    public func flipSplitAxis()
    public func canSplit(in containerSize: CGSize) -> Bool
    public func openDuplicateReading() // secondaryDocumentId = primaryDocumentId
}

/// Kayan PiP Çalışma Video Oynatıcısı Durumu.
public enum FloatingDockState: Equatable, Sendable {
    case floating(frame: CGRect)
    case tuckedLeft(yPt: CGFloat)   // ~20 x 80 pt sol kenar kulakçığı
    case tuckedRight(yPt: CGFloat)  // ~20 x 80 pt sağ kenar kulakçığı
}

public enum StudyPlaybackRate: Float, CaseIterable, Sendable {
    case x0_5 = 0.5, x0_8 = 0.8, x1_0 = 1.0, x1_2 = 1.2
    case x1_5 = 1.5, x2_0 = 2.0, x2_5 = 2.5, x3_0 = 3.0
}

/// Apple-native 5 Birincil + '...' UIMenu Kement aksiyon modeli.
public enum LassoPrimaryAction: String, CaseIterable, Sendable {
    case recolor, duplicate, delete, cutOrCopy, aiOrConvertToText
}

public enum LassoSecondaryAction: String, CaseIterable, Sendable {
    case screenshot, copyScreenshot, saveMaterial, moveToLayer, resize
}

public enum SidebarTabKind: UInt8, CaseIterable, Codable, Sendable {
    case thumbnails = 0
    case outline    = 1
    case bookmarks  = 2
    case notesFilter = 3
}

public enum SidebarEdgePosition: UInt8, Codable, Sendable {
    case left  = 0
    case right = 1
}
```

### 4. Adım Adım Algoritma, Sabitler & Uç Durumlar

```mermaid
flowchart TD
    APP["InkForgeApp (SwiftUI WindowGroup + Multi-Scene)"] --> TAB["DocumentTabBarView (36 pt Üst Sekmeler)"]
    APP --> TB["Paylaşımlı Tek Araç Çubuğu (Aktif Bölmeye Bağlı)"]
    APP --> SPLIT["SplitWorkspaceView (26 pt Ayırıcı: 0.25..0.75)"]
    SPLIT --> P1["Bölme 0: ViewportHandle A"]
    SPLIT --> P2["Bölme 1: ViewportHandle B"]
    P1 --> REG["DocumentSessionRegistry (Reading in Duplicate = Aynı Session!)"]
    P2 --> REG
    APP --> PIP1["FloatingStudyBrowserView (WKWebView + Hızlı Erişim)"]
    APP --> PIP2["FloatingStudyVideoView (AVPlayer / YouTube + Edge-Tuck ~20x80 pt + Frame Capture)"]
    APP --> SIDE["DocumentNavigationSidebar (4 Sekme: Thumbnails/Outline/Bookmarks/Filter, Left/Right)"]
    P1 --> LASSO["LassoFloatingActionBar (5 Birincil + '•••' UIMenu)"]
```

1. **Tek Paylaşımlı Araç Çubuğu & İlk Temasta Kalem Odağı:**
   - İki bölme aynı anda açıkken araç çubuğu ikiye kopyalanmaz; üstte tek bir paylaşımlı araç çubuğu bulunur (`Freenotes` en iyi uygulaması).
   - Aktif olmayan bölmenin `InkTouchView.touchesBegan` metodu ilk satırda `splitController.handleStylusContactOnPane(paneIndex)` çağırır: araç çubuğu, Undo/Redo yığını ve katman paneli anında o bölmeye bağlanır; ardından çizim akışı kesintisiz devam eder.
   - Aktif bölmenin kenarında `2 pt` yumuşak vurgu çerçevesi (`accentColor.opacity(0.45)`) hangi bölmenin odakta olduğunu gösterir.
2. **"Reading in Duplicate" Senkronizasyonu:**
   - Bölme 0 ve Bölme 1 aynı `documentId`'yi `DocumentSessionRegistry.acquireSession` ile alır.
   - Bölme 0'da bir vuruş eklendiğinde veya silindiğinde `DocumentSession` `didMutatePage(pageId, dirtyRect)` olayını yayınlar; Bölme 1 aynı `pageId`'yi gösteriyorsa yalnızca `dirtyRect` karosunu anında geçersizleştirir (0 ms gecikme, 0 disk yazma yarışı).
   - Her bölme kendi bağımsız şifreli-not kilit görünümüne sahiptir; kilitli bir notun açılması diğer bölmedeki açık notu etkilemez.
3. **Kayan Video Oynatıcısı (`FloatingStudyVideoView`) Dokunma & Edge-Tuck Fiziği:**
   - **YouTube `WKWebView` Dokunma Ayrımı:** WebView üst başlık sürükleme şeridi (`28 pt`) ve kenar/köşe boyutlandırma tutamaçları (`32×32 pt`) `TouchMaskOverlay` ile WebView'dan ayrılır; video içi dokunmalar (play/pause/seek) doğrudan oynatıcıya geçer.
   - **100 ms Pil Korumalı Zaman Yoklaması:** `YouTubeStudyBridge.html` yalnızca `YT.PlayerState.PLAYING` durumunda `setInterval(..., 100)` ile `window.webkit.messageHandlers.inkforgeVideo.postMessage(...)` gönderir; `PAUSED`/`ENDED`/`BUFFERING` anında `clearInterval` çağrılır.
   - **Edge-Tuck Mıknatısı:** Kullanıcı oynatıcıyı sol veya sağ ekran kenarına `< 24 pt` yaklaştırıp bıraktığında (veya *"Kenara Katla"* düğmesine bastığında) oynatıcı yay animasyonuyla (`spring(response: 0.28, dampingFraction: 0.82)`) **`~20×80 pt`** yarım-hap kulakçığa katlanır; `AVPlayer` / YouTube sesi kesintisiz çalmaya devam eder.
   - **Tek Tık Video Karesi → Tuval (`CaptureFrameWithTimestamp`):** `AVPlayer` için `AVPlayerItemVideoOutput.copyPixelBuffer(forItemTime:)` ile anlık yüksek çözünürlüklü kare çekilip (YouTube DRM/WebView kısıtında ise `WKWebView.takeSnapshot` ile) aktif bölmedeki aktif katmana **video zaman damgası (`mm:ss`) metadata'sıyla** yeni görüntü eki olarak eklenir!
4. **Kayan Tarayıcı & Video Bellek Koruması:**
   - `WKWebView` ayrı bir `WebContent` süreci (~40–80 MB) açtığı için, kullanıcı kayan tarayıcıyı kapattığında `WKWebView` hiyerarşiden sökülüp `nil` yapılır (`MemoryBudgetGuard` düşük bellekte gizli/arkada kalmış tarayıcıyı otomatik sonlandırır).
5. **Kement Yüzen Eylem Çubuğu (`LassoFloatingActionBar`):**
   - Kement tamamlandığında seçim AABB'sinin `14 pt` üstüne (üstte yer yoksa `14 pt` altına) ortalanarak açılır; en sık kullanılan **5 birincil aksiyon** doğrudan hapta görünür (`Renk`, `Çoğalt`, `Sil`, `Kes/Kopyala`, `AI / Metne Çevir`), kalan aksiyonlar ise **`•••` `UIMenu`** altında sunulur (`≥ 44×44 pt` dokunma alanı).
6. **4-Sekmeli Yan Panel (`DocumentNavigationSidebar`):**
   - `SidebarResizeHandle` (`22 pt` tutamaç, `44 pt` hit alanı) ile `240..420 pt` arasında yeniden boyutlandırılır ve `SidebarEdgePosition` ile sol/sağ kenara taşınır.

### 5. Test Planı & Kabul Kriterleri
- **Birim & UI Testleri (`XCTest`):**
  1. `testSplitDividerClampsBetween25And75Percent`: Sürükleme deltası `-5000 pt` veya `+5000 pt` verildiğinde `splitFraction` daima `[0.25, 0.75]` içinde kalır.
  2. `testNarrowSlideOverRejectsInAppSplit`: `containerSize.width = 375 pt` (Slide Over) iken `canSplit == false` döner.
  3. `testReadingInDuplicateSharesSingleSessionInstance`: İki bölme aynı `UUID` ile açıldığında `sessionA === sessionB` (`ObjectIdentifier` özdeş) ve `viewportA.currentPageIndex != viewportB.currentPageIndex` bağımsızdır.
  4. `testStylusContactSwitchesFocusWithoutConsumingEvent`: Pasif Bölme 1'e dokunulduğunda `activePaneIndex == 1` olur ve ilk dokunma örneği doğrudan Bölme 1'in `InkTouchView` vuruş başlangıcına ulaşır.
  5. `testFloatingVideoEdgeTuckSnapsWithin24Pt`: `frame.minX = 12 pt` bırakıldığında `dockState == .tuckedLeft(...)` ve kulakçık boyutu `~20×80 pt` olur; `CaptureFrameWithTimestamp` zaman damgalı görüntü eki üretir.
  6. `testFloatingBrowserDeallocatesWebViewOnClose`: Kayan tarayıcı kapatıldığında zayıf `weakWebView` referansı `nil` olur (0 `WebContent` sızıntısı).
  7. `testLassoBarShows5PrimaryAndOverflowMenu`: `LassoFloatingActionBar` tam 5 birincil düğme + `•••` menü düğmesi render eder; her biri `>= 44×44 pt` hit alanına sahiptir.
- **Mac CI Doğrulama Komutu:**
  ```bash
  xcodebuild build-for-testing -project apple/InkForgeApp.xcodeproj -scheme InkForgeApp \
    -destination 'platform=iOS Simulator,name=iPad Pro 13-inch (M4)'
  ```

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** "Reading in Duplicate" kipinde aynı belgeyi diskten iki kez ayrı `DocumentSession` olarak açma — otomatik kayıt çakışması ve veri kaybı garanti edilir!
- **YAPMA:** Kapalı veya kenara gizlenmiş bir `FloatingStudyBrowserView` içinde canlı `WKWebView` bırakma — boşta 60+ MB RAM tüketir ve düşük bellekte Jetsam riskini artırır.
- **YAPMA:** YouTube IFrame köprüsünde `PAUSED` durumunda 100 ms `setInterval` çalıştırmaya devam etme — boşta pil ve CPU tüketir.
- **YAPMA:** Storyboard/NIB ağırlıklı `SceneDelegate` labirenti kurma (CollaNote'un 39 storyboard borcu); iPadOS çoklu pencereyi modern SwiftUI `WindowGroup(for: NoteWindowRoute.self)` ile temiz kur.
