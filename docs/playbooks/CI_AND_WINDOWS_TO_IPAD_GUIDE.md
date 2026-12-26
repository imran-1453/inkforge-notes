# InkForge Notes — İki Windows PC'den Gerçek iPad'e CI/CD, Mac Kurulum ve Ekip Koordinasyon Rehberi

> **Hedef Kitle:** **Dev A (İmran — `@imran-1453`)** ve **Dev B (Süleyman — `@Suleyman-k`)** — İkisi de Windows PC ve ayrı AI hesaplarıyla (Antigravity, Claude Code veya Codex) çalışan, iPadOS-öncelikli (gelecekte Android'e hazır) ultra düşük gecikmeli not uygulaması geliştirme ekibi.
>
> **Temel Gerçek:** Projenin **~%78'i saf Rust** (`crates/*`) olarak kendi Windows PC'lerinizde sıfır Apple bağımlılığıyla derlenir, test edilir ve `ink-sandbox` penceresinde canlı çizilir. Kalan **~%22'lik ince Swift 6 / Metal 3 / Apple API kabuğu** (`apple/*`) için GitHub Actions `macos-15`, günlük bulut Mac (Scaleway) veya ortak 1 adet ikinci el Mac mini M1/M2 (16 GB) kullanılır.

---

## 1. Birinci Gün (Day-1) Windows PC Kurulumu (Her İki Bilgisayarda)

Aşağıdaki kurulumu hem **Dev A (İmran)** hem **Dev B (Süleyman)** kendi Windows 10/11 bilgisayarında bir kez yapar (~15 dakika).

### 1.1 Gerekli Araçların Kurulumu (PowerShell)

Windows PowerShell (Yönetici olarak değil, normal kullanıcı PowerShell'i yeterlidir; `winget` gerekli olduğunda UAC ister):

```powershell
# 1. Git ve GitHub CLI (gh)
winget install --id Git.Git -e --source winget
winget install --id GitHub.cli -e --source winget

# 2. Visual Studio 2022 C++ Build Tools (Rust MSVC linker + SQLite/Zstd C derleyicisi için ZORUNLU)
# Kurulum arayüzünde "Desktop development with C++" (C++ ile masaüstü geliştirme) iş yükünü işaretleyin!
winget install --id Microsoft.VisualStudio.2022.BuildTools -e --source winget

# 3. Rustup (Rust 1.88+ MSRV derleyicisi, Cargo, Clippy, Rustfmt)
winget install --id Rustlang.Rustup -e --source winget

# 4. Python 3.11+ (çevrimdışı görev/bağımlılık doğrulayıcı `tools/validate_tasks.py` için ZORUNLU)
winget install --id Python.Python.3.12 -e --source winget
```

Kurulumdan sonra **yeni bir PowerShell penceresi açın** ve araç zincirini sabitleyin:

```powershell
# Rust 1.88+ MSRV kararlı sürüm + zorunlu bileşenler (Cargo.toml rust-version = "1.88")
rustup default stable
rustup update stable
rustup component add rustfmt clippy

# C başlık üreticisi (cbindgen) ve hızlı test koşucusu (opsiyonel ama önerilir)
cargo install cbindgen --locked

# Sürüm doğrulaması (rustc >= 1.88.0 ve python >= 3.11 olmalı!)
rustc --version
cargo --version
clippy-driver --version
python --version
git --version
gh --version
```

> **Windows MSVC Tuzak Kontrolü:** Eğer `cargo test` sırasında `linker link.exe not found` hatası alırsanız, Visual Studio Installer'ı açıp **"Desktop development with C++"** paketinde **MSVC v143 build tools** ve **Windows 10/11 SDK** bileşenlerinin seçili olduğunu doğrulayın.

### 1.2 GitHub Kimlik Doğrulama & Repo Klonlama

```powershell
# GitHub hesabınıza tarayıcı üzerinden giriş yapın
gh auth login

# Git kullanıcı imzası (kendi adınız ve GitHub e-postanız)
git config --global user.name "Imran"            # Süleyman kendi bilgisayarında "Suleyman" yazar
git config --global user.email "email@ornek.com"
git config --global pull.rebase true
git config --global core.autocrlf input          # CRLF/LF satır sonu çakışmalarını önler!

# Özel (private) repoyu yerel çalışma alanınıza klonlayın
gh repo clone <org-veya-kullanici>/inkforge-notes C:\dev\inkforge-notes
cd C:\dev\inkforge-notes
```

### 1.3 İlk Gün (Day-1) Duman Testi (Smoke Test)

Klonladıktan hemen sonra aşağıdaki komutların **sıfır hata ve sıfır uyarıyla** geçtiğini doğrulayın (her adımdan sonra `$LASTEXITCODE` kontrolüyle):

```powershell
cargo fmt --all -- --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo clippy --locked --workspace --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked --workspace; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked --release -p ink-ffi; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
python tools/validate_tasks.py; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo run --locked -p ink-sandbox; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```

Beklenen çıktı: Tüm 11 crate'in birim testleri geçer ve `ink-sandbox` Day-1 duman testi `tessellated 2 vertices` mesajını basar.

> **`Cargo.lock` Kilitleme Kuralı (`B-04`):** `ink-ffi` (`staticlib`/`cdylib`) ve `ink-sandbox` son ürünleri ürettiğimiz için `Cargo.lock` `.gitignore` içinde **değildir**. İlk yerel `cargo test` sonrasında oluşan `Cargo.lock` dosyasını commit edin; böylece Windows, Linux ve `macos-15` CI tamamen deterministik bağımlılık sürümleriyle derler.

### 1.4 AI Aracı Kurulumu (Antigravity, Claude Code veya Codex)

1. Kullandığınız araçta `C:\dev\inkforge-notes` klasörünü açın.
2. Repo kökündeki şu dosyalar bağlam / kural olarak kullanılır (Claude Code bunlara [`CLAUDE.md`](../../CLAUDE.md) üzerinden ulaşır):
   - [`AGENTS.md`](../../AGENTS.md) — Ortak proje anayasası (temiz-oda, gecikme/boyut sınırları, PR ve el değiştirme disiplini).
   - [`.agents/rules/architecture.md`](../../.agents/rules/architecture.md) — Her zaman açık mimari kalkanlar (`< 8.33 ms`, sıcak yolda sıfır `UniFFI`/JSON, `< 45 MB`, 16 KB ELF).
   - [`.agents/rules/ownership.md`](../../.agents/rules/ownership.md) — Çakışmasız dizin ve görev sahipliği haritası.
   - `.agents/skills/` — `swarm-task-execution`, `swarm-handoff-sync`, `test-driven-development`, `systematic-debugging`, `verification-before-completion`, `pr-review`.
3. Her görevden önce kendi playbook dosyanızdan ([`DEV_A_IMRAN_PLAYBOOK.md`](DEV_A_IMRAN_PLAYBOOK.md) veya [`DEV_B_SULEYMAN_PLAYBOOK.md`](DEV_B_SULEYMAN_PLAYBOOK.md)) ilgili `T-XXX` `/swarm` başlangıç promptunu (veya en üstteki Tek Tık Günlük Başlangıç Komutunu) kopyalayıp aracınıza yapıştırın (Codex'te baştaki `/swarm` yerine `$swarm-task-execution`).

### 1.5 Süleyman'ın Windows PC'sinde `gh` CLI Kurulumu & Otomatik `/swarm` `handoff-releaser` PR İş Akışı

Süleyman'ın (`@Suleyman-k`) `/swarm` ajanları görev sonunda PR'ı tamamen otomatik açabilsin ve İmran'ın (`@imran-1453`) PR'larını tek tıkla inceleyip merge edebilsin diye **GitHub CLI (`gh`)** kurulu ve oturum açmış olmalıdır:

```powershell
# 1. GitHub CLI kurulumu (PowerShell)
winget install GitHub.cli

# 2. Yeni bir PowerShell penceresi açın ve GitHub hesabıyla giriş yapın
#    Seçimler: GitHub.com -> HTTPS -> Yes (Git credentials) -> Login with a web browser
gh auth login

# 3. Süleyman için Git imzasını ve oturumu doğrulayın
git config --global user.name "Suleyman"
git config --global user.email "<suleyman-github-eposta>"
gh auth status
```

#### Otomatik `/swarm` `handoff-releaser` Akışı Nasıl Çalışır?

Süleyman yalnızca `git pull` yapıp [`DEV_B_SULEYMAN_PLAYBOOK.md`](DEV_B_SULEYMAN_PLAYBOOK.md) içindeki **Tek Tık Günlük Başlangıç Komutunu** veya ilgili **`T-XXX` `/swarm` promptunu** kullandığı AI aracına yapıştırır; alt ajanlar modeli [`.agents/model-policy.json`](../../.agents/model-policy.json) üzerinden okuyarak sırayla yürütür:

1. **Günlük Senkron & Karşı PR İncelemesi (`pr-reviewer` — İnsan Onay Kapılı):** `git checkout main; git pull --ff-only origin main` ve `gh pr list --state open` çalışır. İmran'ın (`@imran-1453`) açık bir PR'ı varsa `pr-reviewer` (`.agents/skills/pr-review/SKILL.md`) diff'i `docs/CONTRACTS.md` ve `.agents/rules/ownership.md` açısından denetler, `gh pr checks <PR_NO> --watch` ile CI kapılarını doğrular ve **kullanıcıya (insana) onay özeti sunar**; yalnızca insan açık onay verdiğinde `gh pr merge --squash --delete-branch` çalışır (`contract/*` ve altyapı PR'larında otomatik merge kesinlikle yasaktır).
2. **Sıfır Çakışmalı Paralel Geliştirme (`impl-*`):** Koordinatör (`.agents/skills/swarm-task-execution/SKILL.md`) görevi `feat/suleyman-TXXX` dalında 2–3 münhasır uygulama ajanına böler (her biri `.agents/skills/test-driven-development/SKILL.md` ve hata durumunda `.agents/skills/systematic-debugging/SKILL.md` yükler).
3. **Bağımsız Kod Doğrulama (`code-verifier`):** Tüm uygulama ajanları bitince `code-verifier` (`.agents/skills/verification-before-completion/SKILL.md` + `.agents/skills/pr-review/SKILL.md`) hata, uç durum, sözleşme uyumu, `cargo clippy -- -D warnings`, `cargo test --workspace` ve `cargo test --release -p ink-ffi` kanıtını denetler.
4. **Otomatik Kapanış & PR (`handoff-releaser`):** `code-verifier` onay verdiği anda `handoff-releaser` (`.agents/skills/swarm-handoff-sync/SKILL.md` + `.agents/skills/verification-before-completion/SKILL.md`):
   - Son test kapılarını çalıştırır,
   - `docs/TASKBOARD.md` içinde yalnızca ilgili `T-XXX` satırını `Done` yapar (yalnızca squash-merge ile `main`'e geçer; ortak sayaç yok!),
   - Göreve özel yeni **`docs/handoff/T-XXX.md`** dosyasını oluşturur (sıfır merge çakışması!),
   - `feat/suleyman-TXXX` dalında **açık dosya listesiyle** (`git add <files>`, `git add -A` yasak!) `git commit` + `git push -u origin feat/suleyman-TXXX` yapar,
   - `gh pr create --base main --head feat/suleyman-TXXX ...` ile GitHub PR'ını açar!

> **Özet:** Süleyman'ın elle `TASKBOARD.md` düzenlemesine, commit mesajı yazmasına ya da tarayıcıdan PR açmasına gerek kalmaz — ertesi gün İmran'ın `/swarm` `pr-reviewer` ajanı PR'ı ve CI durumunu inceleyip tek onayla birleştirir!

---

## 2. GitHub Actions Otomatik CI/CD Boru Hattı

Projede iki adet üretim-kalitesi GitHub Actions iş akışı ilk günden hazırdır:

```mermaid
flowchart LR
    A["Windows PC (İmran / Süleyman)<br/>git push feat/..."] --> B["GitHub Pull Request"]
    B --> C["rust-ci.yml<br/>(ubuntu-latest + windows-latest)"]
    C --> C1["cargo fmt --check"]
    C --> C2["cargo clippy -D warnings"]
    C --> C3["cargo test --workspace"]
    C --> C4["ink-ffi size gate (< 15 MB)"]
    B --> D["ios-xcframework.yml<br/>(macos-15 Apple Silicon)"]
    D --> D1["aarch64-apple-ios<br/>(Gerçek iPad)"]
    D --> D2["aarch64-apple-ios-sim<br/>(Apple Silicon Sim)"]
    D1 & D2 --> D3["cbindgen ink_core.h +<br/>InkCore.xcframework"]
    D3 --> D4["xcodebuild iPadOS +<br/>Artifact / TestFlight"]
```

### 2.1 `rust-ci.yml` — Her PR'da Çift İşletim Sistemi Kapısı

Dosya: [`.github/workflows/rust-ci.yml`](../../.github/workflows/rust-ci.yml)

- **Tetikleyici:** `main` dalına yapılan push'lar ve tüm Pull Request'ler.
- **Matris:** Hem `ubuntu-latest` hem `windows-latest` üzerinde paralel çalışır (böylece Windows yol ayracı `\` / `/` veya MSVC-GCC farklılıkları anında yakalanır).
- **Zorunlu 5 Kapı:**
  1. `cargo fmt --all -- --check` — Kod biçimi %100 standart.
  2. `cargo clippy --workspace --all-targets -- -D warnings` — Tek bir uyarı bile PR'ı durdurur.
  3. `cargo test --workspace` — Tüm birim ve `proptest` özellik testleri geçer.
  4. `cargo test --release -p ink-ffi` — Release profilinde `panic = "unwind"` + `catch_unwind` FFI panik bariyerini doğrular.
  5. **Boyut Kapısı (`size-gate`):** Linked paylaşımlı kütüphane (`libink_ffi.so` / `ink_ffi.dll`) release çıktısı `15 MB` üstüne çıkarsa derleme otomatik kırılır.

### 2.2 `ios-xcframework.yml` — Windows'tan Mac'siz `.xcframework` & TestFlight Üretimi

Dosya: [`.github/workflows/ios-xcframework.yml`](../../.github/workflows/ios-xcframework.yml)

- **Donanım:** GitHub `macos-15` (3-çekirdek Apple Silicon M1, 7 GB RAM).
- **Ne Yapar?**
  1. `aarch64-apple-ios` (fiziksel iPad — evrensel `aarch64`, A10/A12/A13/A14+/M-serisi uyumlu) ve `aarch64-apple-ios-sim` (Apple Silicon Simulator) hedeflerini kurar.
  2. Host `libink_ffi.dylib` derleyip sürüm-kilitli `uniffi-bindgen` (`--features bindgen-cli`) ile `ink_ffi.swift` ve `ink_ffiFFI.h` soğuk-yol bağlamalarını üretir.
  3. `cargo build -p ink-ffi --release --target ...` ile `opt-level = "s"`, `lto = "fat"`, `panic = "unwind"`, `strip = true` bayraklarıyla iki statik kütüphane üretir (`< 15 MB` kapısı).
  4. `cbindgen --config crates/ink-ffi/cbindgen.toml` ile `ink_core.h` üretir, `ink_ffiFFI.h` ile birleştirerek tek `module.modulemap` (`InkCoreFFI` + `ink_ffiFFI`) ve `build/InkCore.xcframework` paketini oluşturur.
  5. **1. Günden İtibaren Gerçek Xcode Derlemesi (`C-04`):** `xcodegen generate --spec apple/project.yml` ile `apple/InkForgeApp.xcodeproj` üretir (Git'e commit edilmez!) ve `xcodebuild build -scheme InkForgeApp -destination 'generic/platform=iOS Simulator' CODE_SIGNING_ALLOWED=NO` ile tüm Swift kodunu (Sprint 2–3 dahil!) her PR'da doğrular.

### 2.3 Otomatik TestFlight Yüklemesi İçin GitHub Secrets (Sprint 4'te Eklenir)

Gerçek iPad'lerinize kablosuz TestFlight kurulumu yapmak istediğinizde (Apple Developer Program `$99/yıl`, İmran ve Süleyman bölüşür: `$49,5/yıl`), GitHub Repo → **Settings → Secrets and variables → Actions** altına şu 5 gizli anahtarı ekleyin (ASLA repoya yazmayın!):

| Secret Adı | Açıklama |
|---|---|
| `APPLE_DIST_CERT_P12_BASE64` | Apple Distribution `.p12` sertifikasının Base64 metni |
| `APPLE_DIST_CERT_PASSWORD` | `.p12` sertifika şifresi |
| `IPAD_PROVISIONING_PROFILE_BASE64` | App Store / TestFlight `.mobileprovision` dosyasının Base64 metni |
| `APP_STORE_CONNECT_API_KEY_BASE64` | App Store Connect `.p8` API anahtarı (Base64) |
| `APP_STORE_CONNECT_KEY_ID` & `ISSUER_ID` | App Store Connect Key ID ve Issuer UUID |

`v0.1.0-beta.1` gibi bir git etiketi (`git tag v0.1.0-beta.1 && git push --tags`) attığınızda `xcodebuild archive` → `xcodebuild -exportArchive` → `xcrun altool --upload-app` (veya `xcrun notarytool` / App Store Connect API) ile ~8 dakika içinde hem İmran'ın hem Süleyman'ın iPad'ine TestFlight bildirimi düşer.

---

## 3. Canlı iPad USB & Metal GPU Trace İçin Mac Stratejisi (Maliyet & Kurulum)

GitHub Actions `macos-15` harika bir otomatik derleyicidir ancak **canlı Xcode penceresi, Metal GPU Frame Capture ve fiziksel USB iPad hata ayıklaması** sunmaz. Ekibimiz için 2 aşamalı en ekonomik ve en hızlı strateji:

### Aşama 1 (Sprint 1–3, Ay 1–2 — Maliyet: €0 – €20)
- **Günlük geliştirme:** Tamamen iki Windows PC'de (`cargo test`, `criterion`, `ink-sandbox`).
- **Otomatik iOS doğrulama:** GitHub Actions `macos-15` (özel repoda ücretsiz dakika havuzu + gerekirse `$0,062/dk`).
- **İlk Swift/Metal hafta sonu sprinti (Sprint 4 başında):** **Scaleway Mac mini M2 (16 GB)** kiralayın (`~€0,17/saat`, Apple 24 saat kuralıyla 1 tam gün `~€4,08`). VNC/SSH üzerinden Xcode + Simulator ile `T-013`..`T-016` kurulumunu bitirip sunucuyu kapatın.

### Aşama 2 (Sprint 4–6+, Ürün Ciddileşince — En Ucuz & En Hızlı ★)
İmran ve Süleyman kişi başı **~$175–$250** koyarak **1 adet ikinci el Mac mini M1 veya M2 (mutlaka 16 GB RAM!)** alın. Birinizin evinde 7/24 açık kalsın (boşta yalnızca ~6W elektrik).

#### Ortak Mac mini'ye İki Windows PC'den Güvenli Bağlantı (Tailscale + RustDesk + SSH)

1. **Tailscale Kurulumu (Özel VPN — Port Açmadan):**
   - Mac mini'ye ve iki Windows PC'ye [Tailscale](https://tailscale.com) kurun; aynı Tailnet hesabına (veya paylaşımlı makineye) bağlayın.
   - Mac mini sabit bir özel IP alır (örn. `100.64.10.20`). İnternete tek bir port bile açılmaz!
2. **SSH + `tmux` Kurulumu (Komut Satırı & Self-Hosted GitHub Runner):**
   - Mac mini'de: *System Settings → General → Sharing → Remote Login (SSH)* açın (yalnızca kendi kullanıcınıza).
   - İki Windows PC'den `ssh inkforge@100.64.10.20` ile bağlanıp `xcodebuild`, `xcrun devicectl`, `cargo build --target aarch64-apple-ios` çalıştırın.
   - **Bonus ($0/ay Sınırsız CI):** Mac mini'ye GitHub Actions **Self-Hosted Runner** kurarsanız tüm iOS derlemeleriniz sınırsız, ücretsiz ve 3× daha hızlı çalışır!
3. **RustDesk veya Parsec (Düşük Gecikmeli Uzak Xcode & Metal Trace Ekranı):**
   - Mac mini'de HDMI dummy plug (~$5) takılı olursa 1080p/1440p donanım hızlandırmalı sanal ekran aktif kalır.
   - RustDesk'i yalnızca Tailscale IP'si üzerinden (Direct IP access) kullanın; **Xcode Metal System Trace**, **Instruments Allocations**, ve **USB ile bağlı fiziksel iPad** üzerinde gerçek 240 Hz Apple Pencil gecikmesini canlı ölçün!

| Ölçüm Aracı | Nerede Çalışır? | Hedef Eşik |
|---|---|---|
| `cargo bench -p ink-math` (`criterion`) | Windows PC (Her PR) | `< 60 µs/sample`, p99 `< 250 µs` |
| `cargo run -p ink-sandbox --features gui` | Windows PC (Canlı görsel A/B) | Sıfır şerit katlanması, 0 ms şekil/karala-sil |
| Xcode Metal System Trace (USB iPad) | Ortak Mac mini + Gerçek iPad Pro | Cam gecikmesi `<= 8.33 ms` (1 kare @ 120 Hz) |
| 240 fps Telefon Ağır Çekim Video | Gerçek iPad + Apple Pencil | Kalem ucu ile mürekkep arası `<= 2 kare` |

---

## 4. İmran + Süleyman + İki `/swarm` AI İçin Sıfır-Çakışma Günlük Koordinasyon Protokolü

İki geliştirici ve iki AI ajanı aynı repoda çalışırken merge çakışması yaşamamanın sırrı **katı dizin sınırları + küçük PR'lar + görev başına el değiştirme dosyaları (`docs/handoff/T-XXX.md`)** disiplinidir.

### 4.1 Günlük Git İş Akışı (Her Görev İçin Standart Döngü)

```powershell
# 1. Yeni göreve başlamadan önce daima main'i güncelle
git checkout main
git pull --rebase origin main

# 2. Göreve özel dal aç (isimlendirme ZORUNLU!)
# Dev A (İmran): feat/imran-T002    |    Dev B (Süleyman): feat/suleyman-T024
git checkout -b feat/imran-T002

# 3. /swarm ile TDD + code-verifier + handoff-releaser çalıştır
#    (Manuel çalıştırmak istersen yerelde şu 3 komutu doğrula:)
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 4. TASKBOARD.md satırını `Done` yap + yeni `docs/handoff/T-XXX.md` oluştur, açık dosya yollarıyla commit at
#    (Not: /swarm handoff-releaser 4. ve 5. adımları otomatik yapar; `git add -A` YASAKTIR!)
git status --short
git add <gorev-dosyalari> docs/TASKBOARD.md docs/handoff/T-002.md
git commit -m "feat(ink-math): T-002 implement 3-channel smoothing and sample merge"

# 5. Push et ve PR aç (karşı geliştiricinin AI'ı ve kendisi inceleyecek)
git push -u origin feat/imran-T002
gh pr create --fill --reviewer <imran-veya-suleyman-github-kullanici>
```

> **Altın Merge Kuralı & GitHub Free Private Repo Uyarısı (`P-04`):**
> - `main` dalına doğrudan `git push` YASAKTIR. Merge yöntemi olarak her zaman **Squash and merge** seçin (temiz tek commit geçmişi).
> - **Önemli GitHub Free Plan Sınırı:** GitHub Free planındaki **özel (`private`)** depolarda sunucu tarafı *Branch Protection Rules*, *Repository Rulesets* ve *CODEOWNERS zorlaması* **uygulanmaz** (özel repoda zorlama için **GitHub Education** [öğrenci/akademisyen için ücretsiz Pro], **GitHub Pro ($4/ay)** veya **GitHub Team** gerekir).
> - Bu nedenle depoda Free planda bile %100 çalışan **[`.github/workflows/pr-guard.yml`](../../.github/workflows/pr-guard.yml)** sahiplik/sözleşme denetçisi + **[`.github/CODEOWNERS`](../../.github/CODEOWNERS)** + `pr-reviewer` **insan onay kapısı** birlikte kullanılır. Hiçbir PR, `rust-ci.yml` + `ios-xcframework.yml` + `pr-guard.yml` yeşil olmadan ve geliştirici açıkça onaylamadan merge edilmez!

### 4.2 Paylaşımlı Sözleşme Değişiklik Protokolü (`ink-contracts` & `docs/CONTRACTS.md`)

`crates/ink-contracts/` ve `docs/CONTRACTS.md` her iki geliştiricinin ortak sınırıdır. Değişiklik gerektiğinde:

1. Değişiklik **küçük ve izole tek bir PR** olarak açılır: `contract/TXXX-kisa-aciklama` (normal özellik koduyla karıştırılmaz!).
2. `ABI_VERSION` kırıcı bir `#[repr(C)]` değişiminde mutlaka `+1` artırılır ve `size_of`/`align_of` testleri güncellenir.
3. Karşı tarafın AI ajanı `.agents/skills/pr-review/SKILL.md` ile sözleşme PR'ını kontrol eder ve onaylar.
4. Sözleşme PR'ı `main`'e girdikten sonra her iki taraf `git pull --rebase origin main` yapar; `docs/handoff/T-XXX.md` kaydına sözleşme güncellemesi işlenir.

### 4.3 AI'dan AI'a PR İnceleme (Cross-Review) Kopyala-Yapıştır Promptu

İmran (`@imran-1453`) veya Süleyman (`@Suleyman-k`) bir PR açtığında karşı taraf kendi AI ajanına bunu yapıştırabilir (veya kendi playbook'undaki Tek Tık Günlük Başlangıç `/swarm` komutunu çalıştırarak otomatik inceletebilir — ör. PR #14 için):

```text
GitHub PR #14'ü incele (`gh pr diff 14` ile değişiklikleri çek).
Önce `.agents/skills/pr-review/SKILL.md`, `.agents/rules/architecture.md`, `.agents/rules/ownership.md` ve `docs/CONTRACTS.md` dosyalarını oku.
Aşağıdakileri tek tek denetle ve somut dosya:satır bulgularıyla Türkçe kısa bir inceleme raporu üret:
1. Sahiplik sınırı ihlali var mı (karşı geliştiricinin dizinine dokunulmuş mu)?
2. Sıcak yol yasakları çiğnenmiş mi (240 Hz yolda UniFFI/JSON/heap allocation/panic riski, wgpu/CoreML ağırlığı)?
3. İlgili `docs/specs/0X_*.md` görevindeki tüm kabul kriterleri ve TDD testleri gerçekten yazılmış mı?
4. `docs/TASKBOARD.md` (`Done`) ve yeni `docs/handoff/T-XXX.md` dosyası eklenmiş mi?
Sonuç olarak ONAY (Approve — İnsan Onayı Bekleniyor) veya DÜZELTME İSTE (Request Changes) kararı + kopyalanabilir PR yorumu ver.
```

### 4.4 Günlük 5 Dakikalık Senkronizasyon Ritmi

- **Güne başlarken:** Kendi playbook'undaki (`DEV_A_IMRAN_PLAYBOOK.md` veya `DEV_B_SULEYMAN_PLAYBOOK.md`) **Tek Tık Günlük Başlangıç `/swarm` Komutunu** yapıştır (`git pull --ff-only origin main` → açık PR & CI incele, insan onayından sonra merge et → `docs/handoff/` oku → sıradaki görevi başlat).
- **Gün ortası / PR açılınca:** `handoff-releaser` PR'ı açtıktan sonra karşı tarafa (İmran ↔ Süleyman) kısa mesaj at: *"PR #14 (`T-024`) hazır, günlük `/swarm` ile inceleyip merge edebilirsin."*
- **Günü kapatırken:** Yarım kalan iş varsa WIP dalına push et (`git push`), `main`'i asla kırık bırakma.

---

## 5. Sık Karşılaşılan Hatalar ve Hızlı Çözümler (Troubleshooting)

| Belirti | Neden | Hızlı Çözüm |
|---|---|---|
| `cargo test` Windows'ta `link.exe not found` | VS C++ Build Tools eksik | Visual Studio Installer → "Desktop development with C++" kur, terminali yeniden başlat. |
| `cargo fmt --check` Windows'ta tüm dosyaları farklı gösteriyor | Git CRLF satır sonu dönüştürmüş | `git config --global core.autocrlf input` + `git renorm` / `cargo fmt --all`. |
| `cbindgen` `ink_core.h` içinde `RawTouchSample` bulamıyor | `cbindgen.toml` `parse_deps` eksik veya workspace kilidi yok | `crates/ink-ffi/cbindgen.toml` içinde `parse_deps = true` ve `include = ["ink-contracts"]` olduğunu doğrula; önce `cargo metadata` çalıştır. |
| `rusqlite` derlemesi Windows'ta yavaş | İlk seferde gömülü C SQLite derlenir | Sadece 1 kez derlenir; `target/` temizlemediğin sürece önbellekten gelir. |
| `ios-xcframework.yml` artifact boyutu `> 15 MB` | Debug sembolleri veya yanlışlıkla büyük crate eklendi | `Cargo.toml` `[profile.release]` (`opt-level="s"`, `lto="fat"`, `strip=true`) ayarını ve `cargo tree -p ink-ffi` çıktısını kontrol et. |
| `ink-sandbox` Linux CI'da X11 hatası veriyor | `gui` özelliği varsayılan açılmış ama Linux sistem başlıkları yok | `gui` özelliğini opsiyonel tut (`cargo run -p ink-sandbox --features gui`) veya `rust-ci.yml`'de `ubuntu-latest` için `libgtk-3-dev libxkbcommon-dev` kur. |
