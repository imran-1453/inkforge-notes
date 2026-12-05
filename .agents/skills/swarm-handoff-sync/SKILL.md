---
name: swarm-handoff-sync
description: "End-to-end automated task release (handoff-releaser: final tests, TASKBOARD.md, HANDOFF_LOG.md, commit, push, gh pr create) and start-of-session sync (git pull, teammate PR review/merge via pr-reviewer on gemini-4-neon-high, next /swarm task launch) for İmran (@imran) and Süleyman (@suleyman)."
---

# Swarm Handoff & Session Sync (`inkforge-notes`)

> **Amaç:** Hem **Dev A (İmran / `@imran`)** hem **Dev B (Süleyman / `@suleyman`)** için sıfır manuel angarya! Görev bittiğinde `TASKBOARD.md`, `HANDOFF_LOG.md`, `git push` ve GitHub PR açılışı **tam otomatik** yapılır; diğer geliştirici bilgisayarına oturduğunda tek bir komutla son kodu çeker, takım arkadaşının PR'ını denetleyip birleştirir ve hemen kendi sıradaki görevine `/swarm` ile başlar.

---

## Bölüm A — Görev Sonu Tam Otomatik Yayın (`handoff-releaser` Ajanı)

- **Yükleyen Rol:** `handoff-releaser` (model: **`gemini-4-neon-high`**)
- **Ön Koşul:** `code-verifier` ajanından **`[approved]`** mesajı alınmış olmalıdır. `code-verifier` onayı olmadan bu akış **ASLA** çalıştırılmaz!
- **Ek Zorunlu Beceri:** [`.agents/skills/verification-before-completion/SKILL.md`](../verification-before-completion/SKILL.md)

### Adım 1 — Son Kapı Doğrulaması (Taze Çıktı)
Çalışma dizininde aşağıdaki komutları çalıştır ve hepsinin **exit code = 0** verdiğini doğrula:
```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```
Sahiplik ihlali veya istenmeyen dosya olmadığını doğrula:
```powershell
git status --short
git diff --stat
```

### Adım 2 — `docs/TASKBOARD.md` Güncellemesi
- Yalnızca tamamlanan **`T-XXX`** satırının `Durum` sütununu **`In Review`** yap (PR açıldıktan sonra PR numarasını da ilgili `PR` sütununa işleyebilir veya dal adını yazabilirsin).
- `1. İlerleme Özeti` tablosundaki `In Review` ve `Todo` sayaçlarını satırlarla birebir tutarlı olacak şekilde güncelle.
- Başka hiçbir `T-XXX` satırına dokunma.

### Adım 3 — `docs/HANDOFF_LOG.md` Devir Notu (EN ÜSTE Ekle!)
`docs/HANDOFF_LOG.md` dosyasında `Standart Devir Kaydı Şablonu` bölümünün hemen altına (mevcut tüm kayıtların **en üstüne**) aşağıdaki eksiksiz formatta yeni bloğu ekle:

```markdown
## [YYYY-AA-GG] — `T-XXX` — <Dev A (İmran) | Dev B (Süleyman)> — `In Review`
- **Alıcı Takım Arkadaşı:** `@suleyman` *(veya `@imran`)*
- **Dal & PR:** `feat/<imran|suleyman>-TXXX-<kisa-ad>` (`#<PR_NO veya PR URL>`)
- **Özet:** <1-2 cümlede ne üretildiği ve hangi spec kriterlerinin karşılandığı>
- **Değişen / Eklenen Dosyalar:**
  - `crates/.../src/...rs`
- **Yeni Kamuya Açık API / Fonksiyonlar & Çağrı Örneği:**
  - `ink_crate::NewStruct::new(...)` — <kısa açıklama>
  ```rust
  // Takım arkadaşının AI ajanının doğrudan kullanabileceği kısa çağrı örneği
  ```
- **Sözleşme / API Etkisi:** <Yok | `docs/CONTRACTS.md` §X güncellendi (çift onay gerekli)>
- **Doğrulama Kanıtı (Taze Komut Çıktısı):**
  - `cargo fmt --all -- --check` -> PASS
  - `cargo clippy --workspace --all-targets -- -D warnings` -> PASS (0 warnings)
  - `cargo test --workspace` -> <N> passed, 0 failed
  - *(Varsa)* `proptest` / `criterion` / `macos-15` CI -> <gerçek ölçüm>
- **Sonraki Adım (`@suleyman` / `@imran` İçin):**
  - <Hangi görevin kilidinin açıldığı ve karşı tarafın dikkat etmesi gereken kesin noktalar>
