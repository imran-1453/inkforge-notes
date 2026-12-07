# InkForge Notes (`inkforge-notes`)

> **120 Hz ProMotion / 240 Hz Apple Pencil, Sıfır-Kopya Rust Çekirdek + İnce Swift 6 / Metal 3 Kabuk, Android-Hazır, %100 Clean-Room Dijital Not Uygulaması**

`inkforge-notes`, **Dev A (İmran / `@imran-1453`) ve Dev B (Süleyman / `@suleyman` *(yer tutucu — kesin GitHub kullanıcı adı teyit edilince güncellenir)*)** tarafından her ikisi de **Windows PC** ve **Antigravity (`/swarm`, model politikası: [`.agents/model-policy.json`](.agents/model-policy.json))** kullanarak geliştirilen; iPadOS 17.0+ (18+/26+/27+ aşamalı zenginleştirme), sıfırdan (*clean-room*) tasarlanmış, ultra düşük gecikmeli (`<= 8.33 ms`, 1 kare) ve hafif (`< 45 MB` çıkarılmış paket) yeni nesil dijital not alma, PDF işaretleme, ses senkronizasyonu ve aktif çalışma platformudur.

---

## 1. Neden `inkforge-notes`? (Mimari Özet)

Proje, iki büyük endüstriyel referans sınıfının (yüksek frekanslı 240 Hz sinyal matematiği + tembel Metal 3 render + `.lnote` parça depolama ile çoklu süreç bellek izolasyonu + poligon silgi + bantlı dışa aktarım + Türkçe uyumlu segmentasyon) en güçlü mühendislik desenlerini sentezler; buna karşın **562 MB / 244 MB paket şişkinliğini**, **gömülü 44 MiB CPython / CoreML donmalarını**, **iCloud Drive `code 1772` kısmi tahliye tuzaklarını** ve **işbirliğinde kapalı Undo/Redo** kısıtlarını 1. günden yapısal olarak ortadan kaldırır.

| Mimari Eksen | `inkforge-notes` Hedefi | Temel Mühendislik Kaldıracı |
|---|---|---|
| **Cam-Gecikmesi (120 Hz ProMotion)** | `<= 8.33 ms` (1 kare) | iPadOS 18+ `UIUpdateLink` (`wantsLowLatencyEventDispatch`) + 240 Hz `coalescedTouches` |
| **Sıcak Yol Köprü Bedeli** | `~2–5 ns` (`0 ms` hissedilen fark) | Saf `extern "C"` C-ABI + Apple Silicon `.storageModeShared` üçlü `MTLBuffer` halkası |
| **Windows'ta Geliştirme Payı** | **`%75–80` kod** | Saf Rust Çekirdek (`crates/*`) + `ink-sandbox` (`egui`/`winit`) canlı Windows çizim penceresi |
| **İlk Kurulum Paket Boyutu** | **`< 45 MB`** (Faz 1 MVP `< 25 MB`) | Prosedürel vektör şablon (`< 20 KB`), 0 gömülü CoreML ağırlığı, ODR on-demand varlıklar |
| **Poligon Silgi & Geometri** | `< 250 µs` p99, `0` jank | Saf Rust `i_overlay` Boolean Difference + `rstar` R*-Tree + 0-ms ML-siz şekil/karalama |
| **UI/UX & Kalem Ergonomisi** | `1:1 pt` / `≥ 44×44pt` HIG + Liquid Glass | Çift araç çubuğu (`Floating`/`TopSticky`), çoklu `CustomPenCase` + 5 katmanlı vektör `PenBarrelView`, 4 kanallı silgi, `ArcMenu`, izole paletler + damlalık, 1-tık Göz Koruma ([`09_ui_ux_design_system.md`](docs/specs/09_ui_ux_design_system.md)) |
| **İşbirliği & Bulut Eşitleme** | Çevrimdışı CRDT + **Canlı Undo/Redo** | Rust HLC + OR-Set CRDT + `CKSyncEngine` (CloudKit) + WebDAV / Google Drive / OneDrive |
| **Gelecek Android Desteği** | Tek komutla hazır (`cargo ndk`) | `16 KB` ELF `PT_LOAD` hizalamalı `cdylib` + `@CriticalNative` + `CanvasRenderBackend` |

### 3-Fazlı Yol Haritası (Faz 1 / Faz 2 / Faz 3 & UI Dağılımı)

