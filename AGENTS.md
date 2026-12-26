# `AGENTS.md` — InkForge Notes Ortak AI Anayasası

> **Bu dosya, hem Dev A (İmran / `@imran-1453`) hem Dev B (Süleyman / `@Suleyman-k`) için Antigravity oturumları tarafından otomatik yüklenen bağlayıcı mühendislik anayasasıdır.**
> Herhangi bir kod yazmadan, test koşmadan veya PR açmadan önce bu anayasaya ve `.agents/rules/` altındaki kurallara %100 uymak zorunludur.

---

## 1. Proje Kimliği ve Temel Mimari

- **Proje:** `inkforge-notes` — iPadOS 17.0+ (iPadOS 18+/26+/27+ aşamalı zenginleştirme), Android-hazır, ultra düşük gecikmeli (`<= 8.33 ms`) temiz-oda dijital not alma uygulaması.
- **Mimari:** **Saf Rust Çekirdek (`crates/*`, ~%75–80 kod)** + **İnce Swift 6 / Metal 3 / SwiftUI iPadOS Kabuğu (`apple/*`, ~%20–25 kod, XcodeGen `apple/project.yml`)**.
- **Ekip Modeli:** 2 geliştirici (**Dev A: İmran / `@imran-1453`**, **Dev B: Süleyman / `@Suleyman-k`**), ikisi de **Windows PC** ve ayrı Antigravity (`/swarm`, 2-kademeli model politikası [`.agents/model-policy.json`](.agents/model-policy.json) üzerinden okunur: mimari/derin debug/denetim `gemini-4-neon-high`, günlük kodlama/paralel alt ajanlar `gemini-helium-high`) oturumlarıyla paralel çalışır; iOS derlemeleri GitHub Actions (`macos-15`) veya ortak Mac mini üzerinden yürütülür.
- **Tek Doğruluk Kaynakları (Source of Truth):**
  - Mimari: [`docs/00_MASTER_ARCHITECTURE.md`](docs/00_MASTER_ARCHITECTURE.md)
  - Teknik Sözleşmeler: [`docs/CONTRACTS.md`](docs/CONTRACTS.md)
  - Görev Tahtası (`T-001`..`T-042`): [`docs/TASKBOARD.md`](docs/TASKBOARD.md)
  - Görev Spesifikasyonları: `docs/specs/01_*.md` .. `08_*.md`
  - UI/UX Tasarım Sistemi & Kalem Ergonomisi: [`docs/specs/09_ui_ux_design_system.md`](docs/specs/09_ui_ux_design_system.md)
  - Görev Devir Kayıtları (Sıfır Çakışma): [`docs/handoff/`](docs/handoff/README.md) *(arşiv/yönlendirme: [`docs/HANDOFF_LOG.md`](docs/HANDOFF_LOG.md))*
  - Swarm Model Politikası: [`.agents/model-policy.json`](.agents/model-policy.json)

---

## 2. Tartışmaya Kapalı Temiz-Oda ve Mimari Değişmezler (Hard Invariants)

Ayrıntıları [`.agents/rules/architecture.md`](.agents/rules/architecture.md) içinde zorunlu kural olarak tanımlanan bu ilkeler **hiçbir PR'da esnetilemez**:

1. **%100 Clean-Room Hijyeni:** Hiçbir üçüncü parti uygulamadan kopyalanmış kod, decompile dökümü, tescilli varlık, DRM/IAP atlatması veya gömülü API anahtarı/sertifika depoya **ASLA** girmez.
2. **120 Hz / 1-Kare Cam Gecikmesi (`<= 8.33 ms`):** Apple Pencil 240 Hz sıcak yolunda (`InkTouchView` -> `ink-ffi/src/hot_path.rs` -> `ink-math`/`ink-brushes`/`ink-eraser` -> `MTLBuffer` -> Metal 3):
   - **Sıfır heap tahsisi** (önceden ayrılmış sabit kapasiteli tamponlar), **sıfır `UniFFI`**, **sıfır JSON/Protobuf serileştirmesi**.
   - Yalnızca `#[repr(C)]` + `extern "C"` (`~2–5 ns`) ve Apple Silicon `.storageModeShared` üçlü `MTLBuffer` halkasına doğrudan yazım.
   - Her `extern "C"` giriş noktasında `std::panic::catch_unwind` ve `out_cap` sınır kontrolü zorunludur; `[profile.release]` içinde `panic = "unwind"` korunur ki `InternalPanic (-99)` ve `UniFFI` panik çevirisi üretimde gerçekten çalışsın.
