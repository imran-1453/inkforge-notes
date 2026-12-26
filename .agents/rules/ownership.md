---
description: Strict zero-collision directory and task ownership map for Dev A (İmran / @imran-1453), Dev B (Süleyman / @Suleyman-k), and Shared Contracts/Infrastructure.
---

# Sıfır-Çakışmalı Sahiplik Haritası (`ownership.md`)

İki geliştiricinin (ve iki AI oturumunun) birbirinin dosyalarını ezmeden tam paralel çalışması için aşağıdaki dizin ve görev sınırları **bağlayıcıdır**. Bu tablo [`.github/CODEOWNERS`](../../.github/CODEOWNERS) ve [`.github/workflows/pr-guard.yml`](../../.github/workflows/pr-guard.yml) ile birebir eşleşir.

## 1. Dizin Sahiplik Tablosu

| Alan / Dizin | Sahip | Görev Aralığı | Değişiklik Yetkisi |
|---|---|---|---|
| `crates/ink-math/` | **Dev A (İmran)** | `T-001`..`T-006` | Dev A (PR incelemesi Dev B) |
| `crates/ink-brushes/` | **Dev A (İmran)** | `T-007`..`T-010` | Dev A (PR incelemesi Dev B) |
| `crates/ink-eraser/` | **Dev A (İmran)** | `T-011` | Dev A (PR incelemesi Dev B) |
| `crates/ink-sandbox/` | **Dev A (İmran)** | `T-012` | Dev A (PR incelemesi Dev B) |
| `crates/ink-ffi/src/hot_path.rs`, `crates/ink-ffi/cbindgen.toml` | **Dev A (İmran)** | `T-013`..`T-014` | Dev A (240 Hz `extern "C"` sıcak yol) |
| `scripts/build_xcframework.sh`, `scripts/build_android_so.sh` | **Dev A (İmran)** | `T-013` | Dev A |
| `apple/InkForgeApp/Canvas/` | **Dev A (İmran)** | `T-017`, `T-021`, `T-022`, `T-023` | Dev A |
| `apple/InkForgeApp/Metal/` | **Dev A (İmran)** | `T-014`..`T-018` | Dev A |
| `apple/InkForgeApp/Input/` | **Dev A (İmran)** | `T-019`, `T-020` | Dev A |
| `apple/InkForgeApp/HUD/`, `apple/InkForgeApp/Export/` | **Dev A (İmran)** | `T-018`, `T-020`..`T-023` | Dev A |
| `apple/InkForgeTests/DevA/` | **Dev A (İmran)** | `T-014`..`T-023` | Dev A (Metal/Canvas/Input testleri) |
| `crates/ink-doc/` | **Dev B (Süleyman)** | `T-024`..`T-026`, `T-032` | Dev B (PR incelemesi Dev A) |
| `crates/ink-storage/` | **Dev B (Süleyman)** | `T-027`, `T-028` | Dev B (PR incelemesi Dev A) |
| `crates/ink-crdt/` | **Dev B (Süleyman)** | `T-033` | Dev B (PR incelemesi Dev A) |
| `crates/ink-sync/` | **Dev B (Süleyman)** | `T-034`..`T-036` | Dev B (PR incelemesi Dev A) |
| `crates/ink-study/` | **Dev B (Süleyman)** | `T-039`, `T-041`, `T-042` | Dev B (PR incelemesi Dev A) |
| `crates/ink-ffi/src/cold_path.rs` | **Dev B (Süleyman)** | `T-024`..`T-042` | Dev B (`UniFFI` soğuk yol köprüsü) |
| `apple/InkForgeApp/Workspace/`, `Library/`, `Document/` | **Dev B (Süleyman)** | `T-027`, `T-028`, `T-032` | Dev B |
| `apple/InkForgeApp/PDF/` | **Dev B (Süleyman)** | `T-029`, `T-031`, `T-032` | Dev B |
| `apple/InkForgeApp/OfficeConvert/`, `Office/` | **Dev B (Süleyman)** | `T-030` | Dev B |
| `apple/InkForgeApp/Sync/` | **Dev B (Süleyman)** | `T-034`..`T-035` | Dev B |
| `apple/InkForgeApp/Collab/` | **Dev B (Süleyman)** | `T-036` | Dev B (Canlı işbirliği istemcisi & ses odası) |
| `apple/InkForgeApp/TransferViaHTTP/` | **Dev B (Süleyman)** | `T-036` | Dev B (LAN Wi-Fi Bonjour HTTP aktarımı) |
| `apple/InkForgeApp/AudioAI/`, `Audio/` | **Dev B (Süleyman)** | `T-037`..`T-041` | Dev B |
| `apple/InkForgeApp/Study/` | **Dev B (Süleyman)** | `T-042` | Dev B |
| `apple/Extensions/` (`ThumbnailExtension/`, `LiveActivityExtension/`) | **Dev B (Süleyman)** | `T-027`, `T-037` | Dev B |
| `apple/InkForgeTests/DevB/` | **Dev B (Süleyman)** | `T-027`..`T-042` | Dev B (PDF/Office/Sync/Audio/Study testleri) |
| **`crates/ink-contracts/`** | **ORTAK (Dev A + Dev B)** | Tüm Fazlar | **ÇİFT ONAY ZORUNLU (`contract/*` dalı)** |
| **`docs/CONTRACTS.md`** | **ORTAK (Dev A + Dev B)** | Tüm Fazlar | **ÇİFT ONAY ZORUNLU (`contract/*` dalı)** |
| `crates/ink-ffi/{Cargo.toml,src/lib.rs,src/bin/}` | **ORTAK (Altyapı — Dondurulmuş)** | Tüm Fazlar | **ÇİFT ONAY ZORUNLU** |
| `apple/project.yml`, `apple/InkForgeApp/{Info.plist,InkForgeApp.entitlements,InkForgeApp.swift}` | **ORTAK (Altyapı)** | Tüm Fazlar | **ÇİFT ONAY ZORUNLU** |
| `apple/InkForgeApp/App/`, `apple/InkForgeUITests/` | **ORTAK (Birleştirme)** | `T-043` ve sonrası | **ÇİFT ONAY ZORUNLU (`integration/*` dalı)** |
| `Cargo.toml`, `Cargo.lock`, `.cargo/config.toml`, `.github/*`, `.agents/*`, `.claude/*`, `.codex/*`, `AGENTS.md`, `CLAUDE.md` | **ORTAK (Altyapı)** | Altyapı | **ÇİFT ONAY ZORUNLU** |
| `docs/TASKBOARD.md` | **ORTAK (Satır Bazlı)** | Tüm Fazlar | Her PR yalnızca kendi `T-XXX` satırını `Done` yapar (ortak sayaç yok) |
| `docs/handoff/` | **ORTAK (Görev Başına Yeni Dosya)** | Tüm Fazlar | Her görev yalnızca kendi yeni `docs/handoff/T-XXX.md` dosyasını oluşturur (0 çakışma) |

