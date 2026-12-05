# InkForge Notes — Dev A (İmran) Antigravity Uygulama Playbook'u (`T-001` – `T-023`)

> **Sahibi:** **Dev A (İmran)** — Çizim Fiziği, Sinyal İşleme, Fırça/Silgi Geometrisi, Windows Canlı Laboratuvarı (`ink-sandbox`), Sıfır-Kopya C-ABI (`ink-ffi`), Metal 3 Render Motoru ve iPadOS Dokunma/Çoklu Pencere Kabuğu.
>
> **Münhasır Dizinlerin (`.agents/rules/ownership.md`):**
> `crates/ink-math/`, `crates/ink-brushes/`, `crates/ink-eraser/`, `crates/ink-sandbox/`, `crates/ink-ffi/`, `apple/InkForgeApp/Canvas/`, `apple/InkForgeApp/Metal/`, `apple/InkForgeApp/Input/`
> *(Paylaşımlı sözleşme: `crates/ink-contracts/` & `docs/CONTRACTS.md` — her iki geliştirici onayı gerekir.)*

---

## Hızlı Kullanım Kuralları (Her Görevden Önce 30 Saniye)

1. `git checkout main && git pull --rebase origin main` çalıştır ve [`docs/HANDOFF_LOG.md`](../HANDOFF_LOG.md) son girdisini oku.
2. Aşağıdaki listeden sıradaki görevin **Bağımlılık Kontrolü** yeşil mi bak.
3. İlgili görevin **Kopyala-Yapıştır Antigravity Başlangıç Promptu** kutusunu olduğu gibi kopyalayıp kendi Antigravity sohbetine yapıştır.
4. Antigravity görev kodunu, testleri, [`docs/TASKBOARD.md`](../TASKBOARD.md) ve [`docs/HANDOFF_LOG.md`](../HANDOFF_LOG.md) güncellemesini bitirince doğrulama komutunu çalıştır, PR aç ve Dev B'nin AI'ından inceleme iste.
5. **İpucu:** Karmaşık geometri/shader görevlerinde (`T-005`, `T-011`, `T-015`, `T-023`) istersen promptu yapıştırmadan önce Antigravity'de `/plan` komutunu kullanabilir, uzun otonom doğrulama için `/goal` açabilirsin.

### Dev A Sprint Haritası Özeti

| Sprint | Görev Aralığı | Odak Alanı | Şartname (Spec) |
|---|---|---|---|
| **Sprint 1** | `T-001` – `T-004` | Sözleşmeler, 3-kanallı yumuşatma, dinamik genişlik, 3B RDP | [`01_ink_math_signal_processing.md`](../specs/01_ink_math_signal_processing.md) |
| **Sprint 2** | `T-005` – `T-008` | Eğri/şerit üçgenleme, 240 Hz benchmark, birleşik fırçalar, maskeleme bandı | [`01`](../specs/01_ink_math_signal_processing.md) & [`02`](../specs/02_brushes_geometry_and_sandbox.md) |
| **Sprint 3** | `T-009` – `T-012` | 0-ms şekil & karala-sil, `i_overlay` silgi + R*-Tree, Windows `ink-sandbox` | [`02_brushes_geometry_and_sandbox.md`](../specs/02_brushes_geometry_and_sandbox.md) |
| **Sprint 4** | `T-013` – `T-016` | Sıfır-kopya C-ABI, triple-buffered `MTLBuffer`, Metal 3 & OKLab shader'ları | [`03_rust_c_abi_and_metal3_renderer.md`](../specs/03_rust_c_abi_and_metal3_renderer.md) |
| **Sprint 5** | `T-017` – `T-020` | Tembel `MetalCanvasView`, bellek zırhı/Watchdog, `UIUpdateLink`, Pencil Pro | [`03`](../specs/03_rust_c_abi_and_metal3_renderer.md) & [`04`](../specs/04_ipad_touch_ui_and_multiwindow.md) |
| **Sprint 6** | `T-021` – `T-023` | 4 kaydırma modu/sonsuz tuval, çoklu katman, 4-yönlü split & yüzen PiP | [`04_ipad_touch_ui_and_multiwindow.md`](../specs/04_ipad_touch_ui_and_multiwindow.md) |

---

## SPRINT 1 — Çekirdek Sözleşme & Sinyal İşleme Omurgası (`T-001` – `T-004`)

### `T-001` — Rust Workspace, `ink-contracts` & `ink-math` Çekirdek Bellek Düzeni

- **Bağımlılık Kontrolü:** Yok (Day-1 ilk görev). Öncesinde [CI & Windows Kurulum Rehberi](CI_AND_WINDOWS_TO_IPAD_GUIDE.md) Adım 1 tamamlanmış olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-001` görevini başlatıyorum.
Önce şu dosyaları sırayla oku:
1. `AGENTS.md`, `.agents/rules/architecture.md`, `.agents/rules/ownership.md`
2. `.agents/skills/test-driven-development/SKILL.md` ve `.agents/skills/verification-before-completion/SKILL.md`
3. `docs/CONTRACTS.md` (özellikle `#[repr(C)]` sıcak yol veri yapıları ve bellek hizalama bölümü)
4. `docs/specs/01_ink_math_signal_processing.md` içindeki `T-001` bölümü

