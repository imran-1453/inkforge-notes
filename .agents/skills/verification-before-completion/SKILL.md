---
name: verification-before-completion
description: Mandatory pre-completion verification gate for /swarm code-verifier and handoff-releaser workers (model from .agents/model-policy.json) in inkforge-notes. Run fresh commands and read actual output BEFORE approving any task T-001..T-043, updating TASKBOARD.md / docs/handoff/T-XXX.md, or opening a PR via gh pr create.
---

# Verification Before Completion (`inkforge-notes`)

> **`/swarm` Rolü & Model:** Bu beceriyi **`code-verifier`** (salt-okunur onay öncesi) ve **`handoff-releaser`** (final PR yayını öncesi) (modeller: [`.agents/model-policy.json`](../../model-policy.json) -> `role_tiers`) zorunlu olarak yükler. Üst akış: [`swarm-task-execution`](../swarm-task-execution/SKILL.md) ve [`swarm-handoff-sync`](../swarm-handoff-sync/SKILL.md).
>
> **Demir Kural:** Taze çalıştırılmış komut çıktısı olmadan **"tamamlandı", "geçiyor", "hazır", "onaylandı" veya "düzeltildi"** deme. Önceki çalıştırmalara veya tahmine güvenmek yasaktır.

## Zorunlu 6 Adımlı Çıkış Kapısı (Exit Gate)

### 1. Rust Çekirdek Doğrulaması (Windows / Linux)
Değişiklik hangi crate'te olursa olsun son adım olarak sırayla çalıştır ve **exit code = 0** olduğunu doğrula:
```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test --release -p ink-ffi
```
Performans/sıcak-yol görevlerinde (`T-002`..`T-011`, `T-013`, `T-025`) ek olarak ilgili benchmark/property testini çalıştır:
```powershell
cargo bench -p <crate> -- --test
```

### 2. Mimari ve Sahiplik Denetimi
- `git status` ve `git diff --stat` çalıştırarak:
  - Yalnızca kendi sahiplik dizinindeki dosyalara dokunduğunu doğrula (`.agents/rules/ownership.md`).
  - `crates/ink-contracts/` veya `docs/CONTRACTS.md` değiştiyse bunun kasıtlı ve çift-onay gerektiren bir `contract/` PR'ı olduğunu işaretle.
  - Sıcak yol crate'lerinde (`ink-math`, `ink-brushes`, `ink-eraser`, `ink-ffi`) `UniFFI`, JSON, `wgpu`, `.unwrap()` veya kontrolsüz heap tahsisi eklenmediğini kontrol et.
  - Hiçbir API anahtarı, token, `.env`, geçici log veya üçüncü parti kopya kodun staging alanına girmediğini doğrula.

### 3. Spesifikasyon Kabul Kriterleri Kontrolü
- İlgili `docs/specs/0X_*.md` içindeki **"TDD Test Planı & Kabul Kriterleri"** bölümünü madde madde kontrol et.
- Karşılanmayan tek bir madde varsa görevi `Done` yapma; eksiği tamamla veya blokajı açıkça raporla.

### 4. Swift / Apple Dosyaları (Eğer Değiştiyse)
- Windows'ta Swift/Metal derlenemiyorsa bunu açıkça belirt ("Windows ortamında Swift/Metal yerel derlemesi yapılamadı; `.github/workflows/ios-xcframework.yml` / `macos-15` CI çalıştırması gerekir") — asla "derleniyor" diye varsayma!

### 5. Ekranda Deneme ve Uygulamaya Bağlantı
- **Ekranda deneme:** Görev kullanıcının gördüğü bir şeyi değiştiriyorsa derlenmesi ve testlerin geçmesi yetmez. Uygulamayı aç, özelliği kullanıcı gibi dene ve ekran görüntüsüne bakıp sonucu değerlendir (ör. üçgen gerçekten üçgen görünüyor mu, silgi sürüklerken siliyor mu):
  - Windows laboratuvarı: `cargo run --locked -p ink-sandbox --features gui`. Fırça, şekil veya silgi değiştiyse önce burada dene.
  - iPad: PR'daki `ios-xcframework` çalışmasının `ipad-screenshots` çıktısını indir ve resimlere bak (`gh run download <RUN_ID> -n ipad-screenshots`). Yeni ekranın görüntüsünü görevin testi ekler (`XCTAttachment`, `lifetime = .keepAlways`). Kalem hissi ve gecikme için ortak Mac mini veya fiziksel iPad gerekir.
- iPad görüntüsü PR açıldıktan sonra oluşur. Bu yüzden iPad işinde PR taslak açılır (`gh pr create --draft`), görüntüye bakılır, sonuç devir dosyasına yazılır, görev satırı o zaman `Done` olur ve PR hazır yapılır (`gh pr ready`).
- Bu ortamda ekranı açamıyorsan "denendi" deme. Denenecek adımları geliştiriciye yaz ve onun sonucu gelmeden görevi `Done` yapma.
- **Uygulamaya bağlantı:** Yazılan özelliğe uygulamanın içinden ulaşılabildiğini doğrula. Ulaşılamıyorsa devir dosyasına `BAĞLANMADI` yaz ve bağlayacak `T-XXX` görevini belirt. Bağlama bu görevin kapsamındaysa veya bağlayacak görev yoksa `Done` yapma, geliştiriciye bildir.
- `T-043` bittikten sonra ana ekranı olan her özellik kendi görevinde bağlanır; `BAĞLANMADI` yalnızca karşı geliştiricinin dosyası gerekiyorsa yazılır. İki tarafın dosyasına birden dokunan bağlama işi `integration/TXXX-*` dalında yapılır.
- `Uygulamaya Bağlantı` ve `Ekranda Deneme` satırlarını `python tools/validate_tasks.py` denetler; eksikse CI geçmez.

### 6. Görev Tahtası, Devir Günlüğü & Otomatik PR (`handoff-releaser`)
- `code-verifier` 0 kusur doğrulayınca `@handoff-releaser [approved]` ile devreder.
- `handoff-releaser`, [`swarm-handoff-sync`](../swarm-handoff-sync/SKILL.md) **Bölüm A** protokolünü uygular:
  - `docs/TASKBOARD.md` içinde yalnızca kendi `T-XXX` satırını `Done` olarak güncelle (paylaşımlı sayaç satırı yoktur).
  - Göreve özel yeni **`docs/handoff/T-XXX.md`** devir dosyasını oluştur (değişen dosyalar, yeni kamuya açık API/çağrı örnekleri, taze komut çıktıları, açılan sonraki görev).
  - `feat/<imran|suleyman>-TXXX-<kisa-ad>` dalında yalnızca açık dosya yollarıyla (`git add <dosyalar>`, `git add -A` yasak!) commit + `git push` + `gh pr create` ile PR aç.

## Yasak İfadeler (Kanıt Olmadan)
- "Testler muhtemelen geçer" -> **YASAK**
- "Aynı mantık, çalışacaktır" -> **YASAK**
- "Az önce çalıştırmıştım, son küçük düzenlemeden sonra bozulmamıştır" -> **YASAK** (son düzenlemeden sonra yeniden çalıştır!)
