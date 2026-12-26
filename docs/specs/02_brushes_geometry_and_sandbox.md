# Belirtim 02: Birleşik Fırça Motoru, 0-ms Geometrik Tanıma, Vektör Silgi ve Windows Laboratuvarı (`T-007` – `T-012`)

> **Belge Kapsamı:** Bu belirtim, **`inkforge-notes`** projesinin fırça fiziği (`crates/ink-brushes/`), 0-ms ML-siz geometrik tanıma (`DrawnShape`, `ScribbleToErase`), vektör poligon silgi + R-Tree uzamsal indeks (`crates/ink-eraser/`) ve Windows canlı çizim/A-B laboratuvarı (`crates/ink-sandbox/`) görevlerini (**`T-007` .. `T-012`**) **Dev A (Imran)** ve AI ajanı için sıfır belirsizlikle tanımlar.
>
> **Temiz Oda (Clean-Room) İlkesi:** Tüm fırça denklemleri, deterministik LCG saçılım formülü, 0-ms PCA/en-küçük-kareler şekil ve karalama algılayıcıları, `i_overlay` + `rstar` vektör silgi motoru ve Windows `egui` tezgâhı sıfırdan saf Rust olarak tasarlanmıştır. Harici ikililerden birebir kod veya varlık kopyalanmaz; yalnızca genel matematiksel ve mimari dersler sentezlenir.
>
> **Ön Koşul & Çapraz Referanslar:** Bu belirtimdeki tüm görevler `T-001`..`T-005` (`crates/ink-contracts` ve `crates/ink-math`) tipleri üzerine inşa edilir. Tüm fırça bayrakları, parametre aralıkları ve UI palet/kalem kutusu eşlemeleri kanonik [`09_ui_ux_design_system.md`](./09_ui_ux_design_system.md) ve [`CONTRACTS.md`](../CONTRACTS.md) (`BrushConfigC::flags` bit 3..12 + Bölüm 8 Soğuk Yol UI Sözleşmeleri) ile bit-birebir uyumludur.

---

## Alt Sistem Etkileşim Diyagramı (`T-007`..`T-012`)

```mermaid
flowchart TD
    PIPE["ink-math (T-001..T-005): CleanSample & StrokePoint & RibbonTessellator"] --> BRUSH["T-007: Unified Brush Engine (ink-brushes)"]
    BRUSH -->|"Ribbon 24B/56B"| VEC_OUT["Fountain / Ballpoint / Calligraphy / Technical / Highlighter / Dashed"]
    BRUSH -->|"StampInstance 32B"| STP_OUT["Graphite Pencil (3-tur LCG) / Watercolor / SoftBrush"]
    BRUSH -->|"Ephemeral TTL"| LASER["Laser Pointer (NoTail / Tail, Kalici Yazilmaz)"]
    BRUSH --> TAPE["T-008: MaskingTape Study Overlay (Free / Line / Rect, Tap-to-Reveal)"]

    PIPE -->|"Hold Still >= 450 ms"| SHAPE["T-009: 0-ms DrawnShape (PCA/Kasa/Corner, ML YOK)"]
    PIPE -->|"Writing Stroke Ended"| SCRIB["T-010: 0-ms ScribbleToErase (PCA + >=5 Turns + >=75% Ink Hit, ML YOK)"]

    VEC_OUT --> RTREE["T-011: rstar R-Tree Spatial Index"]
    STP_OUT --> RTREE
    TAPE --> RTREE
    SCRIB -->|"Erase Target IDs"| ERASER["T-011: ink-eraser (i_overlay Difference + Whole + Lasso + Affine)"]
    RTREE --> ERASER

    PIPE -.-> LAB["T-012: ink-sandbox (Windows egui/winit Live Drawing & 240Hz A/B Lab)"]
    BRUSH -.-> LAB
    SHAPE -.-> LAB
    SCRIB -.-> LAB
    ERASER -.-> LAB
```

---

## `T-007`: Birleşik Fırça Motoru (`crates/ink-brushes/`)

### 1. Görev Özeti & Kapsam
- **Ne Yapılıyor:** Freenotes-esinli 8+ temel yazı fırçası (Dolma/Akış, Tükenmez, Teknik/Alt Çizgi, Instanced Kurşun Kalem, Fosforlu, Lazer) ile CollaNote'un 57 fırça mimarisinin en güçlü parçalarını (İtalik Kaligrafi, Suluboya/Yumuşak Fırça, 5 rotasyon modu, `RandomAnglePool`, Apple Pencil Pro `rollAngle`) **tek bir veri-güdümlü (data-driven) Rust fırça motorunda** birleştirmek ve [`09_ui_ux_design_system.md`](./09_ui_ux_design_system.md) içindeki her kalem popup'ına kesin geometri/render semantiği sağlamak:
  1. **Dolma / Akış Kalemi (`Fountain` / `Flow`):** Yüksek çözünürlüklü kalınlık haritalaması (UI sürgüsü `10..3000` → logaritmik `0.2..60.0 pt` — 20× hassasiyet) + `T-003` dinamik genişlik + **bipolar uç keskinliği (`tip_sharpness: -100..+100`)** (`nib_thin_ratio`, `min_width_mul`, `max_width_mul` üzerine eşlenir) + başlangıç büyüme uzunluğu (`begin_grow_length_pt`) + basınç (`0..100`) + el yazısı tahmini (`handwriting_prediction`) + Apple Pencil Pro `rollAngle` gerçek zamanlı uç döndürme + popup içi `BrushPreviewCanvas` canlı vuruş önizleme kancası (`render_preview_stroke`).
  2. **Tükenmez Kalem (`Ballpoint`):** Sabit genişlik (basınçtan bağımsız), `Solid` / `Dotted` / `Dashed` çizgi desenleri (`BrushConfigC::flags` `LINE_PATTERN` bitleri `0/1/2`) + `handwriting_prediction`.
  3. **Teknik / Alt Çizgi Kalemi (`TechnicalUnderline`):** Yatay eksen kilidi (`HORIZONTAL_LOCK`, `BrushConfigC::flags` bit 11) + **5 parametrik desen** (`Single`, `Dashed`, `Wave`, `ZigZag`, `Double` — `LINE_PATTERN` bitleri `0/2/3/4/5`) + **2 parametrik kontrol (`pattern_spacing`, `pattern_amplitude` — 7 bağlamsal UI etiketiyle eşli)**.
  4. **İtalik Kaligrafi Kalemi (`ItalicCalligraphy`):** `NibRule::BroadEdge` + `nib_angle_deg` + `nib_contrast` (`nib_thin_ratio`) + Apple Pencil Pro `rollAngle` canlı uç döndürme.
  5. **Grafit Kurşun Kalem (`GraphitePencil`):** `altitude_rad` eğim-gölgeleme (kalem yattıkça genişleyen ve opaklığı yumuşayan grafit gölgeleme eğrisi) + **deterministik 3-turlu Numerical Recipes LCG konumsal saçılımı** (`a = 3877, c = 29573, m = 139968`) + donanım örneklemeli `StampInstance` (32 B) yay-uzunluğu damga üreticisi.
  6. **Fosforlu Kalem (`Highlighter`):** Kendi üzerine binen yarı saydam çizgide alfa birikmesini yok eden **çift-doku `NO_BUILDUP` bayrağı** (`texBase + texActiveStroke`, `T-015` ile sözleşmeli) + `Draw in Straight Line` düz çizgi kilidi (`STRAIGHT_SNAP`, bit 0) + `Solid`/`Dotted`/`Dashed` (`LINE_PATTERN`) + **4 harmanlama modu (`Auto` / `Normal` / `Multiply` / `Screen`)** (`HIGHLIGHTER_BLEND`, `BrushConfigC::flags` bit 3..4).
  7. **Dokulu Suluboya / Yumuşak Fırça (`Watercolor` / `SoftBrush`):** Ön-üretilmiş deterministik **`RandomAnglePool`**, **5 rotasyon modu** (`Fixed` / `Random` / `Ahead` / `Period` / `Fluid`), `cell_opacity`, `stamp_spacing_ratio` (damga adım oranı), kuvvete bağlı opaklık (`opacity_from_force`).
  8. **Kesikli / Noktalı Kalem (`Dashed` / `Dotted`):** Yay-uzunluğu faz akümülatörü (köşelerde kaymayan, eşit aralıklı tire/nokta).
  9. **Geçici Lazer İşaretçi (`LaserPointer`):** `Dot` (`NoTail`) vs `Tail` (`LASER_TAIL`, `BrushConfigC::flags` bit 10) modu + yapılandırılabilir sönümlenme süresi (**`0.5 s – 5.0 s`** / `500..5000 ms`) — **belgeye ve Undo yığınına asla yazılmaz (`ephemeral = true`)!**
  10. **Küresel `Stability` + `Streamline` + 5 Kaligrafi/His Ön Ayarı:** Kalem kutusundaki tüm yazı kalemlerine küresel uygulanan `Stability` (`0..100`, önerilen varsayılan `1`) ve `Streamline` (`0..100`) parametreleri + 5 hazır his ön ayarı (`CalligraphyClassic`, `CalligraphyExpressive`, `SoftRounded`, `CreamyFlow`, `FineNib`), doğrudan `ink-math` yumuşatma parametrelerine (`CleanOptions` / `WidthOptions`) eşlenir.
- **Hangi Mimari Dersten Doğdu:**
  - *Freenotes UX + geometri dersi:* 3-turlu LCG saçılım formülü (`3877`, `29573`, `139968`) sayesinde grafit dokusu yakınlaştırma değişse veya iPad/Android arasında taşınsa bile **0 kareler arası titreme (zero temporal shimmering)** ile özdeş çizilir; Dolma kalemdeki `-100..+100` bipolar uç keskinliği ile `10..3000` yüksek çözünürlüklü sürgü, Fosforlu'daki 4 karışım modu ve Teknik Alt Çizgi Kalemi'nin 5 parametrik stili (`Wave`/`ZigZag`/`Double`) PDF ve ders notu ergonomisini zirveye taşır.
  - *CollaNote dersi:* `Brush` (`altitudeSensitivity`, `velocitySensitivity`, `changeOpacityWithForce`, `cellOpacity`, `pointRate`, 5 rotasyon modu, `RandomAnglePool`), `LaserBrush` (çekirdek+hale) ve fosforlu kalemlerin opak kalemlerden ayrı katmanda (`NO_BUILDUP` / `Multiply`) birleştirilmesi.

### 2. Kesin Dosya & Modül Haritası

```text
crates/ink-brushes/
├── Cargo.toml
└── src/
    ├── lib.rs              # BrushEngine kök dağıtıcı (BrushDescriptor -> BrushRenderOutput)
    ├── descriptor.rs       # BrushKind, BrushDescriptor, BrushCapabilities (bitflags), BlendMode
    ├── scatter.rs          # deterministic_lcg_scatter (a=3877, c=29573, m=139968), RandomAnglePool
    ├── ribbon_brushes.rs   # Fountain, Flow, Ballpoint, ItalicCalligraphy, Highlighter
    ├── pattern_brushes.rs  # TechnicalUnderline (Single/Dashed/Wave/ZigZag/Double) & Dashed/Dotted
    ├── stamp_brushes.rs    # GraphitePencil (tilt shading + LCG) & Watercolor/SoftBrush (5 rotasyon modu)
    ├── laser.rs            # EphemeralLaserState (NoTail / Tail, TTL budama, non-persisted)
    ├── tape.rs             # T-008 MaskingTape
    ├── shape.rs            # T-009 0-ms DrawnShape
    └── scribble.rs         # T-010 0-ms ScribbleToErase
```

**`crates/ink-brushes/Cargo.toml` Bağımlılıkları:**
```toml
[package]
name = "ink-brushes"
version = "0.1.0"
edition = "2021"

[dependencies]
ink-contracts = { path = "../ink-contracts" }
ink-math = { path = "../ink-math" }
bitflags = "2.6"
serde = { version = "1.0", features = ["derive"] }

[dev-dependencies]
proptest = "1.5"
```

### 3. Veri Yapıları & API Sözleşmeleri

