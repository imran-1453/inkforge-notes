# InkForge Notes — 24 Maddelik Harici Denetim (Claude Audit) Doğrulama ve Triyaj Raporu

> **Denetçi Ajan:** `audit-analyst` (Skeptical Technical Auditor)  
> **Tarih:** 2026-12-06  
> **Kapsam:** `inkforge-notes` reposuna yönelik 24 harici denetim bulgusunun (`C-01`..`C-05`, `P-01`..`P-07`, `B-01`..`B-07`, `M-01`..`M-03`) gerçek kaynak dosyalar, git geçmişi ve güncel web dokümantasyonu (Apple iOS 17–27 API'leri, GitHub Free kuralları, LLVM `apple-a14` ISA) karşısında sıfır önyargıyla bağımsız doğrulanması ve `@remediator` için kesin uygulama reçetesi.

---

## 1. Yönetici Özeti ve Triyaj Matrisi

24 bulgunun tamamı repo dosyaları ve dış teknik kaynaklarla tek tek test edilmiştir:
- **CONFIRMED (Doğrulandı):** **20 / 24**
- **PARTIAL / NUANCED (Kısmen Doğrulandı / Kritik Nüanslı):** **4 / 24** (`B-01`, `B-03`, `M-01`, `M-02`)
- **FALSE POSITIVE (Tamamen Yanlış Pozitif):** **0 / 24** *(Not: `M-02`'de Apple API'lerinin varlığına dair olası "halüsinasyon" şüphesi **yanlış pozitiftir** — hem `PKStrokeRecognizer` (iOS 27+) hem `DictationTranscriber`/`SpeechTranscriber` (iOS 26+) gerçek Apple API'leridir; ancak SDK derleme koruması ve uzun ders kaydında `SpeechTranscriber` tercihi açısından gerçek düzeltme gerekir.)*
- **Öncelik Dağılımı:** **6× `P0`** (`C-01`, `C-02`, `C-03`, `C-04`, `C-05`, `B-05`), **11× `P1`**, **7× `P2`**.

| ID | Kategori | Özet | Karar | Etki | `@remediator` Aksiyonu |
|---|---|---|---|---|---|
| `C-01` | Kritik | Sıcak-yol FFI eksik yaşam döngüsü/export/silgi-bölme fonksiyonları | **CONFIRMED** | `P0` | `CONTRACTS.md` + `ink-contracts` + `ink-ffi` + `Spec 03` genişlet |
| `C-02` | Kritik | `stroke_id_lo/hi` vs `[u8; 16]`, `brush_blob`, `rgba_packed` belirsizliği/çakışması | **CONFIRMED** | `P0` | `ink-contracts` + `CONTRACTS.md` + `Spec 05` kanonik codec & helper ekle |
| `C-03` | Kritik | Release'de `panic = "abort"` yüzünden `catch_unwind`/`InternalPanic` ölü kod | **CONFIRMED** | `P0` | `Cargo.toml` release `panic = "unwind"` yap, dokümanları hizala, test ekle |
| `C-04` | Kritik | Xcode projesi yok, Sprint 2–3 Swift derlenmiyor, paylaşımlı Apple dosyaları sahipsiz | **CONFIRMED** | `P0` | `apple/project.yml` (XcodeGen) + minimal shell + `Info.plist`/entitlements oluştur |
| `C-05` | Kritik | UniFFI soğuk yol altyapısı (`Cargo.toml`, `cold_path.rs`, `uniffi-bindgen` CI) yok | **CONFIRMED** | `P0` | Tek umbrella `ink-ffi`'ye `uniffi` + 5 soğuk crate + `uniffi-bindgen` CI ekle |
| `P-01` | Süreç | `HANDOFF_LOG.md` en üste ekleme + `TASKBOARD.md` özet sayacı her PR'da çakışır | **CONFIRMED** | `P1` | `docs/handoff/T-XXX.md` ayrı dosya modeli + `TASKBOARD.md` sayaç satırını kaldır |
| `P-02` | Süreç | Merge sonrası `Done` güncellemesi sahipsiz (`main` push yasak), `In Progress` yok | **CONFIRMED** | `P1` | `TASKBOARD.md` 2-durumlu (`Todo`→PR'da `Done`), canlı durum = açık GitHub PR'ları |
| `P-03` | Süreç | `T-001` (ve `T-018`) `feat/` dalında `ink-contracts` düzenleyip kuralı çiğniyor/blokluyor | **CONFIRMED** | `P1` | `ink-contracts` şimdi kilitlensin; `T-001` yalnızca `ink-math`, `T-018` ayrı kontrat |
| `P-04` | Süreç | `CODEOWNERS` yok + GitHub Free private repo branch protection desteklemiyor | **CONFIRMED** | `P1` | `.github/CODEOWNERS` + `.github/workflows/pr-guard.yml` ekle + CI rehberini düzelt |
| `P-05` | Süreç | `pr-reviewer` insan onayı/CI beklemeden auto-merge + `handoff-releaser` `git add -A` | **CONFIRMED** | `P1` | `pr-reviewer` onay kapısı + `gh pr checks`, `git add -A` → açık dosya ekleme |
| `P-06` | Süreç | Sprint 6 dengesiz + `TASKBOARD`/`00_MASTER` ile Playbook sprint tablosu çelişiyor | **CONFIRMED** | `P1` | `TASKBOARD.md` & `00_MASTER_ARCHITECTURE.md` §7'yi dengeli playbook takvimine eşitle |
| `P-07` | Süreç | `Collab/` ve `TransferViaHTTP/` (ve `InkForgeTests/`, `scripts/`) `ownership.md`'de yok | **CONFIRMED** | `P2` | `.agents/rules/ownership.md` + `AGENTS.md` dizin haritasını eksiksiz tamamla |
| `B-01` | Kod/Cfg | `PackageManifest` camelCase + 4 alan eksik *(dosya `ink-doc/src/lib.rs`, `ink-contracts` değil!)* | **PARTIAL / NUANCED** | `P1` | `PackageManifest` (`#[serde(rename_all = "camelCase")]` + tüm alanlar) + JSON testi |
| `B-02` | Kod/Cfg | `tick_hlc` `saturating_add` taşma bug'ı, `receive_hlc` yok, `replica_id`/`actor_id` belgesi eksik | **CONFIRMED** | `P1` | `checked_add` → `Result`, `receive_hlc` + drift guard ekle, `CONTRACTS.md` belge ekle |
| `B-03` | Kod/Cfg | `ink_push_samples` sınırsız `Vec` heap tahsisi + `BufferTooSmall` sıfırlama/kilit nüansı | **PARTIAL / NUANCED** | `P1` | Sabit `max_pending_capacity` (0 heap), retry için koru + `ink_stroke_cancel` temizliği |
| `B-04` | Kod/Cfg | `Cargo.lock` `.gitignore`'da ama CI `paths:` tetikleyicisinde | **CONFIRMED** | `P1` | `.gitignore:8` `Cargo.lock` satırını kaldır; CI rehberinde kilitleme kuralı ekle |
| `B-05` | Kod/Cfg | `.cargo/config.toml` `target-cpu=apple-a14` iOS 17/18 A10/A12/A13 iPad'de `SIGILL`! | **CONFIRMED** | `P0` | `.cargo/config.toml:13` `target-cpu=apple-a14` satırını kaldır (evrensel `aarch64`) |
| `B-06` | Kod/Cfg | `ios-xcframework.yml` PR path filtresi `ink-math`/`brushes`/`eraser`/soğuk crate'leri atlıyor | **CONFIRMED** | `P1` | `pull_request.paths` listesini `crates/**`, `Cargo.toml`, `.cargo/**` ile eşitle |
| `B-07` | Kod/Cfg | `hot_path`/`cold_path` vs `lib.rs`, `const_assert!`, `indexing_slicing`, `postcard` vs `bincode` | **CONFIRMED** | `P2` | Modül ayrımı + `const _: () = assert!` + `#![deny(...)]` + `Cargo.toml` `postcard` |
| `M-01` | Meta | `VERIFICATION_REPORT.md` "100% Verified / bit-for-bit" abartısı + yerel `cargo test` yoktu | **PARTIAL / NUANCED** | `P2` | `@final-verifier`: Raporu Rev 3 olarak dürüst yerel + canlı CI kanıtıyla güncelle |
| `M-02` | Meta | `PKStrokeRecognizer` (iOS 27+) & `DictationTranscriber`/`SpeechTranscriber` (iOS 26+) doğrulaması | **PARTIAL / NUANCED** | `P2` | Gerçek API'ler! `T-038`'de `SpeechTranscriber` öne al + SDK guard + iOS 17/18 hedef birliği |
| `M-03` | Meta | `gemini-4-neon-high` 15 dosyada 246 satırda sabit kodlu (tek kaynak eksikliği) | **CONFIRMED** | `P2` | `.agents/model-policy.json` tek doğruluk kaynağı oluştur, doküman/playbook'ları bağla |

---

## 2. 🔴 KRİTİK BULGULAR (`C-01` .. `C-05`)

### `C-01` — Sıcak-Yol C-ABI'de Vuruş Export, Sayfa Hidrasyon, Undo/CRDT Senkron ve Silgi Bölme Geometrisi Eksik

1. **Karar:** `CONFIRMED`
2. **Kesin Kanıt:**
   - `docs/CONTRACTS.md:230-350` ve `docs/specs/03_rust_c_abi_and_metal3_renderer.md:209-329` içindeki 15 `extern "C"` fonksiyonu tarandığında:
     - **(a) `StrokePoint` Dışa Aktarımı Yok:** `ink_stroke_end` (`docs/CONTRACTS.md:311-317`) yalnızca `*mut InkVertex` (GPU üçgen köşeleri), `*mut StrokePatchHeader` ve `*mut u8` (`out_gesture_kind`) döndürür. Kalıcı `.lnote` kodekinin (`T-025`) ve CRDT `StrokeOpKind::Add`'in (`CONTRACTS.md:571-579`) ihtiyaç duyduğu 3B RDP sonrası `StrokePoint` (24 B) dizisini Rust'tan alacak hiçbir C-ABI fonksiyonu yoktur.
     - **(b) Sayfa Açılışında R*-Tree Hidrasyonu Yok:** Mevcut bir sayfa `.lnote` diskinden açıldığında mevcut vuruşları `InkEngine` içindeki `rstar` R*-Tree uzamsal indeksine yükleyecek hiçbir `ink_page_clear` / `ink_page_upsert_stroke` fonksiyonu tanımlanmamıştır.
     - **(c) Undo/Redo & CRDT Güncelleme Köprüsü Yok:** Dev B'nin `T-026` (Undo) veya `T-033` (CRDT `Add`/`Tombstone`/`Transform`) işlemleri bir vuruşu eklediğinde veya sildiğinde `InkEngine`'in uzamsal indeksini güncelleyecek `ink_page_remove_stroke` vb. fonksiyon yoktur.
     - **(d) Silgi Alt-Vuruş Geometrisi Dönmüyor:** `ink_eraser_move_slice` (`docs/CONTRACTS.md:325-335`) yalnızca `out_affected_ids_lo: *mut u64` ve `out_affected_ids_hi: *mut u64` döndürür. Ancak Dev B'nin `StrokeOpKind::SplitByEraser` (`docs/CONTRACTS.md:587-592`, `crates/ink-contracts/src/lib.rs:202-207`) ve `T-026` `UndoCommand::SplitStrokeByEraser` (`DEV_B_SULEYMAN_PLAYBOOK.md:165`) yapıları bölünen her alt-vuruşun yeni ID'si ve geometrisini (`replacement_strokes`) zorunlu kılar (`Spec 02:745-755` `PrecisionEraseOutcome` içinde tanımlı ama FFI'ye hiç açılmamış).
3. **Etki (Severity):** `P0` (Dev A'nın sıcak-yol motoru ile Dev B'nin kalıcılık/Undo/CRDT katmanı arasındaki veri boru hattı kopuktur.)
4. **Kesin Çözüm Tasarımı (`@remediator` için talimat):**
   - **Düzenlenecek Dosyalar:** `crates/ink-contracts/src/lib.rs`, `docs/CONTRACTS.md` (§2 & §3), `docs/specs/03_rust_c_abi_and_metal3_renderer.md` (§3A & §3B), `crates/ink-ffi/cbindgen.toml`, `crates/ink-ffi/src/hot_path.rs` (Day-0 stublar + testler).
   - **Yeni `#[repr(C)]` Yapı (`crates/ink-contracts/src/lib.rs` & `CONTRACTS.md` §2.5):**
     ```rust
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
         pub flags: u32,              // bit0=WHOLE_REMOVED, bit1=SPLIT_REPLACEMENT
         pub reserved: u32,
     }
     ```
     (`const _: () = assert!(core::mem::size_of::<EraserSplitDescriptorC>() == 48);` ve `align_of == 8` ekle, `cbindgen.toml` `export.include` listesine ekle.)
   - **Eklenecek 6 Yeni `extern "C"` İmzası (`CONTRACTS.md` §3 & `Spec 03` §3B + `crates/ink-ffi/src/hot_path.rs`):**
     1. `ink_core_abi_version() -> u32` *(zaten `ink-ffi`'de vardı ama `CONTRACTS.md`'de eksikti — ekle!)*
     2. `ink_stroke_export_points(eng: *const InkEngine, out_points: *mut StrokePoint, out_cap: usize, out_written: *mut usize) -> InkFfiStatus` — son tamamlanan vuruşun 3B-RDP sonrası `StrokePoint` dizisini sıfır-heap kopyalar (`out_points.is_null()` iken gereken eleman sayısını `*out_written`'a yazar).
     3. `ink_page_clear(eng: *mut InkEngine) -> InkFfiStatus` — aktif sayfa R*-Tree ve vuruş kaydını sıfırlar.
     4. `ink_page_upsert_stroke(eng: *mut InkEngine, stroke_id_lo: u64, stroke_id_hi: u64, layer_id: u32, brush: *const BrushConfigC, points: *const StrokePoint, point_count: usize) -> InkFfiStatus` — sayfa açılış hidrasyonu, Undo/Redo ve CRDT `Add`/`Transform` senkronizasyonu.
     5. `ink_page_remove_stroke(eng: *mut InkEngine, stroke_id_lo: u64, stroke_id_hi: u64) -> InkFfiStatus` — Undo/Redo ve CRDT `Tombstone` sonrası R*-Tree temizliği.
     6. `ink_eraser_drain_splits(eng: *mut InkEngine, out_splits: *mut EraserSplitDescriptorC, out_split_cap: usize, out_splits_written: *mut usize, out_points: *mut StrokePoint, out_point_cap: usize, out_points_written: *mut usize) -> InkFfiStatus` — `ink_eraser_move_slice` tarafından biriktirilen bölünmüş alt-vuruşları düz tamponlara aktarır (`SplitByEraser` / `UndoCommand::SplitStrokeByEraser` için).

---

### `C-02` — 128-Bit ID Endianness, `brush_blob` İkili Formatı ve `rgba_packed` (BGRA8 / RGBA8 / 0xRRGGBBAA) Çelişkisi

1. **Karar:** `CONFIRMED`
2. **Kesin Kanıt:**
   - **128-Bit ID Dönüşümü Tanımsız:** `crates/ink-contracts/src/lib.rs:105-106` (`StrokePatchHeader::stroke_id_lo/hi: u64`) ve `docs/CONTRACTS.md:245-246` iki `u64` kullanırken, `crates/ink-contracts/src/lib.rs:191,199,204,210,215` (`StrokeOpKind`) `[u8; 16]` kullanır. Hangi 8 baytın `hi`/`lo` olduğu ve big-endian mı little-endian mı dönüşeceği hiçbir yerde tanımlı değildir.
   - **`brush_blob: Vec<u8>` Biçimi Yok:** `crates/ink-contracts/src/lib.rs:192`, `docs/CONTRACTS.md:575` ve `docs/specs/07_crdt_sync_cloud_and_collab.md:251,259` `brush_blob: Vec<u8>` taşır ancak ikili şeması (sürüm baytı, alan sırası, endianness) hiçbir dokümanda tanımlı değildir.
   - **`rgba_packed` 3 Yönlü Çelişki (Sessiz Renk Bozulması!):**
     - `docs/CONTRACTS.md:122`: `pub rgba_packed: u32, // 4 B (BGRA8 veya RGBA8 premultiplied)` — belirsiz!
     - `docs/specs/03_rust_c_abi_and_metal3_renderer.md:633-640` (`unpackPremulRGBA8`): `packed & 0xFF` = R, `>> 8` = G, `>> 16` = B, `>> 24` = A → **`0xAA_BB_GG_RR`** (`u32::from_le_bytes([r, g, b, a])`). `crates/ink-math/src/lib.rs:46` da buna uyumlu olarak opak siyah için `0xFF00_0000` kullanıyor.
     - `docs/specs/05_document_format_storage_and_undo.md:514`: `pub color_rgba8: u32, // 0xRRGGBBAA` — **tam tersi bit sırası!** Bu çelişkiyle opak siyah (`0x0000_00FF`) Metal shader'da **şeffaf kırmızı (`R=255, G=0, B=0, A=0`)** olarak çizilir!
3. **Etki (Severity):** `P0` (Dev A ↔ Dev B entegrasyonunda sessiz renk bozulması, ID uyuşmazlığı ve `brush_blob` ayrıştırma hatası.)
4. **Kesin Çözüm Tasarımı (`@remediator` için talimat):**
   - **Düzenlenecek Dosyalar:** `crates/ink-contracts/src/lib.rs`, `docs/CONTRACTS.md` (§2.3, §2.5, §5.5, §6), `docs/specs/05_document_format_storage_and_undo.md` (satır 514 & çevresi).
   - **Kanonik 3 Yardımcı Sözleşme (`crates/ink-contracts/src/lib.rs` + birim testleri):**
     1. **128-Bit ID (`uuid_bytes_to_u64_pair` & `uuid_u64_pair_to_bytes`):** Standart RFC 4122 / ULID ağ bayt sırası (big-endian): `bytes[0..8]` = `hi.to_be_bytes()`, `bytes[8..16]` = `lo.to_be_bytes()` (`pub const fn stroke_id_to_u64_pair(id: [u8; 16]) -> (u64, u64)` ve `pub const fn stroke_id_from_u64_pair(lo: u64, hi: u64) -> [u8; 16]`).
     2. **Kanonik Paketli Renk (`pack_premul_rgba8` & `unpack_premul_rgba8`):** Tüm sıcak-yol ve depolama `rgba_packed: u32` değerleri kesinlikle **Little-Endian Premultiplied RGBA8 (`u32::from_le_bytes([r, g, b, a])` = `0xAA_BB_GG_RR`)** olarak kilitlenir (`packed & 0xFF = R`, `(packed >> 8) & 0xFF = G`, `(packed >> 16) & 0xFF = B`, `(packed >> 24) & 0xFF = A`). `CONTRACTS.md:122`'deki `"BGRA8 veya"` ifadesi silinir; `Spec 05:514` `// 0xAABBGGRR (ink_contracts::pack_premul_rgba8 — [r,g,b,a] LE)` olarak düzeltilir.
     3. **Kanonik `brush_blob` v1 İkili Formatı (`BRUSH_BLOB_VERSION: u8 = 1`, `BRUSH_BLOB_V1_LEN: usize = 49`):** `[0x01u8]` + `BrushConfigC` alanlarının deterministik little-endian serileştirmesi (48 B, `reserved = 0` zorunlu) = **49 bayt**. `crates/ink-contracts/src/lib.rs` içine `encode_brush_blob(&BrushConfigC) -> [u8; 49]` ve `decode_brush_blob(&[u8]) -> Result<BrushConfigC, InkCoreError>` + round-trip/corrupt-version testleri ekle; `docs/CONTRACTS.md` §5.5'te belgele.

---

### `C-03` — `[profile.release]` İçinde `panic = "abort"` Olması `catch_unwind` ve `InkFfiStatus::InternalPanic (-99)` Sözleşmesini Ölü Koda Çeviriyor

1. **Karar:** `CONFIRMED`
2. **Kesin Kanıt:**
   - `Cargo.toml:81-86`:
     ```toml
     [profile.release]
     opt-level = "s"
     lto = "fat"
     codegen-units = 1
     panic = "abort"
     strip = true
     ```
   - `crates/ink-ffi/src/lib.rs:92-103, 122-141, 160-179`: tüm FFI fonksiyonları `catch_unwind` ile sarılıp `InkFfiStatus::InternalPanic (-99)` veya `u64::MAX` döndürdüğünü iddia eder.
   - `docs/CONTRACTS.md:207` ve `AGENTS.md:30`: *"Her fonksiyon `std::panic::catch_unwind` ile sarılıdır; panik C-ABI sınırını ASLA geçmez."*
   - `docs/specs/03_rust_c_abi_and_metal3_renderer.md:367-369` bu çelişkiyi kısmen not etmiş olsa da, `panic = "abort"` ile derlenen bir Release iPadOS uygulamasında `i_overlay`, `kurbo` veya `rstar` içindeki tek bir beklenmedik panik bile **asla yakalanmaz** ve öğrencinin kaydedilmemiş ders notunu anında `SIGABRT` ile çökertir! Ayrıca yerel/CI `cargo test` debug (`panic = "unwind"`) profilinde koştuğu için bu davranış testlerde gizli kalır.
3. **Etki (Severity):** `P0` (Üretim iPadOS derlemesinde `catch_unwind` + UniFFI panik yakalama tamamen etkisiz; tek panik tüm uygulamayı öldürür.)
4. **Kesin Çözüm Tasarımı (`@remediator` için talimat):**
   - **Kesin Mimari Karar:** `[profile.release]` içinde **`panic = "unwind"`** kullan (yaklaşık ~200–400 KB boyut farkı, `< 15 MB` `libink_ffi.a` ve `< 45 MB` paket bütçesi içinde ihmal edilebilir; karşılığında hem C-ABI `catch_unwind` → `InternalPanic (-99)` hem de `UniFFI` soğuk-yol panik koruması üretimde gerçekten çalışır!). Buna ek olarak savunma derinliği için sıcak-yol crate'lerinde `#![deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used)]` (`B-07`) zorunlu tutulur.
   - **Düzenlenecek Dosyalar:**
     1. `Cargo.toml:85`: `panic = "abort"` → `panic = "unwind"` (açıklayıcı yorumla).
     2. `docs/00_MASTER_ARCHITECTURE.md:222`, `docs/playbooks/CI_AND_WINDOWS_TO_IPAD_GUIDE.md:164`, `.agents/rules/architecture.md:20`, `docs/specs/01_ink_math_signal_processing.md:36`, `docs/specs/03_rust_c_abi_and_metal3_renderer.md:51, 82, 367-369`: `panic = "abort"` ifadelerini `panic = "unwind"` + `catch_unwind` + derleme zamanı paniksiz lint politikasıyla güncelle.
     3. `crates/ink-ffi/src/hot_path.rs` testlerine `catch_unwind` panik bariyeri testi ekle ve `.github/workflows/rust-ci.yml` içine `cargo test --release -p ink-ffi` adımı ekleyerek release profilinde panik yakalamanın gerçekten çalıştığını CI'da kilitle!

---

### `C-04` — Xcode Projesi Oluşturan Görev Yok; Dev B'nin Sprint 2–3 Swift Kodu Derlenemiyor; Paylaşımlı Apple Dosyaları Sahipsiz ve Çakışmalı

1. **Karar:** `CONFIRMED`
2. **Kesin Kanıt:**
   - `.github/workflows/ios-xcframework.yml:127-136` ve `docs/playbooks/CI_AND_WINDOWS_TO_IPAD_GUIDE.md:167`: `apple/InkForgeApp.xcodeproj` dosyasının `T-013` (Sprint 4) ile oluşturulacağını söyler ve o zamana dek `xcodebuild` adımını atlar (`skipping Xcode shell build`).
   - `docs/playbooks/DEV_A_IMRAN_PLAYBOOK.md:355-364` (`T-013`): dosya listesi yalnızca `crates/ink-ffi/*` ve `scripts/*` içerir — **`apple/InkForgeApp.xcodeproj` oluşturan HİÇBİR görev yoktur!**
   - `docs/playbooks/DEV_B_SULEYMAN_PLAYBOOK.md:216, 257, 292-300, 333-341, 378-382` (`T-027`..`T-031`, Sprint 2–3): Dev B daha Sprint 2–3'te 30'dan fazla Swift dosyası yazar ama Xcode projesi olmadığı için bunların hiçbiri macOS CI'da derlenmez!
   - Paylaşımlı Apple dosyalarının sahipliği `.agents/rules/ownership.md` içinde tanımlı değildir ve görevler arasında doğrudan çakışır:
     - `apple/InkForgeApp/Info.plist`: Dev A `T-019` (`DEV_A:507`) & `T-023` (`DEV_A:604`) ile Dev B `T-024` (`Spec 05:343`), `T-036` (`Spec 07:986`), `T-037`/`T-038` tarafından ortak gereklidir.
     - `apple/InkForgeApp/InkForgeApp.entitlements`: Dev A `T-018` (`DEV_A:483`) ile Dev B `T-027`/`T-034`/`T-037` (App Groups, CloudKit) tarafından ortak gereklidir.
     - `apple/InkForgeApp/InkForgeApp.swift`: Dev A ancak son görev `T-023`'te (`DEV_A:604`) oluşturuyor!
     - `project.pbxproj` Git'te tutulursa iki geliştiricinin eklediği her Swift dosyası kesin merge çakışması üretir.
3. **Etki (Severity):** `P0` (Dev B'nin tüm Sprint 2–3 Swift kodu derleme körlüğünde kalır + her Swift PR'ında `.pbxproj`/`Info.plist` çakışması çıkar.)
4. **Kesin Çözüm Tasarımı (`@remediator` için talimat):**
   - **`.pbxproj` Çakışmasını Kökten Bitir (`XcodeGen`):**
     1. **`apple/project.yml`** (XcodeGen manifesti) oluştur:
        - `deploymentTarget: { iOS: "17.0" }`, `SWIFT_VERSION: "6.0"`, `SWIFT_STRICT_CONCURRENCY: "complete"`.
        - Hedefler: `InkForgeApp` (`sources: [InkForgeApp, Generated]`, `dependencies: [{ framework: Frameworks/InkCore.xcframework, embed: false }]`), `InkForgeTests` (`sources: [InkForgeTests]`), `ThumbnailExtension` (`sources: [Extensions/ThumbnailExtension]` — opsiyonel/iskeletle), `LiveActivityExtension` (`sources: [Extensions/LiveActivityExtension]` — iskeletle).
        - Klasör-tabanlı `sources:` sayesinde yeni `.swift` dosyaları otomatik taranır — **sıfır `.pbxproj` düzenlemesi!**
     2. `.gitignore` içine `apple/*.xcodeproj/` ekle (üretilen `.xcodeproj` asla commit edilmez, CI ve Mac mini'de `xcodegen generate --spec apple/project.yml` ile deterministik üretilir).
     3. **Minimal Derlenebilir Day-0 `apple/` İskeletini ŞİMDİ Oluştur:**
        - `apple/InkForgeApp/InkForgeApp.swift` (minimal `@main` SwiftUI giriş noktası — `import InkCoreFFI` + `ink_core_abi_version()` duman kontrolü ile)
        - `apple/InkForgeApp/Info.plist` (tüm bilinen ortak anahtarlar önceden tanımlı: `CADisableMinimumFrameDurationOnPhone`, `UIApplicationSupportsMultipleScenes`, `.lnote` UTI, `NSAllowsLocalNetworking`, `NSBonjourServices: [_http._tcp]`, `NSSupportsLiveActivities`, gizlilik açıklama anahtarları)
        - `apple/InkForgeApp/InkForgeApp.entitlements` (`com.apple.developer.kernel.increased-memory-limit = true` + yorumlu App Group / iCloud alanları)
        - `apple/InkForgeTests/InkForgeSmokeTests.swift` (minimal XCTest duman testi)
     4. `.github/workflows/ios-xcframework.yml:125-136` adımını güncelle: `brew install xcodegen` → `mkdir -p apple/Frameworks apple/Generated` → `cp -R build/InkCore.xcframework apple/Frameworks/` + `cp build/uniffi/*.swift apple/Generated/` → `xcodegen generate --spec apple/project.yml` → `xcodebuild build -project apple/InkForgeApp.xcodeproj -scheme InkForgeApp -destination 'generic/platform=iOS Simulator' CODE_SIGNING_ALLOWED=NO`. Böylece **1. günden itibaren her Swift PR'ı gerçek Xcode derlemesinden geçer!**
     5. `.agents/rules/ownership.md` tablosuna `apple/project.yml`, `apple/InkForgeApp/Info.plist`, `apple/InkForgeApp/InkForgeApp.entitlements`, `apple/InkForgeApp/InkForgeApp.swift` dosyalarını **`ORTAK (Altyapı — Çift Onay)`** olarak ekle; `DEV_A_IMRAN_PLAYBOOK.md` (`T-013`, `T-014`, `T-018`, `T-019`, `T-023`) ve `CI_AND_WINDOWS_TO_IPAD_GUIDE.md:167` referanslarını `apple/project.yml` modeline hizala.

---

### `C-05` — Soğuk-Yol `UniFFI` Altyapısı Tamamen Eksik ve `ink-ffi` Sahipliği Çakışmalı

1. **Karar:** `CONFIRMED`
2. **Kesin Kanıt:**
   - `Cargo.toml:25-65`: `uniffi` crate'i `[workspace.dependencies]` içinde **yok**.
   - `crates/ink-ffi/Cargo.toml:12-16`: yalnızca `ink-brushes`, `ink-contracts`, `ink-eraser`, `ink-math` bağımlılıkları var — Dev B'nin soğuk-yol crate'leri (`ink-doc`, `ink-storage`, `ink-crdt`, `ink-sync`, `ink-study`) bağlı **değil**.
   - `crates/ink-ffi/src/cold_path.rs` dosyası mevcut **değil** (`lib.rs` tek dosya).
   - `.agents/rules/ownership.md:17` `crates/ink-ffi/` (ve `Cargo.toml`) sahipliğini Dev A'ya verirken, `:45-46` `cold_path.rs` sahipliğini Dev B'ye verir — Dev B `Cargo.toml` ve `lib.rs`'ye dokunamadığı için soğuk-yol crate'lerini bağlayamaz.
   - `.github/workflows/ios-xcframework.yml:80-103`: yalnızca `cbindgen` çalıştırıyor; Swift UniFFI bağlamalarını (`ink_ffiFFI.h`, `ink_ffi.swift`) üretecek **`uniffi-bindgen` adımı yok**.
3. **Etki (Severity):** `P0` (Dev B'nin 5 Rust crate'inin Swift'e ulaşmasını sağlayan tüm soğuk-yol köprüsü çalışmaz durumda.)
4. **Kesin Çözüm Tasarımı (`@remediator` için talimat):**
   - **Kritik iOS Kısıtı:** iOS'ta iki ayrı Rust `staticlib` bağlamak duplicate Rust stdlib/allocator sembol hatası üretir; bu nedenle **tek umbrella `crates/ink-ffi`** korunur, ancak sahiplik ve bağımlılıklar Day-0'da tamamen önceden kablolanır:
     1. Kök `Cargo.toml` `[workspace.dependencies]` içine `uniffi = { version = "0.28", features = ["cli"] }` ekle (ve `ink-ffi` içinde kütüphane bağımlılığı olarak `default-features = false` veya `uniffi = "0.28"` + `[[bin]] name = "uniffi-bindgen" path = "src/bin/uniffi_bindgen.rs"` ile sürüm-kilitli bindgen aracı tanımla; not: `cli` özelliğini yalnızca `uniffi-bindgen` için opsiyonel `bindgen-cli` feature'ı arkasına al ki `libink_ffi.a` iOS binary'sine CLI bağımlılıkları ASLA girmesin!).
     2. `crates/ink-ffi/Cargo.toml` `[dependencies]` içine **ŞİMDİ** tüm soğuk-yol crate'lerini ekle: `ink-doc`, `ink-storage`, `ink-crdt`, `ink-sync`, `ink-study` (`workspace = true`) + `uniffi = { workspace = true }` (`[features] bindgen-cli = ["uniffi/cli"]`).
     3. `crates/ink-ffi/src/` dizinini 3 dosyaya ayır:
        - `lib.rs` (**ORTAK / Dondurulmuş**): yalnızca `pub mod hot_path; pub mod cold_path; uniffi::setup_scaffolding!();` ve `pub use hot_path::*;`
        - `hot_path.rs` (**Dev A münhasır**): tüm 240 Hz `extern "C"` fonksiyonları.
        - `cold_path.rs` (**Dev B münhasır**): Day-0 geçerli UniFFI duman fonksiyonu (`#[uniffi::export] pub fn cold_path_abi_version() -> u32 { ink_contracts::ABI_VERSION }`, `#[uniffi::export] pub fn cold_path_format_version() -> u32 { ink_doc::FORMAT_VERSION }`) + `ColdCoreError` (`#[derive(Debug, thiserror::Error, uniffi::Error)]`) iskeleti.
     4. `.github/workflows/ios-xcframework.yml` içine `uniffi-bindgen` adımı ekle:
        - Host `macos-15` üzerinde `cargo build -p ink-ffi --release` (host dylib üretimi) + `cargo run -p ink-ffi --features bindgen-cli --bin uniffi-bindgen -- generate --library target/release/libink_ffi.dylib --language swift --out-dir build/uniffi`.
        - `build/uniffi/ink_ffiFFI.h` dosyasını `build/include/` içine kopyala, `build/include/module.modulemap` içine hem `module InkCoreFFI` (hot path `ink_core.h`) hem `module ink_ffiFFI` (cold path `ink_ffiFFI.h`) ekle, `build/uniffi/ink_ffi.swift` dosyasını `apple/Generated/ink_ffi.swift` olarak kopyala ve artifact'e dahil et!
     5. `.agents/rules/ownership.md` içinde `crates/ink-ffi/Cargo.toml` ve `crates/ink-ffi/src/lib.rs` dosyalarını **`ORTAK (Altyapı)`**, `hot_path.rs`'yi **Dev A**, `cold_path.rs`'yi **Dev B** olarak kesinleştir.

---

## 3. 🟠 SÜREÇ VE SIFIR-ÇAKIŞMA BULGULARI (`P-01` .. `P-07`)

### `P-01` — `HANDOFF_LOG.md` En Üste Ekleme ve `TASKBOARD.md` Sayaç Satırı Her Paralel PR'da Merge Çakışması Üretir

1. **Karar:** `CONFIRMED`
2. **Kesin Kanıt:**
   - `.agents/skills/swarm-handoff-sync/SKILL.md:33`: `docs/TASKBOARD.md:13-15` içindeki özet tablosunun (`TOPLAM` satırı dahil) her PR'da güncellenmesini zorunlu kılar → Dev A ve Dev B eşzamanlı PR açtığında ikisi de satır 15'i değiştirir (%100 merge conflict).
   - `.agents/skills/swarm-handoff-sync/SKILL.md:37`: `docs/HANDOFF_LOG.md:30` altına (şablonun hemen altına, en üste) blok eklenmesini zorunlu kılar → eşzamanlı iki PR aynı satır numarasına ekleme yapar (%100 merge conflict).
3. **Etki (Severity):** `P1` (Paralel çalışmada her görev çiftinde manuel conflict çözümü gerektirir.)
4. **Kesin Çözüm Tasarımı (`@remediator` için talimat):**
   - **Görev Başına Tek Değişmez Devir Dosyası (`docs/handoff/T-XXX.md`):**
     - `docs/handoff/README.md` + `docs/handoff/T-000.md` (Day-0 bootstrap kaydı) dizin modeline geç (`docs/HANDOFF_LOG.md`'yi yalnızca yeni `docs/handoff/` dizinine yönlendiren arşiv/rehber olarak tut): `handoff-releaser` her görev sonunda YALNIZCA yeni ve münhasır `docs/handoff/T-XXX.md` dosyasını oluşturur (`T-002.md` ve `T-024.md` sıfır çakışma!).
   - **`docs/TASKBOARD.md` Paylaşımlı Sayaç Satırını Kaldır:**
     - Bölüm 1 (`İlerleme Özeti`) tablosundaki manuel `Done`/`In Review`/`In Progress`/`Todo` sayaç sütunlarını ve ortak `TOPLAM` satırını kaldır (yalnızca statik görev aralığı + playbook bağlantıları kalsın). Dev A satırları (Bölüm 2) ile Dev B satırları (Bölüm 3) arasında >10 satır boşluk olduğu için Git 3-way merge 0 çakışmayla birleşir.
   - `AGENTS.md`, `.agents/rules/ownership.md`, `swarm-handoff-sync/SKILL.md`, `swarm-task-execution/SKILL.md`, `pr-review/SKILL.md`, `DEV_A_IMRAN_PLAYBOOK.md`, `DEV_B_SULEYMAN_PLAYBOOK.md` dosyalarını `docs/handoff/T-XXX.md` ve sayaçsız `TASKBOARD.md` kuralına güncelle.

---

### `P-02` — Merge Sonrası `Done` Güncellemesi Sahipsiz ve `In Progress` Hiç İşaretlenmiyor

1. **Karar:** `CONFIRMED`
2. **Kesin Kanıt:**
   - `AGENTS.md:46`: "`main` dalına doğrudan push YASAKTIR."
   - `AGENTS.md:63` & `docs/TASKBOARD.md:5`: `Todo -> In Progress -> In Review -> Done` akışı tanımlar; ancak `swarm-handoff-sync/SKILL.md:32` yalnızca `In Review` yazar, `In Progress` hiçbir adımda yazılmaz.
   - `swarm-handoff-sync/SKILL.md:113`: PR merge sonrası *"bir sonraki görev PR'ında veya küçük sync commit'inde `Done` durumuna getir"* der — ancak `main`'e sync commit atmak `AGENTS.md:46`'yı, başkasının `T-XXX` satırını kendi PR'ında değiştirmek ise `SKILL.md:34` ve `ownership.md:34`'ü ihlal eder! `DEV_B_SULEYMAN_PLAYBOOK.md:24` ise *"bağımlılıkları `Done` olmuş sıradaki ilk `Todo` görevi"* aradığı için zincir tıkanır.
3. **Etki (Severity):** `P1` (Görev tahtası `In Review`'da kilitli kalır ve otomatik sonraki görev seçimini bozar.)
4. **Kesin Çözüm Tasarımı (`@remediator` için talimat):**
   - `docs/TASKBOARD.md` üzerindeki Git-izli durumu **yalnızca 2 kesin duruma** indirge: **`Todo`** ve **`Done`**.
   - `handoff-releaser`, görev PR'ının içinde kendi `T-XXX` satırını doğrudan **`Done`** (ve `PR` sütununa dal/`#<PR>` bilgisini) olarak işaretler — çünkü bu değişiklik `main`'e yalnızca PR squash-merge edildiği anda girer!
   - Canlı `In Progress` / `In Review` durumunun tek doğruluk kaynağı **GitHub açık PR listesi (`gh pr list --state open`)** olarak tanımlanır (Draft PR = `In Progress`, Ready PR = `In Review`, Merged = `main`'de `Done`).
   - `AGENTS.md`, `docs/TASKBOARD.md`, `swarm-handoff-sync/SKILL.md` (Adım 2 + Bölüm B) ve her iki playbook'taki ifadeleri buna göre düzelt.

---

### `P-03` — `T-001` (ve `T-018`) `feat/imran-*` Dalında `crates/ink-contracts/` Değiştirerek Çift-Onay / `contract/` Kuralını İhlal Ediyor ve Dev B'yi Blokluyor

1. **Karar:** `CONFIRMED`
2. **Kesin Kanıt:**
   - `docs/CONTRACTS.md:3, 665` & `CI_AND_WINDOWS_TO_IPAD_GUIDE.md:257`: `crates/ink-contracts/` değişiklikleri **yalnızca izole `contract/TXXX-...` dalında** açılır, normal özellik koduyla karıştırılmaz!
   - `docs/playbooks/DEV_A_IMRAN_PLAYBOOK.md:68-74` (`T-001`): `feat/imran-T001` dalında hem `crates/ink-contracts/*` hem `crates/ink-math/*` dosyalarını birlikte düzenler. `docs/TASKBOARD.md:72, 127` ise Dev B'nin `T-024` görevini `T-001`'e bağlayarak Dev B'yi 1. günden gereksiz yere bloklar.
   - **Ek Bulgu:** `docs/playbooks/DEV_A_IMRAN_PLAYBOOK.md:485` (`T-018`) da aynı şekilde `feat/imran-T018` dalında `crates/ink-contracts/src/render_backend.rs` düzenler!
3. **Etki (Severity):** `P1` (Kendi sözleşme anayasamızla çelişir + Dev B'yi 1. günden bekletir.)
4. **Kesin Çözüm Tasarımı (`@remediator` için talimat):**
   - Bu remediation dalında (`C-01`, `C-02`, `B-01`, `B-07` ile birlikte) `crates/ink-contracts/` v1 sözleşmesi (yeni `EraserSplitDescriptorC`, `CanvasRenderBackend` parite trait'i dahil veya ayrı `contract/T018` kuralıyla, compile-time `const _: () = assert!`, `ABI_VERSION`, ID/renk/brush_blob yardımcıları ve `#![deny(clippy::indexing_slicing)]`) **şimdiden `main`'de kilitlenir**.
   - `T-001` (`DEV_A_IMRAN_PLAYBOOK.md:60-80` & `docs/TASKBOARD.md:25`) yalnızca `crates/ink-math/` sıfır-tahsis arena temeline (`FixedRing`, `ScratchSlab`, `ChunkBuffer`, `Vec2`, `LiveStrokePipeline`) daraltılır; `crates/ink-contracts/` düzenlemesi `T-001`'den çıkarılır!
   - `docs/TASKBOARD.md:72, 73, 113-114, 127` ve `DEV_B_SULEYMAN_PLAYBOOK.md:50, 71`: `T-024`'ün `T-001` bağımlılığı kaldırılır (`Bağımlılık: —`), böylece **İmran (`T-001`) ve Süleyman (`T-024`) 1. günün 1. dakikasından itibaren %100 paralel başlar!**
   - `T-018` (`DEV_A_IMRAN_PLAYBOOK.md:485`): `CanvasRenderBackend` trait'i için ya şimdi `crates/ink-contracts/` içine dondurulur ya da `T-018` promptunda `contract/T018-render-backend` izole ön-PR zorunluluğu açıkça yazılır (öneri: şimdi `crates/ink-contracts/src/lib.rs` içine `CanvasRenderBackend` iskeletini koyma, `T-018`'de `contract/T018-render-backend` ayrı kontrat PR'ı olarak belgele).

---

### `P-04` — `CODEOWNERS` Eksik ve GitHub Free Planı Özel (Private) Repoda Branch Protection Desteklemiyor

1. **Karar:** `CONFIRMED`
2. **Kesin Kanıt:**
   - Repo taramasında hiç `CODEOWNERS` dosyası bulunamadı.
   - `docs/VERIFICATION_REPORT.md:7`: Repo **özel (`private`)** (`imran-1453/inkforge-notes`).
   - `docs/playbooks/CI_AND_WINDOWS_TO_IPAD_GUIDE.md:251`: *"GitHub Branch Protection ayarında `rust-ci.yml` yeşil olmadan ve karşı tarafın PR onayı gelmeden merge kilitli olmalıdır."*
   - **Web Doğrulaması (GitHub Resmi Belgeleri 2025/2026):** GitHub Free planındaki **private** depolarda ne Classic Branch Protection Rules ne de Repository Rulesets ne de CODEOWNERS zorlaması **desteklenmez/uygulanmaz** (özel repoda zorlama için **GitHub Pro ($4/ay)**, **GitHub Team**, **Enterprise** veya öğrenci/eğitmen için ücretsiz **GitHub Education / Global Campus** gerekir).
3. **Etki (Severity):** `P1` (Sunucu tarafı koruma varmış yanılgısı; sahiplik ihlalleri otomatik engellenemiyor.)
4. **Kesin Çözüm Tasarımı (`@remediator` için talimat):**
   1. **`.github/CODEOWNERS`** oluştur: Dev A dizinleri → `@imran-1453` (veya repo sahibi handle yorumu), Dev B dizinleri → `@suleyman` (handle yer tutucu yorumuyla), ortak sözleşme/altyapı dosyaları (`crates/ink-contracts/`, `docs/CONTRACTS.md`, `Cargo.toml`, `.cargo/`, `.github/`, `apple/project.yml`, `apple/InkForgeApp/Info.plist`, `apple/InkForgeApp/InkForgeApp.entitlements`, `crates/ink-ffi/Cargo.toml`, `crates/ink-ffi/src/lib.rs`) → her iki geliştirici.
   2. **`.github/workflows/pr-guard.yml`** oluştur (GitHub Actions Free private repoda tam çalışır!):
      - `pull_request` üzerinde değişen dosyaları (`git diff --name-only origin/${{ github.base_ref }}...HEAD`) denetler:
      - `feat/imran-*` veya `fix/imran-*` dalı Dev B dizinlerine veya `crates/ink-contracts/` / `docs/CONTRACTS.md`'ye dokunursa **CI KIRMIZI** döner!
      - `feat/suleyman-*` veya `fix/suleyman-*` dalı Dev A dizinlerine veya `crates/ink-contracts/` / `docs/CONTRACTS.md`'ye dokunursa **CI KIRMIZI** döner!
      - `crates/ink-contracts/` veya `docs/CONTRACTS.md` değişikliği yalnızca `contract/*` dalından gelebilir!
   3. `docs/playbooks/CI_AND_WINDOWS_TO_IPAD_GUIDE.md:251` altına **GitHub Free Private Repo Uyarı Kutusu** ekle: Branch Protection'ın Free private repoda çalışmadığını, gerçek kilitleme için GitHub Education (ücretsiz Pro) / GitHub Pro ($4/ay) gerektiğini, Free planda ise `.github/workflows/pr-guard.yml` + insan onaylı PR incelemesine dayanıldığını açıkça yaz.

---

### `P-05` — `pr-reviewer` İnsan Onayı/CI Beklemeden Otomatik Merge Yapıyor + `handoff-releaser` Güvensiz `git add -A` Kullanıyor

1. **Karar:** `CONFIRMED`
2. **Kesin Kanıt:**
   - `.agents/skills/swarm-handoff-sync/SKILL.md:108-112`, `DEV_A_IMRAN_PLAYBOOK.md:18`, `DEV_B_SULEYMAN_PLAYBOOK.md:23`, `.agents/skills/pr-review/SKILL.md:10, 43`: `pr-reviewer` `gh pr review --approve` ardından doğrudan `gh pr merge <PR_NO> --squash --delete-branch` çalıştırır — ne insan onayı ister, ne `contract/*` ayrımı yapar, ne de `gh pr checks` ile GitHub Actions CI (`rust-ci.yml`, `ios-xcframework.yml`, `pr-guard.yml`) sonucunun yeşil olmasını bekler!
   - `.agents/skills/swarm-handoff-sync/SKILL.md:70` ve `docs/playbooks/CI_AND_WINDOWS_TO_IPAD_GUIDE.md:243`: `git add -A` kullanır — izlenmeyen yerel geçici dosyalar, test çıktıları veya yanlışlıkla oluşturulan sır/not dosyaları sessizce commit edilip pushlanabilir.
3. **Etki (Severity):** `P1` (İnsan denetimi ve macOS CI tamamlanmadan `main`'e kod birleştirme + yanlışlıkla izlenmeyen dosya/gizli veri sızdırma riski.)
4. **Kesin Çözüm Tasarımı (`@remediator` için talimat):**
   1. **`pr-reviewer` Güvenlik Kapısı** (`swarm-handoff-sync/SKILL.md`, `pr-review/SKILL.md`, `DEV_A_IMRAN_PLAYBOOK.md`, `DEV_B_SULEYMAN_PLAYBOOK.md`, `CI_AND_WINDOWS_TO_IPAD_GUIDE.md`):
      - Merge öncesi **`gh pr checks <PR_NO> --watch`** (tüm zorunlu CI kapıları yeşil) ZORUNLU olsun.
      - **`contract/*`, `Cargo.toml`, `.github/*`, `apple/project.yml`, `Info.plist`, `entitlements` PR'larında otomatik merge KESİNLİKLE YASAK** — `pr-reviewer` yalnızca inceleme özetini raporlar ve **geliştiriciden (İmran/Süleyman) açık insan onayı** bekler!
      - Rutin `feat/*` PR'larında dahi `pr-reviewer` önce inceleme özetini + CI durumunu kullanıcıya sunar; yalnızca kullanıcının açık onayıyla (veya kullanıcı açıkça "onaylıyorum, merge et" dediğinde) `gh pr merge <PR_NO> --squash --delete-branch` çalıştırır.
   2. **`git add -A` Yasağı** (`swarm-handoff-sync/SKILL.md:70`, `CI_AND_WINDOWS_TO_IPAD_GUIDE.md:243`):
      - `git add -A` yerine önce `git status --short` ile dosya listesini doğrula, ardından yalnızca göreve ait açık dosya yollarını (`git add <dosya1> <dosya2> docs/TASKBOARD.md docs/handoff/T-XXX.md`) stage et.

---

### `P-06` — Sprint 6 Ağır Dengesizliği + `TASKBOARD`/`00_MASTER` ile Playbook Sprint Çizelgeleri Arasında Çelişki

1. **Karar:** `CONFIRMED`
2. **Kesin Kanıt:**
   - `docs/00_MASTER_ARCHITECTURE.md:232-239` ve `docs/TASKBOARD.md:25-105`:
     - Dev A: S1=`T-001..T-006` (6), S2=`T-007..T-012` (6), S3=`T-013..T-016` (4), S4=`T-017..T-020` (4), S5=`T-021..T-023` (3), **S6=`Metal Trace QA` (0 görev!)**.
     - Dev B: S1=`T-024..T-026` (3), S2=`T-027..T-028` (2), S3=`T-029..T-031` (3), S4=`T-032..T-033` (2), S5=`T-034..T-036` (3), **S6=`T-037..T-042` (6 dev görev!)**.
   - **Ek Bulgu (Çapraz Çelişki):** `DEV_A_IMRAN_PLAYBOOK.md:47-54` ve `DEV_B_SULEYMAN_PLAYBOOK.md:56-63` zaten çok daha dengeli bir 6-sprint dağılımına sahip ama `TASKBOARD.md` ve `00_MASTER_ARCHITECTURE.md` ile tamamen uyuşmuyor:
     - `DEV_A_IMRAN_PLAYBOOK.md`: S1=`T-001..T-004` (4), S2=`T-005..T-008` (4), S3=`T-009..T-012` (4), S4=`T-013..T-016` (4), S5=`T-017..T-020` (4), S6=`T-021..T-023` (3).
     - `DEV_B_SULEYMAN_PLAYBOOK.md`: S1=`T-024..T-026` (3), S2=`T-027..T-028` (2), S3=`T-029..T-032` (4), S4=`T-033..T-036` (4), S5=`T-037..T-039` (3), S6=`T-040..T-042` (3).
3. **Etki (Severity):** `P1` (Planlama tutarsızlığı ve Sprint 6'da Dev B üzerinde 6 ağır özelliğin yığılması.)
4. **Kesin Çözüm Tasarımı (`@remediator` için talimat):**
   - `docs/TASKBOARD.md` (tüm 42 satırın `Sprint` sütunu) ve `docs/00_MASTER_ARCHITECTURE.md` §7 tablosunu **dengeli Playbook takvimiyle %100 eşitle**:
     - **S1:** Dev A `T-001..T-004` | Dev B `T-024..T-026`
     - **S2:** Dev A `T-005..T-008` | Dev B `T-027..T-028`
     - **S3:** Dev A `T-009..T-012` | Dev B `T-029..T-032`
     - **S4:** Dev A `T-013..T-016` | Dev B `T-033..T-036`
     - **S5:** Dev A `T-017..T-020` | Dev B `T-037..T-039`
     - **S6:** Dev A `T-021..T-023` (+ Metal Trace QA) | Dev B `T-040..T-042` (+ TestFlight RC)

---

### `P-07` — `Collab/` ve `TransferViaHTTP/` (ve `InkForgeTests/`, `scripts/`) `.agents/rules/ownership.md` Dosyasında Eksik

1. **Karar:** `CONFIRMED`
2. **Kesin Kanıt:**
   - `docs/playbooks/DEV_B_SULEYMAN_PLAYBOOK.md:8, 586, 590` ve `docs/specs/07_crdt_sync_cloud_and_collab.md:5, 818, 826`: Dev B `T-036` görevinde `apple/InkForgeApp/Collab/` ve `apple/InkForgeApp/TransferViaHTTP/` klasörlerine yazar.
   - `.agents/rules/ownership.md:26-31` ve `AGENTS.md:42`: Bu iki dizini **hiç listelemez**.
   - **Ek Bulgu:** Dev B'nin `T-029`, `T-030`, `T-037` görevleri `apple/InkForgeTests/` altına, Dev A'nın `T-013` görevi ise `scripts/` altına dosya yazar — bunlar da `ownership.md`'de eksiktir.
3. **Etki (Severity):** `P2` (`pr-reviewer` ve yeni `pr-guard.yml` bu dizinlerde yanlış sahiplik ihlali alarmı verir.)
4. **Kesin Çözüm Tasarımı (`@remediator` için talimat):**
   - `.agents/rules/ownership.md` ve `AGENTS.md:41-42` içine eksiksiz ekle:
     - **Dev B:** `apple/InkForgeApp/Collab/` (`T-036`), `apple/InkForgeApp/TransferViaHTTP/` (`T-036`), `apple/InkForgeTests/DevB/` (veya `Pdf*`/`Office*`/`Audio*`/`Study*Tests.swift`).
     - **Dev A:** `scripts/build_xcframework.sh`, `scripts/build_android_so.sh` (`T-013`), `apple/InkForgeTests/DevA/` (veya `Metal*`/`Canvas*`/`Input*Tests.swift`).
     - **ORTAK:** `apple/project.yml`, `apple/InkForgeApp/{Info.plist,InkForgeApp.entitlements,InkForgeApp.swift}`, `crates/ink-ffi/{Cargo.toml,src/lib.rs}`, `docs/handoff/` (her görev kendi `T-XXX.md` dosyasını açar).

---

## 4. 🟡 KOD VE YAPILANDIRMA HATALARI (`B-01` .. `B-07`)

### `B-01` — `PackageManifest` `#[serde(rename_all = "camelCase")]` ve 4 Alandan Yoksun *(Dosya Yolu Düzeltmesi ile)*

1. **Karar:** `PARTIAL / NUANCED` *(İçerik **%100 DOĞRULANDI**, ancak harici denetim dosya yolunu yanlışlıkla `crates/ink-contracts/src/lib.rs` olarak belirtmiş — gerçek konum `crates/ink-doc/src/lib.rs:14-22`'dir!)*
2. **Kesin Kanıt:**
   - `crates/ink-doc/src/lib.rs:14-22`:
     ```rust
     #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
     pub struct PackageManifest {
         pub format_version: u32,
         pub min_reader: u32,
         pub writer_version: String,
         pub page_count: u32,
         pub pdf_count: u32,
         pub audio_count: u32,
     }
     ```
   - `docs/CONTRACTS.md:478-490` (`manifest.lnm` JSON): `camelCase` anahtarlar kullanır ve şu 4 alanı zorunlu kılar: `"format": "lnote-packageV2"`, `"documentId"`, `"writtenAt"`, `"encryptedVault"`.
   - `docs/specs/05_document_format_storage_and_undo.md:150-164` aynı yapıyı `LnoteManifest` adıyla `#[serde(rename_all = "camelCase")]` + `schema_checksum` ile tanımlar (3 yönlü ad/şema sapması!).
3. **Etki (Severity):** `P1` (`manifest.lnm` JSON serileştirmesi `CONTRACTS.md` ile uyumsuz.)
4. **Kesin Çözüm Tasarımı (`@remediator` için talimat):**
   - `crates/ink-doc/src/lib.rs` içindeki `PackageManifest` yapısına `#[serde(rename_all = "camelCase")]` ekle ve eksik 4 zorunlu alanı (`format: String`, `document_id: String`, `written_at: String`, `encrypted_vault: bool`) + opsiyonel `#[serde(default, skip_serializing_if = "Option::is_none")] pub schema_checksum: Option<String>` ekle (`pub const FORMAT_ID: &str = "lnote-packageV2";`, `pub type LnoteManifest = PackageManifest;`).
   - `crates/ink-doc/src/lib.rs` testlerine `manifest_serializes_to_contracts_camel_case_json` testi ekleyip `serde_json::to_value` ile `"format"`, `"formatVersion"`, `"minReader"`, `"writerVersion"`, `"documentId"`, `"writtenAt"`, `"pageCount"`, `"pdfCount"`, `"audioCount"`, `"encryptedVault"` anahtarlarını doğrula.

---

### `B-02` — `tick_hlc` `saturating_add(1)` Monotonluğu Kırıyor, `receive_hlc` Yok, `replica_id` vs `actor_id` Belirsiz

1. **Karar:** `CONFIRMED` *(Nüans: `replica_id` vs `actor_id` ayrımı `Spec 07:78-81`'de kasıtlı tasarlanmış — cihaz vs kullanıcı kimliği — ancak `CONTRACTS.md` ve `ink-contracts` içinde belgelenmemiş!)*
2. **Kesin Kanıt:**
   - `crates/ink-crdt/src/lib.rs:19`: `logical: prev.logical.saturating_add(1)` → `prev.logical == u16::MAX` (65535) ve `now_wall_ms <= prev.wall_ms` olduğunda `tick_hlc` aynı `HlcTimestamp` değerini tekrar döndürür (`new == prev`), kesin monotonluk bozulur!
   - `crates/ink-crdt/src/lib.rs`: uzaktan gelen `HlcTimestamp` birleştirme fonksiyonu (`receive_hlc` / `observe`) yok (`Spec 07:108-112`'de tanımlı olmasına rağmen starter crate'e konulmamış).
   - `crates/ink-contracts/src/lib.rs:160-172` ve `docs/CONTRACTS.md:543-558`: `HlcTimestamp.replica_id` ile `OpId.actor_id` arasındaki fark açıklanmamış.
3. **Etki (Severity):** `P1` (Saat sapması + yüksek işlem patlamasında CRDT `OpId` çakışması riski.)
4. **Kesin Çözüm Tasarımı (`@remediator` için talimat):**
   1. `crates/ink-crdt/src/lib.rs`:
      - `pub const MAX_HLC_DRIFT_MS: u64 = 60_000;` ekle.
      - `tick_hlc(prev: HlcTimestamp, now_wall_ms: u64) -> Result<HlcTimestamp, InkCoreError>` olarak değiştir; `prev.logical.checked_add(1)` taşarsa `Err(InkCoreError::CrdtMergeError { detail: ... })` döndür.
      - `pub fn receive_hlc(local: HlcTimestamp, remote: HlcTimestamp, now_wall_ms: u64) -> Result<HlcTimestamp, InkCoreError>` ekle: önce `remote.wall_ms > now_wall_ms.saturating_add(MAX_HLC_DRIFT_MS)` sapma reddi, ardından standart HLC merge (`max_wall = local.wall_ms.max(remote.wall_ms).max(now_wall_ms)` + 4 durumlu `checked_add(1)` mantıksal saat güncellemesi, `replica_id: local.replica_id`).
      - Taşma (`u16::MAX`), ileri saat sapması (`> 60_000 ms`) ve uzak saat ileri birleştirme birim testleri ekle.
   2. `crates/ink-contracts/src/lib.rs:158-172` ve `docs/CONTRACTS.md:541-558`: `replica_id` = cihaz/oturum benzersiz eşitlik bozucu kimliği, `actor_id` = kullanıcı/yazar kimliği (`ScopedUndoManager` aynı kullanıcının çoklu cihazdaki işlemlerini kapsar, işbirlikçilere dokunmaz) şeklinde net doc yorumları ekle.

---

### `B-03` — `ink_push_samples` Sıcak Yolda Sınırsız `Vec` Büyütüyor + `BufferTooSmall` Kilitlenme Nüansı

1. **Karar:** `PARTIAL / NUANCED`
2. **Kesin Kanıt:**
   - **Doğrulanan Kısım (Sıcak Yolda Heap Tahsisi & Sınırsız Büyüme):** `crates/ink-ffi/src/lib.rs:26` `pending: Vec::with_capacity(256)` ayırır; satır `97` `engine.pending.extend_from_slice(batch)` ise hiçbir tavan kontrolü yapmadan 256 örneği aşar aşmaz sıcak yolda **heap yeniden tahsisi** yapar (`.agents/rules/architecture.md:14` ihlali!).
   - **Nüanslı Kısım (`BufferTooSmall` Durumunda `pending` Korunması):** `crates/ink-ffi/src/lib.rs:126-131, 164-169` `BufferTooSmall` dönerken `pending.clear()` çağırmaz. Harici denetim bunu doğrudan hata olarak etiketlemiş olsa da `docs/specs/03_rust_c_abi_and_metal3_renderer.md:366, 385` incelendiğinde bunun **kasıtlı grow-and-retry tasarımı** olduğu görülür (`"out_cap = 2 verildiğinde BufferTooSmall döner; dahili motor durumu bozulmadan büyük tamponla tekrar çağrıldığında tüm köşeler eksiksiz yazılır"`). **Ancak** `pending` üst sınırı yoksa ve `ink_stroke_cancel` temizleme yolu implemente değilse, çağıran tamponu büyütmediğinde kalıcı hata kilidi (latch) oluşur!
3. **Etki (Severity):** `P1` (240 Hz sıcak yolda gizli heap tahsisi + kontrolsüz bellek büyümesi.)
4. **Kesin Çözüm Tasarımı (`@remediator` için talimat):**
   - `crates/ink-ffi/src/hot_path.rs` içinde:
     1. `InkEngine` içinde `max_pending_capacity: usize` (`max_vertex_capacity.max(256)`) sabit tavanıyla `Vec::with_capacity(max_pending_capacity)` tek seferde `ink_engine_create`'te ayrılır.
     2. `ink_push_samples` içinde `if engine.pending.len().saturating_add(sample_count) > engine.max_pending_capacity` ise heap büyütmeden `engine.last_error = InkFfiStatus::BufferTooSmall; return InkFfiStatus::BufferTooSmall;` döner (**0 sıcak-yol heap tahsisi garantisi!**).
     3. `ink_tessellate_into` ve `ink_tessellate_ribbon_into` `BufferTooSmall` durumunda `pending`'i korur (`Spec 03:385` grow-and-retry sözleşmesi korunur), **VE** `ink_stroke_cancel(eng)` implemente edilerek `engine.pending.clear(); engine.last_error = InkFfiStatus::Ok;` temizleme çıkış kapısı sağlanır.
     4. Hem `buffer_too_small_recovers_on_larger_retry` hem `push_samples_rejects_overflow_without_realloc` hem de `stroke_cancel_clears_pending_latch` testlerini ekle.

---

### `B-04` — `Cargo.lock` `.gitignore` İçinde Ama CI `paths:` Tetikleyicisinde Referans Ediliyor

1. **Karar:** `CONFIRMED`
2. **Kesin Kanıt:**
   - `.gitignore:8`: `Cargo.lock`
   - `.github/workflows/rust-ci.yml:8`: `- "Cargo.lock"`
   - `.github/workflows/ios-xcframework.yml:10`: `- "Cargo.lock"`
   - `Test-Path Cargo.lock` = `False` (depoda kilit dosyası yok!).
   - Workspace `ink-ffi` (`staticlib`/`cdylib`) ve `ink-sandbox` (binary) son ürünlerini ürettiği için Cargo resmi politikası `Cargo.lock`'un commit edilmesini gerektirir (reproducible build + `Swatinem/rust-cache@v2` kararlı önbellek anahtarı).
3. **Etki (Severity):** `P1` (Dev A, Dev B ve CI arasında bağımlılık sürümü kayması riski.)
4. **Kesin Çözüm Tasarımı (`@remediator` için talimat):**
   - `.gitignore:8` içindeki `Cargo.lock` satırını sil.
   - `docs/playbooks/CI_AND_WINDOWS_TO_IPAD_GUIDE.md` içine Day-1 smoke test sonrası oluşan `Cargo.lock` dosyasının commit edileceğini not et (`cargo` bu sandbox'ta kurulu olmadığından, ilk yerel Rust kurulumunda veya CI'da oluşturulup commit edilecek).

---

### `B-05` — `.cargo/config.toml` İçindeki `target-cpu=apple-a14` iPadOS 17/18 Destekli A10/A10X/A12/A13 iPad'lerde `SIGILL` Çökmesi Yapar

1. **Karar:** `CONFIRMED` *(Hatta denetimin söylediğinden daha geniş etki!)*
2. **Kesin Kanıt:**
   - `.cargo/config.toml:11-15`:
     ```toml
     [target.aarch64-apple-ios]
     rustflags = [
         "-C", "target-cpu=apple-a14",
         "-C", "relocation-model=pic",
     ]
     ```
   - `.github/workflows/ios-xcframework.yml:30`: `IPHONEOS_DEPLOYMENT_TARGET: "17.0"`.
   - **Web Doğrulaması (Apple iPadOS 17/18 uyumluluk listesi & LLVM ARM64 ISA):**
     - iPadOS 17 şu **A14-öncesi** iPad'leri resmen destekler: iPad 6./7. nesil (**A10**), iPad Pro 2017 (**A10X**), iPad Air 3 / mini 5 / iPad 8. nesil (**A12**), iPad Pro 2018 (**A12X**), iPad Pro 2020 (**A12Z**), iPad 9. nesil (**A13**). (iPadOS 18 bile A10, A12/A12X/A12Z ve A13 iPad'leri destekler!)
     - `-C target-cpu=apple-a14`, ARMv8.4/v8.5-A yönergeleri ürettiği için A10/A12/A13 yongalı iPad'lerde çalışma zamanında anında **`SIGILL` (Illegal Instruction)** ile uygulamayı çökertir!
3. **Etki (Severity):** `P0` (Öğrencilerin en yaygın kullandığı iPad 8/9 ve iPad Pro 2018/2020 cihazlarında anında `SIGILL` çökmesi!)
4. **Kesin Çözüm Tasarımı (`@remediator` için talimat):**
   - `.cargo/config.toml:13` satırındaki `"-C", "target-cpu=apple-a14",` bayrağını **tamamen kaldır** (yalnızca `"-C", "relocation-model=pic"` kalsın). Standart `aarch64-apple-ios` hedefi zaten 128-bit ARM64 NEON SIMD'yi varsayılan olarak etkinleştirir ve tüm 64-bit iPad'lerde güvenle çalışır.

---

### `B-06` — `.github/workflows/ios-xcframework.yml` PR Path Filtresi `ink-math`, `ink-brushes`, `ink-eraser` ve Soğuk Crate'leri Atlıyor

1. **Karar:** `CONFIRMED`
2. **Kesin Kanıt:**
   - `.github/workflows/ios-xcframework.yml:15-21`:
     ```yaml
     pull_request:
       branches: [main]
       paths:
         - "crates/ink-contracts/**"
         - "crates/ink-ffi/**"
         - "apple/**"
         - ".github/workflows/ios-xcframework.yml"
     ```
   - `ink-ffi`'nin doğrudan bağlı olduğu `ink-math`, `ink-brushes`, `ink-eraser` (ve `C-05` sonrası `ink-doc`, `ink-storage`, `ink-crdt`, `ink-sync`, `ink-study`), ayrıca `Cargo.toml`, `Cargo.lock` ve `.cargo/**` PR filtresinde yok! Bu crate'lerde iOS cross-compile'ı kıran veya 15 MB boyut kapısını aşan bir PR `main`'e merge edilene dek yakalanmaz.
3. **Etki (Severity):** `P1` (`main` dalının iOS derlemesinin sessizce kırılması.)
4. **Kesin Çözüm Tasarımı (`@remediator` için talimat):**
   - `.github/workflows/ios-xcframework.yml:17-21` `pull_request.paths` listesini şu şekilde genişlet:
     ```yaml
     paths:
       - "Cargo.toml"
       - "Cargo.lock"
       - ".cargo/**"
       - "crates/**"
       - "!crates/ink-sandbox/**"
       - "apple/**"
       - ".github/workflows/ios-xcframework.yml"
     ```

---

### `B-07` — Doküman/Kod Uyuşmazlıkları (`hot_path`/`cold_path`, `const_assert!`, `indexing_slicing`, `postcard` vs `bincode`)

1. **Karar:** `CONFIRMED` (4 alt bulgunun 4'ü de doğrulandı.)
2. **Kesin Kanıt:**
   - **`hot_path.rs` / `cold_path.rs` vs `lib.rs`:** `docs/CONTRACTS.md:12, 204, 354` ve `.agents/rules/ownership.md:45-46` `crates/ink-ffi/src/{hot_path,cold_path}.rs` yollarını belirtir; gerçekte yalnızca `crates/ink-ffi/src/lib.rs` mevcut. (`CONTRACTS.md:16` ayrıca `crates/ink-contracts/src/hot_path.rs` der, gerçekte `lib.rs` var.)
   - **`const_assert!` vs Runtime Test:** `docs/CONTRACTS.md:18, 54-193` derleme zamanı `const_assert!` iddiasında (yorum satırı olarak); `crates/ink-contracts/src/lib.rs:275-293` ise yalnızca `#[test]` runtime kontrolü yapıyor.
   - **Eksik `#![deny(clippy::indexing_slicing)]`:** `AGENTS.md:106` ve `Spec 01:36, 331` sıcak-yol crate'lerinde zorunlu kılar; ancak ne `Cargo.toml` ne de herhangi bir `.rs` dosyasında `indexing_slicing` (veya `unwrap_used`/`expect_used`) tanımlıdır.
   - **`postcard` vs `bincode`:** `docs/CONTRACTS.md:621`, `docs/specs/07_crdt_sync_cloud_and_collab.md:813, 853` ve `DEV_B_SULEYMAN_PLAYBOOK.md:583` `postcard` kullanır; ancak `Cargo.toml:47` yalnızca `bincode = "1.3"` içerir (`postcard` yok!).
3. **Etki (Severity):** `P2` (Doküman-kod sürüklenmesi, sıcak-yol lint korumasının aktif olmaması.)
4. **Kesin Çözüm Tasarımı (`@remediator` için talimat):**
   1. `C-05` ile birlikte `crates/ink-ffi/src/{lib.rs, hot_path.rs, cold_path.rs}` ayrımını hemen uygula; `docs/CONTRACTS.md:16`'yı `crates/ink-contracts/src/lib.rs` olarak hizala.
   2. `crates/ink-contracts/src/lib.rs` içine tüm 9 `#[repr(C)]` yapısı (`EraserSplitDescriptorC` dahil) için saf Rust derleme-zamanı kilitleri (`const _: () = assert!(core::mem::size_of::<...>() == ...);` ve `align_of`) ekle; `docs/CONTRACTS.md` içindeki yorumlu `// const_assert!` satırlarını `const _: () = assert!(...);` biçimine güncelle.
   3. `crates/ink-contracts/src/lib.rs`, `crates/ink-math/src/lib.rs`, `crates/ink-brushes/src/lib.rs`, `crates/ink-eraser/src/lib.rs` ve `crates/ink-ffi/src/lib.rs` başlarına şu lint kalkanını ekle:
      ```rust
      #![cfg_attr(
          not(test),
          deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used)
      )]
      ```
      *(Not: `crates/ink-ffi/src/bin/uniffi_bindgen.rs` ayrı binary olduğu için etkilenmez; mevcut 5 crate kaynak kodu zaten üretim yolunda indeksleme/`unwrap`/`expect` kullanmıyor — `clippy` yeşil kalacaktır!)*
   4. Kök `Cargo.toml` `[workspace.dependencies]` içine `postcard = { version = "1.1", features = ["use-std"] }` ekle (ve `bincode` ile birlikte kullanım sınırını yorumla: `postcard` = CRDT/WS kompakt varint çerçeveleri `ink-crdt`/`ink-sync`, `bincode` = yalnızca gerektiğinde dahili önbellek; tercihen `ink-doc`'ta da gereksizse `bincode`'u koru ama `postcard`'ı mutlaka workspace'e ekle).

---

## 5. ⚠️ DOĞRULAMA DÜRÜSTLÜĞÜ VE META BULGULAR (`M-01` .. `M-03`)

### `M-01` — `VERIFICATION_REPORT.md` "100% Verified / 15/15 FFI / Bit-for-Bit" İddiası ve Yerel `cargo test` Eksikliği

1. **Karar:** `PARTIAL / NUANCED`
2. **Kesin Kanıt:**
   - `docs/VERIFICATION_REPORT.md:67` aslında *"CONTRACTS.md & Spec 03 (15/15); Day-1 core slice active in ink-ffi"* diyerek 15 fonksiyonun tamamının `ink-ffi`'de olmadığını ima etmiştir.
   - **Ancak** satır `7` (*"100% Verified"*), satır `44` (*"8 `#[repr(C)]` hot-path structs + 15 `extern "C"` fns ... PASS (bit-for-bit aligned)"*) ve satır `51` (*"bit-for-bit synchronized with ... ink-ffi"*) aşırı iddialıdır:
     - `crates/ink-ffi/src/lib.rs` içinde yalnızca **7** `extern "C"` fonksiyonu vardır (ve `ink_core_abi_version` `CONTRACTS.md`'de yoktu, yani `CONTRACTS.md` §3'teki 15 fonksiyondan yalnızca **6/15** implemente idi).
     - Bu Windows makinede `cargo`/`rustc` kurulu değildir (`Get-Command cargo, rustc` boş); Rev 2 (`01c3270`) raporu yerel `cargo clippy`/`cargo test` koşulmadan yazılmıştır ve hemen ardından GitHub Actions CI **3 gerçek hata** yakalamıştır (`117688d` `clippy::doc_markdown`, `369f840` `clippy::borrow_as_ptr`, `fd914ac` `.so`/`.dll` boyut kapısı).
3. **Etki (Severity):** `P2` (Doğrulama raporlarına güven ve `.agents/skills/verification-before-completion/SKILL.md` ilkesine sadakat.)
4. **Kesin Çözüm Tasarımı (`@final-verifier` için talimat — `@remediator` bu dosyaya dokunmaz!):**
   - Tüm remediation düzeltmeleri ve canlı GitHub Actions CI koşuları tamamlandıktan sonra **`@final-verifier`**, `docs/VERIFICATION_REPORT.md` dosyasını **Rev 3** olarak dürüstçe günceller:
     - **Sözleşme/Spec kapsamı** ile **Day-0 uygulanan Rust stub sayısı**nı iki ayrı sütunda kesin sayılarla göster.
     - Yerel statik doğrulamalar (Python TOML/YAML/link/fence/regex) ile **canlı GitHub Actions CI Run ID'leri** (`rust-ci.yml`, `ios-xcframework.yml`, `pr-guard.yml`) üzerinde geçen gerçek `cargo fmt`/`clippy`/`test` & XcodeGen/XCFramework sonuçlarını açıkça ayır; yerel makinede `cargo` kurulu olmadığını dürüstçe belirt.

---

### `M-02` — Apple `PKStrokeRecognizer`, `DictationTranscriber`/`SpeechTranscriber` ve `FoundationModels` Gerçek OS Kullanılabilirliği

1. **Karar:** `PARTIAL / NUANCED` *(Harici denetimin bu API'lerin "var olmadığı / halüsinasyon olduğu" şüphesi **YANLIŞ POZİTİF**tir — web doğrulaması her üçünün de gerçek Apple API'leri olduğunu kanıtladı! Ancak SDK derleme koruması, uzun ders kaydında `SpeechTranscriber` seçimi ve minimum iOS sürümü tutarlılığı konusunda gerçek düzeltmeler gerekiyor.)*
2. **Kesin Kanıt (Web Doğrulaması + Repo Karşılaştırması):**
   - **`PencilKit.PKStrokeRecognizer`:** **GERÇEK Apple API** (WWDC *"Read between the strokes with PencilKit"*, `actor PKStrokeRecognizer`). Resmi kullanılabilirlik: **iOS / iPadOS 27.0+**, macOS 27.0+, visionOS 27.0+.
     - `docs/specs/08_audio_ocr_ai_math_and_study.md:376-377` bunu **doğru şekilde `iOS 27+`** olarak belirtmiş ve iOS 18+ için `Vision.VNRecognizeTextRequest` yedeğini tanımlamış!
     - *Eksik:* `DEV_B_SULEYMAN_PLAYBOOK.md:717` ve `Spec 08:399` Xcode 16/26 SDK'larında (iOS 27 SDK öncesi `macos-15` CI runner'da!) derleme kırılmasını önleyecek `#if compiler(...)` / `if #available(iOS 27.0, *)` + SDK korumasını açıkça zorunlu kılmıyor.
   - **`Speech.DictationTranscriber` & `Speech.SpeechTranscriber` & `SpeechAnalyzer`:** **GERÇEK Apple API'leri** (WWDC 2025). Resmi kullanılabilirlik: **iOS / iPadOS 26.0+**, macOS 26.0+, visionOS 26.0+.
     - `docs/specs/08_audio_ocr_ai_math_and_study.md:237, 339` ve `DEV_B_SULEYMAN_PLAYBOOK.md:671` **doğru şekilde `iOS 26+`** olarak belirtmiş ve `SFSpeechRecognizer` yedeğini koymuş!
     - *Gerçek Teknik Kusur:* Apple WWDC 2025 tasarımında **`SpeechTranscriber`** uzun ders/toplantı kayıtları (*long-form audio*) için, **`DictationTranscriber`** ise kısa dikte/arama (*short utterances*) içindir! `Spec 08:339` şu an 1–2 saatlik ders kaydı için `DictationTranscriber(locale:, preset: .shortDictation)` öneriyor — uzun derslerde **`SpeechTranscriber`** kullanılmalıdır!
   - **`FoundationModels`:** **GERÇEK Apple API** (WWDC 2025, **iOS / iPadOS 26.0+**, Apple Intelligence destekli M-serisi iPad'ler). `Spec 08:601, 675` `#if canImport(FoundationModels)` + weak-link ile doğru tasarlanmış.
   - **Minimum OS Sürümü Uyumsuzluğu:** `ios-xcframework.yml:30` `IPHONEOS_DEPLOYMENT_TARGET: "17.0"` iken `00_MASTER_ARCHITECTURE.md:4` `"iPadOS 18+ Birincil"` ve `Spec 08:237, 377` `"iOS 18+"` fallback diyor (`17.0` desteklenecekse `SFSpeechRecognizer` ve `VNRecognizeTextRequest` zaten iOS 17+ destekler; `UIUpdateLink` ise `Spec 04:30`'da zaten iOS 17 `CADisplayLink` yedeğine sahip).
3. **Etki (Severity):** `P2` (`macos-15` CI derleme uyumluluğu ve uzun ders STT doğruluğu.)
4. **Kesin Çözüm Tasarımı (`@remediator` için talimat):**
   1. `docs/specs/08_audio_ocr_ai_math_and_study.md` (`T-038`: satır 225, 237, 339) ve `DEV_B_SULEYMAN_PLAYBOOK.md:671`:
      - iOS 26+ uzun ders kaydı birincil motorunu **`SpeechAnalyzer` + `SpeechTranscriber`** olarak güncelle (`DictationTranscriber` yalnızca kısa dikte/arama için opsiyonel).
      - iOS 17–25 yedeğini `SFSpeechRecognizer` 50s-rollover olarak işaretle.
   2. `docs/specs/08_audio_ocr_ai_math_and_study.md` (`T-038`, `T-039`, `T-040`) ve `DEV_B_SULEYMAN_PLAYBOOK.md`:
      - Tüm iOS 26+ (`SpeechTranscriber`, `DictationTranscriber`, `FoundationModels`, `TranslationSession`) ve iOS 27+ (`PKStrokeRecognizer`) sembollerinin **`if #available(iOS 26.0, *)` / `if #available(iOS 27.0, *)` + derleme-zamanı SDK koruması** ile sarılacağını, böylece `macos-15` / Xcode 16 SDK'sında sıfır hata ile derleneceğini zorunlu kural olarak yaz.
   3. `docs/00_MASTER_ARCHITECTURE.md:4`, `docs/specs/08_audio_ocr_ai_math_and_study.md`, `apple/project.yml` ve `.github/workflows/ios-xcframework.yml:30`: Minimum dağıtım hedefini **`iPadOS 17.0`** olarak tekilleştir (`iPadOS 18+` `UIUpdateLink` hızlı yol; `iPadOS 26+` `FoundationModels`/`SpeechTranscriber`; `iPadOS 27+` `PKStrokeRecognizer` — aşamalı zenginleştirme!).

---

### `M-03` — `gemini-4-neon-high` Model Adının 15 Dosyada 246 Satırda Sabit Kodlanması

1. **Karar:** `CONFIRMED`
2. **Kesin Kanıt:**
   - Tam repo taraması sonucu `gemini-4-neon-high` dizesi tam **246 satırda / 15 dosyada** sabit kodlanmıştır: `DEV_B_SULEYMAN_PLAYBOOK.md` (117), `DEV_A_IMRAN_PLAYBOOK.md` (77), `.agents/skills/swarm-task-execution/SKILL.md` (14), `AGENTS.md` (10), `README.md` (8), `VERIFICATION_REPORT.md` (4), `swarm-handoff-sync/SKILL.md` (4), diğer 4 skill (2'şer = 8), `HANDOFF_LOG.md` / `CI_AND_WINDOWS_TO_IPAD_GUIDE.md` / `TASKBOARD.md` / `00_MASTER_ARCHITECTURE.md` (1'er = 4).
   - Model adı değiştiğinde veya kota nedeniyle yedek modele geçildiğinde 246 noktayı güncellemek kırılgan ve bakım maliyeti yüksektir.
3. **Etki (Severity):** `P2` (Konfigürasyon kırılganlığı; bakım borcu.)
4. **Kesin Çözüm Tasarımı (`@remediator` için talimat):**
   1. Tek doğruluk kaynağı olarak **`.agents/model-policy.json`** oluştur:
      ```json
      {
        "default_swarm_model": "gemini-4-neon-high",
        "fallback_on_quota": "coordinator-default",
        "enforced_roles": ["impl-*", "code-verifier", "handoff-releaser", "pr-reviewer"]
      }
      ```
   2. `AGENTS.md` §5 ve `.agents/skills/swarm-task-execution/SKILL.md` §1'de tek doğruluk kaynağının **`.agents/model-policy.json`** olduğunu tanımla (koordinatör tüm alt ajanların modelini bu dosyadaki `default_swarm_model` alanından okur).
   3. `DEV_A_IMRAN_PLAYBOOK.md` ve `DEV_B_SULEYMAN_PLAYBOOK.md` içindeki 42 görev promptunda ve diğer skill/dokümanlarda 200+ tekrar eden sabit model dizelerini `.agents/model-policy.json` (`default_swarm_model`) referansına dönüştür (böylece ileride tek satırlık JSON değişikliği tüm 42 prompta anında yansır!).

---

## 6. `@remediator` İçin Önerilen Uygulama Sırası (Bağımlılık Sıralı)

1. **Dalga 1 — Rust Çekirdek & Sözleşmeler (`P0` + `P1` + `P2` Kod):**
   - `Cargo.toml` (`panic = "unwind"`, `uniffi`, `postcard`), `.cargo/config.toml` (`apple-a14` kaldır), `.gitignore` (`Cargo.lock` çıkar, `apple/*.xcodeproj/` ekle).
   - `crates/ink-contracts/src/lib.rs` (`EraserSplitDescriptorC`, `stroke_id` LE/BE yardımcıları, `pack_premul_rgba8`/`unpack_premul_rgba8`, `encode_brush_blob`/`decode_brush_blob`, `const _: () = assert!`, `#![deny(...)]`, `HlcTimestamp`/`OpId` doc yorumları).
   - `crates/ink-ffi/{Cargo.toml, cbindgen.toml, src/{lib.rs, hot_path.rs, cold_path.rs, bin/uniffi_bindgen.rs}}` (yeni 6 C-ABI stub + sabit kapasite + `ink_stroke_cancel` + `UniFFI` soğuk yol + panik/kapasite/retry testleri).
   - `crates/ink-doc/src/lib.rs` (`PackageManifest` camelCase + 4 eksik alan + JSON testi), `crates/ink-crdt/src/lib.rs` (`tick_hlc` `Result`, `receive_hlc` + drift/overflow testleri), `crates/{ink-math,ink-brushes,ink-eraser}/src/lib.rs` (`#![deny(...)]`).
2. **Dalga 2 — Apple XcodeGen & CI/CD (`C-04`, `C-05`, `P-04`, `B-06`):**
   - `apple/project.yml`, `apple/InkForgeApp/{InkForgeApp.swift, Info.plist, InkForgeApp.entitlements}`, `apple/InkForgeTests/InkForgeSmokeTests.swift`.
   - `.github/CODEOWNERS`, `.github/workflows/pr-guard.yml`, `.github/workflows/ios-xcframework.yml` (`uniffi-bindgen` + `xcodegen` + PR paths), `.github/workflows/rust-ci.yml` (`cargo test --release -p ink-ffi`).
3. **Dalga 3 — Yönetişim, Süreç, Spec & Playbook Hizalama (`P-01..P-07`, `M-01..M-03`):**
   - `.agents/model-policy.json`, `.agents/rules/{ownership.md, architecture.md}`, `.agents/skills/{swarm-handoff-sync, swarm-task-execution, pr-review}/SKILL.md`, `AGENTS.md`.
   - `docs/CONTRACTS.md`, `docs/TASKBOARD.md`, `docs/00_MASTER_ARCHITECTURE.md`, `docs/handoff/{README.md, T-000.md}` (+ `docs/HANDOFF_LOG.md` yönlendirme güncellemesi).
   - `docs/specs/{01, 03, 05, 08}_*.md`, `docs/playbooks/{DEV_A_IMRAN, DEV_B_SULEYMAN, CI_AND_WINDOWS_TO_IPAD_GUIDE}.md`.
   - Final (`@final-verifier`): `docs/VERIFICATION_REPORT.md` (Rev 3 — dürüst statik + canlı CI Run ID doğrulaması).
