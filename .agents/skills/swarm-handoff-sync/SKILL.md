---
name: swarm-handoff-sync
description: "End-to-end automated task release (handoff-releaser: final tests, TASKBOARD.md, docs/handoff/T-XXX.md, scoped git add, commit, push, gh pr create) and start-of-session sync (git pull, teammate PR review via pr-reviewer with human merge approval gate, next /swarm task launch) for İmran (@imran-1453) and Süleyman (@Suleyman-k)."
---

# Swarm Handoff & Session Sync (`inkforge-notes`)

> **Amaç:** Hem **Dev A (İmran / `@imran-1453`)** hem **Dev B (Süleyman / `@Suleyman-k`)** için sıfır manuel angarya ve **sıfır merge çakışması**! Görev bittiğinde `TASKBOARD.md`, göreve özel `docs/handoff/T-XXX.md`, açık dosya eklemeli commit/push ve GitHub PR açılışı otomatik yapılır; oturum başında ise açık PR'lar CI + insan onay kapısıyla güvenle incelenir.

---

## Bölüm A — Görev Sonu Otomatik Yayın (`handoff-releaser` Ajanı)

- **Yükleyen Rol:** `handoff-releaser` (model: [`.agents/model-policy.json`](../../model-policy.json) -> `role_tiers["handoff-releaser"]` -> `daily` kademe)
- **Ön Koşul:** `code-verifier` ajanından **`[approved]`** mesajı alınmış olmalıdır. `code-verifier` onayı olmadan bu akış **ASLA** çalıştırılmaz!
- **Ek Zorunlu Beceri:** [`.agents/skills/verification-before-completion/SKILL.md`](../verification-before-completion/SKILL.md)

