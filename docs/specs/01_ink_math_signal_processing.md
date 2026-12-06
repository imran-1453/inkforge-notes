# Belirtim 01: Mürekkep Matematiği, 240 Hz Sinyal İşleme ve Geometri Hattı (`T-001` – `T-006`)

> **Belge Kapsamı:** Bu belirtim, **`inkforge-notes`** projesinin Rust çekirdek mürekkep motorunun (`crates/ink-contracts/` ve `crates/ink-math/`) ilk 6 görevi olan **`T-001` .. `T-006`** için **Dev A (Imran)** ve Antigravity AI ajanına sıfır belirsizlikle doğrudan uygulanabilir mühendislik şartnamesi sunar.
>
> **Temiz Oda (Clean-Room) İlkesi:** Tüm veri yapıları, denklemler, sabitler ve test senaryoları; yüksek frekanslı dijital mürekkep sistemlerinin (Freenotes 240 Hz örnekleme/koni-açısı basınç sınırlama ve CollaNote DK2 8 aşamalı sıfır-faz sinyal işleme mimarilerinin) akademik ve mimari sentezinden sıfırdan özgün Rust kodu olarak tasarlanmıştır. Harici ikililerden birebir kod kopyalanmaz; yalnızca platform-bağımsız, doğrulanabilir matematiksel ilkeler uygulanır.
>
> **Ortak Sözleşme Bağımlılığı:** Çapraz-crate ve Swift/Metal C-ABI paylaşılan tipleri [`docs/CONTRACTS.md`](../CONTRACTS.md) ile birebir hizalıdır (`RawTouchSample` 48 B, `CleanSample` 40 B, `StrokePoint` 24 B, `InkVertex` 56 B, `InkRibbonVertex` 24 B, `StampInstance` 32 B, `StrokePatchHeader` 48 B, `BrushConfigC` 48 B).

---

## Mimari Bütünlük ve Veri Akış Diyagramı (`T-001`..`T-006`)

```mermaid
flowchart LR
    RAW["RawTouchSample (240 Hz Coalesced + Predicted + Est. Force)"] --> MERGE["T-002: Ekran-Uzayi Birlestirme (0.2 pt / 100 ms)"]
    MERGE --> SMOOTH["T-002: 3-Kanalli Filtre (Konum: Fit +-30ms | Kuvvet/Hiz: Window +-20ms)"]
    SMOOTH --> RECON["T-003: 120 ms Gecikmeli Kuvvet Uzlastirma (Unfrozen Tail Ring)"]
    RECON --> WIDTH["T-003: 4-Kaynak Genislik + |dw/ds|<=0.3 + Dual Nib + 85/75 deg Koni Guard"]
    WIDTH --> RDP["T-004: Cevrimici 3B (x, y, lambda*r) RDP (tol=0.2 pt, windowLimit=64)"]
    RDP --> CENTER["T-005: Catmull-Rom (alpha=0.5) / Cubic (reach=1/3) + Adaptive Simpson"]
    CENTER --> RIBBON["T-005: Degisken Genislikli Serit (Fold Trim/Patch + 45 deg Split)"]
    RIBBON --> VTX["T-001: InkVertex (56 B) / InkRibbonVertex (24 B) -> Shared Ring"]
    RAW -.-> BENCH["T-006: 240 Hz Sentetik Kalibrasyon & Criterion SLA (<60 us/ornek)"]
    VTX -.-> BENCH
```

---

## `T-001`: Rust `ink-contracts` & `ink-math` Crate Mimarisi, `#[repr(C)]` Bellek Yerleşimleri ve Sıfır-Tahsisat (Zero-Allocation) Sıcak Yol Disiplini

### 1. Görev Özeti & Kapsam
- **Ne Yapılıyor:** Tüm çalışma alanının paylaşacağı C-ABI uyumlu `#[repr(C)]` temel veri yapılarını barındıran `crates/ink-contracts` crate'i ile 240 Hz sıcak yolda (`hot path`) tek bir dinamik bellek tahsisatı (`malloc`/`Box`/`Vec::push` yeniden boyutlandırma) yapmadan çalışabilen sabit kapasiteli arena/halka tampon (`FixedRing`, `ChunkArena`) altyapısını ve `crates/ink-math` crate iskeletini kurmak.
- **Hangi Mimari Dersten Doğdu:**
  - *Freenotes dersi:* `libclipper2.so` içindeki `FDMetalStrokeVertex` (`56 B`, 14 float) + `SimpleVertex` (`20–24 B`) ikili vertex yerleşimi, sıkı `20–24 B` vuruş noktası hizalaması ve `libforecast.so` içindeki her karede heap tahsis eden `std::vector<std::vector<double>>` darboğazından kaçınma gereksinimi.
  - *CollaNote DK2 dersi:* `DK2Sample` (19 UIKit özelliği, `rollAngle`, `estimationUpdateIndex`) giriş verisinin sıcak yolda kompakt bir `InSample` yapısına indirgenmesi ve `PBStrokePoint` kalıcı şemasında genişlik hesaplandıktan sonra isteğe bağlı kuvvet/eğim alanlarından tasarruf edilmesi.
  - *iPadOS + Rust Güvenlik Kuralı:* `[profile.release]` içinde `panic = "unwind"` korunarak FFI `catch_unwind` -> `InkFfiStatus::InternalPanic (-99)` bariyeri üretimde aktif kalır; ek savunma derinliği olarak tüm sıcak yol crate'lerinde `#![cfg_attr(not(test), deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used))]` derleme zamanı zorunluluğu getirilir.

### 2. Kesin Dosya & Modül Haritası

```text
crates/ink-contracts/
├── Cargo.toml
└── src/
    ├── lib.rs              # Crate seviyesi lintler (#![deny(clippy::indexing_slicing, ...)]) ve re-export
    ├── hot_path.rs         # RawTouchSample (48 B), CleanSample (40 B), StrokePoint (24 B), InkVertex (56 B), InkRibbonVertex (24 B), StampInstance (32 B), StrokePatchHeader (48 B), BrushConfigC (48 B)
    ├── touch.rs            # TouchPhase, TouchInputKind, TouchFlags, ForceUpdate yardımcı sabitleri
    ├── color.rs            # Rgba8, LinearRgba, BrushBlendMode
    ├── error.rs            # InkError / InkFfiStatus (FFI uyumlu #[repr(i32)] hata kodları)
    └── layout_checks.rs    # Compile-time static_assertions (size_of, align_of, offset_of!)

crates/ink-math/
├── Cargo.toml
└── src/
    ├── lib.rs              # Pipeline kök dışa aktarımları, sıkı lint politikası
    ├── arena.rs            # FixedRing<T, N>, ScratchSlab, ChunkBuffer (sıfır heap sıcak yol)
    ├── vec2.rs             # Vec2 (f64 / f32), sağlam hypot, clamp, safe_normalize, smoothstep
    ├── options.rs          # InkPipelineOptions (CleanOptions, WidthOptions, SimplifyOptions, CentreLineOptions, OutlineOptions)
    └── pipeline.rs         # LiveStrokePipeline çekirdek durum makinesi (T-002..T-005 bağlayıcısı)
```

**`crates/ink-contracts/Cargo.toml` Bağımlılıkları:**
```toml
[package]
name = "ink-contracts"
version = "0.1.0"
edition = "2021"

[dependencies]
bytemuck = { version = "1.18", features = ["derive", "min_const_generics"] }
serde = { version = "1.0", features = ["derive"], optional = true }
static_assertions = "1.1"

[features]
default = ["serde"]
serde = ["dep:serde"]
```

**`crates/ink-math/Cargo.toml` Bağımlılıkları:**
```toml
[package]
name = "ink-math"
version = "0.1.0"
edition = "2021"

[dependencies]
ink-contracts = { path = "../ink-contracts" }
bytemuck = "1.18"
kurbo = "0.11"
serde = { version = "1.0", features = ["derive"] }

[dev-dependencies]
criterion = { version = "0.5", features = ["html_reports"] }
proptest = "1.5"
serde_json = "1.0"
csv = "1.3"
```

### 3. Veri Yapıları & API Sözleşmeleri

Her `#[repr(C)]` yapı **sıfır örtük dolgu baytı (zero implicit padding)** kuralıyla hizalanır; böylece `bytemuck::Pod` ve `Zeroable` türetmeleri UB (Undefined Behavior) riski olmadan derlenir ve Metal `device` tamponlarına doğrudan `memcpy`/zero-copy bağlanır:

```rust
// crates/ink-contracts/src/hot_path.rs — docs/CONTRACTS.md §2 ile %100 bit-birebir hizalı!
use bytemuck::{Pod, Zeroable};

pub mod touch_flags {
    pub const NONE: u16 = 0;
    pub const ESTIMATED_FORCE: u16 = 1 << 0;
    pub const ESTIMATED_ALTITUDE: u16 = 1 << 1;
    pub const HAS_ROLL: u16 = 1 << 2;
    pub const HOVER: u16 = 1 << 3;
    pub const RULER_GUIDED: u16 = 1 << 4;
}

#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TouchPhase {
    Began = 0,
    Moved = 1,
    Ended = 2,
    Cancelled = 3,
    Predicted = 4,
}

#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TouchInputKind {
    Stylus = 0,
    Finger = 1,
    Mouse = 2,
    Trackpad = 3,
}

/// 48 bayt, 8-bayt hizalı, sıfır örtük dolgu.
/// Swift InkTouchView (T-019) -> C-ABI (T-013) -> ink-math (T-002) doğrudan aktarım yapısı.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct RawTouchSample {
    pub x: f32,                       // +0x00 (4 B) Sayfa koordinat sisteminde X (PDF pt)
    pub y: f32,                       // +0x04 (4 B) Sayfa koordinat sisteminde Y (PDF pt)
    pub force: f32,                   // +0x08 (4 B) Normalize kalem basıncı [0.0, 1.0] (tahmini ise ESTIMATED_FORCE biti)
    pub altitude: f32,                // +0x0C (4 B) Kalem yükseklik açısı (rad: 0=yatay, π/2=dik)
    pub azimuth: f32,                 // +0x10 (4 B) Kalem yönelim açısı (rad: [-π, π])
    pub roll_angle: f32,              // +0x14 (4 B) Apple Pencil Pro barrel roll ([0, 2π]; destek yoksa 0.0)
    pub timestamp_sec: f64,           // +0x18 (8 B) Monotonik zaman damgası (saniye)
    pub estimation_update_index: u64, // +0x20 (8 B) Apple Pencil estimationUpdateIndex (yoksa 0)
    pub phase: u8,                    // +0x28 (1 B) TouchPhase: 0=Began, 1=Moved, 2=Ended, 3=Cancelled, 4=Predicted
    pub input_kind: u8,               // +0x29 (1 B) TouchInputKind: 0=Stylus, 1=Finger, 2=Mouse, 3=Trackpad
    pub flags: u16,                   // +0x2A (2 B) touch_flags::*
    pub zoom_scale: f32,              // +0x2C (4 B) Aktif viewport zoom ölçeği (> 0.0)
}

/// Gecikmeli gerçek kuvvet/eğim güncellemesi (ink_update_force -> ForceReconciler).
/// 24 bayt, 8-bayt hizalı, sıfır dolgu.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct ForceUpdate {
    pub estimation_update_index: u64, // +0x00 (8 B)
    pub real_force: f32,              // +0x08 (4 B) [0.0, 1.0]
    pub real_altitude: f32,           // +0x0C (4 B)
    pub real_azimuth: f32,            // +0x10 (4 B)
    pub update_flags: u32,            // +0x14 (4 B) bit0: force_final, bit1: altitude_final, bit2: azimuth_final
}
```

