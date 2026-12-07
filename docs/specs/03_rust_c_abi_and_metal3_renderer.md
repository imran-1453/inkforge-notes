# Teknik Şartname 03: Rust C-ABI, Sıfır-Kopya Bellek ve Metal 3 Render Motoru (`T-013` – `T-018`)

> **Sahip:** Dev A (İmran) — `crates/ink-ffi/`, `apple/InkForgeApp/Metal/`, `apple/InkForgeApp/Canvas/`
> **Mimari İlke:** Apple Silicon Birleşik Bellek (`Unified Memory`) üzerinde **< 5 ns** FFI maliyetiyle sıfır-kopya `MTLBuffer` paylaşımı, 120 Hz ProMotion (`8,33 ms` kare bütçesi), 0-CPU OKLab Akıllı Karanlık Mod, Tembel (`Lazy`) GPU Tuval Tahsisi, Deterministik Bellek Zırhı ve gelecek Android GLES 3.2 paritesi.
> **Temiz-Oda Bildirimi:** Bu şartname, Freenotes ve CollaNote mimari derslerinden sentezlenen %100 özgün, temiz-oda (`clean-room`) mühendislik tasarımıdır.

---

## İçindekiler ve Görev Haritası

| Görev ID | Başlık | Ana Dizin / Modül | Birincil SLA / Hedef |
| :--- | :--- | :--- | :--- |
| **`T-013`** | Sıfır-Kopya Rust-to-Swift C-ABI (`crates/ink-ffi/`) ve `.xcframework` Paketleme | `crates/ink-ffi/`, `scripts/build_xcframework.sh` | FFI çağrı süresi `< 5 ns`, 0 panik sızıntısı, 16 KB ELF Android hazırlığı |
| **`T-014`** | Apple Silicon Birleşik Bellek Üçlü-Tamponlu `MTLBuffer` Halkası | `apple/InkForgeApp/Metal/TripleBufferRing.swift` | 0 CPU→GPU kopyası, `DispatchSemaphore(value: 3)`, p99 `< 250 µs` CPU |
| **`T-015`** | Tam Metal 3 Shader Paketi (`Shaders.metal`: Şerit, Damga, Çift-Doku, Geçici) | `apple/InkForgeApp/Metal/Shaders.metal` | `fwidth` AA, `half4` FP16 damgalar, `is_null_texture` hızlı yol |
| **`T-016`** | 0-CPU OKLab / HSV Akıllı Karanlık Mod ve Prosedürel Kağıt Şablonu Shader'ı | `apple/InkForgeApp/Metal/DarkModePaperShaders.metal` | `< 0,5 ms` GPU karanlık mod, 0 bulanık PDF ölçekleme, `isBitmapAllBlack` |
| **`T-017`** | Tembel `MetalCanvasView`, Çift Katmanlı Tiling ve `VectorTemporaryLayer` | `apple/InkForgeApp/Canvas/` | 20–45 MB/sayfa VRAM tasarrufu, `fadeDuration = 0.0 s`, `16384 px / 100 MP` tavan |
| **`T-018`** | Deterministik Bellek Zırhı, Stall Watchdog ve Android GLES 3.2 Parite Arayüzü | `apple/InkForgeApp/Metal/MemoryBudgetGuard.swift`, `crates/ink-contracts/` | `avail/4` bitmap tavanı, `Watchdog 0,4 s`, `MainThreadTripwire` |

---

## Mimari Genel Bakış: 240 Hz Sıcak Yol vs. Soğuk Yol Ayrımı

```mermaid
flowchart LR
    subgraph HotPath["240 Hz / 120 Hz Sıcak Yol (Sıfır Kopya — NO UniFFI, NO JSON)"]
        TOUCH["UIResponder InkTouchView (Swift 6)"] -->|"RawTouchSample[] (~3 ns extern C)"| FFI["crates/ink-ffi (C-ABI, panic-safe)"]
        FFI -->|"In-place *mut InkVertex / *mut StampInstance"| RING["Triple-Buffered MTLBuffer (.storageModeShared)"]
        RING -->|"0 memcpy (Apple Silicon Unified RAM)"| MTL["Metal 3 Command Encoder (Shaders.metal)"]
        MTL -->|"Dual-Texture + OKLab + Procedural Paper"| GLASS["CAMetalLayer (1-Frame UIUpdateLink)"]
    end

    subgraph ColdPath["Soğuk Yol (Arka Plan Actor / UniFFI)"]
        DOC["Belge Aç/Kaydet, Undo/Redo, CRDT, PDF"] -.->|"UniFFI / Async"| CORE["ink-doc / ink-storage / ink-crdt"]
    end
```

---

## `T-013`: Sıfır-Kopya Rust-to-Swift C-ABI (`crates/ink-ffi/`) ve `.xcframework` Paketleme

### 1. Görev Özeti & Kapsam
240 Hz Apple Pencil dokunma akışında (`4,167 ms` örnek aralığı) ve 120 Hz ProMotion kare bütçesinde (`8,333 ms`) Swift kabuğu ile Rust çekirdeği (`ink-math`, `ink-brushes`, `ink-eraser`) arasındaki köprünün serileştirme, heap tahsisi ve ARC/CoW maliyeti **sıfır** olmalıdır.
- **Dersler:**
  - *Swift vs. Rust Raporu:* Sıcak yolda `UniFFI` / JSON / Protobuf kullanımı her karede `+50–300 µs` kopya/ARC yükü doğururken, ham `extern "C"` + `#[repr(C)]` + paylaşımlı `MTLBuffer` işaretçisi çağrı başına yalnızca `~2–5 ns` (~10–15 ARM64 çevrimi) tutar.
  - *Freenotes `libclipper2.so`:* Bit-paketli 64-bit dönüş değerleri (`getFirstPointPacked`), `ptr == 0 || ptr == -1` sentinel kontrolleri, sihirli sayı doğrulaması (`0x4E565442`) ve Android tarafında `@CriticalNative` ile `JNIEnv*` yükünü yok eden sıcak yol erişimi.
- **Kapsam:**
  1. `crates/ink-ffi/` içinde tüm 240 Hz sıcak yol fonksiyonlarının saf `extern "C"` olarak export edilmesi.
  2. `cbindgen` ile `ink_core.h` + `module.modulemap` otomatik üretimi.
  3. Bit-paketli `u64` delta dönüşleri `(offset << 32) | count` ve çoklu çıktı için `StrokePatchHeader`.
  4. `[profile.release]` `panic = "unwind"` + FFI sınırında `std::panic::catch_unwind` -> `InkFfiStatus::InternalPanic (-99)` + sıcak-yol `#![deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used)]`.
  5. `aarch64-apple-ios` (gerçek iPad) ve `aarch64-apple-ios-sim` (Apple Silicon Simulator) hedeflerini tek `InkCore.xcframework` paketinde toplayan betik.
  6. Gelecek Android köprüsü için paralel `cdylib` (`16 KB` ELF sayfa hizalaması + `@CriticalNative` uyumlu JNI köprü iskeleti).

### 2. Kesin Dosya & Modül Haritası

```text
crates/ink-ffi/
├── Cargo.toml                  # crate-type = ["staticlib", "cdylib", "rlib"]
├── build.rs                    # cbindgen ile target/include/ink_core.h üretir
├── cbindgen.toml               # C11 başlık kuralları, prefix/guard tanımları
├── module.modulemap            # Swift clang modül tanımı (module InkCoreFFI)
└── src/
    ├── lib.rs                  # Modül dışa aktarımları (hot_path + cold_path)
    ├── hot_path.rs             # Opaque InkEngine + 240 Hz extern "C" giriş noktaları
    ├── cold_path.rs            # Arka plan UniFFI belge/sync sözleşmeleri (hot path yasak!)
    ├── guard.rs                # catch_unwind, null/-1 sentinel, hizalama & kapasite doğrulama
    ├── packing.rs              # Bit-paketli (offset << 32) | count yardımcıları
    └── android_jni.rs          # #[cfg(target_os = "android")] @CriticalNative JNI köprüsü
scripts/
├── build_xcframework.sh        # macOS CI + local Mac .xcframework paketleyici
└── build_android_so.sh         # Gelecek Android cargo-ndk + 16 KB ELF doğrulayıcı
```

**`crates/ink-ffi/Cargo.toml` Bağımlılıkları:**
- `ink-contracts = { path = "../ink-contracts" }`
- `ink-math = { path = "../ink-math" }`
- `ink-brushes = { path = "../ink-brushes" }`
- `ink-eraser = { path = "../ink-eraser" }`
- `[target.'cfg(target_os = "android")'.dependencies]`: `jni = { version = "0.21", default-features = false }`
- `[build-dependencies]`: `cbindgen = "0.27"`
- Kök `Cargo.toml` Release profili: `panic = "unwind"` (`catch_unwind` + `UniFFI` panik çevirisi için zorunlu), `lto = "fat"`, `codegen-units = 1`, `opt-level = "s"`, `strip = true`.

### 3. Tam Struct / ABI / Header Sözleşmeleri

#### A. Paylaşımlı `#[repr(C)]` Veri Yapıları ([`docs/CONTRACTS.md`](../CONTRACTS.md) ve `crates/ink-contracts/src/lib.rs` ile Bit-Birebir Hizalı)

```rust
/// 240 Hz ham dokunma örneği (Swift UITouch -> Rust). Boyut: 48 bayt, Hizalama: 8 bayt.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RawTouchSample {
    pub x: f32,                       // +0x00: Sayfa uzayı X (PDF pt)
    pub y: f32,                       // +0x04: Sayfa uzayı Y (PDF pt)
    pub force: f32,                   // +0x08: Normalize [0.0, 1.0] (ESTIMATED_FORCE biti ile)
    pub altitude: f32,                // +0x0C: Eğim açısı [0, pi/2] radyan
    pub azimuth: f32,                 // +0x10: Yön açısı [-pi, pi] radyan
    pub roll_angle: f32,              // +0x14: Apple Pencil Pro barrel roll [0, 2*pi] radyan
    pub timestamp_sec: f64,           // +0x18: Monotonik UITouch.timestamp (saniye)
    pub estimation_update_index: u64, // +0x20: UITouch.estimationUpdateIndex (0 = kesin/yok)
    pub phase: u8,                    // +0x28: 0=Began, 1=Moved, 2=Ended, 3=Cancelled, 4=Predicted
    pub input_kind: u8,               // +0x29: 0=Stylus, 1=Finger, 2=Mouse, 3=Trackpad
    pub flags: u16,                   // +0x2A: bit0=ESTIMATED_FORCE, bit1=ESTIMATED_ALTITUDE, bit2=HAS_ROLL, bit3=HOVER
    pub zoom_scale: f32,              // +0x2C: Aktif viewport zoom ölçeği (screen-space merge & 3D RDP)
}
const _: () = assert!(core::mem::size_of::<RawTouchSample>() == 48);
const _: () = assert!(core::mem::align_of::<RawTouchSample>() == 8);

/// Tam özellikli GPU vuruş köşesi (Metal 3 / GLES 3.2 parite). Boyut: 56 bayt, Hizalama: 4 bayt.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InkVertex {
    pub pos: [f32; 2],                // +0x00: Sayfa uzayı (x, y)
    pub normal: [f32; 2],             // +0x08: Birim dış normal (AA kenar yumuşatma)
    pub uv: [f32; 2],                 // +0x10: (u: yay/genişlik, v: [-1.0, +1.0] kenar mesafesi)
    pub color: [f32; 4],              // +0x18: Premultiplied doğrusal RGBA
    pub width: f32,                   // +0x28: Yerel çizgi kalınlığı (pt)
    pub arc_length: f32,              // +0x2C: Kümülatif yay uzunluğu (kesikli/doku fazı)
    pub edge_aa: f32,                 // +0x30: Analitik kenar mesafesi (-1..+1, fwidth AA)
    pub brush_flags: u32,             // +0x34: bit0=HIGHLIGHTER, bit1=PREDICTED, bit2=TAPE, bit3=LASER
}
const _: () = assert!(core::mem::size_of::<InkVertex>() == 56);

/// Hafif vektör şerit köşesi (2.3x daha düşük bant genişliği). Boyut: 24 bayt, Hizalama: 4 bayt.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InkRibbonVertex {
    pub pos: [f32; 2],                // +0x00: Sayfa uzayı (x, y)
    pub rgba_packed: u32,             // +0x08: Paketli premultiplied RGBA8Unorm
    pub edge_dist: f32,               // +0x0C: [-1.0, +1.0] analitik fwidth AA
    pub arc_length: f32,              // +0x10: Kesikli/noktalı yay uzunluğu fazı
    pub flags: u32,                   // +0x14: Fırça bayrakları
}
const _: () = assert!(core::mem::size_of::<InkRibbonVertex>() == 24);

/// Metal 3 / GLES 3.2 hardware-instanced damga örneği. Boyut: 32 bayt, Hizalama: 4 bayt.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StampInstance {
    pub center: [f32; 2],             // +0x00: Damga merkezi (x, y)
    pub size: [f32; 2],               // +0x08: (yarıçap_x, yarıçap_y)
    pub rotation_rad: f32,            // +0x10: Fragment UV dönüş açısı
    pub opacity: f32,                 // +0x14: [0.0, 1.0] eğim/basınç modüleli opaklık
    pub rgba_packed: u32,             // +0x18: Paketli premultiplied renk
    pub texture_slot_and_seed: u32,   // +0x1C: Alt 16 bit = atlas slot ID (bit15=multicolor FP16), üst 16 bit = LCG seed / lazer yaş
}
const _: () = assert!(core::mem::size_of::<StampInstance>() == 32);

/// Artımlı tampon güncelleme başlığı (delta patch). Boyut: 48 bayt, Hizalama: 8 bayt.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrokePatchHeader {
    pub stroke_id_lo: u64,            // +0x00: 128-bit UUID alt 64 bit
    pub stroke_id_hi: u64,            // +0x08: 128-bit UUID üst 64 bit
    pub first_vertex_offset: u32,     // +0x10: MTLBuffer içinde güncellenen başlangıç indeksi
    pub vertex_count: u32,            // +0x14: Bu yamada yazılan vertex sayısı
    pub frozen_vertex_count: u32,     // +0x18: Dondurulmuş (değişmeyecek) vertex sınırı
    pub stamp_count: u32,             // +0x1C: Yazılan StampInstance sayısı
    pub dirty_min: [f32; 2],          // +0x20: Etkilenen AABB sol-üst (kısmi tile invalidation)
    pub dirty_max: [f32; 2],          // +0x28: Etkilenen AABB sağ-alt
}
const _: () = assert!(core::mem::size_of::<StrokePatchHeader>() == 48);
const _: () = assert!(core::mem::align_of::<StrokePatchHeader>() == 8);

/// C-ABI durum kodları (0 = başarı, negatif = hata).
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InkFfiStatus {
    Ok = 0,
    NullPointer = -1,
    BufferTooSmall = -2,
    InvalidHandle = -3,
    InvalidArgument = -4,
    OutOfMemory = -5,
    StrokeNotActive = -6,
    InternalPanic = -99,
}

/// Sıcak yol aktif fırça parametre paketi. Boyut: 48 bayt, Hizalama: 4 bayt.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrushConfigC {
    pub brush_kind: u8,               // 0=Fountain, 1=Ballpoint, 2=Technical, 3=Calligraphy, 4=Pencil,
                                      // 5=Highlighter, 6=Watercolor, 7=Dashed, 8=Laser, 9=MaskingTape
    pub width_source: u8,             // 0=Fixed, 1=Force, 2=Speed, 3=ForceAndSpeed, 4=Nib
    pub nib_rule: u8,                 // 0=None, 1=DownStroke, 2=BroadEdge
    pub rotation_mode: u8,            // 0=Fixed, 1=Random, 2=Ahead, 3=Period, 4=Fluid
    pub base_width: f32,              // Temel kalınlık (pt)
    pub min_width_mul: f32,           // Varsayılan 0.40
    pub max_width_mul: f32,           // Varsayılan 2.02
    pub nib_angle_rad: f32,           // Varsayılan PI/2 (90°), Pencil Pro rollAngle ile dinamik
    pub nib_thin: f32,                // Varsayılan 0.60
    pub streamline: f32,              // [0.0, 1.0] stabilizasyon şiddeti
    pub opacity: f32,                 // [0.0, 1.0]
    pub rgba_packed: u32,             // Premultiplied renk
    pub stamp_spacing: f32,           // Çap yüzdesi (ör. 0.15)
    pub flags: u32,                   // bit0=STRAIGHT_SNAP, bit1=NON_BUILDUP, bit2=PRESSURE_CONE_85_75
    pub reserved: u32,                // 16-bayt hizalama ve ileri uyumluluk (0)
}
const _: () = assert!(core::mem::size_of::<BrushConfigC>() == 48);

/// Silgi bölmesi sonrası oluşan tek bir alt-vuruşun düz tampon tanımlayıcısı. Boyut: 48 bayt, Hizalama: 8 bayt.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EraserSplitDescriptorC {
    pub removed_id_lo: u64,
    pub removed_id_hi: u64,
    pub replacement_id_lo: u64,       // 0 ise tamamen silindi
    pub replacement_id_hi: u64,
    pub first_point_offset: u32,
    pub point_count: u32,
    pub flags: u32,                   // bit0=WHOLE_REMOVED, bit1=SPLIT_REPLACEMENT
    pub reserved: u32,
}
const _: () = assert!(core::mem::size_of::<EraserSplitDescriptorC>() == 48);
const _: () = assert!(core::mem::align_of::<EraserSplitDescriptorC>() == 8);
```

