# InkForge Notes — Dev A (İmran) ↔ Dev B (Süleyman) Devir Günlüğü (`HANDOFF_LOG.md`)

> **Amaç:** İki farklı Windows PC'de çalışan **İmran (`@imran`)** ve **Süleyman (`@suleyman`)** `/swarm` (`gemini-4-neon-high`) oturumları arasında kalıcı, deterministik bağlam aktarımı sağlamak.  
> **Kural:** Yeni kayıtları daima **EN ÜSTE** (kronolojik ters sırada) ekle. Her `/swarm` görevi sonunda adanmış **`handoff-releaser`** ajanı ([`.agents/skills/swarm-handoff-sync/SKILL.md`](../.agents/skills/swarm-handoff-sync/SKILL.md)) [`docs/TASKBOARD.md`](./TASKBOARD.md) güncellemesi ve `gh pr create` ile birlikte buraya tam 1 blok yazar.

---

## Standart Devir Kaydı Şablonu (Otomatik — `handoff-releaser`)

```markdown
## [YYYY-AA-GG] — `T-XXX` — <Dev A (İmran) | Dev B (Süleyman)> — <Durum: In Review / Merged>
- **Alıcı Takım Arkadaşı:** `@suleyman` *(veya `@imran`)*
- **Dal & PR:** `feat/<imran|suleyman>-TXXX-...` (`#PR`)
- **Özet:** <1-2 cümlede ne üretildi>
- **Değişen / Eklenen Dosyalar:**
  - `path/to/file.rs`
- **Yeni Kamuya Açık API / Fonksiyonlar & Çağrı Örneği:**
  - `ink_crate::MyType::new(...)` — <ne işe yarar ve nasıl çağrılır>
- **Sözleşme / API Etkisi:** <Yok | `docs/CONTRACTS.md` §X güncellendi (çift onay alındı)>
- **Doğrulama Kanıtı (Gerçek Komut Çıktısı):**
  - `cargo fmt --all -- --check` -> PASS
  - `cargo clippy --workspace --all-targets -- -D warnings` -> PASS
  - `cargo test --workspace` -> <N> passed, 0 failed
  - *(Opsiyonel)* `criterion` / `macos-15` CI -> <ölçüm sonucu>
- **Karşı Geliştirici (`@suleyman` / `@imran`) İçin Sonraki Adım / Dikkat Edilecekler:**
  - <Örn. `@suleyman` artık `T-024` için `ink_contracts::StrokePoint` 24 B yapısını kullanabilir.>
```

---

## [2026-12-05] — `Day-0 Bootstrap` — `Swarm Architecture Team` — `Ready for Sprint 1`
- **Dal & PR:** `main` (İlk temiz-oda kurulum commit'i)
- **Özet:** `inkforge-notes` temiz-oda reposunun tüm yönetişim kuralları (`AGENTS.md`, `.agents/rules/*`, `.agents/skills/*`), ana sistem mimarisi (`docs/00_MASTER_ARCHITECTURE.md`), kesin C-ABI/UniFFI/`.lnote`/CRDT sözleşmeleri (`docs/CONTRACTS.md`), 42 görevlik kanonik görev tahtası (`docs/TASKBOARD.md`), 8 detaylı mühendislik spesifikasyonu (`docs/specs/01..08.md`), kopyala-yapıştır AI çalıştırma kılavuzları (`docs/playbooks/*`), starter Rust workspace (`Cargo.toml`, `crates/*`) ve GitHub Actions CI iş akışları (`.github/workflows/*`) oluşturuldu.
- **Değişen / Eklenen Dosyalar:**
  - `README.md`, `.gitignore`, `AGENTS.md`
  - `.agents/rules/architecture.md`, `.agents/rules/ownership.md`
  - `.agents/skills/{swarm-task-execution,swarm-handoff-sync,systematic-debugging,test-driven-development,verification-before-completion,pr-review}/SKILL.md`
  - `docs/00_MASTER_ARCHITECTURE.md`, `docs/CONTRACTS.md`, `docs/TASKBOARD.md`, `docs/HANDOFF_LOG.md`
  - `docs/specs/01_*.md` .. `docs/specs/08_*.md`
  - `docs/playbooks/{DEV_A_IMRAN_PLAYBOOK,DEV_B_SULEYMAN_PLAYBOOK,CI_AND_WINDOWS_TO_IPAD_GUIDE}.md`
  - `Cargo.toml`, `.cargo/config.toml`, `crates/*`, `.github/workflows/{rust-ci,ios-xcframework}.yml`
- **Sözleşme / API Etkisi:** `docs/CONTRACTS.md` v1.0 sabitlendi (`RawTouchSample` 48 B, `CleanSample` 40 B, `StrokePoint` 24 B, `InkVertex` 56 B, `InkRibbonVertex` 24 B, `StampInstance` 32 B, `StrokePatchHeader` 48 B, `BrushConfigC` 48 B, `extern "C"` sıcak yol, `UniFFI` soğuk yol, `.lnote` `packageV2`, `HlcTimestamp` + `OR-Set` `StrokeOp`, `InkFfiStatus` & `InkCoreError`).
- **Doğrulama Kanıtı:** `qa-publisher` çapraz-dosya doğrulaması (42/42 görev ID tutarlılığı, sözleşme eşleşmesi, Markdown/Mermaid/YAML/TOML geçerliliği ve clean-room / gizli anahtar hijyen denetimi).
- **Sonraki Adımlar (Sprint 1 Başlangıcı):**
  - **Dev A (İmran / `@imran`):** [`docs/playbooks/DEV_A_IMRAN_PLAYBOOK.md`](./playbooks/DEV_A_IMRAN_PLAYBOOK.md) içindeki **`T-001`** `/swarm` promptunu yapıştırarak `crates/ink-contracts/` `#[repr(C)]` tiplerini ve `crates/ink-math/` arena iskeletini implemente edip ilk PR'ı aç (`handoff-releaser` otomatik PR açar).
  - **Dev B (Süleyman / `@suleyman`):** `T-001` merge edilir edilmez [`docs/playbooks/DEV_B_SULEYMAN_PLAYBOOK.md`](./playbooks/DEV_B_SULEYMAN_PLAYBOOK.md) içindeki Tek Tık Günlük Başlangıç Komutu veya **`T-024`** `/swarm` promptu ile paralel başla; beklerken Windows geliştirme ortamını (`rustup`, MSVC, `gh`) [`CI_AND_WINDOWS_TO_IPAD_GUIDE.md`](./playbooks/CI_AND_WINDOWS_TO_IPAD_GUIDE.md) rehberiyle hazırla.