Tüm **42 görev (`T-001`..`T-042`)** [docs/TASKBOARD.md](docs/TASKBOARD.md) ve [docs/00_MASTER_ARCHITECTURE.md](docs/00_MASTER_ARCHITECTURE.md) içinde 3 aşamalı mühendislik fazına bölünmüştür:

| Faz | Zaman & Paket | Görev (Dev A / Dev B) | Çekirdek Kapsam | Faz UI/UX Dağılımı ([`09_ui_ux_design_system.md`](docs/specs/09_ui_ux_design_system.md)) |
|---|---|---:|---|---|
| **Faz 1: Çekirdek MVP** | Hf 1–8 · **`< 25 MB`** | **`23`** (`18` / `5`) | `T-001`..`T-007`, `T-009`..`T-015`, `T-017`..`T-020`, `T-024`..`T-028` (`ink-math`, fırça, silgi, sandbox, C-ABI, Metal 3, `.lnote`, Undo, SQLite/FTS5, Kasa) | `InkTouchView` + `UIUpdateLink` (`T-019`); Çift `Floating`/`TopSticky` araç çubuğu, `CustomPenCase` + `PenBarrelView`, 4-kanallı Silgi, 10 `~300pt` popover + `BrushPreviewCanvas`, izole paletler + damlalık, Pencil Pro `ArcMenu`/Barrel Roll (`T-020`); Akışkan `Workspace Home` + 5-kategorili Ayarlar + 8–10 ikon (`T-027`); 50/50 Not Oluşturma + Çift-CTA Şablon Değiştirici (`T-028`) |
| **Faz 2: Pro Tablet v1.0** | Hf 9–18 · **`< 45 MB`** | **`12`** (`4` / `8`) | `T-016`, `T-021`..`T-023`, `T-029`..`T-032`, `T-034`, `T-035`, `T-039`, `T-041` (PDF, %100 çevrimdışı Office→PDF, Export, `CKSyncEngine`/WebDAV delta sync, TR OCR/FTS5, CAS) | OKLab Akıllı Gece Modu (`T-016`); Okuma/Odak Modu, 1-Tık Görünüm/Göz Koruma, `Sketch Locator`, Zoom Kilidi (`T-021`); Çoklu Katman Paneli (`T-022`); Çoklu Sekme, 4-Yönlü Split (`Reading in Duplicate`), 4-Sekmeli Yan Panel, Video PiP/Tarayıcı, `5+•••` Kement Çubuğu (`T-023`) |
| **Faz 3: Ekosistem v2.0** | Hf 19–30 · **On-Demand** | **`7`** (`1` / `6`) | `T-008`, `T-033`, `T-036`..`T-038`, `T-040`, `T-042` (CRDT + Canlı İşbirliği, Ses/STT, 4-Katmanlı AI/RAG, Feynman/FSRS-5/Anki) | Maskeleme Bandı `All Hidden / All Display` (`T-008`); Yüzen Ses Kapsülü + `SegmentedSeekBar` + Live Activity (`T-037`); `AI Pen` / El Yazısı Güzelleştirme & RAG paneli (`T-040`); Yüzen Pomodoro hapı, Feynman & FSRS-5/Anki arayüzü (`T-042`) |

---

## 2. Üst Düzey Mimari Diyagram