### Adım 1 — Son Kapı Doğrulaması (Taze Çıktı)
Çalışma dizininde aşağıdaki komutları çalıştır ve hepsinin **exit code = 0** verdiğini doğrula:
```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test --release -p ink-ffi
python tools/validate_tasks.py
```
(`validate_tasks.py`, Adım 2 ve 3'ten sonra bir kez daha çalıştırılır; devir dosyasını da denetler.)
Sahiplik ihlali veya istenmeyen izlenmeyen dosya olmadığını doğrula:
```powershell
git status --short
git diff --stat
```

### Adım 2 — `docs/TASKBOARD.md` Güncellemesi (2-Durumlu Sıfır-Çakışma Modeli)
- `docs/TASKBOARD.md` içindeki Git-izli durum yalnızca **`Todo`** ve **`Done`** değerlerini alır (`In Progress` / `In Review` canlı takibi `gh pr list --state open` üzerinden yapılır; paylaşımlı sayaç satırı yoktur!).
- Yalnızca tamamlanan **`T-XXX`** satırının `Durum` sütununu **`Done`** yap ve `PR` sütununa dal adını (veya PR numarasını) yaz — bu değişiklik `main`'e yalnızca PR squash-merge edildiğinde girer!
- Başka hiçbir `T-XXX` satırına dokunma.

### Adım 3 — `docs/handoff/T-XXX.md` Devir Dosyası (Görev Başına Yeni Dosya!)
Paylaşımlı `docs/HANDOFF_LOG.md` yerine göreve özel yeni **`docs/handoff/T-XXX.md`** dosyasını oluştur ([`docs/handoff/README.md`](../../../docs/handoff/README.md) şablonu):

```markdown
# [YYYY-AA-GG] — `T-XXX` — <Dev A (İmran) | Dev B (Süleyman)>

- **Alıcı Takım Arkadaşı:** `@Suleyman-k` *(veya `@imran-1453`)*
- **Dal & PR:** `feat/<imran|suleyman>-TXXX-<kisa-ad>` (`#<PR_NO veya PR URL>`)
- **Özet:** <1-2 cümlede ne üretildiği ve hangi spec kriterlerinin karşılandığı>
- **Değişen / Eklenen Dosyalar:**
  - `crates/.../src/...rs`
- **Yeni Kamuya Açık API / Fonksiyonlar & Çağrı Örneği:**
  - `ink_crate::NewStruct::new(...)` — <kısa açıklama>
  ```rust
  // Takım arkadaşının AI ajanının doğrudan kullanabileceği kısa çağrı örneği
  ```
- **Uygulamaya Bağlantı:** <`BAĞLANDI`: kullanıcı nereden erişiyor | `BAĞLANMADI`: hangi parça açıkta, hangi `T-XXX` bağlayacak>
- **Ekranda Deneme:** <ne açıldı, hangi adımlar denendi, ne görüldü | ekranı yok: neden>
- **Sözleşme / API Etkisi:** <Yok | `docs/CONTRACTS.md` §X güncellendi (izole `contract/*` PR ile çift onay gerekli)>
- **Doğrulama Kanıtı (Taze Komut Çıktısı):**
  - `cargo fmt --all -- --check` -> PASS
  - `cargo clippy --workspace --all-targets -- -D warnings` -> PASS (0 warnings)
  - `cargo test --workspace` -> <N> passed, 0 failed
  - `cargo test --release -p ink-ffi` -> PASS
  - *(Varsa)* `proptest` / `criterion` / `macos-15` CI -> <gerçek ölçüm>
- **Sonraki Adım (`@Suleyman-k` / `@imran-1453` İçin):**
  - <Hangi görevin kilidinin açıldığı ve karşı tarafın dikkat etmesi gereken kesin noktalar>
```

### Adım 4 — Dal, Açık Dosya Stage, Commit, Push ve GitHub PR (`gh pr create`)
> **`main` dalına doğrudan push ve `git add -A` KESİNLİKLE YASAKTIR.**

1. Aktif dalın doğru görev dalı olduğundan emin ol (`main` üzerindeysen önce yeni dal oluştur):
   ```powershell
   git checkout -b feat/<imran|suleyman>-TXXX-<kisa-ad>
   ```
2. Önce `git status --short` çıktısını gözden geçir; ardından **yalnızca göreve ait açık dosya yollarını** stage et (`git add -A` kullanma!):
   ```powershell
   git add <dosya1> <dosya2> docs/TASKBOARD.md docs/handoff/T-XXX.md
   git commit -m "feat(T-XXX): <kısa açıklayıcı özet>"
   ```
3. Dalı GitHub'a gönder:
   ```powershell
   git push -u origin feat/<imran|suleyman>-TXXX-<kisa-ad>
   ```
4. `gh` CLI ile GitHub PR'ını aç:
   ```powershell
   gh pr create --base main --head feat/<imran|suleyman>-TXXX-<kisa-ad> --title "feat(T-XXX): <görev başlığı>" --body-file <pr-metni.md>
   ```
   PR metni `.github/pull_request_template.md` başlıklarını doldurur; yeni API'leri ve taze test çıktılarını da ekler. Kullanıcının gördüğü iPad işinde `--draft` ile aç (bkz. `verification-before-completion` Adım 5).
5. CI bitene kadar izle ve sonucu bildir:
   ```powershell
   gh pr checks <PR_NO> --watch
   ```
6. Koordinatöre tek net kapanış mesajı gönder:
   `@coordinator [done] T-XXX tamamlandı — PR: <URL>, commit: <hash>, cargo fmt/clippy/test PASS (<N> test), TASKBOARD.md ve docs/handoff/T-XXX.md güncellendi.`

---

## Bölüm B — Oturum Başı Senkronizasyon & İnsan Onaylı PR İncelemesi

- **Ne Zaman Çalışır:** İmran (`@imran-1453`) veya Süleyman (`@Suleyman-k`) günün başında `git pull` yapıp kendi playbook'unun en üstündeki **Tek Tık Günlük Başlangıç Komutunu** çalıştırdığında.

### 4 Adımlı Güvenli Oturum Başlatma Protokolü

1. **Güncel `main` ve Durum Taraması:**
   ```powershell
   git fetch origin
   git checkout main
   git pull --ff-only origin main
   gh pr list --state open
   ```
   Aynı anda `docs/handoff/` içindeki son devir dosyalarını ve `docs/TASKBOARD.md` tablosunu oku.

2. **Takım Arkadaşının Açık PR'ı Varsa İnceleme (`pr-reviewer` — İnsan Onay Kapısı!):**
   - `gh pr list --state open` çıktısında karşı geliştiricinin (`feat/*`, `fix/*`, `contract/*`, `integration/*`, `infra/*`) açık PR'ı görünüyorsa:
   - [`.agents/model-policy.json`](../../model-policy.json) (`role_tiers["pr-reviewer"]` -> `deep` kademe) ile **`pr-reviewer`** ajanı başlat ve [`.agents/skills/pr-review/SKILL.md`](../pr-review/SKILL.md) becerisini yüklet.
   - `pr-reviewer` şu kontrolleri yürütür:
     - `gh pr diff <PR_NO>` ve değişen dosyaları `docs/CONTRACTS.md`, `.agents/rules/architecture.md` ve `.agents/rules/ownership.md` karşısında denetler.
     - PR dalını yerel olarak kontrol edip (`gh pr checkout <PR_NO>`) taze `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test --release -p ink-ffi` koşar.
     - GitHub Actions CI durumunu doğrular:
       ```powershell
       gh pr checks <PR_NO> --watch
       ```
     - İncelemeyi GitHub'a yazar (`gh pr review <PR_NO> --comment --body-file <inceleme.md>`); yalnızca sohbette söylenen inceleme sayılmaz.
     - **Merge Kapısı (KRİTİK KURAL):**
       - **`contract/*`, `integration/*`, `Cargo.toml`, `.github/*`, `apple/project.yml`, `Info.plist`, `entitlements` içeren PR'larda otomatik merge KESİNLİKLE YASAKTIR** — `pr-reviewer` yalnızca inceleme özetini ve CI sonucunu raporlar, insan (İmran & Süleyman) açık onayını bekler!
       - **Rutin `feat/*` / `fix/*` PR'larında dahi** `pr-reviewer` önce inceleme hükmünü (`APPROVE — MERGE READY` veya `REQUEST CHANGES`) + `gh pr checks` sonucunu kullanıcıya sunar; **yalnızca kullanıcının (İmran/Süleyman) açık onayı geldikten sonra** `gh pr merge <PR_NO> --squash --delete-branch` çalıştırır (ardından PowerShell'de `git checkout main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; git pull --ff-only origin main; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }`).
       - `[BLOCKER]` veya `[MAJOR]` varsa:
         ```powershell
         gh pr review <PR_NO> --request-changes --body "<[BLOCKER]/[MAJOR] bulgular, dosya:satır ve kesin düzeltme>"
         ```

3. **Sıradaki Görevi Belirle (Kişi Bazlı Faz Sıralaması — Küresel Faz Kilidi Yok):**
   - `gh pr list --state open` çıktısındaki açık PR'lara ait `T-XXX` görev kimliklerini çıkar ve ilgili geliştirici için çevrimdışı doğrulayıcıyı çalıştır (naif "ilk açık `Todo`" taraması YAPMA; böylece Faz 1 bitmeden Faz 3'e atlama hatası oluşmaz ve Dev B kendi Faz 1'ini bitirince Dev A'yı beklemeden Faz 2'ye geçer!):
     - **Dev A (İmran):** `python tools/validate_tasks.py --next A` *(açık PR'daki görevler varsa `--exclude T-XXX,...` ile ele)*
     - **Dev B (Süleyman):** `python tools/validate_tasks.py --next B` *(açık PR'daki görevler varsa `--exclude T-XXX,...` ile ele)*
   - Komut **`WAIT (...)`** dönerse sonraki faza atlama — bekleyen çapraz geliştirici bağımlılığını kullanıcıya raporla ve bekle. Önerilen `T-XXX` görevi varsa ilgili playbook'taki (`docs/playbooks/DEV_A_IMRAN_PLAYBOOK.md` veya `docs/playbooks/DEV_B_SULEYMAN_PLAYBOOK.md`) o `T-XXX` reçetesini seç.

4. **Doğrudan `/swarm` İle Başlat:**
   - Seçilen `T-XXX` görevi için hemen [`.agents/skills/swarm-task-execution/SKILL.md`](../swarm-task-execution/SKILL.md) protokolünü devreye al (modeller: `.agents/model-policy.json` -> `role_tiers`).
