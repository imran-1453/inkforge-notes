---
name: verification-before-completion
description: Mandatory pre-completion verification gate for inkforge-notes. Run fresh commands and read actual output BEFORE claiming any task T-001..T-042 is complete, opening a PR, or updating TASKBOARD.md / HANDOFF_LOG.md.
---

# Verification Before Completion (`inkforge-notes`)

> **Demir Kural:** Taze çalıştırılmış komut çıktısı olmadan **"tamamlandı", "geçiyor", "hazır" veya "düzeltildi"** deme. Önceki çalıştırmalara veya tahmine güvenmek yasaktır.

## Zorunlu 5 Adımlı Çıkış Kapısı (Exit Gate)

### 1. Rust Çekirdek Doğrulaması (Windows / Linux)
Değişiklik hangi crate'te olursa olsun son adım olarak sırayla çalıştır ve **exit code = 0** olduğunu doğrula:
```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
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

### 5. Görev Tahtası & Devir Günlüğü Güncellemesi
- `docs/TASKBOARD.md` içinde yalnızca kendi `T-XXX` satırını güncelle (`In Review` / `Done`).
- `docs/HANDOFF_LOG.md` en üstüne standart şablonla devir kaydı ekle (değişen dosyalar, koşulan komutlar ve gerçek sonuç sayıları, karşı geliştiriciye sonraki adım).

## Yasak İfadeler (Kanıt Olmadan)
- "Testler muhtemelen geçer" -> **YASAK**
- "Aynı mantık, çalışacaktır" -> **YASAK**
- "Az önce çalıştırmıştım, son küçük düzenlemeden sonra bozulmamıştır" -> **YASAK** (son düzenlemeden sonra yeniden çalıştır!)