Adımlar:
- `main` dalından `feat/imran-T001` dalını aç (`git checkout -b feat/imran-T001`).
- `crates/ink-contracts/` içinde `RawTouchSample`, `CleanSample`, `StrokePoint`, `InkVertex` (56 B / 24 B sözleşme eşleşmesi), `StampInstance` ve `StrokePatchHeader` `#[repr(C)]` yapılarını `docs/CONTRACTS.md` ile birebir hizala; `size_of` ve `align_of` derleme/test güvencelerini yaz.
- `crates/ink-math/` içinde sabit-arena (fixed-arena) sıfır-tahsisli sıcak yol temelini ve `#[deny(clippy::indexing_slicing)]` disiplinini kur.
- TDD uygula: önce başarısız testleri yaz, sonra geçir.
- Tüm doğrulama komutları geçince `docs/TASKBOARD.md`'de `T-001` durumunu `In Review` yap ve `docs/HANDOFF_LOG.md`'ye Dev B'nin `T-024`/`T-025`/`T-033` için kullanacağı kesin `ink-contracts` sürümünü not et.
```
- **Windows Doğrulama Komutu:**
```powershell
cargo fmt --all -- --check; cargo clippy --workspace --all-targets -- -D warnings; cargo test -p ink-contracts -p ink-math
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** **KRİTİK KİLİT AÇICI!** `feat/imran-T001` PR'ı Dev B'nin onayıyla `main`'e merge edildiği anda Dev B'nin `T-024`, `T-025` ve `T-033` görevleri tamamen açılır. `HANDOFF_LOG.md`'ye `ink-contracts` `ABI_VERSION` ve sabit struct boyutlarını yaz.

---

### `T-002` — 3-Kanallı Sinyal Yumuşatma & Ekran-Uzayı Örnek Birleştirme

- **Bağımlılık Kontrolü:** `T-001` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-002` görevini başlatıyorum.
Önce `AGENTS.md`, `.agents/skills/test-driven-development/SKILL.md`, `.agents/skills/verification-before-completion/SKILL.md`, `docs/CONTRACTS.md` ve `docs/specs/01_ink_math_signal_processing.md` içindeki `T-002` bölümünü oku.

Adımlar:
- `main` dalından `feat/imran-T002` dalını aç.
- `crates/ink-math/` altında 3 bağımsız kanallı yumuşatma boru hattını uygula:
  1. `PositionSmoothing`: yerel kuadratik polinom regresyonu (`fit ±30 ms`, 3x3 normal denklemler) + izotropik `OneEuro2D` (`dt >= 1e-6` koruması) + `window ±8.5 ms`
  2. `PressureSmoothing` ve `SpeedSmoothing`: sıfır-fazlı simetrik ağırlıklı `window ±20 ms`
  3. Yakınlaştırmadan bağımsız ekran-uzayı örnek birleştirme (`mergeSpacing = 0.2 pt`, `mergeTimeLimit = 100 ms`)
- Vuruş başlangıç/bitiş sınır durumları, tek nokta ve aynı zaman damgalı örnekler için `proptest` ve deterministik birim testleri yaz.
- Sıcak yolda sıfır heap tahsisi (`Vec` yeniden tahsisi olmadan önceden ayrılmış ring) olduğunu doğrula.
- Testler geçince `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows Doğrulama Komutu:**
```powershell
cargo clippy -p ink-math --all-targets -- -D warnings; cargo test -p ink-math -- --nocapture
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** Dev B'yi bloklamaz; ancak `CleanSample` alanında değişiklik olmadığının teyidini `HANDOFF_LOG.md`'ye tek satır düş.

---

### `T-003` — Gecikmeli Gerçek Basınç Uzlaştırma, 4-Kaynaklı Dinamik Genişlik & Çift Uç Fiziği

- **Bağımlılık Kontrolü:** `T-002` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-003` görevini başlatıyorum.
Önce `.agents/skills/test-driven-development/SKILL.md`, `.agents/skills/verification-before-completion/SKILL.md`, `docs/CONTRACTS.md` ve `docs/specs/01_ink_math_signal_processing.md` içindeki `T-003` bölümünü oku.

Adımlar:
- `main` dalından `feat/imran-T003` dalını aç.
- `crates/ink-math/` içinde şunları eksiksiz uygula:
  - Gecikmeli gerçek basınç uzlaştırma (`realForceWait = 120 ms`, donmamış kuyruk halkası vs. donmuş `chunkSize = 48` parçalar, `estimation_index` ile geriye dönük güncelleme).
  - 4-kaynaklı dinamik genişlik modeli (`force`, `speed`, `forceAndSpeed`: `averageForce=0.25`, `averageSpeed=390 pt/s`, `fastSpeed=1200 pt/s`, `bothSpeedChange=-0.3`, parmak hız-kuvvet sentezi `0.45 -> 0.15`).
  - Uzamsal genişlik türevi kilidi (`|dw/ds| <= 0.3 pt/pt`), `growIn` uç inceltme, `85°/75°` basınç konisi köşe-sivrilme koruyucusu.
  - Çift uç fiziği (`downStroke` cos ve `broadEdge` |cos| + Apple Pencil Pro `rollAngle` dinamiği).
- Tüm sabitleri ve sınır eşiklerini sayısal tolerans testleriyle (`proptest` + köşe spike regresyonu) kilitle.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows Doğrulama Komutu:**
```powershell
cargo clippy -p ink-math --all-targets -- -D warnings; cargo test -p ink-math
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** `StrokePoint` final genişlik alanları ve `chunkSize = 48` kesinleşir; `HANDOFF_LOG.md`'de Dev B'nin `T-025` (kompakt ikili vuruş kodeki) için pre-baked genişlik bayrağı uyumluluğunu teyit et.

---

### `T-004` — Çevrimiçi 3B `(x, y, r)` Ramer–Douglas–Peucker Sadeleştirme

- **Bağımlılık Kontrolü:** `T-003` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-004` görevini başlatıyorum.
Önce `.agents/skills/test-driven-development/SKILL.md`, `.agents/skills/verification-before-completion/SKILL.md` ve `docs/specs/01_ink_math_signal_processing.md` içindeki `T-004` bölümünü oku.