#### B. Kesin `extern "C"` Fonksiyon İmzaları (`crates/ink-ffi/src/hot_path.rs` — [`docs/CONTRACTS.md`](../CONTRACTS.md) §3 ile Birebir Eşli)

```rust
/// Opaque motor tutamacı (Swift tarafında tekil RAII sahiplikli OpaquePointer; deinit içinde bir kez yok edilip nil yapılır).
pub struct InkEngine;

#[no_mangle]
pub extern "C" fn ink_core_abi_version() -> u32;

#[no_mangle]
pub unsafe extern "C" fn ink_engine_create(
    max_vertex_capacity: usize,
    max_stamp_capacity: usize,
) -> *mut InkEngine;

#[no_mangle]
pub unsafe extern "C" fn ink_engine_destroy(eng: *mut InkEngine);

#[no_mangle]
pub unsafe extern "C" fn ink_get_last_error(eng: *const InkEngine) -> InkFfiStatus;

#[no_mangle]
pub unsafe extern "C" fn ink_stroke_begin(
    eng: *mut InkEngine,
    stroke_id_lo: u64,
    stroke_id_hi: u64,
    layer_id: u32,
    brush: *const BrushConfigC,
) -> InkFfiStatus;

/// 240 Hz coalescedTouches paketini sıfır heap tahsisiyle işler.
#[no_mangle]
pub unsafe extern "C" fn ink_push_samples(
    eng: *mut InkEngine,
    samples: *const RawTouchSample,
    sample_count: usize,
) -> InkFfiStatus;

/// Apple Pencil estimationUpdateIndex (15-87 ms gecikmeli gerçek kuvvet) uzlaştırması.
#[no_mangle]
pub unsafe extern "C" fn ink_update_force(
    eng: *mut InkEngine,
    estimation_update_index: u64,
    real_force: f32,
    real_altitude: f32,
    real_azimuth: f32,
) -> InkFfiStatus;

/// Geçici predictedTouches paketini (asla kalıcı modele eklenmez) günceller.
#[no_mangle]
pub unsafe extern "C" fn ink_set_predicted_samples(
    eng: *mut InkEngine,
    predicted: *const RawTouchSample,
    count: usize,
) -> InkFfiStatus;

#[no_mangle]
pub unsafe extern "C" fn ink_clear_predicted(eng: *mut InkEngine) -> InkFfiStatus;

/// Doğrudan Apple Silicon .storageModeShared MTLBuffer işaretçisine sıfır-kopya yazar (56 B InkVertex).
/// Dönen değer: (first_offset << 32) | written_count (hata durumunda u64::MAX).
#[no_mangle]
pub unsafe extern "C" fn ink_tessellate_into(
    eng: *mut InkEngine,
    out_verts: *mut InkVertex,
    out_cap: usize,
    out_patch: *mut StrokePatchHeader,
) -> u64;

/// Hafif vektör şerit köşesi (24 B InkRibbonVertex) doğrudan MTLBuffer yazımı.
#[no_mangle]
pub unsafe extern "C" fn ink_tessellate_ribbon_into(
    eng: *mut InkEngine,
    out_verts: *mut InkRibbonVertex,
    out_cap: usize,
    out_patch: *mut StrokePatchHeader,
) -> u64;

/// Dokulu / kurşun kalem / damga fırçaları için doğrudan StampInstance (32 B) MTLBuffer yazımı.
#[no_mangle]
pub unsafe extern "C" fn ink_tessellate_stamps_into(
    eng: *mut InkEngine,
    out_stamps: *mut StampInstance,
    out_cap: usize,
    out_patch: *mut StrokePatchHeader,
) -> u64;

/// Vuruşu sonlandırır, 3B RDP + 45° şerit + 0-ms ScribbleToErase/DrawnShape denetimi yapar.
/// out_gesture_kind: 0=NormalStroke, 1=AutoShapeSnapped, 2=ScribbleErased.
#[no_mangle]
pub unsafe extern "C" fn ink_stroke_end(
    eng: *mut InkEngine,
    out_verts: *mut InkVertex,
    out_cap: usize,
    out_patch: *mut StrokePatchHeader,
    out_gesture_kind: *mut u8,
) -> InkFfiStatus;

#[no_mangle]
pub unsafe extern "C" fn ink_stroke_cancel(eng: *mut InkEngine) -> InkFfiStatus;

/// Poligon silgi (i_overlay) & rstar R*-Tree sıcak yolu.
/// mode: 0=WholeStroke, 1=PrecisionVectorSlice, 2=HighlighterOnly.
#[no_mangle]
pub unsafe extern "C" fn ink_eraser_move_slice(
    eng: *mut InkEngine,
    x: f32,
    y: f32,
    radius: f32,
    mode: u8,
    out_affected_ids_lo: *mut u64,
    out_affected_ids_hi: *mut u64,
    out_cap: usize,
    out_written: *mut usize,
) -> InkFfiStatus;

/// R*-Tree hızlı alan/kement sorgusu (< 10 us @ 100k stroke).
#[no_mangle]
pub unsafe extern "C" fn ink_hit_test_rect(
    eng: *const InkEngine,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    out_ids_lo: *mut u64,
    out_ids_hi: *mut u64,
    out_cap: usize,
    out_written: *mut usize,
) -> InkFfiStatus;

/// Son tamamlanan vuruşun 3B-RDP sonrası StrokePoint (24 B) dizisini sıfır-heap dışa aktarır.
#[no_mangle]
pub unsafe extern "C" fn ink_stroke_export_points(
    eng: *const InkEngine,
    out_points: *mut StrokePoint,
    out_cap: usize,
    out_written: *mut usize,
) -> InkFfiStatus;

/// Aktif sayfa R*-Tree uzamsal indeksini sıfırlar.
#[no_mangle]
pub unsafe extern "C" fn ink_page_clear(eng: *mut InkEngine) -> InkFfiStatus;

/// Sayfa açılış hidrasyonu, Undo/Redo ve CRDT Add/Transform sonrası vuruşu R*-Tree'ye yazar.
#[no_mangle]
pub unsafe extern "C" fn ink_page_upsert_stroke(
    eng: *mut InkEngine,
    stroke_id_lo: u64,
    stroke_id_hi: u64,
    layer_id: u32,
    brush: *const BrushConfigC,
    points: *const StrokePoint,
    point_count: usize,
) -> InkFfiStatus;

/// Undo/Redo ve CRDT Tombstone sonrası vuruşu R*-Tree indeksinden kaldırır.
#[no_mangle]
pub unsafe extern "C" fn ink_page_remove_stroke(
    eng: *mut InkEngine,
    stroke_id_lo: u64,
    stroke_id_hi: u64,
) -> InkFfiStatus;

/// ink_eraser_move_slice tarafından biriktirilen bölünmüş alt-vuruşları düz tamponlara aktarır.
#[no_mangle]
pub unsafe extern "C" fn ink_eraser_drain_splits(
    eng: *mut InkEngine,
    out_splits: *mut EraserSplitDescriptorC,
    out_split_cap: usize,
    out_splits_written: *mut usize,
    out_points: *mut StrokePoint,
    out_point_cap: usize,
    out_points_written: *mut usize,
) -> InkFfiStatus;
```

#### C. `module.modulemap` ve `cbindgen.toml`

```text
// crates/ink-ffi/module.modulemap
module InkCoreFFI {
    header "ink_core.h"
    export *
}
```

```toml
# crates/ink-ffi/cbindgen.toml
language = "C"
include_guard = "INK_CORE_FFI_H"
autogen_warning = "/* Otomatik uretildi (cbindgen) - elle duzenlemeyin. */"
pragma_once = true
cpp_compat = true
sys_includes = ["stdint.h", "stddef.h", "stdbool.h"]

[export]
include = [
  "InkEngine", "RawTouchSample", "InkVertex", "InkRibbonVertex", "StampInstance",
  "StrokePatchHeader", "BrushConfigC", "InkFfiStatus"
]
```

### 4. Adım Adım Algoritma, Sabitler & Uç Durumlar