3. **iPad'de `wgpu` / `Vello` YASAKTIR:** GPU sunumu doğrudan Swift 6 + Metal 3 + iPadOS 18+ `UIUpdateLink` (iPadOS 17 `CADisplayLink` yedeğiyle) üzerinden yapılır. (`wgpu`/`Vello` +1–2 kare gecikme ve +10–15 MB boyut ekler.)
4. **Sıfır Gömülü ML Ağırlığı & `< 45 MB` Paket Tavanı:** `.mlmodelc`, `.gguf`, gömülü CPython (`44 MiB`), monolitik OpenCV (`19 MB`) veya statik 324 PDF şablonu depoya/ana pakete eklenemez. Şekil/karalama algılama `%100` saf geometridir (`< 0.5 ms`); AI ve OCR Apple yerel çerçeveleri (`FoundationModels`, `Vision`, `PKStrokeRecognizer`, `Speech`) + ince SSE istemcisi veya on-demand paketlerle çalışır (`#available` + SDK derleme koruması zorunludur).
5. **Ana İş Parçacığı ve Bellek Zırhı:** Ana iş parçacığında disk I/O, SQLite sorgusu, PDF XObject çözümü, OCR veya ağır poligon kesişimi YASAKTIR (`Watchdog 0.4 s`, `MainThreadTripwire`). Tekil bitmap `os_proc_available_memory() / 4` ve `16,384 px / 100 MP` tavanını aşamaz.
6. **Gelecek Android Hazırlığı:** `crates/*` (yalnızca `ink-sandbox` hariç) `%100` Apple bağımsız kalır; tüm native hedefler `16 KB` (`0x4000`) ELF `PT_LOAD` hizalamasıyla uyumludur.
7. **Freenotes-İlhamlı iPadOS HIG UI/UX & Kalem Ergonomisi:** Tüm editör, çalışma alanı ve ayar arayüzleri [`docs/specs/09_ui_ux_design_system.md`](docs/specs/09_ui_ux_design_system.md) ve [`docs/CONTRACTS.md`](docs/CONTRACTS.md) Bölüm 8'e %100 uyar:
   - Çift araç çubuğu stili (`Floating` [4-kenar snap + `~54pt` balon + opsiyonel inline mini uzantı] vs. `TopSticky` [Sol/Sağ bloklar + inline hızlı kalınlık/renk şeridi]), çoklu ön-yapılandırılmış `CustomPenCase` + 5 katmanlı prosedürel vektör `PenBarrelView` (0 raster şişkinliği) ve Apple Pencil Pro `ArcMenu` / `Barrel Roll` / `Hover`.
   - 4 kanallı silgi ergonomisi (taşınabilir/kaldırılabilir slot + `autoDeselectAfterUse` + Pencil Double-Tap/Squeeze + `Hold-to-Erase` + 0-ms `ScribbleToErase`), yerinde gezilen `~300pt` araç popover'ları + canlı `BrushPreviewCanvas`, araç bazlı izole renk paletleri + tam ekran `PixelEyedropperOverlay` ve editör içi tek tık birleşik Görünüm & Göz Koruma popover'ı (`System/Light/Dark` + bağımsız OKLab `Smart Dark Paper` + sürekli `paperWarmth` kaydırıcısı).
   - Katı **`1:1 pt` ölçeklendirme** (küresel küçültme çarpanı yasak) ve **`≥ 44×44pt` Apple HIG minimum dokunma hedefi** (görsel ikon `20–24pt` olsa bile), Dynamic Type desteği ve tek kaynak semantik Liquid Glass tasarım token'ları (renkli temalar yalnızca 4–6 vurgu token'ını değiştirir).

---

## 3. Sahiplik Sınırları ve Dal / PR İş Akışı

