---
name: pr-review
description: Structured peer PR & internal audit protocol for /swarm code-verifier and pr-reviewer workers (model from .agents/model-policy.json) between Dev A (İmran / @imran-1453) and Dev B (Süleyman / @Suleyman-k) in inkforge-notes. Enforces ownership isolation, architectural invariants, C-ABI/contract safety, CI checks, and human confirmation before merging.
---

# Peer PR Review & Code Audit (`inkforge-notes`)

> **`/swarm` Rolleri & Model:** Bu beceri iki kritik rolde (model: [`.agents/model-policy.json`](../../model-policy.json) -> `role_tiers` -> **`deep`** kademe) zorunlu olarak yüklenir:
> 1. **`code-verifier`** — Her `T-001`..`T-043` `/swarm` görevinin 2. katmanında, PR açılmadan önce `impl-*` ajanlarının yazdığı tüm kodu salt-okunur denetlemek için ([`swarm-task-execution`](../swarm-task-execution/SKILL.md)).
> 2. **`pr-reviewer`** — İmran (`@imran-1453`) veya Süleyman (`@Suleyman-k`) oturum başında açık GitHub PR'ını denetlerken: yerel test + `gh pr checks --watch` doğrular, yapılandırılmış inceleme özetini raporlar ve **insan (geliştirici) açık onayı olmadan ASLA otomatik merge yapmaz** ([`swarm-handoff-sync`](../swarm-handoff-sync/SKILL.md) Bölüm B).

Dev A (**İmran / `@imran-1453`**) ve Dev B (**Süleyman / `@Suleyman-k`**) arasındaki her PR incelemesinde ve her `/swarm` görev içi denetiminde — özellikle `crates/ink-contracts/`, `docs/CONTRACTS.md` ve `crates/ink-ffi/` dokunuşlarında — bu 6 maddelik denetim listesini sırayla uygula.

## 1. Kapsam ve Sahiplik Kontrolü
- PR tek bir görev (`T-XXX`) ile mi sınırlı? Yaklaşık 1500 kod satırını aşıyorsa bölünmesini iste veya önce okunacak dosyaların listesi olmadan onay verme.
- Değişen dosyalar `.agents/rules/ownership.md`, `.github/CODEOWNERS` ve `.github/workflows/pr-guard.yml` sınırlarına uyuyor mu?
- `crates/ink-contracts/` veya `docs/CONTRACTS.md` değiştiyse izole `contract/*` dalında mı açılmış, geriye dönük uyumluluk ve `#[repr(C)]` boyut/hizalama doğrulanmış mı?

## 2. Mimari Kırmızı Çizgiler (`.agents/rules/architecture.md`)
- **240 Hz Sıcak Yol:** `UniFFI`, JSON, `String` formatlama, kilit (`Mutex`) veya per-sample heap tahsisi sızmış mı?
- **C-ABI Güvenliği:** Tüm `extern "C"` fonksiyonlarda `catch_unwind`, null pointer kontrolü, `out_cap` denetimi, sabit kapasite ve `#[repr(C)]` tipler var mı?
- **iPad GPU & Paket Boyutu:** `wgpu`/`Vello`, gömülü ML ağırlığı, ağır SDK (OpenAI SDK, CPython, OpenCV) veya `> 500 KB` gereksiz varlık eklenmiş mi?
- **Bellek & Ana İş Parçacığı:** Swift tarafında ana iş parçacığında disk/SQLite/PDF/OCR işi veya tavanı aşan (`avail / 4`, `16384 px / 100 MP`) bitmap tahsisi var mı? iOS 26+/27+ API'leri `#available` + SDK derleme korumasıyla sarılı mı?