Adımlar:
- `main` dalından `feat/imran-T004` dalını aç.
- `crates/ink-math/` içinde çevrimiçi (online) 3B `(x, y, λ·r)` Ramer–Douglas–Peucker sadeleştiricisini uygula:
  - Yakınlaştırmaya duyarlı tolerans (`screenWhenZoomedIn`, taban `0.2 pt`).
  - Cetvel düz çizgi penceresi kapanışı (ruler straight-line window closure).
  - Basınç büküm noktalarının (pressure inflection points) silinmeden korunması.
- %40+ nokta azaltma oranı ve maksimum geometrik sapma `< tolerance` özelliklerini `proptest` ile kanıtla.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows Doğrulama Komutu:**
```powershell
cargo clippy -p ink-math --all-targets -- -D warnings; cargo test -p ink-math rdp
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** Yok (içsel `ink-math` aşaması); elde edilen nokta azaltma oranını `HANDOFF_LOG.md`'ye yaz.

---

## SPRINT 2 — Eğri/Şerit Üçgenleme, Benchmark & Fırça Motoru (`T-005` – `T-008`)

### `T-005` — Merkez Eğri Uydurma & Öz-Kesişimsiz Değişken Genişlikli Şerit Üçgenleme

- **Bağımlılık Kontrolü:** `T-004` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-005` görevini başlatıyorum.
Önce `.agents/skills/test-driven-development/SKILL.md`, `.agents/skills/verification-before-completion/SKILL.md`, `docs/CONTRACTS.md` ve `docs/specs/01_ink_math_signal_processing.md` içindeki `T-005` bölümünü oku.

Adımlar:
- `main` dalından `feat/imran-T005` dalını aç.
- `crates/ink-math/` içinde:
  - Centripetal Catmull-Rom (`α = 0.5`), Cubic Bézier (`reach = 1/3`), Adaptive Simpson yay-uzunluğu (derinlik 10) ve `kurbo` entegrasyonunu uygula.
  - Öz-kesişimsiz değişken genişlikli şerit (variable-width ribbon) üçgenleyiciyi yaz: sol/sağ ofset normalleri, `fold-trimming` vs. yama kuralı, `45°` keskin dönüş bölme, round/miter birleşimleri, başlangıç/bitiş kapakları.
  - Çıktıyı doğrudan dışarıdan verilen `&mut [InkVertex]` dilimine sıfır-kopya yazacak şekilde tasarla (Metal `MTLBuffer` uyumu!).
- Keskin Z-dönüşleri, sıfır-uzunluklu segmentler ve aşırı basınç değişimlerinde NaN/Inf ve ters sarımlı üçgen üretilmediğini `proptest` ile doğrula.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows Doğrulama Komutu:**
```powershell
cargo clippy -p ink-math --all-targets -- -D warnings; cargo test -p ink-math
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** `StrokeVertex`/`InkVertex` doğrudan üretilebilir duruma gelir; `T-032` vektör PDF export için merkez eğri + kontur dışa aktarım API'sini `HANDOFF_LOG.md`'de Dev B ile paylaş.

---

### `T-006` — Sentetik 240 Hz Kalibrasyon & `criterion` Regresyon Benchmark Paketi

- **Bağımlılık Kontrolü:** `T-005` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-006` görevini başlatıyorum.
Önce `.agents/skills/test-driven-development/SKILL.md`, `.agents/skills/verification-before-completion/SKILL.md` ve `docs/specs/01_ink_math_signal_processing.md` içindeki `T-006` bölümünü oku.

Adımlar:
- `main` dalından `feat/imran-T006` dalını aç.
- `crates/ink-math/` altında CSV/JSON 240 Hz vuruş kayıt yükleyicisini ve sentetik Apple Pencil test senaryolarını oluştur (hızlı çemberler, keskin el yazısı köşeleri, yavaş basınç rampaları, gecikmeli force güncellemeleri, yüksek hızlı savurmalar).
- `crates/ink-math/benches/` altında `criterion` benchmark paketini kur.
- Performans SLA doğrulamasını ekle: ortalama `< 60 µs/sample`, p99 `< 250 µs` (tam boru hattı: `T-002` + `T-003` + `T-004` + `T-005`).
- Benchmark özet rakamlarını `docs/HANDOFF_LOG.md`'ye kaydet ve `docs/TASKBOARD.md` güncelle.
```
- **Windows Doğrulama Komutu:**
```powershell
cargo test -p ink-math; cargo bench -p ink-math -- --quick
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** Sentetik 240 Hz vuruş fikstürlerini (`fixtures/`) Dev B de `T-025` kodek sıkıştırma ve `T-033` CRDT stres testlerinde doğrudan yeniden kullanabilir; dosya yolunu `HANDOFF_LOG.md`'ye yaz.

---

### `T-007` — Birleşik Fırça Motoru (`crates/ink-brushes/`)

- **Bağımlılık Kontrolü:** `T-005` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-007` görevini başlatıyorum.
Önce `.agents/skills/test-driven-development/SKILL.md`, `.agents/skills/verification-before-completion/SKILL.md`, `docs/CONTRACTS.md` ve `docs/specs/02_brushes_geometry_and_sandbox.md` içindeki `T-007` bölümünü oku.

Adımlar:
- `main` dalından `feat/imran-T007` dalını aç.
- `crates/ink-brushes/` içinde tüm çekirdek fırçaları uygula:
  - Fountain / Flow, Ballpoint, Technical / Underline
  - Italic Calligraphy (`broadEdge` + Apple Pencil Pro `rollAngle`)
  - Graphite Pencil (altitude eğim gölgeleme + deterministik 3-turlu LCG konum saçılımı `a=3877, c=29573, m=139968` + instanced `StampInstance` aralığı)
  - Highlighter (çift-doku Porter-Duff bayrağı + düz çizgi kilidi)
  - Textured Watercolor / Soft Brush (`RandomAnglePool` + 5 döndürme modu: `fixed`/`random`/`ahead`/`period`/`fluid`)
  - Dashed / Dotted Pen ve kalıcı olmayan Ephemeral Laser Pointer (nokta + sönümlenen kuyruk)
- Her fırça tipi için deterministik çıktı (aynı seed = bit-birebir aynı `StampInstance`/`InkVertex`) birim testleri yaz.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows Doğrulama Komutu:**
```powershell
cargo clippy -p ink-brushes --all-targets -- -D warnings; cargo test -p ink-brushes
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** `BrushId` / `BrushConfig` serileştirme alanları kesinleşir; Dev B'nin `T-025` (`.lnote` vuruş kodeki) için hangi fırçaların `tilt`/`opacity` saklayacağını `HANDOFF_LOG.md`'de bildir.

