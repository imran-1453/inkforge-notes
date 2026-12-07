# Teknik Şartname 09: UI/UX Tasarım Sistemi, Çift Araç Çubuğu, Özel Kalem Kutusu ve Apple HIG Ergonomisi (`09_ui_ux_design_system.md`)

> **Kapsam & Sahiplik:** **Ortak Tasarım Sistemi & Etkileşim Sözleşmesi** — **Dev A (İmran / `@imran-1453`)** (`T-007`, `T-008`, `T-011`, `T-019`–`T-023`: fırça/silgi/bant parametreleri, editör tuval kromu, kalem kutusu, Apple Pencil Pro `ArcMenu`, çoklu katman, bölünmüş ekran, yüzen PiP/tarayıcı) ve **Dev B (Süleyman / `@Suleyman-k`)** (`T-027`, `T-028`, `T-037`, `T-042`: SQLite kalıcı UI tercihleri/palet deposu, çalışma alanı ızgarası, 50/50 not oluşturma, şablon/göz koruma ayarları, yüzen ses kapsülü, Pomodoro/çalışma hapları).  
> **Bağlı Sözleşme:** [`CONTRACTS.md`](../CONTRACTS.md) (Bölüm 2.5 `BrushConfigC::flags` & Bölüm 8 Soğuk Yol UI/UX Şemaları) • [`00_MASTER_ARCHITECTURE.md`](../00_MASTER_ARCHITECTURE.md) • [`TASKBOARD.md`](../TASKBOARD.md)  
> **Hedef Platform:** Minimum **iPadOS 17.0+** (SwiftUI + UIKit Hibrit, `.ultraThinMaterial`), **iPadOS 18+** (`UIUpdateLink` + Apple Pencil Pro `Squeeze`/`Barrel Roll`/`Hover`), **iPadOS 26+** (Liquid Glass `glassEffect` aşamalı zenginleştirme) • **Android 15–16 Hazır** (aynı soğuk-yol JSON/SQLite sözleşmeleri).  
> **Temiz-Oda Bildirimi:** Bu belirtim, iPadOS Apple HIG ve modern dijital not alma ergonomi ilkelerinden sentezlenen **%100 temiz-oda (*clean-room*)** InkForge tasarımıdır; tüm bileşen adları, Swift/Rust tipleri, vektör çizim formülleri ve tasarım token'ları tamamen özgündür.

---

## İçindekiler