```mermaid
flowchart TB
    subgraph DEV_ENV["Geliştirme Ortamı (2× Windows PC + GitHub + macOS CI / Ortak Mac mini)"]
        DEV_A["Dev A: İmran (@imran-1453 • Windows + Antigravity /swarm)\nT-001..T-023: ink-math, brushes, eraser, ffi, sandbox, Metal 3, iPad UI"]
        DEV_B["Dev B: Süleyman (@suleyman • Windows + Antigravity /swarm)\nT-024..T-042: ink-doc, storage, crdt, sync, study, PDF, Office, Audio/AI"]
        CI["GitHub Actions (windows-latest + ubuntu-latest + macos-15)\nRust CI + InkCore.xcframework + TestFlight"]
        DEV_A --> CI
        DEV_B --> CI
    end

    subgraph CORE["Saf Rust Çekirdek (%75-80 Kod • 0 Apple Bağımlılığı • Windows'ta %100 Test)"]
        CON["crates/ink-contracts (ORtak Sözleşme — Çift Onay!)"]
        MATH["ink-math + ink-brushes + ink-eraser"]
        DATA["ink-doc + ink-storage + ink-crdt + ink-sync + ink-study"]
        FFI["crates/ink-ffi\nSıcak Yol: extern 'C' (~3 ns) | Soğuk Yol: UniFFI"]
        SAND["crates/ink-sandbox (Windows egui/winit Canlı Lab)"]
        MATH --> CON
        DATA --> CON
        FFI --> MATH
        FFI --> DATA
        SAND --> MATH
    end

    subgraph APPLE["İnce Swift 6 + Metal 3 iPadOS Kabuğu (~%20 Kod • Zero-Copy Unified RAM)"]
        TOUCH["InkTouchView (UIResponder 240Hz) + UIUpdateLink (120Hz)"]
        METAL["Metal 3 Renderer (.storageModeShared Triple MTLBuffer + OKLab Dark)"]
        PLAT["PDFKit + Offline JS Office + VisionKit + FoundationModels + CKSyncEngine"]
        EXT["Extensions: O(1) ThumbnailExtension + WidgetKit LiveActivityExtension"]
        TOUCH -->|"~3 ns extern 'C'"| FFI
        FFI -->|"0-kopya *mut InkVertex"| METAL
        PLAT <-->|"UniFFI (Soğuk Yol)"| FFI
        EXT --> PLAT
    end

    CI --> CORE
    CI --> APPLE
```

---

## 3. Windows'ta 5 Dakikada Hızlı Başlangıç (Quickstart)

Hem **İmran (Dev A / `@imran-1453`)** hem **Süleyman (Dev B / `@suleyman` *(yer tutucu)*)** projenin `%75–80`'ini doğrudan kendi Windows PC'lerinde derleyip canlı görerek geliştirir:

### Ön Koşullar (Windows 10/11)
1. **Visual Studio Build Tools** ("Desktop development with C++" iş yükü — MSVC bağlayıcısı için)
2. **Rust araç zinciri (`1.88+` MSRV):** [rustup.rs](https://rustup.rs/) üzerinden `stable` (`>= 1.88`) toolchain + bileşenler:
   ```powershell
   rustup update stable
   rustup component add rustfmt clippy
   ```
3. **Python `3.11+` (`tools/validate_tasks.py` için), Git & GitHub CLI (`gh`):**
   ```powershell
   python --version
   git --version
   gh auth status
   ```

### Depoyu Klonla ve Doğrula
```powershell
git clone <PRIVATE_REPO_URL> inkforge-notes
cd inkforge-notes

# 1. Tüm workspace'i kontrol et (biçim + lint + birim testler + çevrimdışı görev tutarlılığı)
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
python tools/validate_tasks.py

# 2. Windows canlı çizim laboratuvarını başlat (T-012 tamamlandığında)
cargo run --locked -p ink-sandbox --features gui
```

> **iPad'e Derleme Nasıl Olur?** Windows PC'de `UIKit`/`Metal` derlenemez. `.github/workflows/ios-xcframework.yml` iş akışı **`macos-15`** runner üzerinde çalışır ve yol-filtreli (*path-filtered*) tetikleyiciyle `apple/**`, `crates/ink-ffi/**`, `crates/ink-contracts/**`, `Cargo.{toml,lock}`, `scripts/**` veya workflow dosyalarına dokunan PR'larda (ayrıca `main` push ve manuel `workflow_dispatch` ile) `InkCore.xcframework` + iOS Simulator derlemesini otomatik doğrular (salt dokümantasyon/bağımsız Rust PR'larında gereksiz macOS dakikası harcamaz). Ayrıntılı Windows → macOS CI / ortak Mac mini (Tailscale + RustDesk) akışı için [CI ve Windows-to-iPad Rehberi](docs/playbooks/CI_AND_WINDOWS_TO_IPAD_GUIDE.md) belgesine bakın.

---

## 4. İmran (`@imran-1453`) ve Süleyman (`@suleyman`) `/swarm` İle Nasıl Sıfır Çakışmayla Çalışır?

Bu depo, **İmran** ve **Süleyman**'ın bağımsız **Antigravity (`/swarm`)** oturumlarının **sıfır merge çakışması ve sıfır manuel PR/handoff angaryasıyla** haftalarca paralel çalışması için tasarlanmıştır:

1. **Tek Anayasa (`AGENTS.md`):** Her iki geliştiricinin Antigravity oturumu depoyu açtığında [AGENTS.md](AGENTS.md) ve `.agents/rules/` kurallarını otomatik yükler.
2. **Sıfır Çakışmalı Sahiplik Haritası (`.agents/rules/ownership.md` & `.github/CODEOWNERS`):**
   - **Dev A (İmran / `@imran-1453`):** `T-001`..`T-023` (`feat/imran-TXXX` — mürekkep fiziği, fırçalar, poligon silgi, `ink-sandbox`, C-ABI, Metal 3, iPad dokunma & çoklu pencere).
   - **Dev B (Süleyman / `@suleyman` *(yer tutucu)*):** `T-024`..`T-042` (`feat/suleyman-TXXX` — `.lnote` belge formatı, Undo/Redo, SQLite/FTS5, PDF/Office, dışa aktarım, CRDT, bulut sync, ses, OCR, AI, matematik CAS, çalışma araçları).
   - **Ortak Sözleşme (`crates/ink-contracts/` & `docs/CONTRACTS.md`):** Yalnızca izole `contract/*` dalında ve **hem İmran hem Süleyman'ın PR onayıyla** değiştirilir (`.github/workflows/pr-guard.yml` tarafından her PR'da denetlenir).
3. **Her Görevde 3 Katmanlı `/swarm` Motoru (Model: `.agents/model-policy.json`):**
   - Tüm görevler (`T-001`..`T-042`) [`.agents/model-policy.json`](.agents/model-policy.json) (`default_swarm_model`) politikasına göre **2–3 `impl-*` uygulama ajanı** + **1 salt-okunur `code-verifier`** + **1 otomatik `handoff-releaser`** düzeniyle koşar.
   - `code-verifier` 0 kusur onayladığında `handoff-releaser` otomatik olarak final testleri koşar, [docs/TASKBOARD.md](docs/TASKBOARD.md) satırını ve göreve özel [docs/handoff/](docs/handoff/README.md) (`T-XXX.md`) dosyasını oluşturur, açık dosya listesiyle push eder ve `gh pr create` ile PR açar.
4. **Tek Tık Oturum Başı Senkronizasyonu (İnsan Onay Kapılı):** İmran veya Süleyman PC'ye oturduğunda `git pull` yapıp kendi playbook'undaki tek satırlık `/swarm` komutunu yapıştırır; `pr-reviewer` açık PR'ı ve CI durumunu (`gh pr checks`) denetleyip insan onayına sunar ve ardından sıradaki görev başlar!

### 6 Zorunlu Antigravity Becerisi (`.agents/skills/` — Beceri Yönlendirme Tablosu)
> **Model Politikası:** Tüm alt ajan rolleri tek doğruluk kaynağı olan [`.agents/model-policy.json`](.agents/model-policy.json) (`default_swarm_model`) dosyasından okunur.

| Beceri | Dosya | Hangi `/swarm` Rolü Kullanır? | Ne Zaman Zorunlu? |
|---|---|---|---|
| **Swarm Task Execution** | [swarm-task-execution/SKILL.md](.agents/skills/swarm-task-execution/SKILL.md) | `Coordinator` | Her `T-001`..`T-042` görevini 3 katmanlı `/swarm` düzeniyle başlatırken |
| **Swarm Handoff & Sync** | [swarm-handoff-sync/SKILL.md](.agents/skills/swarm-handoff-sync/SKILL.md) | `handoff-releaser`, `Coordinator` | Görev sonu otomatik test/TASKBOARD/HANDOFF/PR (`gh pr create`) ve oturum başı `git pull` + PR inceleme/merge akışında |
| **Test-Driven Development** | [test-driven-development/SKILL.md](.agents/skills/test-driven-development/SKILL.md) | `impl-*` | Her yeni Rust/Swift algoritma, codec, silgi veya CRDT kuralında (Red → Green → Refactor) |
| **Systematic Debugging** | [systematic-debugging/SKILL.md](.agents/skills/systematic-debugging/SKILL.md) | `impl-*`, `code-verifier` | Her test hatası, sayısal sapma, `i_overlay` veya FFI/CRDT arızasında |
| **Verification Before Completion** | [verification-before-completion/SKILL.md](.agents/skills/verification-before-completion/SKILL.md) | `code-verifier`, `handoff-releaser` | Görev onayı, `TASKBOARD.md` güncellemesi veya PR açılışı öncesi taze `fmt`/`clippy`/`test` kapısında |
| **Peer PR Review** | [pr-review/SKILL.md](.agents/skills/pr-review/SKILL.md) | `code-verifier`, `pr-reviewer` | Görev içi salt-okunur kod denetiminde ve İmran ↔ Süleyman açık PR incelemelerinde |