---

### `T-008` — Maskeleme Bandı Çalışma Fırçası

- **Bağımlılık Kontrolü:** `T-007` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-008` görevini başlatıyorum.
Önce `.agents/skills/test-driven-development/SKILL.md`, `.agents/skills/verification-before-completion/SKILL.md` ve `docs/specs/02_brushes_geometry_and_sandbox.md` içindeki `T-008` bölümünü oku.

Adımlar:
- `main` dalından `feat/imran-T008` dalını aç.
- `crates/ink-brushes/` içinde Maskeleme Bandı (Masking Tape) çalışma fırçasını uygula:
  - Opak / desenli / dokulu gizle-göster şerit geometrisi, benzersiz `TapeId`, dokunma hit-test sınır kutusu.
  - Tekil dokun-aç/kapa (`toggle_tape`) ve çalışma modu toplu gizle/göster (`set_all_revealed`) durum geçişleri.
- Şerit çakışması, hit-test önceliği ve serileştirme round-trip birim testlerini yaz.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows Doğrulama Komutu:**
```powershell
cargo clippy -p ink-brushes --all-targets -- -D warnings; cargo test -p ink-brushes masking_tape
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** `TapeId` ve görünürlük durumunun `T-042` (Öğrenci Çalışma Ekosistemi) ile nasıl bağlanacağını `HANDOFF_LOG.md`'ye ekle.

---

## SPRINT 3 — 0-ms Geometri, Vektör Silgi & Windows Canlı Laboratuvarı (`T-009` – `T-012`)

### `T-009` — 0-ms Saf Geometrik Otomatik Şekil Tanıma (`DrawnShape`)

- **Bağımlılık Kontrolü:** `T-005` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-009` görevini başlatıyorum.
Önce `.agents/rules/architecture.md` (0 ML ağırlığı kuralı!), `.agents/skills/test-driven-development/SKILL.md`, `.agents/skills/verification-before-completion/SKILL.md` ve `docs/specs/02_brushes_geometry_and_sandbox.md` içindeki `T-009` bölümünü oku.

Adımlar:
- `main` dalından `feat/imran-T009` dalını aç.
- `crates/ink-brushes/` içinde %100 ML-siz, `< 0.5 ms` saf geometrik `DrawnShape` tanıyıcısını uygula:
  - `450 ms` sabit kalma (hold-to-snap stillness) dedektörü (`velocity < ε`).
  - Açık vs. kapalı sınıflandırma; doğru, ok, çember, elips, üçgen, dikdörtgen, dörtgen, düzgün çokgen ve yay (arc) geometrik uydurma (PCA / en küçük kareler çember uydurma + köşe açısı kümeleme).
  - Izgara/açı yapışma (`0°/15°/45°/90°`), canlı önizleme değiştirme ve Undo ile geri alınabilir yapı.
- 10 şekil sınıfı + el yazısı harflerde yanlış pozitif vermeme testlerini ve `< 0.5 ms` süre testini yaz.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows Doğrulama Komutu:**
```powershell
cargo clippy -p ink-brushes --all-targets -- -D warnings; cargo test -p ink-brushes drawn_shape
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** Undo ile geri alınabilir `ReplaceStrokeWithShape` komut payload'ını `HANDOFF_LOG.md`'de Dev B'nin `T-026` Undo motoruyla eşleştir.

---

### `T-010` — 0-ms Saf Geometrik Karala-Sil (`ScribbleToErase`)

- **Bağımlılık Kontrolü:** `T-005` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-010` görevini başlatıyorum.
Önce `.agents/skills/test-driven-development/SKILL.md`, `.agents/skills/verification-before-completion/SKILL.md` ve `docs/specs/02_brushes_geometry_and_sandbox.md` içindeki `T-010` bölümünü oku.

Adımlar:
- `main` dalından `feat/imran-T010` dalını aç.
- `crates/ink-brushes/` içinde ML-siz `ScribbleToErase` dedektörünü uygula (CollaNote'un 1.5–8 sn'lik CoreML donmasını kesinlikle önlemek için saf geometri!):
  - PCA dominant eksen izdüşümü + `>= 5` ileri-geri yön dönüşü (reversal) sayımı.
  - Mevcut mürekkeple kesişim oranı eşiği (`>= 0.75` veya şartnamedeki kesin eşik) ve zarf kutusu (bounding-envelope) doğrulaması.
  - Bitişik el yazısı `m`, `w`, `e`, `u` harflerinde sıfır yanlış pozitif (false positive) testi!
- Birim ve regresyon testlerini geçir, `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows Doğrulama Komutu:**
```powershell
cargo clippy -p ink-brushes --all-targets -- -D warnings; cargo test -p ink-brushes scribble
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** Yok (içsel geometri; `T-011` silgi motorunu besler).

---

### `T-011` — `i_overlay` Vektör Poligon Silgi & `rstar` R*-Tree Uzamsal İndeks / Kement

- **Bağımlılık Kontrolü:** `T-005` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-011` görevini başlatıyorum.
Önce `.agents/skills/test-driven-development/SKILL.md`, `.agents/skills/verification-before-completion/SKILL.md`, `docs/CONTRACTS.md` ve `docs/specs/02_brushes_geometry_and_sandbox.md` içindeki `T-011` bölümünü oku.