```rust
// crates/ink-contracts/src/hot_path.rs (devam)

/// 3-kanallı filtreleme (T-002) ve genişlik/kıskaç (T-003) ara çıktısı.
/// 40 bayt, 4-bayt hizalı, sıfır örtük dolgu.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct CleanSample {
    pub x: f32,          // +0x00 (4 B) Yumuşatılmış sayfa X
    pub y: f32,          // +0x04 (4 B) Yumuşatılmış sayfa Y
    pub vx: f32,         // +0x08 (4 B) Analitik/yumuşatılmış hız X (pt/s)
    pub vy: f32,         // +0x0C (4 B) Analitik/yumuşatılmış hız Y (pt/s)
    pub force: f32,      // +0x10 (4 B) Uzlaştırılmış & temizlenmiş kuvvet [0.0, 1.0]
    pub radius: f32,     // +0x14 (4 B) Hesaplanmış yarıçap (width / 2.0, |dw/ds| <= 0.3 sonrası)
    pub altitude: f32,   // +0x18 (4 B)
    pub azimuth: f32,    // +0x1C (4 B)
    pub roll_angle: f32, // +0x20 (4 B)
    pub flags: u32,      // +0x24 (4 B) bit0=FROZEN, bit1=PENDING_FORCE, bit2=SHARP_CORNER
}

/// Bellek içi kompakt kalıcı vuruş noktası (3B RDP sonrası, SIMD ve binary codec dostu).
/// 24 bayt, 4-bayt hizalı, sıfır örtük dolgu.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct StrokePoint {
    pub x: f32,           // +0x00 (4 B) Sayfa uzayı X (PDF pt)
    pub y: f32,           // +0x04 (4 B) Sayfa uzayı Y (PDF pt)
    pub width: f32,       // +0x08 (4 B) Önceden pişirilmiş tam çizgi kalınlığı (pt; yarıçap = width * 0.5)
    pub force: f32,       // +0x0C (4 B) [0.0, 1.0] (vektör kalemde disk codec'te isteğe bağlı atlanır)
    pub tilt_packed: u32, // +0x10 (4 B) Paketli (altitude_u10 | azimuth_u11<<10 | roll_u11<<21)
    pub dt_micros: u32,   // +0x14 (4 B) Önceki noktadan geçen mikrosaniye (ses timeOffset & delta codec)
}
```

```rust
// crates/ink-contracts/src/hot_path.rs (GPU köşe ve yama yapıları)

/// Tam özellikli 56-bayt (14 x 4 B) GPU vuruş köşesi (Metal 3 / GLES 3.2 parite).
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct InkVertex {
    pub pos: [f32; 2],    // +0x00 (8 B) Sayfa uzayı (x, y)
    pub normal: [f32; 2], // +0x08 (8 B) Birim dış normal (AA kenar yumuşatma)
    pub uv: [f32; 2],     // +0x10 (8 B) (u: yay uzunluğu / genişlik, v: [-1, +1] kenar mesafesi)
    pub color: [f32; 4],  // +0x18 (16 B) Premultiplied doğrusal RGBA
    pub width: f32,       // +0x28 (4 B) Yerel çizgi kalınlığı (pt)
    pub arc_length: f32,  // +0x2C (4 B) Kümülatif yay uzunluğu (kesikli/doku fazı)
    pub edge_aa: f32,     // +0x30 (4 B) Analitik kenar mesafesi (-1..+1, fwidth AA)
    pub brush_flags: u32, // +0x34 (4 B) bit0=HIGHLIGHTER, bit1=PREDICTED, bit2=TAPE, bit3=LASER
}

/// Hafif 24-bayt (6 x 4 B) vektör şerit köşesi (2.3x daha küçük bant genişliği!).
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct InkRibbonVertex {
    pub pos: [f32; 2],    // +0x00 (8 B) Dünya/sayfa konumu (x, y)
    pub rgba_packed: u32, // +0x08 (4 B) Premultiplied RGBA8888
    pub edge_dist: f32,   // +0x0C (4 B) [-1.0, +1.0] analitik fwidth AA
    pub arc_length: f32,  // +0x10 (4 B) Kesikli/noktalı faz
    pub flags: u32,       // +0x14 (4 B) brush_flags
}

/// 32-bayt GPU hardware-instanced damga örneği (Kurşun Kalem, Suluboya, Yumuşak Fırça).
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct StampInstance {
    pub center: [f32; 2],           // +0x00 (8 B) Damga merkezi (x, y)
    pub size: [f32; 2],             // +0x08 (8 B) (yarıçap_x, yarıçap_y)
    pub rotation_rad: f32,          // +0x10 (4 B) Fragment UV dönüş açısı
    pub opacity: f32,               // +0x14 (4 B) [0.0, 1.0] eğim/basınç modüleli opaklık
    pub rgba_packed: u32,           // +0x18 (4 B) Paketli renk
    pub texture_slot_and_seed: u32, // +0x1C (4 B) Alt 16b: atlas slot ID, üst 16b: deterministik LCG seed
}

/// Triple-buffered MTLBuffer delta güncelleme başlığı (48 bayt, 8-bayt hizalı).
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct StrokePatchHeader {
    pub stroke_id_lo: u64,        // +0x00 (8 B)
    pub stroke_id_hi: u64,        // +0x08 (8 B)
    pub first_vertex_offset: u32, // +0x10 (4 B)
    pub vertex_count: u32,        // +0x14 (4 B)
    pub frozen_vertex_count: u32, // +0x18 (4 B)
    pub stamp_count: u32,         // +0x1C (4 B)
    pub dirty_min: [f32; 2],      // +0x20 (8 B)
    pub dirty_max: [f32; 2],      // +0x28 (8 B)
}

/// Sıcak yol aktif fırça parametre paketi (48 bayt, 4-bayt hizalı).
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct BrushConfigC {
    pub brush_kind: u8,
    pub width_source: u8,
    pub nib_rule: u8,
    pub rotation_mode: u8,
    pub base_width: f32,
    pub min_width_mul: f32,
    pub max_width_mul: f32,
    pub nib_angle_rad: f32,
    pub nib_thin: f32,
    pub streamline: f32,
    pub opacity: f32,
    pub rgba_packed: u32,
    pub stamp_spacing: f32,
    pub flags: u32,
    pub reserved: u32,
}
```

```rust
// crates/ink-math/src/arena.rs
/// Sabit kapasiteli, sıfır-heap, paniksiz dairesel tampon (240 Hz kuyruk penceresi için).
pub struct FixedRing<T: Copy + Default, const CAP: usize> {
    buf: [T; CAP],
    head: usize, // En eski öğenin indeksi
    len: usize,
}

impl<T: Copy + Default, const CAP: usize> FixedRing<T, CAP> {
    pub const fn new() -> Self { /* ... */ }
    pub fn clear(&mut self) { self.head = 0; self.len = 0; }
    pub fn len(&self) -> usize { self.len }
    pub fn is_empty(&self) -> bool { self.len == 0 }
    /// Tampon doluysa en eski öğeyi döndürüp üzerine yazar (asla paniklemez, asla heap ayırmaz).
    pub fn push_overwrite(&mut self, item: T) -> Option<T> { /* .get_mut(...) ile güvenli erişim */ }
    /// 0 = en eski, len-1 = en yeni. Sınır dışı -> None.
    pub fn get(&self, logical_idx: usize) -> Option<&T> { /* ... */ }
    pub fn get_mut(&mut self, logical_idx: usize) -> Option<&mut T> { /* ... */ }
    pub fn last(&self) -> Option<&T> { self.len.checked_sub(1).and_then(|i| self.get(i)) }
    pub fn pop_front(&mut self) -> Option<T> { /* ... */ }
}

/// Önceden ayrılmış (pre-allocated) sıcak yol çalışma alanı.
/// Vuruş başlamadan bir kez ayrılır; 240 Hz push_sample döngüsünde 0 allocation yapar.
pub struct HotPathScratch {
    pub raw_tail: FixedRing<RawTouchSample, 256>,    // ~1.06 s @ 240 Hz
    pub clean_tail: FixedRing<CleanSample, 256>,
    pub rdp_window: FixedRing<StrokePoint, 128>,     // windowLimit=64 + güvenlik payı
    pub scratch_left: Vec<[f64; 2]>,                 // Başlangıçta Vec::with_capacity(512)
    pub scratch_right: Vec<[f64; 2]>,                // Başlangıçta Vec::with_capacity(512)
    pub scratch_vertices_ribbon: Vec<InkRibbonVertex>, // with_capacity(4096)
    pub scratch_vertices_full: Vec<InkVertex>,       // with_capacity(2048)
    pub scratch_indices: Vec<u32>,                   // with_capacity(12288)
}
```

