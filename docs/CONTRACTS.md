# InkForge Notes — Ana Teknik Sözleşmeler (`CONTRACTS.md`)

> **DEĞİŞİKLİK KURALI (ÇİFT ONAY ZORUNLU):** Bu dosya ve [`crates/ink-contracts/`](../crates/ink-contracts/) **Dev A (İmran / `@imran-1453`)** ile **Dev B (Süleyman / `@Suleyman-k`)** arasındaki tek resmi arayüz sözleşmesidir. Herhangi bir alan, boyut, hizalama, FFI fonksiyon imzası, dosya şeması veya hata kodu değişikliği **`contract/TXXX-...`** dalında açılmalı ve **her iki geliştiricinin onayı** olmadan `main`'e birleştirilmemelidir.

---

## 1. İki Şeritli Köprü İlkesi (Hot Path vs. Cold Path)

| Şerit | Kullanılan Teknoloji | Kullanım Alanı | Gecikme / Bellek Kuralı |
|---|---|---|---|
| **Sıcak Şerit (Hot Path)** | Ham `#[repr(C)]` + `extern "C"` (`cbindgen` -> `ink_core.h`) + `.storageModeShared` `MTLBuffer` | 240 Hz dokunma girişi, kuvvet uzlaştırma, tessellation, predicted kuyruk, poligon silgi, kement/hit-test | `~2–5 ns` çağrı, **0 heap tahsisi**, **0 kopya**, **NO UniFFI / NO JSON** |
| **Soğuk Şerit (Cold Path)** | `UniFFI` (`crates/ink-ffi/src/cold_path.rs`) | Belge aç/kaydet, sayfa/katman CRUD, Undo/Redo, SQLite/FTS5, CRDT sync, kasa, FSRS/Anki | Arka plan aktörü / thread havuzu; ana iş parçacığını ASLA kilitlemez |

---

## 2. Sıcak Yol `#[repr(C)]` Bellek Yapıları (`crates/ink-contracts/src/lib.rs`)

Tüm yapılar Apple Silicon ARM64 (iPadOS), x86_64/ARM64 (Windows/macOS) ve ARM64 Android için sabit boyutlu ve hizalıdır (`const _: () = assert!(...)` ile `size_of` ve `align_of` derleme zamanında kilitlenir).

### 2.1. `RawTouchSample` (`48 bytes`, `align(8)`)
`InkTouchView` (`coalescedTouches` / `predictedTouches`) tarafından 240 Hz hızında doldurulup doğrudan Rust'a geçirilen ham dokunma örneği:

```rust
/// 240 Hz ham dokunma örneği (Swift/Metal <-> Rust C-ABI).
/// Toplam boyut: 48 bayt, hizalama: 8 bayt.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RawTouchSample {
    /// Sayfa koordinat sisteminde X (PDF point, 1/72 inç).
    pub x: f32,
    /// Sayfa koordinat sisteminde Y (PDF point, 1/72 inç).
    pub y: f32,
    /// Normalize kalem basıncı [0.0, 1.0]. Tahmini ise flags içinde ESTIMATED_FORCE biti set edilir.
    pub force: f32,
    /// Kalem yükseklik açısı (radyan: 0 = yatay, PI/2 = dik).
    pub altitude: f32,
    /// Kalem yönelim (azimuth) açısı (radyan: [-PI, PI]).
    pub azimuth: f32,
    /// Apple Pencil Pro barrel roll açısı (radyan: [0, 2*PI]; destek yoksa 0.0).
    pub roll_angle: f32,
    /// Monotonik zaman damgası (saniye — UITouch.timestamp / CACurrentMediaTime).
    pub timestamp_sec: f64,
    /// Apple Pencil estimationUpdateIndex (kuvvet sonradan güncellenmeyecekse 0).
    pub estimation_update_index: u64,
    /// Dokunma fazı: 0=Began, 1=Moved, 2=Ended, 3=Cancelled, 4=Predicted.
    pub phase: u8,
    /// Giriş kaynağı: 0=Stylus, 1=Finger, 2=Mouse, 3=Trackpad.
    pub input_kind: u8,
    /// Bit bayrakları: bit0=ESTIMATED_FORCE, bit1=ESTIMATED_ALTITUDE, bit2=HAS_ROLL, bit3=HOVER.
    pub flags: u16,
    /// Aktif viewport zoom ölçeği (screen-space merge & zoom-aware 3D RDP için).
    pub zoom_scale: f32,
}
const _: () = assert!(core::mem::size_of::<RawTouchSample>() == 48);
const _: () = assert!(core::mem::align_of::<RawTouchSample>() == 8);
```

### 2.2. `CleanSample` (`40 bytes`, `align(4)`) & `StrokePoint` (`24 bytes`, `align(4)`)
`ink-math` sinyal işleme boru hattının ara çıktısı (`CleanSample`) ve kalıcı bellek/codec nokta temsili (`StrokePoint`):

```rust
/// 3-kanallı filtreleme (konum fit ±30ms, kuvvet/hız window ±20ms) sonrası temiz örnek.
/// Toplam boyut: 40 bayt, hizalama: 4 bayt.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CleanSample {
    pub x: f32,
    pub y: f32,
    pub vx: f32,           // Analitik hız X (pt/s)
    pub vy: f32,           // Analitik hız Y (pt/s)
    pub force: f32,        // Uzlaştırılmış ve temizlenmiş kuvvet [0.0, 1.0]
    pub radius: f32,       // Hesaplanmış yarıçap (width / 2.0, |dw/ds| <= 0.3 kıskacı sonrası)
    pub altitude: f32,
    pub azimuth: f32,
    pub roll_angle: f32,
    pub flags: u32,        // bit0=FROZEN, bit1=PENDING_FORCE, bit2=SHARP_CORNER
}
const _: () = assert!(core::mem::size_of::<CleanSample>() == 40);
const _: () = assert!(core::mem::align_of::<CleanSample>() == 4);

/// Bellek içi kompakt kalıcı vuruş noktası (3B RDP sonrası, SIMD dostu).
/// Toplam boyut: 24 bayt, hizalama: 4 bayt.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StrokePoint {
    pub x: f32,            // Sayfa uzayı (PDF pt)
    pub y: f32,            // Sayfa uzayı (PDF pt)
    pub width: f32,        // Önceden pişirilmiş çizgi kalınlığı (pt)
    pub force: f32,        // [0.0, 1.0] (vektör kalemde disk codec'te atlanır)
    pub tilt_packed: u32,  // Paketli (altitude_u10 | azimuth_u11 | roll_u11)
    pub dt_micros: u32,    // Önceki noktadan geçen mikrosaniye (ses timeOffset & delta codec)
}
const _: () = assert!(core::mem::size_of::<StrokePoint>() == 24);
const _: () = assert!(core::mem::align_of::<StrokePoint>() == 4);
```

### 2.3. `InkVertex` (`56 bytes`, `align(4)`) & `InkRibbonVertex` (`24 bytes`, `align(4)`)
Metal 3 shader'ları (`Shaders.metal`) ve gelecek Android GLES 3.2 VBO ile bit-birebir uyumlu köşe yapıları:

```rust
/// Tam özellikli GPU vuruş köşesi (dokulu/eğimli/AA şerit + Metal 3 / GLES 3.2 parite).
/// Toplam boyut: 56 bayt (14 x f32 / u32), hizalama: 4 bayt.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InkVertex {
    pub pos: [f32; 2],         // Sayfa uzayı (x, y)
    pub normal: [f32; 2],      // Birim dış normal (AA kenar yumuşatma için)
    pub uv: [f32; 2],          // (u: yay uzunluğu / genişlik, v: [-1.0, +1.0] kenar mesafesi)
    pub color: [f32; 4],       // Premultiplied doğrusal RGBA (veya sRGB->OKLab shader girişi)
    pub width: f32,            // Yerel çizgi kalınlığı (pt)
    pub arc_length: f32,       // Vuruş başlangıcından kümülatif yay uzunluğu (kesikli/doku fazı)
    pub edge_aa: f32,          // Analitik kenar mesafesi (-1..+1, fwidth AA)
    pub brush_flags: u32,      // bit0=HIGHLIGHTER, bit1=PREDICTED, bit2=TAPE, bit3=LASER
}
const _: () = assert!(core::mem::size_of::<InkVertex>() == 56);
const _: () = assert!(core::mem::align_of::<InkVertex>() == 4);

/// Hafif vektör şerit köşesi (yüksek yoğunluklu saf vektör kalemler için 2.3x daha küçük bant genişliği).
/// Toplam boyut: 24 bayt, hizalama: 4 bayt.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InkRibbonVertex {
    pub pos: [f32; 2],         // 8 B
    pub rgba_packed: u32,      // 4 B (Kanonik Little-Endian Premultiplied RGBA8: 0xAA_BB_GG_RR = u32::from_le_bytes([r,g,b,a]))
    pub edge_dist: f32,        // 4 B ([-1.0, +1.0] analitik fwidth AA)
    pub arc_length: f32,       // 4 B (kesikli/noktalı faz)
    pub flags: u32,            // 4 B
}
const _: () = assert!(core::mem::size_of::<InkRibbonVertex>() == 24);
const _: () = assert!(core::mem::align_of::<InkRibbonVertex>() == 4);
```

### 2.4. `StampInstance` (`32 bytes`, `align(4)`)
Kurşun kalem (3 turlu LCG scatter), suluboya ve büyük damga fırçaları (`[[instance_id]]`) için donanım örneklemeli GPU yapısı:

```rust
/// Metal 3 / GLES 3.2 hardware-instanced damga örneği (half4 FP16 fragment çıktısı ile).
/// Toplam boyut: 32 bayt, hizalama: 4 bayt.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StampInstance {
    pub center: [f32; 2],      // 8 B — Damga merkezi (x, y)
    pub size: [f32; 2],        // 8 B — (yarıçap_x, yarıçap_y)
    pub rotation_rad: f32,     // 4 B — Fragment UV dönüş açısı (fixed/random/ahead/period/fluid)
    pub opacity: f32,          // 4 B — [0.0, 1.0] eğim/basınç modüleli opaklık
    pub rgba_packed: u32,      // 4 B — Paketli renk
    pub texture_slot_and_seed: u32, // 4 B — Alt 16 bit: atlas slot ID, üst 16 bit: deterministik LCG seed
}
const _: () = assert!(core::mem::size_of::<StampInstance>() == 32);
const _: () = assert!(core::mem::align_of::<StampInstance>() == 4);
```

### 2.5. `StrokePatchHeader` (`48 bytes`, `align(8)`) & `BrushConfigC` (`48 bytes`, `align(4)`)
Kısmi/artımlı yeniden tessellation (`120 ms` donmamış kuyruk veya `chunkSize = 48` dilim güncellemesi) için delta başlığı:

```rust
/// Triple-buffered MTLBuffer içine yazılan artımlı vuruş yaması (delta patch) üstbilgisi.
/// Toplam boyut: 48 bayt, hizalama: 8 bayt.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StrokePatchHeader {
    pub stroke_id_lo: u64,     // 128-bit UUID alt 64 bit
    pub stroke_id_hi: u64,     // 128-bit UUID üst 64 bit
    pub first_vertex_offset: u32, // MTLBuffer içinde güncellenen başlangıç indeksi
    pub vertex_count: u32,     // Bu yamada yazılan vertex sayısı
    pub frozen_vertex_count: u32, // Dondurulmuş (değişmeyecek) vertex sınırı
    pub stamp_count: u32,      // Yazılan StampInstance sayısı (dokulu fırça ise)
    pub dirty_min: [f32; 2],   // Etkilenen AABB sol-üst (kısmi tile invalidation için)
    pub dirty_max: [f32; 2],   // Etkilenen AABB sağ-alt
}
const _: () = assert!(core::mem::size_of::<StrokePatchHeader>() == 48);
const _: () = assert!(core::mem::align_of::<StrokePatchHeader>() == 8);

/// Sıcak yol aktif fırça parametre paketi.
/// Toplam boyut: 48 bayt, hizalama: 4 bayt.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BrushConfigC {
    pub brush_kind: u8,        // 0=Fountain, 1=Ballpoint, 2=Technical, 3=Calligraphy, 4=Pencil,
                               // 5=Highlighter, 6=Watercolor, 7=Dashed, 8=Laser, 9=MaskingTape
    pub width_source: u8,      // 0=Fixed, 1=Force, 2=Speed, 3=ForceAndSpeed, 4=Nib
    pub nib_rule: u8,          // 0=None, 1=DownStroke, 2=BroadEdge
    pub rotation_mode: u8,     // 0=Fixed, 1=Random, 2=Ahead, 3=Period, 4=Fluid
    pub base_width: f32,       // Temel kalınlık (pt)
    pub min_width_mul: f32,    // Varsayılan 0.40
    pub max_width_mul: f32,    // Varsayılan 2.02
    pub nib_angle_rad: f32,    // Varsayılan PI/2 (90°), Pencil Pro rollAngle ile dinamik
    pub nib_thin: f32,         // Varsayılan 0.60
    pub streamline: f32,       // [0.0, 1.0] stabilizasyon şiddeti
    pub opacity: f32,          // [0.0, 1.0]
    pub rgba_packed: u32,      // Kanonik Little-Endian Premultiplied RGBA8 (0xAA_BB_GG_RR)
    pub stamp_spacing: f32,    // Çap yüzdesi (ör. 0.15)
    pub flags: u32,            // bit0=STRAIGHT_SNAP, bit1=NON_BUILDUP, bit2=PRESSURE_CONE_85_75
    pub reserved: u32,         // 16-bayt hizalama ve ileri uyumluluk için ayrılmış (0)
}
const _: () = assert!(core::mem::size_of::<BrushConfigC>() == 48);
const _: () = assert!(core::mem::align_of::<BrushConfigC>() == 4);

/// Silgi bölmesi sonrası oluşan tek bir alt-vuruşun düz tampon tanımlayıcısı.
/// Toplam boyut: 48 bayt, hizalama: 8 bayt.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EraserSplitDescriptorC {
    pub removed_id_lo: u64,
    pub removed_id_hi: u64,
    pub replacement_id_lo: u64, // 0 ise tamamen silindi (alt-vuruş yok)
    pub replacement_id_hi: u64,
    pub first_point_offset: u32, // Düz StrokePoint tamponundaki başlangıç indeksi
    pub point_count: u32,        // Bu alt-vuruşa ait StrokePoint sayısı
    pub flags: u32,              // bit0=ERASER_FLAG_WHOLE_REMOVED, bit1=ERASER_FLAG_SPLIT_REPLACEMENT
    pub reserved: u32,
}
const _: () = assert!(core::mem::size_of::<EraserSplitDescriptorC>() == 48);
const _: () = assert!(core::mem::align_of::<EraserSplitDescriptorC>() == 8);
```

#### `BrushConfigC::flags` (`u32`) Genişletilmiş Bit-Bayrak Tahsisi & Bipolar `tip_sharpness` Eşlemesi
> **ABI Değişmezi:** `BrushConfigC` bellek yerleşimi (**`48 bytes`**, `align(4)`) ve `brush_blob` v1 (**`49 bytes`**) kesinlikle değişmez. Aşağıdaki `3..15` bit tahsisi yalnızca mevcut `flags: u32` alanının üst ayrılmış bitlerini kullanır (`bits 0..2` aynen korunur):