Adımlar:
- `main` dalından `feat/imran-T011` dalını aç.
- `crates/ink-eraser/` içinde:
  - `rstar` R*-Tree uzamsal indeksini kur (`100.000` vuruşta `< 10 µs` sorgu hedefi).
  - 3 silgi modunu uygula: Tam-vuruş silgi, hassas vektör dilimleme silgisi (`i_overlay` `OverlayRule::Difference` ile tek vuruşu alttaki PDF/kağıdı bozmadan temiz alt-poligonlara bölme), yalnızca fosforlu filtresi ve basınca duyarlı yarıçap.
  - Serbest/dikdörtgen Kement (Lasso) seçimi (`point-in-polygon` + kısmi vuruş kırpma + genişlik sınırlandırmalı afin dönüşüm matrisi).
- `proptest` ile 10.000 rastgele kesişen vuruş ve delikli poligon üzerinde çökmeme + dejenere poligon güvenliğini kanıtla.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows Doğrulama Komutu:**
```powershell
cargo clippy -p ink-eraser --all-targets -- -D warnings; cargo test -p ink-eraser
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** Silgi bölünmesi sonucu oluşan `SplitStrokeResult` (eski `StrokeId` → yeni alt-vuruşlar) çıktısını `HANDOFF_LOG.md`'de Dev B'nin `T-026` (Undo `SplitStrokeByEraser`) ve `T-033` (CRDT tombstone + add) modülleri için belgele.

---

### `T-012` — Windows Canlı Çizim & A/B Tekrar Oynatma Laboratuvarı (`crates/ink-sandbox/`)

- **Bağımlılık Kontrolü:** `T-006`, `T-007`, `T-009`, `T-010`, `T-011` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-012` görevini başlatıyorum.
Önce `.agents/skills/verification-before-completion/SKILL.md` ve `docs/specs/02_brushes_geometry_and_sandbox.md` içindeki `T-012` bölümünü oku.