Kesin dizin haritası [`.agents/rules/ownership.md`](.agents/rules/ownership.md) ve [`.github/CODEOWNERS`](.github/CODEOWNERS) dosyalarındadır (ayrıca [`.github/workflows/pr-guard.yml`](.github/workflows/pr-guard.yml) tarafından her PR'da otomatik zorlanır):
- **Dev A (İmran / `@imran-1453`):** `T-001`..`T-023` -> `crates/{ink-math,ink-brushes,ink-eraser,ink-sandbox}/`, `crates/ink-ffi/{src/hot_path.rs,cbindgen.toml}`, `scripts/`, `apple/InkForgeApp/{Canvas,Metal,Input,HUD,Export}/`, `apple/InkForgeTests/DevA/`
- **Dev B (Süleyman / `@Suleyman-k`):** `T-024`..`T-042` -> `crates/{ink-doc,ink-storage,ink-crdt,ink-sync,ink-study}/`, `crates/ink-ffi/src/cold_path.rs`, `apple/InkForgeApp/{Workspace,Library,Document,PDF,OfficeConvert,Office,Sync,AudioAI,Audio,Study,Collab,TransferViaHTTP}/`, `apple/Extensions/`, `apple/InkForgeTests/DevB/`
- **Ortak Sözleşme & Altyapı Alanı (Çift Onay Zorunlu):** `crates/ink-contracts/`, `docs/CONTRACTS.md`, `Cargo.toml`, `Cargo.lock`, `.cargo/`, `.github/`, `crates/ink-ffi/{Cargo.toml,src/lib.rs,src/bin/}`, `apple/project.yml`, `apple/InkForgeApp/{Info.plist,InkForgeApp.entitlements,InkForgeApp.swift}`

### Zorunlu Git & PR Kuralları
1. **`main` dalına doğrudan push YASAKTIR.**
2. Her görev kendi kısa ömürlü dalında geliştirilir:
   - İmran (`@imran-1453`): `feat/imran-T001-math-arena` (veya `fix/imran-T003-...`)
   - Süleyman (`@Suleyman-k`): `feat/suleyman-T024-lnote-container` (veya `fix/suleyman-T025-...`)
   - Ortak sözleşme: `contract/TXXX-kisa-aciklama` (normal özellik koduyla karıştırılmaz!)
3. Her PR yalnızca **tek bir görev (`T-XXX`)** veya atomik bir alt-dilimi kapsar; karşı geliştiricinin dizinlerine dokunmaz.
4. PR açılmadan önce yerel doğrulama kanıtı (çıktı özeti) üretilir ve `git add` yalnızca göreve ait açık dosya yollarıyla yapılır (`git add -A` yasaktır):
   - `cargo fmt --all -- --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo test --workspace` ve `cargo test --release -p ink-ffi`
5. **İnsan Onayı Kapısı:** Hiçbir PR insan (İmran/Süleyman) açık onayı ve tüm GitHub Actions CI kontrolleri (`gh pr checks`) yeşil olmadan birleştirilemez.

---

## 4. Zorunlu `docs/TASKBOARD.md` ve `docs/handoff/T-XXX.md` Güncelleme Kuralı

Bir görevi (`T-XXX`) tamamlayan **her PR** aynı commit/PR içinde şu iki güncellemeyi yapmak ZORUNDADIR (sıfır merge çakışması modeli):

1. **`docs/TASKBOARD.md`:** Git-izli durum yalnızca **2 kesin duruma** sahiptir: **`Todo`** ve **`Done`**. `handoff-releaser` yalnızca kendi `T-XXX` satırını `Done` olarak işaretler ve `PR` sütununa dal/PR bilgisini yazar (bu değişiklik `main`'e yalnızca PR squash-merge edildiğinde girer; canlı `In Progress` / `In Review` durumunun tek kaynağı açık GitHub PR'larıdır: `gh pr list --state open`).
2. **`docs/handoff/T-XXX.md`:** Göreve özel tekil ve değişmez devir dosyası oluşturur (`docs/handoff/README.md` şablonuna göre):
   - Hangi görev (`T-XXX`) ve dal tamamlandı,
   - Oluşturulan/değişen dosyalar ve kamuya açık yeni API/sözleşmeler,
   - Koşulan doğrulama komutları ve ölçüm sonuçları (test sayısı, µs benchmark),
   - Karşı geliştiricinin (**`@Suleyman-k`** veya **`@imran-1453`**) bir sonraki adımı (yeni kamuya açık API ve çağrı örnekleriyle birlikte).

> **Kural:** `TASKBOARD.md` ve `docs/handoff/T-XXX.md` güncellenmeden, `code-verifier` onaylamadan ve doğrulama komutları gerçekten çalıştırılmadan PR açılmaz. Her `/swarm` görevinde bu kapanış ve `gh pr create` işlemi adanmış **`handoff-releaser`** ajanı tarafından otomatik yürütülür.

---

## 5. Zorunlu `/swarm` Çalışma Modeli ve Beceri Yönlendirme Tablosu

### Tek Doğruluk Kaynaklı 2-Kademeli Model ve 3 Katmanlı `/swarm` Politikası
- **Tek Model Politikası Kaynağı:** `/swarm` alt ajan modelleri [`.agents/model-policy.json`](.agents/model-policy.json) dosyasından rol ve görev kademesine göre okunur (kota durumunda `fallback_on_quota`):
  - **`gemini-4-neon-high` (`deep_architecture_model`):** Karmaşık yazılım mimarisi, ortak sözleşme/ABI (`docs/CONTRACTS.md`, `unsafe extern "C"`), Metal 3 shader/senkron, kripto, CRDT, derin hata ayıklama (`debug-*`, `systematic-debugging`) ve derin denetim (`code-verifier`, `pr-reviewer`).
  - **`gemini-helium-high` (`default_swarm_model`):** Yüksek hacimli günlük kodlama, paralel uygulama alt ajanları (`impl-*`), UI/köprü/test/script işleri ve otomatik kapanış (`handoff-releaser`) — yarı maliyet, ~2× hız.
  - **Eskalasyon:** `gemini-helium-high` üzerindeki bir alt ajan derin kök neden hatasıyla (`systematic-debugging`, 2 başarısız düzeltme, `NaN`/UB/race) karşılaşırsa `gemini-4-neon-high`'a yükseltilir.
- **3 Katmanlı Görev Mimarisi:** Her görev şu akışla yürütülür ([`swarm-task-execution/SKILL.md`](.agents/skills/swarm-task-execution/SKILL.md)):
  1. **2–3 Uygulama Ajanı (`impl-*` / `impl-arch-*`):** Sıfır dosya çakışmalı iş bölümüyle TDD kodu + test yazar (paralel günlük işler `gemini-helium-high`, kritik mimari çekirdek `gemini-4-neon-high`).
  2. **1 Salt-Okunur `code-verifier` Ajanı (`gemini-4-neon-high`):** Tüm değişen dosyaları `docs/CONTRACTS.md` ve `docs/specs/*.md` karşısında denetler, `cargo fmt` / `clippy -D warnings` / `cargo test` koşar, **0 kusur** olana dek `impl-*` ajanlarından düzeltme ister.
  3. **1 Otomatik `handoff-releaser` Ajanı (`gemini-helium-high`):** `code-verifier` `[approved]` dediğinde final testleri koşar, `docs/TASKBOARD.md` (`T-XXX` -> `Done`) + `docs/handoff/T-XXX.md` günceller, açık dosya listesiyle commit+push yapar ve `gh pr create` ile PR açar.

### Antigravity Slash Komutları
| Komut | Ne Zaman Kullan? |
|---|---|
| `/swarm` | **Her `T-001`..`T-042` görevi ve her günlük oturum başı senkronizasyonu için ZORUNLU varsayılan akış** (model: `.agents/model-policy.json`). |
| `/grill-me` | `docs/CONTRACTS.md` veya `crates/ink-contracts/` içinde **ortak sözleşme değişikliği** yapmadan önce tasarım belirsizliklerini netleştirmek için. |
| `/plan` | Mimari açıdan riskli görevlerde (`T-005`, `T-011`, `T-015`, `T-024`, `T-033`, `T-040`) `/swarm` işçilerini dağıtmadan önce adım adım planı kilitlemek için. |
| `/goal` | Uzun soluklu benchmark/fuzz görevlerinde (`T-006`, `T-011`, `T-033`) tüm kabul kriterleri sağlanana kadar kesintisiz ilerlemek için. |

### Beceri Yönlendirme Tablosu (`.agents/skills/` — 6/6 Zorunlu Beceri)
| Beceri | Dosya | Hangi `/swarm` Rolü Yükler? | Ne Zaman Zorunlu Olarak Yüklenir? | Model Kaynağı |
|---|---|---|---|---|
| **Swarm Task Execution** | [`.agents/skills/swarm-task-execution/SKILL.md`](.agents/skills/swarm-task-execution/SKILL.md) | **Coordinator** | Her `T-001`..`T-042` görevini `/swarm` ile başlatırken (3 katmanlı `impl-*` + `code-verifier` + `handoff-releaser` dağıtımı). | `.agents/model-policy.json` |
| **Swarm Handoff & Sync** | [`.agents/skills/swarm-handoff-sync/SKILL.md`](.agents/skills/swarm-handoff-sync/SKILL.md) | **`handoff-releaser`** & **Coordinator** | **Bölüm A:** Görev sonunda otomatik test + `TASKBOARD.md` + `docs/handoff/T-XXX.md` + `git push` + `gh pr create`. **Bölüm B:** Oturum başında `git pull` + açık PR incelemesi (insan onaylı merge) + sıradaki görev. | `.agents/model-policy.json` |
| **Test-Driven Development** | [`.agents/skills/test-driven-development/SKILL.md`](.agents/skills/test-driven-development/SKILL.md) | **`impl-*` (Uygulama Ajanları)** | `crates/*` veya `apple/*` altında her yeni algoritma, codec, fırça, silgi, CRDT veya köprü kodu yazılırken (önce kırmızı test, sonra en yalın yeşil kod). | `.agents/model-policy.json` |
| **Systematic Debugging** | [`.agents/skills/systematic-debugging/SKILL.md`](.agents/skills/systematic-debugging/SKILL.md) | **`impl-*`** & **`code-verifier`** | Her beklenmedik test hatası, sayısal sapma, `i_overlay` köşe bozulması, FFI çökmesi veya performans regresyonunda (kanıtlı kök neden analizi). | `.agents/model-policy.json` |
| **Verification Before Completion** | [`.agents/skills/verification-before-completion/SKILL.md`](.agents/skills/verification-before-completion/SKILL.md) | **`code-verifier`** & **`handoff-releaser`** | `code-verifier` `[approved]` vermeden ve `handoff-releaser` PR açmadan HEMEN önce taze `fmt`/`clippy`/`test` kapısı için. | `.agents/model-policy.json` |
| **Peer PR Review** | [`.agents/skills/pr-review/SKILL.md`](.agents/skills/pr-review/SKILL.md) | **`code-verifier`** & **`pr-reviewer`** | Her `/swarm` görev içi salt-okunur kod denetiminde (`code-verifier`) ve oturum başında açık PR'ları inceleyip insan onayına sunarken (`pr-reviewer`). | `.agents/model-policy.json` |

---

## 6. Kod Kalitesi ve Dil Standartları

- **Kod & Yorumlar:** Tüm Rust/Swift tanımlayıcıları, dosya adları ve API dokümantasyonu **İngilizce**; planlar, PR açıklamaları, `docs/handoff/T-XXX.md` ve geliştirici içi iletişim **net Türkçe** (teknik terimler backtick içinde) yazılır.
- **Rust Güvenlik Sıkılığı:** Sıcak yol crate'lerinde (`ink-contracts`, `ink-math`, `ink-brushes`, `ink-eraser`, `ink-ffi/src/hot_path.rs`) `#![cfg_attr(not(test), deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used))]` derleme zamanında aktif zorunludur.
- **Swift 6 Katı Eşzamanlılık:** Tüm el yazımı Swift dosyaları (`InkForgeApp`, `InkForgeTests`) `SWIFT_STRICT_CONCURRENCY = complete` altında derlenir; Metal/CATiledLayer köprüleri dışında `nonisolated(unsafe)` yasaktır (`UniFFI` üretimi `apple/Generated/` izole `InkColdBridge` hedefinde derlenir).
- **Windows-First Test Edilebilirlik:** `crates/ink-math` .. `crates/ink-study` içindeki her özellik Windows'ta `cargo test` ile `< 5 s` içinde doğrulanabilir olmalıdır.