| Bit Aralığı | Ad | Kodlama / Değerler | Bağlı Görev |
|---|---|---|---|
| `bit 0` | `STRAIGHT_SNAP` | `0 = Serbest`, `1 = Düz çizgiye kilitle` *(mevcut)* | `T-007` |
| `bit 1` | `NON_BUILDUP` | `0 = Standart`, `1 = Çift-doku alfa birikimsiz fosforlu` *(mevcut)* | `T-007`, `T-015` |
| `bit 2` | `PRESSURE_CONE_85_75` | `0 = Kapalı`, `1 = 85°/75° basınç konisi köşe koruması` *(mevcut)* | `T-003`, `T-007` |
| `bits 3..4` | `HIGHLIGHTER_BLEND` | `0 = Auto`, `1 = Normal`, `2 = Multiply`, `3 = Screen` | `T-007`, `T-015` |
| `bits 5..7` | `LINE_PATTERN` | `0 = Solid/Single`, `1 = Dotted`, `2 = Dashed`, `3 = Wave`, `4 = ZigZag`, `5 = Double` (`6..7` ayrılmış) | `T-007` |
| `bits 8..9` | `TAPE_MODE` | `0 = Freehand`, `1 = Line`, `2 = Rect` (`3` ayrılmış) | `T-008` |
| `bit 10` | `LASER_TAIL` | `0 = Dot (NoTail)`, `1 = Tail (İzli)` | `T-007` |
| `bit 11` | `HORIZONTAL_LOCK` | `0 = Serbest eksen`, `1 = Yatay çizgi kilidi` | `T-007` |
| `bit 12` | `AUTO_DESELECT_HINT` | `0 = Kalıcı seçim`, `1 = Tek vuruş sonrası otomatik önceki kaleme dön ipucu` | `T-011`, `T-020` |
| `bits 13..15` | `RESERVED_EXT` | Gelecek fırça uzantıları için ayrılmış (`0` zorunlu) | — |
| `bits 16..31` | `RESERVED_HI` | Ayrılmış (`0` zorunlu) | — |

- **Bipolar `tip_sharpness` (`-100..+100`) → `BrushConfigC` Deterministik Eşlemesi (`T-007` / `T-020`):**
  Dolma kalem UI kaydırıcısındaki bipolar `tip_sharpness: i8` (`-100..+100`) değeri `s = (tip_sharpness as f32 / 100.0).clamp(-1.0, 1.0)` olarak normalize edilip sıcak-yol struct boyutu değişmeden mevcut 3 alana deterministik olarak yansıtılır:
  - `nib_thin = (0.60 - 0.35 * s).clamp(0.25, 0.95)` *(pozitif değer daha keskin/ince uç kontrastı, negatif değer daha yumuşak/yuvarlak uç)*
  - `min_width_mul = (0.40 - 0.20 * s).clamp(0.20, 0.60)`
  - `max_width_mul = (2.02 + 0.38 * s).clamp(1.64, 2.40)`
  - `tip_sharpness == 0` (`s = 0.0`) olduğunda tam olarak kanonik varsayılanlara (`nib_thin = 0.60`, `min_width_mul = 0.40`, `max_width_mul = 2.02`) eşitlenir.

### 2.6. Kanonik Veri Dönüşüm Yardımcıları (`crates/ink-contracts/src/lib.rs`)
Dev A ↔ Dev B arasında sessiz endianness, renk veya fırça uyuşmazlığını sıfırlayan kilitli yardımcılar:
- **128-Bit Vuruş Kimliği (`[u8; 16]` ↔ `(stroke_id_lo, stroke_id_hi)`):** Standart RFC 4122 / ULID big-endian ağ bayt sırası: `bytes[0..8]` = `hi.to_be_bytes()`, `bytes[8..16]` = `lo.to_be_bytes()`. Daima `ink_contracts::stroke_id_to_u64_pair` ve `stroke_id_from_u64_pair` kullan.
- **Kanonik Paketli Renk (`rgba_packed: u32`):** Tüm sıcak-yol ve depolama `u32` renkleri kesinlikle **Little-Endian Premultiplied RGBA8 (`0xAA_BB_GG_RR` = `u32::from_le_bytes([r, g, b, a])`)** biçimindedir (`packed & 0xFF = R`, `>> 8 = G`, `>> 16 = B`, `>> 24 = A`; ör. opak siyah = `0xFF00_0000`). Daima `ink_contracts::pack_premul_rgba8` / `unpack_premul_rgba8` kullan.
- **Kanonik `brush_blob` v1 (`49 B`):** `[BRUSH_BLOB_VERSION = 0x01]` + 48 B deterministik little-endian `BrushConfigC` (`reserved = 0` zorunlu). Daima `ink_contracts::encode_brush_blob` / `decode_brush_blob` kullan.

### 2.7. Bit-Paketli Delta Dönüş Sözleşmesi (`u64`) & `last_error` Kilitleme Kuralı
Yüksek frekanslı C-ABI çağrıları ek struct kopyasını önlemek için `(offset << 32) | count` kuralını destekler:
- Üst 32 bit (`val >> 32`): hedef tamponda yazılan ilk eleman ofseti (`u32`).
- Alt 32 bit (`val & 0xFFFF_FFFF`): yazılan geçerli eleman sayısı (`u32`; `u32::try_from(written)` ile doğrulanır).
- `u64::MAX` (`0xFFFF_FFFF_FFFF_FFFF`): genel hata göstergesi — kesin neden **her zaman** `ink_get_last_error(eng)` içine kaydedilir (`BufferTooSmall`, `StrokeNotActive`, `NullPointer`, `InvalidArgument`, `InternalPanic` vb.).
- **Swift Yeniden Deneme Kuralı:** Çağıran taraf yalnızca `ink_get_last_error(eng) == InkFfiStatus::BufferTooSmall` olduğunda hedef `MTLBuffer` kapasitesini büyütüp çağrıyı tekrarlar; başka hiçbir hata kodunda körü körüne tampon büyütme/yeniden deneme yapılmaz.
- **Tutarlı `last_error` Sözleşmesi:** Geçerli bir `InkEngine` tutamacı üzerinde çalışan **tüm** C-ABI fonksiyonları (doğrudan `InkFfiStatus` döndürenler, `*const InkEngine` alan `ink_stroke_export_points` ve `u64` döndüren tessellation çağrıları; yakalanan panikler -> `InternalPanic` dahil) her dönüşte `engine.last_error` alanını kesin sonuç koduyla günceller (`ink_get_last_error` salt-okunurdur ve durumu değiştirmez).

---

## 3. Sıcak Yol `extern "C"` C-ABI Fonksiyon İmzaları (`crates/ink-ffi/src/hot_path.rs`)

