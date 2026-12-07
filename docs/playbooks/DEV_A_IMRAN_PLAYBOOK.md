# InkForge Notes — Dev A (İmran) Antigravity `/swarm` Uygulama Playbook'u (`T-001` – `T-023`)

> **Sahibi:** **Dev A (İmran / `@imran-1453`)** — Çizim Fiziği, 240 Hz Sinyal İşleme, Fırça/Silgi Geometrisi, Windows Canlı Laboratuvarı (`ink-sandbox`), Sıfır-Kopya C-ABI (`ink-ffi`), Metal 3 Render Motoru ve iPadOS Dokunma/Çoklu Pencere Kabuğu.
>
> **Eş Geliştirici:** **Dev B (Süleyman / `@Suleyman-k`)** — Belge Formatı, Depolama, PDF/Office, CRDT, Bulut, Ses, OCR, AI & Çalışma Ekosistemi (`T-024`–`T-042`, dallar: `feat/suleyman-*`, rehber: [`DEV_B_SULEYMAN_PLAYBOOK.md`](./DEV_B_SULEYMAN_PLAYBOOK.md)).
>
> **Münhasır Dizinlerin ([`.agents/rules/ownership.md`](../../.agents/rules/ownership.md)):**
> `crates/ink-math/`, `crates/ink-brushes/`, `crates/ink-eraser/`, `crates/ink-sandbox/`, `crates/ink-ffi/{src/hot_path.rs,cbindgen.toml}`, `scripts/`, `apple/InkForgeApp/{Canvas,Metal,Input,HUD,Export}/`, `apple/InkForgeTests/DevA/`
> *(Paylaşımlı sözleşme & altyapı: `crates/ink-contracts/`, [`docs/CONTRACTS.md`](../CONTRACTS.md), `Cargo.toml`, `Cargo.lock`, `crates/ink-ffi/{Cargo.toml,src/lib.rs}`, `apple/project.yml`, `apple/InkForgeApp/{Info.plist,InkForgeApp.entitlements,InkForgeApp.swift}` — çift onay gerekir.)*
>
> **Zorunlu Tasarım & Sözleşme Referansı:** Tüm kalem/fırça/toolbar/popup/renk/göz-koruma/kenar-çubuğu görevleri kanonik [`09_ui_ux_design_system.md`](../specs/09_ui_ux_design_system.md) (1:1 pt HIG, `≥ 44×44 pt` dokunma hedefleri, Liquid Glass `#047AFF` token'ları, %100 temiz-oda özgün Swift/Rust isimleri) ve [`docs/CONTRACTS.md`](../CONTRACTS.md) (`BrushConfigC::flags` bit 3..12 + Bölüm 8 Soğuk Yol UI Sözleşmeleri) ile hizalıdır.

---

## Faz 1 Birlikte Başlangıç Kontrol Listesi (İmran & Süleyman — Dakika 1)

1. **Dakika 1'de `%100` Paralel Başlangıç (`0%` Bekleme, `0%` Dosya Çakışması):**
   - `crates/ink-contracts/` v1, `apple/project.yml`, `crates/ink-ffi/` ve `Cargo.lock` Day-0 itibarıyla `main` üzerinde kilitlidir.
   - **İmran (`@imran-1453`):** Aynı dakikada **`T-001`** (`feat/imran-T001-math-arena`, yalnızca `crates/ink-math/`) ile başlar.
   - **Süleyman (`@Suleyman-k`):** Aynı dakikada **`T-024`** (`feat/suleyman-T024-lnote-container`, yalnızca `crates/ink-doc/`) ile başlar.
2. **Paralel Süreklilik Kuralı (Küresel Faz Kilidi YOK!):**
   - Süleyman'ın Faz 1 kapsamı **5 görev** (`T-024`..`T-028`), İmran'ın Faz 1 kapsamı **18 görev** (`T-001`..`T-020`)'dir.
   - Süleyman 5 Faz 1 görevini bitirdiğinde İmran'ın kalan Faz 1 görevlerini **beklemez**; bağımlılıkları `Done` olan Faz 2 görevlerine (`T-029`..`T-032`, `T-034`, `T-035`, `T-041`) anında devam eder!
   - Her iki geliştirici de çevrimdışı bağımlılık tutarlılığını ve küresel faz kilidi olmadan sıradaki açık görevini doğrulamak için şu komutları çalıştırabilir:
     ```powershell
     python tools/validate_tasks.py
     python tools/validate_tasks.py --next A
     ```
3. **`Cargo.lock` (`--locked`) & Sahiplik Disiplini:**
   - `Cargo.lock` repoda izlenir ve CI tüm kontrolleri `--locked` ile yürütür. Normal özellik dallarında yeni crate bağımlılığı eklemedikçe `Cargo.lock`'a dokunulmaz ve yerel testler `--locked` (`cargo test --locked ...`) ile doğrulanır; yeni workspace bağımlılığı gerekiyorsa çift onaylı `Cargo.toml`/`Cargo.lock` güncellemesiyle kilitlenir.
   - `git add -A` kesinlikle yasaktır (yalnızca göreve ait açık dosya yolları sahnelenir); hiçbir PR insan onayı ve yeşil `gh pr checks` olmadan birleştirilmez.

---

## Tek Tık Günlük Başlangıç (İmran PC'ye Oturduğunda Kopyala-Yapıştır)

PC'ye her oturduğunda manuel `git pull`, PR kontrolü veya handoff okuma yapmana gerek yok. Aşağıdaki **tek satırlık `/swarm` komutunu** Antigravity sohbetine yapıştır — swarm otomatik olarak `main`'i çeker, **Süleyman (`@Suleyman-k`)** tarafından açılmış bir PR varsa `pr-reviewer` ajanıyla [`docs/CONTRACTS.md`](../CONTRACTS.md), [`ownership.md`](../../.agents/rules/ownership.md) ve `gh pr checks` üzerinden denetleyip **insan onayına sunar** (asla onay olmadan merge etmez!), ardından [`docs/TASKBOARD.md`](../TASKBOARD.md) üzerinden sıradaki kilidi açık görevini bu playbook'taki `/swarm` promptuyla başlatır:

```text
/swarm Günlük başlangıç senkronizasyonu (Dev A — İmran): Koordinatör `.agents/model-policy.json` (`default_swarm_model`), `.agents/skills/swarm-handoff-sync/SKILL.md` ve `.agents/skills/swarm-task-execution/SKILL.md` dosyalarını yükle. 1) PowerShell'de `git checkout main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git pull --ff-only origin main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }` çalıştır, `docs/handoff/` içindeki son devir dosyalarını ve `docs/TASKBOARD.md` oku, `gh pr list --state open` ile Süleyman'ın (`@Suleyman-k`, `feat/suleyman-*` veya `contract/*`) açık PR'ı var mı kontrol et. 2) Açık PR varsa `.agents/model-policy.json` modeliyle `.agents/skills/pr-review/SKILL.md` ve `.agents/skills/verification-before-completion/SKILL.md` kullanan 1 `pr-reviewer` worker başlat; `docs/CONTRACTS.md` uyumu, `ownership.md` sınırları, yerel `cargo test --locked --workspace` ve `gh pr checks <PR_NO> --watch` CI kapılarını doğrula. Temizse `APPROVE — MERGE READY (İnsan Onayı Bekleniyor)` raporunu İmran'a sun (asla insan onayı olmadan `gh pr merge` çağırma; `contract/*` ve altyapı PR'larında otomatik merge kesinlikle yasaktır!); sorun varsa kesin satır bazlı `REQUEST CHANGES` yorumu bırak. 3) Onay/senkron sonrası `gh pr list --state open` çıktısındaki açık PR görevlerini hariç tutarak `python tools/validate_tasks.py --next A` (açık PR varsa `--exclude T-XXX,...`) çalıştır; komut `WAIT (...)` dönerse bir sonraki faza atlamadan bekleyen çapraz bağımlılığı raporla, görev önerirse `docs/playbooks/DEV_A_IMRAN_PLAYBOOK.md` içindeki o göreve ait `/swarm` promptunu `.agents/model-policy.json` (`default_swarm_model`) politikasıyla başlat!
```

> **Not:** Belirli bir görevi doğrudan çalıştırmak istediğinde aşağıdaki `T-001`–`T-023` bölümlerinden ilgili görevin **Kopyala-Yapıştır `/swarm` Başlangıç Promptu** kutusunu doğrudan yapıştırabilirsin.

---

## İmran'ın Swarm Ajanları İçin Çalışma Alanı Skill Haritası (6/6 Skill)

Bu repoda `.agents/skills/` altında tanımlı **6 resmi skill** bulunur. Aşağıdaki tüm `/swarm` görev promptları, her worker rolünü tam olarak bu matrisle ve tek doğruluk kaynağı [`.agents/model-policy.json`](../../.agents/model-policy.json) (`default_swarm_model`) politikasıyla çalıştırır:

| # | Skill Dosyası | Hangi Worker Rolü Yükler? | Model | Görevdeki Rolü ve Zorunlu Çıktısı |
|---|---|---|---|---|
| 1 | [`.agents/skills/swarm-task-execution/SKILL.md`](../../.agents/skills/swarm-task-execution/SKILL.md) | **Coordinator** | `model-policy.json` | Görevi sıfır-çakışmalı dosya sınırlarıyla paralel worker'lara böler, `code-verifier` → `handoff-releaser` zincirini yönetir, tüm worker'ları `default_swarm_model` ile başlatır. |
| 2 | [`.agents/skills/test-driven-development/SKILL.md`](../../.agents/skills/test-driven-development/SKILL.md) | **Uygulama Worker'ları (`impl-*`)** | `model-policy.json` | Sıkı RED → GREEN → REFACTOR döngüsü: önce başarısız birim/`proptest` testlerini yazar, sonra en temiz sıfır-tahsisli/sözleşme uyumlu kodu geçirir. |
| 3 | [`.agents/skills/systematic-debugging/SKILL.md`](../../.agents/skills/systematic-debugging/SKILL.md) | **Uygulama Worker'ları & `code-verifier`** | `model-policy.json` | Herhangi bir derleme, clippy, `proptest`, numerik taşma veya macOS CI hatasında rastgele yama yapmadan kök neden analizi yürütür. |
| 4 | [`.agents/skills/verification-before-completion/SKILL.md`](../../.agents/skills/verification-before-completion/SKILL.md) | **`code-verifier` & `handoff-releaser`** | `model-policy.json` | Gerçek terminal komut çıktısı (`cargo fmt`, `cargo clippy -- -D warnings`, `cargo test`, `cargo test --release -p ink-ffi`, `gh run watch`) görmeden hiçbir adımı "tamamlandı" saymaz. |
| 5 | [`.agents/skills/pr-review/SKILL.md`](../../.agents/skills/pr-review/SKILL.md) | **`code-verifier` & `pr-reviewer`** | `model-policy.json` | Yazılan kodu veya Süleyman'ın PR'ını [`docs/CONTRACTS.md`](../CONTRACTS.md) bit-düzeni, [`.agents/rules/ownership.md`](../../.agents/rules/ownership.md) dizin sınırları, CI durumu ve temiz-oda hijyeni açısından denetler; insan onayı olmadan merge yapmaz. |
| 6 | [`.agents/skills/swarm-handoff-sync/SKILL.md`](../../.agents/skills/swarm-handoff-sync/SKILL.md) | **`handoff-releaser` & Günlük Senkronizasyon** | `model-policy.json` | `code-verifier` onayından sonra **otomatik** kapanış yapar: final testleri doğrular, [`docs/TASKBOARD.md`](../TASKBOARD.md) `T-XXX` satırını `Done` yapar, yeni `docs/handoff/T-XXX.md` dosyasını oluşturur, açık dosya listesiyle (`git add <files>`, `git add -A` yasak!) commit/push atar ve `gh pr create` ile PR açar. |

### Hızlı Altın Kurallar

1. **Sıfır Çakışmalı Kapanış:** Her görevin sonundaki `handoff-releaser` ajanı testleri, `TASKBOARD.md` (`Done` satırı, sayaç yok) + yeni `docs/handoff/T-XXX.md` dosyasını, açık dosya listeli `git commit` + `git push` ve `gh pr create` adımlarını otomatik bitirir.
2. **Sıfır Dosya Çakışması:** Aynı görev içindeki paralel uygulama worker'ları birbirinin dosyasına asla dokunmaz; Dev A (İmran) da Dev B (Süleyman)'in münhasır dizinlerine (`crates/ink-doc/`, `crates/ink-storage/`, `crates/ink-crdt/`, `crates/ink-sync/`, `crates/ink-study/`, `crates/ink-ffi/src/cold_path.rs`, `apple/InkForgeApp/{Workspace,PDF,OfficeConvert,AudioAI,Study,Collab,TransferViaHTTP}/`) dokunmaz (`.github/workflows/pr-guard.yml` tarafından her PR'da denetlenir).
3. **Sözleşme İzolasyonu:** `crates/ink-contracts/` veya [`docs/CONTRACTS.md`](../CONTRACTS.md) değiştiğinde bu değişiklik normal `feat/` dalına karıştırılmaz; ayrı `contract/TXXX-...` PR'ında açılır ve **`@Suleyman-k` + `@imran-1453` çift insan onayı** alınır.
4. **İpucu:** Büyük geometri/shader görevlerinde (`T-005`, `T-011`, `T-015`, `T-023`) dilersen uzun otonom doğrulama için `/goal` ile birlikte de çalıştırabilirsin.

### Dev A (İmran) 3-Fazlı Uygulama Sırası Haritası (`Faz 1 → Faz 2 → Faz 3`)

> **Kanonik Faz Kuralı ([`docs/TASKBOARD.md`](../TASKBOARD.md) ile %100 hizalı):** Aşağıdaki sprint bölümleri teknik modül gruplamasıdır; **gerçek uygulama sırası** aşağıdaki **3-Fazlı Uygulama Haritası**'dır. Önce **Faz 1 (18 görev · MVP)** bitirilir (`T-008` ve `T-016` atlanarak), ardından **Faz 2 (4 görev · Pro v1.0)** ve son olarak **Faz 3 (1 görev · Ekosistem v2.0)** uygulanır.

| Faz | Zaman & Boyut Bütçesi | İmran Görevleri & Önerilen Sıra (23 Görev) | UI Fazı (Bu Fazda İmran'ın Kurduğu Arayüzler) | Şartname (Spec) |
|---|---|---|---|---|
| **Faz 1 · Çekirdek MVP** | **Hf 1–8 · `< 25 MB`** | **18 görev:** `T-001` → `T-002` → `T-003` → `T-004` → `T-005` → `T-006` → `T-007` → `T-009` → `T-010` → `T-011` → `T-012` → `T-013` → `T-014` → `T-015` → `T-017` → `T-018` → `T-019` → `T-020` | **Çekirdek Editör UI (`T-019` + `T-020`):** Çift `Float`/`TopSticky` araç çubuğu, Çoklu `CustomPenCase` + 5-katmanlı `PenBarrelView`, 4-kanallı Silgi, 10 yerinde `~300 pt` araç popup'ı, araç-izole Paletler + Damlalık, Apple Pencil Pro Squeeze `ArcMenu` + 1:1 fiziksel cetvel | [`01`](../specs/01_ink_math_signal_processing.md) · [`02`](../specs/02_brushes_geometry_and_sandbox.md) · [`03`](../specs/03_rust_c_abi_and_metal3_renderer.md) · [`04`](../specs/04_ipad_touch_ui_and_multiwindow.md) · [`09`](../specs/09_ui_ux_design_system.md) |
| **Faz 2 · Pro Tablet v1.0** | **Hf 9–18 · `< 45 MB`** | **4 görev:** `T-016` → `T-021` → `T-022` → `T-023` | **Pro Tablet & Çoklu Çalışma UI (`T-016`, `T-021`, `T-022`, `T-023`):** OKLab Akıllı Gece Modu, Okuma/Odak Modu + Tek-Tık Görünüm/Göz Koruma popover'ı + Sonsuz Tuval (`SketchLocator`), Çoklu Katman Paneli, Çoklu Sekme + 4-Yönlü Split-Screen + 4-Sekmeli Yan Panel + Kenara Yaslanan PiP/Tarayıcı/Zamanlayıcı + Kement 5+`•••` Çubuğu | [`03`](../specs/03_rust_c_abi_and_metal3_renderer.md) · [`04`](../specs/04_ipad_touch_ui_and_multiwindow.md) · [`09`](../specs/09_ui_ux_design_system.md) |
| **Faz 3 · Ekosistem v2.0** | **Hf 19–30 · On-Demand** | **1 görev:** `T-008` | **Çalışma Ekosistemi Fırça UI (`T-008`):** Maskeleme Bandı Çalışma Fırçası (`Freehand`/`Line`/`Rect`) & Toplu `All Hidden / All Display` Gizle/Göster UI (Dev B `T-042` ile bağlanır) | [`02`](../specs/02_brushes_geometry_and_sandbox.md) · [`09`](../specs/09_ui_ux_design_system.md) |

### Dev A (İmran) Sprint Haritası Özeti (Teknik Modül Referansı)

| Sprint | Görev Aralığı | Faz Dağılımı | Odak Alanı | Şartname (Spec) |
|---|---|---|---|---|
| **Sprint 1** | `T-001` – `T-004` | Tümü **Faz 1 · MVP** | Sözleşmeler, 3-kanallı yumuşatma, dinamik genişlik, 3B RDP | [`01_ink_math_signal_processing.md`](../specs/01_ink_math_signal_processing.md) |
| **Sprint 2** | `T-005` – `T-008` | `T-005`..`T-007` **Faz 1** · `T-008` **Faz 3** | Eğri/şerit üçgenleme, 240 Hz benchmark, birleşik fırçalar, maskeleme bandı | [`01`](../specs/01_ink_math_signal_processing.md) & [`02`](../specs/02_brushes_geometry_and_sandbox.md) |
| **Sprint 3** | `T-009` – `T-012` | Tümü **Faz 1 · MVP** | 0-ms şekil & karala-sil, `i_overlay` silgi + R*-Tree, Windows `ink-sandbox` | [`02_brushes_geometry_and_sandbox.md`](../specs/02_brushes_geometry_and_sandbox.md) |
| **Sprint 4** | `T-013` – `T-016` | `T-013`..`T-015` **Faz 1** · `T-016` **Faz 2** | Sıfır-kopya C-ABI, triple-buffered `MTLBuffer`, Metal 3 & OKLab shader'ları | [`03_rust_c_abi_and_metal3_renderer.md`](../specs/03_rust_c_abi_and_metal3_renderer.md) |
| **Sprint 5** | `T-017` – `T-020` | Tümü **Faz 1 · MVP** | Tembel `MetalCanvasView`, bellek zırhı/Watchdog, `UIUpdateLink`, Pencil Pro, Çift Toolbar, Çoklu Kalem Kutusu & 10 Popup | [`03`](../specs/03_rust_c_abi_and_metal3_renderer.md), [`04`](../specs/04_ipad_touch_ui_and_multiwindow.md) & [`09`](../specs/09_ui_ux_design_system.md) |
| **Sprint 6** | `T-021` – `T-023` | Tümü **Faz 2 · Pro v1.0** | 4 kaydırma modu/sonsuz tuval, 1-tık Görünüm/Okuma, çoklu katman, 4-yönlü split, 4-sekme yan panel & PiP | [`04`](../specs/04_ipad_touch_ui_and_multiwindow.md) & [`09`](../specs/09_ui_ux_design_system.md) |

---

## SPRINT 1 — Çekirdek Sözleşme & Sinyal İşleme Omurgası (`T-001` – `T-004`)

### `T-001` — `ink-math` Sıfır-Tahsis Arena Temeli (`FixedRing`, `ScratchSlab`, `ChunkBuffer`, `Vec2`) [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** Yok *(Day-0'da kilitli `crates/ink-contracts/` sayesinde Dev A ve Dev B 1. dakikada %100 paralel başlar; öncesinde [CI & Windows Kurulum Rehberi](./CI_AND_WINDOWS_TO_IPAD_GUIDE.md) Adım 1 tamamlanmış olmalı)*.
- **Swarm Kadrosu:** 4 ajan (2 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran / @imran-1453) — Görev `T-001`: `ink-math` Sıfır-Tahsis Arena Temeli (`FixedRing`, `ScratchSlab`, `ChunkBuffer`, `Vec2`).
- **Zorunlu Model:** `.agents/model-policy.json` (`default_swarm_model`) politikasını uygula.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `AGENTS.md`, `.agents/rules/architecture.md`, `.agents/rules/ownership.md`, `docs/CONTRACTS.md` ve `docs/specs/01_ink_math_signal_processing.md` (`T-001`) dosyalarını oku. `main` dalından `feat/imran-T001-math-arena` dalını aç (`git checkout -b feat/imran-T001-math-arena`). NOT: `crates/ink-contracts/` ve `Cargo.lock` Day-0'da zaten kilitlidir — `feat/imran-T001-math-arena` dalında `crates/ink-contracts/` dosyasına DOKUNMA ve `Cargo.lock` uyumluluğunu `--locked` ile koru!
- **Sıfır Çakışmalı İş Bölümü (4 Ajan — model: `.agents/model-policy.json`):**
  1. `math-arena-vec` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-math/src/{arena.rs, vec2.rs}` dosyalarını yaz. Sıfır-tahsisli sıcak yol (`FixedRing<T, N>`, `ScratchSlab`, `ChunkBuffer`) ve sayısal güvenli `Vec2` (`safe_normalize`, `hypot`, `clamp`, `NaN`/`Inf` korumalı) yapılarını `#![cfg_attr(not(test), deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used))]` altında TDD ile geçir.
  2. `math-pipeline-opts` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-math/src/{lib.rs, options.rs, pipeline.rs}` dosyalarını yaz (`crates/ink-contracts/src/lib.rs` ve `crates/ink-math/Cargo.toml` Day-0'da kilitlidir — `bytemuck` veya `ink-contracts/src/hot_path.rs` ekleme!). `InkPipelineOptions` ve `LiveStrokePipeline` durum makinesi iskeletini mevcut `ink_contracts` v1 tipleri (`RawTouchSample`, `CleanSample`, `StrokePoint`, `InkVertex`, `InkRibbonVertex`) üzerine kur; `core::mem::{size_of, align_of, offset_of}` yerleşim doğrulama testlerini yaz.
  3. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): 2 uygulama ajanı bitince tüm `crates/ink-math/` kodunu sıfır-tahsis, `NaN`/taşma, `core::mem::{size_of, align_of, offset_of}` sözleşme uyumu ve `ownership.md` sınırları açısından denetle; her adımda `$LASTEXITCODE` kontrol ederek `cargo fmt --all -- --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings` ve `cargo test --locked -p ink-contracts -p ink-math` çalıştır. Sorun varsa ilgili worker'a düzeltme iste, temizse onayla.
  4. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez final testleri tekrar çalıştır, `docs/TASKBOARD.md`'de yalnızca `T-001` satırını `Done` yap, yeni `docs/handoff/T-001.md` dosyasını oluştur (değişen dosyalar, yeni `FixedRing`/`LiveStrokePipeline` API'leri ve çağrı örnekleri), yalnızca göreve ait açık dosya yollarıyla (`git add <dosyalar>`, `git add -A` YASAK!) `feat/imran-T001-math-arena` dalına commit+push at ve `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows Doğrulama Komutu:**
```powershell
cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo clippy --locked --workspace --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked -p ink-contracts -p ink-math; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** `crates/ink-contracts/` Day-0'da kilitli olduğundan Dev B (`T-024`) ilk dakikadan itibaren paralel çalışabilir; `T-001` merge edildiğinde `T-002` açılır ve `docs/handoff/T-001.md` kaydı eklenir.

---

### `T-002` — 3-Kanallı Sinyal Yumuşatma & Ekran-Uzayı Örnek Birleştirme [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-001` `main` dalına merge edilmiş olmalı.
- **Swarm Kadrosu:** 5 ajan (3 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran / @imran-1453) — Görev `T-002`: 3-Kanallı Sinyal Yumuşatma & Ekran-Uzayı Örnek Birleştirme.
- **Zorunlu Model:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `AGENTS.md`, `docs/CONTRACTS.md` ve `docs/specs/01_ink_math_signal_processing.md` (`T-002`) oku. `main` dalından `feat/imran-T002-signal-smoothing` dalını aç (`git checkout -b feat/imran-T002-signal-smoothing`). `Cargo.lock` uyumluluğunu `--locked` ile koru.
- **Sıfır Çakışmalı İş Bölümü (5 Ajan — model: `.agents/model-policy.json`):**
  1. `merger-filter` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-math/src/clean/merge.rs` ve `crates/ink-math/src/clean/one_euro.rs` dosyalarını yaz. Yakınlaştırmadan bağımsız ekran-uzayı örnek birleştirici (`mergeSpacing = 0.2 pt`, `mergeTimeLimit = 100 ms`, `dt_eps`) ile izotropik `OneEuro1D`/`OneEuro2D` (`dt >= 1e-6` korumalı) uygula.
  2. `poly-window-engine` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-math/src/clean/poly_fit.rs` ve `crates/ink-math/src/clean/window.rs` dosyalarını yaz. Tricube ağırlıklı yerel kuadratik polinom regresyonu (`fit ±30 ms`, 3x3 normal denklem çözücü) ve sıfır-fazlı `SymmetricWindowFilter` (`PositionSmoothing ±8.5 ms`, `PressureSmoothing ±20.5 ms`, `SpeedSmoothing ±20 ms`) uygula.
  3. `clean-orchestrator` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-math/src/clean/mod.rs` ve `crates/ink-math/src/pipeline.rs` (`CleanStage` entegrasyonu) dosyalarını yaz. Sıcak yolda sıfır heap tahsisi (önceden ayrılmış halka), vuruş başlangıç/bitiş, tek nokta ve aynı zaman damgası için `proptest` + parabolde 0 faz gecikmesi testlerini geçir.
  4. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): Tüm `clean/` kodunu sayısal kararlılık (tekil matris, `dt=0`, NaN), `docs/CONTRACTS.md` `CleanSample` uyumu ve sıfır-tahsis kuralları açısından denetle; `cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo clippy --locked -p ink-math --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo test --locked -p ink-math -- --nocapture; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }` çalıştırıp onayla.
  5. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez TAM OTOMATİK olarak final testlerini çalıştır, `docs/TASKBOARD.md`'de yalnızca `T-002` satırını `Done` yap, yeni `docs/handoff/T-002.md` dosyasına Süleyman'ın ajanı (`@Suleyman-k`) için detaylı devir notu yaz (değişen dosyalar, `CleanStage` çağrı örneği, `CleanSample` sözleşmesinde değişiklik olmadığı teyidi, sonraki adım `T-003`), yalnızca göreve ait açık dosya yollarıyla (`git add <dosyalar>`, `git add -A` YASAK!) `feat/imran-T002-signal-smoothing` dalına commit/push at ve `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows Doğrulama Komutu:**
```powershell
cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo clippy --locked -p ink-math --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked -p ink-math -- --nocapture; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** Süleyman'ı bloklamaz; ancak `CleanSample` alanında değişiklik olmadığının teyidi `docs/handoff/` içine otomatik düşülür.

---

### `T-003` — Gecikmeli Gerçek Basınç Uzlaştırma, 4-Kaynaklı Dinamik Genişlik & Çift Uç Fiziği [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-002` `main` dalına merge edilmiş olmalı.
- **Swarm Kadrosu:** 5 ajan (3 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran / @imran-1453) — Görev `T-003`: Gecikmeli Gerçek Basınç Uzlaştırma, 4-Kaynaklı Dinamik Genişlik & Çift Uç Fiziği.
- **Zorunlu Model:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` ve `docs/specs/01_ink_math_signal_processing.md` (`T-003`) oku. `main` dalından `feat/imran-T003-force-width-physics` dalını aç (`git checkout -b feat/imran-T003-force-width-physics`). `Cargo.lock` uyumluluğunu `--locked` ile koru.
- **Sıfır Çakışmalı İş Bölümü (5 Ajan — model: `.agents/model-policy.json`):**
  1. `force-reconciler` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-math/src/width/reconcile.rs` dosyasını yaz. `realForceWait = 120 ms`, donmamış kuyruk halkası vs. donmuş `chunkSize = 48` parçaları ve `estimation_update_index` ile geriye dönük kuvvet uzlaştırmasını uygula.
  2. `width-nib-physics` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-math/src/width/model.rs` ve `crates/ink-math/src/width/nib.rs` dosyalarını yaz. 4-kaynaklı dinamik genişlik (`force`, `speed`, `forceAndSpeed`: `averageForce=0.25`, `averageSpeed=390 pt/s`, `fastSpeed=1200 pt/s`, `bothSpeedChange=-0.3`, parmak hız-kuvvet sentezi `0.45 -> 0.15`, `growIn` uç inceltme) ve çift uç fiziği (`downStroke` cos, `broadEdge` |cos| + Apple Pencil Pro `rollAngle`) uygula.
  3. `cone-guard-stage` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-math/src/width/cone_guard.rs`, `crates/ink-math/src/width/mod.rs` ve `crates/ink-math/src/pipeline.rs` (`WidthStage` bağlayıcısı) dosyalarını yaz. Uzamsal genişlik türevi kilidi (`|dw/ds| <= 0.3 pt/pt`), `85°/75°` basınç konisi köşe-sivrilme koruyucusu ve köşe spike regresyon `proptest` testlerini yaz.
  4. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): Tüm sabitleri, gecikmeli force yarış durumlarını, `StrokePoint` 24 B sözleşme paritesini ve sınır testlerini denetle; `cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo clippy --locked -p ink-math --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo test --locked -p ink-math; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }` çalıştırıp onayla.
  5. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez TAM OTOMATİK olarak final testleri geçir, `docs/TASKBOARD.md`'de yalnızca `T-003` satırını `Done` yap, yeni `docs/handoff/T-003.md` dosyasına Süleyman'ın ajanı (`@Suleyman-k`) için detaylı devir notu yaz (değişen dosyalar, `WidthStage` + `StrokePoint` pre-baked genişlik ve `chunkSize = 48` kesinleşmesi, `T-025` kompakt ikili vuruş kodeki uyumluluk örneği), yalnızca göreve ait açık dosya yollarıyla (`git add <dosyalar>`, `git add -A` YASAK!) `feat/imran-T003-force-width-physics` dalına commit/push at ve `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows Doğrulama Komutu:**
```powershell
cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo clippy --locked -p ink-math --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked -p ink-math; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** `StrokePoint` final genişlik alanları ve `chunkSize = 48` kesinleşir; `docs/handoff/` içinde **Süleyman (`@Suleyman-k`)**'ın `T-025` (kompakt ikili vuruş kodeki) için pre-baked genişlik bayrağı uyumluluğu otomatik teyit edilir.

---

### `T-004` — Çevrimiçi 3B `(x, y, r)` Ramer–Douglas–Peucker Sadeleştirme [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-003` `main` dalına merge edilmiş olmalı.
- **Swarm Kadrosu:** 4 ajan (2 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran / @imran-1453) — Görev `T-004`: Çevrimiçi 3B `(x, y, r)` Ramer–Douglas–Peucker Sadeleştirme.
- **Zorunlu Model:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` ve `docs/specs/01_ink_math_signal_processing.md` (`T-004`) oku. `main` dalından `feat/imran-T004-online-rdp-3d` dalını aç (`git checkout -b feat/imran-T004-online-rdp-3d`). `Cargo.lock` uyumluluğunu `--locked` ile koru.
- **Sıfır Çakışmalı İş Bölümü (4 Ajan — model: `.agents/model-policy.json`):**
  1. `rdp-metric` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-math/src/simplify/metric.rs` dosyasını yaz. 3B `(x, y, λ·r)` noktadan doğru parçasına uzaklık (`point_to_segment_3d_distance`) ve yakınlaştırmaya duyarlı tolerans (`effective_tolerance`, `screenWhenZoomedIn`, taban `0.2 pt / max(1, zoom)`) fonksiyonlarını TDD ile yaz.
  2. `rdp-online-engine` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-math/src/simplify/mod.rs` ve `crates/ink-math/src/pipeline.rs` (`OnlineRdp3D` entegrasyonu) dosyalarını yaz. Çevrimiçi artımlı RDP durum makinesi, cetvel düz çizgi penceresi kapanışı (ruler straight-line window closure), basınç büküm noktalarının korunması ve `%40–60+` nokta azaltma + maksimum sapma `< tolerance` `proptest` testlerini yaz.
  3. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): Tüm `simplify/` kodunu sıfır-uzunluklu segment, basınç bükümü korunumu, sıkıştırma oranı ve `docs/CONTRACTS.md` uyumu açısından denetle; `cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo clippy --locked -p ink-math --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo test --locked -p ink-math rdp; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }` çalıştırıp onayla.
  4. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez TAM OTOMATİK olarak final testleri geçir, `docs/TASKBOARD.md`'de yalnızca `T-004` satırını `Done` yap, yeni `docs/handoff/T-004.md` dosyasına Süleyman'ın ajanı (`@Suleyman-k`) için detaylı devir notu yaz (değişen dosyalar, ölçülen nokta azaltma oranı, `OnlineRdp3D` kullanım örneği ve `T-005` için hazır durum), yalnızca göreve ait açık dosya yollarıyla (`git add <dosyalar>`, `git add -A` YASAK!) `feat/imran-T004-online-rdp-3d` dalına commit/push at ve `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows Doğrulama Komutu:**
```powershell
cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo clippy --locked -p ink-math --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked -p ink-math rdp; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** Süleyman'ı bloklamaz (içsel `ink-math` aşaması); elde edilen nokta azaltma oranı `T-025` depolama bütçesi referansı olarak `docs/handoff/` içine otomatik yazılır.

---

## SPRINT 2 — Eğri/Şerit Üçgenleme, Benchmark & Fırça Motoru (`T-005` – `T-008`)

### `T-005` — Merkez Eğri Uydurma & Öz-Kesişimsiz Değişken Genişlikli Şerit Üçgenleme [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-004` `main` dalına merge edilmiş olmalı.
- **Swarm Kadrosu:** 5 ajan (3 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran / @imran-1453) — Görev `T-005`: Merkez Eğri Uydurma & Öz-Kesişimsiz Değişken Genişlikli Şerit Üçgenleme.
- **Zorunlu Model:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` ve `docs/specs/01_ink_math_signal_processing.md` (`T-005`) oku. `main` dalından `feat/imran-T005-centerline-ribbon` dalını aç (`git checkout -b feat/imran-T005-centerline-ribbon`). `Cargo.lock` uyumluluğunu `--locked` ile koru.
- **Sıfır Çakışmalı İş Bölümü (5 Ajan — model: `.agents/model-policy.json`):**
  1. `centerline-quadrature` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-math/src/geometry/centerline.rs` ve `crates/ink-math/src/geometry/quadrature.rs` dosyalarını yaz. Centripetal Catmull-Rom (`α = 0.5`), Tangent Cubic Bézier (`reach = 1/3`), `kurbo::CubicBez` entegrasyonu ve Adaptive Simpson yay-uzunluğu (`max_depth = 10`, `sample_by_arclen`) uygula.
  2. `ribbon-outline` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-math/src/geometry/outline.rs` dosyasını yaz. Öz-kesişimsiz değişken genişlikli sol/sağ ofset normalleri, `45°` keskin dönüş bölme, `FoldRule::Trim` vs. yama (`untangleReach = 8`) ve round/miter birleşimlerini uygula.
  3. `ribbon-tessellator` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-math/src/geometry/tessellate.rs`, `crates/ink-math/src/geometry/mod.rs` ve `crates/ink-math/src/pipeline.rs` dosyalarını yaz. Çıktıyı doğrudan dışarıdan verilen `&mut [InkVertex]` / `&mut [InkRibbonVertex]` dilimine sıfır-kopya yaz (Metal `MTLBuffer` uyumu!), başlangıç/bitiş kapakları ve keskin Z-dönüşlerinde sıfır NaN/ters sarımlı üçgen `proptest` testlerini yaz.
  4. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): Tüm `geometry/` modüllerini sarım yönü, dejenere segment, sıfır heap tahsisi ve `docs/CONTRACTS.md` `InkVertex`/`InkRibbonVertex` uyumu açısından denetle; `cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo clippy --locked -p ink-math --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo test --locked -p ink-math; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }` çalıştırıp onayla.
  5. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez TAM OTOMATİK olarak final testleri geçir, `docs/TASKBOARD.md`'de yalnızca `T-005` satırını `Done` yap, yeni `docs/handoff/T-005.md` dosyasına Süleyman'ın ajanı (`@Suleyman-k`) için detaylı devir notu yaz (değişen dosyalar, `T-032` vektör PDF export için merkez eğri + kontur dışa aktarım API çağrı örneği ve açılan `T-006`/`T-007`/`T-009`/`T-010`/`T-011` görevleri), yalnızca göreve ait açık dosya yollarıyla (`git add <dosyalar>`, `git add -A` YASAK!) `feat/imran-T005-centerline-ribbon` dalına commit/push at ve `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows Doğrulama Komutu:**
```powershell
cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo clippy --locked -p ink-math --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked -p ink-math; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** `InkVertex` / `InkRibbonVertex` doğrudan üretilebilir duruma gelir; Süleyman'ın `T-032` vektör PDF export'u için merkez eğri + kontur dışa aktarım API'si `docs/handoff/` içinde otomatik paylaşılır.

---

### `T-006` — Sentetik 240 Hz Kalibrasyon & `criterion` Regresyon Benchmark Paketi [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-005` `main` dalına merge edilmiş olmalı.
- **Swarm Kadrosu:** 4 ajan (2 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran / @imran-1453) — Görev `T-006`: Sentetik 240 Hz Kalibrasyon & `criterion` Regresyon Benchmark Paketi.
- **Zorunlu Model:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` ve `docs/specs/01_ink_math_signal_processing.md` (`T-006`) oku. `main` dalından `feat/imran-T006-simpson-bench-240hz` dalını aç (`git checkout -b feat/imran-T006-simpson-bench-240hz`). `Cargo.lock` uyumluluğunu `--locked` ile koru.
- **Sıfır Çakışmalı İş Bölümü (4 Ajan — model: `.agents/model-policy.json`):**
  1. `fixtures-recorder` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-math/src/recording.rs` ve `crates/ink-math/fixtures/{rapid_circles_240hz.json, sharp_cursive_corners_240hz.json, slow_pressure_ramp_240hz.json, delayed_force_jitter_240hz.json, high_speed_flick_taper_240hz.json}` dosyalarını yaz. CSV/JSON 240 Hz kayıt yükleyici ve 5 sentetik Apple Pencil senaryosunu deterministik üret.
  2. `criterion-sla-suite` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-math/benches/ink_pipeline_bench.rs` ve `crates/ink-math/tests/regression_sla_tests.rs` (gerekirse `crates/ink-math/Cargo.toml` `[[bench]]` girdisi) dosyalarını yaz. Tam boru hattı (`T-002`+`T-003`+`T-004`+`T-005`) ve 12-senaryo ablasyon benchmarkını kur; ortalama `< 60 µs/sample`, `p99 < 250 µs` SLA kapısını doğrula.
  3. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): Fikstür determinizmini, SLA eşiklerini ve `docs/CONTRACTS.md` uyumunu denetle; `cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo clippy --locked -p ink-math --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo test --locked -p ink-math; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo bench --locked -p ink-math -- --quick; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }` çalıştırıp ölçüm rakamlarıyla onayla.
  4. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez TAM OTOMATİK olarak final test + hızlı benchmark sonuçlarını doğrula, `docs/TASKBOARD.md`'de yalnızca `T-006` satırını `Done` yap, yeni `docs/handoff/T-006.md` dosyasına Süleyman'ın ajanı (`@Suleyman-k`) için detaylı devir notu yaz (ölçülen p50/p99 µs değerleri ve Süleyman'ın `T-025` kodek + `T-033` CRDT stres testlerinde doğrudan kullanabileceği `crates/ink-math/fixtures/*.json` yolları + yükleyici çağrı örneği), yalnızca göreve ait açık dosya yollarıyla (`git add <dosyalar>`, `git add -A` YASAK!) `feat/imran-T006-simpson-bench-240hz` dalına commit/push at ve `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows Doğrulama Komutu:**
```powershell
cargo test --locked -p ink-math; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo bench --locked -p ink-math -- --quick; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** Sentetik 240 Hz vuruş fikstürlerini (`crates/ink-math/fixtures/`) **Süleyman (`@Suleyman-k`)** da `T-025` kodek sıkıştırma ve `T-033` CRDT stres testlerinde doğrudan yeniden kullanabilir; kesin dosya yolları `docs/handoff/` içine otomatik yazılır.

---

### `T-007` — Birleşik Fırça Motoru (`crates/ink-brushes/`) [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-005` `main` dalına merge edilmiş olmalı.
- **Swarm Kadrosu:** 5 ajan (3 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran / @imran-1453) — Görev `T-007`: Birleşik Fırça Motoru (`crates/ink-brushes/`).
- **Zorunlu Model:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` (`BrushConfigC::flags` bit 3..12: `HIGHLIGHTER_BLEND`, `LINE_PATTERN`, `TAPE_MODE`, `LASER_TAIL`, `HORIZONTAL_LOCK`, `AUTO_DESELECT_HINT`), `docs/specs/09_ui_ux_design_system.md` ve `docs/specs/02_brushes_geometry_and_sandbox.md` (`T-007`) oku. `main` dalından `feat/imran-T007-unified-brushes` dalını aç (`git checkout -b feat/imran-T007-unified-brushes`). `Cargo.lock` uyumluluğunu `--locked` ile koru.
- **Sıfır Çakışmalı İş Bölümü (5 Ajan — model: `.agents/model-policy.json`):**
  1. `brush-core-scatter` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-brushes/Cargo.toml` ve `crates/ink-brushes/src/{lib.rs, descriptor.rs, scatter.rs}` dosyalarını yaz. `BrushKind`, `BrushDescriptor` (bipolar `tip_sharpness: -100..+100`, küresel `stability_level` + `streamline` -> `ink-math` eşlemesi, `BrushFeelPreset` 5 kaligrafi/his ön ayarı), `c_flags` bit 3..12 encode/decode yardımcıları, `BrushEngine` dağıtıcısı, `BrushPreviewCanvas` için `render_preview_stroke`, deterministik 3-turlu LCG saçılım (`a=3877, c=29573, m=139968`) ve `RandomAnglePool` uygula.
  2. `ribbon-pattern-brushes` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-brushes/src/ribbon_brushes.rs` ve `crates/ink-brushes/src/pattern_brushes.rs` dosyalarını yaz. Fountain/Flow (`10..3000` logaritmik kalınlık eşleme + bipolar `tip_sharpness` `nib_thin`/`min_width_mul`/`max_width_mul` + `rollAngle` canlı uç dönüşü + prediction), Ballpoint (`Solid`/`Dotted`/`Dashed` via `LINE_PATTERN`), Italic Calligraphy (`broadEdge` + `rollAngle`), Highlighter (`NO_BUILDUP` + `STRAIGHT_SNAP` + 4 blend modu `Auto`/`Normal`/`Multiply`/`Screen` via `HIGHLIGHTER_BLEND` bit 3..4) ve Technical/Underline Pen (`Single`/`Dashed`/`Wave`/`ZigZag`/`Double` 5 desen + `pattern_spacing`/`pattern_amplitude` + `HORIZONTAL_LOCK` bit 11) uygula.
  3. `stamp-laser-brushes` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-brushes/src/stamp_brushes.rs` ve `crates/ink-brushes/src/laser.rs` dosyalarını yaz. Graphite Pencil (`altitude_rad` eğim-gölgeleme + 3-turlu LCG + instanced `StampInstance`), Textured Watercolor/Soft Brush (5 döndürme modu: `Fixed`/`Random`/`Ahead`/`Period`/`Fluid`) ve kalıcı olmayan Ephemeral Laser Pointer (`Dot` vs `LASER_TAIL` bit 10 + `0.5 s – 5.0 s` yapılandırılabilir TTL sönümlenme) uygula; aynı seed = bit-birebir aynı çıktı testlerini yaz.
  4. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): 8+ fırçanın determinizmini, `BrushConfigC::flags` bit 3..12 / `StampInstance` (32 B) / `BrushConfigC` (48 B) `docs/CONTRACTS.md` paritesini, bipolar `tip_sharpness` ve 5 kaligrafi ön ayarının tutarlılığını, 4 highlighter blend modunu ve 5 technical deseni denetle; `cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo clippy --locked -p ink-brushes --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo test --locked -p ink-brushes; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }` çalıştırıp onayla.
  5. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez TAM OTOMATİK olarak final testleri geçir, `docs/TASKBOARD.md`'de yalnızca `T-007` satırını `Done` yap, yeni `docs/handoff/T-007.md` dosyasına Süleyman'ın ajanı (`@Suleyman-k`) için detaylı devir notu yaz (kesinleşen `BrushKind`/`BrushDescriptor`/`c_flags` bit 3..12 alanları, hangi fırçaların `T-025` `.lnote` kodekinde `tilt`/`opacity` saklayacağı tablosu, `BrushEngine` çağrı örneği), `feat/imran-T007-unified-brushes` dalına açık dosya listesiyle (`git add <files>`, `git add -A` YASAK) commit/push at ve `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows Doğrulama Komutu:**
```powershell
cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo clippy --locked -p ink-brushes --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked -p ink-brushes; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** `BrushKind` / `BrushDescriptor` serileştirme alanları kesinleşir; **Süleyman (`@Suleyman-k`)**'ın `T-025` (`.lnote` vuruş kodeki) için hangi fırçaların `tilt`/`opacity` saklayacağı `docs/handoff/` içinde otomatik bildirilir.

---

### `T-008` — Maskeleme Bandı Çalışma Fırçası [Faz 3 · Ekosistem v2.0]

- **Bağımlılık Kontrolü:** `T-007` `main` dalına merge edilmiş olmalı.
- **Swarm Kadrosu:** 4 ajan (2 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran) — Görev `T-008`: Maskeleme Bandı (Masking Tape) Çalışma Fırçası.
- **Zorunlu Model:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` (`TAPE_MODE` bit 8..9: `0=Freehand, 1=Line, 2=Rect`), `docs/specs/09_ui_ux_design_system.md` ve `docs/specs/02_brushes_geometry_and_sandbox.md` (`T-008`) oku. `main` dalından `feat/imran-T008` dalını aç (`git checkout -b feat/imran-T008`).
- **Sıfır Çakışmalı İş Bölümü (4 Ajan — model: `.agents/model-policy.json`):**
  1. `tape-geometry-model` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-brushes/src/tape.rs` dosyasını yaz. 3 çizim modlu (`Freehand` / `Line` / `Rect` -> `TAPE_MODE` bit 8..9), prosedürel desen/renk dokulu (`Solid`, `DiagonalStripes`, `PolkaDots`, `CrossHatch`, `PaperGrain`, `TextureSlot`) gizle-göster şerit geometrisi (`MaskingTapeEntity`, `TapeGeometry`, `TapeDrawMode`), benzersiz `TapeId`, dokunma hit-test sınır kutusu ve `TapeStudyController` (`toggle_reveal`, `hide_all_tapes`, `reveal_all_tapes` — `All Hidden / All Display` çalışma API'si + `export_include_tape`) uygula.
  2. `tape-study-integration` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-brushes/src/lib.rs` (tape re-export) ve `crates/ink-brushes/tests/masking_tape_tests.rs` dosyalarını yaz. 3 geometri modu, şerit çakışması, üst-banda öncelikli hit-test, tekil tap-to-toggle + toplu `All Hidden / All Display` geçişleri, normal silgi izolasyonu ve serileştirme round-trip testlerini yaz.
  3. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): `TAPE_MODE` bit 8..9 kodlamasını, hit-test sınır durumlarını, `All Hidden / All Display` toplu durum tutarlılığını, normal silgi izolasyonunu ve `docs/CONTRACTS.md` uyumunu denetle; `cargo clippy -p ink-brushes --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo test -p ink-brushes masking_tape; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }` çalıştırıp onayla.
  4. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez TAM OTOMATİK olarak final testleri geçir, `docs/TASKBOARD.md`'de `T-008` satırını `Done` yap, yeni `docs/handoff/T-008.md` dosyasına Süleyman'ın ajanı (`@Suleyman-k`) için detaylı devir notu yaz (`TapeId` ve `TapeStudyController` `hide_all_tapes`/`reveal_all_tapes`/`export_include_tape` çağrı örnekleri ile Süleyman'ın `T-042` Öğrenci Çalışma Ekosistemi entegrasyon kontratı), `feat/imran-T008` dalına açık dosya listesiyle (`git add <files>`, `git add -A` YASAK) commit/push at ve `gh pr create` ile PR aç.
```
- **Windows Doğrulama Komutu:**
```powershell
cargo clippy -p ink-brushes --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test -p ink-brushes masking_tape; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** `TapeId` ve görünürlük durumunun **Süleyman (`@Suleyman-k`)**'ın `T-042` (Öğrenci Çalışma Ekosistemi) ile nasıl bağlanacağı `docs/handoff/` içine otomatik eklenir.

---

## SPRINT 3 — 0-ms Geometri, Vektör Silgi & Windows Canlı Laboratuvarı (`T-009` – `T-012`)

### `T-009` — 0-ms Saf Geometrik Otomatik Şekil Tanıma (`DrawnShape`) [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-005` `main` dalına merge edilmiş olmalı.
- **Swarm Kadrosu:** 4 ajan (2 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran / @imran-1453) — Görev `T-009`: 0-ms Saf Geometrik Otomatik Şekil Tanıma (`DrawnShape`).
- **Zorunlu Model:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `.agents/rules/architecture.md` (0 ML ağırlığı kuralı!), `docs/CONTRACTS.md` ve `docs/specs/02_brushes_geometry_and_sandbox.md` (`T-009`) oku. `main` dalından `feat/imran-T009-drawn-shape` dalını aç (`git checkout -b feat/imran-T009-drawn-shape`). `Cargo.lock` uyumluluğunu `--locked` ile koru.
- **Sıfır Çakışmalı İş Bölümü (4 Ajan — model: `.agents/model-policy.json`):**
  1. `shape-recognizer` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-brushes/src/shape.rs` dosyasını yaz. %100 ML-siz `< 0.5 ms` `HoldStillDetector` (`450 ms`, `velocity < ε`), açık/kapalı sınıflandırma, 10 şekil geometrik uydurma (doğru, ok, çember, elips, üçgen, dikdörtgen, dörtgen, düzgün çokgen, yay — PCA / en küçük kareler + köşe açısı kümeleme) ve `0°/15°/45°/90°` açı yapışmasını uygula.
  2. `shape-tests-wiring` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-brushes/src/lib.rs` (re-export & Undo uyumlu `ReplaceStrokeWithShape` payload'ı) ve `crates/ink-brushes/tests/drawn_shape_tests.rs` dosyalarını yaz. 10 şekil sınıfı doğruluk testleri, el yazısı harflerde 0 yanlış pozitif testi ve `< 0.5 ms` gecikme testini geçir.
  3. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): 0 ML ağırlığı kuralını, `< 0.5 ms` performansını, dejenere/tek-nokta giriş güvenliğini ve `docs/CONTRACTS.md` uyumunu denetle; `cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo clippy --locked -p ink-brushes --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo test --locked -p ink-brushes drawn_shape; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }` çalıştırıp onayla.
  4. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez TAM OTOMATİK olarak final testleri geçir, `docs/TASKBOARD.md`'de yalnızca `T-009` satırını `Done` yap, yeni `docs/handoff/T-009.md` dosyasına Süleyman'ın ajanı (`@Suleyman-k`) için detaylı devir notu yaz (değişen dosyalar, Undo ile geri alınabilir `ReplaceStrokeWithShape` payload'ı ve Süleyman'ın `T-026` Undo motoru çağrı örneği), yalnızca göreve ait açık dosya yollarıyla (`git add <dosyalar>`, `git add -A` YASAK!) `feat/imran-T009-drawn-shape` dalına commit/push at ve `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows Doğrulama Komutu:**
```powershell
cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo clippy --locked -p ink-brushes --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked -p ink-brushes drawn_shape; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** Undo ile geri alınabilir `ReplaceStrokeWithShape` komut payload'ı `docs/handoff/` içinde **Süleyman (`@Suleyman-k`)**'ın `T-026` Undo motoruyla otomatik eşleştirilir.

---

### `T-010` — 0-ms Saf Geometrik Karala-Sil (`ScribbleToErase`) [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-005` `main` dalına merge edilmiş olmalı.
- **Swarm Kadrosu:** 4 ajan (2 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran / @imran-1453) — Görev `T-010`: 0-ms Saf Geometrik Karala-Sil (`ScribbleToErase`).
- **Zorunlu Model:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `.agents/rules/architecture.md` ve `docs/specs/02_brushes_geometry_and_sandbox.md` (`T-010`) oku. `main` dalından `feat/imran-T010-scribble-erase` dalını aç (`git checkout -b feat/imran-T010-scribble-erase`). `Cargo.lock` uyumluluğunu `--locked` ile koru.
- **Sıfır Çakışmalı İş Bölümü (4 Ajan — model: `.agents/model-policy.json`):**
  1. `scribble-detector` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-brushes/src/scribble.rs` dosyasını yaz. %100 ML-siz `ScribbleDetector`, PCA dominant eksen izdüşümü, `>= 5` ileri-geri yön dönüşü (reversal) sayımı, mevcut mürekkeple kesişim oranı eşiği ve zarf kutusu (`bounding-envelope`) doğrulamasını uygula.
  2. `scribble-regression-tests` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-brushes/src/lib.rs` (re-export) ve `crates/ink-brushes/tests/scribble_tests.rs` dosyalarını yaz. Bitişik el yazısı `m`, `w`, `e`, `u` harflerinde sıfır yanlış pozitif (false positive) ve gerçek karalama vuruşlarında yüksek yakalama regresyon testlerini yaz.
  3. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): 0 ML kuralını, `m`/`w`/`e`/`u` yanlış pozitif güvenliğini ve `docs/CONTRACTS.md` uyumunu denetle; `cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo clippy --locked -p ink-brushes --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo test --locked -p ink-brushes scribble; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }` çalıştırıp onayla.
  4. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez TAM OTOMATİK olarak final testleri geçir, `docs/TASKBOARD.md`'de yalnızca `T-010` satırını `Done` yap, yeni `docs/handoff/T-010.md` dosyasına Süleyman'ın ajanı (`@Suleyman-k`) için detaylı devir notu yaz (`ScribbleDetector` çağrı örneği ve `T-011` silgi motoru bağlantısı), yalnızca göreve ait açık dosya yollarıyla (`git add <dosyalar>`, `git add -A` YASAK!) `feat/imran-T010-scribble-erase` dalına commit/push at ve `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows Doğrulama Komutu:**
```powershell
cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo clippy --locked -p ink-brushes --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked -p ink-brushes scribble; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** Süleyman'ı bloklamaz (içsel geometri; `T-011` silgi motorunu besler).

---

### `T-011` — `i_overlay` Vektör Poligon Silgi & `rstar` R*-Tree Uzamsal İndeks / Kement [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-005` `main` dalına merge edilmiş olmalı.
- **Swarm Kadrosu:** 5 ajan (3 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran / @imran-1453) — Görev `T-011`: `i_overlay` Vektör Poligon Silgi & `rstar` R*-Tree Uzamsal İndeks / Kement.
- **Zorunlu Model:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` (Bölüm 8 `EraserPreferences` & `LassoFilterMask` + `AUTO_DESELECT_HINT` bit 12), `docs/specs/09_ui_ux_design_system.md` ve `docs/specs/02_brushes_geometry_and_sandbox.md` (`T-011`) oku. `main` dalından `feat/imran-T011-polygon-eraser-rtree` dalını aç (`git checkout -b feat/imran-T011-polygon-eraser-rtree`). `Cargo.lock` uyumluluğunu `--locked` ile koru.
- **Sıfır Çakışmalı İş Bölümü (5 Ajan — model: `.agents/model-policy.json`):**
  1. `spatial-rtree` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-eraser/Cargo.toml` ve `crates/ink-eraser/src/spatial.rs` dosyalarını yaz. `rstar::RTree<IndexedEntity>` tabanlı `PageSpatialIndex` (`Handwriting`, `Highlighter`, `Tape`, `TextFrame`, `Image` 5 entity türü) kur ve `100.000` vuruşta `< 10 µs` AABB/segment sorgusu performans testini geçir.
  2. `polygon-eraser` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-eraser/src/polygon_slice.rs` ve `crates/ink-eraser/src/eraser.rs` dosyalarını yaz. `i_overlay` `OverlayRule::Difference` (`SCALE = 100.0` `i64` sabit-nokta kapsül poligonu), **3 silgi modu** (`Stroke`, `Precision`, `Lasso`), **2 içerik filtresi (`EraserContentFilter`: `erase_highlighter_only`, `erase_masking_tapes`)**, basınca duyarlı yarıçap, `SplitStrokeResult` çıktısı ve **`T-022`/`T-026` Undo yığınına bağlanan atomik `prepare_clear_layer` (`ClearLayerPayload`) kancasını** uygula.
  3. `lasso-engine` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-eraser/src/lasso.rs`, `crates/ink-eraser/src/lib.rs` ve `crates/ink-eraser/tests/eraser_proptest.rs` dosyalarını yaz. `Freehand` vs `Boxed` seçim geometrisi (`LassoGeometryMode`), **5-türlü `LassoFilterMask`** (`Handwriting`, `Highlighter`, `Images`, `TextBoxes`, `MaskingTapes`), kısmi kırpma, genişlik sınırlandırmalı (`2.0..252.0 pt`) afin dönüşüm ve 10.000 rastgele kesişen/delikli poligon üzerinde 0 panik `proptest` paketini geçir.
  4. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): Dejenere poligon güvenliğini, `i64` taşma sınırlarını, `EraserContentFilter` (`erase_highlighter_only`, `erase_masking_tapes`) ve 5-türlü `LassoFilterMask` izolasyonunu, `prepare_clear_layer` atomikliğini, `docs/CONTRACTS.md` paritesini ve `< 10 µs` sorgu hedefini denetle; `cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo clippy --locked -p ink-eraser --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo test --locked -p ink-eraser; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }` çalıştırıp onayla.
  5. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez TAM OTOMATİK olarak final testleri geçir, `docs/TASKBOARD.md`'de yalnızca `T-011` satırını `Done` yap, yeni `docs/handoff/T-011.md` dosyasına Süleyman'ın ajanı (`@Suleyman-k`) için detaylı devir notu yaz (`SplitStrokeResult` eski `StrokeId` → yeni alt-vuruşlar ve `ClearLayerPayload` API çağrı örneği; Süleyman'ın `T-026` Undo `SplitStrokeByEraser`/`ClearLayer`, `T-033` CRDT tombstone + add ve `T-039` OCR R*-Tree eşleşmesi), `feat/imran-T011-polygon-eraser-rtree` dalına açık dosya listesiyle (`git add <files>`, `git add -A` YASAK) commit/push at ve `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows Doğrulama Komutu:**
```powershell
cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo clippy --locked -p ink-eraser --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked -p ink-eraser; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** Silgi bölünmesi sonucu oluşan `SplitStrokeResult` (eski `StrokeId` → yeni alt-vuruşlar) çıktısı `docs/handoff/` içinde **Süleyman (`@Suleyman-k`)**'ın `T-026` (Undo `SplitStrokeByEraser`) ve `T-033` (CRDT tombstone + add) modülleri için otomatik belgelenir.

---

### `T-012` — Windows Canlı Çizim & A/B Tekrar Oynatma Laboratuvarı (`crates/ink-sandbox/`) [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-007`, `T-011` `main` dalına merge edilmiş olmalı *(erken görsel doğrulama için `T-006`/`T-009`/`T-010` beklenmez; mevcut oldukça opsiyonel katman olarak bağlanır)*.
- **Swarm Kadrosu:** 5 ajan (3 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran / @imran-1453) — Görev `T-012`: Windows Canlı Çizim & A/B Tekrar Oynatma Laboratuvarı (`crates/ink-sandbox/`).
- **Zorunlu Model:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `AGENTS.md` ve `docs/specs/02_brushes_geometry_and_sandbox.md` (`T-012`) oku. `main` dalından `feat/imran-T012-windows-sandbox` dalını aç (`git checkout -b feat/imran-T012-windows-sandbox`). `Cargo.lock` uyumluluğunu `--locked` ile koru.
- **Sıfır Çakışmalı İş Bölümü (5 Ajan — model: `.agents/model-policy.json`):**
  1. `sandbox-shell-canvas` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-sandbox/Cargo.toml` ve `crates/ink-sandbox/src/{main.rs, app.rs, canvas_widget.rs}` dosyalarını yaz. `eframe`/`egui` (`--features gui`) tabanlı Windows 120 FPS canlı tuvalini (fare/Wacom/dokunmatik, fırça seçici, poligon silgi; varsa 0-ms şekil & karala-sil kancaları) kur; varsayılan headless `cargo test --locked --workspace` CI'da kırılmayacak şekilde `gui` özelliğini temiz koru.
  2. `sandbox-overlays-replay` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-sandbox/src/overlays.rs` ve `crates/ink-sandbox/src/replay.rs` dosyalarını yaz. Hata ayıklama katmanları (normaller, fold/trim, `45°` split, RDP kept/dropped, `chunkSize=48` sınırları) ve 240 Hz CSV/JSON A/B tekrar oynatıcı (ham vs. yumuşatılmış vs. RDP + scrub sürgüsü) uygula.
  3. `sandbox-inspector-telemetry` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-sandbox/src/inspector_panel.rs` ve `crates/ink-sandbox/src/telemetry_panel.rs` dosyalarını yaz. Canlı `CleanOptions`/`WidthOptions`/`SimplifyOptions`/`OutlineOptions`/`BrushDescriptor` sürgüleri ve µs/örnek gecikme histogramı + p50/p99 göstergesini uygula.
  4. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): Hem headless workspace derlemesini hem `--features gui` Windows derlemesini, `docs/CONTRACTS.md` uyumunu ve bellek/kare kararlılığını denetle; `cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo clippy --locked --workspace --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo test --locked --workspace; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo check --locked -p ink-sandbox --features gui; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }` çalıştırıp onayla.
  5. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez TAM OTOMATİK olarak final testleri geçir, `docs/TASKBOARD.md`'de yalnızca `T-012` satırını `Done` yap, yeni `docs/handoff/T-012.md` dosyasına Süleyman'ın ajanı (`@Suleyman-k`) için Sprint 3 kilometre taşı devir notu yaz (Süleyman'ın kendi Windows PC'sinde `cargo run --locked -p ink-sandbox --features gui` ile çizim üretip `.lnote` kaydet/aç testlerini nasıl koşturacağı), yalnızca göreve ait açık dosya yollarıyla (`git add <dosyalar>`, `git add -A` YASAK!) `feat/imran-T012-windows-sandbox` dalına commit/push at ve `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!).
```
- **Windows Doğrulama Komutu:**
```powershell
cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo clippy --locked --workspace --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked --workspace; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo run --locked -p ink-sandbox --features gui; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** **BÜYÜK KİLOMETRE TAŞI (Sprint 3 Sonu)!** Artık **Süleyman (`@Suleyman-k`)** da kendi Windows PC'sinde `cargo run -p ink-sandbox --features gui` açarak çizim üretebilir ve `.lnote` kaydet/aç testlerini gerçek çizimle doğrulayabilir.

---

## SPRINT 4 — Sıfır-Kopya C-ABI, Apple Silicon `MTLBuffer` & Metal 3 Shader'ları (`T-013` – `T-016`)

### `T-013` — Sıfır-Kopya `extern "C"` C-ABI (`crates/ink-ffi/`) & `.xcframework` Paketleme [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-006`, `T-007`, `T-011` `main` dalına merge edilmiş olmalı.
- **Swarm Kadrosu:** 5 ajan (3 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran / @imran-1453) — Görev `T-013`: Sıfır-Kopya `extern "C"` C-ABI (`crates/ink-ffi/`) & `.xcframework` Paketleme.
- **Zorunlu Model:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `.agents/rules/architecture.md`, `.agents/rules/ownership.md` (`hot_path.rs` İmran, `cold_path.rs` Süleyman sınırı!), `docs/CONTRACTS.md` ve `docs/specs/03_rust_c_abi_and_metal3_renderer.md` (`T-013`) oku. `main` dalından `feat/imran-T013-c-abi-xcframework` dalını aç (`git checkout -b feat/imran-T013-c-abi-xcframework`). NOT: `max_stroke_points` gibi yeni bir `InkEngineConfigC` sözleşme alanı gerekiyorsa bunu önce izole çift onaylı `contract/T013-stroke-lifecycle` PR'ında aç; `feat/imran-T013-c-abi-xcframework` dalında `crates/ink-contracts/`'a dokunma ve `Cargo.lock` uyumluluğunu `--locked` ile koru!
- **Sıfır Çakışmalı İş Bölümü (5 Ajan — model: `.agents/model-policy.json`):**
  1. `ffi-hotpath-core` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-ffi/src/{hot_path.rs, guard.rs, packing.rs}` dosyalarını yaz (`Cargo.toml`, `lib.rs` ve `cold_path.rs` önceden kabloludur — DOKUNMA!). 240 Hz sıcak yol için tam `extern "C"` köprüsü (ASLA UniFFI/JSON kullanma!): **`ink_stroke_begin` ve `ink_stroke_end` tam vuruş yaşam döngüsü** (aktif vuruş yokken `ink_push_samples` ve `ink_tessellate_*` çağrıları sessiz nokta biriktirmesi yapmak yerine kesinlikle `InkFfiStatus::StrokeNotActive` döner; çok kareli çizimde noktalar kümülatif korunur; `StrokePoint.dt_micros` gerçek zaman farkıyla hesaplanır — `0` sabit yazılmaz, `T-037` ses senkronu için kritik!; `ink_stroke_end` `BufferTooSmall` durumunda güvenli yeniden denemeye izin verir), R*-Tree hidrasyon `ink_page_upsert_stroke`/`ink_page_remove_stroke`, `ink_stroke_export_points` ve `ink_eraser_drain_splits`, tekil sahipli opak `*mut InkEngine` yaşam döngüsü (Swift tekil RAII sahibi `destroy` sonrası işaretçiyi sıfırlar — serbest bırakılmış bellekte magic okuma/UAF YASAK, `NULL` işaretçi güvenle reddedilir ve `ink_engine_destroy(NULL)` güvenli no-op'tur), bit-paketli `(offset << 32) | count` delta dönüşleri ve HER `extern "C"` fonksiyonunda `catch_unwind` + `NULL`/hizalama/kapasite panik-sızdırmaz sınırını uygula.
  2. `ffi-headers-android` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `crates/ink-ffi/build.rs`, `crates/ink-ffi/cbindgen.toml`, `crates/ink-ffi/module.modulemap` ve `crates/ink-ffi/src/android_jni.rs` dosyalarını yaz. `cbindgen` ile C11 `ink_core.h` üretimini, Swift clang `InkCoreFFI` modül tanımını ve `#[cfg(target_os = "android")]` `@CriticalNative` JNI + 16 KB ELF (`cdylib`) hazırlığını tamamla.
  3. `xcframework-scripts` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `scripts/build_xcframework.sh`, `scripts/build_android_so.sh` ve `crates/ink-ffi/tests/hot_path_ffi_tests.rs` dosyalarını yaz. FFI güvenlik testleri (`begin`/`push`/`tessellate`/`end`/`cancel` yaşam döngüsü, aktif vuruşsuz `StrokeNotActive` reddi, çok kareli nokta korunumu + gerçek `dt_micros`, `BufferTooSmall` retry, `NULL` pointer reddi ve `ink_engine_destroy(NULL)` güvenli no-op — serbest bırakılmış handle üzerinde UAF/çift-free çağrısı ASLA yazılmaz, bit-packing) ve `.xcframework` paketleme betiğini hazırla.
  4. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): `unsafe` bloklarını, her `extern "C"` fonksiyonundaki `catch_unwind` değişmezini, `ink_stroke_begin`/`end` + `StrokeNotActive` durum makinesini, `docs/CONTRACTS.md` C-ABI imzalarını ve `ink_core.h` çıktısını denetle; her adımda `$LASTEXITCODE` kontrol ederek `cargo fmt --all -- --check`, `cargo clippy --locked -p ink-ffi --all-targets -- -D warnings`, `cargo test --locked -p ink-ffi` ve `cargo test --locked --release -p ink-ffi` çalıştırıp onayla.
  5. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez TAM OTOMATİK olarak final testleri geçir, `docs/TASKBOARD.md`'de yalnızca `T-013` satırını `Done` yap, yeni `docs/handoff/T-013.md` dosyasına Süleyman'ın ajanı (`@Suleyman-k`) için detaylı devir notu yaz (`InkCore.xcframework` ve `ink_core.h` hazır imzaları, `ink_stroke_begin`/`end` + `dt_micros` garantisi, Süleyman'ın `crates/ink-ffi/src/cold_path.rs` UniFFI modülünü aynı XCFramework'e nasıl bağlayacağı örneği), yalnızca göreve ait açık dosya yollarıyla (`git add <dosyalar>`, `git add -A` YASAK!) `feat/imran-T013-c-abi-xcframework` dalına commit/push at, `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!) ve `.github/workflows/ios-xcframework.yml` (`macos-15`) koşusunu `gh run watch --exit-status` ile doğrula.
```
- **Windows / macOS CI Doğrulama Komutu:**
```powershell
cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo clippy --locked -p ink-ffi --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked -p ink-ffi; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked --release -p ink-ffi; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cbindgen --config crates/ink-ffi/cbindgen.toml --crate ink-ffi --output target/ink_core.h; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
# PR sonrası GitHub Actions kontrolü:
gh run watch --exit-status
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** **KRİTİK!** `InkCore.xcframework` CI üzerinden otomatik üretilmeye başlar; `apple/InkForgeApp` Swift hedefleri artık hem İmran'ın sıcak yolunu hem **Süleyman (`@Suleyman-k`)**'ın soğuk yolunu tek XCFramework üzerinden bağlayabilir.

---

### `T-014` — Apple Silicon Birleşik Bellek Üçlü-Tamponlu `.storageModeShared` `MTLBuffer` Halkası [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-013` `main` dalına merge edilmiş ve `ios-xcframework.yml` yeşil olmalı. *(Bu görevden itibaren Scaleway 1-günlük Mac mini veya ortak Mac mini M1/M2 üzerinden Xcode doğrulaması yapılır.)*
- **Swarm Kadrosu:** 4 ajan (2 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran / @imran-1453) — Görev `T-014`: Apple Silicon Birleşik Bellek Üçlü-Tamponlu `.storageModeShared` `MTLBuffer` Halkası.
- **Zorunlu Model:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `.agents/rules/architecture.md`, `docs/CONTRACTS.md` ve `docs/specs/03_rust_c_abi_and_metal3_renderer.md` (`T-014`) oku. `main` dalından `feat/imran-T014-triple-mtlbuffer` dalını aç (`git checkout -b feat/imran-T014-triple-mtlbuffer`). `Cargo.lock` uyumluluğunu `--locked` ile koru.
- **Sıfır Çakışmalı İş Bölümü (4 Ajan — model: `.agents/model-policy.json`):**
  1. `metal-ring-sync` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/Metal/TripleBufferRing.swift` ve `apple/InkForgeApp/Metal/FrameSynchronizer.swift` dosyalarını yaz. Apple Silicon Unified Memory 3-dilimli `.storageModeShared` `MTLBuffer` halkasını kur; `vbuf.contents()` ham işaretçisini doğrudan `ink_stroke_begin` → `ink_push_samples(...)` + `ink_tessellate_into(...)` / `ink_tessellate_ribbon_into(...)` → `ink_stroke_end` C-ABI çağrılarına geçir (0 `memcpy`, 0 ara dizi, 0 ARC); `DispatchSemaphore(value: 3)` ve `MTLCommandBuffer.addCompletedHandler` ile CPU/GPU veri yarışı korumasını uygula.
  2. `metal-device-msaa` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/Metal/MetalDeviceContext.swift` ve `apple/InkForgeApp/Metal/MemorylessMSAATarget.swift` dosyalarını yaz. Singleton `MTLDevice`/`MTLCommandQueue`/`MTLLibrary`, Apple TBDR GPU memoryless 4x MSAA render pass ve `< 5 ns` FFI + kare senkronizasyon telemetrisini uygula.
  3. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): Swift/C-ABI işaretçi ömrünü, semafor deadlock risklerini, `docs/CONTRACTS.md` yapı hizalamasını ve `ownership.md` sınırlarını denetle; `cargo test --locked --workspace` + Swift sözdizimi/CI kontrollerini doğrula ve onayla.
  4. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez TAM OTOMATİK olarak final kontrolleri çalıştır, `docs/TASKBOARD.md`'de yalnızca `T-014` satırını `Done` yap, yeni `docs/handoff/T-014.md` dosyasına Süleyman'ın ajanı (`@Suleyman-k`) için detaylı devir notu yaz (`apple/InkForgeApp` Metal köprü iskeleti, `MetalDeviceContext` çağrı örneği ve Süleyman'ın `Workspace/` + `PDF/` klasörlerini Xcode projesine bağlama notu), yalnızca göreve ait açık dosya yollarıyla (`git add <dosyalar>`, `git add -A` YASAK!) `feat/imran-T014-triple-mtlbuffer` dalına commit/push at, `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!) ve `gh run watch --exit-status` ile macOS CI'ı doğrula.
```
- **macOS CI / Uzak Mac Doğrulama Komutu:**
```powershell
# Windows'tan PR push -> GitHub macos-15 CI veya Tailscale SSH ile ortak Mac mini:
gh run watch --exit-status
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** `apple/InkForgeApp` proje iskeleti ve Metal köprüsü açılır; **Süleyman (`@Suleyman-k`)** `apple/InkForgeApp/Workspace/` ve `PDF/` klasörlerini aynı Xcode projesi altında bağlamaya başlayabilir.

---

### `T-015` — Metal 3 Shader Paketi (`apple/InkForgeApp/Metal/Shaders.metal`) [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-014` `main` dalına merge edilmiş olmalı.
- **Swarm Kadrosu:** 4 ajan (2 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran / @imran-1453) — Görev `T-015`: Metal 3 Shader Paketi (`apple/InkForgeApp/Metal/Shaders.metal`).
- **Zorunlu Model:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `.agents/rules/architecture.md`, `docs/CONTRACTS.md` ve `docs/specs/03_rust_c_abi_and_metal3_renderer.md` (`T-015`) oku. `main` dalından `feat/imran-T015-metal3-shaders` dalını aç (`git checkout -b feat/imran-T015-metal3-shaders`). `Cargo.lock` uyumluluğunu `--locked` ile koru.
- **Sıfır Çakışmalı İş Bölümü (4 Ajan — model: `.agents/model-policy.json`):**
  1. `metal-shaders-msl` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/Metal/ShaderTypes.h` ve `apple/InkForgeApp/Metal/Shaders.metal` dosyalarını yaz. 4 çekirdek shader boru hattını uygula: (1) `fwidth` analitik anti-aliased değişken genişlikli vektör şerit shader'ı, (2) donanım-instanced (`[[instance_id]]`) `half4` FP16 damga/nokta-sprite shader'ı (fragment UV döndürme), (3) çift-dokulu tek-geçişli Porter-Duff birleştirici (`texBase` + `texActiveStroke`, `is_null_texture` hızlı yolu ile 0 alfa yığılması), (4) geçici tahmin kuyruğu (predicted tail) & lazer izi shader'ı.
  2. `metal-pipeline-cache` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/Metal/PipelineLibrary.swift` dosyasını yaz. `MTLFunctionConstantValues` uzmanlaştırması, `MTLRenderPipelineState` önbelleği ve `ShaderTypes.h` buffer indeks eşleşmesini kur.
  3. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): `ShaderTypes.h` ile `docs/CONTRACTS.md` (`InkVertex` 56 B, `InkRibbonVertex` 24 B, `StampInstance` 32 B) byte offset paritesini, `is_null_texture` korumasını ve MSL derleme uyarısızlığını denetleyip onayla.
  4. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez TAM OTOMATİK olarak final kontrolleri çalıştır, `docs/TASKBOARD.md`'de yalnızca `T-015` satırını `Done` yap, yeni `docs/handoff/T-015.md` dosyasına Süleyman'ın ajanı (`@Suleyman-k`) için detaylı devir notu yaz (4 shader pipeline özeti ve `T-016`/`T-017` hazır durumu), yalnızca göreve ait açık dosya yollarıyla (`git add <dosyalar>`, `git add -A` YASAK!) `feat/imran-T015-metal3-shaders` dalına commit/push at, `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!) ve `gh run watch --exit-status` ile macOS CI MSL derlemesini doğrula.
```
- **macOS CI / Uzak Mac Doğrulama Komutu:**
```powershell
# Uzak Mac mini SSH üzerinde hızlı MSL sözdizimi kontrolü:
# xcrun -sdk iphoneos metal -c apple/InkForgeApp/Metal/Shaders.metal -o /tmp/Shaders.air
gh run watch --exit-status
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** Süleyman'ı bloklamaz (içsel Metal render hattı); `T-016` ve `T-017` için temel hazırdır.

---

### `T-016` — 0-CPU OKLab/HSV Akıllı Gece Modu & Prosedürel Kağıt Metal Shader'ı [Faz 2 · Pro v1.0]

- **Bağımlılık Kontrolü:** `T-015` `main` dalına merge edilmiş olmalı; **Dev B (Süleyman)**'in `T-028` prosedürel şablon parametre sözleşmesi okunmuş olmalı.
- **Swarm Kadrosu:** 4 ajan (2 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran) — Görev `T-016`: 0-CPU OKLab/HSV Akıllı Gece Modu & Prosedürel Kağıt Metal Shader'ı.
- **Zorunlu Model:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md`, `docs/specs/03_rust_c_abi_and_metal3_renderer.md` (`T-016`) ve Süleyman'ın `T-028` prosedürel kağıt parametre tanımlarını oku. `main` dalından `feat/imran-T016` dalını aç (`git checkout -b feat/imran-T016`).
- **Sıfır Çakışmalı İş Bölümü (4 Ajan — model: `.agents/model-policy.json`):**
  1. `darkmode-paper-msl` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/Metal/DarkModePaperShaders.metal` dosyasını yaz. 0-CPU OKLab/HSV ton-koruyucu Akıllı Gece Modu shader'ı (kağıdı/siyah mürekkebi terslerken kırmızı/mavi/yeşil vurguları korur), prosedürel vektör kağıt şablon shader'ı (ızgara, nokta, çizgili, Cornell, müzik portesi, izometrik — her zoom'da 0 bulanıklık) ve `AllBlack` GPU compute kernel'ini uygula.
  2. `darkmode-paper-swift` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/Metal/{SmartDarkModeController.swift, ProceduralPaperConfig.swift, BlackFrameGuard.swift}` dosyalarını yaz. `PaperTemplateUniforms` yapısını Süleyman'ın `T-028` şablon sözleşmesiyle eşle, PDF/mürekkep muafiyet bayraklarını ve `isBitmapAllBlack` siyah-kare güvenlik korumasını kur.
  3. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): OKLab renk tersleme referans değerlerini, `PaperTemplateUniforms` 16-byte Metal hizalamasını ve `docs/CONTRACTS.md` paritesini denetle; testleri ve macOS CI uyumluluğunu onaylayıp bildir.
  4. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez TAM OTOMATİK olarak final kontrolleri çalıştır, `docs/TASKBOARD.md`'de `T-016` satırını `Done` yap, yeni `docs/handoff/T-016.md` dosyasına Süleyman'ın ajanı (`@Suleyman-k`) için detaylı devir notu yaz (Süleyman'ın `T-028` prosedürel şablon parametreleriyle `PaperTemplateUniforms` birebir eşleşmesi ve 120 Hz GPU çizim çağrı örneği), `feat/imran-T016` dalına açık dosya listesiyle (`git add <files>`, `git add -A` YASAK!) commit/push at, `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!) ve `gh run watch --exit-status` ile doğrula.
```
- **macOS CI / Uzak Mac Doğrulama Komutu:**
```powershell
gh run watch --exit-status
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** **Süleyman (`@Suleyman-k`)**'ın `T-028` prosedürel şablon parametreleri artık doğrudan GPU'da 120 Hz çizilebilir; uniform struct eşleşmesi `docs/handoff/` içinde otomatik teyit edilir.

---

## SPRINT 5 — Tembel GPU Tuvali, Bellek Zırhı & 1-Kare Dokunma Hattı (`T-017` – `T-020`)

### `T-017` — Tembel `MetalCanvasView`, Çift Katmanlı Karo & `VectorTemporaryLayer` [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-015` `main` dalına merge edilmiş olmalı *(Faz 1 MVP doğrudan `T-015` üzerinde başlar; Faz 2 `T-016` OKLab Gece Modu & Prosedürel Kağıt shader'ı `T-017` Z-yığınına sonradan takılır)*.
- **Swarm Kadrosu:** 5 ajan (3 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran / @imran-1453) — Görev `T-017`: Tembel `MetalCanvasView`, Çift Katmanlı Karo & `VectorTemporaryLayer`.
- **Zorunlu Model:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `.agents/rules/architecture.md`, `docs/CONTRACTS.md` ve `docs/specs/03_rust_c_abi_and_metal3_renderer.md` (`T-017`) oku. `main` dalından `feat/imran-T017-lazy-metal-canvas` dalını aç (`git checkout -b feat/imran-T017-lazy-metal-canvas`). `Cargo.lock` uyumluluğunu `--locked` ile koru.
- **Sıfır Çakışmalı İş Bölümü (5 Ajan — model: `.agents/model-policy.json`):**
  1. `lazy-metal-canvas` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/Canvas/LazyMetalCanvasView.swift` ve `apple/InkForgeApp/Canvas/PageCanvasView.swift` dosyalarını yaz. Metal dokularını YALNIZCA aktif/dokulu mürekkebi olan görünür sayfalarda ayır; ekran dışına çıkan sayfaları tahliye ederek sayfa başına 20–45 MB VRAM kurtar; sayfa Z-yığınını (`PDF + Paper + Tiled + LazyMetal + Temp + Live`) koordine et.
  2. `tiled-vector-bridge` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/Canvas/ZeroFadeTiledLayer.swift` ve `apple/InkForgeApp/Canvas/VectorTemporaryLayer.swift` dosyalarını yaz. Ayrı opak vs. fosforlu karo katmanları (`fadeDuration = 0.0 s`) ve zoom/pan sırasında beyaz parlamayı yok eden `VectorTemporaryLayer` (`16.384 px` / `100 MP` sert güvenlik tavanı) uygula.
  3. `snapshot-target` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/Canvas/SnapshotTarget.swift` dosyasını yaz. Süleyman'ın `T-032` bantlı JPEG/PNG ve PDF export modülü için ekran-dışı yüksek çözünürlüklü Metal/CG şerit okuma hedefini uygula.
  4. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): VRAM tahliye yaşam döngüsünü, `16.384 px / 100 MP` korumasını, ana-thread UI güvenliğini ve `docs/CONTRACTS.md` uyumunu denetle; testleri ve CI geçerliliğini onayla.
  5. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez TAM OTOMATİK olarak final kontrolleri çalıştır, `docs/TASKBOARD.md`'de yalnızca `T-017` satırını `Done` yap, yeni `docs/handoff/T-017.md` dosyasına Süleyman'ın ajanı (`@Suleyman-k`) için detaylı devir notu yaz (`SnapshotTarget` tam protokol/metot imzası ve Süleyman'ın `T-032` bantlı dışa aktarım çağrı örneği), yalnızca göreve ait açık dosya yollarıyla (`git add <dosyalar>`, `git add -A` YASAK!) `feat/imran-T017-lazy-metal-canvas` dalına commit/push at, `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!) ve `gh run watch --exit-status` ile doğrula.
```
- **macOS CI / Uzak Mac Doğrulama Komutu:**
```powershell
gh run watch --exit-status
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** `SnapshotTarget` hazır olunca **Süleyman (`@Suleyman-k`)**'ın `T-032` bantlı JPEG/PNG ve PDF export modülü yüksek çözünürlüklü tuval şeritlerini doğrudan bu arayüzden okuyabilir (`docs/handoff/` içinde tam imza otomatik paylaşılır).

---

### `T-018` — Deterministik Bellek Zırhı, `Watchdog 0.4s`, `MainThreadTripwire` & Android GLES3 Paritesi [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-017` `main` dalına merge edilmiş olmalı.
- **Swarm Kadrosu:** 5 ajan (3 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran / @imran-1453) — Görev `T-018`: Deterministik Bellek Zırhı, `Watchdog 0.4s`, `MainThreadTripwire` & Android GLES3 Paritesi.
- **Zorunlu Model:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `.agents/rules/architecture.md`, `.agents/rules/ownership.md`, `docs/CONTRACTS.md` ve `docs/specs/03_rust_c_abi_and_metal3_renderer.md` (`T-018`) oku. `main` dalından `feat/imran-T018-memory-watchdog` dalını aç (`git checkout -b feat/imran-T018-memory-watchdog`). `Cargo.lock` uyumluluğunu `--locked` ile koru.
- **Sıfır Çakışmalı İş Bölümü (5 Ajan — model: `.agents/model-policy.json`):**
  1. `memory-budget-armor` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/Metal/MemoryBudgetGuard.swift` dosyasını yaz (`com.apple.developer.kernel.increased-memory-limit` Day-0 `apple/InkForgeApp/InkForgeApp.entitlements` içinde zaten tanımlıdır!). `os_proc_available_memory() / 4` dinamik bitmap tavanı, 3 kademeli tahliye ve `MemoryBudgetProvider` protokolünü uygula.
  2. `watchdog-tripwire-hud` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/Metal/{MainThreadWatchdog.swift, MainThreadTripwire.swift, TelemetryHUD.swift}` dosyalarını yaz. `0.4 s` ana-thread donma dedektörü + MetricKit toplayıcı, `#if DEBUG` off-main `CALayer`/`UIView` yakalayıcı ve `RenderCensus`/`MemoryCensus` canlı telemetri HUD'unu uygula.
  3. `render-backend-parity` (ÖN-KOŞUL İZOLE `contract/T018-render-backend` PR'ı!): `CanvasRenderBackend` parite trait'i `crates/ink-contracts/` altında olduğu için önce ayrı, küçük `contract/T018-render-backend` dalında (`@Suleyman-k` + `@imran-1453` çift onayıyla!) `crates/ink-contracts/src/render_backend.rs` eklenir; bu `feat/imran-T018-memory-watchdog` dalında yalnızca `apple/InkForgeApp/Metal/` içindeki Metal 3 uyarlaması yapılır.
  4. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): Bellek tahliye eşiklerini, `#if DEBUG` üretim güvenliğini, `docs/CONTRACTS.md` paritesini ve Rust derlemesini denetle; `cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo clippy --locked --workspace --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; cargo test --locked --workspace; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }` çalıştırıp onayla.
  5. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez TAM OTOMATİK olarak final testleri geçir, `docs/TASKBOARD.md`'de yalnızca `T-018` satırını `Done` yap, yeni `docs/handoff/T-018.md` dosyasına Süleyman'ın ajanı (`@Suleyman-k`) için detaylı devir notu yaz (`MemoryBudgetProvider` protokolü çağrı örneği — Süleyman'ın `T-029` `PdfImageShrinker` ve `T-032` Bantlı Export servisleri için + `crates/ink-contracts/src/render_backend.rs` çift onay talebi), yalnızca göreve ait açık dosya yollarıyla (`git add <dosyalar>`, `git add -A` YASAK!) `feat/imran-T018-memory-watchdog` dalına commit/push at, `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!) ve `gh run watch --exit-status` ile doğrula.
```
- **macOS CI / Uzak Mac Doğrulama Komutu:**
```powershell
cargo test --locked --workspace; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
gh run watch --exit-status; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** `avail/4` bellek bütçesi bilgisi `MemoryBudgetProvider` protokolüyle **Süleyman (`@Suleyman-k`)**'ın `T-029` (`PdfImageShrinker`) ve `T-032` (Bantlı Export) servislerine açılır.

---

### `T-019` — Doğrudan `UIResponder` `InkTouchView` & iOS 18+ `UIUpdateLink` 1-Kare Düşük Gecikme Hattı [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-014` ve `T-017` `main` dalına merge edilmiş olmalı.
- **Swarm Kadrosu:** 4 ajan (2 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran / @imran-1453) — Görev `T-019`: Doğrudan `UIResponder` `InkTouchView` & iOS 18+ `UIUpdateLink` 1-Kare Düşük Gecikme Hattı.
- **Zorunlu Model:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `.agents/rules/architecture.md` (`<= 8.33 ms` 1-kare ProMotion bütçesi!), `docs/CONTRACTS.md` (`RawTouchSample`, `EraserPreferences`, `AUTO_DESELECT_HINT` bit 12), `docs/specs/09_ui_ux_design_system.md` ve `docs/specs/04_ipad_touch_ui_and_multiwindow.md` (`T-019`) oku. `main` dalından `feat/imran-T019-ink-touch-updatelink` dalını aç (`git checkout -b feat/imran-T019-ink-touch-updatelink`). `Cargo.lock` uyumluluğunu `--locked` ile koru.
- **Sıfır Çakışmalı İş Bölümü (4 Ajan — model: `.agents/model-policy.json`):**
  1. `touch-responder-packer` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/Input/InkTouchView.swift` ve `apple/InkForgeApp/Input/TouchSamplePacker.swift` dosyalarını yaz (`CADisableMinimumFrameDurationOnPhone = true` Day-0 `apple/InkForgeApp/Info.plist` içinde zaten tanımlıdır!). `UIGestureRecognizer` gecikmesini tamamen atlayan doğrudan `UIResponder` yakalayıcı, 240 Hz `coalescedTouches` toplu `RawTouchSample` (48 B) yığın FFI aktarımı, yalnızca geçici katmana çizilip ASLA belgeye kaydedilmeyen `predictedTouches`, `touchesEstimatedPropertiesUpdated` (`estimationUpdateIndex`) → Rust `update_force()`, **yüzer araç çubuğu / `CustomPenCase` / açık popup dokunma izolasyonu** (HUD temasları tuvale sızmaz) ve **`EraserPreferences` uzun-basma / basınçlı geçici silgi + `AUTO_DESELECT_HINT` tek-vuruş sonrası otomatik kaleme dönüş kancasını** uygula.
  2. `frame-driver-telemetry` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/Input/LowLatencyFrameDriver.swift` ve `apple/InkForgeApp/Input/LatencyTelemetryTracker.swift` dosyalarını yaz. `if #available(iOS 18.0, *)` ile `UIUpdateLink` (`wantsLowLatencyEventDispatch = true`, `wantsImmediatePresentation = true`, `CAFrameRateRange(80..120)`), iPadOS 17 için `CADisplayLink` geriye dönük yedeği ve sample-to-glass p50/p90/p99/`lateFrames` telemetrisini uygula.
  3. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): `predictedTouches` kalıcılık yasağını, 48 B `RawTouchSample` paketleme doğruluğunu, HUD dokunma izolasyonunu, geçici uzun-basma silgi + `AUTO_DESELECT_HINT` geçişini, iOS 17/18 uyumluluğunu ve `docs/CONTRACTS.md` paritesini denetleyip onayla.
  4. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez TAM OTOMATİK olarak final kontrolleri çalıştır, `docs/TASKBOARD.md`'de yalnızca `T-019` satırını `Done` yap, yeni `docs/handoff/T-019.md` dosyasına Süleyman'ın ajanı (`@Suleyman-k`) için ilk 120 Hz iPad çizim kilometre taşı devir notu yaz (değişen dosyalar, `InkTouchView` delege çağrı örneği, TestFlight/gecikme ölçüm alanı ve sıradaki `T-020`), `feat/imran-T019-ink-touch-updatelink` dalına açık dosya listesiyle (`git add <files>`, `git add -A` YASAK) commit/push at, `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!) ve `gh run watch --exit-status` ile doğrula.
```
- **macOS CI / Fiziksel iPad Doğrulama:**
```powershell
gh run watch --exit-status
# Ortak Mac mini + USB iPad: Xcode Metal System Trace + 240 fps ağır çekim doğrulaması (<= 8.33 ms)
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** **İLK GERÇEK 120 Hz iPad ÇİZİMİ!** `docs/handoff/` içine TestFlight sürüm numarası ve gerçek iPad gecikme ölçüm sonucu otomatik kaydedilir.

---

### `T-020` — `PalmRejectionEngine`, Apple Pencil Pro, Çift Araç Çubuğu (`Float`/`TopSticky`), Çoklu `CustomPenCase`, 10 Araç Popup'ı & Renk/Damlalık Sistemi [Faz 1 · MVP]

- **Bağımlılık Kontrolü:** `T-019` `main` dalına merge edilmiş olmalı.
- **Swarm Kadrosu:** 6 ajan (4 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran / @imran-1453) — Görev `T-020`: `PalmRejectionEngine`, Apple Pencil Pro, Çift Araç Çubuğu (`Float`/`TopSticky`), Çoklu `CustomPenCase`, 10 Yerinde Araç Popup'ı & Renk/Damlalık Sistemi.
- **Zorunlu Model:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` (`BrushConfigC::flags` bit 3..12 + Bölüm 8 `ToolbarLayoutConfig`, `CustomPenCaseConfig`, `PenSlotConfig`, `EraserPreferences`, `ToolPaletteLibrary`, `LassoFilterMask`, `UiPreferencesApi`), `docs/specs/09_ui_ux_design_system.md` (1:1 pt HIG, `>= 44×44 pt` hit alanları, Dynamic Type, `#047AFF` Liquid Glass token'ları, %100 temiz-oda Swift isimlendirme!) ve `docs/specs/04_ipad_touch_ui_and_multiwindow.md` (`T-020`) oku. `main` dalından `feat/imran-T020-palm-pencil-toolbar` dalını aç (`git checkout -b feat/imran-T020-palm-pencil-toolbar`). `Cargo.lock` uyumluluğunu `--locked` ile koru.
- **Sıfır Çakışmalı İş Bölümü (6 Ajan — model: `.agents/model-policy.json`):**
  1. `palm-undo-ruler` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/Input/{PalmRejectionEngine.swift, MultiFingerUndoGestures.swift, DevicePpi.swift, PhysicalRulerView.swift}` dosyalarını yaz. `62/72/82 pt` `majorRadius` eşikleri, otomatik `isPencilSeen` parmak kilidi, 2-parmak Undo / 3-parmak Redo (`TouchType` + `majorRadius` korumalı), M4 iPad Pro dahil `hw.machine` → PPI tablosuyla 1:1 cm/inç cetvel ve `STRAIGHT_SNAP` kenar yapışmasını uygula.
  2. `pencil-pro-arc` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/Input/{PencilProCoordinator.swift, ArcMenuView.swift, HoverPreviewView.swift}` dosyalarını yaz. `UIPencilInteractionDelegate` (Double-Tap silgi/son-araç + **Apple Pencil Pro Squeeze** → kalem ucunda açılan `safeAreaInsets` sınırlı radyal **`ArcMenuView`**: favori `PenSlotConfig` slotları + 3 kalınlık + 5 renk + silgi + geri al, her öğede `>= 44×44 pt` dokunma alanı), **Hover** (`UIHoverGestureRecognizer` canlı uç/eğim önizlemesi) ve **`rollAngle`** canlı fıçı dönüşü aktarımını uygula.
  3. `toolbar-pencase-hud` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/HUD/{ThemeTokens.swift, EditorToolbarHostView.swift, FloatingToolBarView.swift, StickyTopFunctionBar.swift, ToolbarCustomizationSheet.swift, CustomPenCaseView.swift, PenBarrelView.swift, QuickStripViews.swift, AddToolSheet.swift}` dosyalarını yaz. **Çift Araç Çubuğu (`Float` vs `TopSticky`, `ToolbarLayoutConfig`):** 1-tık geçiş, kenara yapışan sürüklenebilir Floating Pen Box (`~54 pt` balon daraltma + isteğe bağlı açılır/kapanır 3 kalınlık + 5 renk mini uzantısı), TopSticky Left/Right özelleştirilebilir bloklar (sürükle-sırala, gizle/taşma, solak yer değişimi, sıfırla) + bağlamsal `QuickThicknessStrip` (3 daire + çizgi stili) & dinamik kaydırılabilir `QuickColorStrip` (`+` ekle / sürükle-sırala / düzenle-sil). **Çoklu `CustomPenCase` & 5-Katmanlı `PenBarrelView`:** `AddToolSheet` (`Brush Types`/`Current`/`Other Tools`) ile aynı türden çoklu kalem slotu ekleme, sürükle-sırala, min-1-kalem & max-slot korumaları, taşınabilir/kaldırılabilir Silgi slotu dahil 5 katmanlı prosedürel gövde (`nib`, `collar/eraser badge`, `ink color band`, `shaded barrel`, `pattern badge`).
  4. `tool-popups-colors` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/HUD/{ToolPopoverShell.swift, ToolPopupContents.swift, BrushPreviewCanvas.swift, ToolAdvancedSettingsView.swift, ColorPickerSheet.swift, PaletteManagerView.swift, PixelEyedropperOverlay.swift}` dosyalarını yaz. **Yerinde `~300 pt` 10 Araç Popup'ı:** Tek kart kabuğu (`Reset | Title | Advanced`), dikey kapsül sürgüler + `±` (`>= 44×44 pt` hit slop), canlı `BrushPreviewCanvas`, yerinde `Advanced` (tüm kalemlere uygulanan küresel `Stability` + `Streamline` + 5 kaligrafi his ön ayarı) & `Palettes` geçişi (Dolma `10..3000` + bipolar `-100..+100` uç, Tükenmez `Solid/Dotted/Dashed`, Kurşun, Fosforlu `Draw in Straight Line` + 4 blend, Bant `Freehand/Line/Rect` + `All Hidden/All Display`, Teknik 5 desen + 2 dinamik sürgü + `Horizontal Lock`, Kaligrafi/Suluboya, Lazer `Dot/Tail` `0.5s–5.0s`, Silgi 3 mod + 4 anahtar + `Clear Current Layer`, Kement `Freehand/Boxed` + 5 `LassoFilterMask`). **Araç Bazlı İzole Paletler (`ToolPaletteLibrary`) & Damlalık:** Sayfalı Kartela ↔ HSV Karesi + 360° Hue + `#HEX` + Undo, tam ekran büyüteçli `PixelEyedropperOverlay` ve adlandırılmış palet içe/dışa aktarımı.
  5. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): %100 temiz-oda Swift isimlendirmesini (sıfır üçüncü parti paket / Android XML/Java adı!), `1:1 pt` düzeni (sıfır `0.84×` küçültme!), tüm düğme ve renk/kalınlık noktalarında **`>= 44×44 pt`** HIG dokunma hedeflerini, Dynamic Type + Liquid Glass `#047AFF` token'larını, `ToolbarLayoutConfig`/`CustomPenCaseConfig`/`PenSlotConfig`/`EraserPreferences`/`ToolPaletteLibrary`/`LassoFilterMask` sözleşme paritesini, 4-kanallı silgiyi, 5-katmanlı `PenBarrelView`'i ve 10 tool popup'ını denetleyip onayla.
  6. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez TAM OTOMATİK olarak final kontrolleri çalıştır, `docs/TASKBOARD.md`'de yalnızca `T-020` satırını `Done` yap, yeni `docs/handoff/T-020.md` dosyasına Süleyman'ın ajanı (`@Suleyman-k`) için detaylı devir notu yaz (2/3 parmak Undo/Redo tetikleyicilerinin `T-026` komut yığını delegesine bağlantısı, `ArcMenuView` araç aksiyonları, Dev B'nin `UiPreferencesApi` Cold-Path eşlemesi için `ToolbarLayoutConfig`/`CustomPenCaseConfig`/`EraserPreferences`/`ToolPaletteLibrary` örnekleri), `feat/imran-T020-palm-pencil-toolbar` dalına açık dosya listesiyle (`git add <files>`, `git add -A` YASAK) commit/push at, `gh pr create` ile PR'ı insan onayına aç (asla otomatik merge etme!) ve `gh run watch --exit-status` ile doğrula.
```
- **macOS CI / Uzak Mac Doğrulama Komutu:**
```powershell
gh run watch --exit-status
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** İki/üç parmak Undo/Redo tetikleyicileri **Süleyman (`@Suleyman-k`)**'ın `T-026` komut yığını delegesine bağlanır; protokol çağrı örneği `docs/handoff/` içine otomatik yazılır.

---

## SPRINT 6 — Görünüm Modları, Çoklu Katman & Çoklu Pencere Deneyimi (`T-021` – `T-023`)

### `T-021` — 4 Görünüm/Kaydırma Modu, Sonsuz Tuval (`SketchLocator`), Okuma Modu, 1-Tık Görünüm & Göz Koruma Popover'ı, `ExtendPage` & `ZoomLock` [Faz 2 · Pro v1.0]

- **Bağımlılık Kontrolü:** `T-017`, `T-019` ve **Dev B (Süleyman)**'in `T-024` (`.lnote` sayfa modeli) `main` dalına merge edilmiş olmalı.
- **Swarm Kadrosu:** 5 ajan (3 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran) — Görev `T-021`: 4 Görünüm/Kaydırma Modu, Sonsuz Tuval (`SketchLocator`), Okuma/Odak Modu, 1-Tık Birleşik Görünüm & Göz Koruma Popover'ı, Sayfa Kenar Genişletme & Zoom Kilidi.
- **Zorunlu Model:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` (Bölüm 8 `AppearanceEyeCareConfig`), `docs/specs/09_ui_ux_design_system.md` (`>= 44×44 pt` HIG hedefleri!) ve `docs/specs/04_ipad_touch_ui_and_multiwindow.md` (`T-021`) oku. `main` dalından `feat/imran-T021` dalını aç (`git checkout -b feat/imran-T021`).
- **Sıfır Çakışmalı İş Bölümü (5 Ajan — model: `.agents/model-policy.json`):**
  1. `camera-appearance-hud` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/Canvas/{ViewportCamera2D.swift, PageLayoutEngine.swift}` ve `apple/InkForgeApp/HUD/{ZoomLockView.swift, PageIndicatorView.swift, ReadingFocusController.swift, AppearanceEyeCarePopover.swift}` dosyalarını yaz. Tekil Metal bağlamı üzerinde 4 görünüm/kaydırma modu yerleşimini, `ZoomLock` + ön ayarlarını (`%100`, `Fit Width`, `Fit Page`), `PageIndicatorView` (`< 3/24 >` + PDF bağlantı geri dönüş hapı), **Okuma/Odak Modunu** (tüm araç çubuklarını gizleyip üstte `>= 44 pt` hit hedefli `"Okuma Modundan Çık"` hapını bırakır) ve **1-Tık Birleşik Görünüm & Göz Koruma Popover'ını** (`AppearanceEyeCareConfig`: `System/Light/Dark` + bağımsız `Smart Dark Paper` `T-016` OKLab ters çevirme + sürekli Kağıt Sıcaklığı Sürgüsü `Pure White #FFFFFF ↔ Warm Cream #FFFEEA` + `Export with Original Light Paper`) uygula.
  2. `infinite-extend-canvas` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/Canvas/{InfiniteCanvasTileGrid.swift, ExtendPageEditorView.swift}` ve `apple/InkForgeApp/HUD/SketchLocatorPopover.swift` dosyalarını yaz. Sonsuz tuval sanal karo koordinatörü (orijin sıfırlama + bölge indeksi), **`SketchLocatorPopover`** (`Latest / Earliest / Previous / Next Region`) ve tahribatsız Sayfa Kenar Genişletme (`ExtendPage`: PDF'leri bozmadan etrafına ek not boşluğu, `pageInsets`) uygula.
  3. `pull-add-leaf3d` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/Canvas/PullToAddPageIndicator.swift` ve `apple/InkForgeApp/Canvas/NoteBookLeaf3DPass.swift` dosyalarını yaz. Yaylı overscroll Pull-to-Add-Page (dikey & yatay) göstergesi ve opsiyonel 3B sayfa çevirme Metal geçişini uygula.
  4. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): 4 mod arası geçişte koordinat tutarlılığını, `ExtendPage` PDF koordinat ofsetini, `AppearanceEyeCareConfig` ↔ `T-016` shader bağlantısını, Reading Mode `"Okuma Modundan Çık"` `>= 44 pt` dokunma alanını, `SketchLocatorPopover` ve `ZoomLock` davranışını denetleyip onayla.
  5. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez TAM OTOMATİK olarak final kontrolleri çalıştır, `docs/TASKBOARD.md`'de `T-021` satırını `Done` yap, yeni `docs/handoff/T-021.md` dosyasına Süleyman'ın ajanı (`@Suleyman-k`) için detaylı devir notu yaz (`pageInsets` ve sonsuz tuval karo sınırlarının Süleyman'ın `T-024` `basenote.json`/`.lpage` metadata alanlarıyla eşleşmesi + `AppearanceEyeCareConfig.exportWithOriginalLightPaper` bilgisinin `T-032` PDF export akışına iletilmesi), `feat/imran-T021` dalına açık dosya listesiyle (`git add <files>`, `git add -A` YASAK) commit/push at, `gh pr create` ile PR aç ve `gh run watch --exit-status` ile doğrula.
```
- **macOS CI / Uzak Mac Doğrulama Komutu:**
```powershell
gh run watch --exit-status
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** Sayfa marjı genişletme (`pageInsets`) ve sonsuz tuval karo sınırları **Süleyman (`@Suleyman-k`)**'ın `T-024` `basenote.json` / `.lpage` metadata alanlarıyla otomatik hizalanır.

---

### `T-022` — Çoklu Katman Birleştirici, Geri Alınabilir `Clear Current Layer` & Hızlı Görünürlük Filtresi [Faz 2 · Pro v1.0]

- **Bağımlılık Kontrolü:** `T-017` ve **Dev B (Süleyman)**'in `T-026` (Undo/Redo `AddLayer`/`MergeLayers`) `main` dalına merge edilmiş olmalı.
- **Swarm Kadrosu:** 4 ajan (2 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran) — Görev `T-022`: Çoklu Katman Birleştirici, Geri Alınabilir `Clear Current Layer` & Katman Yönetimi UI.
- **Zorunlu Model:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md`, `docs/specs/09_ui_ux_design_system.md` (`>= 44×44 pt` HIG hedefleri!) ve `docs/specs/04_ipad_touch_ui_and_multiwindow.md` (`T-022`) oku. `main` dalından `feat/imran-T022` dalını aç (`git checkout -b feat/imran-T022`).
- **Sıfır Çakışmalı İş Bölümü (4 Ajan — model: `.agents/model-policy.json`):**
  1. `layer-stack-compositor` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/Canvas/LayerStackManager.swift` ve `apple/InkForgeApp/Canvas/PingPongLayerCompositor.swift` dosyalarını yaz. Sayfa başı çoklu katman yığını (PDF alt katmanı + kullanıcı mürekkep katmanları), 2 ping-pong `MTLTexture` ile sınırsız görünür katman GPU birleştiricisi, gizli katman VRAM tahliyesi, Z-sırası koruyucu `MergeDown` ve **Silgi popup'ındaki "Aktif Katmanı Temizle" (`ClearCurrentLayer`, `T-011` `prepare_clear_layer` kancalı) dahil 12 Undo/Redo komutu** yönetimini uygula.
  2. `layer-panel-thumbs` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/Canvas/LayerThumbnailGenerator.swift` ve `apple/InkForgeApp/HUD/{LayerPanelView.swift, LayerVisibilityFilterPopover.swift}` dosyalarını yaz. SwiftUI katman yönetimi arayüzü (ekle, sürükle-sırala, yeniden adlandır, görünürlük aç/kapa, opaklık kaydırıcısı, kilitle, alta birleştir/merge-down, çoğalt/duplicate, `Clear Current Layer` onay diyaloğu), tek-tık `LayerVisibilityFilterPopover` (`"Tümünü Geri Yükle"`) ve 60×60 pt @2x (120×120 px) asenkron katman önizleme üreticisini uygula.
  3. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): `ClearCurrentLayer` dahil 12 Undo/Redo katman komutunun geri alma/ileri alma tutarlılığını, aktif katman silme/kilitleme korumasını, gizli katman VRAM boşaltmasını, `>= 44×44 pt` dokunma hedeflerini ve `docs/CONTRACTS.md` uyumunu denetleyip onayla.
  4. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez TAM OTOMATİK olarak final kontrolleri çalıştır, `docs/TASKBOARD.md`'de `T-022` satırını `Done` yap, yeni `docs/handoff/T-022.md` dosyasına Süleyman'ın ajanı (`@Suleyman-k`) için detaylı devir notu yaz (katman birleştirme/temizleme/sıralama olaylarının Süleyman'ın `T-033` CRDT katman kimlikleriyle uyum teyidi ve `LayerStackManager` çağrı örneği), `feat/imran-T022` dalına açık dosya listesiyle (`git add <files>`, `git add -A` YASAK) commit/push at, `gh pr create` ile PR aç ve `gh run watch --exit-status` ile doğrula.
```
- **macOS CI / Uzak Mac Doğrulama Komutu:**
```powershell
gh run watch --exit-status
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** Katman birleştirme ve sıralama olaylarının **Süleyman (`@Suleyman-k`)**'ın `T-033` CRDT katman kimlikleriyle uyumu `docs/handoff/` içinde otomatik teyit edilir.

---

### `T-023` — 4-Yönlü Bölünmüş Ekran, Multi-Window, 4-Sekmeli Yan Panel, Kenara Katlanan PiP/Zamanlayıcı & 5+`•••` Kement Çubuğu [Faz 2 · Pro v1.0]

- **Bağımlılık Kontrolü:** `T-021`, `T-022` ve **Dev B (Süleyman)**'in `T-027` Çalışma Alanı (Workspace) `main` dalına merge edilmiş olmalı.
- **Swarm Kadrosu:** 5 ajan (3 paralel uygulama + `code-verifier` + `handoff-releaser`) — Model: `.agents/model-policy.json` (`default_swarm_model`).
- **Kopyala-Yapıştır `/swarm` Başlangıç Promptu:**
```text
/swarm Dev A (İmran) — Görev `T-023`: 4-Yönlü Uygulama İçi Bölünmüş Ekran, iPadOS Çoklu Pencere, 4-Sekmeli Yan Panel, Kenara Katlanan PiP/Tarayıcı/Zamanlayıcı & 5+••• Kement Çubuğu.
- **Zorunlu Model:** Başlatılan HER alt ajanın modeli `.agents/model-policy.json` (`default_swarm_model`) politikasından okunsun.
- **Koordinatör Hazırlık:** `.agents/skills/swarm-task-execution/SKILL.md`, `docs/CONTRACTS.md` (Bölüm 8 `LassoFilterMask`), `docs/specs/09_ui_ux_design_system.md` (1:1 pt, `>= 44×44 pt` HIG hit alanları, Liquid Glass!) ve `docs/specs/04_ipad_touch_ui_and_multiwindow.md` (`T-023`) oku. `main` dalından `feat/imran-T023` dalını aç (`git checkout -b feat/imran-T023`).
- **Sıfır Çakışmalı İş Bölümü (5 Ajan — model: `.agents/model-policy.json`):**
  1. `split-tabs-sidebar` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/Canvas/{SplitWorkspaceView.swift, DocumentSessionRegistry.swift}` ve `apple/InkForgeApp/HUD/{DocumentTabBarView.swift, DocumentNavigationSidebar.swift}` dosyalarını yaz (`UIApplicationSupportsMultipleScenes = true` Day-0 `Info.plist` içinde, kök sahne bağlantısı ise çift onaylı ortak `InkForgeApp.swift` içinde tanımlıdır). 4-yönlü yatay/dikey bölünmüş ekran (aynı belgeyi 2 bölmede açan "Reading in Duplicate" + ilk temasta tüketilmeden otomatik kalem odağı + referans sayımlı paylaşımlı `DocumentSession`), 36 pt çoklu sekme çubuğu (kilit rozeti, `Close` / `Split Right` / `Split Bottom` / `Duplicate View` / `Move to` / `Close Other Tabs`), Stage Manager multi-window ve **yeniden boyutlandırılabilir 4-sekmeli Sol/Sağ Yan Paneli** (`Thumbnails` toplu işlem, `Outline` ağaç + sayfaya göre sırala, `Bookmarks` canlı arama, `Notes Filter` + Sol/Sağ konum seçici) uygula.
  2. `floating-study-pip` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/Canvas/{FloatingStudyBrowserView.swift, FloatingStudyVideoView.swift, YouTubeStudyBridge.html}` ve `apple/InkForgeApp/HUD/FloatingStudyTimerPill.swift` dosyalarını yaz. Sürüklenebilir/ekran kenarına katlanabilir (**`~20×80 pt` Edge-Tuck kulakçığı**) Yüzen Çalışma Tarayıcısı (`WKWebView` + kapatınca bellek tahliyesi), Yüzen Video/YouTube IFrame PiP oynatıcısı (8 hız `0.5x..3.0x`, **1-tık zaman damgalı video karesini tuvale yakalama `CaptureFrameWithTimestamp`**) ve **`44 pt` Yüzen Zamanlayıcı/Kronometre Hapını** (`Timer`/`Stopwatch` + `T-042` Pomodoro kancası) uygula.
  3. `lasso-floating-bar` (Skill: `.agents/skills/test-driven-development/SKILL.md`, hata durumunda `.agents/skills/systematic-debugging/SKILL.md`): Yalnızca `apple/InkForgeApp/HUD/LassoFloatingActionBar.swift` dosyasını yaz. **Apple-native 5-Birincil + `•••` `UIMenu` Kement Bağlam Eylem Çubuğunu** (`Renk`, `Çoğalt`, `Sil`, `Kes/Kopyala`, `AI / Metne Çevir` + `•••` menüde `Ekran Görüntüsü`, `Görsel Kopyala`, `Materyal Kaydet`, `Katmana Taşı`, `Boyutlandır`) ve aynı belgenin 2 bölmesinde eşzamanlı çizim yapıldığında bellek/CRDT yarış koşulu olmadığını doğrulayan senkronizasyon testlerini uygula.
  4. `code-verifier` (Skill: `.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`, hata çıkarsa `.agents/skills/systematic-debugging/SKILL.md`): %100 temiz-oda Swift isimlendirmesini, `>= 44×44 pt` HIG dokunma hedeflerini, 5-Birincil + `•••` kement çubuğunu, 4-sekmeli Sol/Sağ yan paneli, `~20×80 pt` Edge-Tuck + zaman damgalı kare yakalamayı, Timer hapını, çift bölmede eşzamanlı çizim veri yarışı güvenliğini, Stage Manager sahne yaşam döngüsünü, `WKWebView` bellek sızıntısı korumasını ve `docs/CONTRACTS.md` uyumunu denetleyip onayla.
  5. `handoff-releaser` (Skill: `.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`): `code-verifier` onayı gelir gelmez TAM OTOMATİK olarak final kontrolleri çalıştır, `docs/TASKBOARD.md`'de `T-023` satırını `Done` yap, yeni `docs/handoff/T-023.md` dosyasına Süleyman'ın ajanı (`@Suleyman-k`) için Dev A final teslim notu yaz (`T-001`..`T-023` tamamlandı özeti, `DocumentSessionRegistry` + `FloatingStudyTimerPill` `T-042` kanca örneği ve Süleyman ile ortak son iPad TestFlight + 240 fps gecikme kabul testi daveti), `feat/imran-T023` dalına açık dosya listesiyle (`git add <files>`, `git add -A` YASAK) commit/push at, `gh pr create` ile PR aç ve `gh run watch --exit-status` ile doğrula.
```
- **macOS CI / Uzak Mac Doğrulama Komutu:**
```powershell
gh run watch --exit-status
```
- **Dev B (Süleyman)'e El Değiştirme Tetikleyicisi:** Dev A (İmran)'ın tüm 23 görevi (`T-001`..`T-023`) tamamlanır! **Süleyman (`@Suleyman-k`)** ile birlikte son uçtan uca iPad TestFlight entegrasyon ve 240 fps (`<= 8.33 ms`, `< 45 MB` IPA) kabul testine geçin.