Adımlar:
- `main` dalından `feat/imran-T012` dalını aç.
- `crates/ink-sandbox/` içinde `eframe`/`egui` (`--features gui`) tabanlı Windows canlı çizim ve A/B laboratuvarını kur (headless `cargo test --workspace` CI'da kırılmayacak şekilde `gui` özelliğini temiz koru!):
  - Fare / Wacom / dokunmatik ekran ile canlı çizim, fırça seçici, poligon silgi, 0-ms şekil ve karala-sil testi.
  - Kayıtlı 240 Hz CSV/JSON fikstürlerini canlı tekrar oynatma (A/B karşılaştırma: ham vs. yumuşatılmış vs. RDP).
  - Hata ayıklama katmanları (normaller, fold noktaları, kontrol noktaları, `chunkSize=48` sınırları, canlı µs gecikme histogramı).
- Windows'ta uygulamayı derleyip çalıştır, `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows Doğrulama Komutu:**
```powershell
cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; cargo run -p ink-sandbox --features gui
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** **BÜYÜK KİLOMETRE TAŞI (Sprint 3 Sonu)!** Artık Dev B de kendi Windows PC'sinde `cargo run -p ink-sandbox --features gui` açarak çizim üretebilir ve `.lnote` kaydet/aç testlerini gerçek çizimle doğrulayabilir.

---

## SPRINT 4 — Sıfır-Kopya C-ABI, Apple Silicon `MTLBuffer` & Metal 3 Shader'ları (`T-013` – `T-016`)

### `T-013` — Sıfır-Kopya `extern "C"` C-ABI (`crates/ink-ffi/`) & `.xcframework` Paketleme

- **Bağımlılık Kontrolü:** `T-007`, `T-011` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-013` görevini başlatıyorum.
Önce `.agents/rules/architecture.md`, `docs/CONTRACTS.md`, `.agents/skills/test-driven-development/SKILL.md`, `.agents/skills/verification-before-completion/SKILL.md` ve `docs/specs/03_rust_c_abi_and_metal3_renderer.md` içindeki `T-013` bölümünü oku.

Adımlar:
- `main` dalından `feat/imran-T013` dalını aç.
- `crates/ink-ffi/` içinde 240 Hz sıcak yol için tam `extern "C"` köprüsünü uygula (ASLA UniFFI/JSON kullanma!):
  - Opak `*mut InkEngine` yaşam döngüsü, bit-paketli `(offset << 32) | count` delta dönüşleri, panik-sızdırmaz sınır (`catch_unwind` + sınır kontrolleri).
  - `crates/ink-ffi/cbindgen.toml` yapılandırmasını son haline getir, yerel `cbindgen` ile `ink_core.h` üretildiğini doğrula.
  - Gelecek Android JNI `@CriticalNative` + 16 KB ELF (`cdylib`) uyumluluğunu koru.
- PR açtığında `.github/workflows/ios-xcframework.yml` iş akışının `macos-15` üzerinde yeşil geçip `InkCore.xcframework` artifact'ı ürettiğini doğrula!
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **Windows / macOS CI Doğrulama Komutu:**
```powershell
cargo clippy -p ink-ffi --all-targets -- -D warnings; cargo test -p ink-ffi; cbindgen --config crates/ink-ffi/cbindgen.toml --crate ink-ffi --output target/ink_core.h
# PR sonrası GitHub Actions kontrolü:
gh run watch --exit-status
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** **KRİTİK!** `InkCore.xcframework` CI üzerinden otomatik üretilmeye başlar; `apple/InkForgeApp` Swift hedefleri artık hem Dev A'nın sıcak yolunu hem Dev B'nin soğuk yolunu tek XCFramework üzerinden bağlayabilir.

---

### `T-014` — Apple Silicon Birleşik Bellek Üçlü-Tamponlu `.storageModeShared` `MTLBuffer` Halkası

- **Bağımlılık Kontrolü:** `T-013` `main` dalına merge edilmiş ve `ios-xcframework.yml` yeşil olmalı. *(Bu görevden itibaren Scaleway 1-günlük Mac mini veya ortak Mac mini M1/M2 üzerinden Xcode doğrulaması yapılır.)*
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-014` görevini başlatıyorum.
Önce `.agents/rules/architecture.md`, `docs/CONTRACTS.md`, `.agents/skills/verification-before-completion/SKILL.md` ve `docs/specs/03_rust_c_abi_and_metal3_renderer.md` içindeki `T-014` bölümünü oku.

Adımlar:
- `main` dalından `feat/imran-T014` dalını aç.
- `apple/InkForgeApp/Metal/` içinde Apple Silicon Unified Memory üçlü-tamponlu (`3` dilimli) `.storageModeShared` `MTLBuffer` halkasını yaz:
  - Swift `vbuf.contents()` ham işaretçisini doğrudan `ink_push_samples(...)` + `ink_tessellate_into(...)` / `ink_tessellate_ribbon_into(...)` C-ABI fonksiyonlarına geçir (sıfır `memcpy`, sıfır ara dizi, sıfır ARC!).
  - `DispatchSemaphore(value: 3)` ve `MTLCommandBuffer.addCompletedHandler` ile CPU/GPU veri yarışı korumasını kur.
  - FFI çağrı süresi `< 5 ns` / kare senkronizasyonu doğrulama telemetrisini ekle.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **macOS CI / Uzak Mac Doğrulama Komutu:**
```powershell
# Windows'tan PR push -> GitHub macos-15 CI veya Tailscale SSH ile ortak Mac mini:
gh run watch --exit-status
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** `apple/InkForgeApp` proje iskeleti ve Metal köprüsü açılır; Dev B `apple/InkForgeApp/Workspace/` ve `PDF/` klasörlerini aynı Xcode projesi altında bağlamaya başlayabilir.

---

### `T-015` — Metal 3 Shader Paketi (`apple/InkForgeApp/Metal/Shaders.metal`)

- **Bağımlılık Kontrolü:** `T-014` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-015` görevini başlatıyorum.
Önce `.agents/rules/architecture.md`, `docs/CONTRACTS.md` ve `docs/specs/03_rust_c_abi_and_metal3_renderer.md` içindeki `T-015` bölümünü oku.

Adımlar:
- `main` dalından `feat/imran-T015` dalını aç.
- `apple/InkForgeApp/Metal/Shaders.metal` ve pipeline tanımlayıcılarında şu 4 shader boru hattını eksiksiz uygula:
  1. Değişken genişlikli analitik anti-aliased (`fwidth`) vektör şerit shader'ı.
  2. Donanım-instanced damga & nokta-sprite shader'ı (`half4` FP16 çıktı, fragment UV döndürme).
  3. Çift-dokulu tek-geçişli Porter-Duff birleştirici (`texBase` + `texActiveStroke`, `is_null_texture` hızlı yolu ile fosforlu/suluboya alpha birikimini sıfırlama).
  4. Geçici tahmin kuyruğu (predicted tail) & lazer izi katman shader'ı.
- MSL derleme hatası/uyarısı (`xcrun metal`) olmadığını macOS CI / ortak Mac üzerinden doğrula.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **macOS CI / Uzak Mac Doğrulama Komutu:**
```powershell
# Uzak Mac mini SSH üzerinde hızlı MSL sözdizimi kontrolü:
# xcrun -sdk iphoneos metal -c apple/InkForgeApp/Metal/Shaders.metal -o /tmp/Shaders.air
gh run watch --exit-status
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** Yok (içsel Metal render hattı); `T-016` ve `T-017` için temel hazır.

---

### `T-016` — 0-CPU OKLab/HSV Akıllı Gece Modu & Prosedürel Kağıt Metal Shader'ı

- **Bağımlılık Kontrolü:** `T-015` `main` dalına merge edilmiş olmalı; Dev B'nin `T-028` prosedürel şablon parametre sözleşmesi okunmuş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-016` görevini başlatıyorum.
Önce `docs/CONTRACTS.md`, `docs/specs/03_rust_c_abi_and_metal3_renderer.md` (`T-016`) ve Dev B'nin `T-028` kağıt parametre tanımlarını oku.

Adımlar:
- `main` dalından `feat/imran-T016` dalını aç.
- `apple/InkForgeApp/Metal/` içine iki GPU-yerel shader ekle:
  1. 0-CPU OKLab / HSV ton-koruyucu Akıllı Gece Modu shader'ı (kağıdı ve siyah mürekkebi terslerken kırmızı/mavi/yeşil vurguları doğal korur + `isBitmapAllBlack` siyah-kare güvenlik koruması).
  2. Prosedürel vektör kağıt şablon shader'ı (ızgara, nokta, çizgili, Cornell, müzik portesi, izometrik — her yakınlaştırmada sıfır bulanıklık, sıfır PDF doku maliyeti!).
- Renk tersleme birim/referans testlerini ve macOS CI derlemesini geçir, `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **macOS CI / Uzak Mac Doğrulama Komutu:**
```powershell
gh run watch --exit-status
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** Dev B'nin `T-028` prosedürel şablon parametreleri artık doğrudan GPU'da 120 Hz çizilebilir; `HANDOFF_LOG.md`'de uniform struct eşleşmesini teyit et.

---

## SPRINT 5 — Tembel GPU Tuvali, Bellek Zırhı & 1-Kare Dokunma Hattı (`T-017` – `T-020`)

### `T-017` — Tembel `MetalCanvasView`, Çift Katmanlı Karo & `VectorTemporaryLayer`

- **Bağımlılık Kontrolü:** `T-016` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-017` görevini başlatıyorum.
Önce `.agents/rules/architecture.md` ve `docs/specs/03_rust_c_abi_and_metal3_renderer.md` içindeki `T-017` bölümünü oku.

Adımlar:
- `main` dalından `feat/imran-T017` dalını aç.
- `apple/InkForgeApp/Canvas/` ve `Metal/` içinde şunları uygula:
  - Tembel (Lazy) `MetalCanvasView` yaşam döngüsü: Metal dokularını YALNIZCA aktif/dokulu mürekkebi olan görünür sayfalarda ayır, ekran dışına çıkan sayfaları tahliye ederek sayfa başına 20–45 MB VRAM kurtar.
  - Ayrı opak vs. fosforlu render katmanları (`fadeDuration = 0.0 s`).
  - Yakınlaştırma/kaydırma sırasında beyaz parlamayı yok eden `VectorTemporaryLayer` (`16.384 px` / `100 MP` sert güvenlik tavanı).
  - Dışa aktarım için ekran-dışı `SnapshotTarget`.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **macOS CI / Uzak Mac Doğrulama Komutu:**
```powershell
gh run watch --exit-status
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** `SnapshotTarget` hazır olunca Dev B'nin `T-032` bantlı JPEG/PNG ve PDF export modülü yüksek çözünürlüklü tuval şeritlerini doğrudan bu arayüzden okuyabilir (`HANDOFF_LOG.md`'de imzayı paylaş).