---

## 5. Dokümantasyon ve Kaynak Dizini

### Yönetişim, Kurallar & Beceriler
- [AGENTS.md](AGENTS.md) & [.agents/model-policy.json](.agents/model-policy.json) — İki `/swarm` oturumu için ortak anayasa, merkezi model politikası ve beceri yönlendirme tablosu
- [.agents/rules/architecture.md](.agents/rules/architecture.md) — Her zaman aktif mimari güvenlik korkulukları (`< 8.33 ms`, sıfır-kopya, `< 45 MB`, clean-room)
- [.agents/rules/ownership.md](.agents/rules/ownership.md) & [.github/CODEOWNERS](.github/CODEOWNERS) — Dev A (İmran) / Dev B (Süleyman) kesin dizin ve görev sahiplik haritası
- `.agents/skills/`:
  - [swarm-task-execution/SKILL.md](.agents/skills/swarm-task-execution/SKILL.md)
  - [swarm-handoff-sync/SKILL.md](.agents/skills/swarm-handoff-sync/SKILL.md)
  - [test-driven-development/SKILL.md](.agents/skills/test-driven-development/SKILL.md)
  - [systematic-debugging/SKILL.md](.agents/skills/systematic-debugging/SKILL.md)
  - [verification-before-completion/SKILL.md](.agents/skills/verification-before-completion/SKILL.md)
  - [pr-review/SKILL.md](.agents/skills/pr-review/SKILL.md)

### Ana Mimari, Sözleşmeler & Takip
- [docs/00_MASTER_ARCHITECTURE.md](docs/00_MASTER_ARCHITECTURE.md) — 6 katmanlı kapsamlı Türkçe ana mimari planı
- [docs/CONTRACTS.md](docs/CONTRACTS.md) — Kesin `#[repr(C)]` C-ABI, UniFFI, `.lnote` `packageV2`, CRDT ve hata sözleşmeleri
- [docs/TASKBOARD.md](docs/TASKBOARD.md) — Tüm **42 görevin (`T-001`..`T-042`)** dengeli sprint, bağımlılık ve 2-durumlu (`Todo`/`Done`) tablosu
- [docs/handoff/README.md](docs/handoff/README.md) — Dev A ↔ Dev B sıfır-çakışmalı görev başına devir dosyaları (`docs/handoff/T-XXX.md`)

### Detaylı Mühendislik Spesifikasyonları (`docs/specs/`)
| Spec Dosyası | Sorumlu | Görev Aralığı | Kapsam |
|---|---|---|---|
| [01_ink_math_signal_processing.md](docs/specs/01_ink_math_signal_processing.md) | Dev A (İmran) | `T-001`..`T-006` | `ink-contracts`, 3-kanallı `fit`/`window`, `120 ms` kuvvet, 3B RDP, Catmull-Rom/Bézier, 240 Hz benchmark |
| [02_brushes_geometry_and_sandbox.md](docs/specs/02_brushes_geometry_and_sandbox.md) | Dev A (İmran) | `T-007`..`T-012` | Birleşik fırçalar, Masking Tape, 0-ms `DrawnShape`, `ScribbleToErase`, `i_overlay` silgi, `ink-sandbox` |
| [03_rust_c_abi_and_metal3_renderer.md](docs/specs/03_rust_c_abi_and_metal3_renderer.md) | Dev A (İmran) | `T-013`..`T-018` | `extern "C"` + `xcframework`, `.storageModeShared` halka, Metal 3 shader, OKLab gece, Lazy Canvas, bellek kalkanı |
| [04_ipad_touch_ui_and_multiwindow.md](docs/specs/04_ipad_touch_ui_and_multiwindow.md) | Dev A (İmran) | `T-019`..`T-023` | `InkTouchView` + `UIUpdateLink`, Palm/Pencil Pro, 4 görünüm modu, çoklu katman, 4'lü split + yüzen tarayıcı/PiP |
| [05_document_format_storage_and_undo.md](docs/specs/05_document_format_storage_and_undo.md) | Dev B (Süleyman) | `T-024`..`T-028` | `.lnote` `packageV2`, kompakt stroke codec, Arena Undo/Redo, SQLite WAL/FTS5/LexoRank, şablonlar & şifreli kasa |
| [06_pdf_offline_office_and_export.md](docs/specs/06_pdf_offline_office_and_export.md) | Dev B (Süleyman) | `T-029`..`T-032` | `PDFKit` + `PdfImageShrinker`, %100 çevrimdışı JS Office→PDF, Rich Text/LaTeX/VisionKit, bantlı JPEG & vektör PDF/PPTX |
| [07_crdt_sync_cloud_and_collab.md](docs/specs/07_crdt_sync_cloud_and_collab.md) | Dev B (Süleyman) | `T-033`..`T-036` | Rust HLC + OR-Set CRDT (canlı Undo!), `CKSyncEngine` + WebDAV/BYOC, delta sync, canlı işbirliği & LAN HTTP |
| [08_audio_ocr_ai_math_and_study.md](docs/specs/08_audio_ocr_ai_math_and_study.md) | Dev B (Süleyman) | `T-037`..`T-042` | 15 dk ses+`timeOffset`+Live Activity, cihaz içi STT, hibrit OCR/FTS5 (TR `1.08f`), 4-katmanlı AI, CAS, Feynman & FSRS/Anki |
| [09_ui_ux_design_system.md](docs/specs/09_ui_ux_design_system.md) | Ortak (İmran & Süleyman) | `T-007`, `T-008`, `T-011`, `T-019`..`T-023`, `T-027`, `T-028`, `T-037`, `T-042` | Çift araç çubuğu (`Floating`/`TopSticky`), çoklu `CustomPenCase` + 5 katmanlı vektör `PenBarrelView`, 4 kanallı silgi, `~300pt` yerinde popover + `BrushPreviewCanvas`, izole paletler + `PixelEyedropperOverlay`, 1-tık Görünüm/Göz Koruma, adaptif Home & 5-kategorili Ayarlar, Liquid Glass `1:1 pt` / `≥ 44×44pt` HIG token'ları |