```rust
// crates/ink-brushes/src/descriptor.rs
use bitflags::bitflags;
use ink_math::width::{NibRule, WidthSource};

bitflags! {
    #[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
    pub struct BrushCapabilities: u32 {
        const PRESSURE       = 1 << 0;
        const TILT_SHADING   = 1 << 1;
        const ROLL_ANGLE     = 1 << 2;
        const FLAT_NIB       = 1 << 3;
        const STAMP_INSTANCED= 1 << 4;
        const NO_BUILDUP     = 1 << 5; // Çift-doku Porter-Duff (Fosforlu / Suluboya)
        const STRAIGHT_SNAP  = 1 << 6;
        const HORIZONTAL_LOCK= 1 << 7;
        const PATTERN_PARAMS = 1 << 8;
        const EPHEMERAL_TTL  = 1 << 9; // Belgeye kaydedilmez (Lazer)
        const SCRIBBLE_ELIGIBLE = 1 << 10; // Karalayarak silmeyi tetikleyebilir
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BrushKind {
    Fountain,
    Flow,
    Ballpoint,
    TechnicalUnderline,
    ItalicCalligraphy,
    GraphitePencil,
    Highlighter,
    Watercolor,
    SoftBrush,
    DashedPen,
    DottedPen,
    LaserPointer,
    MaskingTape, // T-008
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum StampRotationMode {
    Fixed { angle_rad: f32 },
    Random,
    Ahead,
    Period { period_steps: u32, step_rad: f32 },
    Fluid { angular_damping: f32 },
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum UnderlinePattern {
    Single = 0, // LINE_PATTERN = 0 (Solid/Single)
    Dotted = 1, // LINE_PATTERN = 1 (Ballpoint / Highlighter noktalı)
    Dashed = 2, // LINE_PATTERN = 2
    Wave   = 3, // LINE_PATTERN = 3
    ZigZag = 4, // LINE_PATTERN = 4
    Double = 5, // LINE_PATTERN = 5
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum HighlighterBlendMode {
    Automatic = 0, // Açık sayfada Multiply, koyu sayfada Screen (HIGHLIGHTER_BLEND = 0)
    Normal    = 1, // HIGHLIGHTER_BLEND = 1
    Multiply  = 2, // HIGHLIGHTER_BLEND = 2
    Screen    = 3, // HIGHLIGHTER_BLEND = 3
}

/// Dolma / Akış kalemi için 5 hazır kaligrafi & his ön ayarı (ink-math + width parametrelerine eşlenir).
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BrushFeelPreset {
    CalligraphyClassic,     // Dengeli ince-kalın kontrastı (tip_sharpness=+35, streamline=0.25)
    CalligraphyExpressive,  // Yüksek dinamik uç kontrastı (tip_sharpness=+70, streamline=0.15)
    SoftRounded,            // Yuvarlak/yumuşak el yazısı (tip_sharpness=-40, streamline=0.35)
    CreamyFlow,             // Akışkan yoğun mürekkep (tip_sharpness=0, streamline=0.50)
    FineNib,                // Keskin ince not ucu (tip_sharpness=+55, streamline=0.20)
}

/// BrushConfigC::flags (docs/CONTRACTS.md) bit 3..12 genişletilmiş bayrak maskeleri.
pub mod c_flags {
    pub const STRAIGHT_SNAP: u32         = 1 << 0;
    pub const NON_BUILDUP: u32           = 1 << 1;
    pub const PRESSURE_CONE_85_75: u32   = 1 << 2;
    pub const HIGHLIGHTER_BLEND_MASK: u32 = 0b11 << 3;      // bits 3..4 (0=Auto,1=Normal,2=Multiply,3=Screen)
    pub const HIGHLIGHTER_BLEND_SHIFT: u32 = 3;
    pub const LINE_PATTERN_MASK: u32     = 0b111 << 5;     // bits 5..7 (0=Solid/Single..5=Double)
    pub const LINE_PATTERN_SHIFT: u32    = 5;
    pub const TAPE_MODE_MASK: u32        = 0b11 << 8;      // bits 8..9 (0=Freehand,1=Line,2=Rect)
    pub const TAPE_MODE_SHIFT: u32       = 8;
    pub const LASER_TAIL: u32            = 1 << 10;        // bit 10 (0=Dot, 1=Tail)
    pub const HORIZONTAL_LOCK: u32       = 1 << 11;        // bit 11 (Technical horizontal lock)
    pub const AUTO_DESELECT_HINT: u32    = 1 << 12;        // bit 12 (UI auto-deselect ipucu)
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BrushDescriptor {
    pub kind: BrushKind,
    pub capabilities: BrushCapabilities,
    pub base_width_pt: f32,          // 0.2 .. 60.0 pt (Fountain UI 10..3000 logaritmik eşleme)
    pub color_rgba8: u32,
    pub opacity: f32,                // [0.05, 1.0]
    pub width_source: WidthSource,
    pub nib_rule: NibRule,
    pub nib_angle_deg: f32,
    pub nib_thin_ratio: f32,
    /// Bipolar uç keskinliği [-100, +100] -> min_width_mul / max_width_mul / nib_thin_ratio.
    pub tip_sharpness: i8,
    pub pressure_sensitivity: f32,   // [0.0, 1.0] (UI 0..100)
    pub handwriting_prediction: bool,
    /// Kalem kutusundaki tüm yazı kalemlerine uygulanan küresel stabilite [0..100] + akışkanlık [0..100].
    pub stability_level: u8,
    pub streamline: f32,             // [0.0, 1.0]
    // Flow Pen parametreleri
    pub begin_grow_length_pt: f32,
    pub body_smoothness: f32,
    // Stamp / Graphite / Watercolor parametreleri
    pub stamp_spacing_ratio: f32,    // Ör: Pencil 0.18, Watercolor 0.25, SoftBrush 0.15
    pub cell_opacity: f32,           // Ör: 0.35
    pub altitude_sensitivity: f32,   // Ör: Pencil 0.85
    pub opacity_from_force: bool,
    pub rotation_mode: StampRotationMode,
    pub texture_atlas_id: u16,
    // Highlighter & Technical / Ballpoint parametreleri
    pub highlighter_blend: HighlighterBlendMode,
    pub straight_line_snap: bool,
    pub horizontal_lock: bool,
    pub underline_pattern: UnderlinePattern,
    pub pattern_amplitude: f32,      // [0.0, 1.0] (Genlik veya tire uzunluğu oranı)
    pub pattern_spacing: f32,        // [0.0, 1.0] (Çeyrek-periyot veya boşluk oranı)
    // Laser parametreleri
    pub laser_has_tail: bool,
    pub laser_duration_ms: u32,      // 500 .. 5000 ms (0.5s - 5.0s; vars: 850 ms)
}

pub enum BrushRenderOutput<'a> {
    Ribbon {
        vertices: &'a [ink_contracts::InkRibbonVertex],
        indices: &'a [u32],
        no_buildup: bool,
        blend: HighlighterBlendMode,
    },
    Stamps {
        instances: &'a [ink_contracts::StampInstance],
        no_buildup: bool,
        atlas_id: u16,
    },
    EphemeralLaser {
        trail_vertices: &'a [ink_contracts::InkRibbonVertex],
        trail_indices: &'a [u32],
        head_center: [f32; 2],
        core_radius_pt: f32,
        halo_radius_pt: f32,
    },
}
```

### 4. Matematiksel Denklemler, Sabitler ve Adım Adım Algoritma

#### A. Deterministik 3-Turlu LCG Konumsal Saçılımı (`scatter.rs`)
Her grafit parçacığı $k$ için koordinat/adım bazlı sabit tohum $s_0$:
$$x_0 = \begin{cases} 0.1, & s_0 < 0.0 \\ s_0, & s_0 \ge 0.0 \end{cases}$$
$$x_{n+1} = (3877.0 \cdot x_n + 29573.0) \bmod 139968.0 \qquad (n = 0, 1, 2)$$
$$\text{scatter}(s_0) = \frac{2.0 \cdot x_3}{139968.0} - 1.0 \in [-1.0,\; +1.0]$$
- İkinci ortogonal eksen için tohum $s_0 + 17.31$ (farklı bağımsız tur) kullanılır.
- **`RandomAnglePool` (`[f32; 256]`):** Motor başlatıldığında aynı deterministik LCG ile $[0, 2\pi)$ aralığında 256 açı bir kez üretilir; sıcak yolda `pool[(stroke_hash ^ stamp_idx) & 0xFF]` ile **0 trancendental/RNG maliyetiyle** okunur.

#### B. Grafit Kurşun Kalem Eğim Gölgeleme (`stamp_brushes.rs`)
Kalemin dikey açısı $\phi = \text{clamp}(\text{altitude\_rad},\; 0.15,\; \pi/2)$ olmak üzere yatıklık katsayısı:
$$\tau_{\text{tilt}} = 1.0 - \frac{\phi - 0.15}{\pi/2 - 0.15} \in [0.0,\; 1.0] \qquad (\phi = \pi/2 \Rightarrow 0,\; \phi \le 0.15 \Rightarrow 1)$$
- **Eğimli Genişlik Çarpanı:** $W_{\text{tilt}} = W_{\text{base}} \cdot \bigl(1.0 + 2.8 \cdot \text{altitude\_sensitivity} \cdot \tau_{\text{tilt}}^{1.4}\bigr)$
- **Eğimli Opaklık ve Saçılım:** Kalem yattıkça grafit ucu kâğıdın yüksek dokularına sürtünür:
  $$\alpha_{\text{stamp}} = \text{cell\_opacity} \cdot \text{clamp}(0.25 + 0.75 f,\; 0.15,\; 1.0) \cdot (1.0 - 0.45\,\tau_{\text{tilt}})$$
  $$\text{scatter\_radius} = 0.35 \cdot W_{\text{tilt}} \cdot (0.35 + 0.65\,\tau_{\text{tilt}})$$
- Yay boyunca adım aralığı $\Delta s_{\text{step}} = \max(0.45\text{ pt},\; \text{stamp\_spacing\_ratio} \cdot W_{\text{base}})$; her adımda `1 + floor(2 * τ_tilt)` adet `StampInstance` konumsal LCG saçılımı ile üretilir.

#### C. Suluboya / Yumuşak Fırça 5 Rotasyon Modu (`stamp_brushes.rs`)
Yay-uzunluğu adım $k$, hareket teğet açısı $\theta_k = \operatorname{atan2}(\Delta y, \Delta x)$ için:
1. `Fixed { angle_rad }` $\Rightarrow \psi_k = \text{angle\_rad}$
2. `Random` $\Rightarrow \psi_k = \text{angle\_pool}[(\text{stroke\_seed} + k) \mathbin{\&} 255]$
3. `Ahead` $\Rightarrow \psi_k = \theta_k$
4. `Period { period_steps, step_rad }` $\Rightarrow \psi_k = (k \bmod \max(1, \text{period\_steps})) \cdot \text{step\_rad}$
5. `Fluid { angular_damping }` $\Rightarrow \psi_k = \text{lerp\_angle}(\psi_{k-1},\; \theta_k,\; 1 - \text{angular\_damping})$
- `Watercolor` daima `NO_BUILDUP = true` bayrağı taşır; böylece tek vuruş içinde üst üste binen damgalar kirli koyu lekeler yapmaz, yalnızca ayrı vuruşlar arasında doğal pigment katmanlaşması oluşur.

#### D. Teknik Alt Çizgi Kalemi 5 Deseni (`pattern_brushes.rs`) & Bipolar Dolma Uç Eşlemesi
- **Bipolar Dolma Uç Keskinliği (`tip_sharpness: -100..+100`) ve Küresel `Stability` (`0..100`):**
  - Normalize keskinlik $s = \text{clamp}(\text{tip\_sharpness} / 100.0,\; -1.0,\; +1.0)$ için `min_width_mul = clamp(0.40 - 0.25 * s, 0.12, 0.72)`, `max_width_mul = clamp(2.02 + 0.55 * s, 1.35, 2.75)` ve `nib_thin_ratio = clamp(0.60 - 0.30 * s, 0.25, 0.88)` hesaplanır; `BrushPreviewCanvas` (`~250×66 pt` canlı önizleme) bu değerlerle anında örnek S-eğrisi üretir.
  - UI kalınlık sürgüsü `10..3000` (Dolma) / `1..150` (Tükenmez/Teknik/Lazer) / `1..300` (Fosforlu) logaritmik haritalamayla `0.2..60.0 pt` `base_width_pt` değerine dönüşür.
  - Küresel `stability_level` (`0..100`) ve `streamline` (`0.0..1.0`), `ink-math` `CleanOptions` (`one_euro_min_cutoff = lerp(2.4, 0.45, stability)`, `fit_window_ms = lerp(20.0, 42.0, stability)`) ve `streamline` parametrelerine bağlanır; `BrushFeelPreset` 5 ön ayarı bu alanları tek tıkla doldurur.