## 3. Doğruluk, Uç Durumlar ve Test / CI Kanıtı
- İlgili `docs/specs/0X_*.md` dosyasındaki denklemler, sabitler (`120 ms`, `±30 ms`, `|dw/ds| <= 0.3`, `45°`, `0.2 pt / max(1, zoom)`, `minReader`, `900 s`, `256 KiB` vb.) birebir uygulanmış mı?
- Uç durum testleri var mı (`NaN`, `dt = 0`, boş stroke, tek nokta, delikli poligon, bozuk chunk, çevrimdışı CRDT çakışması)?
- Taze `cargo fmt`, `cargo clippy`, `cargo test`, `cargo test --release -p ink-ffi` ve PR üzerinde `gh pr checks <PR_NO>` (`rust-ci.yml`, `ios-xcframework.yml`, `pr-guard.yml`) tamamı yeşil mi?

## 4. Temiz-Oda ve Güvenlik Hijyeni
- Gizli anahtar, API token, yerel yol (`C:\Users\...`), DRM atlatma veya üçüncü parti kopya kod izi var mı? (Tek bulgu bile anında **BLOCKER**!)

## 5. Takip Dosyaları & Devir Eksiksizliği
- `pr-reviewer` incelemesinde: `docs/TASKBOARD.md` ilgili `T-XXX` satırı (`Done`) ve yeni **`docs/handoff/T-XXX.md`** dosyası (yeni API/çağrı örnekleriyle) eksiksiz eklenmiş mi? `Uygulamaya Bağlantı` doğru mu, `Ekranda Deneme` gerçek mi? iPad işinde `ipad-screenshots` çıktısını indirip resme kendin bak.
- `code-verifier` görev içi denetiminde: `0 [BLOCKER]` ve `0 [MAJOR]` doğrulandığında bu iki dosyanın güncellenmesi + `gh pr create` işlemi `@handoff-releaser [approved]` mesajıyla `handoff-releaser` ajanına devredilir.

## 6. Yapılandırılmış İnceleme Çıktısı & İnsan Onayı Kapısı
İnceleme yorumunu daima 3 kesin seviyede raporla:
- **`[BLOCKER]`** — Merge / onay edilemez: mimari ihlal, UB/panik riski, veri kaybı, sahiplik ihlali, eksik test, kırmızı CI veya gizlilik/clean-room sorunu. (Kesin `dosya:satır` + somut düzeltme önerisi yaz.)
- **`[MAJOR]`** — Merge / onay öncesi düzeltilmeli: performans sapması, eksik uç durum testi, okunabilirlik/bakım borcu.
- **`[NIT]`** — İsteğe bağlı küçük iyileştirme; merge'i engellemez.

**İnceleme GitHub'da kalır (`pr-reviewer`):** Hükmü yalnızca sohbette söyleme. Bulguları `dosya:satır` ile, baktığın ekran görüntüsünü ve çalıştırdığın komutları PR'a yaz:
```powershell
gh pr review <PR_NO> --comment --body-file <inceleme.md>
```
- Bulgu yoksa hangi dosyaların okunduğunu ve neyin denendiğini yaz; boş "sorun yok" yorumu inceleme sayılmaz.
- `--approve` kararını geliştirici verir: diff'i kendisi gördükten sonra ya kendisi basar ya da ajana açıkça söyler. PR'ı açan kişi kendi PR'ını onaylayamaz.
- GitHub'da inceleme yoksa merge önerme.

**Merge Güvenlik Kuralı:**
- `code-verifier`: 0 `[BLOCKER]` & 0 `[MAJOR]` -> `@handoff-releaser [approved]`; aksi halde `@impl-<ad> [changes-requested]`.
- `pr-reviewer`:
  - `0 [BLOCKER]` & `0 [MAJOR]` & tüm `gh pr checks` YEŞİL -> **`APPROVE — MERGE READY (İnsan Onayı Bekleniyor)`** raporunu geliştiriciye sun. **`contract/*`, `integration/*`, `Cargo.toml`, `.github/*`, `apple/project.yml`, `Info.plist`, `entitlements` PR'larında otomatik merge kesinlikle yasaktır**; diğer PR'larda da yalnızca geliştirici açıkça onayladıktan sonra `gh pr merge <PR_NO> --squash --delete-branch` çalıştır.
  - Aksi halde -> **`REQUEST CHANGES`** (`gh pr review <PR_NO> --request-changes`).