### Turnkey `/swarm` Çalıştırma Kılavuzları, Çevrimdışı Doğrulayıcı & CI (`docs/playbooks/`, `tools/`, `.github/`)
- [docs/playbooks/DEV_A_IMRAN_PLAYBOOK.md](docs/playbooks/DEV_A_IMRAN_PLAYBOOK.md) — İmran (`@imran-1453`) için `T-001`..`T-023` kopyala-yapıştır `/swarm` promptları
- [docs/playbooks/DEV_B_SULEYMAN_PLAYBOOK.md](docs/playbooks/DEV_B_SULEYMAN_PLAYBOOK.md) — Süleyman (`@suleyman` *(yer tutucu)*) için `T-024`..`T-042` kopyala-yapıştır `/swarm` promptları
- [tools/validate_tasks.py](tools/validate_tasks.py) — `TASKBOARD.md`, playbook'lar ve Spec 05–08 arasında 42 görev + bağımlılık/faz tutarlılığı, döngü denetimi ve küresel faz kilitsiz `--next A` / `--next B` önericisi
- [docs/playbooks/CI_AND_WINDOWS_TO_IPAD_GUIDE.md](docs/playbooks/CI_AND_WINDOWS_TO_IPAD_GUIDE.md) — Windows kurulum (Rust `1.88+`, Python `3.11+`), GitHub Actions `macos-15`, XcodeGen (`apple/project.yml`) ve ortak Mac mini rehberi
- [Cargo.toml](Cargo.toml), [.cargo/config.toml](.cargo/config.toml) & [apple/project.yml](apple/project.yml) — Rust workspace, derleme/hizalama ve XcodeGen iPadOS yapılandırması
- [.github/workflows/rust-ci.yml](.github/workflows/rust-ci.yml), [.github/workflows/ios-xcframework.yml](.github/workflows/ios-xcframework.yml) & [.github/workflows/pr-guard.yml](.github/workflows/pr-guard.yml) — Otomatik CI ve sahiplik koruma boru hatları

---

## 6. Clean-Room & Güvenlik Taahhüdü

Bu depo **%100 temiz-oda (*clean-room*)** mühendislik ilkeleriyle üretilmiştir:
- Sıfır tescilli kod kopyası, sıfır decompile çıktı dökümü, sıfır üçüncü parti varlık/font sızıntısı.
- Sıfır gömülü API anahtarı, token, sertifika veya DRM/lisans atlatma mekanizması.
- Tüm harici servisler (BYOK LLM, bulut sağlayıcıları, LiveKit) çalışma zamanı kullanıcı kimlik bilgileri veya kısa ömürlü sunucu biletleriyle çalışır.