### 4. Matematiksel Denklemler, Sabitler ve Adım Adım Algoritma
1. **Derleme Zamanı Bellek Yerleşimi Doğrulama (`layout_checks.rs` — `docs/CONTRACTS.md` ile birebir):**
   - `assert_eq_size!(RawTouchSample, [u8; 48]);` ve `assert_eq_align!(RawTouchSample, u64);`
   - `assert_eq_size!(ForceUpdate, [u8; 24]);` ve `assert_eq_align!(ForceUpdate, u64);`
   - `assert_eq_size!(CleanSample, [u8; 40]);` ve `assert_eq_align!(CleanSample, f32);`
   - `assert_eq_size!(StrokePoint, [u8; 24]);` ve `assert_eq_align!(StrokePoint, f32);`
   - `assert_eq_size!(InkVertex, [u8; 56]);` ve `assert_eq_align!(InkVertex, f32);`
   - `assert_eq_size!(InkRibbonVertex, [u8; 24]);` ve `assert_eq_align!(InkRibbonVertex, f32);`
   - `assert_eq_size!(StampInstance, [u8; 32]);` ve `assert_eq_align!(StampInstance, f32);`
   - `assert_eq_size!(StrokePatchHeader, [u8; 48]);` ve `assert_eq_align!(StrokePatchHeader, u64);`
   - `assert_eq_size!(BrushConfigC, [u8; 48]);` ve `assert_eq_align!(BrushConfigC, f32);`
   - Her alanın ofseti `core::mem::offset_of!` ile derleme zamanında sabitlenir (C/Swift ABI kaymasını 0'a indirir).
2. **Sayısal Güvenlik Primitifleri (`vec2.rs`):**
   - Tüm dışarıdan gelen `f32`/`f64` girdileri girişte `is_finite()` denetiminden geçirilir; `NaN` veya `±∞` içeren `RawTouchSample` sessizce reddedilir (`Err(InkError::InvalidInput)`).
   - `safe_normalize(v)` için $\|v\|_2 < 10^{-9}$ ise `None` döner (asla `0.0 / 0.0` üretmez).
   - `smoothstep(t)`: $u = \text{clamp}(t, 0, 1)$, sonuç $u^2(3 - 2u)$.
3. **Sıcak Yol Lint Politikası (`crates/ink-contracts/src/lib.rs` ve `crates/ink-math/src/lib.rs`):**
   ```rust
   #![deny(clippy::indexing_slicing)]
   #![deny(clippy::unwrap_used)]
   #![deny(clippy::expect_used)]
   #![deny(clippy::panic)]
   #![warn(missing_docs)]
   ```
   *(Yalnızca `#[cfg(test)]` modüllerinde `#![allow(clippy::unwrap_used, clippy::indexing_slicing)]` izin verilir.)*

### 5. TDD Test Planı & Kabul Kriterleri
- **Birim Testler (`crates/ink-contracts` & `crates/ink-math`):**
  1. `layout_and_bytemuck_roundtrip`: Her `#[repr(C)]` yapının `bytemuck::bytes_of` -> `bytemuck::from_bytes` tam eşleşmesi ve tüm `offset_of!` değerlerinin `docs/CONTRACTS.md` ile birebir doğrulanması.
  2. `fixed_ring_wraparound_and_zero_panic`: `FixedRing<u32, 4>` üzerinde 10.000 `push_overwrite`, `pop_front`, sınır dışı `get(usize::MAX)` çağrılarında sıfır panik ve doğru FIFO sırası.
  3. `hot_path_zero_allocation_guard`: Özel sayıcı `#[global_allocator]` (`CountingAlloc`) ile `HotPathScratch::new()` sonrası 10.000 `RawTouchSample` işlenirken **tam `0` heap tahsisatı** (`alloc_count == 0`) doğrulaması!
  4. `nan_and_inf_rejection`: `x = f32::NAN`, `zoom_scale = 0.0`, `timestamp_sec = f64::INFINITY` girdilerinde paniksiz `Err(InkError::InvalidInput)` dönüşü.
- **Doğrulama Komutları:**
  ```powershell
  cargo test -p ink-contracts -p ink-math
  cargo clippy -p ink-contracts -p ink-math --all-targets -- -D warnings
  ```
- **Kabul Kriterleri:** 0 derleyici/clippy uyarısı; tüm boyut/ofset iddiaları derleme zamanında geçer; sıcak yol tahsisat sayacı `== 0`.

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** `#[repr(C)]` struct içinde örtük hizalama boşluğu bırakıp `#[derive(Pod)]` kullanmak (derleme hatası verir veya C tarafıyla kayma yaratır). Her zaman büyük alanları başa koy ve gerekirse açık `_pad0: u32` alanı ekle.
- **YAPMA:** `crates/ink-math` içine `std::sync::Mutex` veya `tokio` eklemek; motor saf tek-iş-parçacıklı deterministik çekirdek olarak kalmalı, eşzamanlılık üst `ink-ffi` / Swift katmanında yönetilmelidir.
- **YAPMA:** Sıcak yolda `vec[i]` indekslemesi veya `.unwrap()` / `.expect()` kullanmak (`#![cfg_attr(not(test), deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used))]` derleme zamanında reddeder; ek savunma derinliği olarak `[profile.release]` `panic = "unwind"` + FFI `catch_unwind` bariyeri korunur).

---

## `T-002`: 3-Kanallı Bağımsız Sinyal Yumuşatma Hattı ve Ekran-Uzayı Örnek Birleştirme

### 1. Görev Özeti & Kapsam
- **Ne Yapılıyor:** 240 Hz (`~4.17 ms` aralıklı) ham Apple Pencil / kalem örneklerini tek bir agresif filtreye sokmak yerine, birbirinden tamamen bağımsız **üç sinyal kanalına** ayıran temizleme (`Clean`) motorunu uygulamak:
  1. **Örnek Birleştirme (Sample Merging):** Yakınlaştırmadan bağımsız ekran-uzayı (`screen pt`) mesafe birleştirme (`mergeSpacing = 0.2 pt`) + durağan kalem kilitlenmesini önleyen zaman üst sınırı (`mergeTimeLimit = 100 ms`).
  2. **Konum Kanalı (`PositionSmoothing`):** Varsayılan **`Fit`** (nedensel olmayan yerel 2. derece ağırlıklı polinom regresyonu, yarı-pencere `±30 ms`, 3×3 normal denklemleri) + alternatif **`OneEuro2D`** (izotropik hız-ölçekli 2B 1€ filtre: `f_c_min = 10.0 Hz`, `β = 0.5`, `d_cutoff = 1.0 Hz`) + **`Window`** (simetrik ağırlıklı pencere `±8.5 ms`) + **`Off`**.
  3. **Kuvvet Kanalı (`PressureSmoothing`):** Varsayılan **`Window`** (sıfır-faz simetrik ağırlıklı pencere `±20.5 ms`) + **`OneEuro1D`** (`f_c_min = 6.0 Hz`, `β = 0.5`, `d_cutoff = 1.0 Hz`) + **`Off`**.
  4. **Hız Kanalı (`SpeedSmoothing`):** Varsayılan **`Window`** (sıfır-faz simetrik ağırlıklı pencere `±20.0 ms`) + **`OneEuro1D`** (`f_c_min = 4.0 Hz`, `β = 0.002`, `d_cutoff = 1.0 Hz`) + **`Off`**.
- **Hangi Mimari Dersten Doğdu:**
  - *CollaNote DK2 dersi:* Tek başına nedensel One-Euro (`1€`) filtresi konumda kalem ucunun gerisinde faz gecikmesi ve harf köşesi yuvarlama (`corner cutting`), kuvvette 12–17 ms gecikmeyle kalem kalkışında küt uç üretir. Konumda yerel kuadratik polinom regresyonu (`fit ±30 ms`) hem **sıfır faz gecikmesi** verir hem de elin doğal ivmeli dönüş tepe/köşelerini (*cusps*) büzüştürmeden yüksek frekanslı sayısallaştırıcı titreşimini yok eder. Kuvvet ve hızda ise simetrik ağırlıklı pencere (`±20 ms`) büzüşme zararsız olduğundan en düşük gecikmeli ve en kararlı sonucu verir.
  - *Freenotes dersi:* `TouchPointSequence::PushBack` içindeki `Δt <= 0.5 ms` çift/yinelenen zaman damgası koruması ve DPI-normalize hız hesabı.

### 2. Kesin Dosya & Modül Haritası

```text
crates/ink-math/src/clean/
├── mod.rs              # CleanStage: birleştirme + 3 kanal orkestrasyonu, frozen/live sınırı
├── merge.rs            # SampleMerger (mergeSpacing = 0.2 pt, mergeTimeLimit = 100 ms, dt_eps)
├── one_euro.rs         # OneEuro1D ve OneEuro2D (izotropik hız-ölçekli)
├── poly_fit.rs         # LocalQuadraticFit (tricube ağırlıklı 3x3 WLS + analitik 3x3 Cholesky/Cramer çözücü)
└── window.rs           # SymmetricWindowFilter (konum ±8.5 ms, kuvvet ±20.5 ms, hız ±20.0 ms)
```

### 3. Veri Yapıları & API Sözleşmeleri

```rust
// crates/ink-math/src/clean/mod.rs
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PositionSmoothing {
    Off,
    OneEuro,
    Window,
    Fit, // Varsayılan
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ScalarSmoothing {
    Off,
    OneEuro,
    Window, // Kuvvet ve hız için varsayılan
}

#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CleanOptions {
    pub position_mode: PositionSmoothing,
    pub position_fit_half_window_s: f64,      // Vars: 0.030 (30 ms)
    pub position_window_half_window_s: f64,   // Vars: 0.0085 (8.5 ms)
    pub position_one_euro: OneEuroParams,     // Vars: min_cutoff=10.0, beta=0.5, d_cutoff=1.0

    pub pressure_mode: ScalarSmoothing,
    pub pressure_window_half_window_s: f64,   // Vars: 0.0205 (20.5 ms)
    pub pressure_one_euro: OneEuroParams,     // Vars: min_cutoff=6.0, beta=0.5, d_cutoff=1.0

    pub speed_mode: ScalarSmoothing,
    pub speed_window_half_window_s: f64,      // Vars: 0.020 (20.0 ms)
    pub speed_one_euro: OneEuroParams,        // Vars: min_cutoff=4.0, beta=0.002, d_cutoff=1.0

    pub merge_spacing_screen_pt: f64,         // Vars: 0.2 pt (ekran uzayı)
    pub merge_time_limit_s: f64,              // Vars: 0.100 s (100 ms)
    pub min_dt_s: f64,                        // Vars: 1e-6 s
}

#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct OneEuroParams {
    pub min_cutoff_hz: f64,
    pub beta: f64,
    pub derivative_cutoff_hz: f64,
}

pub struct CleanOutputSlice<'a> {
    /// Bu güncellemede kesinleşip (gelecekteki örneklerden etkilenmeyecek) donan örnek aralığı
    pub newly_frozen_range: core::ops::Range<usize>,
    /// Hâlâ yarı-pencere (+30 ms) içinde kaldığı için sonraki örneklerle değişebilen canlı kuyruk
    pub live_tail_range: core::ops::Range<usize>,
    pub samples: &'a [CleanSample],
}

pub struct CleanStage { /* sıfır-tahsisat dahili tamponlar */ }

impl CleanStage {
    pub fn new(opts: CleanOptions) -> Self;
    pub fn reset(&mut self);
    pub fn push_raw(&mut self, sample: RawTouchSample) -> Result<CleanOutputSlice<'_>, InkError>;
    /// Gecikmeli gerçek kuvvet geldiğinde ham tamponda kuvveti günceller ve etkilenen ±20.5 ms pencereyi yeniden hesaplar.
    pub fn patch_force(&mut self, update: ForceUpdate) -> Option<core::ops::Range<usize>>;
    /// Kalem kalktığında (TouchPhase::Ended) kuyruktaki tüm bekleyen noktaları sonlandırır ve dondurur.
    pub fn finish(&mut self) -> CleanOutputSlice<'_>;
}
```

### 4. Matematiksel Denklemler, Sabitler ve Adım Adım Algoritma

#### A. Yakınlaştırmadan Bağımsız Ekran-Uzayı Örnek Birleştirme (`merge.rs`)
Gelen her gerçek (`!IS_PREDICTED`) nokta $P_{\text{new}} = (x, y, t)$ ile aktif birleştirme kümesinin başlangıç noktası $P_{\text{anchor}} = (x_0, y_0, t_0)$ karşılaştırılır:
1. **Ekran Uzayı Mesafesi:**
   $$d_{\text{screen}} = \text{zoom\_scale} \cdot \sqrt{(x - x_0)^2 + (y - y_0)^2}$$
2. **Birleştirme Koşulu:**
   - $P_{\text{new}}$ `Began` veya `Ended` ise **asla birleştirilmez** (vuruş uçları tam korunur).
   - Eğer $d_{\text{screen}} < 0.2\text{ pt}$ **VE** $(t - t_0) < 0.100\text{ s}$ ise nokta aktif kümeye katılır:
     - Konum ağırlıksız merkez ortalaması ile güncellenir,
     - Kuvvet en yüksek (veya en son gerçek) kuvvetle birleştirilir (`force_max` veya bekleyen `estimation_update_index` korunur),
     - Zaman damgası son zaman olarak tutulur.
   - Aksi halde (mesafe $\ge 0.2\text{ pt}$ **VEYA** süre $\ge 100\text{ ms}$) önceki küme kesinleştirilip sonraki kanallara akıtılır ve $P_{\text{new}}$ yeni çapa olur.
   - **Zaman Monotonikliği Koruması:** Eğer $t - t_{\text{prev}} \le 10^{-6}\text{ s}$ ise $\Delta t = 10^{-6}\text{ s}$ olarak kelepçelenir (sıfıra bölme imkânsız).

#### B. Ham Ekran Hızı Hesabı
Ardışık birleştirilmiş örnekler $i-1$ ve $i$ için yakınlaştırmadan bağımsız ham ekran hızı (`pt/s`):
$$v_{\text{raw}, i} = \frac{\text{zoom\_scale}_i \cdot \sqrt{(x_i - x_{i-1})^2 + (y_i - y_{i-1})^2}}{\max(t_i - t_{i-1},\; 10^{-6})}$$
- İlk örnek ($i = 0$) için $v_{\text{raw}, 0} = 0.0\text{ pt/s}$ atanır.

#### C. Yerel İkinci Derece Polinom Regresyonu (`PositionSmoothing::Fit`, `h = 0.030 s`)
Merkez örnek $i$ (zamanı $t_i$) için $[t_i - h,\; t_i + h]$ zaman penceresine düşen tüm örnekler $k \in \mathcal{W}(i)$ toplanır (`u_k = t_k - t_i`):
1. **Tricube Çekirdek Ağırlığı:**
   $$q_k = \min\!\left(\frac{|u_k|}{h},\; 1.0\right), \qquad w_k = (1 - q_k^3)^3$$
   *(Merkez nokta $u_i = 0 \Rightarrow w_i = 1.0$. Penceredeki örnek sayısı $M < 3$ ise [vuruş başı/sonu veya çok seyrek 60 Hz girdide] kuadratik yerine 1. derece ağırlıklı doğrusal fit'e, $M < 2$ ise doğrudan ham noktaya düşülür.)*
2. **3×3 Simetrik Normal Denklemleri (X ve Y ekseni aynı sol matrisi $M$ paylaşır!):**
   $$S_p = \sum_{k \in \mathcal{W}(i)} w_k u_k^p \quad (p = 0, 1, 2, 3, 4)$$
   $$M = \begin{bmatrix} S_0 & S_1 & S_2 \\ S_1 & S_2 & S_3 \\ S_2 & S_3 & S_4 \end{bmatrix}, \qquad \mathbf{b}_x = \begin{bmatrix} \sum w_k x_k \\ \sum w_k u_k x_k \\ \sum w_k u_k^2 x_k \end{bmatrix}, \qquad \mathbf{b}_y = \begin{bmatrix} \sum w_k y_k \\ \sum w_k u_k y_k \\ \sum w_k u_k^2 y_k \end{bmatrix}$$
   - Sayısal kararlılık için $u_k$ değerleri $\tilde{u}_k = u_k / h \in [-1, +1]$ biçiminde boyutsuzlaştırılır! Bu sayede $S_4$ değerinin $h^4 \approx 8.1 \times 10^{-7}$ ölçeğinde koşul sayısı bozulması (*ill-conditioning*) tamamen önlenir.
   - Matris $M$ simetrik pozitif yarı-tanımlıdır; küçük Tikhonov düzenlileştirmesi $\text{diag}(0, 10^{-9}, 10^{-9})$ eklenip kapalı form 3×3 determinant/Cholesky ile çözülür:
     - Eğer $\det(M) < 10^{-12}$ (eşzamanlı/tekil noktalar) ise güvenli biçimde `Window` ağırlıklı ortalamasına (`b_x[0] / S_0`, `b_y[0] / S_0`) geri dönülür.
   - $\tilde{u} = 0$ anındaki yumuşatılmış konum doğrudan $\hat{x}_i = a_{0,x}$, $\hat{y}_i = a_{0,y}$ olur!
3. **Vuruş Başlangıcı ve Bitişi Sabitleme (Endpoint Pinning):**
   - İlk nokta ($i = 0$) ve kalem kalkış noktası ($i = N-1$, `finish()` çağrısında) daima tam ham dokunuş koordinatına (`x_0, y_0` ve `x_{N-1}, y_{N-1}`) sabitlenir; ara noktalar pencerede tek-taraflı (asimetrik) kaldığında dahi 2. derece polinom uçları bozmadan takip eder.
4. **Dondurma (Freeze) Koşulu:**
   - Bir $i$ noktası, en son gelen örneğin zamanı $t_{\text{latest}} \ge t_i + h_{\max}$ olduğunda artık yeni gelecek örnekler $i$'nin penceresine giremeyeceği için `clean_frozen` olur ($h_{\max} = \max(h_{\text{pos}}, h_{\text{press}}, h_{\text{speed}}) = 30.0\text{ ms}$).

#### D. Simetrik Ağırlıklı Pencere (`ScalarSmoothing::Window` & `PositionSmoothing::Window`)
Merkez $i$ için $u_k = t_k - t_i \in [-h, +h]$ ($h = 20.5\text{ ms}$ kuvvet, $20.0\text{ ms}$ hız, $8.5\text{ ms}$ konum):
$$w_k = 1.0 - \frac{|u_k|}{h} \quad (\text{üçgen / Bartlett çekirdeği, } w_k \ge 0)$$
$$\hat{s}_i = \frac{\sum_{k \in \mathcal{W}(i)} w_k s_k}{\sum_{k \in \mathcal{W}(i)} w_k}$$
*(Payda $< 10^{-12}$ ise ham $s_i$ döndürülür.)*

#### E. İzotropik 2B ve 1B One-Euro (`1€`) Filtresi (`one_euro.rs`)
- $\Delta t = \max(t_i - t_{i-1},\; 10^{-6})$, $\alpha(f_c, \Delta t) = \dfrac{1}{1 + \dfrac{1}{2\pi f_c \Delta t}}$
- **1B (`OneEuro1D`):**
  $$\hat{\dot{x}}_i = \hat{\dot{x}}_{i-1} + \alpha(f_{c,d}, \Delta t)\!\left(\frac{x_i - \hat{x}_{i-1}}{\Delta t} - \hat{\dot{x}}_{i-1}\right), \quad f_c = f_{c,\min} + \beta |\hat{\dot{x}}_i|, \quad \hat{x}_i = \hat{x}_{i-1} + \alpha(f_c, \Delta t)(x_i - \hat{x}_{i-1})$$
- **2B İzotropik (`OneEuro2D` — eksenel çarpılma yok!):**
  $$\hat{\mathbf{v}}_i = \hat{\mathbf{v}}_{i-1} + \alpha(f_{c,d}, \Delta t)\!\left(\frac{\mathbf{p}_i - \hat{\mathbf{p}}_{i-1}}{\Delta t} - \hat{\mathbf{v}}_{i-1}\right), \quad f_c = f_{c,\min} + \beta \cdot (\text{zoom\_scale} \cdot \|\hat{\mathbf{v}}_i\|_2)$$
  $$\hat{\mathbf{p}}_i = \hat{\mathbf{p}}_{i-1} + \alpha(f_c, \Delta t)(\mathbf{p}_i - \hat{\mathbf{p}}_{i-1})$$

### 5. TDD Test Planı & Kabul Kriterleri
- **Birim & Özellik Testleri (`crates/ink-math/tests/clean_tests.rs`):**
  1. `fit_zero_phase_and_cusp_preservation`: 240 Hz sentetik V-köşeli parabolik dönüşte (`x(t) = 100t, y(t) = 200(t - 0.5)^2` + `±0.4 pt` beyaz gürültü), `Fit (±30 ms)` çıktısının faz gecikmesinin `< 0.5 ms`, tepe sapmasının `Window (±16 ms)`'dan en az **%60 daha düşük** ve RMS titreşiminin ham sinyale göre `>= %65` azalmış olduğunu doğrula.
  2. `fit_exact_quadratic_recovery`: Gürültüsüz 2. derece polinom $x(t) = 3 + 50t - 120t^2$ girdisinde `Fit` çıktısının makine hassasiyetinde (`|err| < 1e-6`) birebir aynı noktayı ürettiğini doğrula.
  3. `merge_stationary_pen_timeout`: Kalem aynı noktada (`Δd = 0.05 pt < 0.2 pt`) 250 ms bekletildiğinde `mergeTimeLimit = 100 ms` sayesinde en az 2 yeni örnek üretildiğini ve kilitleme olmadığını doğrula.
  4. `merge_zoom_invariance`: `zoom = 4.0` iken `0.1 pt` sayfa hareketi (`0.4 pt` ekran hareketi `>= 0.2 pt`) birleştirilmezken, `zoom = 0.5` iken `0.3 pt` sayfa hareketi (`0.15 pt` ekran hareketi `< 0.2 pt`) birleştirilir.
  5. `one_euro_2d_isotropic_rotation_invariance`: 45° döndürülmüş 2B sinyalde `OneEuro2D` çıktısının, önce filtreleyip sonra 45° döndürülmüş sonuçla `< 1e-5` farkla özdeş olduğunu doğrula.
  6. `proptest_no_nan_any_timestamps`: Rastgele zaman damgaları (aynı zamanlı, mikro saniye aralıklı, büyük sıçramalı) için `CleanStage`'in asla `NaN` veya `±∞` üretmediğini doğrula.
- **Komut:** `cargo test -p ink-math clean`
- **SLA Hedefi:** Tek `push_raw()` çağrısı ortalama `< 12 µs` (240 Hz sıcak yol bütçesinin <%20'si).

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** Normal denklemlerde $u_k = t_k - t_i$ değerini saniye cinsinden ölçeklemeden $u_k^4$ hesaplamak (`0.03^4 = 8.1e-7`, `f32`'de tamamen hassasiyet kaybeder!). Her zaman `f64` kullan ve $\tilde{u}_k = u_k / h \in [-1, 1]$ normalizasyonu uygula.
- **YAPMA:** Konum için `OneEuro1D`'yi X ve Y'ye ayrı uygulamak; bu durum çapraz çizgilerde yön kayması (anizotropik bozulma) yaratır.
- **YAPMA:** `TouchPhase::Predicted` noktalarını `CleanStage`'in kalıcı halka tamponuna yazmak! Tahmin noktaları yalnızca geçici kopya üzerinden okunur ve bir sonraki gerçek örnekte atılır.

---

## `T-003`: Gecikmeli Gerçek-Kuvvet Uzlaştırma, 4-Kaynak Dinamik Genişlik, Dual Nib Fiziği ve `85° / 75°` Koni-Açısı Koruması

### 1. Görev Özeti & Kapsam
- **Ne Yapılıyor:** `CleanSample` akışını fiziksel kalem kalınlığına (`StrokePoint.width`) dönüştüren tam genişlik ve kalem-ucu motorunu kurmak:
  1. **Gecikmeli Gerçek-Kuvvet Uzlaştırma (`ForceReconciler`):** `realForceWait = 120 ms` bekleme penceresi, `estimationUpdateIndex -> ring_slot` eşleme tablosu, henüz gerçek kuvveti gelmemiş örnekler için **donmamış kuyruk halkası (`unfrozen tail`)** vs. kesinleşip GPU'ya yazılan **donmuş parçalar (`chunkSize = 48`)**.
  2. **4-Kaynaklı Dinamik Genişlik Modeli:** `Force`, `Speed`, `ForceAndSpeed` (varsayılan: `minWidth = 0.4`, `maxWidth = 2.02`, `averageForce = 0.25`, `fullPressure = 1.0`, `averageSpeed = 390.0 pt/s`, `fastSpeed = 1200.0 pt/s`, `bothSpeedChange = -0.3`) ve `Nib`.
  3. **Parmak Hız-Kuvvet Sentezi:** Kuvvet sensörü olmayan parmak dokunuşlarında hızdan sentetik kuvvet (`fingerSlowForce = 0.45 -> fingerFastForce = 0.15 @ fingerFastSpeed = 1400 pt/s`).
  4. **İkili Kalem Ucu Fiziği (`NibRule`):** `DownStroke` ($\frac{1 + \cos(\theta - \theta_{\text{nib}})}{2}$) vs. `BroadEdge` ($|\cos(\theta - \theta_{\text{nib}})|$) + **Apple Pencil Pro `rollAngle`** dinamik uç açısı kaydırması!
  5. **`growIn` Uç İnceltme:** `.speed` modunda çizgi başlangıcında `growInStart = 0.45×`, `growInLength = 1.2×` mesafede tam genişliğe yükselme.
  6. **Türev Genişlik Kıskacı (`|dw/ds| <= 0.3 pt/pt`)** + **Freenotes `85° / 75°` Koni-Açısı Basınç Eğimi & Geriye Dönük Kuyruk Düzeltmesi (`backAdjust`, `eps = 2e-4`)**: Köşelerde ve kalem kalkışında "balon/boğum" oluşmasını ve daire-içi-daire (*circle containment*) dejenere şeritlerini matematiksel olarak önler!
- **Hangi Mimari Dersten Doğdu:**
  - *CollaNote DK2 dersi:* M4 iPad Pro'da Apple Pencil gerçek kuvveti 15–87 ms geç geldiği için `realForceWait = 120 ms` bekleme penceresi zorunludur; `averageForce = 0.25` gerçek kullanıcı medyanıdır (`0.21–0.30`); `|dw/ds| <= 0.3` ani basınç basamaklanmasını önler.
  - *Freenotes dersi:* `libclipper2.so::adjustSamplePressure` ileri `85°` ($|\Delta r / d| \le \cot 85^\circ \approx 0.0875$) ve kalem kalkışında geriye dönük `backAdjustSamples` `75°` ($|\Delta r / d| \le \cot 75^\circ \approx 0.26795$, yakınsama eşiği `0.0002`) koni-açısı koruması, özellikle agresif uç sivrilmelerinde (*pointy tapering*) ve keskin dönüşlerde şerit kırılmasını tamamen sıfırlar.

### 2. Kesin Dosya & Modül Haritası

```text
crates/ink-math/src/width/
├── mod.rs              # WidthStage: uzlaştırma + genişlik + kıskaç + koni-açısı orkestratörü
├── reconcile.rs        # ForceReconciler (120 ms bekleme, estimation_update_index halka haritası, late_updates sayacı)
├── model.rs            # 4 kaynaklı genişlik eğrisi (3-noktalı güç eğrisi, hız modülasyonu, parmak sentezi, growIn)
├── nib.rs              # Dual Nib fiziği (DownStroke vs BroadEdge + rollAngle entegrasyonu)
└── cone_guard.rs       # Rate limiter (|dw/ds| <= 0.3) + 85°/75° koni-açısı ileri/geri kuyruk düzeltmesi
```

### 3. Veri Yapıları & API Sözleşmeleri

```rust
// crates/ink-math/src/width/mod.rs
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum WidthSource {
    Force,
    Speed,
    ForceAndSpeed, // Varsayılan
    Nib,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum NibRule {
    DownStroke, // Klasik dolma kalem
    BroadEdge,  // Kesik uçlu italik / kaligrafi
}

#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WidthPreset {
    pub name: &'static str,
    pub min_width_ratio: f64,
    pub max_width_ratio: f64,
}

pub const PRESET_CALM: WidthPreset       = WidthPreset { name: "Calm",       min_width_ratio: 0.65, max_width_ratio: 1.25 };
pub const PRESET_MEDIUM: WidthPreset     = WidthPreset { name: "Medium",     min_width_ratio: 0.30, max_width_ratio: 1.60 };
pub const PRESET_EXPRESSIVE: WidthPreset = WidthPreset { name: "Expressive", min_width_ratio: 0.15, max_width_ratio: 2.00 };

#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WidthOptions {
    pub base_pen_width_pt: f64,     // Kullanıcının seçtiği kalem kalınlığı (ör. 2.5 pt)
    pub source: WidthSource,        // Vars: ForceAndSpeed
    pub min_width_ratio: f64,       // Vars: 0.40
    pub max_width_ratio: f64,       // Vars: 2.02
    pub average_force: f64,         // Vars: 0.25
    pub full_pressure: f64,         // Vars: 1.00
    pub average_speed_pts: f64,     // Vars: 390.0 pt/s
    pub fast_speed_pts: f64,        // Vars: 1200.0 pt/s
    pub both_speed_change: f64,     // Vars: -0.30
    pub nib_rule: NibRule,          // Vars: DownStroke
    pub nib_angle_deg: f64,         // Vars: 90.0° (aşağı doğru)
    pub nib_thin_ratio: f64,        // Vars: 0.60
    pub use_roll_angle: bool,       // Vars: true (Apple Pencil Pro barrel roll desteği)
    pub max_width_rate: f64,        // Vars: 0.30 pt/pt (|dw/ds| <= 0.3)
    pub grow_in_start: f64,         // Vars: 0.45
    pub grow_in_length_mult: f64,   // Vars: 1.20 (x base_pen_width_pt)
    pub finger_slow_force: f64,     // Vars: 0.45
    pub finger_fast_force: f64,     // Vars: 0.15
    pub finger_fast_speed_pts: f64, // Vars: 1400.0 pt/s
    pub waits_for_real_force: bool, // Vars: true
    pub real_force_wait_s: f64,     // Vars: 0.120 s (120 ms)
    pub cone_forward_deg: f64,      // Vars: 85.0°
    pub cone_backward_deg: f64,     // Vars: 75.0°
    pub back_adjust_eps: f64,       // Vars: 2e-4 pt
    pub chunk_size: usize,          // Vars: 48 kesinleşmiş nokta
}

#[derive(Copy, Clone, Debug, Default)]
pub struct ReconcileMetrics {
    pub pending_force_count: usize,
    pub late_updates_dropped: u32,
    pub resolved_updates: u32,
    pub frozen_point_count: usize,
}
```

### 4. Matematiksel Denklemler, Sabitler ve Adım Adım Algoritma

#### A. Gecikmeli Gerçek-Kuvvet Uzlaştırma ve Dondurma Bariyeri (`reconcile.rs`)
1. Her gelen `CleanSample` eğer `ESTIMATED_FORCE` / `PENDING_FORCE` bayrağı taşıyorsa, `(estimation_update_index, sample_seq_id)` çifti 128 kapasiteli açık-adreslemeli sabit hash/halka tablosuna (`PendingForceMap<128>`) kaydedilir (sıfır `HashMap` heap tahsisatı!).
2. `touchesEstimatedPropertiesUpdated` -> `ink_update_force` / `patch_force(ForceUpdate)` geldiğinde:
   - `sample_seq_id < frozen_sample_count` ise nokta zaten donmuş bir `chunk`'a (48 noktalı) yazılmıştır; `late_updates_dropped += 1` artırılır ve donmuş geometri **asla** geriye dönük bozulmaz.
   - Aksi halde (`sample_seq_id >= frozen_sample_count`), ilgili noktanın kuvveti güncellenir, `PENDING_FORCE` bayrağı kaldırılır, `CleanStage`'de ±20.5 ms penceredeki kuvvet yeniden hesaplanır ve `dirty_from = min(dirty_from, sample_seq_id)` olarak işaretlenerek yalnızca canlı kuyruk genişlikleri yeniden hesaplanır.
3. **Dondurma Bariyeri (`compute_freeze_frontier`):**
   - Bir $i$ noktası şu iki koşulun **ikisi birden** sağlandığında dondurulabilir (`frozen`):
     1. `CleanStage` tarafından dondurulmuş ($t_{\text{latest}} - t_i \ge 30\text{ ms}$), **VE**
     2. Ya `awaits_force == false` ya da $(t_{\text{latest}} - t_i) \ge \text{real\_force\_wait\_s}$ (`120 ms`).
   - Dondurma sınırı daima monotoniktir: en eski bekleyen (yaşı `< 120 ms`) noktanın arkasındaki hiçbir nokta dondurulmaz!

#### B. 4-Kaynaklı Genişlik Transfer Fonksiyonları (`model.rs` & `nib.rs`)
1. **Normalize Kuvvet ($f \in [0, 1]$):**
   - Stylus (`max_force > 0`): $f = \text{clamp}(\text{force} / \text{max\_force},\; 0,\; 1)$.
   - Parmak/Fare (`is_finger` veya `max_force == 0`):
     $$f_{\text{finger}}(v) = 0.45 + (0.15 - 0.45)\cdot \text{clamp}\!\left(\frac{v}{1400.0},\; 0,\; 1\right)$$
2. **3-Noktalı Kuvvet Çarpanı ($M_f$) — $(0, w_{\min}),\; (f_{\text{avg}}, 1.0),\; (f_{\text{full}}, w_{\max})$:**
   $$\gamma = \frac{\ln\!\left(\dfrac{1.0 - w_{\min}}{w_{\max} - w_{\min}}\right)}{\ln\!\left(\dfrac{f_{\text{avg}}}{f_{\text{full}}}\right)}, \qquad M_f(f) = w_{\min} + (w_{\max} - w_{\min})\cdot \left(\text{clamp}\!\left(\frac{f}{f_{\text{full}}},\; 0,\; 1\right)\right)^\gamma$$
   *(Varsayılanlarla: $w_{\min}=0.4,\ w_{\max}=2.02,\ f_{\text{avg}}=0.25,\ f_{\text{full}}=1.0 \Rightarrow \gamma = \frac{\ln(0.6/1.62)}{\ln(0.25)} \approx 0.71636$. Kontrol: $M_f(0)=0.4$, $M_f(0.25)=1.0$, $M_f(1.0)=2.02$.)*
3. **Normalize Hız Eğrisi $S(v)$ ve Hız Çarpanı $M_v$:**
   - $s = \text{clamp}(v / v_{\text{fast}},\; 0,\; 1)$, $s_{\text{avg}} = \text{clamp}(v_{\text{avg}} / v_{\text{fast}},\; 0,\; 1)$ ($390/1200 = 0.325$).
   - **`.speed` modunda:** $(0, w_{\max})$, $(v_{\text{avg}}, 1.0)$, $(v_{\text{fast}}, w_{\min})$ noktalarından geçen ters güç eğrisi:
     $$\gamma_v = \frac{\ln\!\left(\frac{w_{\max} - 1.0}{w_{\max} - w_{\min}}\right)}{\ln(s_{\text{avg}})}, \qquad M_v(v) = w_{\max} - (w_{\max} - w_{\min}) \cdot s^{\gamma_v}$$
   - **`growIn` Uç İnceltme (yalnızca `.speed` modunda, toplam yay uzunluğu $L_{\text{cum}}$ boyunca):**
     $$u = \text{clamp}\!\left(\frac{L_{\text{cum}}}{1.2 \cdot W_{\text{pen}}},\; 0,\; 1\right), \qquad g(u) = 0.45 + (1.0 - 0.45)\cdot u^2(3 - 2u)$$
     $$M_{v,\text{grow}} = M_v(v) \cdot g(u)$$
   - **`.forceAndSpeed` modunda (`bothSpeedChange = -0.3`):**
     $$M_{f+v} = M_f(f) \cdot \bigl(1.0 + c_{\text{both}} \cdot (s - s_{\text{avg}})\bigr)$$
4. **İkili Kalem Ucu Fiziği (`NibRule` + Apple Pencil Pro `rollAngle`):**
   - Hareket yönü $\theta = \operatorname{atan2}(y_i - y_{i-1},\; x_i - x_{i-1})$.
   - Etkin uç açısı: $\theta_{\text{nib}} = \text{deg2rad}(\text{nib\_angle\_deg}) + (\text{use\_roll\_angle} \land \text{HAS\_ROLL\_ANGLE} \;?\; \text{roll\_angle\_rad} : 0)$.
   - Yön katsayısı $k \in [0, 1]$:
     - `NibRule::DownStroke`: $k = \dfrac{1 + \cos(\theta - \theta_{\text{nib}})}{2}$
     - `NibRule::BroadEdge`: $k = |\cos(\theta - \theta_{\text{nib}})|$
   - Ortalama yön `1.0×` verecek normalize çarpan ($r_{\text{thin}} = 0.6$):
     $$M_{\text{nib}} = \frac{r_{\text{thin}} + (1 - r_{\text{thin}}) \cdot k}{(1 + r_{\text{thin}}) / 2}$$
   - Nihai hedef genişlik:
     $$W_{\text{target}, i} = \text{clamp}\!\left(W_{\text{pen}} \cdot M_{\text{active}},\; w_{\min} W_{\text{pen}},\; w_{\max} W_{\text{pen}}\right)$$

#### C. Türev Genişlik Kıskacı (`|dw/ds| <= 0.3`) ve `85° / 75°` Koni-Açısı Koruması (`cone_guard.rs`)
1. **Türev Genişlik Kıskacı (CollaNote DK2 `rate = 0.3 pt/pt`):**
   $$\Delta s_i = \sqrt{(x_i - x_{i-1})^2 + (y_i - y_{i-1})^2}$$
   $$W_i^{\text{rate}} = \text{clamp}\!\left(W_{\text{target}, i},\; W_{i-1} - 0.3\,\Delta s_i,\; W_{i-1} + 0.3\,\Delta s_i\right)$$
2. **İleri Koni-Açısı Koruması (`θ_min = 85.0°`, yarıçap $r = W / 2$):**
   Ardışık iki örnek $(P_0, r_0)$ ve $(P_1, r_1)$ arasındaki mesafe $d = \Delta s_i > 10^{-6}$ ve birim normal $\mathbf{n} = (-\Delta y/d,\; \Delta x/d)$ için dış kenar noktaları $E_0 = P_0 + r_0 \mathbf{n}$, $E_1 = P_1 + r_1 \mathbf{n}$ ve $L_e = \|E_1 - E_0\|_2$:
   $$\theta = \frac{180}{\pi} \arccos\!\left(\text{clamp}\!\left(\frac{r_1 - r_0}{L_e},\; -1,\; 1\right)\right), \qquad \Delta r_{\max} = \frac{d}{\tan(\theta_{\min}\cdot\pi/180)}$$
   $$r_1' = \begin{cases} r_0 + \Delta r_{\max}, & \theta < \theta_{\min} \\ \max(r_{\text{floor}},\; r_0 - \Delta r_{\max}), & 180^\circ - \theta < \theta_{\min} \\ r_1, & \text{diğer} \end{cases}$$
   *(Not: $\theta_{\min} = 85^\circ \Rightarrow \cot 85^\circ \approx 0.08749$ yarıçap/mesafe, yani tam genişlikte $|\Delta W / d| \le 0.175$ ile özellikle ani köşe sıçramalarını ve daire-içi-daire taşmasını engeller!)*
3. **Geriye Dönük Kuyruk Düzeltmesi (`back_adjust_tail`, `θ_min = 75.0°`, `eps = 2e-4`):**
   Kalem kalkışında (`TouchPhase::Ended`, `force -> 0.0`) veya `back_adjust` işaretli ani incelmede, son noktadan geriye doğru donmuş sınıra (`frozen_count`) kadar yürünür:
   - Her $k = (n-2) \dots \text{frozen\_count}$ için `r_new = cone_clamp(sample[k+1], sample[k], 75.0°)` hesaplanır.
   - Eğer $|r_k - r_{\text{new}}| \le 2 \times 10^{-4}\text{ pt}$ ise döngü erken kırılır (`early-exit`); yalnızca değişen kuyruk dilimi (`dirty_from = k + 1`) yeniden üçgenlenir.

### 5. TDD Test Planı & Kabul Kriterleri
- **Birim Testler (`crates/ink-math/tests/width_tests.rs`):**
  1. `three_point_force_curve_exact`: Varsayılan parametrelerde $M_f(0.0) = 0.40$, $M_f(0.25) = 1.00 \pm 10^{-6}$, $M_f(1.0) = 2.02 \pm 10^{-6}$.
  2. `delayed_force_reconciliation_within_120ms`: 0 ms'de `estimated force = 0.333`, 65 ms sonra `ForceUpdate(force = 2.5 / 4.1667)` gönderildiğinde noktanın henüz donmamış olduğunu, genişliğinin güncellendiğini ve 130 ms sonra yeni örneklerle donduğunu doğrula.
  3. `late_force_update_after_freeze_counted_not_panicked`: 150 ms sonra donmuş bir nokta için gelen `ForceUpdate`'in `late_updates_dropped == 1` artırdığını ve donmuş `chunk`'ı değiştirmediğini doğrula.
  4. `broad_edge_and_roll_angle`: `BroadEdge` + `nib_angle = 0°` + `roll_angle = 45°` iken `45°` ve `225°` yönlerinde maksimum genişlik, `135°` yönünde minimum (`0.6×` oranı) genişlik üretildiğini doğrula.
  5. `cone_guard_85_75_prevents_circle_containment`: $d = 1.0\text{ pt}$ aralıkta $r_0 = 0.5 \to r_1 = 5.0\text{ pt}$ ani sıçramada ileri geçişte $|r_1' - r_0| \le d \cot 85^\circ + 10^{-5}$ olduğunu; kalem kalkışında `back_adjust_tail` sonrası tüm kuyrukta $|r_k - r_{k+1}| \le d_k \cot 75^\circ + 2\times 10^{-4}$ sağlandığını doğrula.
  6. `finger_synthetic_force_curve`: `ToolKind::Finger` iken $v=0 \Rightarrow f=0.45$, $v=700 \Rightarrow f=0.30$, $v \ge 1400 \Rightarrow f=0.15$.
- **Komut:** `cargo test -p ink-math width`

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** `ForceReconciler` içinde `std::collections::HashMap` kullanmak (her yeni vuruşta/yeniden boyutlandırmada heap tahsis eder). Sabit 128-yuvalı doğrusal sondajlı (linear-probing) dizi tablosu kullan.
- **YAPMA:** `cone_guard` içinde `r_1'` değerinin `0.0` veya negatife düşmesine izin vermek; her zaman `r_floor = 0.5 * min_width_ratio * base_pen_width_pt` ile alt kelepçe uygula.
- **YAPMA:** `back_adjust_tail` döngüsünün `frozen_count` sınırını geçip GPU'ya zaten kalıcı yazılmış eski chunk'ları değiştirmesine izin vermek.

---

## `T-004`: Çevrimiçi (Online) 3B `(x, y, radius)` Ramer–Douglas–Peucker Sadeleştirme

### 1. Görev Özeti & Kapsam
- **Ne Yapılıyor:** Klasik 2B $(x, y)$ Ramer–Douglas–Peucker algoritmasının yerine, **çizim sırasında çevrimiçi (online)** olarak donmuş örnekler üzerinde çalışan **3B `(x, y, λ·r)` RDP** sadeleştiricisini uygulamak:
  - Düz bir çizgi üzerinde yalnızca basınç/genişlik değişse bile (basınç büküm noktaları) bu noktaları korur!
  - Yakınlaştırma duyarlı tolerans (`ZoomRule::ScreenWhenZoomedIn`) ile yüksek zoom'da pikselleşme sıçramasını, düşük zoom'da ise sayfa geometrisi bozulmasını önler.
  - Cetvel düz çizgilerinde pencerenin sonsuza kadar açık kalmasını engelleyen `windowLimit = 64` kapatma kuralını içerir.
  - Kesinleşmiş (`kept`) noktalar bir daha değişmediği için canlı ekranda görülen vuruş ile `.lnote` dosyasına kaydedilen vuruş **%100 özdeş** kalır!
- **Hangi Mimari Dersten Doğdu:**
  - *CollaNote DK2 dersi:* DK1'in çizim bittikten sonra (`shouldSimplifyAfterDrawing`) 2B `SwiftSimplify` çalıştırması, kalem kalkınca çizginin aniden şekil değiştirmesine ("pop" efekti) ve düz çizgide basınç incelmelerinin kaybolmasına yol açıyordu. DK2'nin çevrimiçi 3B `(x, y, r)` RDP + `ZoomRule::ScreenWhenZoomedIn` + `windowLimit = 64` tasarımı hem %60–80 nokta/bayt tasarrufu sağlar hem de kalem kalkışında sıfır görsel sıçrama üretir.

### 2. Kesin Dosya & Modül Haritası

```text
crates/ink-math/src/simplify/
├── mod.rs              # OnlineRdp3D (çevrimiçi artımlı durum makinesi)
└── metric.rs           # point_to_segment_3d_distance, effective_tolerance
```

### 3. Veri Yapıları & API Sözleşmeleri

```rust
// crates/ink-math/src/simplify/mod.rs
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ZoomRule {
    Page,               // Sabit sayfa noktası toleransı
    Screen,             // Sabit ekran noktası toleransı (ε / zoom)
    ScreenWhenZoomedIn, // Varsayılan: ε / max(1.0, zoom)
}

#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SimplifyOptions {
    pub enabled: bool,              // Vars: true
    pub tolerance_pt: f64,          // Vars: 0.2 pt
    pub zoom_rule: ZoomRule,        // Vars: ScreenWhenZoomedIn
    pub radius_weight_lambda: f64,  // Vars: 1.0 (E = d_pos + λ * d_rad veya Öklid)
    pub window_limit: usize,        // Vars: 64 (cetvel düz çizgisi için pencere tavanı)
}

#[derive(Copy, Clone, Debug, Default)]
pub struct SimplifyStats {
    pub input_points: usize,
    pub kept_points: usize,
    pub max_discarded_error_pt: f64,
}

pub struct OnlineRdp3D { /* FixedRing<StrokePoint, 128> açık pencere + kept çıkışı */ }

impl OnlineRdp3D {
    pub fn new(opts: SimplifyOptions) -> Self;
    pub fn reset(&mut self);
    /// Yalnızca T-003 tarafından kesinleştirilmiş (frozen) noktalar buraya beslenir.
    /// Yeni kesinleşip `kept` listesine eklenen noktaları `out_kept` dilimine yazar, eklenen sayıyı döner.
    pub fn push_frozen(
        &mut self,
        pt: StrokePoint,
        zoom_scale: f64,
        out_kept: &mut Vec<StrokePoint>,
    ) -> usize;
    /// Canlı çizim (unfrozen) önizlemesi için mevcut açık penceredeki geçici uç noktaları okur (durumu değiştirmez).
    pub fn preview_tail(&self) -> &[StrokePoint];
    /// Vuruş bitiminde açık pencereyi tam 3B RDP ile kapatır ve son noktayı kesinlikle korur.
    pub fn finish(&mut self, zoom_scale: f64, out_kept: &mut Vec<StrokePoint>) -> usize;
    pub fn stats(&self) -> SimplifyStats;
}
```

### 4. Matematiksel Denklemler, Sabitler ve Adım Adım Algoritma

1. **Yakınlaştırma Uyarlı Etkin Tolerans ($\varepsilon_{\text{eff}}$):**
   $$\varepsilon_{\text{eff}} = \begin{cases} \varepsilon_{\text{base}}, & \text{Page} \\ \dfrac{\varepsilon_{\text{base}}}{\max(\text{zoom},\; 0.05)}, & \text{Screen} \\ \dfrac{\varepsilon_{\text{base}}}{\max(\text{zoom},\; 1.0)}, & \text{ScreenWhenZoomedIn (varsayılan)} \end{cases}$$
2. **3B `(x, y, λ·r)` Nokta-Doğru Parçası Sapma Metriği (`metric.rs`):**
   Doğru parçası $A = (x_a, y_a, r_a)$ ile $B = (x_b, y_b, r_b)$ (burada $r = \text{width} / 2$) arasındaki bir $P = (x_p, y_p, r_p)$ noktası için:
   - Yatay izdüşüm parametresi $t \in [0, 1]$ (dikkat: $t$ yalnızca $(x, y)$ düzleminde değil, sıfır-uzunluklu durağan basınç rampasında zaman-oransal düşüşle hesaplanır!):
     $$\|B_{xy} - A_{xy}\|_2^2 > 10^{-12} \implies t = \text{clamp}\!\left(\frac{(P_{xy} - A_{xy})\cdot(B_{xy} - A_{xy})}{\|B_{xy} - A_{xy}\|_2^2},\; 0,\; 1\right)$$
     $$\|B_{xy} - A_{xy}\|_2^2 \le 10^{-12} \implies t = \text{clamp}\!\left(\frac{t_P - t_A}{\max(t_B - t_A,\; 10^{-9})},\; 0,\; 1\right)$$
   - Konum hatası ve yarıçap hatası:
     $$d_{\text{pos}} = \bigl\|P_{xy} - \bigl(A_{xy} + t(B_{xy} - A_{xy})\bigr)\bigr\|_2, \qquad d_{\text{rad}} = \bigl|r_p - \bigl(r_a + t(r_b - r_a)\bigr)\bigr|$$
   - Birleşik 3B Hata Metriği ($\lambda = 1.0$ varsayılan — $L_1$ üst sınırı, şerit kenarının gerçek maksimum piksel sapmasına birebir eşittir!):
     $$E(P; A, B) = d_{\text{pos}} + \lambda \cdot d_{\text{rad}}$$
     *(Geometrik gerekçe: Merkez çizgi $d_{\text{pos}}$ kadar, yarıçap $d_{\text{rad}}$ kadar saparsa, mürekkep şeridinin dış kenarı en kötü durumda tam $d_{\text{pos}} + d_{\text{rad}}$ kadar kayar! Bu yüzden $L_1$ toplamı, şerit konturunun gerçek Hausdorff sınırını doğrudan garanti eder.)*
3. **Çevrimiçi Artımlı Pencere Algoritması (`push_frozen`):**
   - `window` dizisinin ilk elemanı `W[0]` daima en son kesinleşmiş (`kept`) noktadır.
   - Yeni donmuş nokta $B$ pencere sonuna eklenir (`W[m]`).
   - Eğer `enabled == false` ise `B` doğrudan `out_kept`'e aktarılır ve `window` yalnızca `[B]` olarak sıfırlanır.
   - Tüm iç noktalar $k \in 1 \dots (m-1)$ için $e_k = E(W[k];\; W[0],\; W[m])$ hesaplanır; maksimum hata $e_{\max}$ ve indeksi $k^*$ bulunur.
   - **Durum 1 — Tolerans Aşıldı ($e_{\max} > \varepsilon_{\text{eff}}$):**
     - `W[0..=k*]` alt aralığında geriye kalan nokta sayısı $\ge 3$ ise özyinelemesiz yığınlı (stack-based, sabit `[ (usize, usize); 64 ]` — sıfır heap!) klasik 3B RDP uygulanarak `W[1..=k*]` içindeki gerekli tüm kritik noktalar `out_kept`'e yazılır; `W[k*]` kesinlikle `kept` olur.
     - Pencere başı `k*` noktasına kaydırılır (`W` artık `W[k*..=m]`).
   - **Durum 2 — Cetvel / Düz Çizgi Pencere Tavanı (`W.len() >= window_limit`, yani 64):**
     - Tolerans aşılmamış olsa bile pencere zorla kapatılır: $W[m-1]$ (veya en büyük sapmalı iç nokta) `out_kept`'e yazılır ve pencere `[W[m-1], W[m]]` olarak daraltılır.
4. **Kapanış (`finish`):**
   - Kalan tüm `W[0..=m]` penceresi sabit-yığınlı 3B RDP'den geçirilir; `W[m]` (son nokta) koşulsuz olarak `out_kept`'e eklenir.

### 5. TDD Test Planı & Kabul Kriterleri
- **Birim & Özellik Testleri (`crates/ink-math/tests/simplify_tests.rs`):**
  1. `preserves_pressure_inflection_on_straight_line`: Tam düz yatay çizgi ($y = 0, x \in [0, 100]$, 100 nokta) üzerinde ortada üçgen basınç tepesi ($r: 1.0 \to 4.0 \to 1.0$) varken, 3B RDP'nin tepe noktasını mutlaka koruduğunu ve her atılan noktanın $E(P) \le 0.2\text{ pt}$ kaldığını doğrula.
  2. `zoom_rule_screen_when_zoomed_in`: `zoom = 5.0` iken etkin toleransın `0.04 pt`, `zoom = 0.5` iken etkin toleransın `0.20 pt` olduğunu doğrula.
  3. `ruler_straight_line_window_limit_64`: 200 noktalı tam düz ve sabit basınçlı çizgide pencerenin asla 64 noktayı aşmadığını ve en az 3 ara nokta yayınladığını doğrula.
  4. `online_immutability_invariant`: Vuruş boyunca `out_kept`'e eklenen hiçbir noktanın sonraki `push_frozen` veya `finish` çağrılarında değişmediğini/silinmediğini doğrula.
  5. `storage_reduction_ratio`: 240 Hz el yazısı sentetik vuruşunda `kept_points / input_points <= 0.35` (en az %65 nokta azaltımı) ve `max_discarded_error_pt <= 0.20 pt` olduğunu doğrula.
- **Komut:** `cargo test -p ink-math simplify`

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** Özyinelemeli (recursive) fonksiyonla RDP yazmak (kötü niyetli veya uzun çizgilerde stack overflow riski + FFI güvenliği ihlali). Sabit boyutlu `[(usize, usize); 64]` yığın dizisi ile iteratif yaz.
- **YAPMA:** Henüz donmamış (`unfrozen`) `CleanSample`'ları RDP'ye sokup kesinleştirmek; aksi halde 60 ms sonra gerçek kuvvet geldiğinde zaten atılmış bir nokta geri getirilemez!

---

## `T-005`: Merkez Eğri Uydurma ve Kendi Kendine Kesişmeyen Değişken Genişlikli Şerit (Ribbon) Teselasyonu

### 1. Görev Özeti & Kapsam
- **Ne Yapılıyor:** `T-004` tarafından üretilen kesinleşmiş `StrokePoint` (ve canlı kuyruk) dizisinden:
  1. **Merkez Eğri Uydurma (`CentreLine`):**
     - **`Centripetal Catmull-Rom` ($\alpha = 0.5$):** Asla ilmek (*loop*) veya sahte sivri uç (*cusp*) oluşturmayan parametrik eğri -> eşdeğer Kübik Bézier kontrol noktaları.
     - **`Cubic Bézier` (`reach = 1/3`):** Teğet tabanlı kontrol kolları ($C_1 = P_1 + \frac{1}{3} L \hat{T}_1$, $C_2 = P_2 - \frac{1}{3} L \hat{T}_2$).
     - **`Lines`:** En düşük maliyetli doğrusal mod (A/B benchmark ve çok uzak zoom için).
     - **`Adaptive Simpson` Yay Uzunluğu Kuadratürü (maks. derinlik 10)** + **`quad_too_curvy` $L_\infty$ Eğrilik Testi** (`kurbo::CubicBez` / `QuadBez` entegrasyonu ile kesin düzleştirme ve yay-uzunluğu örneklemesi).
  2. **Değişken Genişlikli Şerit Kontur ve Teselasyon (`RibbonTessellator`):**
     - Eğim-kompanzasyonlu sol/sağ ofset kenarları ($\sigma_i = \text{clamp}(dr/ds,\; -0.5,\; +0.5)$).
     - **`45°` Keskin Dönüş Bölmesi (`splitAngle = 45°`):** Sol/sağ kenar çaprazlaşmalarının %95+'ını sıfır Boolean maliyetiyle yok eden yuvarlak kapaklı alt-şerit bölmesi.
     - **`50°` Dönüş Diski (`turnAngle = 50°`)** ve **`FoldRule::Trim` (varsayılan) vs. `FoldRule::Patch` (`untangleReach = 8`, `foldSlope = 0.7`, `patchSpan = 1`)** iç kenar katlanma/papyon (*bowtie*) giderici!
     - Yuvarlak (`Round`) ve düz (`Flat`) uç kapakları, köşe birleşimleri (`Round`/`Miter`), ve hem **`InkRibbonVertex` (24 B)** hem **`InkVertex` (56 B)** + `u32` üçgen indeks tamponu üretimi.
- **Hangi Mimari Dersten Doğdu:**
  - *CollaNote DK2 dersi:* `CentreLine` (`catmullRomAlpha = 0.5`, `cubicReach = 1/3`, `maxSegment = 1.0 pt`) + `Outline` (`foldRule = .trim`, `slopeLimit = 0.5`, `untangleReach = 8`, `foldSlope = 0.7`, `turnAngle = 50°`, `splitAngle = 45°`, `chunkSize = 48`). `splitAngle (45°) <= turnAngle (50°)` olduğundan keskin dönüşler bölünerek tertemiz çözülür.
  - *Freenotes dersi:* `QuadraticCurve::adaptiveSimpsonAux` (derinlik 10) yay uzunluğu integrasyonu, `FDQuadContourMeasure::quadTooCurvy` ($|0.5 P_1 - 0.25(P_0+P_2)|_\infty > \text{tol}$) ve `FDCircle` dış-teğet zarf topolojisi.

### 2. Kesin Dosya & Modül Haritası

```text
crates/ink-math/src/geometry/
├── mod.rs              # CentreLineOptions, OutlineOptions, StrokeMeshOutput
├── centerline.rs       # Centripetal Catmull-Rom (α=0.5), Tangent Cubic (reach=1/3), kurbo::CubicBez
├── quadrature.rs       # adaptive_simpson_arc_length (max_depth=10), quad_too_curvy, sample_by_arclen
├── outline.rs          # Sol/sağ eğim-kompanzasyonlu kenar, 45° split, FoldRule::Trim & Patch (untangleReach=8)
└── tessellate.rs       # Ribbon -> InkRibbonVertex (24 B) & InkVertex (56 B) + u32 indeks + round/flat caps
```

### 3. Veri Yapıları & API Sözleşmeleri

```rust
// crates/ink-math/src/geometry/mod.rs
use ink_contracts::{InkRibbonVertex, InkVertex, StrokePoint};

#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CentreLineCurve {
    Cubic,       // Teğet + reach = 1/3
    CatmullRom,  // Varsayılan: Centripetal α = 0.5
    Lines,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CapStyle {
    Round, // Varsayılan
    Flat,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FoldRule {
    Trim,  // Varsayılan: komşu disk içinde gömülü iç kenar noktalarını budar
    Patch, // Geriye katlanan kenarı untangleReach=8 içinde çözer + kapsül yama
}

#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CentreLineOptions {
    pub curve: CentreLineCurve,  // Vars: CatmullRom
    pub catmull_rom_alpha: f64,  // Vars: 0.5
    pub cubic_reach: f64,        // Vars: 1.0 / 3.0
    pub max_segment_pt: f64,     // Vars: 1.0 pt (alt örnekleme adım üst sınırı)
    pub flatness_tol_pt: f64,    // Vars: 0.15 pt (kurbo/quad_too_curvy toleransı)
}

#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct OutlineOptions {
    pub cap_style: CapStyle,     // Vars: Round
    pub fold_rule: FoldRule,     // Vars: Trim
    pub slope_limit: f64,        // Vars: 0.5 (|dr/ds| <= 0.5)
    pub untangle_reach: usize,   // Vars: 8
    pub fold_slope: f64,         // Vars: 0.7
    pub patch_span: usize,       // Vars: 1
    pub splits_turns: bool,      // Vars: true
    pub split_angle_deg: f64,    // Vars: 45.0°
    pub turn_discs: bool,        // Vars: true
    pub turn_angle_deg: f64,     // Vars: 50.0°
    pub cap_segments_min: u32,   // Vars: 6
    pub cap_segments_max: u32,   // Vars: 24
}

/// T-012 (ink-sandbox) hata ayıklama görselleştirmesi ve T-011 (ink-eraser) kapalı poligon zarfı için iz yapısı.
#[derive(Clone, Debug, Default)]
pub struct OutlineDebugTrace {
    pub centerline_samples: Vec<[f32; 3]>, // (x, y, radius)
    pub left_edge: Vec<[f32; 2]>,
    pub right_edge: Vec<[f32; 2]>,
    pub split_indices: Vec<usize>,
    pub trimmed_count: usize,
    pub patched_count: usize,
}

pub struct RibbonTessellator { /* önceden ayrılmış çalışma dilimleri */ }

impl RibbonTessellator {
    pub fn new(cl_opts: CentreLineOptions, out_opts: OutlineOptions) -> Self;
    /// Kapalı dış kontur poligonunu (saat yönünün tersi - CCW) üretir (T-011 i_overlay silgisi için!).
    pub fn build_closed_outline_polygon(
        &mut self,
        points: &[StrokePoint],
        out_rings: &mut Vec<Vec<[f64; 2]>>,
        trace: Option<&mut OutlineDebugTrace>,
    );
    /// GPU'ya doğrudan yüklenecek 24 B hafif şerit vertex (`InkRibbonVertex`) + u32 indeks tamponunu doldurur (sıfır yeni tahsisat).
    pub fn tessellate_ribbon(
        &mut self,
        points: &[StrokePoint],
        rgba_packed: u32,
        brush_flags: u32,
        out_vertices: &mut Vec<InkRibbonVertex>,
        out_indices: &mut Vec<u32>,
        trace: Option<&mut OutlineDebugTrace>,
    );
    /// Analitik AA 56 B vertex tamponunu doldurur.
    pub fn tessellate_full(
        &mut self,
        points: &[StrokePoint],
        out_vertices: &mut Vec<InkVertex>,
        out_indices: &mut Vec<u32>,
    );
}
```

### 4. Matematiksel Denklemler, Sabitler ve Adım Adım Algoritma

#### A. Centripetal Catmull-Rom ($\alpha = 0.5$) $\to$ Kübik Bézier Kontrol Noktaları (`centerline.rs`)
Dört ardışık nokta $P_0, P_1, P_2, P_3$ için ($P_0$ başta yansıtılır: $P_{-1} = 2 P_0 - P_1$, sonda $P_{n} = 2 P_{n-1} - P_{n-2}$):
$$d_{ij} = \max\!\left(\|P_j - P_i\|_2,\; 10^{-6}\right)^{\alpha}, \qquad \alpha = 0.5$$
$$C_1 = \frac{d_{01}^2 P_2 - d_{12}^2 P_0 + (2 d_{01}^2 + 3 d_{01} d_{12} + d_{12}^2) P_1}{3 d_{01}(d_{01} + d_{12})}$$
$$C_2 = \frac{d_{23}^2 P_1 - d_{12}^2 P_3 + (2 d_{23}^2 + 3 d_{23} d_{12} + d_{12}^2) P_2}{3 d_{23}(d_{23} + d_{12})}$$
- Yarıçap $r(t)$ aynı segmentte kübik Hermite veya doğrusal-yumuşak $r_1 + (r_2 - r_1)\,t$ ile (böylece `width` asla negatif salınım / Runge overshoot yapmaz!) taşınır.
- **Teğet tabanlı `Cubic` modunda (`reach = 1/3`):** Birim teğetler $\hat{T}_1 = \text{norm}(P_2 - P_0)$, $\hat{T}_2 = \text{norm}(P_3 - P_1)$ ve kiriş $L = \|P_2 - P_1\|_2$:
  $$C_1 = P_1 + \frac{1}{3} L \hat{T}_1, \qquad C_2 = P_2 - \frac{1}{3} L \hat{T}_2$$

#### B. Adaptive Simpson Yay Uzunluğu Kuadratürü (Derinlik 10) & `quad_too_curvy` (`quadrature.rs`)
- Kübik Bézier $B(t)$ için hız fonksiyonu $f(t) = \|B'(t)\|_2$ olmak üzere aralık $[a, b]$'de Simpson tahmini:
  $$S(a, b) = \frac{b - a}{6}\!\left(f(a) + 4 f\!\left(\frac{a+b}{2}\right) + f(b)\right)$$
- Özyinelemesiz/sınırlı derinlik (`max_depth = 10`, hata toleransı $\varepsilon = 10^{-4}\text{ pt}$):
  $$\text{Eğer } |S(a, m) + S(m, b) - S(a, b)| \le 15\varepsilon \text{ veya } \text{depth} == 0 \implies \text{dön } S(a, m) + S(m, b) + \frac{S(a, m) + S(m, b) - S(a, b)}{15}$$
- **Kuadratik Düzlük Testi (`quad_too_curvy`):**
  $$d = \left|0.5 P_1 - 0.25(P_0 + P_2)\right|, \qquad \text{too\_curvy} \iff \max(d_x, d_y) > \text{flatness\_tol}$$

#### C. Keskin Dönüş Bölmesi (`45°`), Eğim-Kompanzasyonlu Ofset ve Katlanma Onarımı (`outline.rs`)
1. **Keskin Dönüş Bölmesi (`splitAngle = 45°`):**
   Her iç örnek $i$ için gelen teğet $\hat{T}_{\text{in}} = \text{norm}(P_i - P_{i-1})$ ve çıkan teğet $\hat{T}_{\text{out}} = \text{norm}(P_{i+1} - P_i)$ arasındaki dönüş açısı:
   $$\Delta \theta_i = \arccos\!\bigl(\text{clamp}(\hat{T}_{\text{in}} \cdot \hat{T}_{\text{out}},\; -1,\; 1)\bigr)$$
   Eğer `splits_turns && Δθ_i >= 45°` ise şerit $P_i$ noktasında iki bağımsız alt-şeride bölünür; ilk alt-şerit $P_i$'de yarım daire (`Round`) kapakla kapanır, ikinci alt-şerit $P_i$'de yarım daire kapakla başlar! (Bu, keskin harf dönüşlerinde öz-kesişimleri tek hamlede ortadan kaldırır.)
2. **Eğim-Kompanzasyonlu Sol/Sağ Kenar Noktaları:**
   Her alt-şerit örneği $i$ için ortalama birim teğet $\hat{T}_i$, birim sol normal $\hat{N}_i = (-T_{i,y},\; T_{i,x})$ ve eğim kıskacı:
   $$\sigma_i = \text{clamp}\!\left(\frac{r_{i+1} - r_{i-1}}{\max(\Delta s_{i-1} + \Delta s_i,\; 10^{-6})},\; -0.5,\; +0.5\right)$$
   $$L_i = P_i + r_i\!\left(-\sigma_i \hat{T}_i + \sqrt{1 - \sigma_i^2}\,\hat{N}_i\right), \qquad R_i = P_i + r_i\!\left(-\sigma_i \hat{T}_i - \sqrt{1 - \sigma_i^2}\,\hat{N}_i\right)$$
   *(Eğim $-\sigma_i \hat{T}_i$ bileşeni, iki farklı yarıçaplı dairenin gerçek dış ortak teğet (*external bitangent*) temas noktasını tam olarak verir!)*
3. **Katlanma Onarımı (`FoldRule::Trim` vs `FoldRule::Patch`):**
   - **Geriye Dönüş Saptama:** Sol kenarda $(L_{i+1} - L_i) \cdot \hat{T}_i < 0$ (veya sağ kenarda $(R_{i+1} - R_i) \cdot \hat{T}_i < 0$) ise iç kenarda katlanma (fold) vardır.
   - **`FoldRule::Trim` (Varsayılan):** Komşu bir diskin içinde gömülü kalan ($\|L_i - P_j\|_2 < r_j \cdot 0.995$, $j \in [i-8, i+8] \setminus \{i\}$) iç kenar noktaları işaretlenip temizlenir; tekil kesişim varsa segment-segment 2B kesişim noktasına (`intersect_segments`) çekilir.
   - **`FoldRule::Patch`:** Katlanma noktası çevresinde $\pm \text{untangle\_reach}$ (`8`) komşulukta kenar öz-kesişimi aranıp tek düğümde birleştirilir; çözülemeyen veya $|\frac{dr}{ds}| > 0.7$ bölgesinde `±patch_span` (`±1`) kapsül/disk üçgen yelpazesi eklenir.
4. **Tek Nokta Vuruşu (Tap Dot) ve Kapak Teselasyonu (`tessellate.rs`):**
   - $N = 1$ (veya toplam uzunluk $< 10^{-4}\text{ pt}$) ise $P_0$ merkezli $r_0$ yarıçaplı tam daire yelpazesi (`N_seg = clamp(ceil(π * r_0 * zoom / 1.5), 12, 32)`) üretilir.
   - Çok noktalı alt-şeritlerde her $(L_i, R_i, L_{i+1}, R_{i+1})$ dörtgeni 2 üçgene (CCW sarım) bölünür; baş/son kapaklar `CapStyle::Round` için yarım daire yelpazesiyle kapatılır.
   - **Tutarlı Sarım Garantisi:** Tüm üçgenler kesinlikle saat yönünün tersi (`cross(v1 - v0, v2 - v0) > 0`) üretilir; dejenere sıfır-alanlı üçgenler (`area < 1e-9`) atlanır.

### 5. TDD Test Planı & Kabul Kriterleri
- **Birim & Geometri Testleri (`crates/ink-math/tests/geometry_tests.rs`):**
  1. `catmull_rom_centripetal_no_cusp`: Kısa-uzun-kısa segment dizisinde (`[(0,0), (1,0), (1,100), (2,100)]`) `α=0.5` eğrisinin sınır kutusu dışına taşmadığını ve kendiyle kesişmediğini doğrula.
  2. `adaptive_simpson_circle_quarter_arc`: $R = 100\text{ pt}$ çeyrek daireyi yakınsayan kübik Bézier'de (`k = 0.55228475`) yay uzunluğunun $50\pi \approx 157.0796\text{ pt}$ değerine `< 0.05 pt` hata ile ulaştığını doğrula.
  3. `sharp_hairpin_45deg_split_zero_bowtie`: $170^\circ$ saç tokası (hairpin) dönüşünde (`r = 8.0 pt`) `FoldRule::Trim` + `split_angle = 45°` sonrası kapalı konturda **0 öz-kesişim (zero self-intersections)** ve tüm üçgenlerin pozitif alanlı (`cross > 0`) olduğunu doğrula.
  4. `single_point_tap_dot_valid_mesh`: Tek noktalı `StrokePoint` girdisinin geçerli kapalı daire üçgenleri ürettiğini ve `NaN` üretmediğini doğrula.
  5. `compact_and_full_vertex_counts_bounded`: 48 noktalı bir donmuş `chunk` için toplam `tessellate_ribbon` süresinin `< 120 µs` olduğunu doğrula.
- **Komut:** `cargo test -p ink-math geometry`

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** Yarıçap $r(t)$'yi Catmull-Rom ile interpole etmek; ani kalınlık sıçramalarında Catmull-Rom salınımı $r(t) < 0$ (negatif yarıçap -> ters dönmüş şerit!) üretebilir. Konumda Catmull-Rom, yarıçapta monotonik Hermite/lineer interpolasyon kullan.
- **YAPMA:** Dış kenarda keskin dönüşte sınırsız `Miter` uzaması bırakmak (uçsuz bucaksız iğne/spike üretir!). `45°` bölme + yuvarlak kapak veya `miter_limit = 2.0` uygula.

---

## `T-006`: Sentetik 240 Hz Kalibrasyon & Regresyon Kıyaslama Paketi

### 1. Görev Özeti & Kapsam
- **Ne Yapılıyor:** İki Windows'lu geliştiricinin fiziksel iPad olmadan bile motorun kalitesini, sayısal kararlılığını ve hızını her PR'da otomatik doğrulayabilmesi için:
  1. Standartlaştırılmış **240 Hz Vuruş Kayıt Formatı** (JSON + CSV okuyucu/yazıcı — Freenotes `phase,timestamp,force,location_x,location_y` CSV düzeni ile CollaNote `StrokeRecording` JSON düzenini birlikte destekler).
  2. **5 Temel Sentetik Apple Pencil Fikstür Üreteci:**
     - `rapid_circles_240hz` (hızlı daireler & spiraller — eğrilik ve `45°` bölme testi),
     - `sharp_cursive_corners_240hz` (keskin el yazısı V/M/W köşeleri — `Fit ±30 ms` tepe koruma testi),
     - `slow_pressure_ramp_240hz` (20 sn yavaş dikey `0.333 -> 4.1667 -> 0.0` basınç rampası — kuvvet eğrisi & `85°/75°` koni testi),
     - `delayed_force_jitter_240hz` (15–87 ms rastgele gecikmeli `ForceUpdate` akışı — `120 ms` uzlaştırma testi),
     - `high_speed_flick_taper_240hz` (`2500–5000 pt/s` hızlı fiske ve uç sivrilmesi — `growIn` & `backAdjust` testi).
  3. **`criterion` Mikrosaniye Performans SLA Kıyaslaması** ve **12-Senaryolu Ablasyon Matrisi** (CollaNote `DK2StrokeBench` eşdeğeri: `Defaults`, `NoSmoothing`, `OneEuroForce`, `OneEuroSpeed`, `ForceOnly`, `SpeedOnly`, `NibOnly`, `NoWaitForce`, `FoldsPatched`, `CubicCenterline`, `HighZoom4x`, `LowZoom0_5x`).
- **Hangi Mimari Dersten Doğdu:**
  - *Freenotes dersi:* 15 adet gerçek iPad Apple Pencil CSV kalibrasyon fikstürünün (`pointy`, `round`, `round_pressure_range`) üretim APK'sı yerine test/benchmark dizininde tutulması.
  - *CollaNote DK2 dersi:* `DK2StrokeBench` içindeki 12 tek-değişkenli ablasyon profili ve `callMean` / `callP90` / `callMax` / `penUp` / `fillMicros` metrikleriyle her algoritma değişikliğinin nesnel olarak ölçülmesi.

### 2. Kesin Dosya & Modül Haritası

```text
crates/ink-math/
├── src/
│   └── recording.rs              # StrokeRecording (JSON), CsvStrokeRow (CSV), sentetik 240 Hz üreteçler
├── fixtures/
│   ├── rapid_circles_240hz.json
│   ├── sharp_cursive_corners_240hz.json
│   ├── slow_pressure_ramp_240hz.json
│   ├── delayed_force_jitter_240hz.json
│   └── high_speed_flick_taper_240hz.json
├── benches/
│   └── ink_pipeline_bench.rs     # Criterion 240 Hz sıcak yol & 12-senaryo ablasyon benchmarkı
└── tests/
    └── regression_sla_tests.rs   # Sayısal doğruluk, determinizm ve p50/p99 mikrosaniye SLA kapıları
```

### 3. Veri Yapıları & API Sözleşmeleri

```rust
// crates/ink-math/src/recording.rs
use ink_contracts::{ForceUpdate, RawTouchSample};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct StrokeRecording {
    pub format_version: u32, // 1
    pub name: String,
    pub sample_rate_hz: f64, // 240.0
    pub device_label: String,
    pub events: Vec<RecordedEvent>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind")]
pub enum RecordedEvent {
    Touch { sample: RawTouchSample },
    EstimatedForce { deliver_at_s: f64, update: ForceUpdate },
}

#[derive(Copy, Clone, Debug, Default, serde::Serialize)]
pub struct PipelineBenchReport {
    pub scenario_name: &'static str,
    pub raw_sample_count: usize,
    pub kept_point_count: usize,
    pub vertex_count: usize,
    pub index_count: usize,
    pub mean_us_per_sample: f64,
    pub p99_us_per_sample: f64,
    pub max_us_per_sample: f64,
    pub pen_up_us: f64,
    pub late_force_updates: u32,
    pub self_intersection_count: usize,
}

pub fn load_recording_json(json: &str) -> Result<StrokeRecording, String>;
pub fn load_recording_csv(csv_str: &str, max_force: f32) -> Result<StrokeRecording, String>;
pub fn generate_synthetic_suite(seed: u64) -> Vec<StrokeRecording>;
pub fn run_ablation_matrix(recordings: &[StrokeRecording]) -> Vec<PipelineBenchReport>;
```

### 4. Matematiksel Denklemler, Sabitler ve Adım Adım Algoritma
1. **Sentetik 240 Hz Zaman Izgarası:** $\Delta t = 1/240 \approx 0.00416667\text{ s}$ + deterministik Xoshiro/LCG mikro-titreşim ($\pm 0.15\text{ ms}$ zaman, $\pm 0.35\text{ pt}$ konum gürültüsü).
2. **Gecikmeli Kuvvet Simülasyonu (`delayed_force_jitter_240hz`):**
   - İlk temas anında `force = 0.3333 / 4.1667` (`ESTIMATED_FORCE` bayrağı açık) ve benzersiz `estimation_update_index` atanır.
   - Gerçek kuvvet `deliver_at_s = t + delay_s` anında teslim edilir; `delay_s` deterministik olarak `[0.015, 0.087]` s aralığında örneklenir (iPad Pro M4 gerçek Bluetooth/sensör dağılımı), ayrıca stres testi için %2 örnekte `0.135 s` (> 120 ms) geç güncelleme enjekte edilir.
3. **12-Senaryolu Ablasyon Matrisi:** Tüm 5 fikstür şu 12 konfigürasyondan geçirilir:
   `Defaults`, `NoSmoothing`, `OneEuroPosition`, `OneEuroForce`, `OneEuroSpeed`, `ForceOnlyWidth`, `SpeedOnlyWidth`, `NibBroadEdgeWidth`, `NoForceWait`, `FoldsPatched`, `CubicCenterline`, `Zoom4x`.
4. **Bit-Kesin Determinizm Denetimi:** Aynı `StrokeRecording` iki kez ardı ardına çalıştırıldığında üretilen `InkRibbonVertex` bayt dizilerinin SHA-256 (veya birebir `==`) özdeş olması zorunludur.

### 5. TDD Test Planı & Kabul Kriterleri
- **Sert Performans SLA'ları (`--release` derlemesinde):**
  - Ortalama tek örnek işleme süresi (`push_raw` -> `Clean` -> `Width` -> `3D RDP` -> `Ribbon Tessellate`): **`< 60 µs / örnek`**
  - 99. yüzdelik (`p99`) örnek işleme süresi: **`< 250 µs`**
  - Kalem kalkışı (`finish()` + `backAdjust` + son `chunk`): **`< 400 µs`**
  - Toplam 120 Hz kare bütçesi (2 adet 240 Hz birleşik örnek / kare): **`< 0.5 ms`** (`8.33 ms` ProMotion bütçesinin `%6`'sından az!)
- **Sayısal Kalite İddiaları (`regression_sla_tests.rs`):**
  1. `slow_pressure_ramp`: Çıktı genişlikleri monotonik artan fazda geriye sıçrama yapmaz, maksimum `|dw/ds| <= 0.305 pt/pt`.
  2. `delayed_force_jitter`: 15–87 ms aralığındaki güncellemelerin **%100'ü** uzlaştırılır (`late_force_updates` yalnızca kasıtlı 135 ms enjekte edilenleri sayar).
  3. `sharp_cursive_corners`: 0 öz-kesişim, `kept_point_count <= 0.40 * raw_sample_count`.
  4. `determinism_exact_bytes`: İki koşu arasında 0 bayt fark.
- **Doğrulama Komutları:**
  ```powershell
  cargo test -p ink-math --release
  cargo bench -p ink-math --bench ink_pipeline_bench
  ```

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** Performans SLA testlerini `debug` (`opt-level = 0`) profilinde sıkı mikrosaniye eşiğiyle kırdırmak! SLA mikrosaniye eşiklerini `#[cfg(not(debug_assertions))]` veya `criterion` benchmarklarında (`--release`) zorla; `debug` testlerinde yalnızca doğruluk/determinizm/sıfır-panik denetle.
- **YAPMA:** Rastgele sayı üretecinde `rand::thread_rng()` (deterministik olmayan tohum) kullanmak; tüm sentetik fikstürler sabit tohum (`seed = 0x494E_4B46_4F52_4745`) ile %100 tekrarlanabilir olmalıdır.
