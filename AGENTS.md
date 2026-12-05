# `AGENTS.md` — InkForge Notes Ortak AI Anayasası

> **Bu dosya, hem Dev A (Imran) hem Dev B (Friend)'in Antigravity oturumları tarafından otomatik yüklenen bağlayıcı mühendislik anayasasıdır.**
> Herhangi bir kod yazmadan, test koşmadan veya PR açmadan önce bu anayasaya ve `.agents/rules/` altındaki kurallara %100 uymak zorunludur.

---

## 1. Proje Kimliği ve Temel Mimari

- **Proje:** `inkforge-notes` — iPadOS-öncelikli, Android-hazır, ultra düşük gecikmeli (`<= 8.33 ms`) temiz-oda dijital not alma uygulaması.
- **Mimari:** **Saf Rust Çekirdek (`crates/*`, ~%75–80 kod)** + **İnce Swift 6 / Metal 3 / SwiftUI iPadOS Kabuğu (`apple/*`, ~%20–25 kod)**.
- **Ekip Modeli:** 2 geliştirici (**Dev A: Imran**, **Dev B: Friend**), ikisi de **Windows PC** ve ayrı Antigravity (Gemini Pro) hesaplarıyla paralel çalışır; iOS derlemeleri GitHub Actions `macos-15` veya ortak Mac mini üzerinden yürütülür.
- **Tek Doğruluk Kaynakları (Source of Truth):**
  - Mimari: [`docs/00_MASTER_ARCHITECTURE.md`](docs/00_MASTER_ARCHITECTURE.md)
  - Teknik Sözleşmeler: [`docs/CONTRACTS.md`](docs/CONTRACTS.md)
  - Görev Tahtası (`T-001`..`T-042`): [`docs/TASKBOARD.md`](docs/TASKBOARD.md)
  - Görev Spesifikasyonları: `docs/specs/01_*.md` .. `08_*.md`
  - Günlük Devir: [`docs/HANDOFF_LOG.md`](docs/HANDOFF_LOG.md)

---

## 2. Tartışmaya Kapalı Temiz-Oda ve Mimari Değişmezler (Hard Invariants)

Ayrıntıları [`.agents/rules/architecture.md`](.agents/rules/architecture.md) içinde zorunlu kural olarak tanımlanan bu ilkeler **hiçbir PR'da esnetilemez**:

1. **%100 Clean-Room Hijyeni:** Hiçbir üçüncü parti uygulamadan kopyalanmış kod, decompile dökümü, tescilli varlık, DRM/IAP atlatması veya gömülü API anahtarı/sertifika depoya **ASLA** girmez.
2. **120 Hz / 1-Kare Cam Gecikmesi (`<= 8.33 ms`):** Apple Pencil 240 Hz sıcak yolunda (`InkTouchView` -> `ink-ffi` -> `ink-math`/`ink-brushes`/`ink-eraser` -> `MTLBuffer` -> Metal 3):
   - **Sıfır heap tahsisi**, **sıfır `UniFFI`**, **sıfır JSON/Protobuf serileştirmesi**.
   - Yalnızca `#[repr(C)]` + `extern "C"` (`~2–5 ns`) ve Apple Silicon `.storageModeShared` üçlü `MTLBuffer` halkasına doğrudan yazım.
   - Her `extern "C"` giriş noktasında `std::panic::catch_unwind` ve `out_cap` sınır kontrolü zorunludur.
