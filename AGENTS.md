# `AGENTS.md` — InkForge Notes Ortak Kuralları

Bu dosyayı Antigravity, Claude Code ve Codex her oturumda otomatik yükler. Kısa tutulur: ayrıntı bağlantı verilen dosyadadır ve yalnızca iş gerektirdiğinde okunur.

**Koda dokunmadan önce** [`.agents/rules/architecture.md`](.agents/rules/architecture.md) ve [`.agents/rules/ownership.md`](.agents/rules/ownership.md) dosyalarını oku (Claude Code ikisini kendiliğinden yükler).

---

## 1. Proje

- **Ne:** iPadOS 17.0+ için düşük gecikmeli, temiz-oda (clean-room) not alma uygulaması; çekirdeği Android'e hazır.
- **Mimari:** Rust çekirdek (`crates/*`) + ince Swift 6 / Metal 3 / SwiftUI kabuk (`apple/*`, XcodeGen `apple/project.yml`).
- **Ekip:** Dev A İmran (`@imran-1453`) ve Dev B Süleyman (`@Suleyman-k`). İkisi de Windows kullanır; iPad derlemesi GitHub Actions `macos-15` veya ortak Mac mini üzerindedir.

| Ne arıyorsun? | Dosya |
|---|---|
| Görev listesi (`T-001`..`T-043`) | [`docs/TASKBOARD.md`](docs/TASKBOARD.md) |
| Ortak tipler ve sözleşmeler | [`docs/CONTRACTS.md`](docs/CONTRACTS.md) |
| Görevin ayrıntısı | `docs/specs/01_*.md` .. `08_*.md` |
| Arayüz ve kalem davranışı | [`docs/specs/09_ui_ux_design_system.md`](docs/specs/09_ui_ux_design_system.md) |
| Biten görevin sonucu | [`docs/handoff/`](docs/handoff/README.md)`T-XXX.md` |
| Genel mimari | [`docs/00_MASTER_ARCHITECTURE.md`](docs/00_MASTER_ARCHITECTURE.md) |
| Kopyala-yapıştır promptlar | `docs/playbooks/DEV_*_PLAYBOOK.md` |

Bu dosyalar uzundur. Baştan sona okuma; `T-XXX` veya tip adını ara ve yalnızca o bölümü aç.

---

## 2. Değişmez Kurallar

Tam metin [`architecture.md`](.agents/rules/architecture.md) içindedir; hiçbir PR'da esnetilmez.

1. **Temiz-oda:** Üçüncü parti uygulamadan kopya kod, decompile çıktısı, tescilli varlık, DRM atlatması, gizli anahtar veya sertifika depoya girmez.
2. **240 Hz sıcak yol:** Bellek ayırma, `UniFFI`, JSON ve kilit yok; yalnızca `#[repr(C)]` + `extern "C"`. Her girişte `catch_unwind` ve `out_cap` kontrolü; kare bütçesi `<= 8.33 ms`.
3. **iPad'de `wgpu` / `Vello` yok:** Doğrudan Metal 3.
4. **Paket `< 45 MB`, gömülü ML ağırlığı yok:** Şekil ve karalama algılama saf geometridir.
5. **Ana iş parçacığında** disk, SQLite, PDF, OCR veya ağır geometri yok. Tek bitmap `avail / 4` ve `16.384 px / 100 MP` sınırını aşmaz.
6. **`crates/*` Apple'a bağımlı değildir** (`ink-sandbox` hariç); native hedefler 16 KB sayfa hizalıdır.
7. **Arayüz:** `1:1 pt` ölçek, `>= 44×44 pt` dokunma alanı, Dynamic Type, tek token sistemi (`docs/specs/09`, `CONTRACTS.md` Bölüm 8).

---

## 3. Sahiplik, Dal ve PR

Dizin haritası [`ownership.md`](.agents/rules/ownership.md) içindedir; [`pr-guard.yml`](.github/workflows/pr-guard.yml) her PR'da denetler.

| Dal | Ne için? | Onay |
|---|---|---|
| `feat/imran-TXXX-*`, `fix/imran-TXXX-*` | Dev A dizinleri, `T-001`..`T-023` | Diğer geliştirici |
| `feat/suleyman-TXXX-*`, `fix/suleyman-TXXX-*` | Dev B dizinleri, `T-024`..`T-042` | Diğer geliştirici |
| `contract/TXXX-*` | `docs/CONTRACTS.md`, `crates/ink-contracts/` | İkisi |
| `integration/TXXX-*` | İki tarafın yazdıklarını uygulamada birbirine bağlamak (`T-043`) | İkisi |
| `infra/*` | CI, Cargo, talimat, görev tahtası ve playbook dosyaları | İkisi |