## 2. Çakışma Önleme Kuralları

1. **Karşı Dizine Dokunma Yasağı:** Dev A'nın bir PR'ı `crates/ink-doc/` veya `apple/InkForgeApp/PDF/` altında dosya değiştiremez; Dev B'nin bir PR'ı `crates/ink-math/` veya `apple/InkForgeApp/Metal/` altında dosya değiştiremez. `.github/workflows/pr-guard.yml` her PR'da bu kuralı otomatik denetler.
   - **Tek istisna `integration/TXXX-*` dalıdır:** iki geliştiricinin yazdığı parçaları uygulamada birbirine bağlamak için iki tarafın uygulama dosyalarına ve `apple/InkForgeApp/{InkForgeApp.swift,App/}`, `apple/project.yml` dosyalarına dokunabilir. Sözleşme, Cargo, talimat ve playbook dosyalarına dokunamaz. Yeni özellik yazmak için kullanılmaz; her iki geliştirici onaylar.
2. **Sözleşme Önce Gelir (Contract-First):** İki taraf arasında yeni bir alan, enum varyantı veya FFI fonksiyonu gerekiyorsa:
   - Önce küçük, izole bir `contract/TXXX-...` PR'ı ile `docs/CONTRACTS.md` + `crates/ink-contracts/` güncellenir.
   - Hem İmran (`@imran-1453`) hem Süleyman (`@Suleyman-k`) açıkça onaylayıp `main`'e merge ettikten sonra her iki taraf kendi dalını `main` üzerine rebase edip paralel geliştirmeye devam eder.
3. **Mock / Stub İzolasyonu:** `crates/ink-contracts/` Day-0 itibarıyla kilitli olduğundan Dev A (`T-001`) ve Dev B (`T-024`) ilk dakikadan itibaren `%100` paralel başlar.
4. **Sıcak Yol / Soğuk Yol Tek Staticlib Ayrımı (`crates/ink-ffi/`):**
   - `crates/ink-ffi/Cargo.toml` ve `crates/ink-ffi/src/lib.rs` tüm 9 çekirdek crate ve `uniffi` ile önceden kablolanmıştır (ortak/dondurulmuş).
   - `crates/ink-ffi/src/hot_path.rs` (240 Hz `extern "C"`): **Dev A** münhasıran sahibidir.
   - `crates/ink-ffi/src/cold_path.rs` (`UniFFI` belge/sync/study köprüsü): **Dev B** münhasıran sahibidir.
5. **XcodeGen Sıfır `.pbxproj` Çakışması:** `apple/*.xcodeproj/` Git'e commit edilmez (`.gitignore`). Yeni Swift dosyaları `apple/project.yml` klasör taramasıyla otomatik dahil edilir.
6. **Görev Numaralandırma Sabitliği:**
   - **Dev A (İmran / `@imran-1453`):** `T-001` .. `T-023` (23 görev)
   - **Dev B (Süleyman / `@Suleyman-k`):** `T-024` .. `T-042` (19 görev)
   - **Ortak:** `T-043` (uygulamayı birleştirme; Dev A yürütür, iki geliştirici onaylar)
   - Toplam: **43 görev** (`docs/TASKBOARD.md` ile birebir eşleşir).
