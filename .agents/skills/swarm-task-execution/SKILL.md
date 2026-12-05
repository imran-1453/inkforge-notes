---
name: swarm-task-execution
description: Mandatory /swarm 3-tier execution blueprint for every inkforge-notes task (T-001..T-042). Pins ALL workers to gemini-4-neon-high and enforces zero-overlap implementation workers, a dedicated read-only code-verifier, and an automated handoff-releaser.
---

# Swarm Task Execution (`inkforge-notes`)

> **Demir Kural:** `inkforge-notes` deposundaki her `T-001`..`T-042` görevi **`/swarm`** altında, tüm alt ajanlar **`gemini-4-neon-high` (Gemini 4 Neon (High))** modeline sabitlenmiş olarak, aşağıda tanımlanan **3 katmanlı zorunlu iş akışıyla** yürütülür.

---

## 1. Zorunlu Model Politikası (`gemini-4-neon-high`)

- Koordinatör (`coordinator`), `swarm{action:"add", ...}` ile başlattığı **her bir alt ajanı** (`impl-*`, `code-verifier`, `handoff-releaser`, `pr-reviewer`) açıkça **`model: "gemini-4-neon-high"`** (**Gemini 4 Neon (High)**) olarak yapılandırır.
- Daha düşük akıl yürütme katmanına sahip veya belirsiz modellerle mimari sözleşme (`docs/CONTRACTS.md`), sıcak yol matematiği (`ink-math`/`ink-brushes`/`ink-eraser`), FFI (`ink-ffi`) ya da CRDT/depolama kodu yazmak **yasaktır**.

---

## 2. Zorunlu 3 Katmanlı Ajan Mimarisi (Her `T-XXX` Görevi İçin)

Her `T-XXX` görevinde koordinatör önce ilgili `docs/specs/0X_*.md` ve `docs/CONTRACTS.md` bölümlerini okur, ardından görevi **sıfır dosya çakışması** olacak şekilde şu **3 katmana** böler:

```mermaid
flowchart LR
    COORD["Coordinator\n(swarm-task-execution)"] --> IMP1["impl-1 (gemini-4-neon-high)\ntest-driven-development\n+ systematic-debugging"]
    COORD --> IMP2["impl-2 (gemini-4-neon-high)\ntest-driven-development\n+ systematic-debugging"]
    COORD --> IMP3["impl-3 (opsiyonel, gemini-4-neon-high)\ntest-driven-development\n+ systematic-debugging"]
    IMP1 -->|"@code-verifier [ready]"| VER["code-verifier (gemini-4-neon-high)\nSalt-Okunur Denetim\nverification-before-completion + pr-review"]
    IMP2 -->|"@code-verifier [ready]"| VER
    IMP3 -->|"@code-verifier [ready]"| VER
    VER -->|"[changes-requested] (0 hata olana dek)"| IMP1
    VER -->|"@handoff-releaser [approved]"| REL["handoff-releaser (gemini-4-neon-high)\nswarm-handoff-sync\n+ verification-before-completion"]
    REL -->|"@coordinator [done] + PR URL"| COORD
```

### Katman 1 — 2–3 Uzman Uygulama Ajanı (`impl-*`)
- **Model:** `gemini-4-neon-high`
- **Zorunlu Beceriler:**
  - [`.agents/skills/test-driven-development/SKILL.md`](../test-driven-development/SKILL.md) (her zaman)
  - [`.agents/skills/systematic-debugging/SKILL.md`](../systematic-debugging/SKILL.md) (herhangi bir test/lint/sayısal hata oluştuğunda)
- **Görev & Dosya İzolasyonu:**
  - Her `impl-*` ajanına **kesin ve örtüşmeyen dosya/modül listesi** verilir (ör. `impl-core` yalnızca `src/filter.rs`, `impl-tests` yalnızca `tests/replay_240hz.rs`). İki ajan **ASLA** aynı dosyayı düzenlemez.
  - Sahiplik sınırları [`.agents/rules/ownership.md`](../../rules/ownership.md) dosyasına %100 uyar:
    - **Dev A (İmran / `@imran`):** `T-001`..`T-023` (`feat/imran-TXXX-<kisa-ad>`)
    - **Dev B (Süleyman / `@suleyman`):** `T-024`..`T-042` (`feat/suleyman-TXXX-<kisa-ad>`)
  - Kendi modülünü TDD ile bitirip hedefli testlerini yeşil gören her `impl-*` ajanı yalnızca `@code-verifier [ready] <değişen dosyalar + test özeti>` mesajı atar (koordinatörü ara adımlarda etiketlemez).

### Katman 2 — 1 Adanmış `code-verifier` Ajanı (Salt-Okunur Kalite Denetçisi)
- **Model:** `gemini-4-neon-high`
- **Zorunlu Beceriler:**
  - [`.agents/skills/verification-before-completion/SKILL.md`](../verification-before-completion/SKILL.md)
  - [`.agents/skills/pr-review/SKILL.md`](../pr-review/SKILL.md)