1. `main` dalına doğrudan push yasaktır.
2. Bir PR tek görevi veya onun tek başına çalışan bir parçasını kapsar; hedef en çok ~1500 kod satırıdır.
3. `git add -A` yasaktır; yalnızca göreve ait dosyalar adıyla eklenir.
4. PR'dan önce taze çalıştırılır: `cargo fmt --all -- --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo test --locked --workspace`, `cargo test --locked --release -p ink-ffi`, `python tools/validate_tasks.py`.
5. İnceleme GitHub'da yazılı olur. CI yeşil olmadan, inceleme yazılmadan ve geliştirici açıkça onaylamadan hiçbir PR birleştirilmez.

---

## 4. "Bitti" Ne Demek?

Testlerin geçmesi yetmez. Bir görev ancak şunların hepsi olunca `Done` yapılır:

1. `code-verifier` onayladı ve Bölüm 3'teki komutlar geçti.
2. Kullanıcının gördüğü iş uygulama açılarak **ekranda denendi** (Windows laboratuvarı veya iPad ekran görüntüsü).
3. Özelliğe uygulamanın içinden ulaşılıyor. Ulaşılamıyorsa bağlayacak görev yazıldı.
4. `docs/TASKBOARD.md` içinde yalnızca kendi satırı `Done` oldu ve yeni `docs/handoff/T-XXX.md` yazıldı. Bu dosyadaki `Uygulamaya Bağlantı` ve `Ekranda Deneme` satırlarını CI denetler.

Nasıl denenir: [`verification-before-completion`](.agents/skills/verification-before-completion/SKILL.md) Adım 5. Durumlar yalnızca `Todo` ve `Done`'dır; sürmekte olan iş açık PR'lardan görülür (`gh pr list --state open`).

---

## 5. Görev Nasıl Yürütülür?

Her `T-XXX` görevi `/swarm` ile yürür: 2–4 uygulama ajanı → salt-okunur `code-verifier` → `handoff-releaser` (PR'ı açar). Ayrıntı ve ortak kurallar: [`swarm-task-execution`](.agents/skills/swarm-task-execution/SKILL.md).

Modeller [`.agents/model-policy.json`](.agents/model-policy.json) dosyasından okunur. Sağlayıcıyı kullandığın araç belirler; bir görevde karıştırılmaz.

| Kademe | Ne için? | Antigravity | Claude Code | Codex |
|---|---|---|---|---|
| **`deep`** | Mimari, sözleşme/ABI, `unsafe`, Metal, kripto, CRDT, derin hata ayıklama, tüm denetim | `gemini-4-neon-high` | `claude-opus-5-6` (`high`) | `gpt-6.3-astra` (`high`) |
| **`daily`** | Günlük kodlama, arayüz, test, script, kapanış | `gemini-helium-high` | `claude-sonnet-5-6` (`high`) | `gpt-6.2-sol` (`high`) |

- İki başarısız düzeltmeden sonra iş `deep` modele geçer. `code-verifier` ve `pr-reviewer` hiçbir zaman `daily` modele düşürülmez; kota dolarsa geliştiriciye sorulur.
- Model değişirse aynı PR'da `model-policy.json`, bu tablo, `.claude/agents/*.md` ve `.codex/agents/*.toml` birlikte güncellenir.
- Playbook promptu Antigravity ve Claude Code'a olduğu gibi yapıştırılır. Codex'te baştaki `/swarm` yerine `$swarm-task-execution` yazılır.
- Ortak sözleşme değişikliğinden ve riskli görevlerden (`T-015`, `T-033`, `T-040`, `T-043`) önce plan çıkarılır ve geliştiricinin onayı beklenir.

| Beceri (`.agents/skills/<ad>/SKILL.md`) | Kim yükler? | Ne zaman? |
|---|---|---|
| `swarm-task-execution` | Koordinatör | Her görevin başında |
| `test-driven-development` | `impl-*` | Yeni kod yazarken |
| `systematic-debugging` | `impl-*`, `code-verifier` | Beklenmedik her hatada |
| `verification-before-completion` | `code-verifier`, `handoff-releaser` | "Bitti" demeden önce |
| `pr-review` | `code-verifier`, `pr-reviewer` | Kod veya PR incelerken |
| `swarm-handoff-sync` | `handoff-releaser`, koordinatör | Görev kapanışında ve gün başında |

---

## 6. Kod ve Dil

- Kod, yorum, dosya adı ve API belgesi **İngilizce**; plan, PR, devir dosyası ve yazışma **açık Türkçe**.
- Sıcak yol crate'lerinde (`ink-contracts`, `ink-math`, `ink-brushes`, `ink-eraser`, `ink-ffi/src/hot_path.rs`) `#![cfg_attr(not(test), deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used))]` kalır.
- El yazımı Swift `SWIFT_STRICT_CONCURRENCY = complete` ile derlenir; Metal/`CATiledLayer` köprüleri dışında `nonisolated(unsafe)` yasaktır. `UniFFI` üretimi (`apple/Generated/`) ayrı `InkColdBridge` hedefinde derlenir.
- `crates/*` içindeki her özellik Windows'ta `cargo test` ile `< 5 s` içinde doğrulanabilir.