---

### `T-018` — Deterministik Bellek Zırhı, `Watchdog 0.4s`, `MainThreadTripwire` & Android GLES3 Paritesi

- **Bağımlılık Kontrolü:** `T-017` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-018` görevini başlatıyorum.
Önce `.agents/rules/architecture.md` ve `docs/specs/03_rust_c_abi_and_metal3_renderer.md` içindeki `T-018` bölümünü oku.

Adımlar:
- `main` dalından `feat/imran-T018` dalını aç.
- `apple/InkForgeApp/Metal/` içinde bellek ve kararlılık zırhını kur:
  - `com.apple.developer.kernel.increased-memory-limit` entitlement + `os_proc_available_memory() / 4` dinamik bitmap bellek tavanı.
  - `Watchdog` (`0.4 s` ana iş parçacığı donma dedektörü), `MainThreadTripwire` (ana iş parçacığı dışı Core Animation çağrısı yakalayıcı) ve `RenderCensus` / `MemoryCensus` canlı telemetri HUD'u.
  - Rust/Swift tarafında temiz `CanvasRenderBackend` parite sözleşmesini netleştir ki gelecekte Android `GLFrontBufferedRenderer` + `GLES32` aynı Rust tamponlarına bağlanabilsin.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **macOS CI / Uzak Mac Doğrulama Komutu:**
```powershell
cargo test --workspace; gh run watch --exit-status
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** `avail/4` bellek bütçesi bilgisini `MemoryBudgetProvider` protokolüyle Dev B'nin `T-029` (`PdfImageShrinker`) ve `T-032` (Bantlı Export) servislerine aç.

---

### `T-019` — Doğrudan `UIResponder` `InkTouchView` & iOS 18+ `UIUpdateLink` 1-Kare Düşük Gecikme Hattı

- **Bağımlılık Kontrolü:** `T-017` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-019` görevini başlatıyorum.
Önce `.agents/rules/architecture.md` (`<= 8.33 ms` 1-kare ProMotion bütçesi!), `docs/CONTRACTS.md` ve `docs/specs/04_ipad_touch_ui_and_multiwindow.md` içindeki `T-019` bölümünü oku.

Adımlar:
- `main` dalından `feat/imran-T019` dalını aç.
- `apple/InkForgeApp/Input/` içinde `UIGestureRecognizer` gecikmesini tamamen atlayan doğrudan `UIResponder` `InkTouchView` bileşenini yaz:
  - 240 Hz `coalescedTouches` toplu (batched) FFI aktarımı.
  - `predictedTouches` yalnızca geçici katmana çizilir, ASLA belgeye kaydedilmez.
  - `touchesEstimatedPropertiesUpdated` (`estimationUpdateIndex`) → Rust `update_force()`.
  - `if #available(iOS 18.0, *)` ile `UIUpdateLink` (`wantsLowLatencyEventDispatch = true`, `wantsImmediatePresentation = true`, `CAFrameRateRange(80..120)`), iPadOS 17 için `CADisplayLink` geriye dönük yedek.
  - Örnekten cama (sample-to-glass) gecikme telemetrisi.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **macOS CI / Fiziksel iPad Doğrulama:**
```powershell
gh run watch --exit-status
# Ortak Mac mini + USB iPad: Xcode Metal System Trace + 240 fps ağır çekim doğrulaması (<= 8.33 ms)
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** **İLK GERÇEK 120 Hz iPad ÇİZİMİ!** `HANDOFF_LOG.md`'ye TestFlight sürüm numarasını ve gerçek iPad gecikme ölçüm sonucunu ekle.

---

### `T-020` — `PalmRejectionEngine` & Apple Pencil Pro Tam Entegrasyonu

- **Bağımlılık Kontrolü:** `T-019` `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-020` görevini başlatıyorum.
Önce `docs/specs/04_ipad_touch_ui_and_multiwindow.md` içindeki `T-020` bölümünü oku.

Adımlar:
- `main` dalından `feat/imran-T020` dalını aç.
- `apple/InkForgeApp/Input/` içinde:
  - `PalmRejectionEngine`: yapılandırılabilir `majorRadius` eşikleri (`62 / 72 / 82 pt`), otomatik "kalem-görüldü" parmak kilidi, iki parmakla Geri Al (Undo) / üç parmakla İleri Al (Redo) dokunuşları.
  - `UIPencilInteractionDelegate`: Double-Tap geçişi, **Apple Pencil Pro Squeeze** → dairesel `ArcMenuView` (genişlik/renk yayları), **Hover** (`UIHoverGestureRecognizer` fırça önizlemesi) ve **`rollAngle`** fıçı dönüşü aktarımı.
  - `DevicePpi` fiziksel 1:1 cm/inç cetvel kalibrasyonu.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **macOS CI / Uzak Mac Doğrulama Komutu:**
```powershell
gh run watch --exit-status
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** İki/üç parmak Undo/Redo tetikleyicilerini Dev B'nin `T-026` komut yığını delegesine bağla.

