# InkForge Notes — Dev B (Süleyman) Antigravity `/swarm` Uygulama Playbook'u (`T-024` – `T-042`)

> **Sahibi:** **Dev B (Süleyman — `@suleyman` *(yer tutucu — kesin GitHub kullanıcı adı teyit edilince güncellenir)*)** — `.lnote` Belge Formatı, Kompakt Kodek, Undo/Redo, SQLite WAL/FTS5/LexoRank, Prosedürel Şablonlar & Şifreli Kasa, PDF/Çevrimdışı Office/Export, HLC+OR-Set CRDT, Çoklu Bulut & İşbirliği, Ses/STT, Hibrit OCR, 4-Katmanlı AI, CAS ve Öğrenci Ekosistemi.
>
> **Takım Ortağı:** **Dev A (İmran — `@imran-1453`)** — Playbook: [`DEV_A_IMRAN_PLAYBOOK.md`](./DEV_A_IMRAN_PLAYBOOK.md) (`T-001` – `T-023`).
>
> **Zorunlu Kanonik Referanslar:** [`AGENTS.md`](../../AGENTS.md) · [`.agents/model-policy.json`](../../.agents/model-policy.json) · [`.agents/rules/architecture.md`](../../.agents/rules/architecture.md) · [`.agents/rules/ownership.md`](../../.agents/rules/ownership.md) · [`docs/CONTRACTS.md`](../CONTRACTS.md) *(Bölüm 8 Soğuk Yol UI/UX Sözleşmeleri dahil)* · [`docs/specs/09_ui_ux_design_system.md`](../specs/09_ui_ux_design_system.md) · [`docs/TASKBOARD.md`](../TASKBOARD.md)
>
> **Münhasır Dizinlerin (`.agents/rules/ownership.md`):**
> `crates/ink-doc/`, `crates/ink-storage/`, `crates/ink-crdt/`, `crates/ink-sync/`, `crates/ink-study/` *(ayrı `crates/ink-ocr-prep/` veya `crates/ink-math-cas/` crate'i açılacaksa çift onaylı `contract/` ön-PR'ı ile kök `Cargo.toml` + `CODEOWNERS` eklenir; aksi halde doğrudan `crates/ink-study/src/{ocr_prep,math_cas}/` altında kalır)*, `crates/ink-ffi/src/cold_path.rs`, `apple/InkForgeApp/Workspace/`, `apple/InkForgeApp/PDF/`, `apple/InkForgeApp/OfficeConvert/`, `apple/InkForgeApp/AudioAI/`, `apple/InkForgeApp/Study/`, `apple/InkForgeApp/Collab/`, `apple/InkForgeApp/TransferViaHTTP/`, `apple/Extensions/`, `apple/InkForgeTests/DevB/`
> *(Paylaşımlı sözleşme & altyapı: `crates/ink-contracts/`, `docs/CONTRACTS.md`, `Cargo.toml`, `Cargo.lock` — hem **İmran (`@imran-1453`)** hem **Süleyman (`@suleyman`)** onayı gerekir.)*

---

## Faz 1 Birlikte Başlangıç Kontrol Listesi (İmran & Süleyman — Dakika 1)

1. **Dakika 1'de `%100` Paralel Başlangıç (`0%` Bekleme, `0%` Dosya Çakışması):**
   - `crates/ink-contracts/` v1, `apple/project.yml`, `crates/ink-ffi/` ve `Cargo.lock` Day-0 itibarıyla `main` üzerinde kilitlidir.
   - **Süleyman (`@suleyman` *(yer tutucu)*):** Aynı dakikada **`T-024`** (`feat/suleyman-T024-lnote-container`, yalnızca `crates/ink-doc/`) ile başlar.
   - **İmran (`@imran-1453`):** Aynı dakikada **`T-001`** (`feat/imran-T001-math-arena`, yalnızca `crates/ink-math/`) ile başlar.
2. **Paralel Süreklilik Kuralı (Küresel Faz Kilidi YOK!):**
   - Süleyman'ın Faz 1 kapsamı **5 görev** (`T-024`..`T-028`), İmran'ın Faz 1 kapsamı **18 görev** (`T-001`..`T-020`)'dir.
   - Süleyman `T-024`..`T-028`'i bitirdiğinde İmran'ın kalan Faz 1 görevlerini **ASLA beklemez** — bağımlılıkları `Done` olan Faz 2 görevlerine (`T-029`..`T-032`, `T-034`, `T-035`, `T-041`) anında devam eder!
   - Çevrimdışı bağımlılık tutarlılığını ve küresel faz kilidi olmadan sıradaki açık görevini doğrulamak için şu komutları çalıştırabilirsin:
     ```powershell
     python tools/validate_tasks.py
     python tools/validate_tasks.py --next B
     ```
3. **`Cargo.lock` (`--locked`) & Sahiplik Disiplini:**
   - `Cargo.lock` repoda izlenir ve CI tüm Rust adımlarını `--locked` ile çalıştırır. Normal özellik dallarında yeni crate eklemedikçe `Cargo.lock`'a dokunulmaz ve yerel testler `--locked` (`cargo test --locked ...`) ile doğrulanır; yeni workspace bağımlılığı gerekiyorsa çift onaylı `Cargo.toml`/`Cargo.lock` güncellemesiyle kilitlenir.
   - `git add -A` kesinlikle yasaktır (yalnızca göreve ait açık dosya yolları sahnelenir); hiçbir PR insan onayı ve yeşil `gh pr checks` olmadan birleştirilmez.

---

## ⚡ Süleyman'ın Tek Tık Günlük Başlangıç Komutu (Her PC Başına Oturduğunda!)

Süleyman Windows PC'sini açtığında sadece **bu tek `/swarm` komutunu** Antigravity'ye kopyalayıp yapıştırır. Ajanlar `git pull` yapar, **İmran (`@imran-1453`)**'ın açık PR'ı varsa inceleyip `gh pr checks` sonucunu **Süleyman'ın onayına sunar** (insan onayı olmadan asla merge etmez!) ve ardından Süleyman'ın sıradaki görevini başlatır:

```text
/swarm Günlük Senkron + İmran PR İnceleme + Sıradaki Süleyman Görevi:
Koordinatör önce `.agents/model-policy.json` (`default_swarm_model`), `.agents/skills/swarm-task-execution/SKILL.md`, `.agents/skills/swarm-handoff-sync/SKILL.md`, `docs/TASKBOARD.md` ve `docs/handoff/` içindeki son devir dosyalarını okusun.
1. PowerShell'de `git checkout main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git pull --ff-only origin main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }` ve `gh pr list --state open` çalıştır.
2. Eğer Dev A (İmran — `@imran-1453`) tarafından açılmış açık bir PR varsa, `.agents/model-policy.json` (`default_swarm_model`) modeliyle bir `pr-reviewer` alt ajanı başlat:
   - `pr-reviewer` `.agents/skills/pr-review/SKILL.md`, `.agents/rules/architecture.md`, `.agents/rules/ownership.md`, `docs/CONTRACTS.md` ve `docs/specs/09_ui_ux_design_system.md` dosyalarını yüklesin; `gh pr diff <PR>` + `gh pr checks <PR> --watch` ile sahiplik, sıcak-yol kuralları, HIG/UI tasarım sistemi uyumu, sözleşme uyumu ve CI/test kanıtını denetlesin.
   - Sorun yoksa **`APPROVE — MERGE READY (İnsan Onayı Bekleniyor)`** raporunu Süleyman'a sunsun (asla insan onayı olmadan `gh pr merge` çağırmasın; `contract/*` ve altyapı PR'larında otomatik merge kesinlikle yasaktır!); sorun varsa somut `dosya:satır` bulgularıyla `gh pr review <PR> --request-changes` bıraksın.
3. Ardından `gh pr list --state open` çıktısındaki açık PR görevlerini hariç tutarak `python tools/validate_tasks.py --next B` (açık PR varsa `--exclude T-XXX,...`) çalıştır; komut `WAIT (...)` dönerse bir sonraki faza atlamadan bekleyen çapraz bağımlılığı Süleyman'a raporla, görev önerirse `docs/playbooks/DEV_B_SULEYMAN_PLAYBOOK.md` içindeki ilgili `T-XXX` `/swarm` reçetesini aynen yükleyip tüm alt ajanları `.agents/model-policy.json` (`default_swarm_model`) politikasıyla başlat!
```

> **İlk Kurulum Notu:** `gh` CLI henüz kurulu değilse önce [`CI_AND_WINDOWS_TO_IPAD_GUIDE.md`](./CI_AND_WINDOWS_TO_IPAD_GUIDE.md) içindeki **"Süleyman'ın Windows PC'sinde `gh` CLI & Otomatik `/swarm` PR Kurulumu"** bölümünü (2 dakika) tamamla.

---

## 🧠 Süleyman'ın Swarm Ajanları İçin Skill Haritası (`.agents/skills/`)

Workspace içindeki **6 zorunlu skill** her görevde aşağıdaki rol dağılımıyla yüklenir. Her alt ajan **yalnızca kendi rolünün skill'lerini** ve **yalnızca kendi münhasır dosyalarını** kullanır; tüm alt ajanların modeli tek doğruluk kaynağı [`.agents/model-policy.json`](../../.agents/model-policy.json) (`default_swarm_model`) dosyasından okunur:

| # | Skill Yolu | Ne İşe Yarar? | Hangi Swarm Rolü Yükler? |
|---|---|---|---|
| 1 | `.agents/skills/swarm-task-execution/SKILL.md` | Görevi sıfır-çakışmalı alt ajanlara bölme, dal/bağımlılık denetimi, `.agents/model-policy.json` model sabitleme ve panodan koordinasyon | **Koordinatör (Coordinator)** |
| 2 | `.agents/skills/test-driven-development/SKILL.md` | Red → Green → Refactor döngüsü: önce başarısız birim/`proptest` testi, sonra en temiz kod | **Tüm Uygulama Alt Ajanları** (`*-dev`) |
| 3 | `.agents/skills/systematic-debugging/SKILL.md` | Test, `clippy`, derleme veya çalışma zamanı hatasında rastgele deneme yerine kök neden analizi | **Uygulama Alt Ajanları** (herhangi bir hata/test kırığında) |
| 4 | `.agents/skills/verification-before-completion/SKILL.md` | "Bitti" demeden önce gerçek terminal komut çıktılarıyla (`fmt`, `clippy -D warnings`, `cargo test`, `cargo test --release -p ink-ffi`) taze kanıt toplama | **`code-verifier`** & **`handoff-releaser`** |
| 5 | `.agents/skills/pr-review/SKILL.md` | Sahiplik ihlali, `docs/CONTRACTS.md` uyumu, mimari kırmızı çizgiler, CI kapıları & insan onaylı PR incelemesi | **`code-verifier`** (ön-denetim) & **`pr-reviewer`** (İmran'ın PR'ları) |
| 6 | `.agents/skills/swarm-handoff-sync/SKILL.md` | `docs/TASKBOARD.md` (`Done` satırı) + yeni `docs/handoff/T-XXX.md` + açık dosya listeli (`git add <files>`) commit, push ve `gh pr create` otomasyonu | **`handoff-releaser`** (görev kapanışı) |

---

## Paralel Çalışma Stratejisi: İmran'ı Beklemeden %100 Hız ("Mock-Canvas" Kuralı)

Dev A (İmran) Sprint 1–4 boyunca `ink-math`, `ink-brushes`, `ink-eraser` ve Metal 3 katmanını geliştirirken **Süleyman tek bir dakika bile bloklanmayacak:**

1. **Sözleşme Kilidi (Day-0 Kilitli!):** `crates/ink-contracts/` v1, `apple/project.yml` (XcodeGen) ve birleşik `crates/ink-ffi/` (soğuk yol `UniFFI` dahil) Day-0 itibarıyla `main`'de kilitlenmiştir — Süleyman `T-024`'e İmran'ın `T-001`'ini beklemeden 1. günün 1. dakikasında başlar!
2. **Sahte (Mock) Tuval & Sentetik Vuruş Üreticisi:** `ink-doc`, `ink-storage`, `ink-crdt`, `ink-sync` ve `ink-study` testlerinde gerçek Apple Pencil veya Metal GPU gerekmez — `proptest` ile üretilmiş sentetik vuruş dizileri, geçici klasörler (`tempfile`), bellek-içi SQLite (`:memory:`), mock `BandRasterSource` ve sahte `InMemoryCloudAdapter` kullanarak tüm mantığı Süleyman'ın Windows PC'sinde `< 2 sn` içinde doğrularsın.
3. **Sıfır Çakışma:** İmran'ın dizinlerine (`crates/ink-math/`, `crates/ink-brushes/`, `crates/ink-eraser/`, `crates/ink-sandbox/`, `crates/ink-ffi/src/hot_path.rs`, `apple/InkForgeApp/{Canvas,Metal,Input}/`) **ASLA** dokunma; yeni ortak bir alan gerekiyorsa `contract/suleyman-TXXX-...` adıyla izole bir sözleşme PR'ı aç.

### Dev B (Süleyman) 3-Fazlı Uygulama Sırası Haritası (`Faz 1 → Faz 2 → Faz 3`)

> **Kanonik Faz Kuralı ([`docs/TASKBOARD.md`](../TASKBOARD.md) ile %100 hizalı):** Aşağıdaki sprint bölümleri teknik modül gruplamasıdır; **gerçek uygulama sırası** aşağıdaki **3-Fazlı Uygulama Haritası**'dır. Önce **Faz 1 (5 görev · MVP)** bitirilir, ardından **Faz 2 (8 görev · Pro v1.0)** (`T-034` Faz 3 `T-033`'ü beklemeden `T-024`/`T-027` üzerinde içerik-adresli delta sync + çakışma kartıyla başlar!) ve son olarak **Faz 3 (6 görev · Ekosistem v2.0)** uygulanır.

| Faz | Zaman & Boyut Bütçesi | Süleyman Görevleri & Önerilen Sıra (19 Görev) | UI Fazı (Bu Fazda Süleyman'ın Kurduğu Arayüzler) | Şartname (Spec) |
|---|---|---|---|---|
| **Faz 1 · Çekirdek MVP** | **Hf 1–8 · `< 25 MB`** | **5 görev:** `T-024` → `T-025` → `T-026` → `T-027` → `T-028` | **Çekirdek Workspace UI (`T-027` + `T-028`):** Adaptif Workspace Ana Ekran (`iPad` + `iPhone` alt başparmak kapsülü) + `UiPreferencesApi` + 5-Kategorili Ayarlar + yeniden başlatmasız 8–10 alternatif uygulama ikonu + $O(1)$ QuickLook; 50/50 Canlı Önizlemeli Not Oluşturma (`CreateNoteDialogView`) + Dual-CTA Şablon Değiştirici (`Sadece Bu Sayfa` / `Tüm Sayfalar`) + Şifreli Kasa kilit ekranı | [`05`](../specs/05_document_format_storage_and_undo.md) · [`09`](../specs/09_ui_ux_design_system.md) |
| **Faz 2 · Pro Tablet v1.0** | **Hf 9–18 · `< 45 MB`** | **8 görev:** `T-029` → `T-030` → `T-031` → `T-032` → `T-034` *(Faz 3 `T-033`'ü beklemeden `T-024`/`T-027` ile başlar)* → `T-035` → `T-039` → `T-041` | **Pro Belge, Bulut, OCR & CAS UI (`T-029`, `T-031`, `T-032`, `T-035`, `T-039`, `T-041`):** PDF parolalı açılış/outline/link gezgini, Zengin Metin + satır içi KaTeX/LaTeX kartları + `VisionKit` tarayıcı/kırpıcı, Export seçenekleri, Sürüm Geçmişi (`5 Auto / 3 Pinned`) & Çakışma Çözüm Kartı + `SyncStatusPill`, `~300 pt` El Yazısı Güzelleştirme & `ConvertToTextSheet`, MathLive/KaTeX Bilimsel Hesap Makinesi | [`06`](../specs/06_pdf_offline_office_and_export.md) · [`07`](../specs/07_crdt_sync_cloud_and_collab.md) · [`08`](../specs/08_audio_ocr_ai_math_and_study.md) · [`09`](../specs/09_ui_ux_design_system.md) |
| **Faz 3 · Ekosistem v2.0** | **Hf 19–30 · On-Demand** | **6 görev:** `T-037` → `T-038` → `T-040` → `T-042` → `T-033` → `T-036` | **Ses, AI, Çalışma & Canlı İşbirliği UI (`T-037`, `T-038`, `T-040`, `T-042`, `T-036`):** Yüzen Ses Kapsülü (`SegmentedSeekBar` + 15-dk parça/yer imi) + WidgetKit Live Activity, 3-sekmeli Sesli Not Stüdyosu, AI Asistan Sohbet/Yan Panel + Kement `AI / Convert to Text`, FSRS-5 3B Kart Destesi + 6-Aşamalı Feynman + Yüzen Pomodoro/Sayaç Hapı + `LinkBreadcrumb`, Canlı İşbirliği Lazer İmleç + Ses Odası Çubuğu + `60 KB` LAN Web UI | [`07`](../specs/07_crdt_sync_cloud_and_collab.md) · [`08`](../specs/08_audio_ocr_ai_math_and_study.md) · [`09`](../specs/09_ui_ux_design_system.md) |

### Dev B (Süleyman) Sprint Haritası Özeti (Teknik Modül Referansı)

| Sprint | Görev Aralığı | Faz Dağılımı | Odak Alanı | Şartname (Spec) |
|---|---|---|---|---|
| **Sprint 1** | `T-024` – `T-026` | Tümü **Faz 1 · MVP** | `.lnote` `packageV2`, ikili vuruş kodeki, Arena Undo/Redo | [`05_document_format_storage_and_undo.md`](../specs/05_document_format_storage_and_undo.md) |
| **Sprint 2** | `T-027` – `T-028` | Tümü **Faz 1 · MVP** | SQLite + Cold-Path UI Tercihleri + Adaptif Workspace + 5-Kategorili Ayarlar/İkonlar + QuickLook; 50/50 Canlı Önizlemeli Şablonlar + Dual-CTA + Şifreli Kasa | [`05_document_format_storage_and_undo.md`](../specs/05_document_format_storage_and_undo.md) · [`09_ui_ux_design_system.md`](../specs/09_ui_ux_design_system.md) |
| **Sprint 3** | `T-029` – `T-032` | Tümü **Faz 2 · Pro v1.0** | PDFKit + `PdfImageShrinker`, Çevrimdışı Office, Zengin Metin/LaTeX, Bantlı Export | [`06_pdf_offline_office_and_export.md`](../specs/06_pdf_offline_office_and_export.md) |
| **Sprint 4** | `T-033` – `T-036` | `T-034`, `T-035` **Faz 2** · `T-033`, `T-036` **Faz 3** | HLC+OR-Set CRDT (İşbirlikçi Undo!), CloudKit/WebDAV Delta Sync, WS & LAN HTTP | [`07_crdt_sync_cloud_and_collab.md`](../specs/07_crdt_sync_cloud_and_collab.md) |
| **Sprint 5** | `T-037` – `T-039` | `T-039` **Faz 2** · `T-037`, `T-038` **Faz 3** | 15-dk Ses + Yüzen Ses Kapsülü (`SegmentedSeekBar`) + Live Activity, Cihaz İçi STT, Hibrit OCR + `~300pt` Güzelleştirme Paneli + FTS5 | [`08_audio_ocr_ai_math_and_study.md`](../specs/08_audio_ocr_ai_math_and_study.md) · [`09_ui_ux_design_system.md`](../specs/09_ui_ux_design_system.md) |
| **Sprint 6** | `T-040` – `T-042` | `T-041` **Faz 2** · `T-040`, `T-042` **Faz 3** | 4-Katmanlı 0-Ağırlıklı AI (`AI / Convert to Text`), Sembolik Matematik CAS, FSRS/Anki/Feynman + Yüzen Sayaç Hapı & `LinkBreadcrumb` | [`08_audio_ocr_ai_math_and_study.md`](../specs/08_audio_ocr_ai_math_and_study.md) · [`09_ui_ux_design_system.md`](../specs/09_ui_ux_design_system.md) |

---

## SPRINT 1 — Belge Formatı, Kompakt Kodek & Undo/Redo Motoru (`T-024` – `T-026`)

### `T-024` — Temiz-Oda `.lnote` `packageV2` Belge Konteyneri (`crates/ink-doc/`) [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** Yok *(Day-0'da kilitli `crates/ink-contracts/` sayesinde Dev B ve Dev A 1. günün 1. dakikasından itibaren %100 paralel başlar!)*.
- **Şartname:** [`docs/specs/05_document_format_storage_and_undo.md`](../specs/05_document_format_storage_and_undo.md) (`T-024` bölümü) & [`docs/CONTRACTS.md`](../CONTRACTS.md).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev B (Süleyman / @suleyman) — T-024: Temiz-Oda .lnote packageV2 Belge Konteyneri (crates/ink-doc/)

Genel Kurallar:
- Koordinatör önce `AGENTS.md`, `.agents/rules/architecture.md`, `.agents/rules/ownership.md`, `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` (.lnote packageV2 bölümü) ve `docs/specs/05_document_format_storage_and_undo.md` (`T-024`) dosyalarını okusun.
- Dal hazırlığı: `git checkout main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git pull --rebase origin main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git checkout -b feat/suleyman-T024-lnote-container; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }`.
- İmran'ın `ink-math` motorunu beklemeden mock/sentetik vuruş fikstürleri (`crates/ink-contracts/` tipleri) ve `crates/ink-doc/Cargo.toml` `[dev-dependencies]` içinde hazır olan `tempfile` ile %100 bağımsız geliştir. NOT: `crates/ink-contracts/` ve `Cargo.lock` Day-0'da kilitlidir — `crates/ink-contracts/`'a DOKUNMA ve `Cargo.lock` uyumluluğunu `--locked` ile koru!
- **MODEL ZORUNLULUĞU:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun!

Alt Ajan Kadrosu (5 Ajan — Sıfır Dosya Çakışması):
1. `schema-manifest-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-doc/src/error.rs`, `format.rs`, `manifest.rs`, `basenote.rs`, `page.rs`
   - Görev: 15 durumlu `DocError`, `OnDiskFormat` algılama, `crates/ink-doc/src/lib.rs` ile %100 hizalı `PackageManifest` / `LnoteManifest` (`camelCase`, `schema_checksum: Option<String>`, `active_generation: Option<u64>`, ileriye uyumlu `minReader` kilidi), `page_generations` haritalı `BaseNoteMeta` (`basenote.v{gen}.json`) ve doğrudan `ink_contracts::PdfPagePointer` (`snake_case`: `pdf_hash`, `page_index` — 0 PDF kopyası!) kullanan `PageRecord` (`pages/p{id}.v{gen}.lpage`).
2. `storage-io-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-doc/src/chunk_store.rs`, `atomic_io.rs`, `packager.rs`
   - Görev: İçerik-adresli `chunks/<sha256>.zst` ve tekilleştirilmiş `pdfs/<sha256>.pdf` deposu + GC; atomik geçici-dosya + `fsync` + `rename` + üst-dizin `fsync` + disk alanı koruyucusu; **nesil-damgalı atomik çok-dosyalı kayıt** (`chunks/` -> yeni `pages/p{id}.v{new}.lpage` -> yeni `basenote.v{new}.json` -> tek atomik commit olarak `manifest.lnm` swap + `dir_fsync` sonrası eski nesil temizliği) ve `strokeCountBeforeSaving` yazma-bütünlük kalkanlı `LnotePackager`.
3. `envelope-recovery-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-doc/src/zip_envelope.rs`, `recovery.rs`, `lib.rs`, `crates/ink-doc/tests/packager_tests.rs`
   - Görev: Ek crate eklemeden saf Rust stored-ZIP + CRC-32 (zip-slip & zip-bomb korumalı) `PackageV2 <-> .lnotezip` zarfı, bozuk paket otomatik yedek kurtarma tarayıcısı ve `tempfile` üzerinde uçtan uca TDD test paketi (`minReader` reddi, kanonik `manifest.lnm` + `snake_case` `PdfPagePointer` JSON testi, **her yazım sınırında güç kesintisi → eksiksiz eski VEYA eksiksiz yeni belge kurtarma testi**, 0-PDF-kopya çoğaltma, zip-slip).
4. `code-verifier` (`model-policy.json`) — Tüm uygulama ajanları bitince çalışır:
   - Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`
   - Görev: Tüm `crates/ink-doc/` kodunu hata, uç durum, sahiplik ihlali ve `docs/CONTRACTS.md` uyumu açısından satır satır denetle; `cargo fmt --all -- --check`, `cargo clippy --locked -p ink-doc --all-targets -- -D warnings` ve `cargo test --locked -p ink-doc` komutlarını bizzat çalıştır. Hata varsa ilgili `*-dev` ajanına geri bildir; 0 hata kalınca `handoff-releaser`'a onay ver.
5. `handoff-releaser` (`model-policy.json`) — `code-verifier` ONAYI sonrası TAM OTOMATİK çalışır:
   - Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`
   - Görev: Final test doğrulamasını çalıştır; `docs/TASKBOARD.md` içinde yalnızca `T-024` satırını `Done` yap; yeni `docs/handoff/T-024.md` dosyasına **İmran'ın ajanı (`@imran-1453`)** için ayrıntılı devir notu ekle (değişen dosyalar, hazır `LnotePackager`/`BaseNote`/`PageRecord` fonksiyonları & çağrı örnekleri, açılan `T-021`/`T-025`/`T-026`/`T-027` görevleri); yalnızca göreve ait açık dosya yollarıyla (`git add <dosyalar>`, `git add -A` YASAK!) `feat/suleyman-T024-lnote-container` dalında commit at, `git push -u origin feat/suleyman-T024-lnote-container` yap ve `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows Doğrulama Komutu:**
```powershell
cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo clippy --locked -p ink-doc --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked -p ink-doc; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev A (İmran)'ya El Değiştirme Tetikleyicisi:** `T-024` merge edildiğinde İmran'ın `T-021` (sayfa modeli / Extend Page) için kesin `basenote.json` ve `.lpage` şeması sabitlenir; `handoff-releaser` bunu `docs/handoff/T-024.md` içinde `@imran-1453` adına özetler ve PR açar.

---

### `T-025` — Kompakt İkili Vuruş Kodeki (`crates/ink-doc/src/codec/`) [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-024` `main` dalına merge edilmiş olmalı *(Day-0'da kilitli `crates/ink-contracts/` sayesinde `T-001` beklenmez; İmran `T-003`/`T-007` ile pre-baked genişlik bayrağını onaylamışsa kontrol et, değilse `ink-contracts` bayrağı üzerinden devam et)*.
- **Şartname:** [`docs/specs/05_document_format_storage_and_undo.md`](../specs/05_document_format_storage_and_undo.md) (`T-025` bölümü) & [`docs/CONTRACTS.md`](../CONTRACTS.md) (§5.4).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev B (Süleyman / @suleyman) — T-025: Kompakt İkili Vuruş Kodeki (crates/ink-doc/src/codec/)

Genel Kurallar:
- Koordinatör önce `AGENTS.md`, `.agents/rules/ownership.md`, `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` (§5.4 `INKS` ikili akış sözleşmesi) ve `docs/specs/05_document_format_storage_and_undo.md` (`T-025`) dosyalarını okusun.
- Dal hazırlığı: `git checkout main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git pull --rebase origin main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git checkout -b feat/suleyman-T025-binary-stroke-codec; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }`. `Cargo.lock` uyumluluğunu `--locked` ile koru.
- **MODEL ZORUNLULUĞU:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun!

Alt Ajan Kadrosu (4 Ajan — Sıfır Dosya Çakışması):
1. `bitstream-quant-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-doc/src/codec/header.rs`, `varint.rs`, `quantize.rs`
   - Görev: `docs/CONTRACTS.md` §5.4 ile %100 bit-birebir kanonik `INKS` v1 başlığı (`0..4 = b"INKS"`, `4 = 0x01`, `5 = channel_mask`, `6.. = point_count` varint) + çoklu vuruş katman yığını için `INKB` v1 zarfı, ZigZag + dal-sız LEB128 varint kodlayıcı/çözücü, `0.01 pt` sabit-noktalı kuantizasyon, 2. derece delta tahmincisi ve sabit altın ikili vektör testi (`49 4E 4B 53 01 21 01 C8 01 90 03 64 00`).
2. `soa-codec-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-doc/src/codec/stroke_codec.rs`, `mod.rs`, `crates/ink-doc/src/lib.rs` (codec re-export), `crates/ink-doc/tests/codec_proptest.rs`
   - Görev: Bellek-içi `24 B` `StrokePoint` yapısını SoA sütun paketleme + `ChannelMask` + Zstd (level 3) ile sıkıştır (pre-baked vektör kalemlerde gereksiz `force`/`altitude`/`azimuth` kanallarını atlayarak `%40–50` tasarruf; dokulu fırçalarda tüm eğim/opaklık kanallarını koru). `proptest` ile 10.000 rastgele vuruş round-trip, bozuk byte fuzz güvenliği ve `>= %40` sıkıştırma testi yaz.
3. `code-verifier` (`model-policy.json`) — Uygulama ajanları bitince çalışır:
   - Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`
   - Görev: `docs/CONTRACTS.md` §5.4 uyumu, taşma/bozuk giriş panik koruması, sıkıştırma oranı kanıtı, `cargo fmt --all -- --check`, `cargo clippy --locked -p ink-doc --all-targets -- -D warnings` ve `cargo test --locked -p ink-doc codec` doğrulaması. Onay verince `handoff-releaser`'ı tetikle.
4. `handoff-releaser` (`model-policy.json`) — `code-verifier` ONAYI sonrası TAM OTOMATİK çalışır:
   - Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`
   - Görev: Final testleri çalıştır; `docs/TASKBOARD.md`'de yalnızca `T-025`'i `Done` yap; yeni `docs/handoff/T-025.md` dosyasına **İmran'ın ajanı (`@imran-1453`)** için devir notu ekle (değişen dosyalar, ölçülen bayt/nokta oranı, `encode_strokes_zstd`/`decode_strokes_zstd` çağrı örnekleri ve `T-012` `ink-sandbox` uyumluluğu); yalnızca göreve ait açık dosya yollarıyla (`git add <dosyalar>`, `git add -A` YASAK!) `feat/suleyman-T025-binary-stroke-codec` üzerinde commit + push + `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows Doğrulama Komutu:**
```powershell
cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo clippy --locked -p ink-doc --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked -p ink-doc codec; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev A (İmran)'ya El Değiştirme Tetikleyicisi:** Elde edilen bayt/nokta oranını ve fırça-tipi kanal bayraklarını `docs/handoff/T-025.md` içine yazar; İmran bunu `T-012` `ink-sandbox` dışa/içe aktarımında doğrudan kullanır.

---

### `T-026` — Rust Arena Tabanlı Komut Undo/Redo Motoru (`crates/ink-doc/src/undo/`) [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-024`, `T-025` `main` dalına merge edilmiş olmalı.
- **Şartname:** [`docs/specs/05_document_format_storage_and_undo.md`](../specs/05_document_format_storage_and_undo.md) (`T-026` bölümü) & [`docs/CONTRACTS.md`](../CONTRACTS.md).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev B (Süleyman / @suleyman) — T-026: Rust Arena Tabanlı Komut Undo/Redo Motoru (crates/ink-doc/src/undo/)

Genel Kurallar:
- Koordinatör önce `AGENTS.md`, `.agents/rules/ownership.md`, `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` ve `docs/specs/05_document_format_storage_and_undo.md` (`T-026`) dosyalarını okusun.
- Dal hazırlığı: `git checkout main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git pull --rebase origin main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git checkout -b feat/suleyman-T026-arena-undo-redo; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }`. `Cargo.lock` uyumluluğunu `--locked` ile koru.
- **MODEL ZORUNLULUĞU:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun!

Alt Ajan Kadrosu (5 Ajan — Sıfır Dosya Çakışması):
1. `arena-cmd-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-doc/src/undo/arena.rs`, `command.rs`
   - Görev: `PayloadArena` (`T-025` sıkıştırılmış silinen/eski vuruş slab + reclaim havuzu) ve 13 atomik varyantlı `UndoCommand` (`AddStroke`, `EraseStrokes`, `SplitStrokeByEraser`, `TransformStrokes`, `RecolorStrokes`, `AddLayer`, `DeleteLayer`, `ReorderLayer`, `MergeLayers`, `AddPage`, `DeletePage`, `ReorderPage`, `ModifyAttachment`) + kesin bellek hesabı + `T-033` CRDT uyumlu `OpId`.
2. `tx-history-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-doc/src/undo/transaction.rs`, `history.rs`
   - Görev: `TransactionBuilder` (tek silgi süpürmesiyle 40 vuruş kesmek = 1 Undo adımı), `350 ms` birleştirme (coalescing) ve bellek-tavanlı halka tampon (`undo_ring: VecDeque`, `redo_stack: Vec`).
3. `apply-test-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-doc/src/undo/apply.rs`, `mod.rs`, `crates/ink-doc/src/lib.rs` (undo re-export), `crates/ink-doc/tests/undo_tests.rs`
   - Görev: Belge durumuna forward/inverse uygulama, `DirtyRegion` bildirimi ve 13 komut üzerinde `proptest` `apply -> undo -> redo` 0-drift model kontrolü + bellek tavanı tahliye testleri.
4. `code-verifier` (`model-policy.json`) — Uygulama ajanları bitince çalışır:
   - Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`
   - Görev: Tüm 13 komutun geri-alınabilirliğini, `SplitStrokeByEraser` ve katman komutlarının `docs/CONTRACTS.md` paritesini, bellek sızıntısı olmamasını, `cargo fmt --all -- --check`, `cargo clippy --locked -p ink-doc --all-targets -- -D warnings` ve `cargo test --locked -p ink-doc undo` sonuçlarını denetle. Onay verince `handoff-releaser`'ı tetikle.
5. `handoff-releaser` (`model-policy.json`) — `code-verifier` ONAYI sonrası TAM OTOMATİK çalışır:
   - Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`
   - Görev: Final testleri çalıştır; `docs/TASKBOARD.md`'de yalnızca `T-026`'yı `Done` yap; yeni `docs/handoff/T-026.md` dosyasına **İmran'ın ajanı (`@imran-1453`)** için KRİTİK devir notu yaz (`T-020` iki/üç parmak Undo/Redo ve `T-022` Çoklu Katman UI kilidini açan `UndoEngine`/`SplitStrokeByEraser`/katman API'leri + çağrı örnekleri); yalnızca göreve ait açık dosya yollarıyla (`git add <dosyalar>`, `git add -A` YASAK!) `feat/suleyman-T026-arena-undo-redo` commit + push + `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows Doğrulama Komutu:**
```powershell
cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo clippy --locked -p ink-doc --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked -p ink-doc undo; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev A (İmran)'ya El Değiştirme Tetikleyicisi:** **KRİTİK!** `SplitStrokeByEraser` ve katman komutlarının kesin Rust/FFI arayüzü hazır olur — İmran'ın `T-020` (iki/üç parmak Undo/Redo) ve `T-022` (Çoklu Katman UI) görevlerinin kilidini açar.

---

## SPRINT 2 — SQLite Metadata, Prosedürel Şablonlar & Şifreli Kasa (`T-027` – `T-028`)

### `T-027` — Yerel Metadata Deposu (`meta.sqlite`), UI/Kalem Ergonomisi Kalıcılığı (`UniFFI`), Adaptif Workspace, 5-Kategorili Ayarlar & $O(1)$ QuickLook [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-024` `main` dalına merge edilmiş olmalı.
- **Şartname:** [`docs/specs/05_document_format_storage_and_undo.md`](../specs/05_document_format_storage_and_undo.md) (`T-027` bölümü), [`docs/specs/09_ui_ux_design_system.md`](../specs/09_ui_ux_design_system.md) (Bölüm 7–8) & [`docs/CONTRACTS.md`](../CONTRACTS.md) (Bölüm 4 & Bölüm 8 Soğuk Yol UI Sözleşmeleri).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev B (Süleyman / @suleyman) — T-027: SQLite WAL/FTS5/LexoRank Deposu, Cold-Path UI/Kalem Tercihleri (UniFFI), Adaptif Workspace, 5-Kategorili Ayarlar & O(1) QuickLook

Genel Kurallar:
- Koordinatör önce `AGENTS.md`, `.agents/rules/architecture.md`, `.agents/rules/ownership.md`, `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` (özellikle Bölüm 8: `ToolbarLayoutConfig`, `CustomPenCaseConfig`, `PenSlotConfig`, `EraserPreferences`, `ToolPaletteLibrary`, `AppearanceEyeCareConfig`, `LassoFilterMask`), `docs/specs/09_ui_ux_design_system.md` ve `docs/specs/05_document_format_storage_and_undo.md` (`T-027`) dosyalarını okusun.
- Dal hazırlığı: `git checkout main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git pull --rebase origin main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git checkout -b feat/suleyman-T027-sqlite-workspace-quicklook; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }`. `Cargo.lock` uyumluluğunu `--locked` ile koru.
- Windows'ta SQLite `:memory:` ve geçici klasör fikstürleriyle %100 test edilebilir kur; İmran'ın iOS hedefini bekleme.
- **MODEL ZORUNLULUĞU:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun!

Alt Ajan Kadrosu (5 Ajan — Sıfır Dosya Çakışması):
1. `sqlite-core-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-storage/Cargo.toml`, `crates/ink-storage/src/db.rs`, `migrations.rs`, `lexorank.rs`, `lib.rs`
   - Görev: `meta.sqlite` (`PRAGMA journal_mode=WAL;`, `foreign_keys=ON;`, `user_version` v1 migrasyonları: `folders`, `documents`, `pages`, `tags`, `bookmarks`, Türkçe `unicode61 remove_diacritics 2` `ocr_fts5`, R-Tree, `sync_state` VE `CONTRACTS.md` §8.6 kanonik `ui_preferences` tablosu) + Base-36 $O(1)$ LexoRank (`between`, `mid`, çakışma/rebalance) motoru.
2. `storage-repos-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-storage/src/{folder_repo.rs,doc_repo.rs,page_repo.rs,search_repo.rs,trash_repo.rs,sync_repo.rs,ui_prefs_repo.rs}`, `crates/ink-ffi/src/cold_path.rs`, `crates/ink-storage/tests/storage_tests.rs`
   - Görev: Klasör/belge/sayfa/çöp kutusu (30 günlük soft-delete)/sync CRUD depoları + **`ui_prefs_repo.rs` & `crates/ink-ffi/src/cold_path.rs` (`UniFFI` `UiPreferencesApi`)**: `CustomPenCaseConfig` & `PenSlotConfig` (çoklu kalem slotları + `BrushConfigC` parametreleri + 3 hızlı kalınlık + dinamik hızlı renkler, min-1-kalem silme kilidi & maks-16 slot), `ToolbarLayoutConfig` (`floating` vs `topSticky`, sol/sağ fonksiyon sırası, gizli araçlar, dock kenarı), `EraserPreferences` (3 mod, `auto_deselect_after_use`, `erase_highlighter_only`, `erase_masking_tapes`) + `LassoFilterMask`, **Araç Bazlı %100 İzole `ToolPaletteLibrary`** (`NamedColorPalette`, araç başına bağımsız aktif palet + özel adlandırılmış paletler + `.json` import/export) ve `AppearanceEyeCareConfig` (Sistem/Açık/Koyu, OKLab Akıllı Koyu Kağıt, Sıcak Krem kağıt sıcaklığı, Dışa Aktarmada Orijinal Açık Kağıt) kalıcılığını sağla ki İmran'ın Editör UI katmanı SQLite bağımlılığı olmadan tüketsin! 500 sayfada `< 5 ms` soğuk Türkçe FTS5, LexoRank stres ve UI tercih round-trip testlerini yaz.
3. `workspace-quicklook-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/Workspace/{WorkspaceRootView.swift,FolderSidebarView.swift,NoteGridView.swift,PhoneQuickCreatePill.swift,BatchActionBar.swift,WorkspaceViewModel.swift}`, `apple/InkForgeApp/Workspace/Settings/{WorkspaceSettingsSplitView.swift,AlternateIconPickerView.swift}`, `apple/Extensions/ThumbnailExtension/{Info.plist,ThumbnailProvider.swift,PackageThumbReader.swift}` *(NOT: `ThumbnailExtension` `app-extension` hedefini `apple/project.yml` içine eklemek ve `InkForgeApp/PlugIns` içine gömmek çift onaylı küçük bir `contract/T027-quicklook-target` ön-PR'ı ile yapılır; tek kanonik UTI: **`com.inkforge.lnote`**!)*
   - Görev: Akıcı `UICollectionViewCompositionalLayout` / `LazyVGrid(.adaptive(minimum: 150))` Çalışma Alanı (sabit dar `112pt` kart hilesi ve iç içe `ScrollView` YASAK; iPad tam ekran / Stage Manager / Split View + kompakt iPhone alt başparmak kapsülü & oluşturma alt sayfası, gerçek `1:1 pt` ölçekleme — `0.84×` küçültme YASAK, tüm etkileşim alanları `>= 44x44pt` Apple HIG, `Dynamic Type`, tek kaynaklı Liquid Glass semantik token'lar) + 8 eylemli toplu işlem çubuğu; **Yalın 5 Kategorili `NavigationSplitView` Ayarlar** (`Appearance & Icons`, `Pen Case & Apple Pencil Pro`, `Paper & Defaults`, `Cloud & Sync`, `Privacy & Vault` — 0 promosyon banner'ı, 0 debug dizesi) + `UIApplication.shared.setAlternateIconName(_:)` ile **yeniden başlatmasız 8–10 küratörlü alternatif uygulama ikonu**; ve `< 15 MB` RAM / `< 15 ms` $O(1)$ QuickLook `ThumbnailProvider` (kanonik UTI **`com.inkforge.lnote`**, `.icloud` placeholder korumalı).
4. `code-verifier` (`model-policy.json`) — Uygulama ajanları bitince çalışır:
   - Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`
   - Görev: `docs/CONTRACTS.md` Bölüm 8 şema paritesi (`CustomPenCaseConfig`, `ToolbarLayoutConfig`, `EraserPreferences`, `ToolPaletteLibrary`, `AppearanceEyeCareConfig`, `LassoFilterMask`), araç bazlı palet izolasyonu, min-1-kalem koruması, `>= 44x44pt` HIG hedefleri, 0 promosyon banner'ı / 0 debug dizesi, yeniden başlatmasız ikon değişimi, `< 5 ms` Türkçe FTS5, LexoRank, kilitli klasör silme koruması; `cargo fmt --all -- --check`, `cargo clippy --locked -p ink-storage -p ink-ffi --all-targets -- -D warnings`, `cargo test --locked -p ink-storage` ve `cargo test --locked --release -p ink-ffi` denetimi. Onay verince `handoff-releaser`'ı tetikle.
5. `handoff-releaser` (`model-policy.json`) — `code-verifier` ONAYI sonrası TAM OTOMATİK çalışır:
   - Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`
   - Görev: Final testleri çalıştır; `docs/TASKBOARD.md`'de yalnızca `T-027`'yi `Done` yap; yeni `docs/handoff/T-027.md` dosyasına **İmran'ın ajanı (`@imran-1453`)** için devir notu ekle (hazır `UiPreferencesApi` soğuk-yol `UniFFI` fonksiyonları, Workspace belge seçici protokolü, açılan `T-019`..`T-023` Editör UI ve `T-028`/`T-031`/`T-039` görevleri); yalnızca ilgili dosyaları açıkça ekleyerek (`git add <dosyalar>` — `git add -A` YASAK!) `feat/suleyman-T027-sqlite-workspace-quicklook` üzerinde commit + push + `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows Doğrulama Komutu:**
```powershell
cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo clippy --locked -p ink-storage -p ink-ffi --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked -p ink-storage; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked --release -p ink-ffi; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev A (İmran)'ya El Değiştirme Tetikleyicisi:** Çalışma Alanı belge seçici protokolü ve `crates/ink-ffi/src/cold_path.rs` üzerindeki `UiPreferencesApi` (`CustomPenCaseConfig`, `ToolbarLayoutConfig`, `EraserPreferences`, `ToolPaletteLibrary`, `AppearanceEyeCareConfig`, `LassoFilterMask`) hazır olur; İmran'ın `T-019`..`T-023` kalem kutusu, araç çubuğu, kement ve bölünmüş ekran görevlerini sıfır SQLite bağımlılığıyla besler.

---

### `T-028` — Prosedürel Vektör Kağıt Şablon Motoru (`< 20 KB`), 50/50 Canlı Önizlemeli Not Oluşturma, Dual-CTA Şablon Değiştirici & Kriptografik Not Kasası [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-027` `main` dalına merge edilmiş olmalı.
- **Şartname:** [`docs/specs/05_document_format_storage_and_undo.md`](../specs/05_document_format_storage_and_undo.md) (`T-028` bölümü), [`docs/specs/09_ui_ux_design_system.md`](../specs/09_ui_ux_design_system.md) (Bölüm 7–8) & [`.agents/rules/architecture.md`](../../.agents/rules/architecture.md).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev B (Süleyman / @suleyman) — T-028: Prosedürel Vektör Kağıt Şablon Motoru (< 20 KB), 50/50 Canlı Önizlemeli Create Note, Dual-CTA Şablon Değiştirici & Argon2id Şifreli Kasa

Genel Kurallar:
- Koordinatör önce `AGENTS.md`, `.agents/rules/architecture.md` (< 20 KB prosedürel şablon, gerçek AEAD şifreleme, 0 sabit anahtar!), `.agents/rules/ownership.md`, `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` (Bölüm 8 `AppearanceEyeCareConfig` dahil), `docs/specs/09_ui_ux_design_system.md` (Bölüm 7–8) ve `docs/specs/05_document_format_storage_and_undo.md` (`T-028`) dosyalarını okusun.
- Dal hazırlığı: `git checkout main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git pull --rebase origin main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git checkout -b feat/suleyman-T028-templates-vault; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }`. `Cargo.lock` uyumluluğunu `--locked` ile koru.
- **MODEL ZORUNLULUĞU:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun!

Alt Ajan Kadrosu (5 Ajan — Sıfır Dosya Çakışması):
1. `template-assets-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-storage/src/template/{mod.rs,paper_size.rs,schema.rs,generator.rs,presets.rs}`, `crates/ink-storage/src/assets/{mod.rs,manifest.rs,cache.rs}`
   - Görev: Kesin ISO 216 & US PostScript noktaları (A3/A4/A5/A6/Letter/Legal/Tabloid/Custom — sıfır 1-pt MediaBox hatası!), 16 stil (`Blank`, `Ruled`, `CollegeRule`, `Grid`, `DotGrid`, `CornellRuled`, `CornellGrid`, `McKinsey`, `2/3 Sütun`, `MusicStaff`, `IsometricGrid`, `HexGrid`, `EbbinghausReview`/Planlayıcı), `TemplateApplyScope` (`CurrentPage` vs `AllPages`), `blend_paper_warmth_rgba` (`Saf Beyaz #FFFFFF <-> Göz Koruyucu Sıcak Krem #FFFEEA`), `< 20 KB` JSON katalog + 4 kovalı ODR kapak/çıkartma/font önbellek yöneticisi.
2. `vault-crypto-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-storage/src/vault/{mod.rs,kdf.rs,aead.rs,header.rs,session.rs}`, `crates/ink-storage/Cargo.toml`, `crates/ink-storage/src/lib.rs` (template/assets/vault export)
   - Görev: Argon2id (`m=65536 KiB, t=3, p=4`) KDF + parça başı benzersiz CSPRNG nonce ve `doc_id` AAD bağlı ChaCha20-Poly1305 AEAD, `INKV` iki katmanlı MEK/DEK sarma başlığı, `ZeroizeOnDrop` oturum kilidi — sıfır sabit anahtar!
3. `template-vault-swift-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/Workspace/Templates/{CreateNoteDialogView.swift,LivePaperPreviewCanvas.swift,TemplateSwitcherSheet.swift}`, `apple/InkForgeApp/Workspace/Vault/{KeychainEnclaveBridge.swift,VaultUnlockSheet.swift}`, `crates/ink-storage/tests/template_vault_tests.rs`
   - Görev: **50/50 Bölünmüş iPad Not Oluşturma Diyaloğu (`CreateNoteDialogView`)**: sol yarıda her değişikliğe 60/120 Hz anında tepki veren canlı prosedürel kağıt & kapak önizlemesi (`LivePaperPreviewCanvas`), sağ yarıda yapışkan şablon kategorileri (iç içe yatay karusel YASAK!), kağıt arka plan rengi + Sıcak Krem göz koruma tonu, çizgi rengi, **kesintisiz satır aralığı kaydırıcısı + `±` butonları**, sayfa boyutu & dikey/yatay yön seçici (`>= 44x44pt` HIG dokunma hedefleri, `Dynamic Type` — sabit metin boyutu hatası YASAK!); **Editör İçi Çift Hedefli (`Dual-CTA`) Şablon Değiştirici (`TemplateSwitcherSheet`)**: canlı önizlemeyle açık **`Sadece Bu Sayfa` (`Current Page`)** vs **`Tüm Sayfalar` (`All Pages`)** onay butonları + `T-026` Undo entegrasyonu; `SecAccessControl (.biometryCurrentSet)` FaceID/TouchID + `VaultUnlockSheet`; ve Rust ISO-216 / `< 20 KB` / `CurrentPage` vs `AllPages` / AEAD tamper reddi testleri.
4. `code-verifier` (`model-policy.json`) — Uygulama ajanları bitince çalışır:
   - Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`
   - Görev: Sabit anahtar/nonce tekrarı/AAD eksikliği güvenlik taraması, `< 20 KB` şablon boyutu ve ISO 216 kesinliği, 50/50 canlı önizleme & Dual-CTA (`Sadece Bu Sayfa` vs `Tüm Sayfalar`) bağlantısı, `>= 44x44pt` dokunma alanları ve `Dynamic Type` denetimi; `cargo fmt --all -- --check`, `cargo clippy --locked -p ink-storage --all-targets -- -D warnings` ve `cargo test --locked -p ink-storage vault template` çalıştır. Onay verince `handoff-releaser`'ı tetikle.
5. `handoff-releaser` (`model-policy.json`) — `code-verifier` ONAYI sonrası TAM OTOMATİK çalışır:
   - Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`
   - Görev: Final testleri çalıştır; `docs/TASKBOARD.md`'de yalnızca `T-028`'i `Done` yap; yeni `docs/handoff/T-028.md` dosyasına **İmran'ın ajanı (`@imran-1453`)** için KRİTİK devir notu ekle (`T-016` prosedürel kağıt Metal shader'ında GPU uniform'u olarak okunacak kesin `PaperTemplateSpec` + `blend_paper_warmth_rgba` alanları ve editör içi `TemplateSwitcherSheet` Dual-CTA bağlantısı); yalnızca ilgili dosyaları açıkça ekleyerek (`git add <dosyalar>` — `git add -A` YASAK!) `feat/suleyman-T028-templates-vault` üzerinde commit + push + `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows Doğrulama Komutu:**
```powershell
cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo clippy --locked -p ink-storage --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked -p ink-storage vault template; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev A (İmran)'ya El Değiştirme Tetikleyicisi:** **KRİTİK!** Prosedürel şablon parametre struct'ı (`PaperTemplateSpec`), kağıt sıcaklığı harmanlama fonksiyonu ve `TemplateSwitcherSheet` Dual-CTA (`Sadece Bu Sayfa` / `Tüm Sayfalar`) arayüzü `docs/handoff/T-028.md` içine eklenir; İmran `T-016` Metal kağıt shader'ında ve `T-021`/`T-023` editör menüsünde birebir bunları tüketir!

---

## SPRINT 3 — PDF Motoru, Çevrimdışı Office, Zengin Metin & Bantlı Export (`T-029` – `T-032`)

### `T-029` — Yüksek Performanslı PDF Motoru & `PdfImageShrinker` OOM Kalkanı [Faz 2 · Pro v1.0]

- **Bağımlılık Kontrolü:** `T-024`, `T-027` `main` dalına merge edilmiş olmalı *(İmran'ın `T-014` Xcode projesi henüz oluşmadıysa Swift modül dosyalarını + `PdfEngineAdapter` protokolünü ve `PdfEngineTests.swift` testlerini bağımsız oluştur)*.
- **Şartname:** [`docs/specs/06_pdf_offline_office_and_export.md`](../specs/06_pdf_offline_office_and_export.md) (`T-029` bölümü) & [`docs/CONTRACTS.md`](../CONTRACTS.md).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev B (Süleyman / @suleyman) — T-029: Yüksek Performanslı PDF Motoru & PdfImageShrinker OOM Kalkanı

Genel Kurallar:
- Koordinatör önce `AGENTS.md`, `.agents/rules/architecture.md` (< 350 MB 500-sayfa PDF PSS hedefi!), `.agents/rules/ownership.md`, `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` ve `docs/specs/06_pdf_offline_office_and_export.md` (`T-029`) dosyalarını okusun.
- Dal hazırlığı: `git checkout main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git pull --rebase origin main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git checkout -b feat/suleyman-T029; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }`.
- **MODEL ZORUNLULUĞU:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun!

Alt Ajan Kadrosu (5 Ajan — Sıfır Dosya Çakışması):
1. `pdf-core-adapter-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/PDF/{PdfEngineAdapter.swift,ApplePdfKitAdapter.swift,PdfTileLayerView.swift,WeakTileLayerProxy.swift,PdfMemoryBudget.swift}`
   - Görev: Platform-agnostik `PdfEngineAdapter` (gelecek Android `PDFium` uyumlu), `PDFKit`/`CGPDFDocument` + CJK/Unicode yedek font akışı, `fadeDuration = 0` çift aşamalı `CATiledLayer`, arka plan thread UAF korumalı `WeakTileLayerProxy` ve `min(avail*0.20, 400 MB)` `PdfMemoryBudget` (İmran `T-018` `avail/4` bütçesine saygılı).
2. `pdf-shrinker-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/PDF/{PdfImageShrinker.swift,PdfIncrementalPatcher.swift}`
   - Görev: PDF XRef / Object Stream tarayıcısı + 100 MP / `> 24 MP` gömülü XObject görsellerini render öncesi küçülten `PdfImageShrinker` ve orijinal PDF baytlarını kopyalamadan artımlı appendix yazan `PdfIncrementalPatcher`.
3. `pdf-nav-tests-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/PDF/{PdfOutlineExtractor.swift,PdfLinkNavigator.swift,PdfTextSelectionBridge.swift,PdfPasswordSheet.swift}`, `apple/InkForgeTests/DevB/PdfEngineTests.swift`
   - Görev: Parolalı PDF açma, hiyerarşik `PDFOutline`, multi-quad köprü + geri dönüş yığını (breadcrumb), metin seçimi/vurgulayıcı kenetlenmesi ve 100 MP shrink / artımlı PDF / parola / outline / link birim testleri.
4. `code-verifier` (`model-policy.json`) — Uygulama ajanları bitince çalışır:
   - Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`
   - Görev: Bellek bütçesi, `WeakTileLayerProxy` thread güvenliği, `PdfTileProvider` sözleşme uyumu, Swift 6 `Sendable` disiplini, sahiplik sınırları ve `cargo test --workspace` denetimi. Onay verince `handoff-releaser`'ı tetikle.
5. `handoff-releaser` (`model-policy.json`) — `code-verifier` ONAYI sonrası TAM OTOMATİK çalışır:
   - Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`
   - Görev: Final kontrolleri çalıştır; `docs/TASKBOARD.md`'de `T-029`'u `Done` yap; yeni `docs/handoff/T-029.md` dosyasına **İmran'ın ajanı (`@imran-1453`)** için devir notu ekle (`T-017` Tembel `MetalCanvasView` katmanının sıfır kopyayla okuyacağı `PdfTileProvider` / `PdfEngineAdapter` protokolü + çağrı örneği); yalnızca ilgili dosyaları açıkça ekleyerek (`git add <dosyalar>`, `git add -A` YASAK!) `feat/suleyman-T029` commit + push + `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows / macOS CI Doğrulama Komutu:**
```powershell
cargo test --workspace; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
gh run watch --exit-status; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev A (İmran)'ya El Değiştirme Tetikleyicisi:** PDF sayfa dokusu sağlayıcı protokolü (`PdfTileProvider`) `docs/handoff/` içine yazılır; İmran'ın `T-017` Tembel `MetalCanvasView` katmanı PDF arka planını sıfır kopyayla alt katman olarak gösterir.

---

### `T-030` — %100 Çevrimdışı JS Office → PDF Dönüştürücü (`apple/InkForgeApp/OfficeConvert/`) [Faz 2 · Pro v1.0]

- **Bağımlılık Kontrolü:** `T-029` `main` dalına merge edilmiş olmalı.
- **Şartname:** [`docs/specs/06_pdf_offline_office_and_export.md`](../specs/06_pdf_offline_office_and_export.md) (`T-030` bölümü).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev B (Süleyman / @suleyman) — T-030: %100 Çevrimdışı JS Office -> PDF Dönüştürücü (apple/InkForgeApp/OfficeConvert/)

Genel Kurallar:
- Koordinatör önce `AGENTS.md`, `.agents/rules/architecture.md` (0 bulut maliyeti, 0 ağ sızıntısı, Base64 yerine ham ArrayBuffer ile %60 az RAM!), `.agents/rules/ownership.md`, `.agents/skills/swarm-task-execution/SKILL.md` ve `docs/specs/06_pdf_offline_office_and_export.md` (`T-030`) dosyalarını okusun.
- Dal hazırlığı: `git checkout main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git pull --rebase origin main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git checkout -b feat/suleyman-T030; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }`.
- **MODEL ZORUNLULUĞU:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun!

Alt Ajan Kadrosu (5 Ajan — Sıfır Dosya Çakışması):
1. `office-orchestrator-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/OfficeConvert/{OfficeFormat.swift,OfficeConverter.swift,OfflineSchemeHandler.swift,PrintPagePdfRenderer.swift}`
   - Görev: Sihirli bayt doğrulaması (`.docx`, `.pptx`, `.doc`, `.ppt`), `inkforge-office://` `WKURLSchemeHandler` ham `ArrayBuffer` aktarımı (Base64 YASAK!), `60 s` zaman aşımı + 1x `WebContentProcess` çökme yeniden denemesi + iptal koruması + `UIPrintPageRenderer`/`UIGraphicsPDFRenderer` vektör PDF üretici.
2. `office-converters-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/OfficeConvert/{DocxWebConverter.swift,PptxWebConverter.swift,LegacyOleWebConverter.swift}`
   - Görev: `.docx` DOM sayfa kırılımlı PDF, `.pptx` SVG slayt-bazlı PDF ve `.doc`/`.ppt` WebKit yerleşik OLE2 yedeği.
3. `office-webbundle-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/OfficeConvert/Resources/OfficeBundle/{docx-shell.html,pptx-shell.html,README_VENDOR.md}`, `apple/InkForgeTests/DevB/OfficeConvertTests.swift`
   - Görev: Sıkı sıfır-ağ CSP (`default-src 'none'; script-src 'self' 'unsafe-inline';`) içeren HTML kabukları, `<= 2.2 MB` sıkıştırılmamış MIT vendor paket manifesti (`jszip`, `docx-preview`, `pptx-preview`) ve sihirli-bayt / CSP / zaman-aşımı testleri.
4. `code-verifier` (`model-policy.json`) — Uygulama ajanları bitince çalışır:
   - Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`
   - Görev: Ağ sızıntısı (harici CDN/URL yok), Base64 RAM şişmesi yok, `<= 2.2 MB` boyut sınırı, iptal/zaman aşımı koruması ve `cargo test --workspace` denetimi. Onay verince `handoff-releaser`'ı tetikle.
5. `handoff-releaser` (`model-policy.json`) — `code-verifier` ONAYI sonrası TAM OTOMATİK çalışır:
   - Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`
   - Görev: Final doğrulama yap; `docs/TASKBOARD.md`'de `T-030`'u `Done` yap; yeni `docs/handoff/T-030.md` dosyasına **İmran'ın ajanı (`@imran-1453`)** için devir notu ekle (`OfficeConverter` çağrı örneği ve `T-029`/`T-024` `PdfPagePointer` hattı bağlantısı); yalnızca ilgili dosyaları açıkça ekleyerek (`git add <dosyalar>`, `git add -A` YASAK!) `feat/suleyman-T030` commit + push + `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **macOS CI Doğrulama Komutu:**
```powershell
gh run watch --exit-status
```
- **Dev A (İmran)'ya El Değiştirme Tetikleyicisi:** Bloklayıcı bağımlılık yok (üretilen PDF doğrudan `T-029` + `T-024` `PdfPagePointer` hattına girer).

---

### `T-031` — Zengin Metin Kutusu, Satır İçi KaTeX/LaTeX Matematik Kartları & `VisionKit` Belge Tarayıcı [Faz 2 · Pro v1.0]

- **Bağımlılık Kontrolü:** `T-024`, `T-026`, `T-027` `main` dalına merge edilmiş olmalı.
- **Şartname:** [`docs/specs/06_pdf_offline_office_and_export.md`](../specs/06_pdf_offline_office_and_export.md) (`T-031` bölümü).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev B (Süleyman / @suleyman) — T-031: Zengin Metin Kutusu, Satır İçi LaTeX Kartları & VisionKit Tarayıcı/Kırpıcı

Genel Kurallar:
- Koordinatör önce `AGENTS.md`, `.agents/rules/architecture.md` (0 MB OS tarayıcı — 19.3 MB OpenCV YASAK!), `.agents/rules/ownership.md`, `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` ve `docs/specs/06_pdf_offline_office_and_export.md` (`T-031`) dosyalarını okusun.
- Dal hazırlığı: `git checkout main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git pull --rebase origin main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git checkout -b feat/suleyman-T031; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }`.
- **MODEL ZORUNLULUĞU:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun!

Alt Ajan Kadrosu (5 Ajan — Sıfır Dosya Çakışması):
1. `attachments-rust-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-doc/src/attachments.rs`, `crates/ink-doc/src/lib.rs` (attachments export), `crates/ink-doc/tests/attachment_tests.rs`
   - Görev: `AttachmentRecord`, `RichTextPayload`, `LatexMathPayload`, `ImagePayload`, `HyperlinkPayload` veri yapıları, `T-026` `ModifyAttachment` Undo komutu bağlaması ve serde round-trip + sınır doğrulama testleri.
2. `richtext-latex-swift-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/Workspace/Attachments/{RichTextAttachmentView.swift,RichTextToolbar.swift,MarkdownBridge.swift,LatexMathCardView.swift,LatexRendererPool.swift}`
   - Görev: TextKit 2 (`NSTextLayoutManager`) + Scribble anahtarlı Zengin Metin Kutusu, CommonMark Markdown köprüsü, tekil paylaşımlı offscreen `WKWebView` + sıfır-ağ CSP KaTeX/MathLive satır içi LaTeX kartı.
3. `vision-cropper-swift-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/Workspace/Attachments/{DocumentScannerCoordinator.swift,SubjectCutoutService.swift,ImageCropperView.swift,StickerSaver.swift}`
   - Görev: `VNDocumentCameraViewController` (0 MB OS tarayıcı), `VNGenerateForegroundInstanceMaskRequest` konu/çıkartma kesimi, dikdörtgen + serbest el (`CGPath eoFill`) kırpıcı ve WebP kayıpsız çıkartma koruyucusu (`<= 1024 px`, `<= 2 MiB`).
4. `code-verifier` (`model-policy.json`) — Uygulama ajanları bitince çalışır:
   - Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`
   - Görev: OpenCV/ağ sızıntısı yokluğu, `T-026` Undo bağlantısı, çıkartma boyut sınırları, `cargo fmt --all -- --check`, `cargo clippy -p ink-doc --all-targets -- -D warnings` ve `cargo test -p ink-doc` denetimi. Onay verince `handoff-releaser`'ı tetikle.
5. `handoff-releaser` (`model-policy.json`) — `code-verifier` ONAYI sonrası TAM OTOMATİK çalışır:
   - Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`
   - Görev: Final testleri çalıştır; `docs/TASKBOARD.md`'de `T-031`'i `Done` yap; yeni `docs/handoff/T-031.md` dosyasına **İmran'ın ajanı (`@imran-1453`)** için devir notu ekle (`T-019` `InkTouchView` dokunma yönlendiricisinin kullanacağı metin/LaTeX/görsel eklerinin dikdörtgen hit-test sınır sözleşmesi + çağrı örneği); yalnızca ilgili dosyaları açıkça ekleyerek (`git add <dosyalar>`, `git add -A` YASAK!) `feat/suleyman-T031` commit + push + `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows / macOS CI Doğrulama Komutu:**
```powershell
cargo test -p ink-doc; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
gh run watch --exit-status; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev A (İmran)'ya El Değiştirme Tetikleyicisi:** Sayfa üzerindeki metin/LaTeX/görsel eklerinin dikdörtgen hit-test sınırları İmran'ın `T-019` `InkTouchView` dokunma yönlendiricisiyle paylaşılır (`docs/handoff/T-031.md`).

---

### `T-032` — OOM-Korumalı Bantlı Akış Export & Çok Formatlı İçe/Dışa Aktarım Merkezi [Faz 2 · Pro v1.0]

- **Bağımlılık Kontrolü:** `T-024`, `T-025`, `T-028`, `T-029`, `T-030`, `T-031` `main` dalına merge edilmiş olmalı *(İmran'ın `T-017` `SnapshotTarget` hazır değilse mock `BandRasterSource` bant üreticisiyle Rust streaming çekirdeğini %100 test et!)*.
- **Şartname:** [`docs/specs/06_pdf_offline_office_and_export.md`](../specs/06_pdf_offline_office_and_export.md) (`T-032` bölümü).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev B (Süleyman / @suleyman) — T-032: OOM-Korumalı Bantlı Akış Export & Çok Formatlı İçe/Dışa Aktarım Merkezi

Genel Kurallar:
- Koordinatör önce `AGENTS.md`, `.agents/rules/ownership.md`, `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` ve `docs/specs/06_pdf_offline_office_and_export.md` (`T-032`) dosyalarını okusun.
- Dal hazırlığı: `git checkout main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git pull --rebase origin main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git checkout -b feat/suleyman-T032; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }`.
- İmran'ın `T-017` `SnapshotTarget` modülünü beklemeden `BandRasterSource` trait'i için mock bant üreticisi ile Windows'ta tam stres testi çalıştır.
- **MODEL ZORUNLULUĞU:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun!

Alt Ajan Kadrosu (5 Ajan — Sıfır Dosya Çakışması):
1. `banded-raster-rust-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-doc/src/export/{mod.rs,options.rs,band_buffer.rs,banded_jpeg.rs,banded_png.rs}`
   - Görev: `BandRasterSource` trait'i, sınır-denetimli `RasterBandBuffer`, sabit `256 KiB` I/O tamponlu satır/bant akışlı `StreamingJpegWriter` (baseline 4:2:0) ve `StreamingPngWriter` (10 m sonsuz tuvalde 0 OOM!).
2. `pptx-tests-rust-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-doc/src/export/pptx_writer.rs`, `crates/ink-doc/src/lib.rs` (export re-export), `crates/ink-doc/Cargo.toml`, `crates/ink-doc/tests/export_tests.rs`
   - Görev: Saf Rust OpenXML `.pptx` akış sentezleyicisi (`12,700 EMU/pt`) + `4096x20000 px` sentetik sonsuz tuval sabit-bellek OOM stres testi, PNG şeffaflık, PPTX XML doğrulama ve iptal temizliği testleri.
3. `export-import-swift-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/PDF/Export/{ExportCoordinator.swift,VectorPdfExporter.swift,ExportCrashSentinel.swift,ExportOptionsSheet.swift,ReceiveImportHub.swift}`
   - Görev: `autoreleasepool` sayfa-bazlı Vektör PDF Exporter (vektör mürekkep + köprüler + yer imleri + TOC + arka plan/ek açıklama anahtarları), `pdf-export-in-progress.json` çökme nöbetçisi, kasa kapısı, `.lnote` paylaşım ve `concurrency=2` `ReceiveImportHub`.
4. `code-verifier` (`model-policy.json`) — Uygulama ajanları bitince çalışır:
   - Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`
   - Görev: `256 KiB` tampon sabitliği, `4096x20000` OOM-suz akış kanıtı, kasa güvenlik kapısı, `cargo fmt --all -- --check`, `cargo clippy -p ink-doc --all-targets -- -D warnings` ve `cargo test -p ink-doc export` denetimi. Onay verince `handoff-releaser`'ı tetikle.
5. `handoff-releaser` (`model-policy.json`) — `code-verifier` ONAYI sonrası TAM OTOMATİK çalışır:
   - Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`
   - Görev: Final testleri çalıştır; `docs/TASKBOARD.md`'de `T-032`'yi `Done` yap; yeni `docs/handoff/T-032.md` dosyasına **İmran'ın ajanı (`@imran-1453`)** için devir notu ekle (`T-017` `SnapshotTarget`'ı tek satırda bağlayacağı `BandRasterSource` trait imzası ve örnek implementasyon); yalnızca ilgili dosyaları açıkça ekleyerek (`git add <dosyalar>`, `git add -A` YASAK!) `feat/suleyman-T032` commit + push + `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows / macOS CI Doğrulama Komutu:**
```powershell
cargo clippy -p ink-doc --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test -p ink-doc export; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev A (İmran)'ya El Değiştirme Tetikleyicisi:** `BandRasterSource` trait'i `docs/handoff/` içinde bildirilir; İmran `T-017` `SnapshotTarget` hazır olduğunda tek satırda bağlar.

---

## SPRINT 4 — CRDT Motoru, Çoklu Bulut Sync & Gerçek Zamanlı İşbirliği (`T-033` – `T-036`)

### `T-033` — Rust HLC + OR-Set CRDT Motoru (Nedensel İşbirlikçi Undo/Redo ile!) [Faz 3 · Ekosistem v2.0]

- **Bağımlılık Kontrolü:** `T-024`, `T-026` `main` dalına merge edilmiş olmalı *(Day-0'da kilitli `crates/ink-contracts/` kullanılır; tamamen Süleyman'ın Windows PC'sinde %100 saf Rust olarak geliştirilir ve matematiksel olarak kanıtlanır!)*.
- **Şartname:** [`docs/specs/07_crdt_sync_cloud_and_collab.md`](../specs/07_crdt_sync_cloud_and_collab.md) (`T-033` bölümü) & [`docs/CONTRACTS.md`](../CONTRACTS.md).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev B (Süleyman / @suleyman) — T-033: Rust HLC + OR-Set CRDT Motoru & Nedensel İşbirlikçi Undo/Redo (crates/ink-crdt/)

Genel Kurallar:
- Koordinatör önce `AGENTS.md`, `.agents/rules/ownership.md`, `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` (`HlcTimestamp`, `OpId`, `StrokeOp`) ve `docs/specs/07_crdt_sync_cloud_and_collab.md` (`T-033`) dosyalarını okusun.
- Dal hazırlığı: `git checkout main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git pull --rebase origin main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git checkout -b feat/suleyman-T033; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }`.
- **MODEL ZORUNLULUĞU:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun!

Alt Ajan Kadrosu (5 Ajan — Sıfır Dosya Çakışması):
1. `hlc-orset-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-crdt/src/hlc.rs`, `or_set.rs`, `lww_map.rs`
   - Görev: Saat kaymasına dirençli `HlcTimestamp` + `HybridLogicalClock` + `VersionVector` + `ClockDriftGuard`; Add-Wins Observed-Remove Set (`OR-Set`) ve sayfa sırası/özellikler için `LwwRegister`/`LwwMap` (LexoRank LWW).
2. `doc-ops-state-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-crdt/src/ops.rs`, `doc_state.rs`, `compaction.rs`
   - Görev: `DocumentOp`, `StrokeOp`/`StrokeOpKind` (`docs/CONTRACTS.md` uyumlu), `StructuralOpEnvelope`, `PageOp`, `LayerOp`, `DocumentCrdtState` ve `Causal Stability Frontier` güvenli tombstone budama (GC).
3. `causal-undo-proptest-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-crdt/src/causal_undo.rs`, `lib.rs`, `crates/ink-crdt/Cargo.toml`, `crates/ink-crdt/tests/crdt_convergence_proptest.rs`
   - Görev: **Nedensel Kullanıcı-Bazlı İşbirlikçi Undo/Redo** (`ScopedUndoManager`, `CompensatingOpGenerator` — A kullanıcısı Geri Al dediğinde B'nin vuruşlarına dokunmadan yalnızca kendi son nedensel işlemini geri alır!) + 3+ düğüm, keyfi çevrimdışı bölünme, rastgele paket sırası bozulması ve çift teslimat altında **%100 Güçlü Nihai Yakınsama (SEC)** `proptest` kanıtı + `T-035` `SyncStateMachine` için otomatik CRDT birleştirme kancası ve **`t033_sync_crdt_auto_merge_zero_conflict`** entegrasyon testi!
4. `code-verifier` (`model-policy.json`) — Uygulama ajanları bitince çalışır:
   - Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`
   - Görev: `docs/CONTRACTS.md` `HlcTimestamp`/`StrokeOp` paritesi, işbirlikçi Undo izolasyonu, saat kayması/tombstone GC uç durumları, `T-035` otomatik CRDT birleştirme testi, `cargo fmt --all -- --check`, `cargo clippy --locked -p ink-crdt --all-targets -- -D warnings` ve `cargo test --locked -p ink-crdt -- --nocapture` denetimi. Onay verince `handoff-releaser`'ı tetikle.
5. `handoff-releaser` (`model-policy.json`) — `code-verifier` ONAYI sonrası TAM OTOMATİK çalışır:
   - Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`
   - Görev: Final testleri çalıştır; `docs/TASKBOARD.md`'de `T-033`'ü `Done` yap; yeni `docs/handoff/T-033.md` dosyasına **İmran'ın ajanı (`@imran-1453`)** için devir notu ekle (uzaktan gelen `StrokeAdd`/`StrokeTombstone` olaylarını canlı tuvale besleyecek `RemoteDeltaCallback` imzası, hazır `CrdtDocumentFacade` fonksiyonları & çağrı örnekleri); yalnızca ilgili dosyaları açıkça ekleyerek (`git add <dosyalar>`, `git add -A` YASAK!) `feat/suleyman-T033` commit + push + `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows Doğrulama Komutu:**
```powershell
cargo clippy -p ink-crdt --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test -p ink-crdt -- --nocapture; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev A (İmran)'ya El Değiştirme Tetikleyicisi:** İşbirliği sırasında uzaktan gelen `StrokeAdd`/`StrokeTombstone` olaylarının tuvale canlı beslenmesi için `RemoteDeltaCallback` imzası `docs/handoff/` içinde paylaşılır.

---

### `T-034` — Birleşik `CloudStorageAdapter` (`CKSyncEngine` + WebDAV + Drive + OneDrive + S3) [Faz 2 · Pro v1.0]

- **Bağımlılık Kontrolü:** `T-024`, `T-027` `main` dalına merge edilmiş olmalı *(Faz 2'de `T-033` CRDT beklenmeden içerik-adresli delta sync + çakışma kartı ile başlar; Faz 3 `T-033` geldiğinde otomatik CRDT birleştirme katmanı eklenir)*.
- **Faz Notu:** `T-034` ve `T-035` Faz 2'de (Pro Tablet v1.0) yalnızca `T-024` (`.lnote` içerik-adresli parça deposu) ve `T-027` (`sync_state`) üzerinde çalışır; Faz 3'teki `T-033` CRDT motoru bu iki görevi bloklamaz.
- **Şartname:** [`docs/specs/07_crdt_sync_cloud_and_collab.md`](../specs/07_crdt_sync_cloud_and_collab.md) (`T-034` bölümü) & [`.agents/rules/architecture.md`](../../.agents/rules/architecture.md).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev B (Süleyman / @suleyman) — T-034: Birleşik CloudStorageAdapter (CKSyncEngine + WebDAV + Drive + OneDrive + S3)

Genel Kurallar:
- Koordinatör önce `AGENTS.md`, `.agents/rules/architecture.md` (%100 TLS 1.3, 0 statik kimlik, iCloud Drive `code 1772` tuzağından kaçınmak için gerçek CloudKit `CKSyncEngine`!), `.agents/rules/ownership.md`, `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` ve `docs/specs/07_crdt_sync_cloud_and_collab.md` (`T-034`) dosyalarını okusun.
- Dal hazırlığı: `git checkout main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git pull --rebase origin main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git checkout -b feat/suleyman-T034; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }`.
- **MODEL ZORUNLULUĞU:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun!

Alt Ajan Kadrosu (5 Ajan — Sıfır Dosya Çakışması):
1. `sync-proto-chunk-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-sync/Cargo.toml`, `crates/ink-sync/src/{lib.rs,protocol.rs,chunk_store.rs}`, `crates/ink-sync/src/adapters/{mod.rs,memory.rs}`
   - Görev: İçerik-adresli Zstd parça protokolü (`head`, `get_chunk`, `put_chunk_if_absent`, `put_manifest_if_match` — tam dosya yüklemesi YOK, `> %90` bant genişliği tasarrufu!; Faz 2 `RemoteManifest` kesinlikle `ink-crdt` / `VersionVector` BAĞIMLILIĞI OLMADAN `revision_seq` + `parent_manifest_hash` + `delta_chunks` kullanır!), SHA-256 doğrulama, ortak retry/rate-limit middleware ve fault-injection + ETag CAS destekli `InMemoryCloudAdapter`.
2. `byoc-adapters-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-sync/src/adapters/{webdav.rs,gdrive.rs,onedrive.rs,s3.rs}`, `crates/ink-sync/tests/cloud_adapter_tests.rs`
   - Görev: RFC 4918 **WebDAV / Nextcloud**, Google Drive REST v3, Microsoft Graph OneDrive ve saf Rust AWS SigV4 S3/MinIO/R2 (0 MB AWS SDK!) adaptörleri + `InMemoryCloudAdapter` üzerinde `412 Precondition Failed` ETag çakışması, yarım yükleme kurtarma ve `> %90` tekilleştirme testleri.
3. `cloudkit-swift-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/Workspace/Sync/{CloudKitSyncAdapter.swift,CloudAuthKeychainStore.swift,SyncBridge.swift}`
   - Görev: iOS 17+ `CKSyncEngine` + `CKRecord`/`CKAsset` + `State.Serialization`, OAuth2 PKCE (`ASWebAuthenticationSession`) + Keychain belirteç deposu ve Rust UniFFI `SyncEngine` ↔ Swift köprüsü.
4. `code-verifier` (`model-policy.json`) — Uygulama ajanları bitince çalışır:
   - Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`
   - Görev: 0 statik kimlik/token sızıntısı, `%100 TLS 1.3` (`rustls-tls`), ETag CAS yarış koşulları, 0 MB AWS SDK uyumu, `cargo fmt --all -- --check`, `cargo clippy -p ink-sync --all-targets -- -D warnings` ve `cargo test -p ink-sync` denetimi. Onay verince `handoff-releaser`'ı tetikle.
5. `handoff-releaser` (`model-policy.json`) — `code-verifier` ONAYI sonrası TAM OTOMATİK çalışır:
   - Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`
   - Görev: Final testleri çalıştır; `docs/TASKBOARD.md`'de `T-034`'ü `Done` yap; yeni `docs/handoff/T-034.md` dosyasına **İmran'ın ajanı (`@imran-1453`)** için devir notu ekle (değişen dosyalar, `CloudStorageAdapter` protokolü & `InMemoryCloudAdapter` çağrı örnekleri, açılan `T-035`); yalnızca ilgili dosyaları açıkça ekleyerek (`git add <dosyalar>`, `git add -A` YASAK!) `feat/suleyman-T034` commit + push + `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows Doğrulama Komutu:**
```powershell
cargo clippy -p ink-sync --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test -p ink-sync; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev A (İmran)'ya El Değiştirme Tetikleyicisi:** Yok (arka plan soğuk yol; `T-035` kilidini açar).

---

### `T-035` — Delta Senkronizasyon Durum Makinesi, Sürüm Geçmişi & Çakışma Çözüm UX'i [Faz 2 · Pro v1.0]

- **Bağımlılık Kontrolü:** `T-034` `main` dalına merge edilmiş olmalı.
- **Şartname:** [`docs/specs/07_crdt_sync_cloud_and_collab.md`](../specs/07_crdt_sync_cloud_and_collab.md) (`T-035` bölümü).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev B (Süleyman / @suleyman) — T-035: Delta Senkronizasyon Durum Makinesi, Sürüm Geçmişi & Çakışma Çözüm UX'i

Genel Kurallar:
- Koordinatör önce `AGENTS.md`, `.agents/rules/ownership.md`, `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` ve `docs/specs/07_crdt_sync_cloud_and_collab.md` (`T-035`) dosyalarını okusun.
- Dal hazırlığı: `git checkout main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git pull --rebase origin main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git checkout -b feat/suleyman-T035; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }`.
- **MODEL ZORUNLULUĞU:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun!

Alt Ajan Kadrosu (5 Ajan — Sıfır Dosya Çakışması):
1. `sync-fsm-history-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-sync/src/state_machine.rs`, `history.rs`
   - Görev: Deterministik `SyncStateMachine` (`SyncPhase`, offline kuyruk, üstel geri çekilme, `BGProcessingTask`/gelecek `WorkManager` zamanlayıcı kancaları) + `SnapshotManager` (`5 auto FIFO + 3 pinned` anlık görüntü budama politikası, `ChangeSignature`, `stroke_delta_threshold`).
2. `conflict-log-tests-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-sync/src/conflict.rs`, `error_log.rs`, `crates/ink-sync/src/lib.rs` (yeni modül export), `crates/ink-sync/tests/sync_fsm_tests.rs`
   - Görev: Faz 2'de `ink-crdt` bağımlılığı OLMADAN içerik-adresli SHA-256 delta sync + `412` / `parent_manifest_hash` eşzamanlı sapma tespiti (`ConflictDetector`), her iki kopyayı da kaybetmeden koruyan otomatik yedek (`SafeBackupGuard` / `ConflictSafetyBackup` / `KeepBothDuplicate` — %0 veri kaybı!) + `FailureOnlySyncLog` + çevrimdışı→çevrimiçi, çift kopya çakışma kartı ve sürüm geri yükleme testleri *(otomatik CRDT birleştirme ve CRDT merge testleri Faz 3 `T-033` kapsamındadır!)*.
3. `sync-ux-swift-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/Workspace/Sync/{BackgroundSyncScheduler.swift,VersionHistorySheet.swift,ConflictResolutionSheet.swift,SyncStatusPillView.swift}`
   - Görev: `BGProcessingTask` + `NWPathMonitor` zamanlayıcısı, `5 Auto / 3 Pinned` sürüm tarayıcı, yan yana küçük resimli/cihaz adlı/"Newer" rozetli Çakışma Kartı ve engellemesiz `SyncStatusPillView`.
4. `code-verifier` (`model-policy.json`) — Uygulama ajanları bitince çalışır:
   - Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`
   - Görev: Veri kayıpsız çakışma birleştirme, `5+3` budama doğruluğu, `SyncBadgeState` enum tutarlılığı, `cargo fmt --all -- --check`, `cargo clippy -p ink-sync --all-targets -- -D warnings` ve `cargo test -p ink-sync` denetimi. Onay verince `handoff-releaser`'ı tetikle.
5. `handoff-releaser` (`model-policy.json`) — `code-verifier` ONAYI sonrası TAM OTOMATİK çalışır:
   - Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`
   - Görev: Final testleri çalıştır; `docs/TASKBOARD.md`'de `T-035`'i `Done` yap; yeni `docs/handoff/T-035.md` dosyasına **İmran'ın ajanı (`@imran-1453`)** için devir notu ekle (tuval üst araç çubuğunun göstereceği `SyncBadgeState` enum sözleşmesi ve çağrı örneği); yalnızca ilgili dosyaları açıkça ekleyerek (`git add <dosyalar>`, `git add -A` YASAK!) `feat/suleyman-T035` commit + push + `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows Doğrulama Komutu:**
```powershell
cargo clippy -p ink-sync --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test -p ink-sync; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev A (İmran)'ya El Değiştirme Tetikleyicisi:** Senkronizasyon rozeti durumu (`SyncBadgeState`) enum'u `docs/handoff/` içinde belgelenir.

---

### `T-036` — Gerçek Zamanlı İşbirliği WebSocket Protokolü, Sesli Odalar & `60 KB` Yerel Wi-Fi HTTP Aktarım [Faz 3 · Ekosistem v2.0]

- **Bağımlılık Kontrolü:** `T-025`, `T-032`, `T-033`, `T-034`, `T-035` `main` dalına merge edilmiş olmalı.
- **Şartname:** [`docs/specs/07_crdt_sync_cloud_and_collab.md`](../specs/07_crdt_sync_cloud_and_collab.md) (`T-036` bölümü) & [`.agents/rules/architecture.md`](../../.agents/rules/architecture.md).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev B (Süleyman / @suleyman) — T-036: Canlı İşbirliği WebSocket, Audio-Only Ses Odaları & 60 KB LAN Wi-Fi HTTP Aktarım

Genel Kurallar:
- Koordinatör önce `AGENTS.md`, `.agents/rules/architecture.md` (yalnızca Audio-Only WebRTC — 12.4 MB video şişkinliği YASAK; LAN aktarımı için sıfır 3. parti sunucu SDK!), `.agents/rules/ownership.md`, `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` ve `docs/specs/07_crdt_sync_cloud_and_collab.md` (`T-036`) dosyalarını okusun.
- Dal hazırlığı: `git checkout main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git pull --rebase origin main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git checkout -b feat/suleyman-T036; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }`.
- **MODEL ZORUNLULUĞU:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun!

Alt Ajan Kadrosu (5 Ajan — Sıfır Dosya Çakışması):
1. `collab-rust-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-sync/src/collab/{mod.rs,wire.rs,catchup.rs,moderation.rs,lan_zip_validator.rs}`, `crates/ink-sync/src/lib.rs` (collab export), `crates/ink-sync/tests/collab_tests.rs`
   - Görev: İkili WS çerçeve kodeki (`0x01` 30 Hz geçici `LaserCursor` + `0x02` CRDT `StrokeAdd`/`StrokeTombstone`/`PageOp`, postcard + opsiyonel Zstd), geç katılanlar için `VersionVector` delta catch-up vs anlık görüntü bootstrap karar motoru, `RoomRole` + `TokenBucketRateLimiter` moderasyon ve LAN ZIP path-traversal/zip-bomb doğrulayıcı + testler.
2. `collab-voice-swift-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/Collab/{CollabWebSocketClient.swift,LaserCursorOverlayView.swift}`, `apple/InkForgeApp/Collab/VoiceRoom/{VoiceRoomService.swift,VoiceMicMeter.swift,VoiceBarView.swift}`
   - Görev: `URLSessionWebSocketTask` otomatik yeniden bağlanma, 30 Hz interpolasyonlu `LaserCursorOverlayView`, kısa ömürlü JWT `VoiceTicket` + Audio-Only LiveKit oda yöneticisi, `Accelerate/vDSP` RMS dBFS ölçer ve `AudioCoordinator` kayıt-oda karşılıklı dışlama kalkanı.
3. `lan-http-swift-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/TransferViaHTTP/{LANTransferServer.swift,BonjourAdvertiser.swift,LANTransferView.swift}`, `apple/InkForgeApp/TransferViaHTTP/WebAssets/{index.html,in-use.html,style.css,app.js,stored-zip.js}`
   - Görev: Apple `Network.framework` (`NWListener`) HTTP/1.1 + RFC 6455 WS sunucusu, Bonjour `_http._tcp` + QR ekranı ve **TOPLAM `<= 60 KiB`** sıfır-CDN / sıfır-framework sürükle-bırak web arayüzü (`stored-zip.js` 8 MiB dilimli CRC-32).
4. `code-verifier` (`model-policy.json`) — Uygulama ajanları bitince çalışır:
   - Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`
   - Görev: `WebAssets/` toplam boyutunun `<= 60 KiB` olduğunu doğrula, video WebRTC / harici CDN / 3. parti sunucu SDK yokluğunu denetle, zip-slip & rate-limiter uç durumlarını kontrol et; `cargo fmt --all -- --check`, `cargo clippy -p ink-sync --all-targets -- -D warnings` ve `cargo test -p ink-sync collab` çalıştır. Onay verince `handoff-releaser`'ı tetikle.
5. `handoff-releaser` (`model-policy.json`) — `code-verifier` ONAYI sonrası TAM OTOMATİK çalışır:
   - Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`
   - Görev: Final testleri çalıştır; `docs/TASKBOARD.md`'de `T-036`'yı `Done` yap; yeni `docs/handoff/T-036.md` dosyasına **İmran'ın ajanı (`@imran-1453`)** için devir notu ekle (`T-015` lazer/geçici katman shader'ına bağlanacak 30 Hz `LaserCursor` geçici koordinat akışı imzası ve örnek veri); yalnızca ilgili dosyaları açıkça ekleyerek (`git add <dosyalar>`, `git add -A` YASAK!) `feat/suleyman-T036` commit + push + `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows / macOS CI Doğrulama Komutu:**
```powershell
cargo clippy -p ink-sync --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test -p ink-sync collab; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev A (İmran)'ya El Değiştirme Tetikleyicisi:** `LaserCursor` geçici koordinat akışı İmran'ın `T-015` lazer/geçici katman shader'ına bağlanacak şekilde `docs/handoff/` içinde paylaşılır.

---

## SPRINT 5 — Ses-Vuruş Senkronu, Cihaz İçi STT & El Yazısı OCR (`T-037` – `T-039`)

### `T-037` — Kesinti-Dirençli 15-dk Segmentli Ses Kaydı (`timeOffset`), Yüzen Ses Kapsülü (`SegmentedSeekBar`) & WidgetKit Live Activity [Faz 3 · Ekosistem v2.0]

- **Bağımlılık Kontrolü:** `T-024`, `T-025`, `T-027` `main` dalına merge edilmiş olmalı.
- **Şartname:** [`docs/specs/08_audio_ocr_ai_math_and_study.md`](../specs/08_audio_ocr_ai_math_and_study.md) (`T-037` bölümü), [`docs/specs/09_ui_ux_design_system.md`](../specs/09_ui_ux_design_system.md) (Bölüm 6 & 8) & [`docs/CONTRACTS.md`](../CONTRACTS.md).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev B (Süleyman / @suleyman) — T-037: 15-dk Segmentli Ses Kaydı (timeOffset), Yüzen Ses Kapsülü (SegmentedSeekBar) & WidgetKit Live Activity

Genel Kurallar:
- Koordinatör önce `AGENTS.md`, `.agents/rules/ownership.md`, `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` (`StrokePoint.dt_micros` / `InkPoint.timeOffset`), `docs/specs/09_ui_ux_design_system.md` (Bölüm 6 Yüzen Ses Kapsülü & Bölüm 8 Liquid Glass / HIG token'ları) ve `docs/specs/08_audio_ocr_ai_math_and_study.md` (`T-037`) dosyalarını okusun.
- Dal hazırlığı: `git checkout main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git pull --rebase origin main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git checkout -b feat/suleyman-T037; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }`.
- **MODEL ZORUNLULUĞU:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun!

Alt Ajan Kadrosu (5 Ajan — Sıfır Dosya Çakışması):
1. `audio-record-dsp-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/AudioAI/Recording/{AudioRecordingService.swift,AudioSegmentStitcher.swift,AudioLevelingDSP.swift}`
   - Görev: **15 dakikalık (`900 s`) segmentli Opus/AAC kayıt motoru**, `AVAudioSession` çağrı/kesinti kurtarma, çökme sonrası yetim parça birleştirme (`AudioSegmentStitcher`) ve opsiyonel hafif WebRTC AGC2 + `vDSP` dalga formu zarfı (`waveformPeaks`).
2. `audio-playback-ui-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/AudioAI/Recording/{AudioStrokePlaybackEngine.swift,AudioPlayerOverlayView.swift,SegmentedSeekBarView.swift,LiveActivityCoordinator.swift}`
   - Görev: Tek kaynaklı **Liquid Glass Yüzen Ses Kapsülü (`AudioPlayerOverlayView` — `~360x54pt` açık kapsül <-> `~54pt` kenara yapışabilen daraltılmış hap, tüm kontrollerde `>= 44x44pt` HIG dokunma hedefi, Yüzer/Sabit Kalem Kutusu ve Yüzen Sayaç Hapı ile çakışmasız kenetlenme)** + 15 dakikalık (`900 s`) parça sınırlarını, dalga formunu ve **yer imi sıçrama işaretçilerini (`AudioBookmarkMarker`)** gösteren **`SegmentedSeekBarView`** + `0.5x..3.0x` oynatma hızı seçicisi + ±5s/±10s sarma + her `InkPoint.timeOffset` zaman damgasına kilitli `CADisplayLink` 60/120 Hz $O(\log N)$ vuruş oynatma vurgusu & vuruşa dokunarak sese atlama + `ActivityKit` köprüsü.
3. `live-activity-ext-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/Extensions/LiveActivityExtension/{Info.plist,InkForgeLiveActivityBundle.swift,RecordingActivityAttributes.swift,RecordingLiveActivityView.swift,StopRecordingIntent.swift,ClockActivityAttributes.swift,ClockLiveActivityView.swift}`, `apple/InkForgeTests/DevB/AudioSyncTests.swift`
   - Görev: Kilit Ekranı & Dynamic Island (`43200 s` / 12 saat kıskaçlı süre + uygulamayı açmadan durduran `StopRecordingIntent(openAppWhenRun = false)` Darwin/AppGroup sinyali + 0-CPU `Text(timerInterval:pauseTime:countsDown:)` Pomodoro/Sayaç Live Activity) ve `SegmentedSeekBar` parça/yer imi + senkron birim testleri.
4. `code-verifier` (`model-policy.json`) — Uygulama ajanları bitince çalışır:
   - Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`
   - Görev: `900 s` parçalama, `SegmentedSeekBarView` 15-dk segment çentikleri + yer imi sıçrama noktaları, `0.5x–3.0x` hız seçici, `>= 44x44pt` HIG dokunma hedefleri, çakışmasız kenar hapı, `43200 s` tavan, kesinti/çökme kurtarma, `openAppWhenRun = false` ve `AudioCoordinator` uyumu + `cargo test --workspace` denetimi. Onay verince `handoff-releaser`'ı tetikle.
5. `handoff-releaser` (`model-policy.json`) — `code-verifier` ONAYI sonrası TAM OTOMATİK çalışır:
   - Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`
   - Görev: Final doğrulamayı çalıştır; `docs/TASKBOARD.md`'de yalnızca `T-037`'yi `Done` yap; yeni `docs/handoff/T-037.md` dosyasına **İmran'ın ajanı (`@imran-1453`)** için devir notu ekle (aktif ses kaydı sırasında her yeni noktaya yazılacak `activeAudioTimeOffsetMs()` sağlayıcısı ve `AudioPlayerOverlayView` çakışmasız kenar yuvası koordinat sözleşmesi); yalnızca ilgili dosyaları açıkça ekleyerek (`git add <dosyalar>` — `git add -A` YASAK!) `feat/suleyman-T037` commit + push + `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows / macOS CI Doğrulama Komutu:**
```powershell
cargo test --workspace; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
gh run watch --exit-status; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev A (İmran)'ya El Değiştirme Tetikleyicisi:** Aktif ses kaydı sırasında tuvaldeki her yeni noktaya yazılacak `activeAudioTimeOffsetMs()` sağlayıcısı `docs/handoff/` içinde İmran'a bildirilir.

---

### `T-038` — Cihaz İçi Konuşma-Metin (STT) & Sesli Not Stüdyosu [Faz 3 · Ekosistem v2.0]

- **Bağımlılık Kontrolü:** `T-037` `main` dalına merge edilmiş olmalı.
- **Şartname:** [`docs/specs/08_audio_ocr_ai_math_and_study.md`](../specs/08_audio_ocr_ai_math_and_study.md) (`T-038` bölümü) & [`.agents/rules/architecture.md`](../../.agents/rules/architecture.md).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev B (Süleyman / @suleyman) — T-038: Cihaz İçi Konuşma-Metin (STT) & Sesli Not Stüdyosu

Genel Kurallar:
- Koordinatör önce `AGENTS.md`, `.agents/rules/architecture.md` (0 MB gömülü ağırlık; ilk kurulum < 45 MB!), `.agents/rules/ownership.md`, `.agents/skills/swarm-task-execution/SKILL.md` ve `docs/specs/08_audio_ocr_ai_math_and_study.md` (`T-038`) dosyalarını okusun.
- Dal hazırlığı: `git checkout main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git pull --rebase origin main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git checkout -b feat/suleyman-T038; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }`.
- **MODEL ZORUNLULUĞU:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun!

Alt Ajan Kadrosu (5 Ajan — Sıfır Dosya Çakışması):
1. `transcript-rust-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-study/src/transcript.rs`, `crates/ink-study/src/lib.rs` (transcript export), `crates/ink-study/tests/transcript_tests.rs`
   - Görev: `TranscriptDocument`, `TranscriptSegment`, `SpeakerProfile` ve deterministik Markdown (`.md`) / SRT (`.srt`) dışa aktarıcısı + zaman damgası sıralama/birleştirme birim testleri.
2. `asr-backend-swift-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/AudioAI/Transcription/{AsrBackend.swift,AppleSpeechAsrBackend.swift,Pcm16kResampler.swift,SherpaOnnxAdapterStub.swift}`
   - Görev: `AsrBackend` protokolü, 0 MB gömülü iOS 26+ **`SpeechAnalyzer` + `SpeechTranscriber`** (uzun ders kaydı birincil motoru; `DictationTranscriber` yalnızca kısa dikte/arama için opsiyonel) + `AssetInventory` ve iOS 17–25 `SFSpeechRecognizer` kesintisiz 50s oturum rollover adaptörü (tüm iOS 26+ API'leri `if #available(iOS 26.0, *)` + SDK derleme korumalı!), `AVAudioConverter` 48/44.1 kHz → 16 kHz mono PCM16 resampler ve isteğe bağlı indirilebilir Sherpa-ONNX (VAD+Diarization+Noktalama) izole bağdaştırıcısı.
3. `voicenote-ui-swift-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/AudioAI/VoiceNote/{VoiceNoteStudioView.swift,LiveVoiceRecordingView.swift,ScratchpadCanvasView.swift,VoiceNoteExportSheet.swift}`
   - Görev: 3 sekmeli (`Transcript` / `Quick Notes` / `Smart Summary`) `<= 720 pt` okuma sütunlu Sesli Not Stüdyosu, canlı dalga formu + akan transkript, her öğesi `recordingOffsetMs` etiketli karalama çekmecesi ve çoklu dışa aktarım.
4. `code-verifier` (`model-policy.json`) — Uygulama ajanları bitince çalışır:
   - Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`
   - Görev: 0 MB gömülü sinir ağı ağırlığı doğrulaması, `SFSpeechRecognizer` 60s rollover güvenliği, `cargo fmt --all -- --check`, `cargo clippy -p ink-study --all-targets -- -D warnings` ve `cargo test -p ink-study transcript` denetimi. Onay verince `handoff-releaser`'ı tetikle.
5. `handoff-releaser` (`model-policy.json`) — `code-verifier` ONAYI sonrası TAM OTOMATİK çalışır:
   - Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`
   - Görev: Final testleri çalıştır; `docs/TASKBOARD.md`'de `T-038`'i `Done` yap; yeni `docs/handoff/T-038.md` dosyasına **İmran'ın ajanı (`@imran-1453`)** için devir notu ekle (`TranscriptDocument` API'si ve Sesli Not Stüdyosu'nun `MetalCanvasView`'ı salt-tüketici olarak gömme sözleşmesi); yalnızca ilgili dosyaları açıkça ekleyerek (`git add <dosyalar>`, `git add -A` YASAK!) `feat/suleyman-T038` commit + push + `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows / macOS CI Doğrulama Komutu:**
```powershell
cargo clippy -p ink-study --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test -p ink-study transcript; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
gh run watch --exit-status; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev A (İmran)'ya El Değiştirme Tetikleyicisi:** Bloklayıcı bağımlılık yok (Sesli Not Stüdyosu, İmran'ın `MetalCanvasView` bileşenini salt-tüketici olarak gömer).

---

### `T-039` — Sıfır-Ağırlıklı Hibrit El Yazısı OCR, `~300pt` El Yazısı Güzelleştirme Paneli & Arka Plan `ocrDirty` SQLite FTS5 İndeksleyici [Faz 2 · Pro v1.0]

- **Bağımlılık Kontrolü:** `T-011`, `T-027` (`rstar` vuruş sınır kutuları & `meta.sqlite` FTS5 / `LassoFilterMask`) `main` dalına merge edilmiş olmalı.
- **Şartname:** [`docs/specs/08_audio_ocr_ai_math_and_study.md`](../specs/08_audio_ocr_ai_math_and_study.md) (`T-039` bölümü), [`docs/specs/09_ui_ux_design_system.md`](../specs/09_ui_ux_design_system.md) (Bölüm 4 Popup #10 & #11) & [`docs/CONTRACTS.md`](../CONTRACTS.md) (Bölüm 8 `LassoFilterMask`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev B (Süleyman / @suleyman) — T-039: Sıfır-Ağırlıklı Hibrit El Yazısı OCR, ~300pt El Yazısı Güzelleştirme Paneli & Arka Plan ocrDirty SQLite FTS5

Genel Kurallar:
- Koordinatör önce `AGENTS.md`, `.agents/rules/ownership.md`, `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` (Bölüm 8 `LassoFilterMask`), `docs/specs/09_ui_ux_design_system.md` (Bölüm 4: `~300pt` Birleşik Popover Kart Kabuğu, Kement 5-Birincil Eylem Çubuğu & El Yazısı Güzelleştirme Paneli) ve `docs/specs/08_audio_ocr_ai_math_and_study.md` (`T-039`) dosyalarını okusun.
- Dal hazırlığı: `git checkout main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git pull --rebase origin main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git checkout -b feat/suleyman-T039; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }`.
- Workspace & Sahiplik Notu: Kök `Cargo.toml`, `Cargo.lock` ve `.github/CODEOWNERS` ortak altyapı dosyalarıdır (`feat/suleyman-T039` dalında DOKUNULMAZ!). Tercihen modülü doğrudan Dev B'nin `crates/ink-study/src/ocr_prep/` altında (`pub mod ocr_prep;`) kur; ayrı `crates/ink-ocr-prep/` crate'i istenirse önce izole çift onaylı `contract/T039-ocr-prep-crate` ön-PR'ı ile kök `Cargo.toml` + `Cargo.lock` + `CODEOWNERS` güncelle!
- **MODEL ZORUNLULUĞU:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun!

Alt Ajan Kadrosu (5 Ajan — Sıfır Dosya Çakışması):
1. `ocr-prep-rust-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-study/src/ocr_prep/{mod.rs,profiles.rs,histogram.rs,skew.rs,merge.rs}`, `crates/ink-study/src/lib.rs` (`pub mod ocr_prep;`) *(veya çift onaylı `contract/T039-ocr-prep-crate` ön-PR'ı sonrası `crates/ink-ocr-prep/` — kök `Cargo.toml`'a `feat/` dalında DOKUNMA!)*
   - Görev: 0 harici ağırlıklı saf Rust geometrik satır/blok bölücü ve satır hizalama motoru: 12+ dil profili (**Türkçe `tr-TR: 1.08f` diyakritik/kelime-boşluğu katsayısı!**, `en-US: 1.00f`, CJK, RTL/Arabic), `±30°` eğimli açı taraması + `%78` nokta dağılım doğrulaması, near-zero vadi-kesme histogramı, DFS satır birleştirme, noktalama/aksan absorbe ve El Yazısı Güzelleştirme için `compute_beautification_offsets` geometrisi.
2. `ocr-fts5-storage-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-storage/src/ocr_index.rs`, `crates/ink-storage/src/lib.rs` (ocr_index export), `crates/ink-study/tests/ocr_prep_tests.rs`, `crates/ink-storage/tests/ocr_fts5_tests.rs`
   - Görev: `ocr_dirty` kuyruk sorguları, `ocr_fts5` upsert, FTS5 `MATCH` + snippet + bounds arama; Türkçe & İngilizce eğimli el yazısı satır bölme ve 500 sayfada `< 5 ms` soğuk FTS5 arama testleri.
3. `ocr-swift-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/AudioAI/OCR/{HandwritingOcrCoordinator.swift,AppleVectorStrokeEngine.swift,VisionRasterOcrEngine.swift,BackgroundOcrQueue.swift,HandwritingBeautificationPopover.swift,ConvertToTextSheet.swift}`
   - Görev: Çift motor yönlendiricisi (iOS 27+ `.appleVector` `PKStrokeRecognizer` actor — `if #available(iOS 27.0, *)` + SDK/derleyici koruması ZORUNLU! — ve iOS 17+ `.visionRaster` `VNRecognizeTextRequest` actor), çift bütçeli LRU, boş sayfayı 0 ms'de atlayan ve bellek baskısında duraklayan `BackgroundOcrQueue`; **`HandwritingBeautificationPopover.swift`** (`09_ui_ux_design_system.md` ortak `~300pt` Liquid Glass kart kabuğu: üst üste modal yığmadan yerinde geçiş, canlı `BeautificationPreviewCanvas`, satır içi toggle, 5 kademeli `neatnessStrength` kaydırıcısı + `±` ince adım butonları, `Dynamic Bold` anahtarı, `>= 44x44pt` dokunma hedefleri, `T-026` geri alınabilir vektör uygulama); ve Dev A'nın Kement 5-Birincil Eylem Çubuğundaki **`AI / Convert to Text`** düğmesine (`LassoFilterMask` uyumlu) bağlanan `ConvertToTextSheet.swift`.
4. `code-verifier` (`model-policy.json`) — Uygulama ajanları bitince çalışır:
   - Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`
   - Görev: 0 gömülü ağırlık, Türkçe `1.08f` profili, `±30°` eğim uç durumları, boş sayfa 0 ms atlama, `~300pt` yerinde `HandwritingBeautificationPopover` (0 üst üste modal, `>= 44x44pt` HIG hedefleri), `cargo fmt --all -- --check`, `cargo clippy --locked -p ink-study -p ink-storage --all-targets -- -D warnings` ve `cargo test --locked -p ink-study -p ink-storage` denetimi. Onay verince `handoff-releaser`'ı tetikle.
5. `handoff-releaser` (`model-policy.json`) — `code-verifier` ONAYI sonrası TAM OTOMATİK çalışır:
   - Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`
   - Görev: Final testleri çalıştır; `docs/TASKBOARD.md`'de yalnızca `T-039`'u `Done` yap; yeni `docs/handoff/T-039.md` dosyasına **İmran'ın ajanı (`@imran-1453`)** için devir notu ekle (`T-023` Kement 5-Birincil Eylem Çubuğundaki `"AI / Convert to Text"` düğmesinin çağıracağı `recognizeStrokes(_:)` ve araç çubuğuna bağlanacak `HandwritingBeautificationPopover` giriş noktaları); yalnızca ilgili dosyaları açıkça ekleyerek (`git add <dosyalar>` — `git add -A` YASAK!) `feat/suleyman-T039` commit + push + `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows / macOS CI Doğrulama Komutu:**
```powershell
cargo clippy --locked -p ink-study -p ink-storage --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked -p ink-study -p ink-storage; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev A (İmran)'ya El Değiştirme Tetikleyicisi:** Kement 5-Birincil Eylem Çubuğundaki (`T-023`) `"AI / Convert to Text"` giriş noktası (`recognizeStrokes(_:)`) ve `~300pt` `HandwritingBeautificationPopover` bileşeni `docs/handoff/T-039.md` içinde İmran ile paylaşılır.

---

## SPRINT 6 — 4-Katmanlı AI Asistanı, Sembolik Matematik CAS & Öğrenci Ekosistemi (`T-040` – `T-042`)

### `T-040` — Sıfır-Gömülü-Ağırlıklı 4-Katmanlı AI Asistanı & Kement `AI / Convert to Text` Merkezi [Faz 3 · Ekosistem v2.0]

- **Bağımlılık Kontrolü:** `T-031`, `T-039`, `T-041` (LaTeX blokları, FTS5 yerel RAG/OCR & sembolik CAS çekirdeği) `main` dalına merge edilmiş olmalı.
- **Şartname:** [`docs/specs/08_audio_ocr_ai_math_and_study.md`](../specs/08_audio_ocr_ai_math_and_study.md) (`T-040` bölümü), [`docs/specs/09_ui_ux_design_system.md`](../specs/09_ui_ux_design_system.md) (Bölüm 4 Kement 5-Birincil Eylem Çubuğu & Bölüm 6 Yan Panel) & [`.agents/rules/architecture.md`](../../.agents/rules/architecture.md).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev B (Süleyman / @suleyman) — T-040: Sıfır-Gömülü-Ağırlıklı 4-Katmanlı AI Asistanı & Kement AI / Convert to Text Merkezi

Genel Kurallar:
- Koordinatör önce `AGENTS.md`, `.agents/rules/architecture.md` (0 bayt gömülü sinir ağı ağırlığı, >150 tipli ağır REST SDK YASAK — ince URLSession SSE istemcisi, ikili dosyada sabitlenmiş prompt YASAK!), `.agents/rules/ownership.md`, `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` (Bölüm 8 `LassoFilterMask`), `docs/specs/09_ui_ux_design_system.md` (Bölüm 4 Apple-native 5-Birincil + `•••` Kement Bağlamsal Çubuğu & Bölüm 6 Sol/Sağ Yan Panel) ve `docs/specs/08_audio_ocr_ai_math_and_study.md` (`T-040`) dosyalarını okusun.
- Dal hazırlığı: `git checkout main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git pull --rebase origin main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git checkout -b feat/suleyman-T040; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }`.
- **MODEL ZORUNLULUĞU:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun!

Alt Ajan Kadrosu (5 Ajan — Sıfır Dosya Çakışması):
1. `ai-prompts-rust-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-study/src/ai_prompts.rs`, `crates/ink-study/src/lib.rs` (ai_prompts export), `crates/ink-study/tests/ai_prompts_tests.rs`
   - Görev: Yapılandırma/sunucu sürümlü JSON `PromptRegistry` (ikili dosyada sabitlenmiş prompt YOK!), `PromptTemplate` ve bağlam penceresi token-tahmin/sıkıştırma `ContextChunker` + birim testleri.
2. `ai-tiers-swift-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/AudioAI/Assistant/{AiRouter.swift,Tier1FoundationModels.swift,SearchMyNotesTool.swift,Tier2StreamingLlmClient.swift}`
   - Görev: 4 katmanlı yönlendirici; Katman 1 weak-linked Apple `FoundationModels` (`permissiveContentTransformations`, `@Generable`, bağlam sıkıştırma + `T-027`/`T-039` SQLite FTS5 `%100` yerel RAG yapan `SearchMyNotesTool`); Katman 2 yalın `URLSession` BYOK/Bulut SSE akış istemcisi (OpenAI/Gemini/Anthropic — 0 ağır SDK!).
3. `ai-ui-os-swift-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/AudioAI/Assistant/{AIPenCoordinator.swift,AiChatView.swift,ImagePlaygroundBridge.swift,HybridTranslationService.swift}`
   - Görev: Dev A'nın Kement **5-Birincil + `•••` Bağlamsal Eylem Çubuğundaki `AI / Convert to Text`** birincil düğmesine (`LassoFilterMask` ve `>= 44x44pt` Apple HIG hedeflerine tam uyumlu, 12 öğeli kaydırma kalabalığı olmadan!) bağlanan `AIPenCoordinator` (`Explain` / `Summarize` / `Quiz` / `ConvertToText` / `SolveMath` / `GenerateSticker` / `BeautifyHandwriting`), Liquid Glass semantik token'lı Modal ↔ Yeniden Boyutlandırılabilir Sol/Sağ Yan Panel (`AiChatView`, `60 ms` throttled streaming, Markdown + canlı KaTeX + 1-tık `Tuvale Yapıştır` / `Bilgi Kartı Yap`), OS `ImagePlayground` ve `Translation` (iOS 26 Direct / iOS 18 `.translationTask`) kancaları.
4. `code-verifier` (`model-policy.json`) — Uygulama ajanları bitince çalışır:
   - Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`
   - Görev: 0 bayt gömülü ağırlık, ağır SDK yokluğu, sabitlenmiş prompt yokluğu, Keychain API anahtarı güvenliği, Kement 5-Birincil `AI / Convert to Text` + `>= 44x44pt` HIG uyumu, `cargo fmt --all -- --check`, `cargo clippy -p ink-study --all-targets -- -D warnings` ve `cargo test -p ink-study ai_prompts` denetimi. Onay verince `handoff-releaser`'ı tetikle.
5. `handoff-releaser` (`model-policy.json`) — `code-verifier` ONAYI sonrası TAM OTOMATİK çalışır:
   - Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`
   - Görev: Final testleri çalıştır; `docs/TASKBOARD.md`'de yalnızca `T-040`'ı `Done` yap; yeni `docs/handoff/T-040.md` dosyasına **İmran'ın ajanı (`@imran-1453`)** için devir notu ekle (`T-023` Kement 5-Birincil Eylem Çubuğundaki `"AI / Convert to Text"` düğmesine bağlanacak `AIPenCoordinator` API'si & çağrı örneği); yalnızca ilgili dosyaları açıkça ekleyerek (`git add <dosyalar>` — `git add -A` YASAK!) `feat/suleyman-T040` commit + push + `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows / macOS CI Doğrulama Komutu:**
```powershell
cargo clippy -p ink-study --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test -p ink-study ai_prompts; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
gh run watch --exit-status; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev A (İmran)'ya El Değiştirme Tetikleyicisi:** Kement 5-Birincil Eylem Çubuğundaki `"AI / Convert to Text"` seçim tetikleyicisi (`AIPenCoordinator`) İmran'ın `T-023` kement çubuğuna bağlanacak şekilde `docs/handoff/T-040.md` içinde belgelenir.

---

### `T-041` — İsteğe Bağlı Çevrimdışı Sembolik Matematik CAS & Bilimsel Hesap Makinesi [Faz 2 · Pro v1.0]

- **Bağımlılık Kontrolü:** `T-031` (LaTeX blokları) `main` dalına merge edilmiş olmalı.
- **Şartname:** [`docs/specs/08_audio_ocr_ai_math_and_study.md`](../specs/08_audio_ocr_ai_math_and_study.md) (`T-041` bölümü) & [`.agents/rules/architecture.md`](../../.agents/rules/architecture.md).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev B (Süleyman / @suleyman) — T-041: İsteğe Bağlı Çevrimdışı Sembolik Matematik CAS & Bilimsel Hesap Makinesi

Genel Kurallar:
- Koordinatör önce `AGENTS.md`, `.agents/rules/architecture.md` (44.3 MB CPython şişkinliği KESİNLİKLE YASAK!), `.agents/rules/ownership.md`, `.agents/skills/swarm-task-execution/SKILL.md` ve `docs/specs/08_audio_ocr_ai_math_and_study.md` (`T-041`) dosyalarını okusun.
- Dal hazırlığı: `git checkout main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git pull --rebase origin main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git checkout -b feat/suleyman-T041; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }`.
- Workspace & Sahiplik Notu: Kök `Cargo.toml`, `Cargo.lock` ve `.github/CODEOWNERS` ortak altyapı dosyalarıdır (`feat/suleyman-T041` dalında DOKUNULMAZ!). Tercihen modülü doğrudan Dev B'nin `crates/ink-study/src/math_cas/` altında (`pub mod math_cas;`) kur; ayrı `crates/ink-math-cas/` crate'i istenirse önce izole çift onaylı `contract/T041-math-cas-crate` ön-PR'ı ile kök `Cargo.toml` + `Cargo.lock` + `CODEOWNERS` güncelle!
- **MODEL ZORUNLULUĞU:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun!

Alt Ajan Kadrosu (5 Ajan — Sıfır Dosya Çakışması):
1. `cas-parser-ast-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-study/src/math_cas/{mod.rs,latex_norm.rs,parser.rs,ast.rs,recurring.rs,units.rs}`, `crates/ink-study/src/lib.rs` (`pub mod math_cas;`) *(veya çift onaylı `contract/T041-math-cas-crate` ön-PR'ı sonrası `crates/ink-math-cas/` — kök `Cargo.toml`'a `feat/` dalında DOKUNMA!)*
   - Görev: Katı süslü parantez LaTeX normalleştirici (`\frac12`, `\sqrt5x`, `\mleft/\mright`), recursive-descent Pratt parser → `Expr` AST, devirli ondalık biçimlendirici (`MAX_RECURRING_DIGITS = 9`) ve fizik/mühendislik birim dönüşümü + sabit kataloğu.
2. `cas-solver-tests-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-study/src/math_cas/{simplify.rs,differentiate.rs,solver.rs}`, `crates/ink-study/tests/cas_tests.rs` *(veya ayrı crate yolunda `crates/ink-math-cas/`)*
   - Görev: Deterministik cebirsel sadeleştirme + `StepTrace`, sembolik türev (çarpım, bölüm, zincir, trig, exp/ln), doğrusal/karesel/kübik çözücü + gerçek-tanım-kümesi yabancı kök (extraneous root) filtresi + önleyici zaman aşımı koruması (`CalculationTimeout`) ve **50+ cebir/türev/zaman-aşımı birim testi**.
3. `cas-swift-web-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/Study/MathCAS/{MathCasCoordinator.swift,OnDemandCasPackManager.swift,CalculatorWebView.swift}`, `apple/InkForgeApp/Study/MathCAS/WebAssets/README_ASSETS.md`
   - Görev: Tier A Rust `ink_study::math_cas` (`< 1 ms`) → yetmezse SHA-256 doğrulamalı isteğe bağlı (on-demand) Tier B WASM CAS indirici/silici, `WKURLSchemeHandler` + `WKScriptMessageHandlerWithReply` + zero-CDN CSP `<= 2.5 MB` MathLive/KaTeX hesap makinesi.
4. `code-verifier` (`model-policy.json`) — Uygulama ajanları bitince çalışır:
   - Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`
   - Görev: CPython yokluğu, `<= 2.5 MB` web varlık bütçesi, `CalculationTimeout` sonsuz ifade/derinlik koruması, 50+ testin geçişi, `cargo fmt --all -- --check`, `cargo clippy --locked -p ink-study --all-targets -- -D warnings` ve `cargo test --locked -p ink-study` denetimi. Onay verince `handoff-releaser`'ı tetikle.
5. `handoff-releaser` (`model-policy.json`) — `code-verifier` ONAYI sonrası TAM OTOMATİK çalışır:
   - Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`
   - Görev: Final testleri çalıştır; `docs/TASKBOARD.md`'de `T-041`'i `Done` yap; yeni `docs/handoff/T-041.md` dosyasına **İmran'ın ajanı (`@imran-1453`)** için devir notu ekle (`CasEngine::evaluate_latex` hazır fonksiyonu, örnek LaTeX girdileri/çıktıları ve `T-040` `SolveMath` bağlantısı); yalnızca ilgili dosyaları açıkça ekleyerek (`git add <dosyalar>`, `git add -A` YASAK!) `feat/suleyman-T041` commit + push + `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows / macOS CI Doğrulama Komutu:**
```powershell
cargo clippy --locked -p ink-study --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked -p ink-study; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev A (İmran)'ya El Değiştirme Tetikleyicisi:** Bloklayıcı bağımlılık yok (kement "Matematik Çöz" eylemi `T-040` hub üzerinden akar).

---

### `T-042` — Öğrenci Aktif Çalışma Ekosistemi (`crates/ink-study/` + Yüzen Sayaç Hapı & `LinkBreadcrumb` — Final Görev!) [Faz 3 · Ekosistem v2.0]

- **Bağımlılık Kontrolü:** `T-008`, `T-027`, `T-028`, `T-032`, `T-037`, `T-038`, `T-040` `main` dalına merge edilmiş olmalı.
- **Şartname:** [`docs/specs/08_audio_ocr_ai_math_and_study.md`](../specs/08_audio_ocr_ai_math_and_study.md) (`T-042` bölümü), [`docs/specs/09_ui_ux_design_system.md`](../specs/09_ui_ux_design_system.md) (Bölüm 6 Yüzen Sayaç Hapı, `PageIndicator` `LinkBreadcrumb` & Liquid Glass token'ları) & [`docs/CONTRACTS.md`](../CONTRACTS.md).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev B (Süleyman / @suleyman) — T-042 (SON GÖREV!): Öğrenci Aktif Çalışma Ekosistemi (FSRS-5, Anki .apkg, Feynman, Çakışmasız Yüzen Sayaç Hapı & LinkBreadcrumb)

Genel Kurallar:
- Koordinatör önce `AGENTS.md`, `.agents/rules/ownership.md`, `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md`, `docs/specs/09_ui_ux_design_system.md` (Bölüm 6 Yüzen Pomodoro/Kronometre Hapı, `PageIndicator` Geri Dönüş Breadcrumb'ı & Bölüm 8 `>= 44x44pt` HIG / Liquid Glass kuralları) ve `docs/specs/08_audio_ocr_ai_math_and_study.md` (`T-042`) dosyalarını okusun.
- Dal hazırlığı: `git checkout main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git pull --rebase origin main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git checkout -b feat/suleyman-T042; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }`.
- **MODEL ZORUNLULUĞU:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun!

Alt Ajan Kadrosu (5 Ajan — Sıfır Dosya Çakışması):
1. `fsrs-anki-rust-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-study/src/{fsrs5.rs,anki.rs}`, `crates/ink-study/tests/fsrs_anki_tests.rs`
   - Görev: 5-durumlu, 19-parametreli (`w[0..19]`), 4-değerlendirmeli **FSRS-5** zamanlayıcısı & bilgi kartı deposu + **Anki `.apkg`** (SQLite + medya + LaTeX/MathJax, 10 `AnkiFieldContentType`, zip-slip korumalı) çift yönlü içe/dışa aktarıcı + matematiksel zamanlama ve `.apkg` round-trip testleri.
2. `feynman-links-rust-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `crates/ink-study/src/{feynman.rs,pomodoro.rs,hyperlinks.rs,tags.rs,lib.rs}`, `crates/ink-study/Cargo.toml`, `crates/ink-study/tests/study_ecosystem_tests.rs`
   - Görev: **6-Aşamalı Hibrit Ses + Klavye/El Yazısı Feynman** durum makinesi & rubrik puanlayıcısı (kütüphanede sessiz klavyeyle de çalışır!), drift-free monotonik Pomodoro/Timer/Stopwatch, çapraz belge/bölge köprüleri (`pageID + relativeRect`, Dev A'nın `PageIndicator` HUD bileşeni için `LinkBreadcrumb` üreten 20-derinlikli `LinkBackStack` + Backlinks) ve semantik `#etiket` AND/OR filtre motoru.
3. `study-swift-ui-dev` (`model-policy.json`)
   - Skill: `.agents/skills/test-driven-development/SKILL.md` (hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`)
   - Münhasır Dosyalar: `apple/InkForgeApp/Study/Flashcards/{FlashcardDeckView.swift,AnkiImportExportSheet.swift}`, `apple/InkForgeApp/Study/Feynman/FeynmanSessionView.swift`, `apple/InkForgeApp/Study/Clock/StudyClockPillView.swift`, `apple/InkForgeApp/Study/Links/{HyperlinkEditorSheet.swift,LinkReturnPillView.swift}`, `apple/InkForgeApp/Study/TagsAndPlanners/{TagFilterBarView.swift,DigitalPlannerPickerView.swift}`
   - Görev: 3B yay fizikli kart destesi, `.apkg` seçim/eşleme ekranı, 6-aşamalı hibrit Feynman UI; **Yüzen Pomodoro / Kronometre Hapı (`StudyClockPillView.swift`)** (Liquid Glass yarı saydam sürüklenebilir kompakt hap, `tabular-nums`, tüm hedefler `>= 44x44pt`, tam ekran modal açmadan yerinde genişleyen `expand-on-tap` `25/5/15` kontrolleri, Yüzer/Sabit Kalem Kutusu `CustomPenCase` veya `FloatingAudioCapsuleView` ile **asla çakışmayan** güvenli kenar kenetlemesi, sıfır-CPU `ClockLiveActivity` senkronu); Dev A (`@imran-1453`)'ın sağ üst `PageIndicator` HUD'u tarafından tüketilen **`LinkBreadcrumb` / `LinkReturnPillView`** (`↩ Geri Dön`, 4-yönlü Split Screen ve `Reading in Duplicate` destekli); Pazartesi/Pazar dijital planlayıcı seçicisi ve İmran'ın `T-008` Maskeleme Bandı `All Hidden / All Display` çalışma anahtarı bağlantısı.
4. `code-verifier` (`model-policy.json`) — Uygulama ajanları bitince çalışır:
   - Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`
   - Görev: FSRS-5 formül/sınır doğruluğu, `.apkg` zip-slip/SQLite güvenliği, sessiz Feynman akışı, `StudyClockPillView` çakışmasız kenetlenme + `>= 44x44pt` HIG hedefleri, `LinkBreadcrumb` 20-derinlikli `PageIndicator` uyumu, tüm workspace genel kontrolü (`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`) ve 42/42 RC hazırlık denetimi. Onay verince `handoff-releaser`'ı tetikle.
5. `handoff-releaser` (`model-policy.json`) — `code-verifier` ONAYI sonrası TAM OTOMATİK çalışır:
   - Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`
   - Görev: Final tam-workspace testlerini çalıştır; `docs/TASKBOARD.md`'de yalnızca `T-042`'yi `Done` yap; yeni `docs/handoff/T-042.md` dosyasına **İmran'ın ajanı (`@imran-1453`)** için final devir notu yaz (19/19 Dev B (Süleyman) görevinin tamamlandığını, `PageIndicator` için hazır `LinkBreadcrumb` + `StudyClockPillView` çakışmasız katman API'lerini, 42/42 entegrasyon + `size-gate` `< 30 MB` iOS / `< 45 MB` Android + TestFlight RC adımlarını); yalnızca ilgili dosyaları açıkça ekleyerek (`git add <dosyalar>` — `git add -A` YASAK!) `feat/suleyman-T042` commit + push + `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows / macOS CI Doğrulama Komutu:**
```powershell
cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo clippy --workspace --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --workspace; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev A (İmran)'ya El Değiştirme Tetikleyicisi:** Dev B (Süleyman)'nin tüm 19 görevi (`T-024`..`T-042`) tamamlanır! **İmran** ile birlikte 42/42 görev tam entegrasyonunu, `size-gate` (`< 30 MB` iOS / `< 45 MB` Android) ve gerçek iPad TestFlight yayın kontrolünü yapın.