3. **iPad'de `wgpu` / `Vello` YASAKTIR:** GPU sunumu doğrudan Swift 6 + Metal 3 + iPadOS 18+ `UIUpdateLink` üzerinden yapılır. (`wgpu`/`Vello` +1–2 kare gecikme ve +10–15 MB boyut ekler.)
4. **Sıfır Gömülü ML Ağırlığı & `< 45 MB` Paket Tavanı:** `.mlmodelc`, `.gguf`, gömülü CPython (`44 MiB`), monolitik OpenCV (`19 MB`) veya statik 324 PDF şablonu depoya/ana pakete eklenemez. Şekil/karalama algılama `%100` saf geometridir (`< 0.5 ms`); AI ve OCR Apple yerel çerçeveleri (`FoundationModels`, `Vision`, `PKStrokeRecognizer`, `Speech`) + ince SSE istemcisi veya on-demand paketlerle çalışır.
5. **Ana İş Parçacığı ve Bellek Zırhı:** Ana iş parçacığında disk I/O, SQLite sorgusu, PDF XObject çözümü, OCR veya ağır poligon kesişimi YASAKTIR (`Watchdog 0.4 s`, `MainThreadTripwire`). Tekil bitmap `os_proc_available_memory() / 4` ve `16,384 px / 100 MP` tavanını aşamaz.
6. **Gelecek Android Hazırlığı:** `crates/*` (yalnızca `ink-sandbox` hariç) `%100` Apple bağımsız kalır; tüm native hedefler `16 KB` (`0x4000`) ELF `PT_LOAD` hizalamasıyla uyumludur.

---

## 3. Sahiplik Sınırları ve Dal / PR İş Akışı

Kesin dizin haritası [`.agents/rules/ownership.md`](.agents/rules/ownership.md) dosyasındadır:
- **Dev A (Imran):** `T-001`..`T-023` -> `crates/{ink-math,ink-brushes,ink-eraser,ink-sandbox,ink-ffi}/`, `apple/InkForgeApp/{Canvas,Metal,Input}/`
- **Dev B (Friend):** `T-024`..`T-042` -> `crates/{ink-doc,ink-storage,ink-crdt,ink-sync,ink-study}/`, `apple/InkForgeApp/{Workspace,PDF,OfficeConvert,AudioAI,Study}/`, `apple/Extensions/`
- **Ortak Sözleşme Alanı:** `crates/ink-contracts/` ve `docs/CONTRACTS.md` -> **Çift onay şarttır!** Her iki geliştirici de PR'ı inceleyip onaylamadan merge edilemez.

### Zorunlu Git & PR Kuralları
1. **`main` dalına doğrudan push YASAKTIR.**
2. Her görev kendi kısa ömürlü dalında geliştirilir:
   - Imran: `feat/imran-T001-rust-workspace` (veya `fix/imran-T003-...`)
   - Friend: `feat/friend-T024-lnote-container`
   - Ortak sözleşme: `contract/TXXX-kisa-aciklama`
3. Her PR yalnızca **tek bir görev (`T-XXX`)** veya atomik bir alt-dilimi kapsar; karşı geliştiricinin dizinlerine dokunmaz.
4. PR açılmadan önce yerel doğrulama kanıtı (çıktı özeti) üretilir:
   - `cargo fmt --all -- --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo test --workspace` (ve ilgili crate için `proptest` / `criterion` benchmarkları)

---

## 4. Zorunlu `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` Güncelleme Kuralı

Bir görevi (`T-XXX`) bitirdiğini ilan eden **her PR** aynı commit/PR içinde şu iki dosyayı güncellemek ZORUNDADIR:

1. **`docs/TASKBOARD.md`:** İlgili satırın durumunu `Todo` -> `In Progress` -> `In Review` -> `Done` olarak güncelle; PR numarasını ve son güncelleme tarihini yaz.
2. **`docs/HANDOFF_LOG.md`:** En üste (en yeni üstte) standart formatla bir devir kaydı ekle:
   - Hangi görev (`T-XXX`) ve dal tamamlandı,
   - Oluşturulan/değişen dosyalar ve kamuya açık yeni API/sözleşmeler,
   - Koşulan doğrulama komutları ve ölçüm sonuçları (test sayısı, µs benchmark),
   - Karşı geliştiricinin (`Dev A` veya `Dev B`) bu PR'dan sonra açılan veya dikkat etmesi gereken bir sonraki adımı.

> **Kural:** `TASKBOARD.md` ve `HANDOFF_LOG.md` güncellenmeden ve doğrulama komutları gerçekten çalıştırılmadan hiçbir görev `Done` sayılmaz.

---

## 5. Slash Komutları ve `.agents/skills/` Kullanım Rehberi