---

## SPRINT 6 — Görünüm Modları, Çoklu Katman & Çoklu Pencere Deneyimi (`T-021` – `T-023`)

### `T-021` — 4 Görünüm/Kaydırma Modu, Sonsuz Tuval, Sayfa Kenar Genişletme & Zoom Kilidi

- **Bağımlılık Kontrolü:** `T-019` ve Dev B'nin `T-024` (`.lnote` sayfa modeli) `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-021` görevini başlatıyorum.
Önce `docs/specs/04_ipad_touch_ui_and_multiwindow.md` içindeki `T-021` bölümünü oku.

Adımlar:
- `main` dalından `feat/imran-T021` dalını aç.
- `apple/InkForgeApp/Canvas/` içinde 4 görünüm/kaydırma modunu uygula:
  - Dikey Sürekli, Yatay Sürekli, Tek Sayfa (opsiyonel 3B sayfa çevirme), Sonsuz Tuval (karolu sanal koordinat uzayı).
  - Sayfa Kenar Genişletme (Extend Page: PDF'leri bozmadan etrafına ek not boşluğu).
  - Yaylı Pull-to-Add-Page (çekerek yeni sayfa ekleme) göstergesi.
  - Zoom Kilidi (Zoom Lock) ve hızlı yakınlaştırma önayarları (`100%`, `Genişliğe Sığdır`, `Sayfaya Sığdır`).
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **macOS CI / Uzak Mac Doğrulama Komutu:**
```powershell
gh run watch --exit-status
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** Sayfa marjı genişletme (`pageInsets`) ve sonsuz tuval karo sınırlarını `T-024` `basenote.json` / `.lpage` metadata alanlarıyla hizala.

---

### `T-022` — Çoklu Katman Birleştirici (Multi-Layer Compositor) & Katman Yönetimi UI

- **Bağımlılık Kontrolü:** `T-017` ve Dev B'nin `T-026` (Undo/Redo `AddLayer`/`MergeLayers`) `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-022` görevini başlatıyorum.
Önce `docs/CONTRACTS.md` ve `docs/specs/04_ipad_touch_ui_and_multiwindow.md` içindeki `T-022` bölümünü oku.

Adımlar:
- `main` dalından `feat/imran-T022` dalını aç.
- `apple/InkForgeApp/Canvas/` içinde sayfa başı çoklu katman yığını (PDF alt katmanı + kullanıcı mürekkep katmanları) ve GPU birleştirme sırasını uygula.
- Katman yönetimi arayüzünü kur: ekle, sürükle-sırala, yeniden adlandır, görünürlük aç/kapa, opaklık kaydırıcısı, kilitle, alta birleştir (merge-down) ve çoğalt (duplicate).
- Her katman işleminin Dev B'nin `T-026` Undo/Redo komutlarıyla geri alınabilir olduğunu doğrula.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **macOS CI / Uzak Mac Doğrulama Komutu:**
```powershell
gh run watch --exit-status
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** Katman birleştirme ve sıralama olaylarının `T-033` CRDT katman kimlikleriyle uyumunu `HANDOFF_LOG.md`'de teyit et.

---

### `T-023` — 4-Yönlü Uygulama İçi Bölünmüş Ekran, iPadOS Çoklu Pencere & Yüzen Çalışma PiP

- **Bağımlılık Kontrolü:** `T-021`, `T-022` ve Dev B'nin `T-027` Çalışma Alanı (Workspace) `main` dalına merge edilmiş olmalı.
- **Kopyala-Yapıştır Antigravity Başlangıç Promptu:**
```text
Dev A (İmran) olarak `T-023` görevini başlatıyorum.
Önce `docs/specs/04_ipad_touch_ui_and_multiwindow.md` içindeki `T-023` bölümünü oku.

Adımlar:
- `main` dalından `feat/imran-T023` dalını aç.
- `apple/InkForgeApp/Canvas/` içinde:
  - Esnek yatay/dikey 4-yönlü bölünmüş ekran (aynı belgeyi iki ayrı bölmede açan "Reading in Duplicate" dahil; ilk temasta otomatik kalem odağı).
  - Çoklu sekme belge çubuğu ve iPadOS `UIApplicationSupportsMultipleScenes` (`SceneDelegate`) Stage Manager çoklu pencere desteği.
  - Sürüklenebilir ve ekran kenarına katlanabilir Yüzen Çalışma Tarayıcısı (`WKWebView`) + Yüzen Video/YouTube PiP oynatıcısı + Kement yüzen eylem çubuğu.
- Aynı belgenin 2 bölmesinde eşzamanlı çizim yapıldığında bellek/CRDT yarış koşulu olmadığını doğrula.
- `docs/TASKBOARD.md` ve `docs/HANDOFF_LOG.md` güncelle.
```
- **macOS CI / Uzak Mac Doğrulama Komutu:**
```powershell
gh run watch --exit-status
```
- **Dev B'ye El Değiştirme Tetikleyicisi:** Dev A'nın tüm 23 görevi (`T-001`..`T-023`) tamamlanır! Dev B ile birlikte son uçtan uca iPad TestFlight entegrasyon ve 240 fps gecikme kabul testine geçin.