```

### Adım 4 — Dal, Commit, Push ve Otomatik GitHub PR (`gh pr create`)
> **`main` dalına doğrudan push KESİNLİKLE YASAKTIR.**

1. Aktif dalın doğru görev dalı olduğundan emin ol (`main` üzerindeysen önce yeni dal oluştur):
   ```powershell
   git checkout -b feat/<imran|suleyman>-TXXX-<kisa-ad>
   ```
2. Tüm görev dosyalarını + `docs/TASKBOARD.md` + `docs/HANDOFF_LOG.md` dosyalarını ekle ve anlamlı mesajla commit et:
   ```powershell
   git add -A
   git commit -m "feat(T-XXX): <kısa açıklayıcı özet>"
   ```
3. Dalı GitHub'a gönder:
   ```powershell
   git push -u origin feat/<imran|suleyman>-TXXX-<kisa-ad>
   ```
4. `gh` CLI ile GitHub PR'ını otomatik aç (başlık ve gövde `HANDOFF_LOG.md` özeti + test kanıtı + karşı geliştirici `@suleyman` / `@imran` inceleme notu içerir):
   ```powershell
   gh pr create --base main --head feat/<imran|suleyman>-TXXX-<kisa-ad> --title "feat(T-XXX): <görev başlığı>" --body "<değişiklik özeti, yeni API'ler, taze fmt/clippy/test çıktıları ve @suleyman/@imran için sonraki adım>"
   ```
5. Dönen PR URL'sini kaydet ve `docs/TASKBOARD.md` `PR` sütununa `#<PR_NO>` işleyip küçük takip commit'iyle push et (veya PR gövdesinde linkle).
6. Koordinatöre tek net kapanış mesajı gönder:
   `@coordinator [done] T-XXX tamamlandı — PR: <URL>, commit: <hash>, cargo fmt/clippy/test PASS (<N> test), TASKBOARD.md ve HANDOFF_LOG.md (@suleyman/@imran için) güncellendi.`

---

## Bölüm B — Oturum Başı Otomatik Senkronizasyon (İmran veya Süleyman PC'ye Oturduğunda)

- **Ne Zaman Çalışır:** İmran (`@imran`) veya Süleyman (`@suleyman`) günün başında `git pull` yapıp kendi playbook'unun en üstündeki **Tek Tık Günlük Başlangıç Komutunu** yapıştırdığında.

### 4 Adımlı Otomatik Oturum Başlatma Protokolü

1. **Güncel `main` ve Durum Taraması:**
   ```powershell
   git fetch origin
   git checkout main
   git pull --ff-only origin main
   gh pr list --state open
   ```
   Aynı anda `docs/HANDOFF_LOG.md` en üst kayıtlarını ve `docs/TASKBOARD.md` tablosunu oku.

2. **Takım Arkadaşının Açık PR'ı Varsa Otomatik İnceleme (`pr-reviewer`):**
   - `gh pr list --state open` çıktısında karşı geliştiricinin (`feat/suleyman-*` veya `feat/imran-*` veya `contract/*`) açık PR'ı görünüyorsa:
   - **`model: "gemini-4-neon-high"`** ile **`pr-reviewer`** ajanı başlat ve [`.agents/skills/pr-review/SKILL.md`](../pr-review/SKILL.md) becerisini yüklet.
   - `pr-reviewer` şu kontrolleri yürütür:
     - `gh pr diff <PR_NO>` ve değişen dosyaları `docs/CONTRACTS.md`, `.agents/rules/architecture.md` ve `.agents/rules/ownership.md` karşısında denetler.
     - PR dalını yerel olarak kontrol edip (`gh pr checkout <PR_NO>`) taze `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` koşar.
     - **0 `[BLOCKER]` ve 0 `[MAJOR]` varsa (`APPROVE`):**
       ```powershell
       gh pr review <PR_NO> --approve --body "APPROVE: CONTRACTS.md, mimari kurallar ve cargo fmt/clippy/test doğrulandı."
       gh pr merge <PR_NO> --squash --delete-branch
       ```
       Ardından `git checkout main` ve `git pull --ff-only origin main` ile güncel kodu çek; `docs/TASKBOARD.md` üzerinde ilgili PR'ın satırı hâlâ `In Review` ise bir sonraki görev PR'ında veya küçük sync commit'inde `Done` durumuna getir.
     - **Herhangi bir `[BLOCKER]` veya `[MAJOR]` varsa (`REQUEST CHANGES`):**
       ```powershell
       gh pr review <PR_NO> --request-changes --body "<[BLOCKER]/[MAJOR] bulgular, dosya:satır ve kesin düzeltme>"
       ```
       Geliştiriciye açıkça raporla ve kendi bağımsız görevine geçmeden önce çakışma riski olup olmadığını belirt.

3. **Sıradaki Görevi Belirle:**
   - Güncel `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` dosyalarından ilgili geliştiricinin (İmran: `T-001`..`T-023` -> `docs/playbooks/DEV_A_IMRAN_PLAYBOOK.md`, Süleyman: `T-024`..`T-042` -> `docs/playbooks/DEV_B_SULEYMAN_PLAYBOOK.md`) bağımlılıkları karşılanmış **ilk `Todo` görevini** seç.

4. **Doğrudan `/swarm` İle Başlat:**
   - Seçilen `T-XXX` görevi için hemen [`.agents/skills/swarm-task-execution/SKILL.md`](../swarm-task-execution/SKILL.md) protokolünü devreye al (`gemini-4-neon-high` sabitli `impl-*` + `code-verifier` + `handoff-releaser`).