1. **Tekil Sahiplik (RAII) + İşaretçi/Hizalama/Kapasite Koruması (`guard.rs`):**
   - `InkEngine` ham C-ABI tutamacı **tekil sahiplik (unique ownership)** sözleşmesine tabidir: Swift tarafındaki `InkEngineHandle` sarmalayıcısı `OpaquePointer?` tutar, `deinit` veya `close()` içinde `ink_engine_destroy(ptr)` çağrısını **tam bir kez** yapıp tutamacı anında `nil` yapar (serbest bırakılmış bellek üzerinde *magic* okumak C/Rust'ta tanımsız davranış — UAF — olduğu için asla yapılmaz).
   - Her FFI girişinde `ptr.is_null()`, sentinel `(ptr as usize) == usize::MAX` (*Freenotes `ptr == 0 || ptr == -1` dersi*), `ptr.is_aligned()` ve `cap * size_of::<T>() <= isize::MAX` doğrulaması yapılır; `NULL` çağrıları paniksiz `InkFfiStatus::NullPointer (-1)` (hizasız/sentinel tutamaçlar `InkFfiStatus::InvalidHandle (-3)`) döner.
   - `ink_engine_destroy(NULL)` güvenli no-op'tur; Swift sarmalayıcısı `nil` sıfırlaması sonrası ikinci çağrıyı UAF üretmeden güvenle reddeder.
2. **Bit-Paketleme Sözleşmesi (`packing.rs`):**
   - `#[inline(always)] pub fn pack_delta(offset: u32, count: u32) -> u64 { ((offset as u64) << 32) | (count as u64) }`
   - Swift tarafında: `let offset = Int(packed >> 32)`, `let count = Int(packed & 0xFFFF_FFFF)`.
   - `packed == u64::MAX` (`0xFFFF_FFFF_FFFF_FFFF`) genel hata göstergesidir (kesin neden her zaman `ink_get_last_error(eng)` içine kaydedilir). Swift **yalnızca** `ink_get_last_error(eng) == InkFfiStatus.BufferTooSmall` olduğunda `MTLBuffer` kapasitesini `2×` büyütüp çağrıyı tekrarlar; `StrokeNotActive`, `NullPointer`, `InvalidArgument`, `InvalidHandle` veya `InternalPanic` durumlarında tampon büyütme/yeniden deneme **ASLA** yapılmaz.
3. **Panik Bariyeri & Release `panic = "unwind"` Güvenliği:**
   - Hem Debug/Test hem de Release profillerinde (`[profile.release]` `panic = "unwind"` + `crates/ink-ffi/src/lib.rs` içinde `#[cfg(panic = "abort")] compile_error!(...)` derleme koruması) her `extern "C"` fonksiyonu `std::panic::catch_unwind(AssertUnwindSafe(|| ...))` ile sarılarak Rust paniğinin C/Swift yığınına sıçraması (Undefined Behavior) ve öğrencinin kaydedilmemiş notunu `SIGABRT` ile kaybetmesi önlenir (`InkFfiStatus::InternalPanic = -99` / `u64::MAX` + `last_error = InternalPanic`; ayrıca `UniFFI` soğuk-yol panik çevirisi de release'de aktif kalır; `cargo test --release -p ink-ffi` ile CI'da kilitlenir).
   - Ek savunma derinliği olarak tüm sıcak-yol crate'lerinde `#![cfg_attr(not(test), deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used))]` zorunludur.
4. **`.xcframework` Paketleme Betiği (`scripts/build_xcframework.sh`):**
   - Adım 1: `cargo build --release --target aarch64-apple-ios -p ink-ffi`
   - Adım 2: `cargo build --release --target aarch64-apple-ios-sim -p ink-ffi`
   - Adım 3: `cbindgen` çıktısını `target/xcframework/headers/ink_core.h` + `module.modulemap` dizinine kopyala.
   - Adım 4: `xcodebuild -create-xcframework -library target/aarch64-apple-ios/release/libink_ffi.a -headers target/xcframework/headers -library target/aarch64-apple-ios-sim/release/libink_ffi.a -headers target/xcframework/headers -output apple/Frameworks/InkCore.xcframework`.
   - Boyut hedefi: `libink_ffi.a` sıkıştırılmış ARM64 slice `< 3,5 MB`.
5. **Gelecek Android `cdylib` + 16 KB ELF + `@CriticalNative` Hazırlığı:**
   - Google Play'in Android 15+ zorunlu **16 KB bellek sayfası hizalaması** için `build_android_so.sh` içinde `RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384"` sabitlenir.
   - `android_jni.rs` içinde sıcak yol okuyucuları (`nativePushAndTessellate`, `nativeGetBufferCount`) `JNIEnv*` almayan `@CriticalNative` imzalarına uygun tasarlanır; `readelf -l libink_ffi.so | grep LOAD` çıktısında `Align` değeri `0x4000` (16384) doğrulanır.

### 5. Test Planı & Kabul Kriterleri

- **Windows Birim Testleri (`cargo test -p ink-ffi`):**
  1. `test_struct_abi_sizes_and_alignments`: `RawTouchSample == 48 B (align 8)`, `InkVertex == 56 B`, `InkRibbonVertex == 24 B`, `StampInstance == 32 B`, `StrokePatchHeader == 48 B (align 8)`, `BrushConfigC == 48 B`, tüm alan ofsetleri `offset_of!` ile kilitlenir.
  2. `test_null_and_sentinel_pointers_never_crash`: `null()`, `-1isize as *mut _`, hizasız işaretçiler ve `ink_engine_destroy(null())` çağrılarının hepsi UAF/panik olmadan beklenen `NullPointer` / `InvalidHandle` hata kodunu döner (çift serbest bırakma güvenliği, serbest bırakılmış ham işaretçiyi okumadan Swift tekil RAII sarmalayıcısının `destroy` sonrası `nil` sıfırlamasıyla doğrulanır).
  3. `test_buffer_too_small_returns_sentinel_and_recovers`: `out_cap = 2` verildiğinde `u64::MAX` ve `ink_get_last_error(eng) == InkFfiStatus::BufferTooSmall` döner; dahili motor durumu bozulmadan büyük tamponla tekrar çağrıldığında tüm köşeler eksiksiz yazılır.
  4. `test_bit_packing_roundtrip`: `pack_delta(offset, count)` uç değerlerde (`0`, `u32::MAX - 1`) kayıpsız çözülür.
  5. `test_ffi_latency_benchmark` (`criterion`): 100.000 boş + 4-örnekli `ink_push_samples` + `ink_tessellate_ribbon_into` çağrısında FFI sınır ek yükü `< 5 ns`, 4-örnek işleme + tampon yazımı medyan `< 60 µs`.
- **Mac CI Doğrulama Komutu:**
  ```bash
  ./scripts/build_xcframework.sh
  test -f apple/Frameworks/InkCore.xcframework/ios-arm64/libink_ffi.a
  test -f apple/Frameworks/InkCore.xcframework/ios-arm64-simulator/libink_ffi.a
  clang -fsyntax-only -x c apple/Frameworks/InkCore.xcframework/ios-arm64/Headers/ink_core.h
  ```
- **Kabul Kriterleri:** Sıfır `clippy` uyarısı, `ink_core.h` geçerli C11 olarak `clang` ile derlenir, Swift `import InkCoreFFI` uyarısız bağlanır, `.xcframework` boyutu `< 4,0 MB/slice`.

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** 240 Hz sıcak yolda `UniFFI`, JSON, Protobuf veya `String`/`Vec` kopyalayan köprü kullanma (`+50–300 µs` ARC/heap fırtınası).
- **YAPMA:** Rust'tan `Box::into_raw` ile tahsis edilen bir vertex tamponunu Swift'e verip Swift'in `free()` çağırmasını bekleme — ayırıcı (allocator) uyumsuzluğu çöker! Tamponun sahibi daima Swift'in `.storageModeShared` `MTLBuffer`'ıdır; Rust yalnızca ödünç alınan `*mut InkVertex` dilimine yazar.
- **YAPMA:** `cbindgen` başlığını elle düzenleme; tek doğruluk kaynağı `crates/ink-contracts` + `crates/ink-ffi` olmalıdır.
- **YAPMA:** Release derlemesinde `Crypto++` benzeri devasa statik C++ kütüphanelerini `-fvisibility=hidden` olmadan bağlama.

---

## `T-014`: Apple Silicon Birleşik Bellek Üçlü-Tamponlu `MTLBuffer` Halkası

### 1. Görev Özeti & Kapsam
Apple Silicon (M1–M4, A14–A18) yongalarında CPU ve GPU aynı fiziksel birleşik belleği (`Unified Memory`) paylaşır. `MTLResourceOptions.storageModeShared` ile ayrılan `MTLBuffer` belleğine Rust doğrudan yazdığında, Metal GPU aynı fiziksel bellek sayfasından **sıfır `memcpy`** ile okur. Ancak GPU bir önceki kareyi (N-1) çizerken CPU'nun (Rust) bir sonraki kareyi (N) aynı bellek bölgesine yazması **veri yarışı (visual tearing / flickering)** yaratır.
- **Kapsam:**
  1. `TripleBufferRing<Element>` generic sıfır-kopya halka yöneticisi (`kMaxInFlightFrames = 3`).
  2. `DispatchSemaphore(value: 3)` + `MTLCommandBuffer.addCompletedHandler` ile kilitlenmesiz (deadlock-free) CPU/GPU senkronizasyonu.
  3. Sabit başlangıç kapasitesi + GPU-güvenli gecikmeli yeniden boyutlandırma (*deferred growth*).
  4. `MTLStorageMode.memoryless` 4x MSAA renk eki (`multisampleColorTexture`) ile TBDR tile belleğinde **0 bayt VRAM** anti-aliasing.

### 2. Kesin Dosya & Modül Haritası

```text
apple/InkForgeApp/Metal/
├── TripleBufferRing.swift          # Generic .storageModeShared 3'lü halka (InkVertex / StampInstance / FrameUniforms)
├── FrameSynchronizer.swift         # DispatchSemaphore(value: 3) + kare zaman aşımı & telemetry
├── MemorylessMSAATarget.swift      # Apple TBDR GPU memoryless 4x MSAA render pass yardımcısı
└── MetalDeviceContext.swift        # Singleton MTLDevice, MTLCommandQueue, MTLLibrary, PipelineCache
```

### 3. Tam Struct / Protocol Sözleşmeleri

```swift
import Metal
import InkCoreFFI

/// Kare başına GPU uniform tamponu (16-bayt SIMD hizalı, 80 bayt).
public struct FrameUniforms {
    public var viewProjection: simd_float4x4   // +0x00 (64 B): Sayfa pt -> Metal NDC [-1..1, -1..1, 0..1]
    public var viewportSizePx: SIMD2<Float>    // +0x40 (8 B): Drawable piksel boyutu (fwidth/point_size)
    public var zoomScale: Float                // +0x48 (4 B): Kamera yakınlaştırma ölçeği
    public var timeSec: Float                  // +0x4C (4 B): Lazer / animasyon zamanı (saniye)
}

/// Üçlü tamponlu sıfır-kopya Apple Silicon Unified Memory halkası.
public final class TripleBufferRing<Element> {
    public static var slotCount: Int { 3 }

    private let device: MTLDevice
    private var buffers: [MTLBuffer]
    private var retiredBuffers: [[MTLBuffer]] // GPU işi bitene kadar tutulan eski tamponlar
    public private(set) var capacityPerSlot: Int
    public private(set) var activeSlotIndex: Int = 0

    public init(device: MTLDevice, initialCapacity: Int, label: String) throws

    /// Bir sonraki kare yuvasına geçer (FrameSynchronizer.waitForNextSlot() sonrası çağrılır).
    public func advanceSlot() -> Int

    /// Aktif yuvanın ham C işaretçisini Rust FFI'a doğrudan teslim eder (0 kopya, 0 ARC).
    @inline(__always)
    public func activeRawPointer() -> UnsafeMutablePointer<Element>

    /// Aktif yuvanın MTLBuffer nesnesi (encoder.setVertexBuffer için).
    @inline(__always)
    public var activeBuffer: MTLBuffer { buffers[activeSlotIndex] }

    /// Rust BufferTooSmall döndüğünde aktif yuvayı 2x büyütür; eski tamponu GPU bitince serbest bırakır.
    public func growActiveSlot(minimumCapacity: Int) throws

    /// Command buffer tamamlandığında o yuvaya ait emekli (retired) tamponları temizler.
    public func releaseRetiredBuffers(forSlot slot: Int)
}

/// CPU-GPU uçuş-içi kare senkronizasyonu.
public final class FrameSynchronizer {
    private let semaphore = DispatchSemaphore(value: 3)
    private let timeoutMs: Int = 16 // 2 karelik üst bekleme sınırı (UI kilitlenmesini önler)

    /// 3 kare zaten uçuşta ise GPU'nun en eski kareyi bitirmesini bekler.
    /// Zaman aşımı olursa false döner -> kare güvenle atlanır (main thread asla kilitlenmez).
    public func acquireSlot() -> Bool

    /// MTLCommandBuffer üzerine completion handler bağlar.
    public func attachCompletion(
        to commandBuffer: MTLCommandBuffer,
        slotIndex: Int,
        onComplete: @escaping @Sendable (Int, CFTimeInterval) -> Void
    )
}
```

### 4. Adım Adım Algoritma, Sabitler & Uç Durumlar

1. **Başlangıç Bellek Bütçesi (Sayfa Başına Paylaşımlı Ring):**
   - `liveRibbonRing` (`InkRibbonVertex`, 24 B): Başlangıç `capacityPerSlot = 16_384` köşe (`384 KiB` × 3 = `1,125 MiB`) — yüksek yoğunluklu saf vektör kalemler için.
   - `fullVertexRing` (`InkVertex`, 56 B): Başlangıç `capacityPerSlot = 8_192` köşe (`448 KiB` × 3 = `1,31 MiB`) — tam özellikli/eğimli/dokulu şeritler için.
   - `stampRing` (`StampInstance`, 32 B): Başlangıç `capacityPerSlot = 8_192` damga (`256 KiB` × 3 = `768 KiB`).
   - `ephemeralRing` (`InkRibbonVertex`, 24 B): Tahmin kuyruğu + lazer izi için `2_048` köşe (`48 KiB` × 3 = `144 KiB`).
   - `uniformRing` (`FrameUniforms`, 80 B → `256 B` Metal sabit tampon hizalaması): `3 × 256 B = 768 B`.
   - **Toplam:** Tüm 3-tamponlu halka yalnızca **~3,35 MiB** sabit bellekle 120 Hz'de **sıfır `malloc`/kare** çalışır!
2. **Tek Karelik Sıfır-Kopya Akışı:**
   1. `guard synchronizer.acquireSlot() else { census.recordDroppedFrame(); return }`
   2. `let slot = vertexRing.advanceSlot()` (ve aynı `slot` tüm ring'lerde senkron ilerler).
   3. `let dstPtr = vertexRing.activeRawPointer()` (`UnsafeMutablePointer<InkRibbonVertex>` veya `UnsafeMutablePointer<InkVertex>`).
   4. `let pushStatus = ink_push_samples(engine, samplesPtr, count)`
   5. `var packed = ink_tessellate_ribbon_into(engine, dstPtr, vertexRing.capacityPerSlot, &patch)` *(veya tam 56 B yol için `ink_tessellate_into`)*
   6. Eğer `packed == UInt64.max`:
      - `let err = ink_get_last_error(engine)` ile kesin nedeni oku.
      - **Yalnızca** `err == InkFfiStatus.BufferTooSmall` ise `try vertexRing.growActiveSlot(minimumCapacity: vertexRing.capacityPerSlot * 2)` yap ve çağrıyı yeni `activeRawPointer()` ile 1 kez tekrarla (en fazla `maxCapacity = 524_288` köşe = 12 MiB tavan).
      - Diğer tüm hata kodlarında (`StrokeNotActive`, `NullPointer`, `InvalidArgument`, `InvalidHandle`, `InternalPanic`) tampon büyütme/tekrar deneme yapma; hatayı loglayıp kareyi güvenle düşür.
   7. `let startIdx = Int(packed >> 32); let vCount = Int(packed & 0xFFFF_FFFF)`
   8. `encoder.setVertexBuffer(vertexRing.activeBuffer, offset: startIdx * MemoryLayout<InkRibbonVertex>.stride, index: 0)`
   9. `encoder.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: vCount)`
   10. `synchronizer.attachCompletion(to: cmdBuf, slotIndex: slot)` — GPU tamamlanınca `semaphore.signal()` ve `vertexRing.releaseRetiredBuffers(forSlot: slot)` + `gpuExecutionTime = cmdBuf.gpuEndTime - cmdBuf.gpuStartTime` telemetriye yazılır.
   11. `cmdBuf.present(drawable)` (veya `UIUpdateLink` anlık sunumda `cmdBuf.commit()` + `drawable.present()`).
3. **Apple Silicon `memoryless` MSAA 4x Optimizasyonu:**
   - `MTLTextureDescriptor`: `textureType = .type2DMultisample`, `sampleCount = 4`, `pixelFormat = .bgra8Unorm`, `storageMode = .memoryless`, `usage = .renderTarget`.
   - `renderPassDescriptor.colorAttachments[0]`: `texture = msaaTex`, `resolveTexture = drawable.texture`, `loadAction = .clear`, `storeAction = .multisampleResolve`.
   - **Kazanım:** 2732×2048 iPad Pro ekranında `4× MSAA` normalde `~89 MB` VRAM harcarken, `.memoryless` ile Apple TBDR GPU'nun on-chip tile belleğinde çözülüp **0 bayt** sistem RAM tüketir!
4. **Uç Durum — Uygulama Arka Plana Geçişi (`willResignActive` / `didEnterBackground`):**
   - iOS, arka planda GPU komutu gönderen uygulamayı anında sonlandırır (`kIOGPUCommandBufferCallbackErrorBackgroundExecutionNotPermitted`).
   - `isBackgrounded` atomik bayrağı `true` yapıldığında yeni kare kodlanmaz; uçuş halindeki tüm komut tamponlarının bitmesi `waitUntilCompleted()` ile beklenir.

### 5. Test Planı & Kabul Kriterleri
- **Birim & Stres Testleri (`XCTest` — macOS/iOS Simulator + iPad):**
  1. `testTripleBufferNoRaceUnderContinuousWrites`: 10.000 ardışık kare simülasyonunda aktif yuvaya yazılan desenlerin tamamlanan GPU komutunda bozulmadığını (`checksum` eşleşmesi) doğrular.
  2. `testDynamicBufferGrowthDefersDeallocation`: Başlangıç kapasitesi `64` iken `500` köşeli vuruş geldiğinde `growActiveSlot` çağrılır, eski `MTLBuffer` `retiredBuffers` içinde GPU `addCompletedHandler` çalışana kadar yaşar, ardından serbest bırakılır (0 bellek sızıntısı).
  3. `testSemaphoreTimeoutPreventsMainThreadDeadlock`: Simüle edilmiş takılı GPU durumunda `acquireSlot()` `16 ms` sonunda `false` dönerek ana iş parçacığının `Watchdog (400 ms)` tetiklemesini engeller.
  4. **Xcode Metal System Trace (Gerçek iPad):** CPU-to-GPU kopya sayısı `0`, kare başına CPU kodlama + Rust FFI p50 `< 200 µs`, p99 `< 250 µs`.

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** `MTLCommandBuffer` oluşturup `commit()` çağırmadan erken `return` ederken `semaphore.signal()` çağırmayı unutma! Aksi halde 3 erken çıkış sonrası uygulama sonsuza dek kilitlenir (`defer` veya `didCommit` bayrağı kullan).
- **YAPMA:** Her karede `device.makeBuffer(bytes: ...)` ile yeni `MTLBuffer` tahsis etme — iOS'ta Metal buffer tahsisi çekirdek IOCTL çağrısı yapar ve `200–800 µs` jank yaratır.
- **YAPMA:** Apple Silicon'da `storageModeManaged` kullanma (iOS/iPadOS'ta desteklenmez); daima `.storageModeShared` (CPU+GPU) veya `.storageModePrivate` (yalnızca GPU offscreen `texBase`/`texActiveStroke`) veya `.memoryless` (MSAA) seç.

---

## `T-015`: Tam Metal 3 Shader Paketi (`apple/InkForgeApp/Metal/Shaders.metal`)

### 1. Görev Özeti & Kapsam
CollaNote'un 15 shader'lı `default.metallib` ve Freenotes'un modern instanced/quad-segment boru hattı derslerini tek, temiz, dallanması en aza indirilmiş (`[[function_constant]]`) bir **Metal 3 (`MSL 3.2`)** shader paketinde birleştiriyoruz.
- **4 Zorunlu Shader Ailesi:**
  1. **Değişken Genişlikli Analitik Anti-Aliased Vektör Şerit Shader'ı** (`vertex_stroke_ribbon` / `fragment_stroke_ribbon`): `edge_dist ∈ [-1, +1]` üzerinde `fwidth()` analitik kenar yumuşatma (MSAA kapalı offscreen hedeflerde bile jilet gibi kenarlar!).
  2. **Nokta-Sprite + Donanım Örneklemeli (Instanced) Damga Shader'ı**:
     - `2.0 * max(size.x, size.y) * zoomScale <= 511.0` için 1 köşe = 1 damga (`MTLPrimitiveType.point`, `fragment` içinde `fast::sin`/`fast::cos` UV döndürmesi → 4×–6× bant genişliği tasarrufu).
     - `2.0 * max(size.x, size.y) * zoomScale > 511.0` (Apple GPU `point_size` tavanı) veya dikdörtgen/dekoratif damgalar için `[[instance_id]]` donanım örneklemeli 4-köşeli quad (`vertex_instanced_stamp`, köşe başına tek `sin`/`cos`).
     - Çok renkli / 3D / suluboya fırçaları için **`half4` (FP16)** fragment çıktısı (`fragment_stamp_multicolor`) — TBDR yazmaç baskısını azaltır.
     - Dokusuz düz fırçalar için 0-doku-okumalı dallanmasız SDF çemberi (`fragment_stamp_disc`).
  3. **Çift-Dokulu Tek-Geçişli Porter-Duff Kompozitörü (`texBase` + `texActiveStroke`)**:
     - Yarı saydam fosforlu kalem (`Highlighter`), suluboya (`Watercolor`) ve yumuşak fırçalarda aynı vuruş içi alfa yığılmasını (**alpha buildup**) kökten yok eder!
     - Aktif vuruş izole `texActiveStroke` hedefine maksimum/tam opaklıkla veya fırça harmanlamasıyla çizilir; ekrana sunulurken `fragment_dual_compositor` tek geçişte `texBase` üzerine `SourceOver` veya `Multiply` olarak bindirir.
     - Aktif vuruş yoksa `is_null_texture(texActiveStroke)` hızlı yolu ikinci doku örneklemesini tamamen atlar (`CollaNote` `air.is_null_texture_2d` dersi).
  4. **Geçici Tahmin Kuyruğu ve Lazer İzi Shader'ı (`fragment_ephemeral_overlay`)**:
     - `predictedTouches` kuyruğunu kalıcı dokuya dokunmadan üst katmana çizer; lazer işaretçi için üstel zaman sönümlemesi (`exp(-age / decay)`) + parlak iç çekirdek + renkli dış hare üretir.

### 2. Kesin Dosya & Modül Haritası

```text
apple/InkForgeApp/Metal/
├── ShaderTypes.h                   # Metal + Swift paylaşımlı sabitler ve buffer indeksleri
├── Shaders.metal                   # 4 çekirdek shader ailesi (Ribbon, Stamp, DualCompositor, Ephemeral)
└── PipelineLibrary.swift           # MTLFunctionConstantValues uzmanlaştırma + MTLRenderPipelineState önbelleği
```

### 3. Tam MSL Bağlama Tablosu ve Shader Sözleşmesi

#### A. Sabit Buffer / Texture / Function Constant İndeksleri (`ShaderTypes.h`)

| Tür | İndeks | İsim | Tip / Boyut | Açıklama |
| :--- | :---: | :--- | :--- | :--- |
| `[[buffer(0)]]` | `0` | `kBufVertices` | `InkRibbonVertex[]` (24 B) / `InkVertex[]` (56 B) / `StampInstance[]` (32 B) | Ana geometri / damga tamponu |
| `[[buffer(1)]]` | `1` | `kBufUniforms` | `FrameUniforms` (80 B) | Ortografik `viewProjection`, `viewportSizePx`, `zoomScale`, `timeSec` |
| `[[buffer(2)]]` | `2` | `kBufStyle` | `StrokeStyleUniforms` (32 B) | Kesikli desen periyodu, aktif vuruş opaklığı, lazer çekirdek oranı |
| `[[texture(0)]]` | `0` | `kTexBase` / `kTexBrush` | `texture2d<half>` | Kompozitörde `texBase`, damga geçişinde fırça ucu dokusu |
| `[[texture(1)]]` | `1` | `kTexActiveStroke` | `texture2d<half>` | Canlı çizilen izole aktif vuruş dokusu (null olabilir) |
| `[[sampler(0)]]` | `0` | `kSamplerLinear` | `sampler` | Bilineer, clamp-to-edge |
| `[[function_constant(0)]]` | `0` | `kHasTexture` | `bool` | Damga dokusu var mı? |
| `[[function_constant(1)]]` | `1` | `kBlendMode` | `uint` | `0 = SourceOver`, `1 = Multiply (Highlighter)`, `2 = Erase` |
| `[[function_constant(2)]]` | `2` | `kIsDashed` | `bool` | Şerit üzerinde prosedürel kesikli/noktalı maske |
| `[[function_constant(3)]]` | `3` | `kDebugPredictedTint` | `bool` | Hata ayıklamada tahmin kuyruğunu farklı renkte boya |

#### B. Tam Metal 3 Shader Kaynak Sözleşmesi (`apple/InkForgeApp/Metal/Shaders.metal`)

```metal
#include <metal_stdlib>
using namespace metal;

constant bool kHasTexture         [[function_constant(0)]];
constant uint kBlendMode          [[function_constant(1)]]; // 0=SrcOver, 1=Multiply, 2=Erase
constant bool kIsDashed           [[function_constant(2)]];
constant bool kDebugPredictedTint [[function_constant(3)]];

struct FrameUniforms {
    float4x4 viewProjection;
    float2   viewportSizePx;
    float    zoomScale;
    float    timeSec;
};

struct StrokeStyleUniforms {
    float  dashLengthPt;     // Kesik uzunluğu (pt)
    float  gapLengthPt;      // Boşluk uzunluğu (pt)
    float  activeOpacity;    // Çift-doku kompozitörde aktif vuruşun hedef opaklığı [0..1]
    float  laserCoreRatio;   // Lazer iç çekirdek yarıçap oranı (ör. 0.42)
    float4 laserCoreColor;   // Varsayılan (1, 1, 1, 1)
};

// crates/ink-contracts::InkRibbonVertex ile bit-birebir (24 B, align 4)
struct InkRibbonVertex {
    packed_float2 pos;        // +0x00 (8 B)
    uint          rgbaPacked; // +0x08 (4 B)
    float         edgeDist;   // +0x0C (4 B)
    float         arcLength;  // +0x10 (4 B)
    uint          flags;      // +0x14 (4 B)
};

// crates/ink-contracts::InkVertex ile bit-birebir (56 B, align 4 — tam özellikli yol)
// KRİTİK: Metal'de normal `float4` 16-bayt hizalıdır (offsetof(color) == 32, sizeof == 64 -> Rust 56 B ile kayar!).
// `packed_float2` ve `packed_float4` 4-bayt hizalama zorlayarak offsetof(color) == 24 ve sizeof == 56 sabitler.
struct InkVertex {
    packed_float2 pos;        // +0x00 (8 B)
    packed_float2 normal;     // +0x08 (8 B)
    packed_float2 uv;         // +0x10 (8 B)
    packed_float4 color;      // +0x18 (16 B) — ofset 24!
    float         width;      // +0x28 (4 B)
    float         arcLength;  // +0x2C (4 B)
    float         edgeAA;     // +0x30 (4 B)
    uint          brushFlags; // +0x34 (4 B)
};

// crates/ink-contracts::StampInstance ile bit-birebir (32 B, align 4)
struct StampInstance {
    packed_float2 center;             // +0x00 (8 B)
    packed_float2 size;               // +0x08 (8 B — yarıçap_x, yarıçap_y)
    float         rotationRad;        // +0x10 (4 B)
    float         opacity;            // +0x14 (4 B)
    uint          rgbaPacked;         // +0x18 (4 B)
    uint          textureSlotAndSeed; // +0x1C (4 B — alt 16 bit: slot ID, bit15=multicolor FP16; üst 16 bit: LCG seed)
};

// Derleme zamanı Metal 3 ABI yerleşim kilitleri (Rust crates/ink-contracts ile bit-birebir)
static_assert(sizeof(InkRibbonVertex) == 24, "InkRibbonVertex must be 24 bytes");
static_assert(sizeof(InkVertex) == 56, "InkVertex must be 56 bytes");
static_assert(offsetof(InkVertex, color) == 24, "InkVertex::color must be at byte offset 24");
static_assert(offsetof(InkVertex, brushFlags) == 52, "InkVertex::brushFlags must be at byte offset 52");
static_assert(sizeof(StampInstance) == 32, "StampInstance must be 32 bytes");

static inline half4 unpackPremulRGBA8(uint packed) {
    return half4(
        half( packed        & 0xFFu) / half(255.0h),
        half((packed >>  8) & 0xFFu) / half(255.0h),
        half((packed >> 16) & 0xFFu) / half(255.0h),
        half((packed >> 24) & 0xFFu) / half(255.0h)
    );
}

// ============================================================================
// 1. DEĞİŞKEN GENİŞLİKLİ ANALİTİK AA VEKTÖR ŞERİT SHADER'I
// ============================================================================
struct RibbonOut {
    float4 position [[position]];
    half4  color;
    float  edgeDist;
    float  arcLength;
};

vertex RibbonOut vertex_stroke_ribbon(
    const device InkRibbonVertex* verts    [[buffer(0)]],
    constant FrameUniforms&       uniforms [[buffer(1)]],
    uint                          vid      [[vertex_id]])
{
    InkRibbonVertex v = verts[vid];
    RibbonOut out;
    out.position  = uniforms.viewProjection * float4(float2(v.pos), 0.0, 1.0);
    out.color     = unpackPremulRGBA8(v.rgbaPacked);
    out.edgeDist  = v.edgeDist;
    out.arcLength = v.arcLength;
    return out;
}

vertex RibbonOut vertex_stroke_full(
    const device InkVertex*   verts    [[buffer(0)]],
    constant FrameUniforms&   uniforms [[buffer(1)]],
    uint                      vid      [[vertex_id]])
{
    InkVertex v = verts[vid];
    RibbonOut out;
    out.position  = uniforms.viewProjection * float4(float2(v.pos), 0.0, 1.0);
    out.color     = half4(float4(v.color));
    out.edgeDist  = v.edgeAA;
    out.arcLength = v.arcLength;
    return out;
}

fragment half4 fragment_stroke_ribbon(
    RibbonOut                    in    [[stage_in]],
    constant StrokeStyleUniforms& style [[buffer(2)]])
{
    // Analitik fwidth kenar yumuşatma (0.75 piksel yumuşak geçiş)
    float fw = max(fwidth(in.edgeDist), 1e-4);
    float edgeCoverage = 1.0 - smoothstep(1.0 - fw * 0.75, 1.0 + fw * 0.75, abs(in.edgeDist));

    float dashCoverage = 1.0;
    if (kIsDashed) {
        float period = max(style.dashLengthPt + style.gapLengthPt, 1e-3);
        float phase  = fmod(in.arcLength, period);
        float dfw    = max(fwidth(in.arcLength), 1e-3);
        float enter  = smoothstep(0.0, dfw, phase);
        float leave  = 1.0 - smoothstep(style.dashLengthPt - dfw, style.dashLengthPt + dfw, phase);
        dashCoverage = enter * leave;
    }

    half cov = half(edgeCoverage * dashCoverage);
    return in.color * cov; // Premultiplied çıktı
}

// ============================================================================
// 2A. NOKTA-SPRITE DAMGA SHADER'I (2 * max(size.x, size.y) * zoomScale <= 511.0 px)
// ============================================================================
struct PointStampOut {
    float4 position  [[position]];
    float  pointSize [[point_size]];
    half4  color;
    float  rotationRad;
    half   opacity;
    uint   slotAndSeed;
};

vertex PointStampOut vertex_point_stamp(
    const device StampInstance* stamps   [[buffer(0)]],
    constant FrameUniforms&     uniforms [[buffer(1)]],
    uint                        vid      [[vertex_id]])
{
    StampInstance s = stamps[vid];
    PointStampOut out;
    out.position    = uniforms.viewProjection * float4(float2(s.center), 0.0, 1.0);
    float2 stampSize = float2(s.size);
    float diameter  = 2.0 * max(stampSize.x, stampSize.y);
    out.pointSize   = clamp(diameter * uniforms.zoomScale, 1.0, 511.0);
    out.color       = unpackPremulRGBA8(s.rgbaPacked);
    out.rotationRad = s.rotationRad;
    out.opacity     = half(s.opacity);
    out.slotAndSeed = s.textureSlotAndSeed;
    return out;
}

fragment half4 fragment_point_stamp(
    PointStampOut    in         [[stage_in]],
    texture2d<half>  brushTex   [[texture(0), function_constant(kHasTexture)]],
    float2           pointCoord [[point_coord]])
{
    float2 centered = pointCoord - float2(0.5);
    if (!kHasTexture) {
        // 0-doku okumalı analitik AA çember
        float r  = length(centered);
        float fw = max(fwidth(r), 1e-3);
        half cov = half(1.0 - smoothstep(0.5 - fw, 0.5 + fw, r));
        return in.color * (cov * in.opacity);
    }

    constexpr sampler linSampler(mag_filter::linear, min_filter::linear, address::clamp_to_edge);
    float sn = fast::sin(in.rotationRad);
    float cs = fast::cos(in.rotationRad);
    float2 rotUV = float2(centered.x * cs - centered.y * sn,
                          centered.x * sn + centered.y * cs) + float2(0.5);
    // Döndürme sonrası [0,1] dışındaki köşeleri sıfırla
    if (rotUV.x < 0.0 || rotUV.x > 1.0 || rotUV.y < 0.0 || rotUV.y > 1.0) {
        discard_fragment();
    }

    half4 texel = brushTex.sample(linSampler, rotUV);
    bool isMulticolor = (in.slotAndSeed & 0x8000u) != 0u;
    if (isMulticolor) {
        // FP16 half4 orijinal çok-renkli 3D/gökkuşağı fırçası
        half a = texel.a * in.color.a * in.opacity;
        return half4(texel.rgb * a, a);
    }
    // Tek renkli dokulu fırça (kurşun kalem, suluboya, kaligrafi)
    half mask = texel.a * in.opacity;
    return in.color * mask;
}

// ============================================================================
// 2B. DONANIM ÖRNEKLEMELİ (INSTANCED) BÜYÜK DAMGA SHADER'I (> 511 px)
// ============================================================================
struct InstancedStampOut {
    float4 position [[position]];
    float2 uv;
    half4  color;
    half   opacity;
    uint   slotAndSeed;
};

vertex InstancedStampOut vertex_instanced_stamp(
    const device StampInstance* stamps   [[buffer(0)]],
    constant FrameUniforms&     uniforms [[buffer(1)]],
    uint                        vid      [[vertex_id]],   // 0..3 (triangle_strip birim quad)
    uint                        iid      [[instance_id]])
{
    constexpr float2 kUnitQuad[4] = {
        float2(-1.0, -1.0), float2( 1.0, -1.0),
        float2(-1.0,  1.0), float2( 1.0,  1.0)
    };
    StampInstance s = stamps[iid];
    float2 local = kUnitQuad[vid] * float2(s.size); // size = (yarıçap_x, yarıçap_y)
    float sn = fast::sin(s.rotationRad);
    float cs = fast::cos(s.rotationRad);
    float2 rotated = float2(local.x * cs - local.y * sn,
                            local.x * sn + local.y * cs);

    InstancedStampOut out;
    out.position    = uniforms.viewProjection * float4(float2(s.center) + rotated, 0.0, 1.0);
    out.uv          = kUnitQuad[vid] * 0.5 + float2(0.5);
    out.color       = unpackPremulRGBA8(s.rgbaPacked);
    out.opacity     = half(s.opacity);
    out.slotAndSeed = s.textureSlotAndSeed;
    return out;
}

fragment half4 fragment_instanced_stamp(
    InstancedStampOut in       [[stage_in]],
    texture2d<half>   brushTex [[texture(0)]])
{
    constexpr sampler linSampler(mag_filter::linear, min_filter::linear, address::clamp_to_edge);
    half4 texel = brushTex.sample(linSampler, in.uv);
    if ((in.slotAndSeed & 0x8000u) != 0u) {
        half a = texel.a * in.color.a * in.opacity;
        return half4(texel.rgb * a, a);
    }
    return in.color * (texel.a * in.opacity);
}

// ============================================================================
// 3. ÇİFT-DOKULU TEK-GEÇİŞLİ PORTER-DUFF KOMPOZİTÖRÜ (texBase + texActiveStroke)
// ============================================================================
struct FullscreenOut {
    float4 position [[position]];
    float2 uv;
};

// Buffersız tam ekran dev üçgen (2x2 pixel-quad diyagonal overdraw kaybı sıfır!)
vertex FullscreenOut vertex_fullscreen_triangle(uint vid [[vertex_id]]) {
    constexpr float2 kTri[3] = { float2(-1.0, -1.0), float2(3.0, -1.0), float2(-1.0, 3.0) };
    FullscreenOut out;
    out.position = float4(kTri[vid], 0.0, 1.0);
    // Metal texture UV: sol-üst (0, 0), sağ-alt (1, 1)
    out.uv = float2(kTri[vid].x * 0.5 + 0.5, 1.0 - (kTri[vid].y * 0.5 + 0.5));
    return out;
}

fragment half4 fragment_dual_compositor(
    FullscreenOut                 in              [[stage_in]],
    texture2d<half>               texBase         [[texture(0)]],
    texture2d<half>               texActiveStroke [[texture(1)]],
    constant StrokeStyleUniforms& style           [[buffer(2)]])
{
    constexpr sampler linSampler(mag_filter::linear, min_filter::linear, address::clamp_to_edge);
    half4 base = texBase.sample(linSampler, in.uv);

    // Hızlı yol: aktif vuruş yoksa 2. doku okuması yapılmaz!
    if (is_null_texture(texActiveStroke)) {
        return base;
    }

    half4 stroke = texActiveStroke.sample(linSampler, in.uv) * half(style.activeOpacity);

    if (kBlendMode == 1u) {
        // Fosforlu kalem (Highlighter) Multiply harmanlama — alttaki siyah metni karartmaz!
        half3 unpremulStroke = (stroke.a > 1e-4h) ? (stroke.rgb / stroke.a) : half3(1.0h);
        half3 multiplied = base.rgb * mix(half3(1.0h), unpremulStroke, stroke.a);
        half  outA = stroke.a + base.a * (1.0h - stroke.a);
        return half4(multiplied, outA);
    }
    if (kBlendMode == 2u) {
        // Canlı silgi önizleme (Porter-Duff Destination-Out)
        return base * (1.0h - stroke.a);
    }

    // Varsayılan: Premultiplied Porter-Duff Source-Over
    half invA = 1.0h - stroke.a;
    return half4(stroke.rgb + base.rgb * invA,
                 stroke.a   + base.a   * invA);
}

// ============================================================================
// 4. GEÇİCİ TAHMİN KUYRUĞU & LAZER İZİ SHADER'I
// ============================================================================
fragment half4 fragment_ephemeral_overlay(
    RibbonOut                     in    [[stage_in]],
    constant StrokeStyleUniforms& style [[buffer(2)]])
{
    float d  = abs(in.edgeDist);
    float fw = max(fwidth(d), 1e-4);
    float outerCov = 1.0 - smoothstep(1.0 - fw, 1.0 + fw, d);

    if (kDebugPredictedTint) {
        return half4(0.0h, 0.85h, 1.0h, 0.75h) * half(outerCov);
    }

    // Lazer parıltısı: dış renkli hare + beyaz sıcak iç çekirdek
    if (style.laserCoreRatio > 0.0) {
        float coreMask = 1.0 - smoothstep(style.laserCoreRatio - fw, style.laserCoreRatio + fw, d);
        half4 halo = in.color * half(outerCov);
        half4 core = half4(style.laserCoreColor) * half(coreMask * in.color.a);
        return clamp(halo + core, half4(0.0h), half4(1.0h));
    }

    return in.color * half(outerCov);
}
```

### 4. Harmanlama (Blending) Durumları & Pipeline Kuralları

| Pipeline | `sourceRGBBlendFactor` | `destinationRGBBlendFactor` | `rgbBlendOperation` | Kullanım |
| :--- | :--- | :--- | :--- | :--- |
| **Opak / Normal Şerit (`texActiveStroke` üzerine)** | `.one` | `.oneMinusSourceAlpha` | `.add` | Premultiplied Source-Over |
| **Fosforlu / Suluboya (`texActiveStroke` içine biriktirme)** | `.one` | `.one` | `.max` *(veya alfa tavanlı)* | **Aynı vuruş içi alfa yığılmasını sıfırlar!** |
| **Canlı Silgi (`texActiveStroke` maske)** | `.zero` | `.oneMinusSourceAlpha` | `.add` | Destination-Out |
| **Çift-Doku Kompozitör (`CAMetalLayer` üzerine)** | `.one` | `.oneMinusSourceAlpha` | `.add` | Tek geçişte `texBase` + `texActiveStroke` |

- **Apple GPU Nokta-Boyutu Geçiş Eşiği:** `2.0 * max(StampInstance.size.x, StampInstance.size.y) * uniforms.zoomScale > 511.0` olan damgalar CPU'da (Rust veya Swift sınıflandırıcıda) otomatik olarak `instancedStampBuffer` kuyruğuna yönlendirilir; böylece %800 yakınlaştırmada bile damgalar kesilmez.

### 5. Test Planı & Kabul Kriterleri
- **Offline Shader Derleme (Mac CI):**
  ```bash
  xcrun -sdk iphoneos metal -std=metal3.2 -ffast-math -c apple/InkForgeApp/Metal/Shaders.metal -o /tmp/Shaders.air
  xcrun -sdk iphoneos metallib /tmp/Shaders.air -o /tmp/default.metallib
  ```
- **Görsel / Piksel Doğrulama Testleri (Offscreen `MTLTexture` Readback):**
  1. `testHighlighterNoAlphaBuildup`: Aynı çizgi üzerinde kendiyle kesişen %35 opaklıklı sarı fosforlu kalem çizildiğinde kesişim pikselinin alfası kesinlikle `0.35 ± 0.01` kalır (`0.58` olmaz!).
  2. `testDualCompositorNullActiveFastPath`: `texActiveStroke = nil` bağlandığında `fragment_dual_compositor` bit-birebir `texBase` döner.
  3. `testLargeStampExceeding511PxUsesInstancedQuad`: `sizePt = 120, zoomScale = 6.0` (`720 px > 511 px`) durumunda tam `720×720 px` kesilmemiş damga üretilir.
  4. `testRibbonFwidthAAZeroJaggies`: 45° eğik ince (`1.5 pt`) şeritte kenar pikselleri pürüzsüz alfa gradyanı içerir (`0 < a < 1`).
  5. `testInkVertexConsecutiveTwoVertexStrideParity`: Rust tarafından 56 baytlık adımla `.storageModeShared` `MTLBuffer`'a yazılan art arda iki `InkVertex` (`verts[0]` ve `verts[1]`, farklı `pos`/`color`/`edgeAA`/`brushFlags` ile) Metal shader'da `packed_float2`/`packed_float4` üzerinden okunduğunda her iki köşenin `color` (ofset `24`) ve `brushFlags` (ofset `52`) değerlerinin bit-birebir eşleştiğini ve MSL `static_assert(sizeof(InkVertex) == 56 && offsetof(InkVertex, color) == 24)` derlemesinin geçtiğini doğrular.

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** `fragment_dual_compositor` içinde `is_null_texture` kontrolünü atlayıp boş bir 2732×2048 şeffaf doku bağlama — gereksiz bellek bant genişliği ve 20 MB VRAM israfıdır.
- **YAPMA:** Premultiplied ve straight (un-premultiplied) alfa kanallarını karıştırma; tüm Metal tamponlarımız ve ara dokularımız katı biçimde **premultiplied RGBA** kullanır. Yalnızca `Multiply` ve OKLab dönüşümü öncesi `rgb / max(a, 1e-4)` ile güvenli çözme yapılır.
- **YAPMA:** `Shaders.metal` içinde `discard_fragment()` komutunu ana şerit/kompozitör yolunda gereksiz yere kullanma (Apple TBDR GPU'larda early-Z optimizasyonunu devre dışı bırakabilir); yalnızca döndürülmüş damga dış köşelerinde kullan.

---

## `T-016`: 0-CPU OKLab / HSV Akıllı Karanlık Mod ve Prosedürel Kağıt Şablonu Shader'ı

### 1. Görev Özeti & Kapsam
- **Dersler:**
  - *Freenotes `libencryptionlib.so`:* Akıllı Karanlık Modu CPU'da piksel piksel skaler PLT çağrısıyla (`invertBitmap`) yapmak 4 MP karoda onlarca milisaniye harcar ve premultiplied kanaldan doğrudan `1 - c` çıkarmak kenarlarda parlak hale (*halo*) oluşturur. Ancak Freenotes'un **`isBitmapAllBlack`** koruması, bozuk GPU readback karelerinin küçük resim önbelleğini kirletmesini önleyen mükemmel bir güvenlik ağıdır.
  - *Freenotes 324 PDF Şablonu:* Düz/çizgili/kareli/noktalı/Cornell/porte kağıtlarını statik PDF olarak depolamak hem uygulama boyutunu büyütür hem de yüksek yakınlaştırmada raster bulanıklığına yol açar.
- **Kapsam:**
  1. **0-CPU OKLab Algısal Parlaklık Ters Çevirme Fragment Shader'ı (`fragment_smart_dark_mode`):** Beyaz kağıdı göz yormayan koyu antrasite (`#14161A`), siyah mürekkebi yumuşak kırık beyaza (`#EAECEF`) çevirirken kırmızı/mavi/yeşil/sarı renkli notların ve diyagramların **algısal renk tonunu (hue) %100 korur**; sRGB gamut dışı taşmaları yumuşak kroma kırpmasıyla (*chroma gamut clamping*) önler.
  2. **HSV Ton-Koruyucu Uyumluluk Kipi (`kDarkModeSpace == 1`):** İsteyen kullanıcı veya PDF dışa aktarım paritesi için un-premultiplied kenar-halesiz HSV ters çevirme seçeneği.
  3. **`isBitmapAllBlack` GPU Compute + CPU Stride-Güvenli Koruması:** Siyah/bozuk readback tespiti.
  4. **Prosedürel Kağıt Şablonu Metal Shader'ı (`fragment_procedural_paper`):** 8 kağıt tipini (`Plain`, `Ruled`, `Grid`, `Dot`, `CornellRule`, `CornellGrid`, `MusicStaff`, `Isometric`) saf GPU matematiği ve `fwidth` AA ile sonsuz keskinlikte çizme.

### 2. Kesin Dosya & Modül Haritası

```text
apple/InkForgeApp/Metal/
├── DarkModePaperShaders.metal      # OKLab & HSV Smart Dark Mode + Procedural Paper + AllBlack Compute
├── SmartDarkModeController.swift   # Karanlık mod parametreleri, PDF/Mürekkep muafiyet bayrakları
├── ProceduralPaperConfig.swift     # PaperTemplateUniforms (Rust ink-contracts ile eşli)
└── BlackFrameGuard.swift           # GPU compute & CPU stride-safe isBitmapAllBlack doğrulayıcı
```

### 3. Tam Matematiksel & MSL Sözleşmeleri

#### A. OKLab Algısal Parlaklık Ters Çevirme Matematiği (Björn Ottosson Standart Matrisleri)

1. **Un-premultiply & sRGB → Linear RGB:**
   - $c_u = \text{clamp}(c_{\text{premul}} / \max(a, 10^{-4}), 0, 1)$
   - Parçalı doğru sRGB transfer tersi: $c_{\text{lin}} = (c_u \le 0.04045)\; ?\; c_u / 12.92 : ((c_u + 0.055)/1.055)^{2.4}$
2. **Linear RGB → LMS → OKLab $(L, a, b)$:**
   $$\begin{bmatrix} l \\ m \\ s \end{bmatrix} = M_1 \begin{bmatrix} R_{\text{lin}} \\ G_{\text{lin}} \\ B_{\text{lin}} \end{bmatrix}, \quad l' = \sqrt[3]{l},\; m' = \sqrt[3]{m},\; s' = \sqrt[3]{s}, \quad \begin{bmatrix} L \\ A \\ B \end{bmatrix} = M_2 \begin{bmatrix} l' \\ m' \\ s' \end{bmatrix}$$
3. **Algısal Parlaklık Ters Çevirme ve Koyu Tema Hedef Aralığı:**
   - Saf `#000000` yerine OLED/LCD göz konforu için kâğıt tabanı $L_{\text{darkBg}} = 0.20$ (~`#14161A`), mürekkep tavanı $L_{\text{darkInk}} = 0.94$ (~`#EAECEF`).
   - Ters çevrilmiş parlaklık:
     $$L_{\text{inv}} = L_{\text{darkBg}} + (L_{\text{darkInk}} - L_{\text{darkBg}}) \cdot (1.0 - \text{clamp}(L, 0, 1))^{\gamma_{\text{contrast}}}$$
     (Varsayılan $\gamma_{\text{contrast}} = 1.05$: koyu renkli mürekkepleri okunaklı parlaklığa taşır, soluk fosforlu sarı/pembe tonları patlatmaz.)
4. **Kroma Gamut Koruması (Hue %100 Sabit!):**
   - $(A, B)$ kroma vektörü aynı açı $\phi = \text{atan2}(B, A)$ üzerinde tutulur; ancak ters çevrilen $L_{\text{inv}}$ değerinde linear RGB kanallarından biri $[0, 1]$ dışına taşarsa ikili arama veya 3 adımlı kroma ölçekleme $s_c \in [0, 1]$ uygulanarak $(L_{\text{inv}}, s_c A, s_c B)$ sRGB sınırına çekilir → **sıfır ton kayması (zero hue shift)!**
5. **Linear RGB → sRGB & Tekrar Premultiply:**
   - $\text{out} = (\text{sRGB}(R', G', B') \cdot a,\; a)$.

#### B. MSL Uygulaması (`apple/InkForgeApp/Metal/DarkModePaperShaders.metal`)

```metal
#include <metal_stdlib>
using namespace metal;

constant uint kDarkModeSpace [[function_constant(10)]]; // 0 = OKLab (varsayılan), 1 = HSV

struct DarkModeUniforms {
    float darkBgL;          // Varsayılan 0.20 (OKLab L ~ #14161A)
    float darkInkL;         // Varsayılan 0.94 (OKLab L ~ #EAECEF)
    float contrastGamma;    // Varsayılan 1.05
    float chromaBoost;      // Varsayılan 1.08 (karanlık zeminde renk canlılığı)
    float strength;         // 0.0 = kapalı, 1.0 = tam akıllı karanlık mod (animasyonlu geçiş!)
    float pad0, pad1, pad2;
};

struct PaperTemplateUniforms {
    float4x4 invViewProjection; // Ekran UV -> Sayfa uzayı (pt) dönüşümü
    float4   paperColor;        // Premultiplied kağıt arka plan rengi
    float4   lineColor;         // Premultiplied ana çizgi / nokta rengi
    float4   marginColor;       // Premultiplied dikey marj / Cornell ayırıcı rengi
    float2   pageSizePt;        // Örn. A4 = (595.0, 841.0)
    float    spacingPt;         // Satır / ızgara aralığı (pt), örn. 24.0
    float    lineThicknessPt;   // Çizgi kalınlığı (pt), örn. 0.65
    float    marginLeftPt;      // Sol marj / Cornell sütun çizgisi (pt)
    float    marginTopPt;       // Üst başlık boşluğu (pt)
    float    marginBottomPt;    // Cornell alt özet çizgisi (pt)
    uint     templateKind;      // 0=Plain, 1=Ruled, 2=Grid, 3=Dot, 4=CornellRule, 5=CornellGrid, 6=MusicStaff, 7=Isometric
    float    zoomScale;         // Piksel-keskin kalınlık tabanı için
    float    pad0, pad1, pad2;
};

static inline float3 srgbToLinear(float3 c) {
    float3 lo = c / 12.92;
    float3 hi = pow((c + 0.055) / 1.055, float3(2.4));
    return select(hi, lo, c <= 0.04045);
}

static inline float3 linearToSrgb(float3 c) {
    c = clamp(c, 0.0, 1.0);
    float3 lo = c * 12.92;
    float3 hi = 1.055 * pow(c, float3(1.0 / 2.4)) - 0.055;
    return select(hi, lo, c <= 0.0031308);
}

static inline float3 linearRgbToOklab(float3 rgb) {
    float l = 0.4122214708 * rgb.r + 0.5363325363 * rgb.g + 0.0514459929 * rgb.b;
    float m = 0.2119034982 * rgb.r + 0.6806995451 * rgb.g + 0.1073969566 * rgb.b;
    float s = 0.0883024619 * rgb.r + 0.2817188376 * rgb.g + 0.6299787005 * rgb.b;

    float l_ = copysign(pow(abs(l), 1.0 / 3.0), l);
    float m_ = copysign(pow(abs(m), 1.0 / 3.0), m);
    float s_ = copysign(pow(abs(s), 1.0 / 3.0), s);

    return float3(
        0.2104542553 * l_ + 0.7936177850 * m_ - 0.0040720468 * s_,
        1.9779984951 * l_ - 2.4285922050 * m_ + 0.4505937099 * s_,
        0.0259040371 * l_ + 0.7827717662 * m_ - 0.8086757660 * s_
    );
}

static inline float3 oklabToLinearRgb(float3 lab) {
    float l_ = lab.x + 0.3963377774 * lab.y + 0.2158037573 * lab.z;
    float m_ = lab.x - 0.1055613458 * lab.y - 0.0638541728 * lab.z;
    float s_ = lab.x - 0.0894841775 * lab.y - 1.2914855480 * lab.z;

    float l = l_ * l_ * l_;
    float m = m_ * m_ * m_;
    float s = s_ * s_ * s_;

    return float3(
         4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s
    );
}

// 4 adımlı dalgasız ikili arama ile sabit-hue sRGB gamut kelepçeleme
static inline float3 oklabToClampedLinearRgb(float L, float a, float b) {
    float3 rgb = oklabToLinearRgb(float3(L, a, b));
    if (all(rgb >= 0.0) && all(rgb <= 1.0)) {
        return rgb;
    }
    float lo = 0.0, hi = 1.0;
    for (int i = 0; i < 5; ++i) {
        float mid = 0.5 * (lo + hi);
        float3 test = oklabToLinearRgb(float3(L, a * mid, b * mid));
        bool inGamut = all(test >= 0.0) && all(test <= 1.0);
        lo = inGamut ? mid : lo;
        hi = inGamut ? hi  : mid;
    }
    return clamp(oklabToLinearRgb(float3(L, a * lo, b * lo)), 0.0, 1.0);
}

// Un-premultiplied kenar-halesiz HSV ton koruyucu ters çevirme
static inline float3 invertHsvHuePreserving(float3 rgb) {
    constexpr float kEps = 3.4332275e-5;
    float M = max(rgb.r, max(rgb.g, rgb.b));
    float m = min(rgb.r, min(rgb.g, rgb.b));
    float d = M - m;
    float H = 0.0;
    if (d >= kEps) {
        if (rgb.r >= M)      H = fmod((rgb.g - rgb.b) / d + 6.0, 6.0);
        else if (rgb.g >= M) H = (rgb.b - rgb.r) / d + 2.0;
        else                 H = (rgb.r - rgb.g) / d + 4.0;
    }
    float3 inv = 1.0 - rgb;
    float Vp = max(inv.r, max(inv.g, inv.b));
    float mp = min(inv.r, min(inv.g, inv.b));
    float dp = Vp - mp;
    float Sp = (dp < kEps || Vp < kEps) ? 0.0 : (dp / Vp);
    if (Sp < kEps) return float3(Vp);

    int   sector = int(floor(H)) % 6;
    float f = H - floor(H);
    float p = Vp * (1.0 - Sp);
    float q = Vp * (1.0 - f * Sp);
    float t = Vp * (1.0 - (1.0 - f) * Sp);
    switch (sector) {
        case 0: return float3(Vp, t, p);
        case 1: return float3(q, Vp, p);
        case 2: return float3(p, Vp, t);
        case 3: return float3(p, q, Vp);
        case 4: return float3(t, p, Vp);
        default: return float3(Vp, p, q);
    }
}

struct FullscreenOut {
    float4 position [[position]];
    float2 uv;
};

fragment half4 fragment_smart_dark_mode(
    FullscreenOut              in   [[stage_in]],
    texture2d<half>            src  [[texture(0)]],
    constant DarkModeUniforms& u    [[buffer(1)]])
{
    constexpr sampler s(mag_filter::linear, min_filter::linear, address::clamp_to_edge);
    float4 px = float4(src.sample(s, in.uv));
    if (px.a <= 1e-4 || u.strength <= 1e-4) {
        return half4(px);
    }

    // Kesin un-premultiply -> kenar halesi (halo) sıfırlanır!
    float3 rgb = clamp(px.rgb / px.a, 0.0, 1.0);
    float3 darkRgb;

    if (kDarkModeSpace == 0u) {
        float3 lab  = linearRgbToOklab(srgbToLinear(rgb));
        float  invL = u.darkBgL + (u.darkInkL - u.darkBgL) * pow(clamp(1.0 - lab.x, 0.0, 1.0), u.contrastGamma);
        float3 lin  = oklabToClampedLinearRgb(invL, lab.y * u.chromaBoost, lab.z * u.chromaBoost);
        darkRgb     = linearToSrgb(lin);
    } else {
        darkRgb = invertHsvHuePreserving(rgb);
    }

    float3 outRgb = mix(rgb, darkRgb, u.strength);
    return half4(half3(outRgb * px.a), half(px.a));
}

// ============================================================================
// PROSEDÜREL KAĞIT ŞABLONU SHADER'I (Sıfır PDF / Sıfır Bulanıklık)
// ============================================================================
static inline float gridLineMask(float coordPt, float spacingPt, float halfThickPt, float fwPt) {
    float cell = abs(fmod(coordPt + 0.5 * spacingPt, spacingPt) - 0.5 * spacingPt);
    return 1.0 - smoothstep(halfThickPt - fwPt * 0.5, halfThickPt + fwPt * 0.5, cell);
}

fragment half4 fragment_procedural_paper(
    FullscreenOut                   in [[stage_in]],
    constant PaperTemplateUniforms& u  [[buffer(1)]])
{
    // NDC -> Sayfa uzayı (pt)
    float4 ndc  = float4(in.uv.x * 2.0 - 1.0, (1.0 - in.uv.y) * 2.0 - 1.0, 0.0, 1.0);
    float4 page = u.invViewProjection * ndc;
    float2 pt   = page.xy / page.w;

    // Sayfa dışı alan şeffaf (tuval dış arka planı görünür)
    if (pt.x < 0.0 || pt.y < 0.0 || pt.x > u.pageSizePt.x || pt.y > u.pageSizePt.y) {
        return half4(0.0h);
    }

    float2 fw = max(fwidth(pt), float2(1e-4));
    // En az 0.75 fiziksel piksel kalınlık garantisi (uzaklaştırmada çizgiler kaybolmaz)
    float halfThickX = max(0.5 * u.lineThicknessPt, 0.45 * fw.x);
    float halfThickY = max(0.5 * u.lineThicknessPt, 0.45 * fw.y);
    float sp = max(u.spacingPt, 4.0);

    float lineCov   = 0.0;
    float marginCov = 0.0;

    if (u.templateKind == 1u || u.templateKind == 4u) {
        // Ruled / CornellRule
        if (pt.y >= u.marginTopPt && pt.y <= (u.pageSizePt.y - u.marginBottomPt)) {
            lineCov = gridLineMask(pt.y - u.marginTopPt, sp, halfThickY, fw.y);
        }
    } else if (u.templateKind == 2u || u.templateKind == 5u) {
        // Grid / CornellGrid
        if (pt.y >= u.marginTopPt && pt.y <= (u.pageSizePt.y - u.marginBottomPt)) {
            float hx = gridLineMask(pt.x, sp, halfThickX, fw.x);
            float hy = gridLineMask(pt.y - u.marginTopPt, sp, halfThickY, fw.y);
            lineCov = max(hx, hy);
        }
    } else if (u.templateKind == 3u) {
        // Dot Grid
        float2 cell = abs(fmod(pt + 0.5 * sp, sp) - 0.5 * sp);
        float dist  = length(cell);
        float dotR  = max(u.lineThicknessPt * 1.15, 0.65 * max(fw.x, fw.y));
        lineCov     = 1.0 - smoothstep(dotR - 0.5 * fw.x, dotR + 0.5 * fw.x, dist);
    } else if (u.templateKind == 6u) {
        // Music Staff (5 çizgi + 3 satır boşluk bloğu)
        float blockH = sp * 8.0;
        float localY = fmod(max(pt.y - u.marginTopPt, 0.0), blockH);
        if (localY <= sp * 4.2 && pt.y >= u.marginTopPt) {
            lineCov = gridLineMask(localY, sp, halfThickY, fw.y);
        }
    } else if (u.templateKind == 7u) {
        // Isometric 30° / 150° / 90° üçgen ızgara
        float v0 = gridLineMask(pt.x, sp * 0.8660254, halfThickX, fw.x);
        float v1 = gridLineMask(pt.x * 0.5 + pt.y * 0.8660254, sp * 0.8660254, halfThickY, length(fw));
        float v2 = gridLineMask(pt.x * 0.5 - pt.y * 0.8660254, sp * 0.8660254, halfThickY, length(fw));
        lineCov  = max(v0, max(v1, v2));
    }

    // Cornell / Marj ayırıcı çizgileri
    if (u.templateKind == 4u || u.templateKind == 5u) {
        float topLine = 1.0 - smoothstep(halfThickY, halfThickY + fw.y, abs(pt.y - u.marginTopPt));
        float botLine = 1.0 - smoothstep(halfThickY, halfThickY + fw.y, abs(pt.y - (u.pageSizePt.y - u.marginBottomPt)));
        float cueLine = (pt.y >= u.marginTopPt && pt.y <= (u.pageSizePt.y - u.marginBottomPt))
            ? (1.0 - smoothstep(halfThickX, halfThickX + fw.x, abs(pt.x - u.marginLeftPt))) : 0.0;
        marginCov = max(topLine, max(botLine, cueLine));
    } else if (u.marginLeftPt > 0.0 && u.templateKind == 1u) {
        marginCov = 1.0 - smoothstep(halfThickX, halfThickX + fw.x, abs(pt.x - u.marginLeftPt));
    }

    float4 col = u.paperColor;
    // Premultiplied Source-Over: Çizgi -> Marj
    float4 lc = u.lineColor * lineCov;
    col = lc + col * (1.0 - lc.a);
    float4 mc = u.marginColor * marginCov;
    col = mc + col * (1.0 - mc.a);
    return half4(col);
}

// ============================================================================
// GPU isBitmapAllBlack GÜVENLİK KONTROLÜ (Erken Çıkışlı Atomik Bayrak)
// ============================================================================
kernel void kernel_check_non_black(
    texture2d<half, access::read> tex        [[texture(0)]],
    device atomic_uint*           hasNonZero [[buffer(0)]],
    uint2                         gid        [[thread_position_in_grid]])
{
    if (gid.x >= tex.get_width() || gid.y >= tex.get_height()) return;
    if (atomic_load_explicit(hasNonZero, memory_order_relaxed) != 0u) return; // Erken çıkış
    half4 px = tex.read(gid);
    if ((px.r + px.g + px.b) > half(0.004h)) {
        atomic_store_explicit(hasNonZero, 1u, memory_order_relaxed);
    }
}
```

### 4. Adım Adım Algoritma, Sabitler & Uç Durumlar
1. **PDF Fotoğrafları ve Renkli Diyagram Koruma Kuralı:**
   - Akıllı Karanlık Mod **katman-seçici** uygulanır: kağıt şablonu + PDF arka planı + mürekkep katmanları OKLab ters çevirmeden geçerken, kullanıcının yapıştırdığı **fotoğraf ekleri (stickers / photos)** `exemptFromDarkMode = true` bayrağıyla ters çevirme geçişinden muaf tutulur (fotoğraflar negatif görünmez!).
2. **CPU Yedek `isBitmapAllBlack` (`BlackFrameGuard.swift`):**
   - `bytesPerRow` (stride) değerini kesinlikle kullanır (`Freenotes` `info.width` hatasını tekrarlamaz!).
   - Her `uint32_t` pikselde `(px & 0x00FF_FFFF) != 0` kontrolü yapar (alfa hariç RGB 24-bit); ilk sıfır-dışı pikselde erken çıkar. 2048×2048 normal bir sayfada tipik çalışma süresi `< 1 µs` (ilk satırda çıkış).
3. **Animasyonlu Karanlık Mod Geçişi:**
   - `DarkModeUniforms.strength` `0.0 → 1.0` arasında `0.25 s` boyunca 120 Hz interpolasyonla akar — sayfa veya PDF yeniden rasterize edilmez!

### 5. Test Planı & Kabul Kriterleri
- **Birim / Shader Testleri:**
  1. `testOkLabPreservesPrimaryHues`: Saf kırmızı `(1, 0, 0)`, mavi `(0, 0.3, 1)` ve yeşil `(0, 0.7, 0.2)` için OKLab ters çevirme sonrası hue açısı sapması `< 2.0°`; beyaz `(1, 1, 1)` → `#14161A` (±3/255), siyah `(0, 0, 0)` → `#EAECEF` (±3/255).
  2. `testNoTranslucentEdgeHalo`: `a = 0.25` siyah anti-aliased piksel karanlık moda çevrildiğinde parlaklık artışı orantılıdır (keskin beyaz halo oluşturmaz).
  3. `testProceduralPaperCrispAt500PercentZoom`: `%500` yakınlaştırmada ızgara çizgi kalınlığı tam beklenen piksel aralığında (`fwidth` anti-aliased) çizilir.
  4. `testIsBitmapAllBlackRespectsRowStride`: `width = 100`, `bytesPerRow = 512` (112 B satır sonu dolgusu + dolguda çöp baytlar) olan tamamen siyah bitmap için `true` döner; `(99, 99)` pikselinde `R=1` konulduğunda `false` döner.
  5. **Performans SLA:** 2732×2048 tam ekranda `fragment_smart_dark_mode` + `fragment_procedural_paper` GPU yürütme süresi `< 0,45 ms` (M1+ iPad).

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** Karanlık modu CPU'da `CGImage` / `UIGraphicsImageRenderer` döngüsüyle yapma (`20–80 ms` donma + VRAM kopyası).
- **YAPMA:** Saf `1.0 - rgb` ters çevirme kullanma (kırmızı işaretlemeleri camgöbeğine bozar).
- **YAPMA:** `isBitmapAllBlack` içinde satır dolgusunu (`bytesPerRow`) yoksayıp `y * width` kullanma.

---

## `T-017`: Tembel `MetalCanvasView`, Çift Katmanlı Tiling ve `VectorTemporaryLayer`

### 1. Görev Özeti & Kapsam
Retina iPad Pro ekranında tek bir sayfanın `CAMetalLayer` + iki offscreen renk dokusu (`texBase` + `texActiveStroke`) **20–45 MB GPU/IOSurface belleği** tüketir. 100 sayfalık bir PDF ders kitabında her sayfaya Metal tuval ayırmak anında Jetsam çökmesine yol açar.
- **Dersler (CollaNote v5.1.2 `18/09/2026` Mimarisi + `DKTiledLayer` + `DKVectorTemporaryLayer`):**
  - **Tembel (`Lazy`) `MetalCanvasView`:** Metal yüzeyi yalnızca o sayfada dokulu/Metal mürekkep varsa VEYA kullanıcı o an Metal fırça ile çiziyorsa tahsis edilir; görünür pencereden uzaklaşan sayfaların Metal yüzeyleri anında serbest bırakılır.
  - **Çift Katmanlı Tiling (`ZeroFadeTiledLayer`):** Opak kalemler (`opaqueTiledLayer`) ile yarı saydam fosforlu kalemler (`highlighterTiledLayer`) ayrı `CATiledLayer` katmanlarında tutulur; `+[ZeroFadeTiledLayer fadeDuration] = 0.0` ile 250 ms solma gecikmesi yok edilir; `TiledLayerProxyDelegate` (zayıf sahip) + `os_unfair_lock` `boundPageLock` + `updateID` iptal sayacı ile asenkron `dealloc` yarışı engellenir.
  - **`VectorTemporaryLayer`:** Hızlı kaydırma ve pinch-zoom sırasında `CATiledLayer` karoları arka planda pişerken oluşan beyaz sıçramayı (`blank flash`) kapatır; **`16.384 px` eksen ve `100 MP` (`100.000.000 px²`) mutlak güvenlik tavanı** uygular.
  - **`SnapshotTarget`:** `CAMetalLayer` olmadan dışa aktarım ve küçük resim üretimi için offscreen Metal hedefi (`8.192 / 16.384 px` doku kelepçesi).

### 2. Kesin Dosya & Modül Haritası

```text
apple/InkForgeApp/Canvas/
├── PageCanvasView.swift            # Sayfa Z-yığını koordinatörü (PDF + Paper + Tiled + LazyMetal + Temp + Live)
├── LazyMetalCanvasView.swift       # Tembel CAMetalLayer + texBase/texActiveStroke yaşam döngüsü + A/B bayrakları
├── ZeroFadeTiledLayer.swift        # fadeDuration = 0.0 CATiledLayer + TiledLayerProxyDelegate
├── VectorTemporaryLayer.swift      # expandedRect köprü katmanı (16384 px / 100 MP guard)
└── SnapshotTarget.swift            # Offscreen Metal/CG birleştirme & dışa aktarım hedefi
```

### 3. Tam Protocol / Class Sözleşmeleri

```swift
import UIKit
import QuartzCore
import Metal
import os

/// Sayfa görünümündeki Z-sırası (Alttan Üste):
/// 0: ProceduralPaperMetalLayer / PDFBaseView
/// 1: AttachmentsBelowInkView
/// 2: opaqueTiledView (ZeroFadeTiledLayer, fadeDuration = 0.0)
/// 3: highlighterTiledView (ZeroFadeTiledLayer, Multiply / transparency group)
/// 4: lazyMetalCanvasView (Opsiyonel — yalnızca gerektiğinde tahsis edilir!)
/// 5: vectorTemporaryLayer (Pinch-zoom / scroll köprüsü)
/// 6: liveChunkedStrokeHost (48-noktalı frozen chunklar + liveLayer + predictedLayer)
/// 7: attachmentsAboveInkView + MaskingTapeOverlay

public final class ZeroFadeTiledLayer: CATiledLayer {
    public override class func fadeDuration() -> CFTimeInterval { 0.0 }
}

/// CATiledLayer arka plan drawLayer:inContext: yarışını önleyen zayıf proxy.
public final class TiledLayerProxyDelegate: NSObject, CALayerDelegate {
    private weak var owner: TiledCanvasDrawingOwner?
    private let pageLock = OSAllocatedUnfairLock()
    private var currentUpdateID: UInt64 = 0
    private var isShutDown: Bool = false

    public func invalidateAndBumpGeneration() -> UInt64
    public func shutdown() // PageView havuza dönerken çağrılır; uçuş-içi karolar anında çıkar
    public func draw(_ layer: CALayer, in ctx: CGContext)
}

public struct VectorTemporaryRenderRecord: Equatable, Sendable {
    public let visibleRect: CGRect
    public let expandedRect: CGRect
    public let scale: CGFloat
    public let documentRevision: UInt64
}

public final class VectorTemporaryLayer: CALayer {
    public static let maxAxisPx: Int = 16_384
    public static let maxTotalPixels: Int = 100_000_000 // 100 MP
    public static let minScale: CGFloat = 0.1

    private let highQualityLayer = CALayer()
    private let renderQueue = DispatchQueue(label: "com.inkforge.vector-temp-layer", qos: .userInitiated)
    public private(set) var latestRecord: VectorTemporaryRenderRecord?

    /// Görünür alanı %25 genişletip (expandedRect) arka planda tek yüksek-kaliteli bitmap pişirir.
    /// Bellek güvenlik duvarını (avail/4 ve 16384/100MP) aşarsa ölçeği otomatik düşürür veya reddeder.
    public func scheduleBridgeRender(
        visibleRect: CGRect,
        scale: CGFloat,
        revision: UInt64,
        memoryGuard: MemoryBudgetGuard,
        drawBlock: @escaping @Sendable (CGContext, CGRect, CGFloat) -> Void
    )
}

/// Tembel Metal tuval yöneticisi.
public final class LazyMetalCanvasView: UIView {
    public override class var layerClass: AnyClass { CAMetalLayer.self }

    public private(set) var baseTexture: MTLTexture?         // Kalıcı pişmiş Metal vuruşlar
    public private(set) var activeStrokeTexture: MTLTexture? // Yalnızca aktif çizgi (kalem kalkınca nil!)
    public private(set) var lastClampedSize: CGSize = .zero

    /// Debug A/B bayrakları (UserDefaults):
    /// - "SHOW_METAL_CANVAS_TINT": Metal tuvali mor (%12 alfa) boyar (tahsis/tahliye doğrulaması)
    /// - "METAL_CANVAS_ON_EVERY_PAGE": A/B bellek kıyaslama anahtarı (varsayılan false)
    public func ensureAllocated(forDrawableSize sizePx: CGSize, memoryGuard: MemoryBudgetGuard) -> Bool
    public func bakeActiveStrokeIntoBase(commandBuffer: MTLCommandBuffer, style: StrokeStyleUniforms)
    public func releaseGPUResources() // Sayfa görünür pencereden çıkınca çağrılır
}

/// Ekransız (offscreen) Metal snapshot/export hedefi.
public final class SnapshotTarget {
    public static let defaultMaxTextureAxis: Int = 8_192
    public static let ultraMaxTextureAxis: Int = 16_384

    public func renderPageSnapshot(
        pageSizePt: CGSize,
        scale: CGFloat,
        darkMode: DarkModeUniforms?,
        memoryGuard: MemoryBudgetGuard
    ) throws -> CGImage
}
```

### 4. Adım Adım Algoritma, Sabitler & Uç Durumlar

1. **Tembel Tahsis ve Tahliye Politikası (20–45 MB/sayfa Tasarruf):**
   - `PageCanvasView.updateMetalCanvasLifecycle(isVisible: Bool, pageHasMetalInk: Bool, activeToolIsMetal: Bool)`:
     - `let needed = isVisible && (pageHasMetalInk || activeToolIsMetal || debugForceEveryPage)`
     - `needed == true && lazyMetalCanvas == nil`: `LazyMetalCanvasView` oluştur, `MemoryCensus.incrementCanvases()` güncelle, mevcut Metal vuruşlarını `baseTexture` içine arka plan komut tamponuyla yeniden oynat.
     - `needed == false && lazyMetalCanvas != nil`: `lazyMetalCanvas.releaseGPUResources()`, alt görünümden kaldır, `lazyMetalCanvas = nil`, `MemoryCensus.decrementCanvases()` güncelle.
   - `activeStrokeTexture` ise **yalnızca kalem ekrandayken** (`touchesBegan` → `touchesEnded`) tahsis edilir (veya küçük bir 1-slot havuzdan ödünç alınır); kalem kalktığında `bakeActiveStrokeIntoBase` ile `baseTexture`'a pişirilir ve serbest bırakılır → boşta duran sayfada `texActiveStroke = nil` (`is_null_texture` hızlı yolu!).
2. **`CATiledLayer` Yapılandırması ve Asenkron Güvenlik:**
   - `tileSize = CGSize(width: 512, height: 512)` (Retina 2×'te `1024×1024 px` = `4 MB`/karo — bellek ve paralellik dengesi).
   - `levelsOfDetail = 4`, `levelsOfDetailBias = 3` (1×, 2×, 4×, 8× yakınlaştırmada keskin yeniden çizim).
   - `draw(_ layer:in ctx:)`:
     1. `let gen = currentUpdateID`; `if isShutDown { return }`
     2. `let clipRect = ctx.boundingBoxOfClipPath` → Rust `rstar` R-Tree'den yalnızca `clipRect` ile kesişen vuruşları çek (`O(log N)`).
     3. Çizim öncesi ve her 32 vuruşta bir `if currentUpdateID != gen || isShutDown { return }` kontrolüyle eski karolar iptal edilir.
     4. `DKRenderCensus.tilesInFlight` atomik artırılır / `defer` ile azaltılır.
3. **`VectorTemporaryLayer` Güvenlik Duvarı:**
   - `expandedRect = visibleRect.insetBy(dx: -visibleRect.width * 0.25, dy: -visibleRect.height * 0.25).intersection(pageBounds)`.
   - Hedef piksel boyutu `w = Int(ceil(expandedRect.width * scale))`, `h = Int(ceil(expandedRect.height * scale))`.
   - Kontroller: `scale = max(scale, 0.1)`; eğer `w > 16_384 || h > 16_384 || w * h > 100_000_000 || w * h * 4 > memoryGuard.maxSingleBitmapBytes` ise `safeScale` hesaplanıp aşağı kelepçelenir; hâlâ sığmıyorsa çizim iptal edilip `census.recordClampedRender()` loglanır.
   - Yeni `visibleRect` hâlâ `latestRecord.expandedRect` içindeyse ve `abs(scale - latestRecord.scale) < 0.05` ve `revision == latestRecord.documentRevision` ise yeniden çizim **atlanır**!
4. **Karo Pişirme Sonrası Köprü Kaldırma:**
   - `opaqueTiledView` ve `highlighterTiledView` görünür karoları tamamladığında (`tilesInFlight == 0`), `VectorTemporaryLayer` içeriği pürüzsüzce gizlenir (`isHidden = true`, 0 ms solma) ve geçici bitmap belleği iade edilir.

### 5. Test Planı & Kabul Kriterleri
- **Birim & Bellek Testleri:**
  1. `testLazyMetalCanvasNotAllocatedForVectorOnlyPages`: 50 sayfalık saf vektör defterde kaydırırken `MemoryCensus.liveMetalCanvases == 0` ve `drawableBytes == 0`.
  2. `testLazyMetalCanvasEvictedOffscreen`: Sayfa 1'de suluboya çizilip Sayfa 5'e kaydırıldığında Sayfa 1'in `baseTexture` ve `CAMetalLayer` kaynağı tahliye edilir (`liveMetalCanvases == 0`).
  3. `testZeroFadeTiledLayerReturnsZero`: `ZeroFadeTiledLayer.fadeDuration() == 0.0`.
  4. `testTiledProxyDeallocSafety`: 100 eşzamanlı arka plan `draw(_:in:)` devam ederken `PageCanvasView` serbest bırakıldığında (deinit) 0 çökme ve 0 TSan veri yarışı.
  5. `testVectorTempLayerClampsAbove100MP`: `20_000 × 20_000 px` (400 MP) isteği çökmeden `<= 100 MP` / `<= 16384 px` sınırına indirgenir.

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** `CATiledLayer.delegate = self` yapma — görünüm havuza iade edildiğinde arka plan `drawLayer:inContext:` *use-after-free* çökmesi yaratır.
- **YAPMA:** Her sayfaya koşulsuz `MTKView` / `CAMetalLayer` ekleme — 10 sayfada 300+ MB GPU VRAM tüketip iPad'i Jetsam'e sokar.
- **YAPMA:** `drawRect:` içinde ana iş parçacığında vuruş geometrisi/önbelleği üretme; önbellek mutlaka arka planda (`ink-math`) hazırlanmalıdır.

---

## `T-018`: Deterministik Bellek Zırhı, Stall Watchdog ve Android GLES 3.2 Parite Arayüzü

### 1. Görev Özeti & Kapsam
Çok sayfalı 4K PDF'ler, çoklu katmanlar ve çoklu pencereler açıkken uygulamanın Jetsam tarafından aniden öldürülmesini, arka plan Core Animation hatalarını ("Crash A1") ve ana iş parçacığı donmalarını engellemek; aynı zamanda ileride Android `GLFrontBufferedRenderer` + `GLES 3.2` eklendiğinde Rust çekirdeğinin tek satır değişmeden takılabilmesini garanti etmek.
- **Dersler:**
  - *CollaNote Bellek Zırhı:* `com.apple.developer.kernel.increased-memory-limit = true`, `os_proc_available_memory() / 4` tekil bitmap tavanı, `min(limit * 0.20, 400 MB)` çoklu-pencere uyarı eşiği, `SIMULATED_AVAILABLE_MEMORY_MB` test kancası, `Watchdog` (`0,4 s`), `MainThreadTripwire`, `RenderCensus` (`os_unfair_lock_trylock`), `MetricKit`.
  - *Freenotes GLES 3.2 / AndroidX Graphics Core:* `CanvasRenderBackend` soyutlamasıyla `GLFrontBufferedRenderer` (`ASurfaceControl`) + `GLES 3.2` VBO/SSBO yükleme paritesi.

### 2. Kesin Dosya & Modül Haritası

```text
apple/InkForgeApp/
├── InkForgeApp.entitlements               # com.apple.developer.kernel.increased-memory-limit = true
└── Metal/
    ├── MemoryBudgetGuard.swift            # os_proc_available_memory()/4 + phys_footprint + 3 kademeli tahliye
    ├── MainThreadWatchdog.swift           # 0.4 s PingThread + MetricKit (MXMetricManager) toplayıcı
    ├── MainThreadTripwire.swift           # #if DEBUG off-main CALayer/UIView layout yakalayıcı
    └── TelemetryHUD.swift                 # RenderCensus + MemoryCensus canlı geliştirici paneli
crates/ink-contracts/src/
└── render_backend.rs                      # Platform-bağımsız CanvasRenderBackend trait'i (Metal 3 & Android GLES 3.2)
```

### 3. Tam Struct / Trait / Protocol Sözleşmeleri

#### A. Deterministik Bellek Bütçesi & Telemetri (`MemoryBudgetGuard.swift`)

```swift
import Foundation
import Darwin.Mach
import os

public struct MemorySnapshot: Sendable {
    public let physFootprintBytes: UInt64     // task_info(TASK_VM_INFO).phys_footprint
    public let availableHeadroomBytes: UInt64 // os_proc_available_memory() (veya simüle)
    public let estimatedLimitBytes: UInt64    // physFootprint + availableHeadroom
    public let maxSingleBitmapBytes: UInt64   // availableHeadroom / 4
    public let isLowMemoryThresholdHit: Bool  // available < min(limit * 0.20, 400 MiB)
}

public final class MemoryBudgetGuard: @unchecked Sendable {
    public static let lowMemoryHardCapBytes: UInt64 = 400 * 1024 * 1024 // 400 MiB
    public static let lowMemoryRatio: Double = 0.20

    /// Test / QA geçersiz kılma: UserDefaults "SIMULATED_AVAILABLE_MEMORY_MB" (> 0 ise aktif)
    public func currentSnapshot() -> MemorySnapshot

    /// İstenen RGBA8888 bitmap (W x H x 4 B) güvenli mi? Değilse güvenli ölçeklenmiş boyutu döner.
    public func renderSafeSize(requestedPx: CGSize) -> (safePx: CGSize, wasClamped: Bool)

    /// Çoklu pencere açıkken not başına en fazla 1 kez kullanıcı uyarısı karar kapısı.
    public func shouldShowUserLowMemoryBanner(
        openWindowCount: Int,
        alreadyShownForDocument: Bool
    ) -> Bool
}

/// Çakışmasız hızlı yolda sıfır ek yüklü render sayımı (os_unfair_lock_trylock).
public final class RenderCensus: @unchecked Sendable {
    private var lock = os_unfair_lock_s()
    public private(set) var tileRenders: UInt64 = 0
    public private(set) var tilesInFlight: Int32 = 0
    public private(set) var livePageViews: Int32 = 0
    public private(set) var rendererLockWaits: UInt64 = 0
    public private(set) var clampedRenders: UInt64 = 0
    public private(set) var droppedFrames: UInt64 = 0
    public private(set) var lastFrameCpuMicros: Double = 0
    public private(set) var lastFrameGpuMicros: Double = 0

    @inline(__always)
    public func withTrackedLock<T>(_ body: () -> T) -> T {
        if !os_unfair_lock_trylock(&lock) {
            os_unfair_lock_lock(&lock)
            rendererLockWaits &+= 1
        }
        defer { os_unfair_lock_unlock(&lock) }
        return body()
    }
}

public struct MemoryCensusState: Sendable {
    public var textureCount: Int = 0
    public var textureBytes: UInt64 = 0
    public var liveMetalCanvases: Int = 0
    public var drawableBytes: UInt64 = 0
}
```

#### B. Ana İş Parçacığı Watchdog & Tripwire (`MainThreadWatchdog.swift` & `MainThreadTripwire.swift`)

```swift
public final class MainThreadWatchdog {
    public static let defaultThresholdSec: TimeInterval = 0.4 // 400 ms
    public let thresholdSec: TimeInterval
    public let strictMode: Bool // Debug/CI: fatalError; Release: MetricKit + log

    public init(thresholdSec: TimeInterval = defaultThresholdSec, strictMode: Bool = false)
    public func start()
    public func stop()
}

#if DEBUG
/// "Crash A1" koruması: Arka plan iş parçacığından UIView.setNeedsLayout / CALayer.setNeedsLayout
/// çağrıldığı anda çağıran görünüm sınıfını ve GCD kuyruk etiketini yakalar.
public enum MainThreadTripwire {
    public static func install()
}
#endif
```

#### C. Platform-Bağımsız Render Backend Trait'i (`crates/ink-contracts/src/render_backend.rs`)

```rust
use crate::hot_path::{InkRibbonVertex, InkVertex, StampInstance};

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendMode {
    SourceOver = 0,
    Multiply = 1,
    DestinationOut = 2,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ViewportCamera {
    pub pan_x: f32,
    pub pan_y: f32,
    pub zoom_scale: f32,
    pub viewport_w_px: u32,
    pub viewport_h_px: u32,
    pub display_rotation_deg: u16, // Android SurfaceFlinger pre-rotation / iPad orientation
}

/// Rust çekirdeğinin hem iPadOS Metal 3 hem gelecek Android GLES 3.2 (GLFrontBufferedRenderer)
/// hem de Windows ink-sandbox (egui/wgpu) ile aynı tampon sözleşmesini paylaşmasını sağlar.
pub trait CanvasRenderBackend {
    type BufferHandle: Copy;
    type TextureHandle: Copy;
    type Error;

    fn begin_frame(&mut self, camera: &ViewportCamera) -> Result<(), Self::Error>;
    fn upload_ribbon_vertices(&mut self, slot: usize, verts: &[InkRibbonVertex]) -> Result<Self::BufferHandle, Self::Error>;
    fn upload_full_vertices(&mut self, slot: usize, verts: &[InkVertex]) -> Result<Self::BufferHandle, Self::Error>;
    fn upload_stamp_instances(&mut self, slot: usize, stamps: &[StampInstance]) -> Result<Self::BufferHandle, Self::Error>;
    fn draw_ribbon(&mut self, buf: Self::BufferHandle, offset: u32, count: u32, blend: BlendMode) -> Result<(), Self::Error>;
    fn draw_stamps(&mut self, buf: Self::BufferHandle, count: u32, tex: Option<Self::TextureHandle>, blend: BlendMode) -> Result<(), Self::Error>;
    fn composite_dual_layer(&mut self, base: Self::TextureHandle, active: Option<Self::TextureHandle>, blend: BlendMode, dark_mode_strength: f32) -> Result<(), Self::Error>;
    fn present_low_latency(&mut self) -> Result<(), Self::Error>; // iPad: UIUpdateLink | Android: ASurfaceTransaction front-buffer
}
```

### 4. Adım Adım Algoritma, Sabitler & Uç Durumlar

1. **Çekirdek Bellek Okuma (`MemoryBudgetGuard`):**
   - `phys_footprint`: `task_info(mach_task_self_, TASK_VM_INFO, ...)` ile `task_vm_info_data_t.phys_footprint` okunur (`virtual_size` değil! Jetsam `phys_footprint`'i esas alır).
   - `availableHeadroom`: Önce `UserDefaults.standard.double(forKey: "SIMULATED_AVAILABLE_MEMORY_MB")` denetlenir; `> 0` ise `UInt64(simMB * 1024 * 1024)` döner, aksi halde Darwin `os_proc_available_memory()` çağrılır.
   - `maxSingleBitmapBytes = availableHeadroom / 4`. Örnek: `1.200 MiB` boşluk varken tekil bir bitmap/kement/PDF karosu en fazla `300 MiB` (`~78 MP`) olabilir; `120 MiB` boşluk kalmışsa otomatik `30 MiB` (`~7,8 MP`) tavanına iner.
2. **3 Kademeli Sessiz Tahliye (`UIApplication.didReceiveMemoryWarningNotification`):**
   - **Kademe 1 (Anında):** Uzak sayfaların `LazyMetalCanvasView` yüzeyleri (`releaseGPUResources`), `VectorTemporaryLayer` geçici bitmap'leri ve ekran dışı sayfa havuzu boşaltılır.
   - **Kademe 2:** Yüksek kaliteli PDF arka plan önbelleği (`highQualityImageView`), görsel önbellek (`NSCache`) ve OCR geçici belleği temizlenir; Metal dokularına `setPurgeableState(.volatile)` işaretlenir.
   - **Kademe 3 (Disk & Kullanıcı Kapısı):** 10 dakikadan eski `tmp/` dosyaları temizlenir (aktif ses kayıtları asla silinmez!). Hâlâ `availableMB < min(limitMB * 0.20, 400.0)` ise VE `openWindowCount > 1` ise VE o belge için henüz gösterilmediyse tek seferlik düşük RAM bilgi şeridi gösterilir.
3. **`MainThreadWatchdog` Ping Döngüsü:**
   - Düşük öncelikli arka plan `Thread` her `thresholdSec` (`0,4 s`) döngüsünde `DispatchQueue.main.async { semaphore.signal() }` gönderip `semaphore.wait(timeout: .now() + thresholdSec)` bekler.
   - Zaman aşımında: uygulama ön planda (`applicationState == .active`) ve hata ayıklayıcı bağlı değilse (`!isDebuggerAttached()`): `strictMode == true` ise `fatalError("Main thread stalled > 400ms")`, değilse `os_log` + `RenderCensus` + `MemorySnapshot` raporu kaydedilir.
   - Arka planda (`background`) veya Xcode breakpoint durdurmasında yanlış pozitif üretmemek için `isDebuggerAttached()` (`sysctl P_TRACED`) kontrolü zorunludur!
4. **Gelecek Android GLES 3.2 Eşleme Sözleşmesi:**
   - Aynı `InkRibbonVertex` (24 B), `InkVertex` (56 B) ve `StampInstance` (32 B) dizileri Android'de `GL_ARRAY_BUFFER` + `glBufferSubData` (`nativeGlBufferData`) ile yüklenir.
   - `present_low_latency()` Android tarafında Jetpack `androidx.graphics.lowlatency.GLFrontBufferedRenderer` (`ASurfaceControl` + `SyncFence` + `ro.surface_flinger.primary_display_orientation` ön-döndürme hizalaması) üzerinden çalışır.

### 5. Test Planı & Kabul Kriterleri
- **Birim Testleri (Windows + Mac CI):**
  1. `cargo test -p ink-contracts`: `CanvasRenderBackend` mock uygulaması üzerinden tüm render çağrılarının derlendiği ve `InkVertex`/`StampInstance` stride değerlerinin platformlar arası değişmediği doğrulanır.
  2. `testSimulatedLowMemoryClampsBitmap`: `SIMULATED_AVAILABLE_MEMORY_MB = 64` set edildiğinde `maxSingleBitmapBytes == 16 MiB` (`4.194.304` piksel) olur; `4096×4096` isteği otomatik `2048×2048` boyutuna küçültülür (`wasClamped == true`).
  3. `testLowMemoryBannerOnlyMultiWindowOnce`: `openWindowCount == 1` iken `false`; `openWindowCount == 2` + `available == 100 MiB` iken ilk çağrıda `true`, `alreadyShownForDocument == true` iken `false`.
  4. `testWatchdogDetects450msStall`: Testte ana iş parçacığı `450 ms` uyutulduğunda (`strictMode = false`) watchdog geri çağrısı tam 1 kez tetiklenir.
  5. `testMainThreadTripwireCatchesBackgroundLayout`: Debug derlemesinde arka plan kuyruğundan `UIView.setNeedsLayout()` çağrıldığında tripwire hatayı yakalar ve kuyruk adını raporlar.
- **Kabul Kriterleri:** `InkForgeApp.entitlements` içinde `increased-memory-limit = true` mevcut; `TelemetryHUD` 120 Hz'de `< 0,2 ms` ek yükle `FPS`, `p99 µs`, `phys_footprint MB`, `avail MB`, `liveMetalCanvases` ve `rendererLockWaits` değerlerini canlı gösterir.

### 6. Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** Xcode debugger bağlıyken (breakpoint'te dururken) `MainThreadWatchdog`'un `fatalError` fırlatmasına izin verme — mutlaka `P_TRACED` kontrolü koy!
- **YAPMA:** Bellek metriği olarak `virtual_size` kullanma (iOS'ta `mmap` edilen PDF ve paylaşımlı kütüphaneler yüzünden yanıltıcıdır); daima `TASK_VM_INFO.phys_footprint` ve `os_proc_available_memory()` kullan.
- **YAPMA:** Tek pencere açıkken her `didReceiveMemoryWarning` olayında kullanıcıyı modal pop-up ile bölme; önce 3 kademeli sessiz tahliyeyi çalıştır.