> **Güvenlik Değişmezleri & C-ABI Önkoşulları:**
> 1. Her fonksiyon `std::panic::catch_unwind` ile sarılıdır; `[profile.release]` içinde `panic = "unwind"` zorunludur ve `crates/ink-ffi/src/lib.rs` içinde `#[cfg(panic = "abort")] compile_error!(...)` derleme zamanı koruması bulunur ki panik C-ABI sınırını ASLA geçmeden `InkFfiStatus::InternalPanic (-99)` (veya `u64::MAX` + `last_error = InternalPanic`) olarak yakalansın (`cargo test --release -p ink-ffi` ile CI'da kilitlenir).
> 2. **İşaretçi, Hizalama ve Bayt Sınırı Korumaları:** Tüm işaretçiler (`eng`, `brush`, `samples`, `out_verts`, `out_patch`, `out_points`, `out_splits`, `out_written`) null, `align_of::<T>()` hizalama ve `cap * size_of::<T>() <= isize::MAX` bayt üst sınırı denetiminden geçer (`-1` / hizasız tutamaçlar `InvalidHandle`, hizasız/taşan tamponlar `InvalidArgument` döner). Sıcak yol crate'lerinde `#![cfg_attr(not(test), deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used))]` aktiftir.
> 3. **Başlatılmamış Çıktı Tamponları (`MaybeUninit` / `ptr::write`):** Çağıran taraf `out_verts`, `out_points`, `out_splits`, `out_patch`, `out_gesture_kind` ve `out_written` için önceden başlatılmamış (uninitialized) yazılabilir C/Swift belleği geçirebilir. Rust durum ve kapasiteyi **önce** doğrular, asla başlatılmamış bellek üzerinde `&mut [T]` veya `&mut StrokePatchHeader` oluşturmaz; yalnızca `0..written` aralığını `MaybeUninit<T>` / `ptr::write` ile yazar.
> 4. **Çakışmayan Tamponlar, Seri Erişim ve Tekil Sahiplik:** Girdi ve çıktı tamponları birbiriyle veya motorun dahili tamponlarıyla örtüşmemelidir (non-overlapping). Aynı `InkEngine` tutamacına eşzamanlı çok-iş-parçacıklı erişim yasaktır (çağıran taraf erişimi serileştirir). Her tutamaç `ink_engine_destroy` ile **en fazla bir kez** yok edilir ve yok edildikten sonra asla kullanılmaz (`ink_engine_destroy(NULL)` güvenli no-op'tur).
> 5. `out_cap` aşımı tespit edildiğinde `InkFfiStatus::BufferTooSmall` döner ve bellek taşması engellenir (`ink_push_samples` sabit kapasitelidir, asla sıcak yolda heap büyütmez; `ink_tessellate_into` pending veriyi grow-and-retry için korur, `ink_stroke_cancel` temiz çıkış sağlar).
> 6. `cbindgen` bu dosyadan otomatik `ink_core.h` üretir; `uniffi-bindgen` ile üretilen `ink_ffiFFI.h` ile aynı `module.modulemap` içinde paketlenir.

```rust
/// Opak motor tanıtıcısı (Swift tarafında OpaquePointer).
pub struct InkEngine { /* crates/ink-ffi içinde özel durum */ }

/// C-ABI durum kodları.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

/// Derlenmiş C-ABI sürümünü döndürür (Swift/Kotlin başlangıçta başlık/kütüphane paritesini doğrular).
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

/// Doğrudan Apple Silicon .storageModeShared MTLBuffer işaretçisine sıfır-kopya yazar.
/// Dönen değer: (first_offset << 32) | written_count (hata durumunda u64::MAX).
#[no_mangle]
pub unsafe extern "C" fn ink_tessellate_into(
    eng: *mut InkEngine,
    out_verts: *mut InkVertex,
    out_cap: usize,
    out_patch: *mut StrokePatchHeader,
) -> u64;

/// Hafif vektör şerit köşesi (24 B) doğrudan MTLBuffer yazımı.
#[no_mangle]
pub unsafe extern "C" fn ink_tessellate_ribbon_into(
    eng: *mut InkEngine,
    out_verts: *mut InkRibbonVertex,
    out_cap: usize,
    out_patch: *mut StrokePatchHeader,
) -> u64;

/// Dokulu / kurşun kalem / damga fırçaları için doğrudan StampInstance MTLBuffer yazımı.
#[no_mangle]
pub unsafe extern "C" fn ink_tessellate_stamps_into(
    eng: *mut InkEngine,
    out_stamps: *mut StampInstance,
    out_cap: usize,
    out_patch: *mut StrokePatchHeader,
) -> u64;

/// Vuruşu sonlandırır, 3B RDP + 45° şerit + 0-ms ScribbleToErase/DrawnShape denetimi yapar.
/// out_gesture_kind: 0=NormalStroke, 1=AutoShapeSnapped, 2=ScribbleErased.
/// 1 yalnız kalem kalkmadan önce sabit tutulduysa, 2 yalnız karalayarak silme açıksa döner (§3.4).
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

/// Karalayarak silmeyi açar (1, varsayılan) veya kapatır (0). Bkz. §3.4.
#[no_mangle]
pub unsafe extern "C" fn ink_engine_set_scribble_to_erase(
    eng: *mut InkEngine,
    enabled: u8,
) -> InkFfiStatus;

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

/// Kement silgisi: kapalı alanın içinde kalan mürekkebi tek seferde siler (T-020, bkz. §3.3).
/// points_xy: [x0, y0, x1, y1, ...] sayfa puntosu, point_count nokta sayısı.
/// highlighter_only: 0=bütün kalemler, 1=yalnız fosforlu.
#[no_mangle]
pub unsafe extern "C" fn ink_eraser_lasso_slice(
    eng: *mut InkEngine,
    points_xy: *const f32,
    point_count: usize,
    highlighter_only: u8,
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

/// Son tamamlanan vuruşun 3B-RDP sonrası StrokePoint (24 B) dizisini sıfır-heap kopyalar
/// (.lnote codec T-025 ve CRDT StrokeOpKind::Add için). out_points == null iken gereken uzunluğu yazar.
#[no_mangle]
pub unsafe extern "C" fn ink_stroke_export_points(
    eng: *const InkEngine,
    out_points: *mut StrokePoint,
    out_cap: usize,
    out_written: *mut usize,
) -> InkFfiStatus;

/// Aktif sayfa R*-Tree uzamsal indeksini ve vuruş kayıtlarını sıfırlar.
#[no_mangle]
pub unsafe extern "C" fn ink_page_clear(eng: *mut InkEngine) -> InkFfiStatus;

/// Sayfa açılış hidrasyonu, Undo/Redo ve CRDT Add/Transform sonrası vuruşu R*-Tree'ye yazar/günceller.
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

/// Render a stored ribbon as an expanded triangle list.
#[no_mangle]
pub unsafe extern "C" fn ink_page_render_ribbon_into(
    eng: *mut InkEngine,
    stroke_id_lo: u64,
    stroke_id_hi: u64,
    out_verts: *mut InkRibbonVertex,
    out_cap: usize,
    out_patch: *mut StrokePatchHeader,
) -> u64;

/// Render stored stamp instances using the original stroke seed.
#[no_mangle]
pub unsafe extern "C" fn ink_page_render_stamps_into(
    eng: *mut InkEngine,
    stroke_id_lo: u64,
    stroke_id_hi: u64,
    out_stamps: *mut StampInstance,
    out_cap: usize,
    out_patch: *mut StrokePatchHeader,
) -> u64;

/// Undo/Redo ve CRDT Tombstone sonrası vuruşu R*-Tree indeksinden kaldırır.
#[no_mangle]
pub unsafe extern "C" fn ink_page_remove_stroke(
    eng: *mut InkEngine,
    stroke_id_lo: u64,
    stroke_id_hi: u64,
) -> InkFfiStatus;

/// ink_eraser_move_slice tarafından biriktirilen bölünmüş alt-vuruşları düz tamponlara aktarır
/// (CRDT StrokeOpKind::SplitByEraser ve UndoCommand::SplitStrokeByEraser için).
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

### 3.1. Açık Vuruş Yaşam Döngüsü ve `StrokeNotActive` Sözleşmesi

1. **Zorunlu çağrı sırası:** Her canlı çizim vuruşu `ink_stroke_begin` → (`ink_push_samples` → kare başına `ink_tessellate_into` / `ink_tessellate_ribbon_into`)* → `ink_stroke_end` (veya `ink_stroke_cancel`) → `ink_stroke_export_points` yaşam döngüsünü izler.
2. **Aktif olmayan vuruş koruması (`StrokeNotActive = -6`):** Aktif bir vuruş yokken (`ink_stroke_begin` öncesinde veya `ink_stroke_end` / `ink_stroke_cancel` / `ink_page_clear` sonrasında) çağrılan `ink_push_samples`, `ink_tessellate_into`, `ink_tessellate_ribbon_into` ve `ink_stroke_end` çağrıları `InkFfiStatus::StrokeNotActive` ile reddedilir (`u64` dönen tessellation girişleri `u64::MAX` döner ve `ink_get_last_error(eng)` `StrokeNotActive` olur). Önceden onaylanmış `ink_stroke_export_points` verisi asla değiştirilmez.
3. **Çift başlatma, sonluluk ve zaman damgası doğrulaması (`InvalidArgument = -4`):** Aktif vuruş varken yeniden `ink_stroke_begin` çağrılması veya `ink_push_samples` içindeki herhangi bir `RawTouchSample` öğesinin kayan noktalı alanlarından (`x`, `y`, `force`, `altitude`, `azimuth`, `roll_angle`, `zoom_scale`, `timestamp_sec`) birinin sonlu olmaması (`NaN`/`±Inf`), `zoom_scale <= 0.0` olması ya da geriye giden / `u32` mikrosaniye aralığını aşan `timestamp_sec` taşıması durumunda tüm parti **atomik olarak** reddedilir (partinin son örneği geçersiz olsa dahi 0 örnek eklenir; `InkFfiStatus::InvalidArgument` döner ve `last_error` kilitlenir).
4. **`BufferTooSmall (-2)` büyüt-ve-yinele garantisi:** `ink_tessellate_into`, `ink_tessellate_ribbon_into` veya `ink_stroke_end` çağrısında `out_cap` yetersizse bekleyen örnekler ve aktif vuruş durumu korunur; çağıran taraf yalnızca `ink_get_last_error(eng) == BufferTooSmall` (veya doğrudan `BufferTooSmall`) döndüğünde daha büyük tamponla aynı çağrıyı güvenle yineleyebilir.
5. **Temiz iptal (`ink_stroke_cancel`) ve tamamen hatadan-dönebilir ön-tahsis:** `ink_stroke_cancel` yalnızca aktif vuruşun bekleyen örneklerini, canlı noktalarını ve son zaman damgasını sıfırlar (böylece sonraki vuruş `timestamp_sec = 0.0` ile temiz başlayabilir); son onaylı vuruş yeni bir `ink_stroke_end` tamamlanana kadar `ink_stroke_export_points` içinde korunur. `ink_engine_create`, `max_vertex_capacity` ve `max_stamp_capacity` değerlerini ABI üst sınırına (`min(u32::MAX, isize::MAX / size_of::<T>())`) karşı doğrular, tüm sıcak-yol vektörlerini `try_reserve_exact` ile ön-ayırır ve `InkEngine` nesnesinin kendisini de `std::alloc::alloc` ile hatadan dönebilir biçimde tahsis eder (OOM durumunda süreç sonlandırılmaz, `null` döner; sıcak yolda sıfır heap büyümesi). Tam basınç/kalınlık/3B-RDP/fırça motoru ve bağımsız vuruş nokta kapasitesi `T-013` kapsamında genişletilecektir.
6. **Çizilemeyecek kadar büyük vuruş:** `ink_stroke_end` motorun alanı yetmezse `OutOfMemory (-5)` döndürür ama vuruşu yine de bitirir. `vertex_count = 0` olur, yama ve hareket türü doludur, `ink_stroke_export_points` bütün noktaları verir. Çağıran vuruşu kaydeder ve yeniden denemez.

### 3.2. Kayıtlı vuruşu yeniden çizme (T-043)

`ink_page_upsert_stroke` etkin sayfadaki vuruşu saklar ve uzamsal dizini günceller. Çizim için çağıran, fırçaya uygun `ink_page_render_*_into` girişine aynı `(lo, hi)` çiftini verir. Motor saklanan fırça ve noktalarla `BrushEngine::render_persisted_stroke` çağırır. Canlı çizimdeki `ink_stroke_begin` ile aynı `u64` tohumu kullanır.

```rust
let stroke_seed = stroke_id_lo ^ stroke_id_hi.rotate_left(17);
```

- Açık vuruş gerekmez. Tahmin eklenmez, kayıtlı genişliklere ve konumlara yeniden filtre veya hizalama uygulanmaz. Canlı vuruş, bekleyen örnekler, son dışa aktarılan noktalar ve sayfa dizini değişmez. Bulunmayan kimlik, lazer veya yanlış çıktı türü `InvalidArgument` verir.
- §2.7 ve §3 geçerlidir. Çağıran motor erişimini sıralar. Çıktı işaretçisi null olamaz ve `out_cap` **eleman** yazılabilecek hizalı bir alanı göstermelidir. Bayt uzunluğu taşamaz ve `isize::MAX` sınırını aşamaz. `out_patch` null olabilir, verilirse hizalı ve yazılabilir olmalıdır. Çıktılar birbirleriyle veya motor belleğiyle örtüşemez. Motor yalnız önceden ayrılmış alanı kullanır. Heap tahsisi, kilit, disk ve UniFFI çağrısı yoktur.
- Başarıda dönüş `(0_u64 << 32) | written_count` ve `last_error = Ok` olur. Yalnız ilk `written_count` eleman yazılır. İsteğe bağlı yama iki kimlik parçasını, `first_vertex_offset = 0` değerini ve çıktının `dirty_min/dirty_max` sınırlarını taşır. Şeritte `vertex_count = frozen_vertex_count = written_count`, `stamp_count = 0` olur. Damgada `stamp_count = written_count`, iki köşe sayısı sıfırdır.
- Her iki giriş de yazmadan önce motor kapasitesini, `u32` sayaçlarını ve çağıranın `out_cap` değerini denetler. Kapasite hatasında çıktı tamponuna ve yamaya hiçbir şey yazılmaz. Hata dönüşü `u64::MAX` olur ve geçerli motorda `last_error` kesin nedeni bildirir. Her iki giriş `catch_unwind` ile paniği `InternalPanic` olarak yakalar.
  - Motorun önceden ayırdığı alan yetmezse (`BrushRenderError::BufferTooSmall`; alan `max_vertex_capacity` ve `max_stamp_capacity` değerlerinden türetilir, ama bu değerler tek başına vuruş sınırı değildir) sonuç `OutOfMemory (-5)` olur. Bu hata önceliklidir. Çağıran tamponunu büyütüp yeniden denemez.
  - **Yalnızca** motor çıktıyı üretebildiği halde `out_cap` gereken eleman sayısından küçükse `BufferTooSmall (-2)` döner. Çağıran yalnız bu durumda aynı kimlikle ve daha büyük bir tamponla yeniden deneyebilir.

### 3.3. Kement silgisi (T-020)

`ink_eraser_lasso_slice` kalem kalkınca bir kez çağrılır, 240 Hz akışında çağrılmaz. Alan son noktadan ilk noktaya kendiliğinden kapanır. Kendini kesen çizgide herhangi bir halkanın içi silinir.

- Alanın içindeki parçalar silinir, dışındaki parçalar yerinde, aynı kalınlık ve basınçla kalır. Sonuç `ink_eraser_move_slice` mod 1 ile aynı kurala uyar: etkilenen kimlikler çıktıya, kalan alt vuruşlar `ink_eraser_drain_splits` çağrısına yazılır. Bir kement tek geri alma adımıdır.
- `point_count` 3 ile 4.096 arasındadır. Sonlu olmayan nokta, sınır dışı sayı, 0 ve 1 dışında `highlighter_only` veya açık bir vuruş `InvalidArgument` verir ve sayfa değişmez. Alanı sıfır olan kement `Ok` ve 0 kimlik döndürür.
- `out_cap` yetmezse `BufferTooSmall` döner, `*out_written` gereken sayıyı taşır, sayfa ve bekleyen parçalar değişmez. Çağıran büyük tamponla yineler.
- §2.7 işaretçi kuralları ve `catch_unwind` geçerlidir. `ABI_VERSION` değişmez, çünkü mevcut hiçbir giriş değişmedi.

### 3.4. Vuruş sonu hareketleri (T-009, T-010, T-020)

- **Şekle çevirme:** `ink_stroke_end`, şekil tanımayı yalnız kalem kalkmadan hemen önce sabit tutulduysa çalıştırır. Sabit tutma: vuruş en az 16 ekran puntosu uzunluğundadır ve son 450 ms boyunca kalem, kalktığı noktadan 4 ekran puntosundan fazla uzaklaşmamıştır. Süre örneklerin `timestamp_sec` değerinden, ekran puntosu `zoom_scale` değerinden bulunur. Sabit duran kalem yeni örnek göndermeyebilir, bu yüzden son hareket ile kalkış arasındaki boşluk da sayılır. Sabit tutulmayan vuruş olduğu gibi kalır.
- **Karalayarak silme:** `ink_engine_set_scribble_to_erase(eng, 0)` sonrasında karalama normal vuruş olarak kalır. Ayar motorda durur, sonraki vuruş sonundan itibaren geçerlidir, vuruşa ve belgeye yazılmaz. 0 ve 1 dışındaki değer `InvalidArgument` verir ve ayarı değiştirmez.

---

## 4. Soğuk Yol `UniFFI` Şemaları (`crates/ink-ffi/src/cold_path.rs`)

> **Kural:** Bu arayüzler **yalnızca arka plan aktör/kuyruklarından** çağrılır; 240 Hz dokunma döngüsünden çağrılması yasaktır.

### 4.1. Temel Kayıtlar (Records)
```rust
#[derive(Debug, Clone)] // uniffi::Record
pub struct DocumentMetaRecord {
    pub doc_id: String,               // UUID v4 / ULID
    pub title: String,
    pub folder_id: Option<String>,
    pub order_key: String,            // LexoRank fractional index
    pub page_count: u32,
    pub stroke_count: u64,
    pub is_vault_encrypted: bool,
    pub is_favorite: bool,
    pub trashed_at_ms: Option<i64>,
    pub created_unix_ms: i64,
    pub updated_unix_ms: i64,
}

#[derive(Debug, Clone)] // uniffi::Record
pub struct FolderMetaRecord {
    pub folder_id: String,
    pub parent_id: Option<String>,
    pub name: String,
    pub order_key: String,
    pub color_hex: String,
    pub icon_name: String,
    pub trashed_at_ms: Option<i64>,
}

#[derive(Debug, Clone)] // uniffi::Record
pub struct StrokePointRecord {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub force: f32,
    pub tilt_packed: u32,
    pub dt_micros: u32,
}

#[derive(Debug, Clone)] // uniffi::Record
pub struct PageStrokeRecord {
    pub stroke_id_lo: u64,
    pub stroke_id_hi: u64,
    pub layer_id: u32,
    pub brush_blob: Vec<u8>,
    pub created_at_ms: i64,
    pub shape_flags: u8,
    pub points: Vec<StrokePointRecord>,
}

#[derive(Debug, Clone)] // uniffi::Record
pub struct PageMetaRecord {
    pub page_id: String,              // ULID
    pub doc_id: String,
    pub order_key: String,            // LexoRank O(1) reorder
    pub width_pt: f32,
    pub height_pt: f32,
    pub rotation_deg: u16,            // 0, 90, 180, 270
    pub template_spec_json: String,   // Prosedürel vektör şablonu (< 20 KB motor)
    pub pdf_pointer: Option<PdfPagePointer>,
    pub drawing_revision: u64,
    pub ocr_dirty: bool,
}

#[derive(Debug, Clone)] // uniffi::Record
pub struct LayerSpecRecord {
    pub layer_id: u32,
    pub name: String,
    pub z_order: i32,
    pub opacity: f32,
    pub is_visible: bool,
    pub is_locked: bool,
    pub blend_mode: u8,               // 0=Normal, 1=Multiply (Highlighter)
}

#[derive(Debug, Clone)] // uniffi::Record
pub struct UndoSummaryRecord {
    pub can_undo: bool,
    pub can_redo: bool,
    pub undo_depth: u32,
    pub redo_depth: u32,
    pub last_action_tag: Option<String>,
}

#[derive(Debug, Clone)] // uniffi::Record
pub struct SearchHitRecord {
    pub doc_id: String,
    pub page_id: String,
    pub snippet: String,
    pub rank_score: f64,
    pub match_kind: u8,               // 0=HandwritingOCR, 1=PdfText, 2=RichText, 3=AudioTranscript
}
```

### 4.2. Soğuk Yol Nesne ve Callback Trait'leri
```rust
/// Belge, katman, undo ve CRDT oturumu (uniffi::Object — Send + Sync).
pub trait DocumentSessionApi: Send + Sync {
    fn create_document(&self, title: String, folder_id: Option<String>) -> Result<DocumentMetaRecord, InkCoreError>;
    fn open_document(&self, doc_id: String) -> Result<DocumentMetaRecord, InkCoreError>;
    fn save_document_atomic(&self, doc_id: String) -> Result<u64, InkCoreError>;
    fn list_pages(&self, doc_id: String) -> Result<Vec<PageMetaRecord>, InkCoreError>;
    fn read_page_strokes(&self, doc_id: String, page_id: String) -> Result<Vec<PageStrokeRecord>, InkCoreError>;
    fn write_page_strokes(&self, doc_id: String, page_id: String, strokes: Vec<PageStrokeRecord>) -> Result<(), InkCoreError>;
    fn discard_pending_changes(&self, doc_id: String) -> Result<(), InkCoreError>;
    fn reorder_page(&self, page_id: String, prev_order_key: Option<String>, next_order_key: Option<String>) -> Result<String, InkCoreError>;
    fn manage_layer(&self, page_id: String, op_json: String) -> Result<Vec<LayerSpecRecord>, InkCoreError>;
    fn undo_scoped(&self, doc_id: String, actor_id: String) -> Result<UndoSummaryRecord, InkCoreError>;
    fn redo_scoped(&self, doc_id: String, actor_id: String) -> Result<UndoSummaryRecord, InkCoreError>;
    fn search_fts5(&self, query: String, limit: u32) -> Result<Vec<SearchHitRecord>, InkCoreError>;
    fn export_crdt_delta(&self, doc_id: String, since_vv_bytes: Vec<u8>) -> Result<Vec<u8>, InkCoreError>;
    fn apply_crdt_delta(&self, doc_id: String, delta_bytes: Vec<u8>) -> Result<u32, InkCoreError>;
}

/// Workspace metadata operations backed by StorageEngine.
pub trait WorkspaceStoreApi: Send + Sync {
    fn list_folders(&self, include_trashed: bool) -> Result<Vec<FolderMetaRecord>, InkCoreError>;
    fn list_documents(&self, include_trashed: bool) -> Result<Vec<DocumentMetaRecord>, InkCoreError>;
    fn create_folder(&self, name: String, parent_id: Option<String>, color_hex: String) -> Result<FolderMetaRecord, InkCoreError>;
    fn soft_delete_folder(&self, folder_id: String) -> Result<(), InkCoreError>;
    fn restore_folder(&self, folder_id: String) -> Result<(), InkCoreError>;
    fn reorder_folder(&self, folder_id: String, prev_order_key: Option<String>, next_order_key: Option<String>) -> Result<String, InkCoreError>;
    fn update_title(&self, doc_id: String, new_title: String) -> Result<(), InkCoreError>;
    fn move_documents_batch(&self, doc_ids: Vec<String>, target_folder_id: Option<String>) -> Result<u64, InkCoreError>;
    fn reorder_document(&self, doc_id: String, prev_order_key: Option<String>, next_order_key: Option<String>) -> Result<String, InkCoreError>;
    fn set_favorite(&self, doc_id: String, is_favorite: bool) -> Result<(), InkCoreError>;
    fn soft_delete_document(&self, doc_id: String) -> Result<(), InkCoreError>;
    fn restore_document(&self, doc_id: String) -> Result<(), InkCoreError>;
}

/// Platform (Swift CKSyncEngine / HTTP / Android WorkManager) bulut taşıyıcısı (uniffi::CallbackInterface).
pub trait CloudStorageAdapter: Send + Sync {
    fn head(&self, remote_path: String) -> Result<Option<RemoteObjectMeta>, InkCoreError>;
    fn get_chunk(&self, sha256_hex: String) -> Result<Vec<u8>, InkCoreError>;
    fn put_chunk_if_absent(&self, sha256_hex: String, zstd_bytes: Vec<u8>) -> Result<(), InkCoreError>;
    fn put_manifest_if_match(
        &self,
        doc_id: String,
        expected_etag: Option<String>,
        manifest_bytes: Vec<u8>,
    ) -> Result<String, InkCoreError>;
}

#[derive(Debug, Clone)] // uniffi::Record
pub struct RemoteObjectMeta {
    pub etag: String,
    pub byte_size: u64,
    pub updated_unix_ms: i64,
}
```

### 4.3. Çalışma alanı ve belge oturumu (T-043)

`DocumentSessionApi` ve `WorkspaceStoreApi` aynı çalışma alanının `meta.sqlite` veritabanına `StorageEngine` üzerinden erişir. Swift dosya yolu veya SQL sorgusu göndermez. Zamanlar Unix milisaniyesidir. §7'deki `InkCoreError` köprüde aynı alanlarla `ColdCoreError` olur.

**Çalışma alanı**

- `include_trashed = false` yalnız etkin kayıtları, `true` etkin ve çöp kutusundaki kayıtları birlikte döndürür. `trashed_at_ms = None` etkin kaydı belirtir. Köprü, `list_folders` ile kökten başlayıp alt klasörleri de toplar. `list_documents` bütün klasörleri kapsar ve istenirse `list_trashed_documents` sonuçlarını ekler. Her kimlik bir kez döner. Listeleme çizimleri çözmez. `stroke_count` depodaki sayfa sayaçlarının toplamıdır.
- `create_folder` kimliği ve sıra anahtarını üretir. `parent_id = None` kökü belirtir. `soft_delete_folder` klasörü, alt klasörlerini ve belgelerini tek işlemde çöpe taşır. Alt ağaçta kilitli belge varsa işlem değişiklik yapmadan `InvalidArgument` döndürür. `FolderRow` bağımsız bir klasör kilidi içermez.
- Sıralama çağrıları komşu `order_key` değerlerinden yeni LexoRank anahtarını üretip döndürür. Eksik komşu ilgili uçtur. Klasörler aynı üst klasör içinde sıralanır. `move_documents_batch` belgeleri tek işlemde taşır, eşleşen satır sayısını döndürür. Hedef `None` ise köke taşır.
- `update_title` boş adı reddeder. `set_favorite` verilen durumu yazar. Çöp zamanını depo belirler. Çalışma alanındaki ad, klasör ve sıra için geçerli değerler depodan gelir. Açık oturum sonraki kayıtta eski alanları bunların üzerine yazamaz.
- `restore_folder` mevcut `StorageEngine::restore_folder` ile seçilen klasörü, tüm alt klasörlerini ve bu ağaçtaki belgeleri tek işlemde geri yükler.
- `restore_document` yalnız seçilen belgeyi geri yükler. Belgenin klasörü hâlâ çöpteyse (`trashed_at_ms = Some(_)`), çöp zamanını temizlerken belgeyi köke taşır (`folder_id = None`). Böylece klasör çöpte kalırken not çalışma alanında görünür. Etkin klasördeki veya kökteki belgenin konumu korunur.

**Belge ve sayfa**

1. `create_document` yeni kimlikle boş bir `<doc_id>.lnote` hedefi ayırır, var olan hedefi asla kullanmaz. `LnotePackager::create_empty` ile tek A4 sayfası (`ISO_A4_PT`) ve boş `layer-1` oluşturur. Belge ve ilk sayfa depoya kaydedilince açık oturumun üstverisini döndürür. `open_document` yolu `StorageEngine::get_document(doc_id)` sonucundaki `package_rel_path` ile çalışma alanı içinde çözer. Manifest, basenote ve depo kimlikleri eşleşmelidir. İlk sayfa kimliği `list_pages` ile alınır.
2. Okuma ve yazma açık belgede `page_order` üyeliğini doğrular. `read_page_strokes` varsa oturumdaki son yazımı, yoksa etkin neslin `PageRecord.layers` sırasını ve her katmanın `stroke_chunk` içindeki sırayı kullanır. Boş sayfa `[]` döndürür. Katman kimliği yalnız `layer-<u32>` biçiminde kabul edilir. Ondalık ASCII rakamları kullanılır, `0` dışında başta sıfır olamaz. Geçersiz veya yinelenen katman kimliği `CorruptPackage` olur.
3. `write_page_strokes` bütün listeyi doğrulayıp tek seferde oturumdaki sayfa vuruşlarının yerine koyar. `[]` çizimleri temizler. Katmanlar, sayfa üstverisi ve diğer sayfalar korunur. Katman içinde giriş sırası geçerlidir. §2.6 uyarınca 16 baytlık kimliğin ilk 8 baytı `stroke_id_hi`, son 8 baytı `stroke_id_lo` değeridir. İkisi de big-endian'dır. C çağrılarında önce `lo` verilir.
4. `created_at_ms` ve `shape_flags` kayıttan alınır. Aynı sayfa ve vuruş kimliği için önceki `author_replica` korunur. Nokta sayısı aynıysa `point_opacities` korunur, değiştiyse eski dizi atılır. Önceki kayıt gerekirse diskten okunur. Yeni vuruşta `author_replica = 0` ve `point_opacities = None` kullanılır. §5.4'te opaklık kanalı açıksa `None` kodlanırken her nokta `255` olur. Kanalı olmayan fırça için bu sütun yazılmaz.
5. Vuruş başında kimlik, katman ve fırça saklanır. `ink_stroke_end` sonrasında `ink_stroke_export_points` yalnız son tamamlanmış noktaları verir. Çağıran bu noktaları sonraki vuruş bitmeden alır, sayfanın tam listesini arka planda yazar. Yeniden açılışta §5.5 ile fırça çözülür, `ink_page_upsert_stroke` ve §3.2 ile çizim yapılır. 240 Hz döngüsü bu UniFFI arayüzlerini çağırmaz.

**Atomik kayıt ve hatalar**

- Aynı belgenin işlemleri sıralanır. Açılışta ve her kayıttan önce `open_manifest` ile §5.2 kapısı kontrol edilir. `UnsupportedMinReader { required, current }` durumunda belge açılmaz, boş paket oluşturulmaz ve hiçbir veri üzerine yazılmaz. Eksik veya bozuk paket de yeniden oluşturulmaz.
- `discard_pending_changes` açık belgenin kaydedilmemiş sayfa vuruşlarını bellekten atar ve diske dokunmaz. Sonraki okuma veriyi paketten yükler. Bekleyen değişiklik yoksa `Ok`, belge açık değilse `InvalidArgument` döner. Vuruşların güncel listesini kendisi tutan çağıran, başarısız kayıttan sonra bunu çağırır ve yeniden denerken tam listeyi tekrar verir.
- `write_page_strokes` diske yazmaz. `save_document_atomic` değişen katmanları §5.4 ile kodlar ve `LayerRecord.stroke_chunk` ile `stroke_count` alanlarını günceller. `LnotePackager::save_dirty_pages` değişmez parçaları, değişen sayfaları ve basenote'u yazdıktan sonra `manifest.lnm` dosyasını atomik değiştirir. Kesinti bu geçişten önce eski, sonra yeni nesli görünür kılar. Fırça için ikinci kayıt kaynağı kullanılmaz.
- Sonuç doğrulandıktan ve depo sayaçları güncellendikten sonra yöntem etkin nesil numarasını (`u64`) döndürür. **Her başarılı kayıtta oturum sayfa vuruşlarını bellekten bırakır.** Oturum açık kalır, sonraki okuma veriyi paketten yükler. Hata olursa bekleyen değişiklikler korunur. Manifest geçişinden sonraki hatada yeniden denemeden önce etkin nesil okunur ve depo onunla uzlaştırılır.
- Geçersiz istek, açık olmayan belge, belgeye ait olmayan sayfa, sayfada bulunmayan katmana yazma, yinelenen vuruş kimliği, geçersiz fırça, lazer (`brush_kind = 8`), sonlu olmayan veya codec aralığı dışındaki giriş `InvalidArgument` verir. Bozuk disk verisi, eksik parça, tutarsız kimlik veya codec hatası `CorruptPackage` verir. Çözülen vuruş sayısı katman, sayfa ve belge sayaçlarıyla ilgili kapsamda karşılaştırılır. Fark `IntegrityMismatch`, disk veya SQLite hatası `StorageIo`, bellek bütçesi aşımı `OomBudgetExceeded` verir.

### 4.4. Şablon ve kasa (T-028)

Yeni çağrılar §4.2'deki `DocumentSessionApi` ile aynı `DocumentSession` nesnesindedir. Mevcut imzalar, kayıtlar ve Swift `NoteLibrary.createNote(title:folderID:)` korunur. `create_document` kasa açıkken de şifresiz A4 oluşturur. Swift yeni işlemleri ayrı protokollerle sunar.

```rust
enum TemplateApplyScope { CurrentPage, AllPages }
enum VaultStatus { NotCreated, Locked, Unlocked }
enum VaultCredential {
    Passphrase { utf8: Vec<u8> },
    Recovery { key: Vec<u8> },
    Biometric { device_key: Vec<u8> },
}

fn create_document_with_template(&self, title: String, folder_id: Option<String>, template_spec_json: String, in_vault: bool) -> Result<DocumentMetaRecord, InkCoreError>;
fn apply_template(&self, doc_id: String, page_id: String, scope: TemplateApplyScope, template_spec_json: String, actor_id: String) -> Result<UndoSummaryRecord, InkCoreError>;
fn create_vault(&self, passphrase_utf8: Vec<u8>, device_key: Option<Vec<u8>>) -> Result<Vec<u8>, InkCoreError>;
fn unlock_vault(&self, credential: VaultCredential) -> Result<(), InkCoreError>;
fn lock_vault(&self) -> Result<(), InkCoreError>;
fn change_vault_passphrase(&self, credential: VaultCredential, new_passphrase_utf8: Vec<u8>) -> Result<(), InkCoreError>;
fn vault_status(&self) -> Result<VaultStatus, InkCoreError>;

// Nesnesiz, saf işlevler:
enum TemplateShape {
    FillRect { x: f32, y: f32, w: f32, h: f32, rgba: u32 },
    Line { x0: f32, y0: f32, x1: f32, y1: f32, width_pt: f32, rgba: u32 },
    Dot { cx: f32, cy: f32, radius_pt: f32, rgba: u32 },
    StrokeRect { x: f32, y: f32, w: f32, h: f32, width_pt: f32, rgba: u32 },
}
fn template_presets() -> Vec<String>;
fn template_shapes(template_spec_json: String) -> Result<Vec<TemplateShape>, InkCoreError>;
```

`template_presets` hazır şablonları görüntüleme sırasıyla `template_spec_json` biçiminde verir. `template_shapes`, T-028a motorunun çizim listesini sayfa puntosunda (sol üst köşe, Y aşağı) ve çizim sırasıyla döndürür. İlk öğe her zaman bütün sayfayı kaplayan zemindir. Canlı önizleme, editördeki kâğıt ve PDF dışa aktarımı (T-032) yalnız bu listeyi çizer; Swift kendi çizgi hesabını yapmaz. Liste en çok 131 072 öğedir. Geçersiz şablon `InvalidArgument` verir. Çağrılar dosyaya dokunmaz ve kasa durumundan bağımsızdır.

**Şablon.** `template_spec_json`, T-028a `PaperTemplateSpec` nesnesinin UTF-8 JSON karşılığıdır. Tüm alanlar zorunludur.

```json
{"schemaVersion":1,"id":"ruled-a4","style":"ruled","paperSize":{"kind":"a4"},"orientation":"portrait","backgroundRgba":4294967295,"primaryLineRgba":3520453631,"accentLineRgba":4014220441,"spacingPt":22.68,"lineWidthPt":0.5,"marginsPt":[24,24,24,24]}
```

- `schemaVersion` = 1, `id` kırpıldığında boş olamaz. `style` değerleri `blank`, `ruled`, `collegeRule`, `grid`, `dotGrid`, `cornellRuled`, `cornellGrid`, `mcKinsey`, `singleColumnMargin`, `twoColumnEqual`, `twoColumnLeft`, `threeColumn`, `musicStaff`, `isometricGrid`, `hexGrid`, `ebbinghausReview` ile sınırlıdır.
- `paperSize.kind` değerleri `a3`, `a4`, `a5`, `a6`, `letter`, `legal`, `tabloid` ve `custom` olur. `custom` ayrıca `width_pt` ve `height_pt` taşır. `orientation` değeri `portrait` veya `landscape` olur. Renkler `u32` (RRGGBBAA), ölçüler sonlu `f32` puntodur. Aralık ve çizgi kalınlığı pozitiftir. Kenar boşlukları [sol, üst, sağ, alt] sırasıyla sıfır veya pozitiftir ve içeride pozitif alan kalmalıdır. §8.5 görünüm tercihleri şablona işlenmez.
- Oluşturma §4.3'ü izler. §5.3 özetindeki `BaseNoteMeta` için `default_template` seçilen JSON nesnesidir. İlk sayfa bu değeri devralır. Boyutu `paper_size.dimensions_pt(orientation)` belirler. `list_pages` önce `PageRecord.template_override`, sonra eski kayıtlarda `PageRow.template_json`, sonra belge varsayılanını okur. Eksik değer, boş metin, `null`, `{}` ve okunamayan şablon atlanır. Okunamayan şablon notun açılmasını engellemez, boş kâğıtla gösterilir. Paketteki değeri kullanıcı yeni şablon seçene kadar korunur. Hiçbiri yoksa `{}` döner ve mevcut boyutta boş kâğıt çizilir. Okuma eski kaydı değiştirmez.
- `apply_template` açık belgede etkin `page_id` üyeliğini doğrular. `CurrentPage` yalnız o sayfanın şablonunu değiştirir. `AllPages` varsayılanı değiştirir ve tüm prosedürel sayfaların özel şablonlarını kaldırır. Spec 09 §7.3 gereği PDF sayfaları değişmez ve varsayılanı devralmaz. T-028a motoru tam sayfa kümesini doğrularken PDF kayıtlarını değişiklikten dışlamalıdır. Tekil PDF hedefi veya prosedürel sayfası olmayan belge reddedilir. Mevcut sayfalarda çizim sınırını sayfa boyutu belirler. Boyut, dönüş ve mürekkep korunur.
- İşlem ve geçmiş kaydı bellekte bölünmezdir. Değişiklikten önce yalnız SQLite'ta bulunan geçerli eski şablonlar oturumda özel sayfa değeri olarak geçmişe alınır. Geri alma, kayıt ve yeniden açma aynı etkin şablonu korur. `list_pages` sonucu hemen yansıtır. `save_document_atomic` vuruş değişmese de etkilenen sayfaları ve varsayılanı aynı nesilde kaydeder. Oturumda değişen sayfalar SQLite değerini atlar. Kayıt, kaldırılmış özel değerleri SQLite'tan da temizler. Kayıt hatasında §4.3 geçerlidir.
- **Geri alma.** T-026'ya sayfa başına bir `UndoCommand::SetPageTemplate` komutu eklenir. `apply_template` bunları tek bir `PageEdit` işleminde toplar. Her komut eski ve yeni özel değeri (yokluk dahil), ilk komut varsa varsayılan değişikliğini de taşır. Aynı `actor_id` için `undo_scoped` ve `redo_scoped` birer adım kullanır.

**Kasa.** Çalışma alanında tek kasa vardır. `vault_status` tüm pencerelerin ortak durumunu döndürür. `is_vault_encrypted` kalıcı üyeliği belirtir, kilit açılınca değişmez. `in_vault = true` yalnız açık kasada kabul edilir. Rust her kasa belgesi için ilk yazımdan önce ayrı DEK üretir.

- `create_vault` yalnız `NotCreated` durumunda çalışır. Rust, Spec 05 T-028 §3.2 ve §4 uyarınca `INKV` v1 başlığını oluşturur, kasayı açar ve rastgele 24 bayt kurtarma anahtarını bir kez döndürür. Swift yalnız yerel gösterim için tutar. `unlock_vault` kilitli kasada seçilen yöntemi doğrular. Başarıda `Unlocked` durumuna geçer. Hata durumu değiştirmez.
- Yeni parola en az 8 karakter ve küçük harf, büyük harf, rakam, simge sınıflarından en az ikisini içerir. Rust, Argon2id (65 536 KiB, t=3, p=4) ile KEK türetir. `change_vault_passphrase` mevcut parolayı veya kurtarma anahtarını yeniden doğrular, yeni tuz ve nonce ile yalnız parola üzerinden MEK sarmasını atomik yeniler. Durum, kurtarma sarması, DEK ve içerik değişmez.
- Swift parolayı UTF-8 baytları, diğer sırları ham baytlar olarak iletir. Uygulamanın denetimindeki geçici tamponlar başarı, hata ve iptalde çağrı sonunda, kurtarma çıktısı gösterim kapanınca silinir. Sırlar günlüğe, panoya, buluta veya tercihlere yazılmaz. UniFFI ve Swift'in yönettiği kopyalar için silme garantisi varsayılmaz. **Ham MEK ve DEK Rust'tan çıkmaz.** KEK işlem sonunda, MEK ve açık DEK'ler en geç kilitte `ZeroizeOnDrop` ile silinir.
- `lock_vault` yinelenebilir. Elle kilitleme, arka plana geçiş veya kasanın 300 000 ms kullanılmaması (0 ise hemen) tüm pencerelerde erişimi keser. Süre, kilit açılınca başlar ve kasadaki bir notun içeriğini okuyan veya değiştiren her başarılı işlemle (açma, sayfa okuma, çizim, silme, geri alma, kaydetme) yeniden başlar. `vault_status` ve not listesi süreyi uzatmaz. Süresi dolmuş bir kasayı hiçbir işlem geri açmaz. Kilit yeni işlemleri durdurur, devam eden işlemlerin sonuçlarını gizler, kasadaki belge oturumlarını geçersiz kılar ve çözülmüş önbellekleri temizler. Kilit sırasında bekleyen değişiklikler anahtarlar silinmeden önce şifreli kurtarma kaydına alınır. Yazma hatası bildirilir ve kilidi engellemez. Sonraki erişimde kasa ve belge yeniden açılır.

**Kurtarma ve biyometri**

- Kurtarma KEK'i, Spec 05'teki ayrı `recovery_salt` ve aynı Argon2id parametreleriyle türetilir. Sarma ayrı nonce ve `inkforge:vault:recovery:v1` AAD değerini kullanır. Yalnız `recovery_wrapped_mek` ve çözüm için gerekli üstveri saklanır.
- Face ID / Touch ID için Swift, isteğe bağlı 32 bayt rastgele cihaz anahtarını Keychain'de `kSecAttrAccessibleWhenUnlockedThisDeviceOnly` ve `.biometryCurrentSet` ile saklar. Rust bu anahtarla MEK'i ayrı, yalnız cihazda tutulan bir zarfa sarar. Spec 05'teki ham MEK'i Keychain'e verme adımının yerine bu kural geçer. Biyometri değişince parola gerekir.

**Kayıt ve erişim.** Aşağıdaki kurallar kasadaki belgeler için §4.3 ve §5.1–5.3'ü tamamlar.

- Şablon tek başına `minReader` artırmaz. Şifreli paket ilk nesilden itibaren `encryptedVault: true` ve `minReader = max(mevcut gereksinim, VAULT_READER)` taşır. `VAULT_READER = 4` olur; kasayı desteklemeyen her okuyucu bu paketi reddeder. §5.2 kapısı kilit kontrolünden önce çalışır. Eski uygulama güncelleme ister, belgeyi açmaz, onarmaz veya üzerine yazmaz.
- Kilitliyken `open_document`, `list_pages`, `read_page_strokes`, `write_page_strokes`, `apply_template`, `update_title`, geri alma, yineleme ve `save_document_atomic` içerik çözmeden `CryptoAuthFailed` verir. Açıkken de başlık, şablon, `basenote.json`, sayfa, parça, ek, yedek ve kurtarma anlık görüntüsü (`.recovery/`) ilk disk yazımından ve eşitlemeden önce AEAD ile korunur. Geçici dosyalar, SQLite, WAL ve önbellekler düz metin içeremez. Açıkta yalnız gerekli çalışma alanı ve manifest üstverisi ile sarılı anahtar başlıkları kalır.
- Spec 05'teki `NoteDekHeader` paket başlığında bulunur. Rust, `basenote.json` öncesinde belge kimliğine bağlı sarmayı doğrulayıp DEK'i çözer. Parçalar Zstd sonrasında ChaCha20-Poly1305 ile `INKE` zarfına girer. Her şifrelemede taze 96 bit nonce, parçalarda `inkforge:chunk:v1:{doc_id}`, diğer içeriklerde belge ve kayıt türüne bağlı ayrı AAD kullanılır. Doğrulama başarısızsa düz metin okuma veya yazma yoluna dönülmez.
- Kasa kilitliyken `list_documents` sabit bir başlık döndürür. §4.3'ten farklı olarak `update_title` açık kasada gerçek başlığı yalnız şifreli depoda günceller. `save_document_atomic` bu başlığı kullanır ve `DocumentRow.title` yer tutucusunu belgeye yazmaz. QuickLook yalnız genel kilit simgesi gösterir. Gerçek `thumb.webp` ve kalıcı arama dizini oluşturulmaz. Kilitli içerik ve başlık arama sonucu vermez. §4.3'teki klasör kuralı belgeye de uygulanır. Korunan belgeyi veya onu içeren klasörü çöpe taşıma, kasa açıkken de değişiklik yapmadan `InvalidArgument` verir. Eski bir çöp kaydını geri yüklemek kilidi açmaz.

**§7 hata eşlemesi.** Köprü aynı varyantları `ColdCoreError` olarak verir. Hata ayrıntıları sır içermez.

| Durum | `InkCoreError` |
|---|---|
| Geçersiz giriş JSON'u, sürüm, ölçü, hedef, zayıf parola, hatalı anahtar uzunluğu veya geçersiz durum geçişi | `InvalidArgument` |
| `VaultLocked`, yanlış kimlik bilgisi, başarısız biyometri veya AEAD doğrulaması | `CryptoAuthFailed` |
| Diskte bozuk zarf veya çelişen şifreleme işaretleri | `CorruptPackage` |
| Desteklenmeyen okuyucu sürümü | `UnsupportedMinReader` |
| Disk/SQLite hatası, bellek bütçesi aşımı, diğer anahtar türetme hatası | Sırasıyla `StorageIo`, `OomBudgetExceeded`, `CryptoAuthFailed` |

### 4.5. PDF içe aktarma ve erişim (T-029)

Yeni çağrılar §4.2'deki `DocumentSessionApi` ile aynı `DocumentSession` nesnesindedir. Mevcut imzalar ve kayıtlar değişmez. Bu bölüm yalnız normal (şifresiz, `is_vault_encrypted = false`) notlar içindir; kasada PDF notu bu kapsamda sunulmaz.

```rust
#[derive(Debug, Clone, PartialEq)] // uniffi::Record
pub struct PdfPageSpecRecord {
    pub width_pt: f32,       // CropBox + dönüş sonrası görünen genişlik (pt)
    pub height_pt: f32,      // CropBox + dönüş sonrası görünen yükseklik (pt)
    pub rotation_deg: u16,   // 0, 90, 180, 270
}

fn create_document_from_pdf(
    &self,
    title: String,
    folder_id: Option<String>,
    pdf_path: String,
    pages: Vec<PdfPageSpecRecord>,
) -> Result<DocumentMetaRecord, InkCoreError>;

fn document_pdf_path(
    &self,
    doc_id: String,
    pdf_hash: String,
) -> Result<String, InkCoreError>;
```

**Girdi doğrulaması.**

- `title` kırpıldığında boş olamaz; `folder_id` verilirse çalışma alanında bulunmalıdır.
- `pdf_path`, kullanıcının özgün dosyasını değil uygulamanın kendi oluşturduğu geçici kopyayı göstermelidir. Yol boş veya NUL içeremez, sembolik bağ / reparse point veya dizin olamaz, normal dosya olmalıdır. Dosya boyutu `1..=536 870 912` bayt (`512 MiB`) aralığında olmalı ve ilk `1024` bayt içinde `%PDF-` başlığı bulunmalıdır. Rust bu dosyayı değiştirmez ve silmez; geçici kopyanın temizliği çağıran tarafa aittir.
- `pages` en az `1`, en çok `10 000` öğe içerir. Her öğede `width_pt` ve `height_pt` sonlu `f32` olmalı ve `1.0..=14 400.0` punto aralığında kalmalıdır (`0`, negatif, `NaN`, `±Inf` veya sınırı aşan değerler reddedilir). `rotation_deg` yalnızca `0`, `90`, `180` veya `270` olabilir.

**Akışlı kopyalama, paket sırası ve kesinti temizliği.**

1. Rust §4.3'teki gibi benzersiz yeni bir `<doc_id>.lnote` hedefi ayırır ve yazmaya başlamadan önce bu kimliği `meta.sqlite` içindeki özel içe aktarım günlüğüne (`pending_package_imports`) kaydeder.
2. Yeterli disk alanı (`dosya boyutu + üstveri + 50 MiB` tabanı) doğrulandıktan sonra kaynak PDF dosyasının tamamı belleğe alınmadan sabit tamponla (`64 KiB`) `<doc_id>.lnote/pdfs/` içindeki geçici dosyaya akışla kopyalanır. Akış boyunca üst boyut sınırı, `%PDF-` başlığı ve SHA-256 özeti denetlenir; `sync_all` sonrasında atomik olarak `pdfs/<sha256>.pdf` adına taşınır. Aynı paket içinde aynı özet zaten doğrulanan biçimde varsa yeniden yazılmaz; aynı PDF ile ikinci kez not oluşturulduğunda ayrı bir `doc_id` ve bağımsız `.lnote` paketi oluşur.
3. Her sayfa `i` için `PdfPagePointer { pdf_hash, page_index: i }`, boş `layer-1` ve `template_override = None` ile 1. nesil `pages/p<id>.v1.lpage`, `basenote.v1.json` ve atomik `manifest.lnm` (`minReader = 2`, `pdfCount = 1`) yazılır.
4. Paket diske oturduktan sonra tek bir `BEGIN IMMEDIATE` SQLite işleminde `documents` satırı, tüm `pages` satırları (`pdf_hash`, `pdf_page_index` dahil) yazılır ve `pending_package_imports` kaydı kaldırılır. Oturum açılır ve `DocumentMetaRecord` döndürülür.
5. Yayımlamadan (4. adım) önceki hatada yalnız bu içe aktarımın henüz yayımlanmamış paketi silinir; günlük kaydı ancak paket gerçekten kalktıktan sonra temizlenir. Ani kesintiden sonraki açılışta Rust bekleyen kayıtları süreçler arası özel kilit altında yeniden okur. Kilit alınamazsa (içe aktarım sürüyorsa) hiçbir şey yapmaz. Manifesti, temel notu, sayfaları ve PDF özeti doğrulanan paket silinmez, yarım kalan 4. adım tamamlanır ve not görünür olur. Yalnız `pdfs/` içeren, yani üstverisi hiç yazılmamış paket kaldırılır. Emin olunamayan her durumda dosyalara dokunulmaz.
   Çağıran, içe aktarımı geçici kopyasını silerek iptal eder; kopyalama bunu en geç 1 MiB içinde fark eder. Yayımlanan not iptalle silinmez.
6. Not kalıcı olarak silindiğinde (`delete_trashed_documents` / `purge_expired_trash`) tüm `.lnote` paketiyle birlikte `pdfs/<sha256>.pdf` de diskten silinir.

**PDF yolunu çözme (`document_pdf_path`).**

- `doc_id` oturumda açık olmalıdır. `pdf_hash` 64 küçük harf onaltılık karakter olmalı ve açık belgenin etkin sayfalarından en az birinin `pdf_pointer` alanında geçmelidir; aksi halde `InvalidArgument` döner.
- Kilitli kasa belgesi §4.4 kurallarına uyar (`CryptoAuthFailed`).
- Rust `<paket>/pdfs/<pdf_hash>.pdf` yolunu sembolik bağ olmaksızın normal dosya olarak açar, boyut sınırını ve akışlı SHA-256 özetini `pdf_hash` ile karşılaştırır. Uzun okuma belge kilidinin dışında yapılır. Aynı açık belgede dosyanın boyutu ve değişiklik zamanı değişmedikçe özet yeniden hesaplanmaz. Eksik dosya, sembolik bağ veya özet uyuşmazlığı `CorruptPackage` verir; doğrulama geçerse dosyanın mutlak yerel yolu döndürülür.

**§7 hata eşlemesi.**

| Durum | `InkCoreError` |
|---|---|
| Boş başlık, eksik klasör, geçersiz/bağ kaynak yolu, boş/`> 512 MiB`/PDF olmayan kaynak, geçersiz sayfa ölçüsü/dönüşü/sayısı, açık olmayan belge, geçersiz veya belgede bulunmayan `pdf_hash` | `InvalidArgument` |
| Paket içindeki `pdfs/<sha256>.pdf` eksik, sembolik bağ veya SHA-256 özeti uyuşmuyor | `CorruptPackage` |
| Disk alanı yetersizliği, dosya sistemi veya SQLite hatası | `StorageIo` |
| Kilitli kasa belgesine erişim | `CryptoAuthFailed` |

### 4.6. Sayfa yönetimi ve kenar boşluğu genişletme (T-021)

Yeni çağrılar §4.2 ve §4.4'teki `DocumentSession` nesnesindedir. Hem normal (`is_vault_encrypted = false`) hem şifreli kasa (`is_vault_encrypted = true`) notlarında çalışır. Mevcut çağrı imzaları korunur; `PageMetaRecord` kaydına `margins: PageMarginsRecord` ve `UndoSummaryRecord` kaydına `affected_page_ids: Vec<String>` alanı eklenir.

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)] // uniffi::Enum
pub enum PageInsertPosition {
    Before,
    After,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)] // uniffi::Enum
pub enum MarginTemplateKind {
    Plain,
    Ruled,
    Grid,
    Dot,
}

#[derive(Debug, Clone, PartialEq)] // uniffi::Record
pub struct PageMarginsRecord {
    pub left_pt: f32,
    pub right_pt: f32,
    pub top_pt: f32,
    pub bottom_pt: f32,
    pub template_kind: MarginTemplateKind,
    pub paper_rgba: u32,     // 0xRRGGBBAA
    pub line_rgba: u32,      // 0xRRGGBBAA
}

// PageMetaRecord ek alanı:   pub margins: PageMarginsRecord
// UndoSummaryRecord ek alanı: pub affected_page_ids: Vec<String>

fn insert_page(
    &self,
    doc_id: String,
    anchor_page_id: String,
    position: PageInsertPosition,
    template_spec_json: Option<String>,
    actor_id: String,
) -> Result<Vec<PageMetaRecord>, InkCoreError>;

fn duplicate_page(
    &self,
    doc_id: String,
    source_page_id: String,
    actor_id: String,
) -> Result<Vec<PageMetaRecord>, InkCoreError>;

fn delete_pages(
    &self,
    doc_id: String,
    page_ids: Vec<String>,
    actor_id: String,
) -> Result<Vec<PageMetaRecord>, InkCoreError>;

fn move_page(
    &self,
    doc_id: String,
    page_id: String,
    target_index: u32,
    actor_id: String,
) -> Result<Vec<PageMetaRecord>, InkCoreError>;

fn set_page_margins(
    &self,
    doc_id: String,
    page_id: String,
    scope: TemplateApplyScope,
    margins: PageMarginsRecord,
    actor_id: String,
) -> Result<Vec<PageMetaRecord>, InkCoreError>;
```

**İşlemler ve sınırlar.**

- **Ortak doğrulama:** `doc_id` oturumda açık olmalı, `actor_id` kırpıldığında boş olmamalıdır. Bir belgede en az `1`, en çok `10 000` sayfa bulunabilir (`MAX_DOCUMENT_PAGES = 10_000`); bu tavanı aşan ekleme veya çoğaltma `InvalidArgument` verir. Başarılı her çağrı güncel sayfa listesini (`Vec<PageMetaRecord>`) yeni sırayla döndürür ve `list_pages` sonucu değişikliği hemen yansıtır.
- **Sayfa ekleme (`insert_page`):** `anchor_page_id` etkin bir sayfa olmalıdır. Yeni sayfa `Before` veya `After` konumuna tek `LexoRank` ara anahtarıyla yerleşir. `template_spec_json = Some(json)` verilirse §4.4 `PaperTemplateSpec` doğrulamasından geçirilir, boyutu `paper_size.dimensions_pt(orientation)` (`1.0..=14 400.0` pt) olur, özel şablon olarak kaydedilir ve `pdf_pointer = None` olur. `template_spec_json = None` iken dayanak normal kâğıt sayfasıysa aynı `(width_pt, height_pt, rotation_deg)` ve aynı etkin kâğıt şablonunu (özel şablonu varsa onu, yoksa belge varsayılanını devralacak biçimde `template_override = None`) alır; dayanak PDF sayfasıysa aynı `(width_pt, height_pt)` boyutunda, `rotation_deg = 0`, `pdf_pointer = None` ve belge varsayılanını devralan normal kâğıt sayfası oluşur. Yeni sayfa tek boş `layer-1`, sıfır kenar boşluğu ve `ocr_dirty = false` ile başlar.
- **Sayfa çoğaltma (`duplicate_page`):** `source_page_id` sayfasının hemen arkasına bir kopya ekler. Boyut, dönüş, kâğıt şablonu, kenar boşlukları ve katman ağacı korunur. Kaynak PDF sayfasıysa aynı `PdfPagePointer { pdf_hash, page_index }` paylaşılır; `pdfs/<sha256>.pdf` kopyalanmaz (`+0 B`). Kaynak sayfanın tüm mürekkebi (oturumda kaydedilmemiş vuruşlar varsa onlar, yoksa diskteki parçalar) kopyalanır ve her vuruşa kaynakla ve birbirleriyle çakışmayan yeni 128 bit vuruş kimliği (`stroke_id_lo`, `stroke_id_hi`) atanır; §4.3 sayfa bellek tavanı (`256 MiB`) korunur. Kopyada mürekkep veya PDF varsa `ocr_dirty = true`, boşsa `false` olur.
- **Sayfa silme (`delete_pages`):** Tek çağrıda bir veya daha fazla sayfa kimliği alır. Boş liste, yinelenen kimlik, belgeye ait olmayan kimlik veya belgedeki tüm kalan sayfaları silme girişimi (son sayfa silinemez) değişiklik yapmadan `InvalidArgument` verir. Silinen sayfanın kaydedilmemiş vuruşları (`pending_strokes`) oturumun bekleyen vuruş haritasından çıkarılıp ilgili `UndoCommand::DeletePage` anlık görüntüsünde sıkıştırılmış olarak saklanır; kayıtta diske yazılmaz, ancak geri alındığında eksiksiz geri döner. Silinen sayfaya kayıt öncesi `read_page_strokes` veya `write_page_strokes` çağrısı `InvalidArgument` verir.
- **Sayfa taşıma (`move_page`):** `page_id` etkin sayfa olmalı ve `target_index < page_count` koşulunu sağlamalıdır. Sayfa zaten `target_index` konumundaysa işlem yapılmaz, geri alma adımı eklenmez ve mevcut sayfa listesi döner. Yeni sıra anahtarı komşular arasında $O(1)$ hesaplanır; yalnızca `LEXO_MAX_LEN = 32` eşiği dolduğunda sıra anahtarları yeniden dengelenir. Taşıma hiçbir `.lpage` dosyasını yeniden yazmaz.
- **Sayfa kenar boşluğu genişletme (`set_page_margins` — `ExtendPage`):** Her kenar (`left_pt`, `right_pt`, `top_pt`, `bottom_pt`) sonlu `f32` olmalı ve `0.0..=4 096.0` pt aralığında kalmalıdır. Etkilenen her hedef sayfa için toplam genişletilmiş boyutlar `width_pt + left_pt + right_pt <= 16 384.0` pt ve `height_pt + top_pt + bottom_pt <= 16 384.0` pt sınırını aşamaz; tek bir sayfa bile sınırı aşarsa tüm çağrı değişiklik yapmadan `InvalidArgument` verir. `TemplateApplyScope::CurrentPage` yalnız `page_id` sayfasına, `TemplateApplyScope::AllPages` PDF sayfaları dâhil belgedeki tüm sayfalara uygulanır. Tüm kenarlar `0.0` olduğunda marj sıfırlanır ve `expand_margin_style` paketten kaldırılır (okumada varsayılan `Ruled`, `0xFFFF_FFFF`, `0xDCE1_E8FF` döner). **Sayfanın `(0, 0)` başlangıç noktası, `width_pt`, `height_pt` ve mevcut vuruş koordinatları asla değişmez**; genişletilmiş alan `[-left_pt, width_pt + right_pt] × [-top_pt, height_pt + bottom_pt]` aralığıdır.

**Birleşik geri alma ve ileri alma (`undo_scoped` / `redo_scoped`).**

- `apply_template` ile beş sayfa çağrısı aynı `actor_id` bazlı oturum geçmişinde (`UndoEngine`, `TransactionLabel::PageEdit`) birleşir; her çağrı (boş `move_page` hariç) tek geri alma adımıdır. Böylece Swift mürekkep, kâğıt şablonu ve sayfa adımlarını aynı kronolojik sırada yürütebilir.
- Kullanılan komutlar: `SetPageTemplate`, `AddPage` (`insert_page`, `duplicate_page`), `DeletePage` (`delete_pages` içindeki tüm sayfalar tek işlemde), `ReorderPage` (`move_page` ve olası LexoRank dengelemesi), `SetPageMargins` (`set_page_margins`).
- `UndoSummaryRecord`: Adım uygulandıysa `last_action_tag` değeri `"SetPageTemplate"`, `"AddPage"`, `"DeletePage"`, `"ReorderPage"` veya `"SetPageMargins"`, adım yoksa `None` olur; `affected_page_ids` değişen, eklenen, silinen, geri getirilen veya taşınan sayfa kimliklerini yinelenmeden döndürür. Swift bu listeden hangi sayfaları güncelleyeceğini bilir; `DeletePage` geri alımında ve `AddPage` ileri alımında ilgili sayfaların mürekkebini `read_page_strokes` ile yeniden yükler.
- Silinen sayfanın geri alınması, kayıt öncesi silinen veya kaydedilmemiş vuruşu bulunan sayfaları `PayloadArena` anlık görüntüsünden, kayıtlı vuruşu bulunan sayfaları ise diskte korunan değişmez `chunks/<sha256>.zst` parçalarından ve `PdfPagePointer` bağlantısından eksiksiz geri getirir.

**Kalıcılık sırası, çöp toplama, ikinci pencere, kasa, kurtarma, arama/OCR ve `minReader`.**

- **Paket ve veritabanı sırası (§4.3):** Sayfa çağrıları ile `undo_scoped`/`redo_scoped` değişiklikleri oturumda hazırlar. `save_document_atomic` önce `.lnote` paketini (`LnotePackager::save_dirty_pages` veya `SealedPackage::save`: yalnız kirli sayfalar + yeni parçalar + `basenote.v{gen}.json` + atomik `manifest.lnm`), ardından tek `BEGIN IMMEDIATE` SQLite işleminde `pages` ve `documents.page_count` kayıtlarını günceller. Yalnız yeni/değişen sayfalar `.lpage` yazar; `move_page` sıfır, `insert_page` tek `.lpage` yazar. Paket ile veritabanı arasında kesinti olursa sonraki `open_document` (veya yeniden denenen kayıt) paketi yetkili kaynak kabul edip `page_order`, `order_key`, sayaçlar ve silinen satırları veritabanıyla uzlaştırır. `discard_pending_changes` kaydedilmemiş tüm vuruş, şablon ve sayfa değişikliklerini son kayıtlı nesle geri alır ve sayfa geçmişini temizler.
- **Silinen sayfa dosyaları ve çöp toplama (GC):** `save_document_atomic` silinen sayfayı etkin `basenote.page_order` ve SQLite'tan çıkarır; ancak değişmez `chunks/<sha256>.zst` ve `pdfs/<sha256>.pdf` dosyalarını silmez. Bu dosyalar geri alma geçmişi veya kurtarma kopyaları için gerekebildiği sürece pakette kalır; artık gerekmediğinde mevcut çöp toplayıcı (`LnotePackager::gc_unreferenced_blobs` / `SealedPackage::gc`) tarafından temizlenir.
- **İkinci pencere (çoklu oturum):** Aynı belgeyi açan iki `DocumentSession` penceresi §4.3'teki `active_generation` iyimser eşzamanlılık kuralına uyar. İlk pencere sayfa değişikliğini kaydedip nesli artırdığında, eski nesli tutan ikinci pencerenin `save_document_atomic` (veya bekleyen değişikliği varken `open_document`) çağrısı `SyncConflict { doc_id, remote_etag }` verir; ikinci pencere birinci pencerenin sayfa değişikliklerini ezemez.
- **Şifreli kasa (Vault):** Beş çağrının tamamı açık kasadaki notlarda tam AEAD şifrelemesiyle çalışır; kasa kilitliyken `CryptoAuthFailed` döner. Başarılı her çağrı §4.4'teki boşta kilit süresini yeniler. Çoğaltılan parçalar ve yeni `.lpage` dosyaları taze 96 bit nonce ve belge AAD'si ile şifrelenir; SQLite'a düz metin şablon veya başlık yazılmaz.
- **Kurtarma kopyaları (`.recovery/`):** Kasa kilitlendiğinde (elle veya süre aşımında) bekleyen sayfa ekleme, çoğaltma, silme, taşıma ve kenar boşluğu değişiklikleri anahtarlar silinmeden önce şifreli kurtarma anlık görüntüsüne (`page_order` dâhil) alınır. Normal notlarda kayıt sonrası doğrulama başarısız olursa §4.3 uyarınca güncel `page_order` ve kirli sayfalar `.recovery/` yedeğine yazılır.
- **Arama dizini (`ocr_fts5`, `spatial_regions`) ve OCR satırları:** `delete_pages` kaydında ve kesinti uzlaştırmasında silinen sayfaların `pages`, `ocr_fts5`, `spatial_regions`, `spatial_region_meta` ve `bookmarks` satırları aynı SQLite işleminde temizlenir. `insert_page` yeni sayfayı `ocr_dirty = false`, `duplicate_page` mürekkep veya PDF içeriyorsa `ocr_dirty = true` olarak işaretler; `delete_pages` geri alındığında mürekkep/PDF içeren sayfa yeniden dizinlenmek üzere `ocr_dirty = true` olur (kasa notları §4.4 gereği asla `ocr_fts5`'e yazılmaz). `move_page` ve `set_page_margins` koordinat ve metin değiştirmediğinden mevcut arama/OCR kayıtlarını korur.
- **Eski uygulama sürümleri (`minReader`):** Çoklu sayfa düzeni ve `expandMarginsPt` alanı `minReader = 2`'den beri temel şemadadır; `expandMarginStyle` ise `PageRecord` üzerinde geriye dönük opsiyonel JSON alanıdır. Bu nedenle sayfa yönetimi ve kenar boşluğu genişletme tek başına `minReader` değerini artırmaz; mevcut `minReader` tabanı (`3` INKB v2, `4` kasa) asla düşürülmez. Eski okuyucular notu ve negatif marj koordinatlarındaki mürekkebi güvenle açar, bilmedikleri `expandMarginStyle` alanını yoksayarak varsayılan kenar stiline düşer.

**§7 hata eşlemesi.**

| Durum | `InkCoreError` |
|---|---|
| Açık olmayan belge, boş `actor_id`, geçersiz/eksik/yinelenen `page_id`, boş silme listesi, son sayfayı silme girişimi, `target_index >= page_count`, `10 000` sayfa tavanı aşımı, geçersiz şablon JSON'u, sonlu olmayan/negatif/`> 4 096` pt marj veya `> 16 384` pt toplam boyut | `InvalidArgument` |
| Kilitli kasa belgesine erişim veya AEAD doğrulama hatası | `CryptoAuthFailed` |
| Başka oturumun nesli ilerletmiş olması (ikinci pencere çakışması) | `SyncConflict` |
| Çoğaltmada sayfa bellek tavanının (`256 MiB`) veya tek işlem undo bütçesinin aşılması | `OomBudgetExceeded` |
| Bozuk paket/parça, eksik PDF/parça veya kimlik tutarsızlığı | `CorruptPackage` |
| Disk alanı yetersizliği, dosya sistemi veya SQLite hatası | `StorageIo` |

---

## 5. `.lnote` `packageV2` Belge Konteyneri & Binary Stroke Codec Şeması

### 5.1. Dizin Konteyneri Düzeni
Yerel çalışma kopyası (ve paylaşımda Zstd/ZIP dış zarfı) atomik, ileri-uyumlu ve içerik-adreslidir:

```text
<document_uuid>.lnote/
├── manifest.lnm              # İleri uyumluluk kapısı (minReader, formatVersion, sayaçlar)
├── basenote.json             # Hafif üstveri (strokeCountBeforeSaving, kapak, klasör, yer imleri)
├── thumb.webp                # O(1) QuickLook kapağı (480x640, ~20-30 KB; sayfa/PDF açmadan okunur!)
├── doc.sqlite                # Yerel WAL + append-only StrokeOp + FTS5 + FSRS-5
├── pages/
│   └── <page_ulid>.lpage     # Sayfa düzeni, katman ağacı, PdfPagePointer, aktif chunk referansları
├── chunks/
│   └── <sha256>.zst          # Değişmez (immutable) Zstd sıkıştırılmış vuruş/CRDT parçaları
├── pdfs/
│   └── <sha256>.pdf          # Tekilleştirilmiş PDF kaynağı (sayfa çoğaltmada 0 kopya!)
└── audio/
    └── <track_ulid>_000.opus # 15 dakikalık (900 s) kesinti-dayanıklı ses segmentleri
```

### 5.2. `manifest.lnm` JSON Sözleşmesi (`minReader` Kapısı — `crates/ink-doc/src/lib.rs`)
`PackageManifest` (takma ad: `LnoteManifest`) kesinlikle `#[serde(rename_all = "camelCase")]` ile serileşir. `schemaChecksum` alanı **opsiyoneldir** (`#[serde(default, skip_serializing_if = "Option::is_none")]`): yoksa JSON'da atlanır, varsa okuyucu tarafından doğrulanır.

```json
{
  "format": "lnote-packageV2",
  "formatVersion": 2,
  "minReader": 2,
  "writerVersion": "inkforge-0.1.0",
  "documentId": "01JFX9Q8A2K7M4P3R6V8W0Y2Z4",
  "writtenAt": "2026-12-05T13:00:00Z",
  "pageCount": 12,
  "pdfCount": 1,
  "audioCount": 0,
  "encryptedVault": false
}
```
*(Opsiyonel alanlar: `"schemaChecksum": "<64-hex-sha256>"` ve `"activeGeneration": 1` — her ikisi de `#[serde(default, skip_serializing_if = "Option::is_none")]` ile opsiyoneldir; mevcutsa yazım bütünlüğü ve `T-024` atomik nesil protokolü tarafından doğrulanır.)*

> **Zorunlu Kapı Kuralı:** Okuyucu sürümü `CURRENT_READER_VERSION < manifest.minReader` ise belgeyi **ASLA** açıp üzerine yazmaz; `InkCoreError::UnsupportedMinReader` döndürerek kullanıcıyı uygulama güncellemesine yönlendirir.

### 5.3. `basenote.json` & `PdfPagePointer` Sözleşmesi
> **Kanonik JSON Alan Adı Kuralı (`crates/ink-contracts/src/lib.rs` ile Bit-Birebir):** `PdfPagePointer`, `crates/ink-contracts/src/lib.rs` içinde tanımlıdır ve **`snake_case`** olarak serileşir (`{"pdf_hash": "<64-hex>", "page_index": 0}`). `ink-doc` ve tüm okuyucu/yazıcılar bu tipi yeniden tanımlamadan doğrudan `ink_contracts::PdfPagePointer` üzerinden kullanır.

```rust
// Kanonik kaynak: crates/ink-contracts/src/lib.rs (snake_case JSON!)
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct PdfPagePointer {
    /// pdfs/<pdf_hash>.pdf içindeki 64-karakter küçük harf SHA-256 özeti.
    pub pdf_hash: String,
    /// 0-tabanlı PDF sayfa indeksi.
    pub page_index: u32,
}
```
Kanonik `PdfPagePointer` JSON örneği:
```json
{
  "pdf_hash": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
  "page_index": 0
}
```

```rust
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BaseNoteMeta {
    pub document_id: String,
    pub title: String,
    pub folder_id: Option<String>,
    pub order_key: String,
    pub cover_id: Option<String>,
    pub tags: Vec<String>,
    /// Yazım öncesi doğrulama bekçisi: disk okuma sonrası vuruş sayısı eşleşmezse kayıt iptal/kurtarma tetiklenir!
    pub stroke_count_before_saving: u64,
    pub page_order: Vec<String>,      // ULID listesi (LexoRank ile tutarlı)
    pub updated_hlc: HlcTimestamp,
}
```

### 5.4. Kompakt Binary Stroke Codec (`INKS` v1 ve `INKB` v1/v2 — `crates/ink-doc/src/codec/`)
Vektör kalemlerde (genişlik zaten `width` içinde pişirilmiş olduğu için) `force`, `altitude`, `azimuth`, `roll` kanallarını atlayarak **`%40–50` disk ve senkronizasyon tasarrufu** sağlar. Tüm okuyucu ve yazıcılar aşağıdaki tek kanonik bayt-ofset düzenine uyar (`T-025` / Spec 05 ile %100 bit-birebir):

#### A. Tekil Vuruş Akışı (`INKS` v1 — `StrokeOpKind::Add::codec_points_zst` ve `encode_stroke_points_inks`)

| Ofset | Boyut / Kodlama | Alan | Açıklama / Kural |
|---|---|---|---|
| `0..4` | `4 B` | `magic` | Sabit `b"INKS"` (`49 4E 4B 53`) |
| `4` | `1 B` | `codec_version` | `0x01` (v1; bilinmeyen sürüm -> `UnsupportedVersion`) |
| `5` | `1 B` (`u8`) | `channel_mask` | `bit0=WIDTH`, `bit1=FORCE`, `bit2=TILT_AZIMUTH`, `bit3=ROLL`, `bit4=OPACITY`, `bit5=AUDIO_OFFSET` (`bits 6..7 = 0` zorunlu; aksi halde `InvalidChannelMask`) |
| `6..` | `LEB128 varint (u32)` | `point_count` | 3B RDP sonrası nokta sayısı (`<= 262_144`; `0` ise sütun bloğu atlanır) |
| Devamı | `ZigZag varint` (`0.01 pt`) | `x_deltas`, `y_deltas` | SoA sütunları (`point_count > 0`): `i=0` mutlak `i32`, `i=1` 1. fark, `i>=2` 2. derece doğrusal tahmin (`q[i] - (2*q[i-1] - q[i-2])`) |
| Devamı | `ZigZag varint` (`0.01 pt`) | `width_deltas` | Yalnızca `channel_mask & bit0 != 0` ise 1. derece delta |
| Devamı | `LEB128 varint (u32)` | `dt_micros` | Yalnızca `channel_mask & bit5 != 0` ise göreli mikrosaniye (ses senkronu) |
| Devamı | Bit sırasına göre (`bit1..bit4`) | `optional_channels` | Yalnızca ilgili bit açıksa: `FORCE` (`u16` delta), `TILT_AZIMUTH`, `ROLL`, `OPACITY` (`u8` delta) |

- **Sabit Altın İkili Vektör (1 Nokta: `x=1.00, y=2.00, w=0.50, dt=0`, `channel_mask = WIDTH | AUDIO_OFFSET = 0x21`):**
  `49 4E 4B 53 01 21 01 C8 01 90 03 64 00`

#### B. Katman başına çoklu vuruş zarfı (`INKB` v1 ve v2)

T-043 yazıcısı yeni ve değişen vuruş parçalarını **v2** yazar. Okuyucu **v1 ve v2** kabul eder. Değişmeyen v1 parçaları yerinde kalabilir. `INKS` v1, v1 bayt düzeni ve mevcut altın test vektörleri değişmez.

| Ofset | Boyut / Kodlama | Alan | Açıklama / Kural |
|---|---|---|---|
| `0..4` | `4 B` | `magic` | Sabit `b"INKB"` (`49 4E 4B 42`) |
| `4` | `1 B` | `batch_version` | `0x01` (v1) veya `0x02` (v2). Diğer değerler `UnsupportedVersion` verir. |
| `5` | `1 B` | `reserved` | `0x00` zorunlu (sıfır değilse `UnsupportedVersion`) |
| `6..10` | `4 B` (`u32` LE) | `stroke_count` | Vuruş sayısı (`<= 250_000` OOM DoS sınırı) |
| `10..` | `stroke_count` adet kayıt | Vuruş girdileri | Aşağıdaki alanlar sırayla, dolgu olmadan yazılır. Her girdi aynı `batch_version` değerine uyar. |
| Dış Zarf | **Zstd (seviye 3)** | `chunks/<sha256>.zst` | `content_checksum = true` (xxHash64 çerçeve doğrulaması + chunk SHA-256), azami açılmış boyut tavanı `64 MiB` |

| Sıra | Alan | Kodlama |
|---|---|---|
| 1 | `id` | 16 B, §2.6 big-endian `hi` ardından `lo` |
| 2 | `brush`, `shape_flags` | 1 B + 1 B |
| 3 | `color_rgba8` | 4 B LE, önceden alfa ile çarpılmış RGBA8 |
| 4 | `base_width_c01` | `varint u32`, 0,01 pt biriminde |
| 5 | `created_at_ms`, `author_replica` | `ZigZag varint i64` ardından `varint u64` |
| 6 | `brush_blob` | **Yalnız v2**, tam 49 B, §5.5 v1. Uzunluk öneki yoktur. V1 doğrudan 7. alana geçer. |
| 7 | `inks_len`, `inks` | `varint u32` ardından tam `inks_len` bayt ham `INKS` v1. Uzunluk yalnız nokta akışını kapsar. |

**Fırçanın okunması ve doğrulanması**

- **V2** için `decode_brush_blob` ile çözülen `BrushConfigC` tam fırçayı verir. Yazıcı `brush`, `color_rgba8` ve `base_width_c01` değerlerini sırasıyla `brush_kind`, `rgba_packed` ve `quantize_width(base_width)` üzerinden üretir. Okuyucu ilk iki değeri birebir, genişliği aynı nicemleme ile karşılaştırır. Fırça değerleri sonlu ve geçerli olmalı, temel genişlik `0..=512` pt aralığında kalmalıdır. Çelişki varsa veya blob eksik ya da geçersizse okuyucu tüm parçayı `CorruptPackage` ile reddeder. V1 varsayılanlarına geçilmez. Tutarsız yazma girdisi `InvalidArgument` ile reddedilir.
- **V1** için köprü `BrushKind::from_c_brush_kind(brush)` ile `ink_brushes` ailesini seçer. `BrushDescriptor::preset(kind).to_brush_config_c()` sonucunda `rgba_packed` alanını `color_rgba8`, `base_width` alanını `dequantize_width(base_width_c01)` ile değiştirir ve §5.5 ile kodlar. Eski kayıtta bulunmayan ayarlar bu aile varsayılanlarından gelir. Bilinmeyen tür ve lazer diskte `CorruptPackage` verir.
- **Noktalar** her iki sürümde `ChannelMask::for_brush` ile kodlanır. Yeniden açılışta nokta sırası, sayısı ve `dt_micros` korunur. Konum ve genişlik 0,01 pt, saklanan basınç `u16` hassasiyetindedir. Saklanmayan basınç ve eğim bileşenleri sıfırdır. §4.3'teki opaklık kuralı geçerlidir.
- **Paket kapısı** ilk v2 parçasıyla aynı atomik manifest geçişinde `minReader` değerini 3'e yükseltir. `format = "lnote-packageV2"` ve `formatVersion = 2` kalır. T-043 okuyucusu seviye 3'ü destekler. Yalnız v1 içeren eski paketler mevcut kapılarıyla okunur. Sonraki kayıt, yalnız üstveri güncellemesi ve kurtarma kapıyı düşüremez. Seviye 2 okuyucusu §5.2 uyarınca v2 içeren paketi `UnsupportedMinReader` ile reddeder.
- **Parça deposu** özetini ham `INKB` baytlarından hesaplar. `save_dirty_pages` ham veriyi alır ve parça deposu Zstd çerçevesini bir kez uygular. `encode_strokes_zstd` çıktısı yeniden sıkıştırılmaz. Okumada boyut, özet, sürüm, adet ve uzunluk denetimleri iki sürüm için de geçerlidir.

### 5.5. Kanonik `brush_blob` v1 İkili Formatı (`49 B` — `crates/ink-contracts/src/lib.rs`)
CRDT `StrokeOpKind::Add` ve `.lnote` depolama katmanında taşınan `brush_blob: Vec<u8>` kesinlikle aşağıdaki **49 baytlık** deterministik little-endian şemaya uyar (`encode_brush_blob` / `decode_brush_blob`):

| Ofset | Boyut | Alan | Kodlama |
|---|---|---|---|
| `0` | `1 B` | `version` | `0x01` (`BRUSH_BLOB_VERSION`) |
| `1..5` | `4 B` | `brush_kind`, `width_source`, `nib_rule`, `rotation_mode` | `4 × u8` |
| `5..33` | `28 B` | `base_width`, `min_width_mul`, `max_width_mul`, `nib_angle_rad`, `nib_thin`, `streamline`, `opacity` | `7 × f32` (IEEE-754 LE) |
| `33..37` | `4 B` | `rgba_packed` | `u32` LE (`0xAA_BB_GG_RR` premultiplied RGBA8) |
| `37..45` | `8 B` | `stamp_spacing` (`f32` LE), `flags` (`u32` LE) | LE |
| `45..49` | `4 B` | `reserved` | `0x0000_0000` (sıfır değilse `InvalidArgument`) |

---

## 6. CRDT & Canlı İşbirliği Sözleşmeleri (`crates/ink-crdt/`, `crates/ink-sync/`)

CollaNote'un işbirliği modunda Undo/Redo'yu kapatma kısıtını aşmak için tüm belge mutasyonları deterministik **HLC + OR-Set CRDT** işlemleriyle temsil edilir:

```rust
/// Hibrit Mantıksal Saat (Hybrid Logical Clock) — toplam sıralama (Ord) garantili.
/// `replica_id`: fiziksel cihaz/oturum benzersiz eşitlik bozucu kimliği (`OpId.actor_id` ile karıştırılmaz).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
pub struct HlcTimestamp {
    /// Fiziksel saat (Unix milisaniye, monotonik olarak ileri taşınır).
    pub wall_ms: u64,
    /// Aynı milisaniyedeki nedensel sayaç (taşmada checked_add -> InkCoreError::CrdtMergeError).
    pub logical: u16,
    /// Deterministik eşitlik bozucu cihaz/oturum kimliği (hashlenmiş u64).
    pub replica_id: u64,
}

/// Her atomik CRDT işleminin küresel benzersiz kimliği.
/// `actor_id`: kullanıcı/yazar kimliği — `ScopedUndoManager` aynı kullanıcının çoklu cihazdaki
/// işlemlerini kapsar ve işbirlikçilerin vuruşlarına dokunmaz.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
pub struct OpId {
    pub timestamp: HlcTimestamp,
    pub actor_id: u64,
    pub seq: u64,
}

/// 2x3 afin dönüşüm matrisi (kement taşıma/ölçekleme/döndürme).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Affine2D {
    pub a: f32, pub b: f32, pub c: f32,
    pub d: f32, pub tx: f32, pub ty: f32,
}

/// OR-Set + LWW-Map uyumlu vuruş ve katman CRDT işlem türleri.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum StrokeOpKind {
    /// Yeni vuruş ekler (OR-Set add tag = OpId).
    Add {
        page_id: String,
        layer_id: u32,
        stroke_id: [u8; 16],
        brush_blob: Vec<u8>,
        codec_points_zst: Vec<u8>,
        audio_track_id: Option<String>,
        audio_offset_ms: Option<u64>,
    },
    /// Mevcut vuruşu mantıksal olarak siler (OR-Set observed tags -> tombstone).
    Tombstone {
        page_id: String,
        stroke_id: [u8; 16],
        observed_add_ops: Vec<OpId>,
    },
    /// i_overlay poligon silgi bölmesi: eski vuruşu tombstone'layıp yeni alt-vuruşları atomik ekler.
    SplitByEraser {
        page_id: String,
        removed_stroke_id: [u8; 16],
        observed_add_ops: Vec<OpId>,
        replacement_strokes: Vec<([u8; 16], Vec<u8>)>,
    },
    /// Kement dönüşümü (komütatif değil -> HLC LWW veya kompozisyon zinciri).
    Transform {
        page_id: String,
        stroke_ids: Vec<[u8; 16]>,
        matrix: Affine2D,
    },
    /// Renk / opaklık / katman değişikliği (LWW per-field).
    Restyle {
        page_id: String,
        stroke_ids: Vec<[u8; 16]>,
        new_rgba: Option<u32>,
        new_layer_id: Option<u32>,
    },
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StrokeOp {
    pub op_id: OpId,
    /// Kullanıcı-kapsamlı Undo/Redo (ScopedUndoManager) için tersine çevrilen işlem referansı.
    pub reverses_op: Option<OpId>,
    /// İşlem grubu (ör. tek silgi süpürmesi = tek Undo adımı).
    pub tx_group_id: Option<u64>,
    pub kind: StrokeOpKind,
}
```

### Canlı İşbirliği WebSocket Çerçeve Öneki Sözleşmesi
- `0x01` (**Ephemeral / Geçici Kanal — 30 Hz**): Canlı çizim önizlemesi, imleç koordinatı, lazer işaretçi. CRDT günlüğüne ve diske **ASLA** yazılmaz.
- `0x02` (**Durable / Kalıcı CRDT Kanalı**): Kalem kalkışında üretilen `StrokeOp` ikili paketi (Zstd/postcard, `~150–400 B`). Kopma dönüşünde yalnızca eksik `VersionVector` deltaları çekilir.
- `0x03` (**Snapshot / Bootstrap Kanalı**): Geç katılan istemci için en güncel içerik-adresli parça listesi + `VersionVector`.

---

## 7. Merkezi Hata Sözleşmeleri (`InkCoreError`)

```rust
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)] // uniffi::Error
pub enum InkCoreError {
    #[error("Storage I/O failure: {detail}")]
    StorageIo { detail: String },

    #[error("Corrupt .lnote package or chunk checksum mismatch: {detail}")]
    CorruptPackage { detail: String },

    #[error("Document requires newer reader version {required} (current: {current})")]
    UnsupportedMinReader { required: u32, current: u32 },

    #[error("Save integrity guard failed: expected {expected_strokes} strokes, found {actual_strokes}")]
    IntegrityMismatch { expected_strokes: u64, actual_strokes: u64 },

    #[error("Vault authentication or AEAD decryption failed")]
    CryptoAuthFailed,

    #[error("CRDT causal merge failed: {detail}")]
    CrdtMergeError { detail: String },

    #[error("Irreducible cloud sync conflict on document {doc_id} (etag: {remote_etag})")]
    SyncConflict { doc_id: String, remote_etag: String },

    #[error("Memory budget exceeded: requested {requested_bytes} B > ceiling {ceiling_bytes} B")]
    OomBudgetExceeded { requested_bytes: u64, ceiling_bytes: u64 },

    #[error("Invalid argument: {detail}")]
    InvalidArgument { detail: String },
}
```

---

## 8. Soğuk Yol UI/UX, Kalem Kutusu, Araç Çubuğu, Silgi, Palet ve Görünüm Yapılandırma Sözleşmeleri

> **Kapsam & Sahiplik:** Bu bölüm, [`docs/specs/09_ui_ux_design_system.md`](./specs/09_ui_ux_design_system.md) belirtimindeki tüm UI/UX durumlarının **Dev A (İmran — Editör & HUD UI)** ile **Dev B (Süleyman — `meta.sqlite` Kalıcılık & Ayarlar UI)** arasında sıfır uyuşmazlıkla paylaşılması için kanonik **Soğuk Yol JSON / SQLite / UniFFI** şemalarını tanımlar. Bu yapılar **ASLA** 240 Hz sıcak yoldan (`hot_path.rs`) geçirilmez; yalnızca kullanıcı arayüzü yapılandırma değişikliklerinde ve uygulama açılış hidrasyonunda arka plan kuyruğu üzerinden okunur/yazılır.

### 8.1. Araç Çubuğu ve Yerleşim Sözleşmesi (`ToolbarLayoutConfig`)

```rust
/// Araç çubuğu, kalem kutusu kenetlenme ve yan panel yerleşim yapılandırması (JSON / SQLite / UniFFI).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ToolbarLayoutConfig {
    pub schema_version: u16,                     // Varsayılan: 1
    pub style: String,                           // "floating" | "topSticky"
    pub pen_case_dock_edge: String,              // "top" | "bottom" | "leading" | "trailing"
    pub pen_case_collapsed: bool,                // true -> ~54pt yüzer balon
    pub floating_quick_extension_expanded: bool, // Yüzer modda 3 kalınlık + 5 renk mini uzantısı
    pub leading_tool_ids: Vec<String>,           // TopSticky sol blok görünür araç kimlikleri
    pub trailing_tool_ids: Vec<String>,          // TopSticky sağ blok görünür araç kimlikleri
    pub hidden_tool_ids: Vec<String>,            // ••• menüsüne gizlenen araç kimlikleri
    pub sidebar_edge: String,                    // "leading" | "trailing" (solak/sağlak uyumu)
    pub sidebar_width_pt: f32,                   // [240.0, 440.0], varsayılan 300.0
    pub sidebar_presentation: String,            // "sidebar" | "sheet"
    pub reading_focus_mode: bool,                // Okuma/Odak modu (yalnızca Exit pill görünür)
}
```

### 8.2. Özel Kalem Kutusu ve Slot Sözleşmeleri (`CustomPenCaseConfig` & `PenSlotConfig`)

```rust
/// Çoklu ön-yapılandırılmış özel kalem kutusu (Custom Pen Case) yapılandırması.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CustomPenCaseConfig {
    pub schema_version: u16,                     // Varsayılan: 1
    pub max_slots: u8,                           // Varsayılan: 16 (min 1 yazı kalemi koruması zorunlu)
    pub active_slot_id: String,                  // Seçili slot UUID/ULID
    pub previous_writing_slot_id: Option<String>,// Silgi auto_deselect_after_use dönüş hedefi
    pub global_stability: u8,                    // [0..10], tüm yazı kalemlerine global uygulanır
    pub slots: Vec<PenSlotConfig>,               // Sıralı slot listesi (drag-and-drop sırası)
}

/// Kalem kutusundaki tekil bağımsız araç/kalem slotu.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PenSlotConfig {
    pub slot_id: String,                         // ULID / UUID
    pub tool_kind: String,                       // "fountain" | "ballpoint" | "pencil" | "highlighter"
                                                 // | "technical" | "calligraphy" | "watercolor" | "dashed"
                                                 // | "laser" | "maskingTape" | "eraser" | "lasso" | "ruler"
    pub display_name: Option<String>,            // İsteğe bağlı özel ad (ör. "0.4mm Kırmızı")
    pub base_width_pt: f32,                      // [0.1, 64.0]
    pub quick_thickness_presets_pt: [f32; 3],    // QuickThicknessStrip 3 hızlı ön ayar (İnce/Orta/Kalın)
    pub opacity: f32,                            // [0.0, 1.0]
    pub rgba_packed: u32,                        // Kanonik LE premultiplied RGBA8 (0xAA_BB_GG_RR)
    pub pressure_sensitivity: f32,               // [0.0, 1.0]
    pub tip_sharpness: i8,                       // [-100, +100] bipolar (Bölüm 2.5 formülüyle BrushConfigC'ye eşlenir)
    pub streamline: f32,                         // [0.0, 1.0]
    pub nib_angle_deg: f32,                      // [0.0, 180.0]
    pub follow_barrel_roll: bool,                // Apple Pencil Pro rollAngle takibi
    pub prediction_enabled: bool,                // Tahminli çizim önizlemesi
    pub straight_line_snap: bool,                // Fosforlu düz çizgi kilidi
    pub highlighter_blend_mode: u8,              // 0=Auto, 1=Normal, 2=Multiply, 3=Screen
    pub line_pattern: u8,                        // 0=Solid/Single, 1=Dotted, 2=Dashed, 3=Wave, 4=ZigZag, 5=Double
    pub pattern_spacing: f32,                    // [0.0, 1.0] (Teknik kalem 1. parametrik sürgü)
    pub pattern_amplitude: f32,                  // [0.0, 1.0] (Teknik kalem 2. parametrik sürgü)
    pub horizontal_lock: bool,                   // Teknik kalem yatay eksen kilidi
    pub tape_mode: u8,                           // 0=Freehand, 1=Line, 2=Rect
    pub tape_texture_id: Option<String>,         // Prosedürel/doku bant kimliği
    pub laser_tail_enabled: bool,                // false=Dot, true=Tail
    pub laser_fade_duration_sec: f32,            // [0.5, 5.0]
    pub active_palette_id: Option<String>,       // Slot bazlı palet geçersiz kılma (None ise tool_kind varsayılanı)
}
```

### 8.3. Silgi Tercihleri & Kement Filtre Maskesi (`EraserPreferences` & `LassoFilterMask`)

```rust
/// 4 kanallı silgi ergonomisi tercihleri.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EraserPreferences {
    pub schema_version: u16,                     // Varsayılan: 1
    pub mode: String,                            // "stroke" | "precision" | "lasso"
    pub radius_pt: f32,                          // [4.0, 120.0]
    pub auto_deselect_after_use: bool,           // Silme sonrası önceki yazı kalemine otomatik dönüş
    pub erase_highlighter_only: bool,            // Yalnızca fosforlu vuruşları sil
    pub erase_masking_tapes: bool,               // Maskeleme bantlarını silmeye izin ver / hedefle
    pub hold_to_erase_enabled: bool,             // Kanal 3: Uzun basma / basınç geçici silgi
    pub hold_to_erase_sensitivity: u8,           // [0..100], varsayılan 50
    pub scribble_to_erase_enabled: bool,         // Kanal 4: 0-ms geometrik ScribbleToErase (T-010)
    pub pencil_double_tap_action: String,        // "switchEraser" | "switchLastTool" | "showColorPalette" | "none"
    pub pencil_squeeze_action: String,           // "arcMenu" | "switchEraser" | "switchLastTool" | "undo"
}

/// Kement (Lasso) seçim modu ve 5 nesne filtresi bit/alan maskesi (T-011 & T-020).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LassoFilterMask {
    pub selection_geometry: u8,                  // 0=Freehand, 1=Boxed
    pub include_handwriting: bool,               // El yazısı vuruşları
    pub include_highlighter: bool,               // Fosforlu vuruşları
    pub include_images: bool,                    // Gömülü görseller / video kareleri
    pub include_text_boxes: bool,                // Zengin metin / LaTeX kutuları
    pub include_masking_tapes: bool,             // Maskeleme bantları
}
```

### 8.4. Araç Bazlı İzole Renk Paletleri (`ToolPaletteLibrary`)

```rust
/// Adlandırılmış renk paleti (maksimum 50 swatch / palet; .json içe/dışa aktarılabilir).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NamedColorPalette {
    pub palette_id: String,                      // ULID / sabit kuratör kimliği
    pub name: String,                            // Örn. "Klasik Mürekkep", "Pastel Fosforlu"
    pub is_builtin: bool,
    pub swatches_rgba_packed: Vec<u32>,          // Kanonik LE premultiplied RGBA8 (max 50 öğe)
}

/// Araç türüne göre izole aktif palet eşlemesi ve tüm kullanıcı palet kütüphanesi.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ToolPaletteLibrary {
    pub schema_version: u16,                     // Varsayılan: 1
    /// Anahtar: tool_kind ("fountain", "ballpoint", "pencil", "highlighter", "technical", "laser", "maskingTape")
    /// Değer: aktif NamedColorPalette::palette_id
    pub active_palette_by_tool: std::collections::BTreeMap<String, String>,
    pub recent_colors_rgba_packed: Vec<u32>,     // Son kullanılanlar / Undo renk geçmişi (max 16)
    pub palettes: Vec<NamedColorPalette>,        // Sıralı palet kütüphanesi
}
```

### 8.5. Birleşik Görünüm & Göz Koruma Sözleşmesi (`AppearanceEyeCareConfig`)

```rust
/// Editör içi 1-tık Görünüm & Göz Koruma Popover'ı ve Ayarlar ortak sözleşmesi (T-016 / T-021 / T-028).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AppearanceEyeCareConfig {
    pub schema_version: u16,                     // Varsayılan: 1
    pub color_scheme: String,                    // "system" | "light" | "dark"
    pub accent_theme_id: String,                 // "inkBlue" | "forestGreen" | "deepIndigo" | "plumPurple" | "coralRose" | "graphiteMono"
    pub alternate_app_icon_name: Option<String>, // None = varsayılan; 8-10 küratörlü iOS setAlternateIconName anahtarı
    pub smart_dark_paper_enabled: bool,          // Bağımsız 0-CPU OKLab ton-koruyucu koyu kağıt (T-016)
    pub paper_warmth: f32,                       // [0.0 = Saf Beyaz #FFFFFF .. 1.0 = Sıcak Krem #FFFEEA]
    pub export_with_original_light_paper: bool,  // Varsayılan: true (gece modunda açık kağıt PDF/JPEG ihracı)
    pub all_masking_tapes_hidden: bool,          // Global "All Hidden / All Display" çalışma anahtarı (T-008)
}
```

### 8.6. Soğuk Yol SQLite Kalıcılık & UniFFI Sınırı (`meta.sqlite::ui_preferences`)
- **Depolama Tablosu (`T-027`):** `crates/ink-storage/` içinde `meta.sqlite` WAL veritabanında tek atomik tablo:
  ```sql
  CREATE TABLE IF NOT EXISTS ui_preferences (
      pref_key TEXT PRIMARY KEY NOT NULL,   -- "toolbar_layout" | "pen_case" | "eraser_prefs" | "palette_library" | "appearance_eye_care" | "lasso_filter"
      schema_version INTEGER NOT NULL,
      payload_json TEXT NOT NULL,
      updated_unix_ms INTEGER NOT NULL
  );
  ```
- **UniFFI Sınırı (`crates/ink-ffi/src/cold_path.rs`):** `UiPreferencesApi` (`get_ui_preference_json(key) -> Result<Option<String>, InkCoreError>`, `set_ui_preference_json(key, schema_version, payload_json) -> Result<(), InkCoreError>`, `reset_ui_preferences() -> Result<(), InkCoreError>`) aracılığıyla Dev A'nın SwiftUI/UIKit editör durumu ile Dev B'nin Ayarlar & SQLite katmanı sıfır ek şema sürtünmesiyle senkron kalır.

---

## 9. Sözleşme Değişiklik Protokolü (Dev A ↔ Dev B)

1. Değişiklik ihtiyacını tespit eden geliştirici `/grill-me` ile tasarım etkisini netleştirir.
2. `contract/TXXX-kisa-ad` dalında yalnızca `docs/CONTRACTS.md` ve `crates/ink-contracts/` güncellenir; `size_of`/`align_of` testleri eklenir.
3. PR açılır; hem **Dev A (İmran / `@imran-1453`)** hem **Dev B (Süleyman / `@Suleyman-k`)** `.agents/skills/pr-review/SKILL.md` ile inceleyip `APPROVE` verir.
4. `main`'e merge sonrası yeni `docs/handoff/T-XXX.md` kaydı eklenir ve her iki taraf kendi çalışma dalını `main` üzerine rebase eder.

---

## 10. Platform-Bağımsız Render Backend Sözleşmesi (`crates/ink-contracts/src/render_backend.rs` — `T-018`)

Bu sözleşme iPadOS Metal 3, gelecekteki Android GLES 3.2 (`GLFrontBufferedRenderer`) ve Windows `ink-sandbox` katmanlarının aynı GPU tampon yerleşimlerini (`InkRibbonVertex` `24 B`, `InkVertex` `56 B`, `StampInstance` `32 B`) paylaşmasını sağlar; mevcut `#[repr(C)]` tipleri ve `ABI_VERSION = 1` değerini değiştirmez.

- **`DrawBlendMode` (`4 bytes`, `align(4)`, `#[repr(u32)]`):** Geometri çizimi için sabit işlevli harmanlama modları (Swift `InkBlend` değerleriyle birebir aynı): `SourceOver = 0`, `Maximum = 1`, `DestinationOut = 2`.
- **`CompositeMode` (`4 bytes`, `align(4)`, `#[repr(u32)]`):** Doku birleştirme modları (Swift `InkCompositeMode` ve Metal `ShaderTypes.h` değerleriyle birebir aynı): `SourceOver = 0`, `Multiply = 1`, `Erase = 2`, `Screen = 3`.
- **`ViewportCamera` (`24 bytes`, `align(4)`, `#[repr(C)]`):**
  - `pan_x: f32`, `pan_y: f32` — görünen alanın sol üst köşesi, sayfa puntosu cinsinden, Y ekseni aşağı yönlüdür.
  - `zoom_scale: f32` — sayfa puntosu başına çizim pikseli (ekran ölçeği dahil).
  - `viewport_w_px: u32`, `viewport_h_px: u32` — çizim yüzeyi piksel boyutları.
  - `display_rotation_deg: u16` — Android `SurfaceFlinger` ön-döndürme / iPad yönelimi (`0`, `90`, `180`, `270`).
  - `reserved: u16` — 4 bayt hizalama ve deterministik C-ABI yerleşimi için açık dolgu alanı (daima `0` olmalı, örtük dolgu `0`).
- **`CanvasRenderBackend` trait'i:** `BufferHandle: Copy`, `TextureHandle: Copy` ve çağıran tarafından belirlenen `Error` ilişkili tipleriyle sıcak yolda heap tahsisi gerektirmeden şu işlemleri tanımlar:
  - `begin_frame(&mut self, camera: &ViewportCamera)`
  - `upload_ribbon_vertices(&mut self, slot: usize, verts: &[InkRibbonVertex])`
  - `upload_full_vertices(&mut self, slot: usize, verts: &[InkVertex])`
  - `upload_stamp_instances(&mut self, slot: usize, stamps: &[StampInstance])`
  - `draw_ribbon(&mut self, buf, offset: u32, count: u32, blend: DrawBlendMode)`
  - `draw_full(&mut self, buf, offset: u32, count: u32, blend: DrawBlendMode)`
  - `draw_stamps(&mut self, buf, offset: u32, count: u32, largest_radii: [f32; 2], tex: Option<Self::TextureHandle>, blend: DrawBlendMode)` (`largest_radii`, Metal `InkShader.stamp` ile aynı şekilde nokta/quad yolu seçimi içindir)
  - `composite_dual_layer(&mut self, base, active: Option<Self::TextureHandle>, blend: CompositeMode, active_opacity: f32)` (`active_opacity` aktif vuruş katmanının ek opaklığıdır, normalde `1.0`; koyu mod T-016 kâğıt/mürekkep shader'ına aittir ve bu sözleşmede yer almaz)
  - `present_low_latency(&mut self)` (iPadOS `UIUpdateLink` / Android `ASurfaceTransaction` ön-tampon).