- **Teknik Alt Çizgi (`horizontal_lock` & `LINE_PATTERN`):**
  - `horizontal_lock == true` iken (`BrushConfigC::flags` bit 11 `HORIZONTAL_LOCK`) tüm noktaların $y$ koordinatı başlangıç $y_0$ değerine (veya son 120 ms'lik ortalama yatay eksene) kilitlenir.
  - Yay uzunluğu $s \ge 0$, birim normal $\hat{N}(s)$, kalınlık $W = \text{base\_width\_pt}$ için:
    - `Single` (`LINE_PATTERN=0`): Doğrudan merkez eğri.
    - `Dotted` (`LINE_PATTERN=1`, Tükenmez/Fosforlu): Adım $D_{\text{step}} = W \cdot (1.8 + 3.0\,\text{pattern\_spacing})$, dairesel nokta damgaları.
    - `Dashed` (`LINE_PATTERN=2`): Tire uzunluğu $L_{\text{on}} = W \cdot (1.5 + 8.0\,\text{pattern\_amplitude})$, boşluk $L_{\text{off}} = W \cdot (1.0 + 6.0\,\text{pattern\_spacing})$; faz $p = s \bmod (L_{\text{on}} + L_{\text{off}}) < L_{\text{on}}$ iken çiz.
    - `Wave` (`LINE_PATTERN=3`): Genlik $A = W \cdot (0.6 + 3.0\,\text{pattern\_amplitude})$, çeyrek-periyot $Q = W \cdot (1.0 + 4.0\,\text{pattern\_spacing})$, ofset $P'(s) = P(s) + A \sin\!\left(\frac{\pi s}{2 Q}\right) \hat{N}(s)$.
    - `ZigZag` (`LINE_PATTERN=4`): Aynı $A, Q$ ile üçgen dalga $T(u) = \frac{2}{\pi}\arcsin(\sin u)$: $P'(s) = P(s) + A \cdot T\!\left(\frac{\pi s}{2 Q}\right)\hat{N}(s)$.
    - `Double` (`LINE_PATTERN=5`): Yarı aralık $H = W \cdot (0.8 + 2.5\,\text{pattern\_amplitude})$ ile iki paralel şerit: $P(s) + H\hat{N}(s)$ ve $P(s) - H\hat{N}(s)$.
- **`BrushConfigC::flags` Çift Yönlü Kodlama (`encode_c_flags` / `decode_c_flags`):**
  - `HIGHLIGHTER_BLEND` (bit 3..4), `LINE_PATTERN` (bit 5..7), `TAPE_MODE` (bit 8..9), `LASER_TAIL` (bit 10), `HORIZONTAL_LOCK` (bit 11) ve `AUTO_DESELECT_HINT` (bit 12) bit-birebir `docs/CONTRACTS.md` ile uyumludur; yeni C-ABI sürümü gerektirmeden tüm Freenotes-esinli fırça modlarını taşır.

#### E. Geçici Lazer İşaretçi (`laser.rs`)
- Her örnek `(x, y, t_born)` sabit 512 kapasiteli `FixedRing` içinde saklanır.
- Her karede `tick(now_s)` çağrılır: `now_s - t_born > duration_s` olan tüm eski örnekler `pop_front()` ile atılır.
- Kalan her örnek için yaşam oranı $\eta = 1.0 - \frac{\text{now\_s} - t_{\text{born}}}{\text{duration\_s}} \in [0, 1]$:
  - Kuyruk genişliği $w(\eta) = W_{\text{base}} \cdot \eta^{0.8}$, opaklık $\alpha(\eta) = \eta^{1.5}$ (pürüzsüz sönümleme).
  - `NoTail` modunda yalnızca en son konumda parlak çekirdek (`core_radius = 0.45 * W`) ve dış hale (`halo_radius = 1.6 * W`) döndürülür.
  - `LaserPointer` için `is_persistent() -> false` sözleşmesi zorunludur!

### 5. TDD Test Planı & Kabul Kriterleri
- **Birim Testler (`crates/ink-brushes/tests/brushes_tests.rs`):**
  1. `lcg_scatter_exact_determinism_and_bounds`: 10.000 tohum değerinde çıktının daima `[-1.0, 1.0]` aralığında olduğunu, negatif tohumun `0.1`'e sabitlendiğini ve ardışık iki koşuda bit-kesin özdeş olduğunu doğrula.
  2. `graphite_tilt_increases_width_and_softens_opacity`: `altitude = 0.25 rad` (yatık) vs `altitude = 1.50 rad` (dik) karşılaştırmasında yatık modda `size >= 2.0x` ve `opacity < dik_opacity` olduğunu doğrula.
  3. `highlighter_no_buildup_and_straight_snap`: `Highlighter` çıktısında `no_buildup == true` olduğunu; `straight_line_snap == true` iken kıvrımlı 20 noktanın baş-son arası tam düz çizgiye indirgendiğini doğrula.
  4. `underline_all_5_patterns`: `Single`/`Dashed`/`Wave`/`ZigZag`/`Double` modlarının her birinin geçerli sıfır-NaN vertex tamponu ürettiğini, `Double`'ın iki ayrık şerit verdiğini doğrula.
  5. `watercolor_5_rotation_modes`: 5 rotasyon modunun her birinin beklenen açı dağılımını (`Fixed` sabit, `Ahead` teğetle `< 1e-4` fark, `Period` periyodik) ürettiğini doğrula.
  6. `laser_ttl_decay_and_non_persistent`: `duration_ms = 500..5000` iken `t + (duration_ms + 100)ms` anında kuyruğun tamamen boşaldığını (`len == 0`) ve `capabilities.contains(EPHEMERAL_TTL)` olduğunu doğrula.
  7. `bipolar_tip_sharpness_and_c_flags_roundtrip`: `tip_sharpness = -100, 0, +100` değerlerinin `min_width_mul`/`max_width_mul`/`nib_thin_ratio` sınırlarını bozmadan tekdüze değiştiğini ve `encode_c_flags`/`decode_c_flags` ile tüm bit 3..12 (`HIGHLIGHTER_BLEND`, `LINE_PATTERN`, `TAPE_MODE`, `LASER_TAIL`, `HORIZONTAL_LOCK`, `AUTO_DESELECT_HINT`) alanlarının bit-kesin geri döndüğünü doğrula.
  8. `ballpoint_patterns_and_horizontal_lock`: `Ballpoint` için `Solid`/`Dotted`/`Dashed` desenlerinin, `TechnicalUnderline` için ise `horizontal_lock = true` iken tüm çıktı noktalarının $y_0$ ekseninde sabitlendiğini doğrula.
- **Komut:** `cargo test -p ink-brushes`

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** `LaserPointer` vuruşlarını sayfanın kalıcı `Stroke` listesine veya `Undo` yığınına eklemek.
- **YAPMA:** `Highlighter` yarı saydam vuruşunu tek dokuda kendi üzerine Alfa-harmanlamak (kıvrım noktalarında koyu dairesel lekeler oluşur!). `NO_BUILDUP` bayrağını daima aktif tut.
- **YAPMA:** Grafit saçılımında sistem zamanı veya `rand::thread_rng()` kullanmak (zoom/scroll sırasında grafit dokusu "karıncalanır").

---

## `T-008`: Maskeleme Bandı Çalışma Fırçası (`MaskingTape`)

### 1. Görev Özeti & Kapsam
- **Ne Yapılıyor:** Aktif hatırlama (ezber, tıp/hukuk/dil sınav çalışması) için notların veya PDF metinlerinin üzerini kapatan, çalışma sırasında tek dokunuşla açılıp kapanabilen (`hide/reveal`) **Maskeleme Bandı (`MaskingTape`)** nesne ve etkileşim alt sistemini kurmak:
  - **3 Geometri Modu (`TAPE_MODE`, `BrushConfigC::flags` bit 8..9):** `Freehand` (`0` = serbest kalın şerit), `Line` (`1` = başlangıç-bitiş ekseninde sabit kalınlıkta düz bant), `Rect` (`2` = köşegen dikdörtgen blok maske).
  - **Prosedürel Desen & Renk Dokuları:** Düz opak renk (`Solid`), prosedürel desen (`DiagonalStripes`, `PolkaDots`, `CrossHatch`, `PaperGrain` — 64 adet PNG taşımaya gerek yok!) ve özel doku slotu (`TextureSlot(u16)`).
  - **Tekil Dokunuş & Toplu Çalışma API'si:** Her bandın benzersiz `TapeId(u64)`, `is_revealed: bool` (tek dokunuşla aç/kapa), R-Tree sınır kutusu (`AABB`) ve kesin `hit_test(point)` fonksiyonu vardır; ek olarak sayfa genelinde tek dokunuşla **`All Hidden`** (`hide_all_tapes`) / **`All Display`** (`reveal_all_tapes`) çalışma API'si ve PDF dışa aktarım seçeneği (`export_include_tape: bool`) sunulur.
  - **Normal Silgi Koruması:** Standart el yazısı silgisi bantları **asla** silmez; yalnızca `EraseTapes` (`erase_masking_tapes`) filtresi aktifken veya tuvalde uzun-bas -> `Delete Tape` ile silinir.
- **Hangi Mimari Dersten Doğdu:**
  - *Saha dersi:* Üç geometrik bant çizim modu (`Freehand`/`Line`/`Rect`), normal silginin bantları yanlışlıkla silmemesi, toplu `All Hidden`/`All Display` çalışma anahtarı ve dışa aktarımda bant görünürlüğü seçeneği (`export_include_tape`). Paket boyutunu şişiren çoklu PNG bant varlıkları yerine prosedürel vektör desen parametreleri kullanılır.
  - *CollaNote dersi:* `coverTape` aracının normal vuruşlardan ayrı `coveredByTape` / overlay mantığıyla izole edilmesi.

### 2. Kesin Dosya & Modül Haritası

```text
crates/ink-brushes/src/tape.rs     # MaskingTapeEntity, TapeGeometry, TapeStyle, TapeStudyController
```

### 3. Veri Yapıları & API Sözleşmeleri

```rust
// crates/ink-brushes/src/tape.rs
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct TapeId(pub u64);

#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TapeDrawMode {
    Freehand = 0, // BrushConfigC::flags TAPE_MODE = 0
    Line     = 1, // BrushConfigC::flags TAPE_MODE = 1
    Rect     = 2, // BrushConfigC::flags TAPE_MODE = 2
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TapePatternKind {
    Solid,
    DiagonalStripes,
    PolkaDots,
    CrossHatch,
    PaperGrain,
    TextureSlot(u16),
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum TapeGeometry {
    FreeRibbon { centerline: Vec<[f32; 2]>, width_pt: f32 },
    StraightStrip { start: [f32; 2], end: [f32; 2], width_pt: f32 },
    Rect { min_x: f32, min_y: f32, max_x: f32, max_y: f32 },
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MaskingTapeEntity {
    pub id: TapeId,
    pub layer_id: u32,
    pub geometry: TapeGeometry,
    pub fill_rgba8: u32,
    pub pattern: TapePatternKind,
    pub pattern_accent_rgba8: u32,
    pub is_revealed: bool, // false = opak (gizli cevap), true = %15 saydam (açık/görünür)
    pub revealed_opacity: f32, // Vars: 0.15
}

pub struct TapeStudyController {
    tapes: Vec<MaskingTapeEntity>,
    pub export_include_tape: bool,
}

impl TapeStudyController {
    pub fn add_tape(&mut self, tape: MaskingTapeEntity) -> TapeId;
    pub fn remove_tape(&mut self, id: TapeId) -> Option<MaskingTapeEntity>;
    /// En üstteki (son eklenen) eşleşen bandı döndürür (dokunma payı hit_slop_pt = 6.0 / zoom).
    pub fn hit_test(&self, page_pt: [f32; 2], hit_slop_pt: f32) -> Option<TapeId>;
    pub fn toggle_reveal(&mut self, id: TapeId) -> Option<bool>;
    pub fn hide_all_tapes(&mut self);
    pub fn reveal_all_tapes(&mut self);
    pub fn set_all_revealed(&mut self, revealed: bool);
    pub fn aabb_of(tape: &MaskingTapeEntity) -> ([f32; 2], [f32; 2]);
    /// GPU çizimi için bant kapalı poligonunu üçgenler (is_revealed -> alpha = 0.15).
    pub fn tessellate_tape(
        tape: &MaskingTapeEntity,
        out_verts: &mut Vec<ink_contracts::InkRibbonVertex>,
        out_indices: &mut Vec<u32>,
    );
}
```

### 4. Matematiksel Denklemler, Sabitler ve Adım Adım Algoritma
1. **Kesin Hit-Test (`hit_test`):**
   - `Rect`: $x \in [x_{\min} - s,\; x_{\max} + s] \land y \in [y_{\min} - s,\; y_{\max} + s]$.
   - `StraightStrip`: Noktanın $[A, B]$ doğru parçasına Öklid uzaklığı $d(P, \overline{AB}) \le \frac{w}{2} + s$.
   - `FreeRibbon`: Önce hızlı AABB reddi; ardından ardışık merkez segmentleri $[P_i, P_{i+1}]$ için $\min_i d(P, \overline{P_i P_{i+1}}) \le \frac{w}{2} + s$.
   - Çakışan bantlarda en son çizilen (z-order en üstteki) bant seçilir (`tapes.iter().rev()`).
2. **Prosedürel Desen Koordinatları:** Bant gövdesi vertex'lerinde (`InkVertex.uv` veya `InkRibbonVertex.pos` sayfa uzayı koordinatı `/ 16.0`) tekrarlı desen koordinatı üretilir; böylece `T-015` / `T-016` fragment shader'ı sıfır PNG dokusuyla her yakınlaştırmada jilet gibi keskin çizgi/nokta/çapraz desen çizer.
3. **Çalışma Modu Durum Geçişi:**
   - `is_revealed == false`: Tam opak (`alpha = 1.0`), alttaki el yazısını/PDF metnini gizler.
   - `is_revealed == true`: `alpha = 0.15` + kesikli çerçeve (kullanıcı bandın nerede olduğunu hâlâ görür ve tekrar dokunup kapatabilir).

### 5. TDD Test Planı & Kabul Kriterleri
- **Birim Testler (`crates/ink-brushes/tests/tape_tests.rs`):**
  1. `hit_test_all_3_geometries`: `FreeRibbon`, `StraightStrip` (45° eğik) ve `Rect` için iç, kenar-slop ve dış noktalarda kesin `Some(id)` / `None` doğrulaması.
  2. `z_order_topmost_wins`: Üst üste binen 2 bantta dokunmanın son eklenen bandı çevirdiğini doğrula.
  3. `bulk_hide_and_reveal_and_export_flag`: `set_all_revealed(true)` / `false` ile 50 bandın tek seferde değiştiğini doğrula.
  4. `normal_eraser_ignores_tape_contract`: `T-011` entegrasyonunda `EraserContentFilter { erase_highlighter_only: false, erase_masking_tapes: false }` iken bantların silinmediğini, `erase_masking_tapes: true` iken silindiğini doğrula.
- **Komut:** `cargo test -p ink-brushes tape`

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** `MaskingTape`'i sıradan bir `Stroke` gibi ele alıp normal silgiye veya "Clear Handwriting" işlemine maruz bırakmak.
- **YAPMA:** Bant gizlendiğinde (`is_revealed = true`) tamamen `alpha = 0.0` yapıp görünmez kılmak; kullanıcı bandı tekrar kapatmak için nerede olduğunu göremez (`0.15` + ince kontur zorunludur).

---

## `T-009`: 0-ms Saf Geometrik Otomatik Şekil Tanıma (`DrawnShape` — ML YOK!)

### 1. Görev Özeti & Kapsam
- **Ne Yapılıyor:** Kullanıcı bir vuruş çizdikten sonra kalemi kaldırmadan kısa süre sabit tuttuğunda (*hold-to-snap*), **hiçbir makine öğrenmesi (ML) modeli kullanmadan `< 0.5 ms` sürede** vuruşu 11 temiz parametrik geometrik şekilden birine dönüştüren saf geometrik tanıyıcıyı (`DrawnShape`) uygulamak:
  - **Hareketsizlik Algılayıcısı (`HoldStillDetector`):** Kalem hızı $v < 18.0\text{ pt/s}$ (ekran uzayı) ve konum sapması $< 4.0\text{ pt}$ koşulu kesintisiz **`450 ms`** (kullanıcı tarafından `300 / 450 / 600 / 1000 ms` ayarlanabilir) sürdüğünde tetiklenir.
  - **Desteklenen 11 Şekil (`ShapeKind`):** `Line`, `Arrow`, `Arc`, `Circle`, `Ellipse`, `Triangle`, `Square`, `Rectangle`, `Quadrilateral`, `RegularPolygon` (5/6 kenar: Pentagon/Hexagon), `Star` / `Heart` (içbükey çentik *dent* ayrımıyla).
  - **Geometrik Uydurma Çekirdeği:** Taubin/Kåsa en küçük kareler çember uydurma, PCA eksen + elips hatası (`off_ellipse`), Douglas–Peucker + dönüş açısı kümeleme ile köşe (`Corner`) & içbükey çentik (`Dent`) çıkarımı, açı/ızgara (`15°` katları) yapışması (`snap_angle`), canlı önizleme geometrisi, **sürüklenebilir çapa noktaları (`ShapeAnchor`)** ve tek adımda geri alınabilir (`Undo`) ham-vuruş $\leftrightarrow$ şekil dönüşümü.
- **Hangi Mimari Dersten Doğdu:**
  - *CollaNote dersi:* Eski CoreML tabanlı `ShapeDetection` her çizgide ana iş parçacığını **1.5–8 saniye dondurduğu** için kaldırılıp saf geometrik `DrawnShape` (`isClosed`, `corners`, `dents`, `sharpCorners`, `crossings`, `fill`, `aspect`, `roundness`, `offEllipse`, `ellipseFit`, `arrowShaft`) mimarisine geçilmiştir.
  - *Freenotes dersi:* Tanınan şekillerde sürüklenebilir çapa noktası düzenleme (`Anchor Editing`) ve otomatik dolgu (`Auto-fill`) desteği.

### 2. Kesin Dosya & Modül Haritası

```text
crates/ink-brushes/src/shape.rs    # HoldStillDetector, DrawnShapeRecognizer, ShapeFeatures, RecognizedShape, ShapeAnchor
```

### 3. Veri Yapıları & API Sözleşmeleri

```rust
// crates/ink-brushes/src/shape.rs
use ink_contracts::StrokePoint;

#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ShapeKind {
    Line,
    Arrow,
    Arc,
    Circle,
    Ellipse,
    Triangle,
    Square,
    Rectangle,
    Quadrilateral,
    Pentagon,
    Hexagon,
    Star,
    Heart,
}

#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ShapeAnchor {
    pub id: u8,
    pub pos: [f32; 2],
    pub kind: AnchorKind,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AnchorKind {
    Vertex,
    Center,
    RadiusHandle,
    ArcControl,
    ArrowTip,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RecognizedShape {
    pub kind: ShapeKind,
    pub confidence: f32,               // [0.0, 1.0]; eşik >= 0.72
    pub is_closed: bool,
    pub snapped_points: Vec<StrokePoint>, // İdeal geometrik vuruş (genişlik medyanı korunur)
    pub anchors: Vec<ShapeAnchor>,        // Kullanıcı kalemi sürüklerken veya sonradan şekli düzenler
    pub fill_polygon: Option<Vec<[f32; 2]>>,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct HoldDetectorConfig {
    pub hold_duration_s: f64,     // Vars: 0.450 s (450 ms; seçenekler: 0.30, 0.45, 0.60, 1.00)
    pub max_drift_screen_pt: f64, // Vars: 4.0 pt
    pub max_speed_screen_pts: f64,// Vars: 18.0 pt/s
    pub min_stroke_length_pt: f64,// Vars: 16.0 pt (küçük nokta/virgüllerde asla tetiklenmez!)
}

pub struct HoldStillDetector { /* anchor_pos, still_since_s, triggered */ }

impl HoldStillDetector {
    pub fn new(cfg: HoldDetectorConfig) -> Self;
    pub fn reset(&mut self);
    /// Her dokunma veya display-link tick'inde çağrılır; 450 ms hareketsizlik dolduğunda true döner.
    pub fn update(&mut self, screen_pos: [f64; 2], speed_pts: f64, now_s: f64, total_len_pt: f64) -> bool;
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ShapeRecognizerOptions {
    pub snap_angles_deg: f64, // Vars: 15.0° (yatay/dikey/45° hizalama; 0.0 = kapalı)
    pub snap_angle_tol_deg: f64, // Vars: 6.0°
    pub grid_spacing_pt: Option<f64>,
    pub allow_heart_and_star: bool,
}

pub fn recognize_shape(points: &[StrokePoint], opts: ShapeRecognizerOptions) -> Option<RecognizedShape>;
/// Kullanıcı çapa noktasını sürüklediğinde şekli yeniden üretir.
pub fn rebuild_shape_from_anchor(shape: &RecognizedShape, anchor_id: u8, new_pos: [f32; 2]) -> RecognizedShape;
```

### 4. Matematiksel Denklemler, Sabitler ve Adım Adım Algoritma

1. **Ön-İşleme (Uniform Yeniden Örnekleme):**
   - Ham vuruş yay uzunluğu $L < 16\text{ pt}$ veya nokta sayısı $< 4$ ise hemen `None` dön.
   - Yay uzunluğuna göre eşit aralıklı $M = 64$ örnek $Q_0 \dots Q_{63}$ çıkarılır; çap $D = \sqrt{w_{\text{box}}^2 + h_{\text{box}}^2}$.
2. **Kapalı / Açık Sınıflandırma (`is_closed`):**
   - Uç noktalar arası mesafe $d_{\text{end}} = \|Q_{63} - Q_0\|_2$.
   - `is_closed` $\iff d_{\text{end}} \le \max(18.0\text{ pt},\; 0.22 \cdot D)$ **VE** $L \ge 2.2 \cdot D$ (veya son %15'lik kısım başlangıca yaklaşıp kesişiyorsa).
3. **Açık Şekiller (`!is_closed`) — `Line`, `Arrow`, `Arc`:**
   - **Doğruluk Testi (`Line`):** $\text{straightness} = d_{\text{end}} / L$ ve maksimum dik sapma $e_{\text{line}} = \max_k d(Q_k, \overline{Q_0 Q_{63}})$. Eğer $\text{straightness} \ge 0.965$ VE $e_{\text{line}} / D \le 0.045 \implies$ **`Line`** (eğer açı $15^\circ$ katına $\le 6^\circ$ yakınsa hizala!).
   - **Ok Testi (`Arrow`):** Son %35'lik kısımda (veya iki uçta) tek bir keskin geri dönüş köşesi ($\Delta\theta \in [110^\circ, 165^\circ]$) + iki kısa simetrik ok kanadı ($\ell_{\text{head}} \in [0.08 L_{\text{shaft}}, 0.35 L_{\text{shaft}}]$) ve gövde (`arrow_shaft`) doğruluğu $\ge 0.93 \implies$ **`Arrow`** (gövde + $\pm 30^\circ$ ideal ok başı).
   - **Yay Testi (`Arc`):** Taubin/Kåsa çember uydurması (aşağıda) uygulanır; radyal RMSE / $R \le 0.065$ ve tarama açısı $\Delta\phi \in [35^\circ, 305^\circ] \implies$ **`Arc`**.
4. **Kapalı Şekiller (`is_closed`) — Çember/Elips vs. Çokgen/Yıldız/Kalp:**
   - **A. Taubin / Kåsa En Küçük Kareler Çember Uydurma:**
     Merkezlenmiş koordinatlar $\tilde{x}_k = x_k - \bar{x},\; \tilde{y}_k = y_k - \bar{y}$ ve $z_k = \tilde{x}_k^2 + \tilde{y}_k^2$ ile 3×3 doğrusal sistem:
     $$\begin{bmatrix} \sum \tilde{x}_k^2 & \sum \tilde{x}_k \tilde{y}_k & \sum \tilde{x}_k \\ \sum \tilde{x}_k \tilde{y}_k & \sum \tilde{y}_k^2 & \sum \tilde{y}_k \\ \sum \tilde{x}_k & \sum \tilde{y}_k & M \end{bmatrix} \begin{bmatrix} A \\ B \\ C \end{bmatrix} = \begin{bmatrix} \sum \tilde{x}_k z_k \\ \sum \tilde{y}_k z_k \\ \sum z_k \end{bmatrix}$$
     Merkez $c_x = \bar{x} + A/2$, $c_y = \bar{y} + B/2$, yarıçap $R = \sqrt{(A/2)^2 + (B/2)^2 + C}$.
     Radyal hata: $e_{\text{circle}} = \frac{1}{R}\sqrt{\frac{1}{M}\sum (\|Q_k - \mathbf{c}\|_2 - R)^2}$.
     - Eğer $e_{\text{circle}} \le 0.085$ ve keskin köşe sayısı $\le 1 \implies$ **`Circle`**!
   - **B. PCA Tabanlı Elips Uydurma (`Ellipse`):**
     2×2 kovaryans matrisinin özvektörleri $(\mathbf{u}_1, \mathbf{u}_2)$ ana eksen açısını $\psi$ verir; nokta izdüşümleri $(p_k, q_k)$ üzerinden yarı-eksenler $a = \sqrt{2\,\text{Var}(p)}$, $b = \sqrt{2\,\text{Var}(q)}$ (veya max kapsama $a, b$) bulunur. Normalize elips sapması:
     $$e_{\text{ellipse}} = \sqrt{\frac{1}{M}\sum_{k=0}^{M-1} \left(\sqrt{\frac{p_k^2}{a^2} + \frac{q_k^2}{b^2}} - 1\right)^2}$$
     - Eğer $e_{\text{ellipse}} \le 0.095$, $b/a \ge 0.20$ ve keskin köşe $\le 1$: $b/a \ge 0.88$ ise `Circle`, değilse **`Ellipse`**!
   - **C. Köşe & İçbükey Çentik (`Corner` & `Dent`) Kümeleme — Çokgenler, Yıldız, Kalp:**
     - Kapalı yol $\varepsilon = 0.045 \cdot D$ toleransıyla 2B RDP'den geçirilir; $0.08 D$'den yakın ardışık köşeler birleştirilir.
     - Her köşede işaretli dış çarpım $\kappa_i = (V_i - V_{i-1}) \times (V_{i+1} - V_i)$ (poligon saat yönüne göre normalize) ile dışbükey köşeler (`corners`) ve içbükey çentikler (`dents`) ayrılır:
       - **3 köşe, 0 çentik** $\implies$ **`Triangle`**
       - **4 köşe, 0 çentik:** Tüm iç açılar $90^\circ \pm 18^\circ$ ise: kenar oranı $\min/\max \ge 0.85 \implies$ **`Square`**, aksi halde **`Rectangle`** (dikleştirilmiş eksenli); açılar dik değilse **`Quadrilateral`**.
       - **5 köşe, 0 çentik** $\implies$ **`Pentagon`** (düzgün çokgen uydurması); **6 köşe, 0 çentik** $\implies$ **`Hexagon`**.
       - **5 dışbükey köşe + 5 içbükey çentik** (veya öz-kesişimli 5-köşeli pentagram: `crossings == 5`) $\implies$ **`Star`**.
       - **1 belirgin üst içbükey çentik + 1 alt sivri uç** + yüksek yatay simetri ($\ge 0.78$) $\implies$ **`Heart`**.
5. **İdeal Geometri Üretimi:** Tanınan şeklin tüm `snapped_points` noktaları orijinal vuruşun medyan genişliği $W_{\text{med}}$ ile üretilir; `anchors` listesi doldurulur.

### 5. TDD Test Planı & Kabul Kriterleri
- **Birim & Hız Testleri (`crates/ink-brushes/tests/shape_tests.rs`):**
  1. `recognize_all_core_shapes_noisy`: `±3%` el titremesi eklenmiş sentetik `Line`, `Arrow`, `Arc`, `Circle`, `Ellipse`, `Triangle`, `Square`, `Rectangle`, `Pentagon`, `Hexagon`, `Star` ve `Heart` vuruşlarının her birinin **%100 doğru sınıfla** tanındığını doğrula.
  2. `hold_still_detector_450ms_and_cancel_on_move`: 440 ms beklemede `false`, 455 ms'de `true`; 300 ms'de `6 pt` hareket edilirse zamanlayıcının sıfırlandığını doğrula.
  3. `cursive_word_never_snaps`: El yazısı "hello" / "minimum" vuruşunun `recognize_shape(...) == None` döndürdüğünü doğrula.
  4. `latency_under_500us`: 256 noktalı karmaşık kapalı vuruşta `recognize_shape` süresinin `--release` altında **`< 500 µs` (`0.5 ms`)** olduğunu doğrula (CollaNote eski CoreML'in 1.5–8 saniyesine karşı **3000×–16000× daha hızlı!**).
  5. `anchor_drag_updates_geometry`: Dikdörtgenin 1 numaralı köşe çapası sürüklendiğinde `rebuild_shape_from_anchor`'ın güncel dikdörtgeni ürettiğini doğrula.
- **Komut:** `cargo test -p ink-brushes shape`

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** Şekil tanımak için herhangi bir CoreML / ONNX / sinir ağı ağırlığı eklemek (`< 45 MB` paket bütçesi + 0-ms ana iş parçacığı kuralı ihlali).
- **YAPMA:** Kısa noktalama işaretlerinde (`.`, `,`, `-`, $L < 16\text{ pt}$) şekil tanımayı tetiklemek; kullanıcı küçük bir virgül yazıp durakladığında çizgiye dönüşmemelidir.

---

## `T-010`: 0-ms Saf Geometrik Karalayarak Silme (`ScribbleToErase` — ML YOK!)

### 1. Görev Özeti & Kapsam
- **Ne Yapılıyor:** Kullanıcı yazı kalemiyle (Dolma, Tükenmez veya Kurşun Kalem) yanlış yazdığı bir kelimenin üzerini hızlıca ileri-geri karaladığında, **hiçbir ML modeli kullanmadan `< 0.2 ms` içinde** karalamayı algılayıp hem karalama vuruşunu iptal eden hem de alttaki hedef vuruşları tek bir Undo adımında silen **`ScribbleToErase`** algılayıcısını uygulamak:
  - **Baskın Eksen PCA Projeksiyonu (`along_one_line`):** Karalamanın 2×2 kovaryans matrisinden birinci özvektör $\mathbf{e}_1$ (baskın salınım ekseni) ve dik özvektör $\mathbf{e}_2$ çıkarılır.
  - **`>= 5` İleri-Geri Yön Terslenmesi (`turns >= 5`):** Baskın eksen (veya kayan teğet) boyunca en az 5 anlamlı geri dönüş/salınım (`reach >= min_turn_reach_pt`) sayılır.
  - **Mürekkep Kesişim Oranı (`passes_over_ink >= 0.75`):** Salınım kollarının en az **%75'i** alttaki mevcut uygun mürekkep vuruşlarıyla kesişmelidir (**boş kâğıt üzerinde asla tetiklenmez!**).
  - **Kapsayıcı Zarf (`Bounding Envelope`) Teması:** Silinecek hedef vuruşlar, karalamanın daraltılmış kapsayıcı çokgeni / AABB + gerçek segment kesişimiyle doğrulanır.
  - **El Yazısı `m`/`w`/`e`/`8` Sıfır Yanlış Pozitif (Zero False Positives) Garantisi:** Hızlı bitişik el yazısındaki harfler asla karalama sanılıp silinmez!
- **Hangi Mimari Dersten Doğdu:**
  - *CollaNote dersi:* İki eski CoreML karalama modeli 1.5–8 sn donma yarattığı için tamamen atılıp 5 alanlı saf geometrik `ScribbleShape` (`alongOneLine`, `reach`, `turns >= 5`, `passesOverInk >= 0.75`, `countedEveryPass`) ile değiştirilmiştir (`fn 0x1008db6f4`, sabitler `5.0`, `0.75`, `0.5`, `0.4`).
  - *Saha dersi:* Yalnızca yazı kalemleri (Dolma, Tükenmez ve Kurşun kalem) karalama-sil hareketini tetikler ve hedef alır; Fosforlu kalem ve Maskeleme Bandı yanlışlıkla silinmeye karşı korunur.

### 2. Kesin Dosya & Modül Haritası

```text
crates/ink-brushes/src/scribble.rs # ScribbleDetector, ScribbleConfig, ScribbleMetrics, ScribbleDecision
```

### 3. Veri Yapıları & API Sözleşmeleri

```rust
// crates/ink-brushes/src/scribble.rs
use ink_contracts::StrokePoint;

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ScribbleConfig {
    pub min_turns: u32,                // Vars: 5 (en az 5 ileri-geri yön terslenmesi)
    pub min_turn_reach_pt: f64,        // Vars: 8.0 pt (mikro titreşimleri dönüş sayma!)
    pub min_ink_pass_ratio: f64,       // Vars: 0.75 (geçişlerin >= %75'i mevcut mürekkebe değmeli)
    pub min_reversal_angle_deg: f64,   // Vars: 125.0° (ardışık geçiş kolları arasındaki keskin dönüş)
    pub max_progression_ratio: f64,    // Vars: 0.42 (ilerleyici el yazısı 'mmm'/'www' dışlama eşiği!)
    pub max_stroke_duration_s: f64,    // Vars: 3.5 s (çok uzun karalama olmayan çizimleri dışla)
    pub min_bbox_overlap_ratio: f64,   // Vars: 0.35 (hedef vuruşla minimum zarf örtüşmesi)
}

#[derive(Clone, Debug, Default)]
pub struct ScribbleMetrics {
    pub turns: u32,
    pub total_passes: u32,
    pub passes_hitting_ink: u32,
    pub ink_hit_ratio: f64,
    pub along_one_line_ratio: f64,     // λ_1 / (λ_1 + λ_2)
    pub progression_ratio: f64,        // Net ilerleme / toplam yay uzunluğu
}

#[derive(Clone, Debug)]
pub struct ScribbleDecision {
    pub is_scribble: bool,
    pub metrics: ScribbleMetrics,
    pub target_stroke_ids: Vec<u64>,
}

/// R-Tree (T-011) veya basit test sahnesiyle soyutlanan mevcut mürekkep sorgu arayüzü.
pub trait InkHitQuery {
    /// Bir (p0 -> p1) geçiş kolunun kesiştiği tüm silinebilir (Fountain/Ballpoint/Pencil) vuruş ID'lerini toplar.
    fn query_segment_hits(&self, p0: [f32; 2], p1: [f32; 2], radius_pt: f32, out_ids: &mut Vec<u64>);
}

pub fn evaluate_scribble(
    candidate: &[StrokePoint],
    brush_is_eligible: bool,
    query: &dyn InkHitQuery,
    cfg: ScribbleConfig,
) -> ScribbleDecision;
```

### 4. Matematiksel Denklemler, Sabitler ve Adım Adım Algoritma

1. **Ön Filtre (O(1) Erken Çıkış):**
   - `!brush_is_eligible` (ör. Fosforlu, Maskeleme Bandı, Lazer) $\implies$ `is_scribble = false`.
   - `candidate.len() < 10` veya süre $> 3.5\text{ s}$ veya toplam yay uzunluğu $L < 45\text{ pt}$ $\implies$ `false`.
2. **Baskın Eksen PCA Projeksiyonu (`along_one_line`):**
   - Ağırlık merkezi $\boldsymbol{\mu} = \frac{1}{N}\sum P_k$ ve 2×2 kovaryans matrisi $C = \begin{bmatrix} c_{xx} & c_{xy} \\ c_{xy} & c_{yy} \end{bmatrix}$.
   - Kapalı form özdeğerler $\lambda_1 \ge \lambda_2$:
     $$\lambda_{1,2} = \frac{c_{xx} + c_{yy} \pm \sqrt{(c_{xx} - c_{yy})^2 + 4 c_{xy}^2}}{2}$$
   - Baskın eksen birim özvektörü $\mathbf{e}_1$ (ve dik eksen $\mathbf{e}_2$).
   - Her noktanın iki eksendeki izdüşümü: $u_k = (P_k - \boldsymbol{\mu}) \cdot \mathbf{e}_1$, $v_k = (P_k - \boldsymbol{\mu}) \cdot \mathbf{e}_2$.
3. **Salınım Yön Terslenmesi Sayımı (`turns >= 5`) — El Yazısı `m`/`w`/`e` Korumalı!:**
   - **Kritik İçgörü:** Bitişik el yazısında `"mmm"` veya `"www"` harfleri dikey eksende (`e_2`) ileri-geri salınırken, yatay yazım ekseni (`e_1`) boyunca **sürekli tek yönde (monotonik)** ilerler! Gerçek bir karalama ise hedef kelimenin üzerinde **aynı eksen boyunca ileri-geri (geri dönerek)** örtüşür.
   - Hem $\mathbf{e}_1$ hem $\mathbf{e}_2$ ekseni ayrı ayrı taranır: bir eksendeki ekstremumlar (en az `min_turn_reach_pt = 8.0 pt` genlikli yerel min/max geçişleri) çıkarılır; her geçiş kolu (`pass`) $S_j = [P_{a_j}, P_{b_j}]$ olarak kaydedilir.
   - **İlerleyici El Yazısı Dışlama Testi (`progression_ratio`):**
     Ardışık geçiş kollarının orta noktaları $M_0, M_1, \dots, M_{K-1}$ boyunca ortogonal kayma oranı ile net başlangıç-bitiş ilerlemesi ölçülür:
     - **A. Kendi Üzerine Katlanma Oranı:** Karalamanın toplam yay uzunluğu $L$, kapsayıcı eksenel kutusunun (`oriented bounding box`, OBB) çevresi $2(W_{\text{obb}} + H_{\text{obb}})$'nin en az `2.2×` katı olmalıdır (`L / max(D_obb, 1) >= 4.2`). `"mmm"` / `"www"` harflerinde yatay uzunluk büyüdükçe $W_{\text{obb}}$ da büyüdüğü için bu oran düşüktür; ayrıca ardışık geçiş kollarının **aynı 2B bölgeye geri dönme (self-overlap / cross-back)** sayısı kontrol edilir:
     - **B. Geçiş Açı Terslenmesi:** Ardışık geçiş vektörleri $\mathbf{d}_j = P_{b_j} - P_{a_j}$ ve $\mathbf{d}_{j+1}$ arasındaki açı $\angle(\mathbf{d}_j, \mathbf{d}_{j+1}) \ge 125^\circ$ (yani $\hat{\mathbf{d}}_j \cdot \hat{\mathbf{d}}_{j+1} \le -0.5736$) olan gerçek geri-dönüşler sayılır!
     - `"mmm"` ve `"www"` harflerinde ardışık kollar arasındaki açı tipik olarak $45^\circ - 95^\circ$ arasındadır ve yatay projeksiyon $\Delta u_j$ işaret değiştirmez (`turns_along_e1 == 0`)! Gerçek karalamada ise en az 1 eksende `turns >= 5` **VE** `angle >= 125°` olan en az 4 terslenme **VE** ortogonal net ilerleme $d_{\text{end}} / L \le 0.42$ sağlanır.
4. **Mürekkep Kesişim Doğrulaması (`passes_over_ink >= 0.75`):**
   - Her geçiş kolu $S_j$ (`j = 0..total_passes`) için `query.query_segment_hits(P_{a_j}, P_{b_j}, r, &mut hits)` çağrılır.
   - En az 1 uygun hedef vuruşla kesişen kollar `passes_hitting_ink` sayacını artırır.
   - `ink_hit_ratio = passes_hitting_ink / total_passes >= 0.75` (ve en az 1 hedef vuruş $\ge 2$ farklı kol tarafından kesilmişse) $\implies$ **`is_scribble = true`**!
   - Aksi halde (boş kâğıt üzerinde karalama, `passes_hitting_ink == 0`) $\implies$ kesinlikle **`is_scribble = false`**!

### 5. TDD Test Planı & Kabul Kriterleri
- **Birim & Yanlış-Pozitif Testleri (`crates/ink-brushes/tests/scribble_tests.rs`):**
  1. `true_positive_horizontal_and_diagonal_scribble_over_ink`: Mevcut kelime vuruşu üzerinde 6 geçişli yatay ve $35^\circ$ eğik zikzak karalamasının `is_scribble == true` ve doğru `target_stroke_ids` döndürdüğünü doğrula.
  2. `blank_paper_scribble_never_triggers`: Aynı 8 geçişli karalama boş kâğıtta (altta mürekkep yok) çizildiğinde `is_scribble == false` döndürdüğünü doğrula.
  3. `zero_false_positives_cursive_m_w_e_8`: Mevcut metnin yakınına/üstüne çizilen sentetik bitişik el yazısı `"mmm"`, `"www"`, `"eee"`, `"minimum"`, `"888"` vuruşlarının **%0 yanlış pozitif** (`is_scribble == false`) verdiğini doğrula!
  4. `highlighter_and_tape_never_trigger_or_erased`: `brush_is_eligible = false` iken `is_scribble == false`.
  5. `zero_ms_latency_sla`: 150 noktalı karalama adayının değerlendirme süresinin **`< 200 µs`** olduğunu doğrula.
- **Komut:** `cargo test -p ink-brushes scribble`

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** Sadece AABB (sınırlayıcı kutu) örtüşmesiyle mürekkep kesişimini onaylamak; bir kelimenin hemen altına çizilen alt-çizgi/dalga AABB olarak örtüşebilir ama geçiş kolları (`query_segment_hits`) gerçek vuruşa değmez!
- **YAPMA:** Yalnızca dikey eksendeki (`y`) zikzakları sayıp yatay ilerlemeyi (`progression_ratio`) kontrol etmeden silmek — aksi halde `"minimum"` yazan kullanıcı kendi kelimesini siler!

---

## `T-011`: Vektör Poligon Silgi (`crates/ink-eraser/` + `i_overlay`) & `rstar` R-Tree Uzamsal İndeks

### 1. Görev Özeti & Kapsam
- **Ne Yapılıyor:** Tüm sayfa nesnelerini milisaniyenin altında sorgulayan **`rstar` R-Tree uzamsal indeksi** ile birlikte hem **Vektör Silgi Motorunu** hem de **Kement (Lasso) Seçimi + Afin Dönüşümü** `crates/ink-eraser/` içinde kurmak:
  1. **Tam-Vuruş Silgisi (`Stroke` / `WholeStroke`):** Silgi kapsülü ile kesişen vuruşları R-Tree'den çekip tek hamlede kaldırır.
  2. **Hassas Vektör Dilimleme Silgisi (`Precision` / `PrecisionSlice`):** **`i_overlay`** (`OverlayRule::Difference`, `FillRule::NonZero`, `SCALE = 100.0` `i64` sabit nokta hassasiyeti) kullanarak vuruşun kapalı dış poligonundan (`T-005` `build_closed_outline_polygon`) silgi kapsül poligonunu kesin olarak çıkarır; alttaki PDF veya kâğıt şablonuna **hiç dokunmadan** vuruşu temiz, delik-destekli alt-poligonlara (`SlicedPolygonMask`) veya bölünmüş alt-vuruşlara böler! Uzun vuruşlarda performans için **48 noktalı `chunk` bazlı daraltma** uygular.
  3. **Kement Alan Silgisi (`Lasso` / `LassoArea`), 2 İçerik Filtresi & Katmanı Temizleme Kancası:**
     - **2 İçerik Filtresi (`EraserContentFilter`):** `erase_highlighter_only` (yalnızca fosforlu) ve `erase_masking_tapes` (maskeleme bantlarını silmeye izin ver — varsayılan `false`, normal silgi bantları korur). UI tarafında `EraserPreferences` soğuk-yol sözleşmesiyle (`docs/CONTRACTS.md` Bölüm 8) senkronizedir.
     - **Basınca Duyarlı / Geçici Silgi:** $r_{\text{eraser}} = r_{\text{base}} \cdot (0.6 + 0.9 f)$ + `AUTO_DESELECT_HINT` (bit 12 — tek vuruş bitince önceki kaleme dönüş ipucu).
     - **Geri Alınabilir `Clear Layer` Kancası (`prepare_clear_layer`):** Seçili `layer_id` üzerindeki tüm vuruş ve/veya bant kimliklerini R*-Tree'den atomik toplayıp `ClearLayerPayload` döndürür; böylece `T-022`/`T-026` Undo yığını tek adımda katmanı temizleyip geri alabilir.
  4. **Kement (Lasso) Seçimi & Yerinde Afin Dönüşüm:** Serbest poligon (`Freehand` — ray-casting `point-in-polygon` + segment kesişimi) ve dikdörtgen (`Boxed`), **5 nesne filtresi (`LassoFilterMask`: `Handwriting`, `Highlighter`, `Images`, `TextBoxes`, `MaskingTapes`)**, kısmi vuruş kırpma seçeneği ve **genişlik-korumalı afin dönüşüm matrisi** (`w_new = clamp((w - 2.0) * sx + 2.0, 2.0, 252.0)`).
- **Hangi Mimari Dersten Doğdu:**
  - *Freenotes dersi:* `libclipper2.so`'nun `SCALE = 100.0`, `Difference`, `FillRule::NonZero` sabit-noktalı poligon kırpma kararlılığı, `dejenere Δx²+Δy² <= 1.0` çizgi guard'ı ve `strokePointListApplyingThis` içindeki `2.0..252.0 pt` genişlik kıskacı (agresif küçültmede vuruşların `0 pt` olup kaybolmasını önler).
  - *CollaNote dersi:* Kısmi silgi sonrası tek vuruşun birden çok alt-parçaya (`SplitStrokeResult`) bölünmesi ve 5 filtreli kement seçimi.
  - *Rust Modernizasyonu:* C++ Clipper2 yerine saf Rust `i_overlay` (Vatti tarama-çizgisi tabanlı, Clipper2'den 2–4× hızlı, sıfır C++ FFI) + `rstar` R*-Tree.

### 2. Kesin Dosya & Modül Haritası

```text
crates/ink-eraser/
├── Cargo.toml
└── src/
    ├── lib.rs              # EraserEngine ve LassoEngine kök dışa aktarımları
    ├── spatial.rs          # PageSpatialIndex (rstar::RTree<IndexedEntity>, AABB + segment sorguları)
    ├── polygon_slice.rs    # i_overlay OverlayRule::Difference, SCALE=100.0 i64 sabit-nokta, kapsül poligonu
    ├── eraser.rs           # EraserMode (Whole/Precision/Lasso), EraserFilter, PressureEraserState
    └── lasso.rs            # LassoSelector (Freehand/Rect, point-in-polygon, 5 filtre) & apply_affine_transform
```

**`crates/ink-eraser/Cargo.toml` Bağımlılıkları:**
```toml
[package]
name = "ink-eraser"
version = "0.1.0"
edition = "2021"

[dependencies]
ink-contracts = { path = "../ink-contracts" }
ink-math = { path = "../ink-math" }
ink-brushes = { path = "../ink-brushes" }
i_overlay = "1.9"
rstar = "0.12"
bitflags = "2.6"
serde = { version = "1.0", features = ["derive"] }

[dev-dependencies]
criterion = "0.5"
proptest = "1.5"
```

### 3. Veri Yapıları & API Sözleşmeleri

```rust
// crates/ink-eraser/src/spatial.rs
use rstar::{AABB, RTree, RTreeObject};

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum EntityKind {
    Handwriting,
    Highlighter,
    Tape,
    TextFrame,
    Image,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct IndexedEntity {
    pub id: u64,
    pub layer_id: u32,
    pub chunk_index: u32, // Uzun vuruşlarda 48 noktalı chunk alt-indeksi
    pub kind: EntityKind,
    pub min: [f32; 2],
    pub max: [f32; 2],
}

impl RTreeObject for IndexedEntity {
    type Envelope = AABB<[f32; 2]>;
    fn envelope(&self) -> Self::Envelope {
        AABB::from_corners(self.min, self.max)
    }
}

pub struct PageSpatialIndex {
    tree: RTree<IndexedEntity>,
}

impl PageSpatialIndex {
    pub fn new() -> Self;
    pub fn bulk_load(items: Vec<IndexedEntity>) -> Self;
    pub fn insert(&mut self, item: IndexedEntity);
    pub fn remove(&mut self, item: &IndexedEntity) -> bool;
    pub fn query_aabb(&self, min: [f32; 2], max: [f32; 2]) -> Vec<IndexedEntity>;
    pub fn query_capsule(&self, p0: [f32; 2], p1: [f32; 2], radius_pt: f32) -> Vec<IndexedEntity>;
}
```

```rust
// crates/ink-eraser/src/eraser.rs
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EraserMode {
    Stroke,    // Tam-vuruş silgisi
    Precision, // i_overlay OverlayRule::Difference hassas vektör dilimleme
    Lasso,     // Kement alanı silgisi
}

/// EraserPreferences soğuk-yol sözleşmesindeki 2 içerik filtresiyle birebir eşleşir.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EraserContentFilter {
    pub erase_highlighter_only: bool, // true -> yalnızca EntityKind::Highlighter silinir
    pub erase_masking_tapes: bool,    // false (varsayılan) -> MaskingTape korunur
}

impl EraserContentFilter {
    pub fn allows(self, kind: EntityKind) -> bool {
        if self.erase_highlighter_only {
            return kind == EntityKind::Highlighter;
        }
        match kind {
            EntityKind::Handwriting | EntityKind::Highlighter => true,
            EntityKind::Tape => self.erase_masking_tapes,
            EntityKind::TextFrame | EntityKind::Image => false,
        }
    }
}

/// Undoable "Clear Layer" aksiyonu için R*-Tree'den toplanan atomik geri alma yükü (T-022/T-026).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ClearLayerPayload {
    pub layer_id: u32,
    pub removed_stroke_ids: Vec<u64>,
    pub removed_tape_ids: Vec<u64>,
}

pub fn prepare_clear_layer(
    index: &mut PageSpatialIndex,
    layer_id: u32,
    include_tapes: bool,
) -> ClearLayerPayload;

/// Kement seçim şekli (Freehand vs Boxed) & 5-türlü LassoFilterMask (CONTRACTS.md Bölüm 8).
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LassoGeometryMode {
    Freehand,
    Boxed,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LassoFilterMask {
    pub handwriting: bool,
    pub highlighter: bool,
    pub images: bool,
    pub text_boxes: bool,
    pub masking_tapes: bool,
}

/// i_overlay Boole farkı sonucu kalan kapalı vektör şekilleri (dış kontur + olası iç delikler).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SlicedPolygonShape {
    pub outer: Vec<[f32; 2]>,
    pub holes: Vec<Vec<[f32; 2]>>,
}

#[derive(Clone, Debug)]
pub struct PrecisionEraseOutcome {
    pub stroke_id: u64,
    pub did_intersect: bool,
    pub remaining_shapes: Vec<SlicedPolygonShape>, // Boşsa vuruş tamamen silinmiştir!
}

/// Sabit nokta ölçeği: 100.0 (0.01 pt çözünürlük, Freenotes Clipper2Lib ile parite).
pub const FIXED_POINT_SCALE: f64 = 100.0;

pub fn slice_stroke_polygon(
    subject_shapes: &[SlicedPolygonShape],
    eraser_capsule: &[[f32; 2]],
) -> (bool, Vec<SlicedPolygonShape>);

// crates/ink-eraser/src/lasso.rs
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct AffineTransform2D {
    pub pivot: [f32; 2],
    pub translate: [f32; 2],
    pub scale: [f32; 2],
    pub angle_rad: f32,
    pub allow_exceed_max_width: bool, // false -> [2.0, 252.0] pt kıskacı
}

pub fn apply_affine_to_stroke_points(points: &mut [ink_contracts::StrokePoint], tf: AffineTransform2D);
pub fn point_in_polygon_even_odd(pt: [f32; 2], poly: &[[f32; 2]]) -> bool;
```

### 4. Matematiksel Denklemler, Sabitler ve Adım Adım Algoritma

#### A. Silgi Kapsül Poligonu & `i_overlay` Boole Farkı (`polygon_slice.rs`)
1. **Dejenere Segment Koruması:** Ardışık iki silgi noktası $P_0, P_1$ için $\|P_1 - P_0\|_2^2 \le 1.0\text{ pt}^2$ ise kapsül yerine $P_1$ merkezli $R_{\text{eraser}}$ yarıçaplı 16-köşeli düzgün daire poligonu oluşturulur. Aksi halde $P_0 \to P_1$ stadyum/kapsül (iki uçta 8'er noktalı yarım daire + iki teğet kenar, saat yönünün tersi CCW) üretilir.
2. **Tutarlı Sabit-Nokta Dönüşümü (`i64`, `SCALE = 100.0`):**
   - Freenotes'taki `frinta` vs `fcvtzs` tutarsızlığını tekrarlamadan **her yerde** tek kural uygulanır:
     $$X_{\text{int}} = \text{round}(x \cdot 100.0)\text{ as } \texttt{i64}, \qquad Y_{\text{int}} = \text{round}(y \cdot 100.0)\text{ as } \texttt{i64}$$
   - `i_overlay::core::overlay::Overlay::with_contours` ile:
     - `subject_shapes` -> `ShapeType::Subject` (dış halkalar CCW, delikler CW),
     - `eraser_capsule` -> `ShapeType::Clip`,
     - İşlem: `overlay.overlay(OverlayRule::Difference, FillRule::NonZero)`.
   - Dönen şekiller tekrar `/ 100.0` ile `f32` sayfa koordinatlarına çevrilir; alanı $< 0.05\text{ pt}^2$ olan mikro-toz artıklar (*sliver artifacts*) temizlenir.
3. **Kesişim Tespiti (`did_intersect`):**
   - Çıktı şekil sayısı, toplam nokta sayısı veya toplam işaretli alan $|A_{\text{after}} - A_{\text{before}}| > 10^{-3}\text{ pt}^2$ değiştiyse `did_intersect = true` döner (gereksiz Undo kaydı ve GPU yeniden teselasyonu yapılmaz!).
4. **Basınca Duyarlı Yarıçap:**
   $$R_{\text{eff}} = R_{\text{base}} \cdot \text{clamp}(0.60 + 0.90\,f,\; 0.50,\; 1.60)$$

#### B. Kement Seçimi & Genişlik-Korumalı Afin Dönüşüm (`lasso.rs`)
1. **İki Aşamalı Kement Seçimi:**
   - Önce kement poligonunun AABB'si ile `PageSpatialIndex::query_aabb` çalıştırılır.
   - `LassoFilterFlags` (5 bit: `HANDWRITE | HIGHLIGHTER | TEXT | IMAGE | TAPE`) ile tür süzülür.
   - Aday vuruşların `StrokePoint` noktalarının oranı (tam seçimde $\ge 1$ nokta içeride veya kenar kesişimi; kısmi kırpma modunda `i_overlay` `OverlayRule::Intersect` + `Difference` ile vuruş iç/dış olarak ikiye bölünür!) değerlendirilir.
2. **Yerinde Afin Dönüşüm + Genişlik Kıskacı (`apply_affine_to_stroke_points`):**
   Her `StrokePoint` $(x, y, w)$ için:
   $$x' = (x + t_x) - p_x, \qquad y' = (y + t_y) - p_y$$
   $$x_{\text{new}} = (x'\cos\theta - y'\sin\theta)\cdot s_x + p_x, \qquad y_{\text{new}} = (x'\sin\theta + y'\cos\theta)\cdot s_y + p_y$$
   $$w_{\text{scaled}} = (w - 2.0)\cdot |s_x|, \qquad w_{\text{new}} = \begin{cases} 2.0, & w_{\text{scaled}} \le 0.0 \\ 252.0, & w_{\text{scaled}} > 250.0 \land \neg\text{allow\_exceed\_max} \\ w_{\text{scaled}} + 2.0, & \text{diğer} \end{cases}$$

### 5. TDD Test Planı & Kabul Kriterleri
- **Birim & Stres Testleri (`crates/ink-eraser/tests/eraser_tests.rs`):**
  1. `precision_slice_splits_stroke_into_two_clean_islands`: Yatay `[0..100, y=50, w=8]` şeridinin ortasından (`x=50, r=10`) dikey silgi geçirildiğinde `did_intersect == true` ve tam **2 ayrık** geçerli dış poligon döndüğünü, toplam alanın beklentiyle `< 1%` uyuştuğunu doğrula.
  2. `precision_slice_punches_hole_in_wide_stroke`: Kalın `w = 40 pt` şeridin tam ortasına `r = 6 pt` dairesel silgi vurulduğunda `outer` + 1 adet `hole` döndüğünü doğrula.
  3. `rtree_10000_strokes_query_under_100us`: 10.000 vuruşluk yoğun sayfada tek silgi kapsülü R-Tree sorgusunun **`< 100 µs`** sürdüğünü doğrula.
  4. `highlighter_only_and_tape_only_isolation`: `erase_highlighter_only: true` modunda dolma kalem ve bantların dokunulmadığını; `erase_masking_tapes: false` iken bantların korunduğunu, `true` iken bantların silindiğini ve `prepare_clear_layer` çıktısının yalnızca hedef `layer_id` nesnelerini topladığını doğrula.
  5. `lasso_affine_width_clamp_and_rotation_roundtrip`: `0.01×` küçültmede genişliğin asla `2.0 pt` altına düşmediğini, `500×` büyütmede `252.0 pt` tavanında kaldığını ve `+90°` ardından `-90°` dönüşün `< 1e-4 pt` hata ile geri döndüğünü doğrula.
- **Komut:** `cargo test -p ink-eraser --release`

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** Silgiyi tüm sayfadaki vuruşlar üzerinde lineer $O(N)$ döngüyle denemek; her zaman önce `PageSpatialIndex` (`rstar`) ile adayları daralt!
- **YAPMA:** PDF veya arka plan şablonunu silgi Boole işlemine sokmak; silgi yalnızca aktif mürekkep/bant katmanındaki vektör nesnelerine uygulanır.
- **YAPMA:** Kement sürüklemesi sırasında her 120 Hz karede `apply_affine_to_stroke_points` çalıştırıp orijinal noktaları tekrar tekrar döndürmek (kayan nokta birikimli sapma yaratır!). Sürükleme boyunca GPU önizleme matrisi kullan; kesin dönüşümü yalnızca bırakma (`Ended`) anında bir kez uygula.

---

## `T-012`: Windows Canlı Çizim & A/B Laboratuvarı (`crates/ink-sandbox/` — `egui` / `winit`)

### 1. Görev Özeti & Kapsam
- **Ne Yapılıyor:** Hem **Dev A (İmran / `@imran-1453`)** hem **Dev B (Süleyman / `@Suleyman-k`)** Windows bilgisayarlarda çalıştığı için, fiziksel Mac veya iPad'e ihtiyaç duymadan tüm `ink-math`, `ink-brushes` ve `ink-eraser` hattını gerçek zamanlı olarak test edip görselleştirecek masaüstü geliştirici tezgâhını (`crates/ink-sandbox/`, **`eframe` / `egui` / `winit`**) kurmak!
  - **Canlı Çizim Tuvali:** Windows fare, dokunmatik ekran veya Wacom/Surface kalem (varsa basınç/eğim, yoksa fare hız-kuvvet sentezi) ile anında çizim + tekerlek yakınlaştırma (`0.25× .. 8.0×`) + sağ tık/boşluk tuşuyla kaydırma.
  - **240 Hz CSV/JSON Vuruş Tekrar Oynatıcı (`ReplayController`):** `T-006` fikstürlerini veya gerçek iPad kayıtlarını `1.0×`, `0.25×` ağır çekim veya tek-örnek (`step +1 / -1`) modunda canlı oynatma; gecikmeli `ForceUpdate` olaylarını gerçek zamanlı enjekte etme.
  - **Açılıp Kapatılabilir Hata Ayıklama Katmanları (Debug Overlays):**
    1. Ham dokunma noktaları (`RawTouchSample` — kırmızı noktalar),
    2. Yumuşatılmış merkez eğri (`Fit` / `Window` / `1€` — mavi çizgi),
    3. Sol/sağ ofset normalleri ve kenar düğümleri (`left_edge` / `right_edge` — yeşil/turuncu),
    4. Katlanma budama (`Trim`) ve `45°` bölme noktaları (`split_indices` — mor baklavalar),
    5. 3B RDP tarafından korunan (`kept`) vs. atılan noktalar (`discarded`),
    6. `chunkSize = 48` donmuş parça sınırları (dönüşümlü renkli vurgular) + canlı kuyruk (`live_tail`) + tahmin kuyruğu (`predicted`),
    7. Canlı **`µs / örnek` gecikme histogramı** (`mean`, `p50`, `p99`, `max`), genişlik/kuvvet/hız zaman grafiği (`egui_plot` veya özel sparkline) ve 0-ms `DrawnShape` / `ScribbleToErase` teşhis paneli!
  - **Yan Yana Canlı A/B Karşılaştırma Modu:** Sol tuvalde **Motor A** (ör. `Fit ±30 ms + Trim`) ve sağ tuvalde **Motor B** (ör. `OneEuro + Patch` veya `NoSmoothing`) aynı canlı vuruş veya aynı 240 Hz kayıt üzerinde senkronize kamera ile kıyaslanır; ayrıca tek tıkla **12-Senaryolu Ablasyon Tablosu** (`T-006`) çalıştırılır!
- **Hangi Mimari Dersten Doğdu:**
  - *CollaNote DK2 dersi:* `DrawingKit2VC` içindeki 9 sekmeli mühendislik tezgâhı (`CleanTab`, `WidthTab`, `SimplifyTab`, `CentreLineTab`, `OutlineTab`, `LiveReplay`, `EngineCompareCard`, `BenchTab`) olmadan 240 Hz mürekkep fiziği kör uçuşa döner. Biz aynı mühendislik süper gücünü Windows üzerinde doğrudan Rust ile çalıştırarak geliştirme hızını 5× artırıyoruz.

### 2. Kesin Dosya & Modül Haritası

```text
crates/ink-sandbox/
├── Cargo.toml
└── src/
    ├── main.rs             # eframe::run_native giriş noktası (Windows 120 FPS VSync / Immediate)
    ├── app.rs              # SandboxApp durum makinesi (Sekmeler: LiveDraw, Replay, ABCompare, ToolsLab, Bench)
    ├── canvas_widget.rs    # Etkileşimli tuval, kamera (zoom/pan), egui::Mesh (InkRibbonVertex -> Vertex) dönüştürücü
    ├── overlays.rs         # Normaller, fold/trim, 45° split, RDP kept/dropped, chunk sınırları çizicisi
    ├── replay.rs           # 240 Hz CSV/JSON yükleyici, zamanlayıcı, scrub sürgüsü, adım-adım oynatma
    ├── inspector_panel.rs  # CleanOptions / WidthOptions / SimplifyOptions / OutlineOptions / BrushDescriptor canlı sürgüleri
    └── telemetry_panel.rs  # µs/örnek gecikme histogramı, p50/p99 göstergesi, genişlik-kuvvet grafiği, 12-senaryo tablosu
```

**`crates/ink-sandbox/Cargo.toml` Bağımlılıkları:**
```toml
[package]
name = "ink-sandbox"
version = "0.1.0"
edition = "2021"

[dependencies]
ink-contracts = { path = "../ink-contracts" }
ink-math = { path = "../ink-math" }
ink-brushes = { path = "../ink-brushes" }
ink-eraser = { path = "../ink-eraser" }
eframe = "0.29"
egui = "0.29"
serde_json = "1.0"
```

### 3. Veri Yapıları & API Sözleşmeleri

```rust
// crates/ink-sandbox/src/app.rs
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SandboxTab {
    LiveDraw,       // Tüm fırçalar + Maskeleme Bandı + DrawnShape + Scribble + Silgi + Kement
    Replay240Hz,    // CSV/JSON 240 Hz tekrar oynatma + adım-adım scrub
    AbCompare,      // Senkronize Sol (A) vs Sağ (B) motor karşılaştırma
    BenchMatrix,    // 12-senaryolu ablasyon kıyaslama tablosu
}

#[derive(Copy, Clone, Debug, Default)]
pub struct DebugOverlayFlags {
    pub show_raw_samples: bool,
    pub show_centerline: bool,
    pub show_normals_and_edges: bool,
    pub show_folds_and_splits: bool,
    pub show_rdp_kept_vs_dropped: bool,
    pub show_chunk_boundaries: bool,
    pub show_rtree_aabbs: bool,
    pub show_latency_hud: bool,
}

#[derive(Copy, Clone, Debug)]
pub struct CanvasCamera {
    pub pan_page: [f32; 2],
    pub zoom: f32, // [0.25, 8.0]
}

impl CanvasCamera {
    pub fn screen_to_page(&self, screen: egui::Pos2, rect: egui::Rect) -> [f32; 2];
    pub fn page_to_screen(&self, page: [f32; 2], rect: egui::Rect) -> egui::Pos2;
}

/// InkRibbonVertex + u32 indekslerini doğrudan egui::epaint::Mesh'e dönüştürür (sıfır özel OpenGL/DirectX kodu!).
pub fn append_ribbon_mesh_to_egui(
    verts: &[ink_contracts::InkRibbonVertex],
    indices: &[u32],
    camera: &CanvasCamera,
    rect: egui::Rect,
    override_color: Option<egui::Color32>,
    out_mesh: &mut egui::epaint::Mesh,
);
```

### 4. Matematiksel Denklemler, Sabitler ve Adım Adım Algoritma
1. **Sıfır-Gecikmeli Fare/Kalem Örnekleme (`canvas_widget.rs`):**
   - `egui` işaretçi olaylarından (`PointerMoved`, `PointerButton`) `std::time::Instant` ile yüksek çözünürlüklü `timestamp_s: f64` üretilir.
   - Farede basınç sensörü olmadığından `input_kind = TouchInputKind::Mouse as u8` (`force = 0.0`) gönderilir ve `T-003` hız-kuvvet sentezi (`0.45 -> 0.15`) otomatik devreye girer; ayrıca test için klavye `Shift` + kaydırma ile sentetik kuvvet (`0.0 .. 1.0`) manuel enjekte edilebilir.
2. **240 Hz Replay Zamanlayıcısı (`replay.rs`):**
   - `playback_time_s += frame_dt_s * playback_speed` (`0.1× .. 2.0×`).
   - `event.timestamp_s <= playback_time_s` olan tüm `Touch` ve `EstimatedForce` olayları tam kronolojik sırada `LiveStrokePipeline`'a beslenir; her birinin `Instant::now()` süresi mikrosaniye cinsinden halka histograma (64 kova: `0..320 µs`, adım `5 µs`) yazılır.
3. **Senkronize A/B Karşılaştırması (`AbCompare`):**
   - Tek `CanvasCamera` sol ve sağ paneller arasında paylaşılır; sol panelde yakınlaştırma/kaydırma yapıldığında sağ panel birebir piksel-hizalı hareket eder.
   - Kullanıcı sol panelde çizim yaparken aynı `RawTouchSample` akışı eşzamanlı olarak hem `Engine A` hem `Engine B` boru hattına verilir; alt şeritte fark metrikleri (`Δ kept_points`, `Δ mean_us`, `Δ vertices`, `Δ self_intersections`) canlı gösterilir.
4. **Araçlar Laboratuvarı Entegrasyonu:**
   - Üst araç çubuğunda `T-007` (tüm 12+ fırça, bipolar `tip_sharpness`, `HIGHLIGHTER_BLEND`, `LINE_PATTERN`, `HORIZONTAL_LOCK`, `LASER_TAIL` `0.5s–5.0s`, küresel `Stability` + `Streamline` + 5 his ön ayarı), `T-008` (Maskeleme Bandı `TAPE_MODE` + tek tıkla `All Hidden / All Display`), `T-009` (Hold-to-Snap Şekil + çapa sürükleme), `T-010` (Karalayarak Silme canlı teşhis rozeti: `turns`, `ink_hit_ratio`), ve `T-011` (`Stroke`/`Precision`/`Lasso` silgi + `erase_highlighter_only`/`erase_masking_tapes` + `Freehand`/`Boxed` kement + 5'li `LassoFilterMask` + Döndür/Ölçekle) doğrudan fare ile test edilir.

### 5. TDD Test Planı & Kabul Kriterleri
- **Birim & Başsız (Headless) Doğrulama Testleri (`crates/ink-sandbox/tests/sandbox_tests.rs`):**
  1. `camera_screen_page_roundtrip`: `zoom ∈ {0.25, 1.0, 4.0, 8.0}` ve rastgele `pan_page` değerlerinde `page_to_screen(screen_to_page(p))` farkının `< 1e-4 px` olduğunu doğrula.
  2. `ribbon_mesh_to_egui_conversion`: `InkRibbonVertex` ve indeks listesinin geçerli `egui::Mesh` (tüm indeksler `< vertices.len()`, `Color32` RGBA kanalları birebir eşleşik) ürettiğini doğrula.
  3. `replay_controller_exact_event_ordering`: `delayed_force_jitter_240hz.json` kaydını `ReplayController` ile sonuna kadar koşturduğunda, doğrudan `T-006` batch koşusuyla birebir aynı `kept_point_count` ve `vertex_count` verdiğini doğrula.
  4. `ab_compare_runs_two_independent_pipelines`: Motor A (`Fit ±30ms`) ve Motor B (`Off`) üzerinde aynı fikstür koşturulduğunda iki motorun farklı `kept_point_count` ve `mean_us` raporladığını doğrula.
- **Doğrulama Komutları (Windows):**
  ```powershell
  cargo test --locked -p ink-sandbox --features gui
  cargo clippy --locked -p ink-sandbox --features gui --all-targets -- -D warnings
  cargo run --locked -p ink-sandbox --release --features gui
  ```
- **Görsel Kabul Kriterleri:** Uygulama Windows 10/11 üzerinde `< 1 sn` içinde açılır, 240 Hz fikstür oynatırken arayüz 60+ FPS akıcı kalır, tüm 8 debug katmanı ve yan yana A/B karşılaştırma hatasız çalışır.
- **Elle Deneme (zorunlu, ekrana bakarak):** Pencere açılır ve her fırçayla çizilir; elle çizilen üçgen, kare, daire ve ok düzgün şekle dönüşür; silgi sürüklerken anında siler ve temas etmediği çizgiye dokunmaz; geri al çalışır. `cargo check` veya yalnızca pencerenin açılması bu maddeyi karşılamaz.

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** `ink-sandbox` crate'inin herhangi bir `egui` veya `winit` bağımlılığını `ink-math`, `ink-brushes`, `ink-eraser` veya `ink-contracts` içine sızdırmak! Bağımlılık yönü kesinlikle tek yönlüdür: `ink-sandbox -> {ink-contracts, ink-math, ink-brushes, ink-eraser}` (iOS `.xcframework` derlemesi `ink-sandbox`'ı asla derlemez).
- **YAPMA:** Her `egui` çerçevesinde tüm geçmiş vuruşları sıfırdan `RibbonTessellator` ile yeniden üçgenlemek; yalnızca aktif çizilen vuruşun canlı kuyruğunu güncelle, bitmiş vuruşların `egui::Mesh` önbelleğini yeniden kullan.