1. [Çift Araç Çubuğu & Kalem Kutusu Mimarisi (`Floating` vs. `TopSticky`)](#1-çift-araç-çubuğu--kalem-kutusu-mimarisi-floating-vs-topsticky)
2. [Çoklu Ön-Yapılandırılmış Özel Kalem Kutusu (`CustomPenCase`) & 5 Katmanlı Vektör `PenBarrelView`](#2-çoklu-ön-yapılandırılmış-özel-kalem-kutusu-custompencase--5-katmanlı-vektör-penbarrelview)
3. [4 Kanallı Silgi Ergonomisi (`EraserPreferences`)](#3-4-kanallı-silgi-ergonomisi-eraserpreferences)
4. [Birleşik Yerinde Araç Popover'ları (`~300pt`) & Canlı `BrushPreviewCanvas`](#4-birleşik-yerinde-araç-popoverları-300pt--canlı-brushpreviewcanvas)
5. [Araç Bazlı İzole Renk Paletleri & Tam Ekran Piksel Damlalığı (`PixelEyedropperOverlay`)](#5-araç-bazlı-izole-renk-paletleri--tam-ekran-piksel-damlalığı-pixeleyedropperoverlay)
6. [Editör Kromu, Çoklu Belge Sekmeleri, Yan Paneller & Yüzen Çalışma Katmanları](#6-editör-kromu-çoklu-belge-sekmeleri-yan-paneller--yüzen-çalışma-katmanları)
7. [Çalışma Alanı (Home), 50/50 Not Oluşturma, Şablon Değiştirici & Temiz iPadOS Ayarları](#7-çalışma-alanı-home-5050-not-oluşturma-şablon-değiştirici--temiz-ipados-ayarları)
8. [Apple HIG Görsel Tasarım Token'ları, `1:1 pt` / `≥ 44×44pt` Kuralı & Liquid Glass Sistemi](#8-apple-hig-görsel-tasarım-tokenları-11-pt--4444pt-kuralı--liquid-glass-sistemi)
9. [Görev Eşleme, Faz Dağılımı ve Sahiplik Matrisi (Dev A İmran ↔ Dev B Süleyman)](#9-görev-eşleme-faz-dağılımı-ve-sahiplik-matrisi-dev-a-imran--dev-b-süleyman)

---

## 1. Çift Araç Çubuğu & Kalem Kutusu Mimarisi (`Floating` vs. `TopSticky`)

InkForge Notes, tek bir sabit araç çubuğu dayatmaz; hem maksimum tuval alanı isteyen eskiz/PDF okuyucularına hem de ders sırasında tek dokunuşla renk/kalınlık değiştiren yoğun not yazarlarına hitap eden **çift modlu, sürüklenebilir, kenara kenetlenebilir (dockable) ve balona daralabilir** bir üst çerçeve mimarisi sunar.

### 1.1. Tek Dokunuşla Stil Seçimi (`ToolbarStyle`)

Kullanıcı ilk kurulumda veya editör içi fonksiyon çubuğundaki **`+` → Araç Çubuğu Stili** menüsünden **1 dokunuşla** iki resmi stil arasında geçiş yapar (`ToolbarStyleSelectorSheet` — iki canlı vektör önizleme kartıyla):

```swift
public enum ToolbarStyle: String, Codable, Sendable, CaseIterable {
    case floating   // Yüzer kapsül fonksiyon çubuğu + kenara kenetlenebilir yüzer kalem kutusu
    case topSticky  // Tam genişlik sol/sağ fonksiyon çubuğu + üstte sabit yatay kalem kutusu & hızlı şerit
}

public enum DockEdge: String, Codable, Sendable, CaseIterable {
    case top
    case bottom
    case leading    // Sol kenar (RTL uyumlu)
    case trailing   // Sağ kenar (RTL uyumlu)
}
```

### 1.2. Editör Z-Düzeni ve Mekânsal Mimari (`EditorRootView`)

```mermaid
flowchart TD
    ROOT["EditorRootView (ZStack + SafeArea)"]
    ROOT --> TABS["Katman 1: DocumentTabStripView (36pt, Çoklu Belge Sekmeleri)"]
    ROOT --> SPLIT["Katman 2: SplitWorkspaceView (4-Yönlü Bölünmüş Tuval + Independent HUDs)"]
    ROOT --> SIDE["Katman 3: DocumentSidebarView (Yeniden Boyutlandırılabilir Sol/Sağ 4-Sekmeli Yan Panel)"]
    ROOT --> FBAR["Katman 4: FunctionBarHost (Floating Capsule vs. TopSticky Left/Right Blocks)"]
    ROOT --> PBOX["Katman 5: CustomPenCaseHost (Bağımsız Sürüklenebilir / Edge-Snap Kalem Kutusu)"]
    ROOT --> OVER["Katman 6: Floating Study Overlays (Video PiP, Browser, Audio Capsule, Timer Pill)"]
    ROOT --> TOP["Katman 7: PixelEyedropperOverlay + ArcMenuView + ExitReadingModePill"]

    FBAR -->|"ToolbarStyle.floating"| FBAR_F["FloatingFunctionBar (48pt Kapsül, tek kaydırılabilir şerit)"]
    FBAR -->|"ToolbarStyle.topSticky"| FBAR_S["TopStickyFunctionBar (44pt Tam Genişlik: LeadingBlock + TrailingBlock)"]

    PBOX -->|"ToolbarStyle.floating"| PBOX_F["FloatingPenCaseView (4-Kenar Snap + Opsiyonel Inline Mini Uzantı)"]
    PBOX -->|"ToolbarStyle.topSticky"| PBOX_S["StickyPenCaseBar (48pt Dock + QuickThicknessStrip + QuickColorStrip)"]
    PBOX_F -.->|"Daraltma"| BUB["CollapsedPenBubble (54x54pt Liquid Glass Balon)"]
    PBOX_S -.->|"Daraltma"| BUB
```

#### ASCII Yerleşim Karşılaştırması

```text
MOD A: YÜZER STİL (ToolbarStyle.floating) — Maksimum Tuval + iPadOS Inline Mini Uzantı
+----------------------------------------------------------------------------------------------+
| [x] Ders_Notu.lnote v | [x] Lineer_Cebir.pdf v                                 [36pt Tabs]   |
+----------------------------------------------------------------------------------------------+
|                                                                                              |
|  ( <  #  <-- -->  [+Sayfa] [Ara] [Ses] [Görünüm] [•••] )   ( [≡] P1 (P2) H1 E L [+] [▸] )    |
|    FloatingFunctionBar (48pt Liquid Glass Kapsül)            FloatingPenCaseView             |
|                                                              - 4 kenara sürüklenip yapışır   |
|                                                              - [▸] açılınca 3 kalınlık +     |
|                                                                5 hızlı renk inline görünür!  |
|                                                              - Daraltılınca 54x54pt balon    |
+----------------------------------------------------------------------------------------------+

MOD B: ÜSTTE SABİT STİL (ToolbarStyle.topSticky) — Sıfır Popup Maliyetli Yoğun Ders Modu
+----------------------------------------------------------------------------------------------+
| [x] Ders_Notu.lnote v | [x] Lineer_Cebir.pdf v                                 [36pt Tabs]   |
+----------------------------------------------------------------------------------------------+
| <  #  <-- -->  [+Sayfa] [Ara]                         [Görünüm] [Ses] [PiP] [Web] | [•••]    | <- 44pt
+----------------------------------------------------------------------------------------------+
|  [Bant][Görsel][Metin][Okuma]  P1 (P2) P3 H1 T1 E L [+] | • • ◉ [〰] | ◉ ● ● ● ● ● ● [+]      | <- 48pt
|  |<--------------- CustomPenCaseStrip ----------------->| |-Kalınlık-| |--QuickColorStrip--| |
+----------------------------------------------------------------------------------------------+
```

### 1.3. Yüzer Mod (`.floating`) Davranış ve Kenar Kenetlenme (Edge-Snap) Kuralları

1. **4-Kenar Sürükleme & Kenetlenme (`DockEdge`):**
   - Kullanıcı kalem kutusunun tutamacından (`dragHandle`, minimum `44×44pt` etkileşim alanı) sürüklediğinde tuval kenarlarında (`top`, `bottom`, `leading`, `trailing`) yarı saydam marka renkli kenar hedef göstergeleri (`EdgeSnapIndicator`, `4pt` kalınlık, `spring(response: 0.28, dampingFraction: 0.82)`) belirir.
   - Bırakma anında en yakın kenara `<= 72pt` eşik içindeyse pürüzsüz yay animasyonuyla yapışır:
     - `top` / `bottom` kenarlarında **yatay** `HStack` + yatay `ScrollView` düzenine geçer ve `0.5pt` yatay ayırıcı kullanır.
     - `leading` / `trailing` kenarlarında **dikey** `VStack` + dikey `ScrollView` düzenine geçer ve `0.5pt` dikey ayırıcı kullanır.
   - Kullanıcı güvenli alan içindeki serbest bir noktaya bırakmak isterse kenar kilidini zorlamadan `SafeArea` içinde tutunur (tuval kenarlarından en az `12pt` boşluk).
2. **`~54pt` Balona Daraltma (`CollapsedPenBubble`):**
   - Kalem kutusu üzerindeki daraltma düğmesiyle veya kenar tutamacına çift dokunarak `54×54pt` çapında tek bir dairesel Liquid Glass balona daralır (`accessibilityLabel: "Kalem kutusunu genişlet"`). Balon aktif aracın mini nib/renk halkasını taşır, sürüklenebilir ve tek dokunuşla açılır.
3. **InkForge iPadOS Yükseltmesi — İsteğe Bağlı Kompakt Inline Mini Uzantı (`FloatingQuickStripExtension`):**
   - Klasik yüzer araç çubuklarındaki "renk veya kalınlık değiştirmek için popup açma zorunluluğu" sürtünmesini gidermek için yüzer kalem kutusu aktif kalemin yanında açılıp kapanabilir (`floatingQuickExtensionExpanded: Bool`) bir **mini inline kapsül** sunar: **3 hızlı kalınlık noktası + 5 hızlı renk noktası** (veya silgi seçiliyken 3 silgi modu: `Stroke` / `Precision` / `Lasso`). Her nokta görselde `22–24pt`, dokunma alanında **`44×44pt`** olur.

### 1.4. Üstte Sabit Mod (`.topSticky`) Kuralları

1. **Çift Bloklu Fonksiyon Çubuğu (`TopStickyFunctionBar`, yükseklik `44pt`):**
   - Sol blok (`leadingToolIds`) + esnek boşluk + Sağ blok (`trailingToolIds`) + taşma/özelleştirme düğmesi (`•••`).
2. **Sabit Kalem Kutusu + Bağlamsal Hızlı Şerit (`StickyPenCaseBar`, yükseklik `48pt`):**
   - Sol bölüm: Yardımcı araçlar + kaydırılabilir çoklu kalem slotları (`CustomPenCaseStrip`) + `+` yeni slot düğmesi.
   - Sağ bölüm (`ContextualQuickStrip`) aktif araca göre `0 ms` geçişle biçim değiştirir:
     - **Yazı Kalemleri:** **Quick Thickness Strip** (3 ön-ayarlı kalınlık dairesi: İnce / Orta / Kalın — seçiliyken tekrar dokununca `ThicknessQuickPopover` açılır + yanında çizgi stili seçici: Düz / Noktalı / Kesikli veya Teknik Kalem 5 deseni) + `0.5pt` dikey ayırıcı + **Dynamic Scrollable Quick Color Strip** (dinamik kaydırılabilir renk daireleri + sonunda `+` ekleme düğmesi; sürükleyip sıralama `draggable`/`dropDestination`; tekil renge uzun basma veya seçiliyken tekrar dokunma ile `Edit` / `Delete` menüsü).
     - **Silgi:** 3 doğrudan mod düğmesi (`Stroke` / `Precision` / `Lasso`) + tek tık `Otomatik Dönüş` rozet göstergesi.
     - **Maskeleme Bandı:** 3 çizim modu (`Freehand` / `Line` / `Rect`) + hızlı doku şeritleri + `Tümünü Gizle / Göster` düğmesi.
     - **Kement:** `Freehand` / `Boxed` mod geçişi.

### 1.5. Özelleştirilebilir Fonksiyon Çubuğu & Solak Ergonomi (`CustomizeToolbarSheet`)

- **Özelleştirme Penceresi:**
  - Görünür araçlar listesi (Sticky modda **Sol Blok** ve **Sağ Blok** olarak iki bölüm) ve **Gizli / Taşma (`•••`) Araçlar** bölümü.
  - Sürükle-bırak (`EditMode` / drag handle) ile araç sırası değiştirilir, araçlar bloklar arasında taşınır veya `•••` altına gizlenir.
  - Herhangi bir üst çubuk düğmesine uzun basınca doğrudan **`Çubuktan Gizle` (`Hide from Toolbar`)** bağlam menüsü açılır.
  - **`Varsayılana Sıfırla` (`Reset to Defaults`)** tek tıkla fabrika dizilimini geri yükler.
- **Solak (Left-Handed) iPad Ergonomisi:**
  - Tek tık **`Sol / Sağ Blokları Takas Et` (`Swap Left & Right Blocks`)** eylemi + kalem kutusunun `leading`/`trailing` kenarlarına kenetlenebilmesi + 4 sekmeli belge yan panelinin Sol/Sağ kenar seçimi ile solak kullanıcılar bileğini hiç kaldırmadan tüm kontrollere erişir.

### 1.6. Okuma / Odak Modu (`ReadingFocusMode`)

- Okuma modu etkinleştirildiğinde belge sekmeleri, üst fonksiyon çubuğu, kalem kutusu ve yardımcı HUD'lar pürüzsüzce gizlenir; Apple Pencil dokunuşu istem dışı çizimi engeller (sayfa çevirme/metin seçimi aktif kalır).
- Üst ortada yalnızca tek bir yarı saydam Liquid Glass **`"Okuma Modundan Çık"` (`Exit Reading Mode`)** kapsülü (görsel `~156×32pt`, dokunma hedefi **`≥ 156×44pt`**) görünür. Tek dokunuşla (veya iki parmakla kenardan aşağı çekerek) düzenleme moduna anında dönülür.

---

## 2. Çoklu Ön-Yapılandırılmış Özel Kalem Kutusu (`CustomPenCase`) & 5 Katmanlı Vektör `PenBarrelView`

### 2.1. Hibrit Çoklu Slot Modeli

Kullanıcılar aynı fırça türünden birden fazla bağımsız ön-yapılandırılmış slot oluşturabilir (örneğin: `0.4 mm Siyah Dolma`, `0.6 mm Kırmızı Dolma`, `Pastel Sarı Fosforlu`, `0.5 mm Mavi Tükenmez`, `Hassas Silgi`).

- **Yeni Slot Ekleme (`+` → `AddToolPopover`, genişlik `260pt`):** İki net bölüme ayrılır:
  1. **Fırça Türleri (`Brush Types`):** Dolma Kalem (`Fountain`), Tükenmez (`Ballpoint`), Kurşun Kalem (`Pencil`), Fosforlu (`Highlighter`), Teknik / Alt Çizgi (`Technical`), Kaligrafi (`Calligraphy`), Suluboya (`Watercolor`), Kesikli (`Dashed`), Lazer İşaretçi (`Laser`), Maskeleme Bandı (`MaskingTape`).
  2. **Diğer Araçlar (`Other Tools`):** Silgi (`Eraser`), Kement (`Lasso`), Fiziksel 1:1 Cetvel (`Ruler`), Metin Kutusu (`TextBox`), Görsel Ekle (`Image`), El Yazısı Güzelleştirme (`HandwritingBeautify`), Okuma Modu (`ReadingMode`).
- **Sürükle-Bırak Sıralama & Kaldırma Korumaları:**
  - Tüm slotlar sürükle-bırak (`ReorderablePenCase`) ile anında sıralanır; sıra değişikliği soğuk yol `CustomPenCaseConfig` kaydına atomik yazılır.
  - **Minimum 1 Yazı Kalemi Koruması (`minWritingPenGuard`):** Kutudaki son yazı kalemi silinmek istendiğinde işlem engellenir ve yerelleştirilmiş toast gösterilir: *"Kalem kutusundaki son kalem silinemez."*
  - **Yapılandırılabilir Maksimum Slot Limiti (`maxSlots`, varsayılan `16`):** Limit aşıldığında ekleme engellenir ve toast gösterilir: *"Maksimum kalem kutusu kapasitesine (16) ulaşıldı."*
- **Etkileşim Akışı:**
  - Pasif slota **1. dokunuş**: slotu anında aktif eder (`<= 1 ms`, sıcak yol `BrushConfigC` güncellenir).
  - Aktif slota **2. dokunuş**: o slotun birleşik `~300pt` araç popover'ını açar.
  - Herhangi bir slota **uzun basma**: bağlam menüsü (`Çoğalt` / `Sil` / `Sırayı Düzenle`).

### 2.2. 5 Katmanlı Prosedürel Vektör `PenBarrelView` (Sıfır Raster Şişkinliği)

Paket boyutunu `< 45 MB` tavanında tutmak ve Retina/ProMotion ekranlarda sonsuz keskinlik elde etmek için kalem gövdeleri **%100 prosedürel SwiftUI `Canvas` / CoreGraphics vektör katmanlarıyla** çizilir (sıfır PNG yığını!). Her `PenBarrelView` 5 belirgin görsel katmandan oluşur:

```mermaid
flowchart BT
    L5["Katman 5: Desen / Doku Mini Rozeti (Dashed / Wave / ZigZag / Double / Tape / Eraser Mod İkonu)"]
    L4["Katman 4: Gölgeli 3B-Hissiyatlı Silindirik Gövde (Light/Dark & Liquid Glass Uyumlu Gradyan)"]
    L3["Katman 3: Canlı Mürekkep Renk Bandı + Opaklık Halkası (rgba_packed & opacity yansıması)"]
    L2["Katman 2: Yaka (Collar) + Seçili Yükselme (+6..8pt Lift + Marka Vurgu) / Silgi Durum Rozeti"]
    L1["Katman 1: BrushKind'a Özgü Uç (Nib / Tip) Geometrisi (Dolma yarık uç, kesik fosforlu, grafit koni, lazer parıltı)"]
    L5 --> L4 --> L3 --> L2 --> L1
```

| Katman | Bileşen Adı | Görsel Davranış & Dinamik Bağlama |
|---|---|---|
| **Katman 1** | `NibTipGeometryLayer` | Her `BrushKind` için ayırt edici vektör uç profili: Dolma (metalik yarık uç + nefes deliği), Tükenmez (ince bilyeli koni), Kurşun (ahşap koni + grafit uç), Fosforlu (eğik kesik keçe uç), Teknik (ince boru uç), Kaligrafi (geniş yassı uç), Suluboya (yumuşak fırça kılları), Lazer (parlak çekirdek nokta), Silgi (yuvarlatılmış silgi bloğu). |
| **Katman 2** | `CollarAndStateLayer` | Metalik/mat boyun yakası. Aktif slot seçildiğinde yüzer modda **`+6..8pt` yukarı yükselme** (yay animasyonu), sabit modda ise **`36pt` yumuşak marka renkli daire vurgusu** gösterir. Silgi slotunda aktif hedef filtresi (`HighlighterOnly` / `TapeOnly` / `Precision`) mini durum rozeti olarak yaka üzerinde görünür. |
| **Katman 3** | `InkColorAndOpacityBand` | Slotun canlı rengini gösteren yatay mürekkep halkası; opaklık `< 1.0` ise halka üzerinde ince dama/saydamlık şeridiyle yarı saydamlık düzeyi tek bakışta okunur. |
| **Katman 4** | `ShadedBarrelBodyLayer` | 3 duraklı silindirik speküler gradyanlı gövde; Light/Dark mod ve Liquid Glass materyaline otomatik uyum sağlar, ekstra gölge/highlight katmanlarıyla fiziksel kalem derinliği verir. |
| **Katman 5** | `PatternTextureMiniBadge` | Teknik/Kesikli kalemlerde aktif çizgi desenini (`Single`, `Dashed`, `Wave`, `ZigZag`, `Double`), Maskeleme Bandında aktif bant dokusunu veya Kaligrafi/Dolmada kalınlık önizleme noktasını gövde üzerinde mikro vektör rozeti olarak çizer. |

### 2.3. Apple Pencil Pro Tam Entegrasyonu (`T-020` ile Birebir Bağlı)

- **Squeeze (`UIPencilInteraction` → `ArcMenuView`):**
  - Kullanıcı Apple Pencil Pro gövdesini sıktığında doğrudan kalem ucunun konumunda (ekran kenarından taşmayacak şekilde kelepçelenmiş) ışınsal **`ArcMenuView`** açılır:
    - İç yay: Favori `4–6` kalem slotu + Silgi + Geri Al (`Undo`) / Yinele (`Redo`).
    - Dış yay: Aktif kalemin **3 hızlı kalınlık noktası + 5 hızlı renk noktası**.
  - Sıkıp bırakma veya kalem ucuyla hedefe kaydırıp bırakma **0 saniye / 0 krom** araç değişimi sağlar.
- **Barrel Roll (`UITouch.rollAngle`):**
  - Dolma, İtalik Kaligrafi ve Fosforlu kalemlerde `RawTouchSample.roll_angle` değeri gerçek zamanlı olarak `BrushConfigC.nib_angle_rad` ile birleştirilir (`rotation_mode` / `NibRule::BroadEdge`); kullanıcı kalemi parmakları arasında döndürdüğünde uç açısı Metal 3 üzerinde anında döner.
- **Apple Pencil Hover (`UIHoverGestureRecognizer`):**
  - Kalem ucu camdan `<= 12 mm` yukarıdayken Metal 3 geçici katmanında canlı **uç silüeti (nib outline)**, gerçek ölçekli kalınlık dairesi/elipsi, aktif renk ve kaligrafide dönen uç açısı `120 Hz` hızında gösterilir; silgide aktif silgi yarıçapı (veya `Stroke` modunda temas edilecek vuruş ön-vurgusu) gösterilir.

---

## 3. 4 Kanallı Silgi Ergonomisi (`EraserPreferences`)

Silgi, tek bir sabit köşe düğmesine hapsedilmez; akışı asla kesmeyen **4 paralel aktivasyon kanalı** ve taşınabilir/kaldırılabilir slot mimarisiyle sunulur:

### 3.1. Kalem Kutusunda Özgür Silgi Slotu
- Silgi, `CustomPenCase` içinde diğer kalemlerle tamamen eşit statüdedir: sürüklenip yeri değiştirilebilir, kaldırılabilir (`Remove`) veya birden fazla ön-ayarlı silgi slotu (ör. biri `Stroke`, biri `HighlighterOnly`) eklenebilir.
- Kullanıcı silgiyi kutudan kaldırmışsa ve Pencil çift dokunma ile silgiye geçmeye çalışırsa açık yönlendirme toast'ı gösterilir: *"Kalem kutusunda silgi bulunamadı. Eklemek için '+' düğmesini kullanın."*

### 3.2. 3 Çekirdek Silme Modu (`EraserMode` — `T-011` `crates/ink-eraser/`)
1. **`Stroke` (Tam Vuruş Silgisi):** Dokunulan vuruşun tamamını `rstar` R*-Tree üzerinden `< 10 µs` içinde bulup tombstone'lar.
2. **`Precision` (Hassas Poligon Dilimleyici):** Saf Rust `i_overlay` `OverlayRule::Difference` ile vuruş şeridini tam temas bölgesinden keser, kalan parçaları temiz yeni alt-vuruşlara böler (`EraserSplitDescriptorC`).
3. **`Lasso` (Serbest Alan Silgisi):** Çizilen serbest kapalı kontur içindeki hedef vuruşları tek adımda siler (seçili olduğunda boyut kaydırıcısı otomatik gizlenir).

### 3.3. Ergonomik Davranış Anahtarları (`EraserPreferences`)
- **`autoDeselectAfterUse: Bool`:** Tek bir silme vuruşu bitip kalem kalktığında (`touchesEnded`) **otomatik olarak bir önceki aktif yazı kalemine geri döner** (`BrushConfigC::flags` bit 12 ipucuyla senkron).
- **`eraseHighlighterOnly: Bool`:** Altındaki dolma/tükenmez/kurşun yazılara dokunmadan yalnızca `Highlighter` vuruşlarını siler.
- **`eraseMaskingTapes: Bool`:** Maskeleme bantlarının yanlışlıkla silinmesini önler; açıkken yalnızca/dahil olarak bantları siler.
- **`Clear Current Layer` (`Aktif Katmanı Temizle`):** Tüm sayfayı değil yalnızca geçerli aktif katmandaki el yazısını tekil bir **geri alınabilir (`Undoable`)** işlem grubuyla temizler (kısa onay popover'ı ile).

### 3.4. 4 Paralel Aktivasyon Kanalı

| Kanal | Tetikleyici | Davranış & Geri Dönüş |
|---|---|---|
| **1. Kalem Kutusu Slotu** | `CustomPenCase` içindeki Silgi slotuna dokunma | Kalıcı silgi seçimi; `autoDeselectAfterUse == true` ise ilk silme vuruşu bitince otomatik önceki kaleme döner. |
| **2. Apple Pencil Donanım Jestleri** | Apple Pencil 2/Pro **Double-Tap** veya **Squeeze** (`Switch Eraser` / `Switch to Last Tool`) | Tek hareketle silgi ↔ son yazı kalemi arasında geçiş; donanım tercihleri Ayarlar → Kalem & Apple Pencil Pro altında özelleştirilir. |
| **3. Basılı Tutma / Basınç Geçici Silgi** | Tuval üzerinde belirlenen hassasiyet/süreyle (`holdToEraseEnabled`, `holdSensitivity: 0..100`) uzun basma | Aktif kalemi değiştirmeden anlık geçici silgi açar; parmak/kalem kalkınca `0 ms` içinde yazmaya devam edilir. |
| **4. 0-ms Geometrik `ScribbleToErase`** | Herhangi bir yazı kalemiyle (`Fountain`, `Ballpoint`, `Pencil`) mevcut yazı üzerinde karalama (`T-010`) | Saf geometrik PCA + `>= 5` geri-dönüş algılaması (`< 0.5 ms`, 0 ML); mod değiştirmeden hedeflenen vuruşları siler ve tek Undo adımı yazar. |

---

## 4. Birleşik Yerinde Araç Popover'ları (`~300pt`) & Canlı `BrushPreviewCanvas`

### 4.1. Tekil Popover Kabuğu (`UnifiedToolPopoverCard`)

Tüm araç ayar panelleri tek, tutarlı ve yığılmasız (non-stacking) bir popover kartı paylaşır:
- **Boyut & Yüzey:** Sabit genişlik **`300pt`** (`minWidth: 296pt, maxWidth: 312pt`), maksimum yükseklik viewport'un `%72`'si, köşe yarıçapı **`24pt`**, iPadOS Liquid Glass / `.ultraThinMaterial` arka plan + ince `0.5pt` semantik kenarlık.
- **Üst Başlık Çubuğu (`48pt`):**
  - Sol: **`Sıfırla` (`Reset`)** (alt görünümdeyken **`< Geri`** oku).
  - Orta: Araç başlığı (`headline`, semantik birincil metin).
  - Sağ (destekleyen araçlarda): **`Gelişmiş` (`Advanced`)** düğmesi.
- **Kontrol Standardı:**
  - Tüm kaydırıcılar dikey kapsül tutamaçlı **`CapsulePrecisionSlider`** + sağ üstte ince adım **`-` / `+`** düğmeleri (`±0.1 pt` veya `±1%`) içerir. Görsel ikonlar `20–24pt` olsa da **tüm etkileşimli hit alanları kesinlikle `≥ 44×44pt`** olur.
- **Canlı İnteraktif `BrushPreviewCanvas` (`268×72pt`):**
  - Popover'ın en üstünde yer alan gerçek zamanlı `ink-math` + `ink-brushes` önizleme şeridi! Kalınlık, opaklık, basınç, uç keskinliği veya desen kaydırıcıları sürüklendiğinde önceden tanımlı S-eğrisi (veya kullanıcının doğrudan önizleme kutusu içine çizdiği deneme vuruşu) **anında gerçek fırça motoruyla** güncellenir.
- **Yerinde (In-Place) Alt Görünüm Geçişleri (Sıfır Yığılmış Modal!):**
  - **`Advanced` Görünümü:** Kart kapanmadan sola kayarak (`matchedGeometryEffect` / horizontal slide) açılır:
    - **Global `Stability`** (`0..10` kademeli kaydırıcı — *"Tüm kalemlere uygulanır"* bilgi rozeti + `"Önerilen Değere Ayarla"` kısayolu).
    - **`Streamline`** (`0..100%` pürüzsüzleştirme kaydırıcısı — `BrushConfigC.streamline`).
    - **5 Hazır Kaligrafi / Yazım Hissi Ön Ayarı (`WritingFeelPreset`):** `Klasik Dengeli`, `Keskin Kaligrafi`, `Yumuşak Günlük`, `İnce Teknik`, `Akışkan Ekspresif`.
  - **`Palettes` Görünümü:** Renk bölümündeki palet ikonuna basılınca aynı `300pt` kart içinde yerinde `ToolPaletteManagerView` açılır; yeni modal sheet yığılmaz.

### 4.2. Tüm 11 Araç Paneli Detaylı Kontrol Şartnamesi

| # | Araç | Üst Önizleme & `Advanced` | Birincil Kontroller & Aralıklar | Özel Modlar, Anahtarlar & Renk/Kaldır |
|---|---|---|---|---|
| **1** | **Dolma Kalem (`Fountain`)** | Canlı `BrushPreviewCanvas` + `Advanced` (`Stability` + `Streamline` + 5 His Ön Ayarı) | Yüksek çözünürlüklü Kalınlık (`0.1–20.0 pt`, `0.05 pt` ince adım + `±`), Opaklık (`10–100%`), Basınç Hassasiyeti (`0–100%`), **Bipolar Uç Keskinliği (`tipSharpness`: `-100..+100`)** | `Tahminli Çizim` (`predictionEnabled`) anahtarı, Uç Açısı (`0°–180°`) + **`Apple Pencil Pro Barrel Roll Takibi`** anahtarı, Araç-İzole Renk Izgarası, `Kaldır` |
| **2** | **Tükenmez (`Ballpoint`)** | Canlı `BrushPreviewCanvas` + `Advanced` (`Stability` + `Streamline`) | Kalınlık (`0.2–12.0 pt` + `±`), Opaklık (`10–100%`), Sabit / Hafif Hız Tepkisi (`0–30%`) | 3 Çizgi Stili (`Solid` / `Dotted` / `Dashed`), `Tahminli Çizim` anahtarı, Renk Izgarası, `Kaldır` |
| **3** | **Kurşun Kalem (`Pencil`)** | Canlı `BrushPreviewCanvas` (3-turlu LCG grafit dokusu) | Kalınlık (`0.5–20.0 pt` + `±`), Eğim-Gölgeleme Hassasiyeti (`tiltToShade`: `0–100%`), Basınç Opaklığı (`0–100%`) | Grafit Doku Seçici (`İnce HB` / `Yumuşak 2B` / `Kaba Kömür`), Renk Izgarası, `Kaldır` |
| **4** | **Fosforlu (`Highlighter`)** | Canlı `BrushPreviewCanvas` + `Advanced` (`Stability` + `Streamline`) | Kalınlık (`2.0–40.0 pt` + `±`), Opaklık (`10–80%`, varsayılan `35%`) | **`Düz Çizgi Çiz` (`Draw in Straight Line`)** anahtarı, **4 Harmanlama Modu (`Auto` / `Normal` / `Multiply` / `Screen`)**, **`Non-Buildup` Garantisi** (çift-doku alfa birikimsiz), Pastel İzole Renk Izgarası, `Kaldır` |
| **5** | **Maskeleme Bandı (`MaskingTape`)** | Bant Desen Önizleme Şeridi | Bant Kalınlığı (`8–64 pt` + `±`) | **3 Çizim Modu** (`Freehand Draw` / `Straight Line` / `Rectangle`), Desen/Renk Doku Karuseli (kafes, çizgili, noktalı, düz pastel), Global Çalışma Anahtarı: **`Tümünü Gizle` (`All Hidden`) / `Tümünü Göster` (`All Display`)** |
| **6** | **Teknik / Alt Çizgi (`TechnicalUnderline`)** | Canlı Desen `BrushPreviewCanvas` | Kalınlık (`0.3–10.0 pt` + `±`), Opaklık (`10–100%`), **2 Parametrik Kaydırıcı**: `Pattern Spacing` (`0–100`) & `Wave/ZigZag Amplitude` (`0–100`) + `±` | **5 Desen** (`Single` / `Dashed` / `Wave` / `ZigZag` / `Double`), **`Yatay Kilitleme` (`Horizontal Lock`)** anahtarı, Renk Izgarası, `Kaldır` |
| **7** | **Kaligrafi & Suluboya (`Calligraphy` / `Watercolor`)** | Canlı `BrushPreviewCanvas` + `Advanced` | Kalınlık (`0.5–28.0 pt` + `±`), Uç Açısı (`0°–180°` + `Barrel Roll`), Uç İnceliği (`nibThin`: `0.15–0.85`), Suluboya Islaklık & Pigment Kenar (`wetness`, `pigmentEdge`: `0–100%`) | Uç Kuralı (`DownStroke` / `BroadEdge`), Damga Dönüş Modu (`Fixed` / `Random` / `Ahead` / `Period` / `Fluid`), Renk Izgarası, `Kaldır` |
| **8** | **Lazer İşaretçi (`LaserPointer`)** | Canlı Sönümlenme Önizlemesi | Kalınlık (`2.0–14.0 pt` + `±`), **Sönümlenme Süresi (`fadeDurationSec`: `0.5s – 5.0s`)** (`Tail` modunda görünür) | 2 Mod: **`Dot` (Nokta)** vs. **`Tail` (İzli)**, Yüksek Görünürlüklü Lazer Renk Ön Ayarları *(kalıcı yazılmaz, Undo'ya girmez)*, `Kaldır` |
| **9** | **Silgi (`Eraser`)** | Mod Görsel İkonları (3 eşit sütun) | Boyut Kaydırıcısı (`4.0–120.0 pt` + `±`; `Lasso` modunda gizlenir), Uzun Basma Hassasiyeti (`0–100%`) | **3 Mod** (`Stroke` / `Precision` / `Lasso`), Anahtarlar: `Auto-deselect`, `Erase Highlighter Only`, `Erase Tapes`, `Hold-to-Erase`, **`Aktif Katmanı Temizle`** (`Clear Layer`), `Kaldır` |
| **10** | **Kement (`Lasso`)** | Seçim Modu Başlığı | — | **2 Seçim Geometrisi** (`Freehand` / `Boxed`), **5 Nesne Filtresi** (`Handwriting`, `Highlighter`, `Images`, `Text Boxes`, `Masking Tapes`) — bkz. §4.3 Bağlamsal Aksiyon Çubuğu, `Kaldır` |
| **11** | **El Yazısı Güzelleştirme (`HandwritingBeautify`)** | Canlı Önce/Sonra Önizleme Kartı | Düzenlilik Şiddeti (`neatnessStrength`: `0–100%`), Satır Hizalama Kuvveti (`5` kademe: `Zayıf` — `Standart` — `Güçlü`) | Satır içi `Açık/Kapalı` anahtarı, Dinamik Kalınlık Takibi (`dynamicBold`), Yazı Dili / Font Profili seçici |

### 4.3. Kement Seçimi Sonrası Apple-Native Bağlamsal Aksiyon Çubuğu (`LassoContextBar`)

Kement seçimi tamamlandığında 12 öğeli sıkışık bir kaydırma barı yerine **Apple-native 5-Birincil + `•••` Taşma Menüsü** (`UIMenu` / SwiftUI `Menu`) seçim kutusunun hemen üzerinde açılır:

- **5 Birincil Aksiyon (Doğrudan Görünür, her biri `≥ 44×44pt`):**
  1. **`Renk` (`Color`):** Seçili vuruşları toplu yeniden renklendir (`StrokeOpKind::Restyle`).
  2. **`Çoğalt` (`Duplicate`):** Anında ofsetli kopya oluşturur.
  3. **`Sil` (`Delete`):** Yıkıcı (kırmızı) tek adım Undo'lu silme.
  4. **`Kes / Kopyala` (`Cut/Copy`):** Sistem panosu + dahili vektör panosu.
  5. **`AI / Metne Çevir` (`AI / Convert to Text`):** `T-039`/`T-040` el yazısı → metin / LaTeX / `AI Pen` akışı.
- **`•••` İkincil `UIMenu` Aksiyonları:**
  - `Ekran Görüntüsü Al` (`Screenshot` / `Copy Screenshot`)
  - `Materyallere Kaydet` (`Save to Materials`)
  - `Katmana Taşı...` (`Move to Layer` — alt menüde mevcut katman listesi)
  - `Boyutlandır / Döndür` (`Resize / Rotate` — 2×3 `Affine2D` tutamaçları)

---

## 5. Araç Bazlı İzole Renk Paletleri & Tam Ekran Piksel Damlalığı (`PixelEyedropperOverlay`)

### 5.1. Araç Bazlı İzole Palet Kuralı
- Her `BrushKind` (ve isteğe bağlı olarak bireysel kalem slotu) kendi **bağımsız aktif paletine** sahiptir (`ToolPaletteLibrary`).
- Örnek: `Highlighter` varsayılan olarak yumuşak **Pastel / Morandi** paletini, `Fountain` ve `Ballpoint` koyu mürekkep (**Klasik Mürekkep**) paletini, `Laser` yüksek kontrastlı **Neon** paletini taşır. Fosforluya eklenen açık sarı bir swatch, dolma kalemin hızlı renk şeridini asla kirletmez.

### 5.2. Çift Modlu Renk Seçici (`InkColorPickerPopover`)
Aynı `~300pt` popover içinde iki mod arasında tek dokunuşla geçiş yapılır:
1. **Sayfalı Kartela Izgarası (`Swatches Grid`):**
   - Sayfalı renk kartları + sayfa göstergesi; her swatch görselde `28pt`, dokunma hedefinde **`44×44pt`**.
   - Aktif palet adı üstte görünür; `+` ile mevcut rengi ekleme, uzun basma ile `Düzenle / Sil` ve sürükle-bırak sıralama desteklenir.
2. **Özel HSV + `#HEX` Seçici (`Custom HSV Mode`):**
   - **2B Doygunluk-Parlaklık Karesi (`160pt` yükseklik)** + **360° Ton (Hue) Halkası/Çubuğu** + Opaklık kaydırıcısı.
   - Canlı renk önizleme kutusu + **`#HEX` giriş alanı** (`#RRGGBB` / `#RRGGBBAA`) + **`Son / Önceki Renk Geri Al` (`Undo Color`)** düğmesi + tek tık `Aktif Palete Ekle`.

### 5.3. Tam Ekran Piksel Damlalığı (`PixelEyedropperOverlay`)
- Renk seçicideki damlalık düğmesine dokunulduğunda popover geçici olarak gizlenir ve tam ekran `PixelEyedropperOverlay` aktif olur.
- Parmağı veya Apple Pencil'ı tuval üzerinde gezdirirken **`88pt` çaplı büyütülmüş piksel büyüteci (loupe)** + merkez artı işareti (`1:1` Metal 3 tuval + PDF arka plan + görsel kompozit piksel örneklemesi) canlı `#HEX` ve üst/alt eski-yeni renk karşılaştırma halkasıyla gösterilir.
- Kalem/parmak kalktığında örneklenen renk otomatik olarak renk seçiciye ve aktif kaleme uygulanır (`premul RGBA8` olarak `BrushConfigC.rgba_packed` güncellenir).

### 5.4. Adlandırılmış Palet Kütüphanesi (`ToolPaletteLibrary`)
- Kullanıcı sınırsız adlandırılmış palet (palet başına maksimum `50` renk örneği) oluşturabilir, yeniden adlandırabilir, sürükleyip sıralayabilir, varsayılan araca atayabilir ve **`.json` formatında içe/dışa aktarabilir** (`InkForgePaletteV1` şeması).

---

## 6. Editör Kromu, Çoklu Belge Sekmeleri, Yan Paneller & Yüzen Çalışma Katmanları

48+ yetenek, tuvali asla boğmamak için **5 kademeli aşamalı açılım (Progressive Disclosure)** disiplininde düzenlenir: (1) ince sabit çerçeve, (2) yerinde gezilen `300pt` popover'lar, (3) paylaşımlı yeniden boyutlandırılabilir yan yuva, (4) kenara katlanabilen yüzen çalışma araçları, (5) tek haplı Okuma/Odak modu.

### 6.1. Çoklu Belge Sekme Şeridi (`DocumentTabStripView`, yükseklik `36pt`)
- Açık belgeler üstte yatay kaydırılabilir sekme şeridinde listelenir.
- Her sekme: kapatma düğmesi (`×`, genişletilmiş hit alanı), salt-okunur / kasa kilit rozeti (`LockBadge`), belge başlığı, aktif sekme vurgusu ve bağlam menüsü (`UIContextMenu` / `v` oku):
  - `Sekmeyi Kapat` (`Close`)
  - `Sağa Böl` (`Split Right`) / `Alta Böl` (`Split Bottom`)
  - **`Aynı Belgeyi Çift Görünümde Aç` (`Duplicate View` / `Reading in Duplicate`)**
  - `Yeni iPadOS Penceresinde Aç` (`Open in New Window`)

### 6.2. 4-Yönlü Uygulama İçi Bölünmüş Ekran (`SplitWorkspaceView` — `T-023`)
- Aynı pencere içinde yatay veya dikey sürüklenebilir bölme çubuğu (`24pt` etkileşim kanalı, ortada `4×48pt` tutamaç + hızlı yön değiştirme ve kaydırma yönü düğmeleri) ile 2 (veya geniş iPad Pro'da 4-bölmeli) bağımsız tuval yuvası.
- **`Reading in Duplicate`:** Aynı belgenin iki farklı sayfası (ör. soru sayfası + çözüm/formül sayfası) aynı bellek modeline bağlı senkronize iki görünümde açılır; birinde yapılan çizim diğerinde anında yansır.

### 6.3. Yeniden Boyutlandırılabilir 4 Sekmeli Sol/Sağ Yan Panel (`DocumentSidebarView`)
- Tuvalin **Sol (`leading`)** veya **Sağ (`trailing`)** kenarına kenetlenebilir (`sidebarEdge` tek tık geçiş) ve kenar sürükleme tutamacıyla (`240pt..440pt`) serbestçe boyutlandırılır (ayrıca `Sidebar` ↔ `Floating Sheet` görünüm geçişi desteklenir).
- Üstte native `SegmentedControl` ile **4 birleşik sekme**:
  1. **`Küçük Resimler` (`Thumbnails`):** Sayfa ızgarası, sürükle-bırak `LexoRank` yeniden sıralama, toplu seçim (`Tümünü Seç`, `Kopyala`, `Döndür`, `Dışa Aktar`, `Sil`) ve tekil sayfa menüsü.
  2. **`İçindekiler` (`Outline — PDF TOC`):** Genişletilebilir hiyerarşik PDF/özel başlık ağacı, sayfa numarasına göre sıralama, başlık/alt-başlık ekleme.
  3. **`Yer İmleri` (`Bookmarks`):** Canlı arama kutusu, sonuç sayacı, yer imli sayfa kartları.
  4. **`Not Filtresi` (`Notes / Annotations Filter`):** Yalnızca el yazısı, fosforlu veya açıklama içeren sayfaları tek dokunuşla süzer.
- Arama (`FTS5`) ve Ses/Canlı Transkripsiyon (`T-037`/`T-038`) panelleri de tuvali bölmeden aynı yan yuvayı paylaşır.

### 6.4. Kenara Katlanabilir Video/YouTube PiP & Yüzen Çalışma Tarayıcısı (`T-023`)
- **Yüzen Video / YouTube PiP (`FloatingPiPVideoView`):**
  - Köşe yarıçapı `20pt`, serbest sürükleme ve boyutlandırma, oynatma hızı (`0.5x – 3.0x`) ve `±10 sn` sarma.
  - **Kenara Katlama (`Edge-Tuck`):** Tek dokunuşla ekranın sol veya sağ kenarına **`~20×80pt`** boyutunda yarı saydam Liquid Glass kenar kulakçığına (`EdgeTuckTab`) katlanır; ses kesilmeden tam tuval alanı açılır.
  - **1-Tık `Kareyi Tuvale Yakala` (`Frame Capture to Canvas`):** Videonun anlık karesini zaman damgasıyla (`[00:14:22]`) doğrudan aktif not sayfasına görsel olarak ekler!
- **Yüzen Çalışma Tarayıcısı (`FloatingStudyBrowserView`):**
  - Kompakt adres/geri/ileri çubuğu, yer imi/geçmiş sekmesi, sağ-alt boyutlandırma tutamacı (`44×44pt` hit alanı) ve kenara katlanma desteği.

### 6.5. Yüzen Çalışma Hapları & Tuval HUD'ları
- **Yüzen Pomodoro / Kronometre Hapı (`FloatingTimerPill` — `T-042`):** `48pt` yükseklikli Liquid Glass kapsül (`Başlat/Durdur`, monospaced rakamlar `.monospacedDigit()`, `Sıfırla`, `Kapat`); dokununca Pomodoro/Kronometre ayar popover'ı açılır.
- **Yüzen Ses Kapsülü (`FloatingAudioCapsule` — `T-037`):** `~360×54pt` sürüklenebilir kapsül; **`SegmentedAudioScrubber`** ile `15 dakikalık (900 s)` kayıt parçalarını görsel segmentler halinde gösterir, `0.5x–3.0x` oynatma hızı seçici, `±15 sn` atlama ve vuruş-zaman senkron vurgusu sunar.
- **`ZoomLockPill`:** Sol-üst tuval HUD'ı (`100%` + kilit simgesi; dokununca zoom ön ayarları; sonsuz tuvalde tek tık `%100`, çift tık başlangıç noktası).
- **`PageIndicatorPill` + Bağlantı Geri Dönüş Ekmek Kırıntısı:** Sağ-üst tuval HUD'ı (`< 3 / 24 >`) + PDF içi veya belgeler arası köprüden atlandığında yanında beliren **`↩ Önceki Konuma Dön`** hapı (`T-042`).
- **Sonsuz Tuval `SketchRegionLocator` Minimap'ı (`T-021`):** Geniş sonsuz tuvalde kaybolmayı önleyen mini harita ve 4 hızlı atlama komutu (`Son Bölge`, `İlk Bölge`, `Önceki Bölge`, `Sonraki Bölge`).

---

## 7. Çalışma Alanı (Home), 50/50 Not Oluşturma, Şablon Değiştirici & Temiz iPadOS Ayarları

### 7.1. Uyarlanabilir Çalışma Alanı Izgarası (`WorkspaceHomeView` — `T-027`)
- Sabit genişlikli kart hileleri yasaktır. Çalışma alanı `LazyVGrid(columns: [GridItem(.adaptive(minimum: 150, maximum: 220), spacing: 16)])` (veya UIKit `UICollectionViewCompositionalLayout`) kullanarak iPad tam ekran, **Stage Manager**, **Split View** (1/3 – 1/2 – 2/3) ve kompakt iPhone genişliklerine akışkan biçimde uyum sağlar.
- Geniş ekranda (`Regular` width) `NavigationSplitView` kenar çubuğu (Tüm Notlar, Klasörler, Favoriler, Etiketler, Kasa, Çöp Kutusu); kompakt genişlikte alt başparmak erişimli hızlı oluşturma kapsülü (`Yeni Not` + `Sesli Kayıt`) ve alttan açılan oluşturma sheet'i sunulur.
- Tüm kart küçük resimleri `.lnote/thumb.webp` dosyasından `$O(1)$` sürede (`< 15 ms`) arka planda yüklenir.

### 7.2. 50/50 Bölünmüş iPad Not Oluşturma Diyaloğu (`CreateNoteSplitSheet` — `T-028`)
- iPad'de (`Regular` width) yatay **50/50 bölünmüş** modal sheet (kompakt genişlikte temiz tek sütun):
  - **Sol Sütun (%50):** Canlı prosedürel **`TemplatePaperPreviewView`** (kapak ↔ iç kağıt tek tık geçişli yüksek çözünürlüklü vektör önizleme + belge başlığı).
  - **Sağ Sütun (%50):** Tek akışlı `ScrollView` + yapışkan kategori chip'leri (iç içe yatay scroll yığını yok!):
    - Şablon kategorisi (`Temel`, `Eğitim / Cornell`, `Izgara / Noktalı`, `Müzik / Porte`, `İzometrik`, `Özel`)
    - Kağıt rengi (Beyaz, Sıcak Krem `#FFFEEA`, Koyu `#121214`, Özel) — her renk noktası `≥ 44×44pt` dokunma alanlı
    - Çizgi rengi & **Satır Aralığı Kaydırıcısı (`4 mm – 16 mm`, canlı güncelleme)**
    - Sayfa boyutu (`A3`..`A7`, `Letter`, `Legal`, `Sonsuz Tuval`) & Yönelim (`Dikey` / `Yatay`) + `Oluştur` birincil CTA.

### 7.3. Çift Hedefli Editör İçi Şablon Değiştirici (`ChangeTemplateSheet` — `T-028`)
- Editör içinden kağıt şablonu değiştirilirken tek bir belirsiz "Uygula" butonu yerine üst sağda **iki açık hedef CTA** sunulur:
  1. **`Sadece Bu Sayfa` (`Current Page`):** Yalnızca aktif sayfanın `template_spec_json` kaydını günceller.
  2. **`Tüm Sayfalar` (`All Pages`):** Belgedeki tüm prosedürel sayfaları tek bir geri alınabilir işlemde günceller (PDF sayfalarına dokunmaz).

### 7.4. Editör İçi Tek Tık Birleşik Görünüm & Göz Koruma Popover'ı (`AppearanceEyeCarePopover` — `T-016`/`T-028`)
- Klasik iki katmanlı kopuk karanlık mod sürtünmesini (6–7 dokunuşla ana sayfa ayarlarına dönme zorunluluğunu) tamamen ortadan kaldırır!
- Editör üst çubuğundaki tek bir **Görünüm / Göz Koruma** simgesine dokunulduğunda **`AppearanceEyeCarePopover`** açılır:
  1. **Uygulama Teması (`AppColorScheme`):** `Sistem` / `Açık` / `Koyu` (3'lü `SegmentedControl`).
  2. **Bağımsız `Akıllı Koyu Kağıt` (`Smart Dark Paper`) Anahtarı:** Uygulama açık modda olsa bile (veya koyu modda) tek tıkla 0-CPU OKLab ton-koruyucu kağıt/mürekkep terslemeyi açar/kapatır (`T-016` Metal 3 shader, yan yana Açık/Koyu mini önizlemeyle).
  3. **Kesintisiz Kağıt Renk Sıcaklığı Kaydırıcısı (`paperWarmth`: `0.0` Saf Beyaz ↔ `1.0` Sıcak Krem `#FFFEEA`):** Göz yorgunluğunu azaltan canlı GPU kağıt tonu (mürekkep canlılığını bozmadan).
  4. **`Orijinal Açık Kağıtla Dışa Aktar` (`exportWithOriginalLightPaper: Bool`) Anahtarı:** Gece modunda alınan notların PDF/JPEG ihracında temiz beyaz kağıtla çıkmasını varsayılan olarak (`true`) garanti eder.

### 7.5. Temiz 5 Kategorili `NavigationSplitView` Ayarlar & 8–10 Alternatif İkon (`WorkspaceSettingsSplitView` — `T-027`)
- 21 parçalı dağınık ayar ekranı, üstte yer kaplayan promosyon banner'ları ve unutulmuş hata ayıklama dizeleri **kesinlikle yasaktır**.
- Native iPadOS **`NavigationSplitView`** üzerinde yalnızca **5 net kategori**:
  1. **`Görünüm & İkonlar` (`Appearance & Icons`):** Tema, vurgu rengi, varsayılan göz koruma sıcaklığı ve **8–10 yüksek kaliteli küratörlü Alternatif Uygulama İkonu** — `UIApplication.shared.setAlternateIconName(_:)` ile **yeniden başlatmasız (0-restart)** anında değişim.
  2. **`Kalem Kutusu & Apple Pencil Pro` (`Pen Case & Apple Pencil Pro`):** `ToolbarStyle` varsayılanı, Squeeze (`ArcMenu` / `Eraser` / `LastTool`), Double-Tap, Hover önizleme, `PalmRejectionEngine` hassasiyeti (`62/72/82 pt`), Global `Stability`, `ScribbleToErase` ve `Hold-to-Erase`.
  3. **`Kağıt & Varsayılanlar` (`Paper & Defaults`):** Varsayılan kağıt boyutu/şablonu, yeni not kaydırma yönü, `ZoomLock` başlangıç durumu, `exportWithOriginalLightPaper`.
  4. **`Bulut & Senkronizasyon` (`Cloud & Sync`):** `CKSyncEngine` (iCloud), WebDAV / Nextcloud, Google Drive, OneDrive, S3/MinIO hesapları, delta sync durumu ve sürüm geçmişi.
  5. **`Gizlilik & Kasa` (`Privacy & Vault`):** Face ID / Touch ID + Argon2id Kasa kilidi, yerel LAN Wi-Fi transfer anahtarı, çevrimdışı mod kilidi, önbellek yönetimi.

---

## 8. Apple HIG Görsel Tasarım Token'ları, `1:1 pt` / `≥ 44×44pt` Kuralı & Liquid Glass Sistemi

### 8.1. Katı `1:1 pt` Ölçeklendirme & `≥ 44×44pt` Dokunma Hedefi Yasası
- Herhangi bir küresel küçültme çarpanı (ör. `0.84×` dimen hilesi) veya yazı boyutunda sabit `dp`/`px` kullanımı **kesinlikle yasaktır**.
- **Görsel vs. Etkileşim Ayrımı:** Araç çubuğu ikonları, renk daireleri ve kalınlık noktaları görsel olarak **`20–24pt`** zarifliğinde çizilirken; çevreleyen etkileşim alanı (`.frame(minWidth: 44, minHeight: 44).contentShape(Rectangle())` veya UIKit `point(inside:with:)` hit slop) **istisnasız `≥ 44×44pt`** olmak zorundadır.
- **Dynamic Type:** Tüm arayüz metinleri `Font.body`, `.headline`, `.subheadline`, `.caption` veya `UIFontMetrics` tabanlı dinamik ölçekleme kullanır; kronometre/sayfa sayaçları `.monospacedDigit()` uygular.

### 8.2. Tek Kaynak Semantik Tasarım Token'ları (`InkForgeThemeTokens`)

Çoklu tema kuşakları veya 500+ özniteliğin kopyalanması **yasaktır**. Tüm nötr yüzeyler, metin hiyerarşisi ve cam materyalleri tek bir semantik kaynaktan gelir; isteğe bağlı renkli vurgu temaları (`InkBlue`, `ForestGreen`, `DeepIndigo`, `PlumPurple`, `CoralRose`, `GraphiteMono`) **yalnızca 4–6 vurgu token'ını** geçersiz kılar!

| Token Grubu | Swift Semantik Token | Açık Mod (Light) | Karanlık Mod (Dark) | Kullanım Rolü |
|---|---|---|---|---|
| **Marka Vurgu** | `InkTheme.accentPrimary` | `#047AFF` / `#007AFF` | `#0A84FF` | Birincil CTA, aktif araç vurgusu, kaydırıcı dolgu |
| **Vurgu Dolgu** | `InkTheme.accentTintFill` | `#007AFF` (`14%` alfa) | `#0A84FF` (`22%` alfa) | Seçili kalem halkası, aktif kenar çubuğu satırı |
| **Kök Yüzey** | `InkTheme.surfaceCanvasChrome` | `#FFFFFF` (`systemBackground`) | `#0E0F10` | Ana pencere ve belge kromu zemini |
| **Grup Yüzeyi** | `InkTheme.surfaceGrouped` | `#F4F5F7` (`secondarySystemGrouped`) | `#18191B` | Çalışma alanı ve `NavigationSplitView` ayar zemini |
| **Yükseltilmiş Kart** | `InkTheme.surfaceElevated` | `#FFFFFF` | `#252629` | Not kartları, popover alt grupları |
| **Liquid Glass Panel** | `InkTheme.glassPanelMaterial` | iOS 26 `.glassEffect(.regular)` / iOS 17–25 `.ultraThinMaterial` + `#F4F5F5` (`82%`) | iOS 26 `.glassEffect(.regular)` / iOS 17–25 `.ultraThinMaterial` + `#111316` (`82%`) | Yüzer araç çubuğu, kalem kutusu, `300pt` popover'lar, çalışma hapları |
| **Liquid Glass Balon** | `InkTheme.glassCapsuleMaterial` | `.thinMaterial` + `#FFFFFF` (`45%` kenarlık parıltısı) | `.thinMaterial` + `#FFFFFF` (`14%` kenarlık parıltısı) | `54pt` kalem balonu, `ArcMenu`, kenar PiP kulakçığı |
| **Metin Hiyerarşisi** | `textPrimary` / `textSecondary` / `textTertiary` | `#121315` / `#52555A` / `#8A8D93` | `#F5F6F8` / `#B5B8BE` / `#7A7D84` | Başlık, gövde, alt etiket ve zaman damgası |
| **Durum Renkleri** | `statusSuccess` / `statusWarning` / `statusDestructive` | `#1EAD28` / `#FF8D28` / `#EE1E2F` | `#30D158` / `#FF9F0A` / `#FF453A` | Kayıt, senkronizasyon, yıkıcı silme aksiyonları |
| **Ayırıcı Çizgiler** | `dividerSubtle` / `dividerStrong` | `#000000` (`8%` / `16%`) | `#FFFFFF` (`10%` / `18%`) | `0.5pt` kenar dock çizgisi, başlık alt çizgisi |
| **Göz Koruma Kağıdı** | `paperPureWhite` ↔ `paperWarmCream` | `#FFFFFF` ↔ `#FFFEEA` | OKLab Akıllı Koyu (`#121315`) | Sürekli sıcaklık kaydırıcısı + Metal 3 OKLab tersleme |

### 8.3. Köşe Yarıçapı ve Hareket (Motion) Token'ları
- **Köşe Yarıçapları:** Tam Kapsül (`999pt` — yüzer araç çubuğu, haplar, birincil CTA) • **`24pt`** (araç popover'ları, alt sayfalar) • **`20pt`** (yüzen PiP/tarayıcı) • **`14pt`** (çalışma alanı not kartları) • **`10pt`** (ayar grup blokları) • **`6pt`** (seçim çerçeveleri).
- **Animasyonlar:** Tüm kenar kenetlenme, balon daraltma, kalem yükselme (`+6..8pt`) ve yerinde popover geçişleri `UIAccessibility.isReduceMotionEnabled` bayrağına saygı gösterir (Reduce Motion açıkken yay yerine `0.15 s` çapraz geçiş).

---

## 9. Görev Eşleme, Faz Dağılımı ve Sahiplik Matrisi (Dev A İmran ↔ Dev B Süleyman)

### 9.1. UI/UX Faz Dağılım Özeti (`Faz 1 / Faz 2 / Faz 3`)

| Faz | Zaman & Paket | UI Kapsamı (Teslim Edilen Arayüz Yüzeyleri) | Bağlı UI Görevleri |
|---|---|---|---|
| **Faz 1: Çekirdek MVP** | Hf 1–8 · `< 25 MB` | `InkTouchView` + `UIUpdateLink` 1-kare düşük gecikme; Çift `Floating`/`TopSticky` araç çubuğu, Çoklu `CustomPenCase` + 5-katmanlı `PenBarrelView`, 4-kanallı Silgi, 10 yerinde `~300pt` araç popover'ı + canlı `BrushPreviewCanvas`, araca izole Renk Paleti + Piksel Damlalığı, Apple Pencil Pro Squeeze `ArcMenu` + Barrel Roll; Akışkan `Workspace Home`, `UiPreferencesApi`, 5-kategorili `NavigationSplitView` Ayarlar, 8–10 alternatif ikon; 50/50 canlı önizlemeli Not Oluşturma + Çift-CTA Şablon Değiştirici (`< 20 KB` prosedürel kağıtlar) | `T-007`, `T-011`, `T-019`, `T-020`, `T-027`, `T-028` |
| **Faz 2: Pro Tablet v1.0** | Hf 9–18 · `< 45 MB` | 0-CPU OKLab Akıllı Gece Modu shader'ı; Okuma/Odak Modu (`Exit Reading Mode`), Tek-Tık Birleşik Görünüm & Göz Koruma Popover'ı, Sonsuz Tuval `Sketch Locator`, Zoom Kilidi; Çoklu Katman Kompozitörü & Katman Yönetim Paneli; Çoklu Belge Sekme Şeridi, 4-Yönlü Split-Screen (`Reading in Duplicate`), 4-Sekmeli Kenar Çubuğu, Kenara Yaslanan Video PiP + Kare Yakala & Yüzen Tarayıcı, Apple-native `5+•••` Kement Aksiyon Çubuğu | `T-016`, `T-021`, `T-022`, `T-023` |
| **Faz 3: Ekosistem v2.0** | Hf 19–30 · On-Demand | Maskeleme Bandı (`All Hidden / All Display`) çalışma modu; Yüzen Ses Kapsülü + `SegmentedSeekBar` + WidgetKit Live Activity; `AI Pen` / El Yazısı Güzelleştirme Popover'ı & RAG paneli; Yüzen Pomodoro Zamanlayıcı hapı, 6-aşamalı Feynman & FSRS-5/Anki çalışma arayüzü | `T-008`, `T-037`, `T-040`, `T-042` |

### 9.2. Ayrıntılı Bileşen ↔ Görev ↔ Faz Matrisi

Bu tablo, bu belgedeki her UI/UX bileşeninin mevcut **42 görev (`T-001`..`T-042`)** içinde tam olarak hangi faza, hangi göreve ve hangi geliştiriciye ait olduğunu kilitler:

| UI/UX Bileşeni / Özellik | Faz | Bağlı Görev(ler) | Sahip | Hedef Modül / Crate | Sözleşme Dayanağı (`CONTRACTS.md`) |
|---|---|---|---|---|---|
| Dolma `tipSharpness`, Fosforlu 4 Blend, Teknik 5 Desen, Lazer `fadeDuration`, Kaligrafi/Suluboya | **Faz 1** | `T-007` | **Dev A (İmran)** | `crates/ink-brushes/` | Bölüm 2.5 `BrushConfigC::flags` (bit 3..11) + `tip_sharpness` formülü |
| Masking Tape 3 Mod (`Freehand`/`Line`/`Rect`) + `All Hidden / All Display` çalışma modu | **Faz 3** | `T-008` | **Dev A (İmran)** | `crates/ink-brushes/` | Bölüm 2.5 `BrushConfigC::flags` (`TAPE_MODE` bit 8..9) |
| 3 Silgi Modu (`Stroke`/`Precision`/`Lasso`), Highlighter/Tape Filtresi, Kement 5 Filtre Hit-Test | **Faz 1** | `T-011` | **Dev A (İmran)** | `crates/ink-eraser/` | Bölüm 2.5 `EraserSplitDescriptorC` + Bölüm 8 `EraserPreferences`, `LassoFilterMask` |
| 0-CPU OKLab Akıllı Koyu Kağıt & Sürekli Kağıt Sıcaklığı Shader'ı | **Faz 2** | `T-016` | **Dev A (İmran)** | `apple/InkForgeApp/Metal/` | Bölüm 8 `AppearanceEyeCareConfig` |
| `InkTouchView` 240 Hz, `UIUpdateLink` 1-Kare Düşük Gecikme & `Hold-to-Erase` geçici silgi girişi | **Faz 1** | `T-019` | **Dev A (İmran)** | `apple/InkForgeApp/Input/` | Bölüm 2.1 `RawTouchSample` + Bölüm 8 `EraserPreferences` |
| Çift Araç Çubuğu (`Floating`/`TopSticky`), `CustomPenCase`, 5 Katmanlı `PenBarrelView`, 4 Kanallı Silgi, 10 Yerinde `~300pt` Araç Popover'ı + `BrushPreviewCanvas`, İzole Renk Paletleri + `PixelEyedropperOverlay`, Apple Pencil Pro `ArcMenu` / `Barrel Roll` / `Hover` | **Faz 1** | `T-020` | **Dev A (İmran)** | `apple/InkForgeApp/Input/`, `apple/InkForgeApp/HUD/` | Bölüm 8 `ToolbarLayoutConfig`, `CustomPenCaseConfig`, `PenSlotConfig`, `ToolPaletteLibrary` |
| `ZoomLockPill`, `PageIndicatorPill`, `SketchRegionLocator` Minimap, Okuma/Odak Modu (`Exit Reading Mode`), `AppearanceEyeCarePopover` | **Faz 2** | `T-021` | **Dev A (İmran)** | `apple/InkForgeApp/Canvas/`, `apple/InkForgeApp/HUD/` | Bölüm 8 `AppearanceEyeCareConfig`, `ToolbarLayoutConfig` |
| Çoklu Katman Kompozitörü, Katman Yönetim Paneli & `Clear Current Layer` (Undoable) | **Faz 2** | `T-022` | **Dev A (İmran)** | `apple/InkForgeApp/Canvas/` | Bölüm 4.1 `LayerSpecRecord` |
| `DocumentTabStripView`, 4-Yönlü `SplitWorkspaceView` (`Reading in Duplicate`), 4-Sekmeli Sol/Sağ `DocumentSidebarView`, Edge-Tucking `FloatingPiPVideoView` (+ Frame Capture), `FloatingStudyBrowserView` & Apple-native `5+•••` `LassoContextBar` | **Faz 2** | `T-023` | **Dev A (İmran)** | `apple/InkForgeApp/Canvas/` | Bölüm 8 `ToolbarLayoutConfig` (`sidebar_edge`, `sidebar_width_pt`) |
| Uyarlanabilir `WorkspaceHomeView` (`LazyVGrid(.adaptive(minimum: 150))`), SQLite UI Tercih/Kalem Kutusu/Palet Kalıcılığı (`ui_preferences` tablosu), Temiz 5-Kategorili `WorkspaceSettingsSplitView` & 8–10 `setAlternateIconName` | **Faz 1** | `T-027` | **Dev B (Süleyman)** | `crates/ink-storage/`, `apple/InkForgeApp/Workspace/` | Bölüm 8 Tüm Soğuk Yol UI/UX Şemaları + `UiPreferencesApi` |
| 50/50 `CreateNoteSplitSheet` + `TemplatePaperPreviewView`, Çift-CTA `ChangeTemplateSheet` (`Current Page` / `All Pages`), Prosedürel Şablonlar (`< 20 KB`) & Argon2id Kasa | **Faz 1** | `T-028` | **Dev B (Süleyman)** | `crates/ink-storage/`, `apple/InkForgeApp/Workspace/` | Bölüm 8 `AppearanceEyeCareConfig`, `ToolbarLayoutConfig` |
| Yüzen Ses Kapsülü (`FloatingAudioCapsule` + `SegmentedSeekBar`, 15 dk segment + `0.5x–3.0x`), Ses Yan Paneli & WidgetKit Live Activity | **Faz 3** | `T-037` | **Dev B (Süleyman)** | `apple/InkForgeApp/AudioAI/`, `apple/Extensions/LiveActivityExtension/` | Bölüm 5.1 `audio/<ulid>_000.opus` |
| `AI Pen` / El Yazısı Güzelleştirme Popover'ı (`HandwritingBeautify`) & RAG Asistan Paneli | **Faz 3** | `T-040` | **Dev B (Süleyman)** | `apple/InkForgeApp/AudioAI/` | Bölüm 4.2 + Spec 08 4-Katmanlı AI Sözleşmesi |
| Yüzen `FloatingTimerPill` (Pomodoro/Kronometre), 6-Aşamalı Feynman & FSRS-5/Anki Çalışma Arayüzü + Köprü Geri Dönüş Ekmek Kırıntısı | **Faz 3** | `T-042` | **Dev B (Süleyman)** | `apple/InkForgeApp/Study/` | Bölüm 4.2 `DocumentSessionApi` |