Gemini Pro kotasını korumak ve kaliteyi standartlaştırmak için aşağıdaki tetikleme matrisini uygula:

### Antigravity Slash Komutları (Kullanıcıya Önerilir / Başlangıçta Kullanılır)
| Komut | Ne Zaman Kullan? |
|---|---|
| `/grill-me` | `docs/CONTRACTS.md` veya `crates/ink-contracts/` içinde **ortak sözleşme değişikliği** yapmadan önce tasarım belirsizliklerini netleştirmek için. |
| `/plan` | Çok dosyalı veya mimari açıdan riskli bir göreve (`T-005`, `T-011`, `T-015`, `T-024`, `T-033`, `T-040`) başlamadan önce adım adım uygulama planı kilitlemek için. |
| `/goal` | Uzun soluklu, çok testli/property-testli çekirdek görevlerde (ör. `T-006` 240 Hz benchmark paketi, `T-011` poligon silgi fuzz testi, `T-033` CRDT yakınsama testi) tam kabul kriterlerine ulaşana kadar kesintisiz ilerlemek için. |
| `/swarm` | Yalnızca birbirinden tamamen bağımsız 3+ modül veya paralel doğrulama + kodlama akışı aynı anda koşulacaksa (basit 1-görevlik PR'larda KULLANMA — kota israfı!). |

### Yalın Yerel Beceriler (`.agents/skills/`) — İhtiyaç Anında Yükle
| Beceri | Dosya | Ne Zaman Zorunlu? |
|---|---|---|
| **TDD** | [`.agents/skills/test-driven-development/SKILL.md`](.agents/skills/test-driven-development/SKILL.md) | `crates/*` altında her yeni algoritma, codec, silgi veya CRDT kuralı yazılırken (önce kırmızı test, sonra en yalın yeşil kod, sonra refactor). |
| **Sistematik Hata Ayıklama** | [`.agents/skills/systematic-debugging/SKILL.md`](.agents/skills/systematic-debugging/SKILL.md) | Her beklenmedik test hatası, sayısal sapma, `i_overlay` köşe bozulması, FFI çökmesi veya performans regresyonunda (tahmin yürütmeden kök neden kanıtı!). |
| **Tamamlama Öncesi Doğrulama** | [`.agents/skills/verification-before-completion/SKILL.md`](.agents/skills/verification-before-completion/SKILL.md) | Herhangi bir görevi "bitti / geçiyor" diye raporlamadan ve PR açmadan HEMEN önce. |
| **PR İnceleme** | [`.agents/skills/pr-review/SKILL.md`](.agents/skills/pr-review/SKILL.md) | Karşı arkadaşın açtığı PR'ı (özellikle `ink-contracts` veya FFI değişikliklerini) incelerken. |

---

## 6. Kod Kalitesi ve Dil Standartları

- **Kod & Yorumlar:** Tüm Rust/Swift tanımlayıcıları, dosya adları ve API dokümantasyonu **İngilizce**; planlar, PR açıklamaları, `HANDOFF_LOG.md` ve geliştirici içi iletişim **net Türkçe** (teknik terimler backtick içinde) yazılır.
- **Rust Güvenlik Sıkılığı:** Sıcak yol crate'lerinde (`ink-math`, `ink-brushes`, `ink-eraser`, `ink-ffi`) `unwrap()` / `expect()` ve kontrolsüz dilim indekslemesi (`#[deny(clippy::indexing_slicing)]`) üretim kodunda yasaktır (yalnızca `#[cfg(test)]` içinde serbesttir).
- **Swift 6 Katı Eşzamanlılık:** Tüm Swift dosyaları `SWIFT_STRICT_CONCURRENCY = complete` altında derlenir; Metal/CATiledLayer köprüleri dışında `nonisolated(unsafe)` yasaktır.
- **Windows-First Test Edilebilirlik:** `crates/ink-math` .. `crates/ink-study` içindeki her özellik Windows'ta `cargo test` ile `< 5 s` içinde doğrulanabilir olmalıdır.
