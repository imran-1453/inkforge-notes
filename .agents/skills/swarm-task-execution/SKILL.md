---
name: swarm-task-execution
description: Mandatory /swarm 3-tier execution blueprint for every inkforge-notes task (T-001..T-042). Reads default_swarm_model from .agents/model-policy.json and enforces zero-overlap implementation workers, a dedicated read-only code-verifier, and an automated handoff-releaser.
---

# Swarm Task Execution (`inkforge-notes`)

> **Demir Kural:** `inkforge-notes` deposundaki her `T-001`..`T-042` görevi **`/swarm`** altında, tüm alt ajanlar [`.agents/model-policy.json`](../../model-policy.json) içindeki **`default_swarm_model`** değerine sabitlenmiş olarak, aşağıda tanımlanan **3 katmanlı zorunlu iş akışıyla** yürütülür.

---

## 1. Tek Kaynaklı Model Politikası (`.agents/model-policy.json`)

- Koordinatör (`coordinator`), [`.agents/model-policy.json`](../../model-policy.json) dosyasını okuyarak `default_swarm_model` değerini alır (varsayılan: `gemini-4-neon-high`; kota/kapasite durumunda `fallback_on_quota`).
- `enforced_roles` kapsamındaki **her bir alt ajan** (`impl-*`, `code-verifier`, `handoff-releaser`, `pr-reviewer`) bu modele sabitlenir.
- Daha düşük akıl yürütme katmanına sahip veya belirsiz modellerle mimari sözleşme (`docs/CONTRACTS.md`), sıcak yol matematiği (`ink-math`/`ink-brushes`/`ink-eraser`), FFI (`ink-ffi`) ya da CRDT/depolama kodu yazmak **yasaktır**.

---

## 2. Zorunlu 3 Katmanlı Ajan Mimarisi (Her `T-XXX` Görevi İçin)

Her `T-XXX` görevinde koordinatör önce ilgili `docs/specs/0X_*.md` ve `docs/CONTRACTS.md` bölümlerini okur, ardından görevi **sıfır dosya çakışması** olacak şekilde şu **3 katmana** böler:

```mermaid
flowchart LR
    COORD["Coordinator\n(swarm-task-execution)"] --> IMP1["impl-1 (policy model)\ntest-driven-development\n+ systematic-debugging"]
    COORD --> IMP2["impl-2 (policy model)\ntest-driven-development\n+ systematic-debugging"]
    COORD --> IMP3["impl-3 (opsiyonel, policy model)\ntest-driven-development\n+ systematic-debugging"]
    IMP1 -->|"@code-verifier [ready]"| VER["code-verifier (policy model)\nSalt-Okunur Denetim\nverification-before-completion + pr-review"]
    IMP2 -->|"@code-verifier [ready]"| VER
    IMP3 -->|"@code-verifier [ready]"| VER
    VER -->|"[changes-requested] (0 hata olana dek)"| IMP1
    VER -->|"@handoff-releaser [approved]"| REL["handoff-releaser (policy model)\nswarm-handoff-sync\n+ verification-before-completion"]
    REL -->|"@coordinator [done] + PR URL"| COORD
```

### Katman 1 — 2–3 Uzman Uygulama Ajanı (`impl-*`)
- **Model:** `.agents/model-policy.json` -> `default_swarm_model`
- **Zorunlu Beceriler:**
  - [`.agents/skills/test-driven-development/SKILL.md`](../test-driven-development/SKILL.md) (her zaman)
  - [`.agents/skills/systematic-debugging/SKILL.md`](../systematic-debugging/SKILL.md) (herhangi bir test/lint/sayısal hata oluştuğunda)
- **Görev & Dosya İzolasyonu:**
  - Her `impl-*` ajanına **kesin ve örtüşmeyen dosya/modül listesi** verilir (ör. `impl-core` yalnızca `src/filter.rs`, `impl-tests` yalnızca `tests/replay_240hz.rs`). İki ajan **ASLA** aynı dosyayı düzenlemez.
  - Sahiplik sınırları [`.agents/rules/ownership.md`](../../rules/ownership.md) dosyasına %100 uyar:
    - **Dev A (İmran / `@imran-1453`):** `T-001`..`T-023` (`feat/imran-TXXX-<kisa-ad>`)
    - **Dev B (Süleyman / `@Suleyman-k`):** `T-024`..`T-042` (`feat/suleyman-TXXX-<kisa-ad>`)
  - Kendi modülünü TDD ile bitirip hedefli testlerini yeşil gören her `impl-*` ajanı yalnızca `@code-verifier [ready] <değişen dosyalar + test özeti>` mesajı atar (koordinatörü ara adımlarda etiketlemez).

### Katman 2 — 1 Adanmış `code-verifier` Ajanı (Salt-Okunur Kalite Denetçisi)
- **Model:** `.agents/model-policy.json` -> `default_swarm_model`
- **Zorunlu Beceriler:**
  - [`.agents/skills/verification-before-completion/SKILL.md`](../verification-before-completion/SKILL.md)
  - [`.agents/skills/pr-review/SKILL.md`](../pr-review/SKILL.md)