- **Görev & Kırmızı Çizgiler:**
  - Tüm `impl-*` ajanları `[ready]` bildirdiğinde devreye girer. **Üretim kodunu kendisi düzenlemez** (yazar ≠ denetçi ayrımı!).
  - Tüm değişen dosyaları satır satır okur ve şu 5 eksende denetler:
    1. **`docs/CONTRACTS.md` & `docs/specs/0X_*.md` Uyumu:** `#[repr(C)]` boyut/hizalama, sabitler (`120 ms`, `±30 ms`, `45°`, `minReader`, `900 s`, `256 KiB` vb.), kabul kriterleri.
    2. **Mimari Korkuluklar (`.agents/rules/architecture.md`):** Sıcak yolda `0` heap / `0` `UniFFI` / `0` `unwrap()`, `wgpu`/`Vello` yasağı, `< 45 MB` & `0 B` gömülü ML ağırlığı, `catch_unwind` + `out_cap` kontrolü.
    3. **Hata, Uç Durum & Güvenlik Avı:** `NaN`/`Inf`, `dt == 0`, boş dilim, taşma, bellek sızıntısı, clean-room / gizli anahtar hijyeni.
    4. **Sahiplik İzolasyonu (`.agents/rules/ownership.md`):** Karşı geliştiricinin (`@suleyman` veya `@imran`) dizinlerine dokunulmamış olmalı.
    5. **Taze Derleme & Test Kapısı:** Aşağıdaki komutları **bizzat çalıştırıp exit code = 0** çıktısını görür:
       ```powershell
       cargo fmt --all -- --check
       cargo clippy --workspace --all-targets -- -D warnings
       cargo test --workspace
       ```
  - **Düzeltme Döngüsü:** Tek bir `[BLOCKER]` veya `[MAJOR]` bulgu varsa `@impl-<ad> [changes-requested] <dosya:satır + kök neden + beklenen düzeltme>` mesajı atar; düzeltme gelince yeniden doğrular. **Sıfır kusur (`0 BLOCKER`, `0 MAJOR`)** sağlanmadan onay vermez!
  - **Onay Devri:** 0 kusur doğrulandığında yalnızca `@handoff-releaser [approved] <doğrulanan komutlar + test sayıları + özet>` mesajıyla 3. katmanı tetikler.

### Katman 3 — 1 Adanmış `handoff-releaser` Ajanı (Tam Otomatik Kapanış & PR)
- **Model:** `gemini-4-neon-high`
- **Zorunlu Beceriler:**
  - [`.agents/skills/swarm-handoff-sync/SKILL.md`](../swarm-handoff-sync/SKILL.md)
  - [`.agents/skills/verification-before-completion/SKILL.md`](../verification-before-completion/SKILL.md)
- **Görev:**
  - Yalnızca `code-verifier`'dan `[approved]` aldığında çalışır.
  - `.agents/skills/swarm-handoff-sync/SKILL.md` **Bölüm A** protokolünü eksiksiz çalıştırır:
    1. Final `cargo fmt` / `cargo clippy` / `cargo test` doğrulaması,
    2. `docs/TASKBOARD.md` ilgili `T-XXX` satırının ve özet sayacının güncellenmesi,
    3. `docs/HANDOFF_LOG.md` en üstüne karşı geliştirici (`@suleyman` veya `@imran`) için yapılandırılmış devir notu (değişen dosyalar, yeni kamuya açık fonksiyon/struct'lar & çağrı örnekleri, test çıktısı, açılan sonraki görev),
    4. `feat/<imran|suleyman>-TXXX-<kisa-ad>` dalında commit, `git push -u origin <dal>` ve `gh pr create` ile GitHub PR açılışı,
    5. Son rapor: `@coordinator [done] <T-XXX PR URL, commit hash, test/clippy özeti ve @suleyman/@imran için sonraki adım>`.

---

## 3. Koordinatör İçin Adım Adım Başlatma Kontrol Listesi

1. **Çalışma Dalını Hazırla:** `main` güncel değilse uyar; görev dalının `feat/imran-TXXX-<slug>` (Dev A) veya `feat/suleyman-TXXX-<slug>` (Dev B) olduğunu doğrula (`main`'e doğrudan push yasaktır).
2. **Sıfır Çakışmalı İş Bölümü Tanımla:** 2–3 `impl-*` ajanına net dosya listesi + kabul kriterleri + `gemini-4-neon-high` modeli ver.
3. **Denetçi ve Yayınlayıcıyı Hazırla:** `code-verifier` ve `handoff-releaser` ajanlarını `gemini-4-neon-high` ile tanımla; her birine tam olarak hangi `.agents/skills/*/SKILL.md` dosyalarını yükleyeceğini brief içinde yaz.
4. **Eşler Arası Devri Koru:** `impl-*` -> `@code-verifier` -> `@handoff-releaser` -> `@coordinator [done]` zincirinde gereksiz `@coordinator` etiketlemesi yapma.
5. **Temiz Kapanış:** `handoff-releaser` PR URL'si ile `[done]` bildirdiğinde tüm yardımcıları kapat ve İmran'a veya Süleyman'a tek bir net özet sun (PR linki, test sayıları, `HANDOFF_LOG.md` güncellendi onayı).