- **Görev & Kırmızı Çizgiler:**
  - Tüm `impl-*` ajanları `[ready]` bildirdiğinde devreye girer. **Üretim kodunu kendisi düzenlemez** (yazar ≠ denetçi ayrımı!).
  - Tüm değişen dosyaları satır satır okur ve şu 5 eksende denetler:
    1. **`docs/CONTRACTS.md` & `docs/specs/0X_*.md` Uyumu:** `#[repr(C)]` boyut/hizalama, sabitler (`120 ms`, `±30 ms`, `45°`, `minReader`, `900 s`, `256 KiB` vb.), kabul kriterleri.
    2. **Mimari Korkuluklar (`.agents/rules/architecture.md`):** Sıcak yolda `0` heap / `0` `UniFFI` / `0` `unwrap()`, `wgpu`/`Vello` yasağı, `< 45 MB` & `0 B` gömülü ML ağırlığı, `catch_unwind` + `out_cap` kontrolü.
    3. **Hata, Uç Durum & Güvenlik Avı:** `NaN`/`Inf`, `dt == 0`, boş dilim, taşma, bellek sızıntısı, clean-room / gizli anahtar hijyeni.
    4. **Sahiplik İzolasyonu (`.agents/rules/ownership.md`):** Karşı geliştiricinin (`@Suleyman-k` veya `@imran-1453`) dizinlerine ve izole `contract/*` olmadan `crates/ink-contracts/`'a dokunulmamış olmalı.
    5. **Taze Derleme & Test Kapısı:** Aşağıdaki komutları **bizzat çalıştırıp exit code = 0** çıktısını görür:
       ```powershell
       cargo fmt --all -- --check
       cargo clippy --workspace --all-targets -- -D warnings
       cargo test --workspace
       cargo test --release -p ink-ffi
       ```
  - **Düzeltme Döngüsü:** Tek bir `[BLOCKER]` veya `[MAJOR]` bulgu varsa `@impl-<ad> [changes-requested] <dosya:satır + kök neden + beklenen düzeltme>` mesajı atar; düzeltme gelince yeniden doğrular. **Sıfır kusur (`0 BLOCKER`, `0 MAJOR`)** sağlanmadan onay vermez!
  - **Onay Devri:** 0 kusur doğrulandığında yalnızca `@handoff-releaser [approved] <doğrulanan komutlar + test sayıları + özet>` mesajıyla 3. katmanı tetikler.

### Katman 3 — 1 Adanmış `handoff-releaser` Ajanı (Otomatik Kapanış & PR)
- **Model:** `.agents/model-policy.json` -> `default_swarm_model`
- **Zorunlu Beceriler:**
  - [`.agents/skills/swarm-handoff-sync/SKILL.md`](../swarm-handoff-sync/SKILL.md)
  - [`.agents/skills/verification-before-completion/SKILL.md`](../verification-before-completion/SKILL.md)
- **Görev:**
  - Yalnızca `code-verifier`'dan `[approved]` aldığında çalışır.
  - `.agents/skills/swarm-handoff-sync/SKILL.md` **Bölüm A** protokolünü eksiksiz çalıştırır:
    1. Final `cargo fmt` / `cargo clippy` / `cargo test` / `cargo test --release -p ink-ffi` doğrulaması,
    2. `docs/TASKBOARD.md` ilgili `T-XXX` satırının **`Done`** olarak işaretlenmesi (paylaşımlı sayaç yok!),
    3. Göreve özel yeni **`docs/handoff/T-XXX.md`** devir dosyasının oluşturulması (sıfır merge çakışması),
    4. `feat/<imran|suleyman>-TXXX-<kisa-ad>` dalında **açık dosya yollarıyla** (`git add <files>`, `git add -A` yasak!) commit, `git push -u origin <dal>` ve `gh pr create` ile GitHub PR açılışı,
    5. Son rapor: `@coordinator [done] <T-XXX PR URL, commit hash, test/clippy özeti ve @Suleyman-k/@imran-1453 için sonraki adım>`.

---

## 3. Koordinatör İçin Adım Adım Başlatma Kontrol Listesi

1. **Çalışma Dalını Hazırla:** `main` güncel değilse uyar; görev dalının `feat/imran-TXXX-<slug>` (Dev A) veya `feat/suleyman-TXXX-<slug>` (Dev B) olduğunu doğrula (`main`'e doğrudan push yasaktır).
2. **Sıfır Çakışmalı İş Bölümü Tanımla:** 2–3 `impl-*` ajanına net dosya listesi + kabul kriterleri + `.agents/model-policy.json` modeli ver.
3. **Denetçi ve Yayınlayıcıyı Hazırla:** `code-verifier` ve `handoff-releaser` ajanlarını `.agents/model-policy.json` modeliyle tanımla; her birine tam olarak hangi `.agents/skills/*/SKILL.md` dosyalarını yükleyeceğini brief içinde yaz.
4. **Eşler Arası Devri Koru:** `impl-*` -> `@code-verifier` -> `@handoff-releaser` -> `@coordinator [done]` zincirinde gereksiz `@coordinator` etiketlemesi yapma.
5. **Temiz Kapanış:** `handoff-releaser` PR URL'si ile `[done]` bildirdiğinde tüm yardımcıları kapat ve İmran'a veya Süleyman'a tek bir net özet sun (PR linki, test sayıları, `docs/handoff/T-XXX.md` oluşturuldu onayı).
