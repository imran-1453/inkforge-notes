---
description: Strict zero-collision directory and task ownership map for Dev A (İmran / @imran), Dev B (Süleyman / @suleyman), and Shared Contracts.
---

# Sıfır-Çakışmalı Sahiplik Haritası (`ownership.md`)

İki geliştiricinin (ve iki Antigravity oturumunun) birbirinin dosyalarını ezmeden tam paralel çalışması için aşağıdaki dizin ve görev sınırları **bağlayıcıdır**.

## 1. Dizin Sahiplik Tablosu

| Alan / Dizin | Sahip | Görev Aralığı | Değişiklik Yetkisi |
|---|---|---|---|
| `crates/ink-math/` | **Dev A (Imran)** | `T-001`..`T-006` | Dev A (PR incelemesi Dev B) |
| `crates/ink-brushes/` | **Dev A (Imran)** | `T-007`..`T-010` | Dev A (PR incelemesi Dev B) |
| `crates/ink-eraser/` | **Dev A (Imran)** | `T-011` | Dev A (PR incelemesi Dev B) |
| `crates/ink-sandbox/` | **Dev A (Imran)** | `T-012` | Dev A (PR incelemesi Dev B) |
| `crates/ink-ffi/` | **Dev A (Imran)** | `T-013`..`T-014` | Dev A *(soğuk yol UniFFI eklemeleri Dev B ile koordineli)* |
| `apple/InkForgeApp/Canvas/` | **Dev A (Imran)** | `T-017`, `T-021`, `T-022`, `T-023` | Dev A |
| `apple/InkForgeApp/Metal/` | **Dev A (Imran)** | `T-014`..`T-018` | Dev A |
| `apple/InkForgeApp/Input/` | **Dev A (Imran)** | `T-019`, `T-020` | Dev A |
| `crates/ink-doc/` | **Dev B (Süleyman)** | `T-024`..`T-026`, `T-032` | Dev B (PR incelemesi Dev A) |
| `crates/ink-storage/` | **Dev B (Süleyman)** | `T-027`, `T-028` | Dev B (PR incelemesi Dev A) |
| `crates/ink-crdt/` | **Dev B (Süleyman)** | `T-033` | Dev B (PR incelemesi Dev A) |
| `crates/ink-sync/` | **Dev B (Süleyman)** | `T-034`..`T-036` | Dev B (PR incelemesi Dev A) |
| `crates/ink-study/` *(ve opsiyonel `ink-ocr-prep/`, `ink-math-cas/`)* | **Dev B (Süleyman)** | `T-039`, `T-041`, `T-042` | Dev B (PR incelemesi Dev A) |
| `apple/InkForgeApp/Workspace/` | **Dev B (Süleyman)** | `T-027`, `T-028`, `T-032` | Dev B |
| `apple/InkForgeApp/PDF/` | **Dev B (Süleyman)** | `T-029`, `T-031`, `T-032` | Dev B |
| `apple/InkForgeApp/OfficeConvert/` | **Dev B (Süleyman)** | `T-030` | Dev B |
| `apple/InkForgeApp/AudioAI/` | **Dev B (Süleyman)** | `T-037`..`T-041` | Dev B |
| `apple/InkForgeApp/Study/` | **Dev B (Süleyman)** | `T-042` | Dev B |
| `apple/Extensions/` (`ThumbnailExtension/`, `LiveActivityExtension/`) | **Dev B (Süleyman)** | `T-027`, `T-037` | Dev B |
| **`crates/ink-contracts/`** | **ORTAK (Dev A + Dev B)** | Tüm Fazlar | **ÇİFT ONAY ZORUNLU** |
| **`docs/CONTRACTS.md`** | **ORTAK (Dev A + Dev B)** | Tüm Fazlar | **ÇİFT ONAY ZORUNLU** |
| `docs/TASKBOARD.md`, `docs/HANDOFF_LOG.md` | **ORTAK (Append / Satır Güncelleme)** | Tüm Fazlar | Her PR yalnızca kendi `T-XXX` satırını ve en üste yeni handoff bloğunu ekler |
| `Cargo.toml`, `.cargo/config.toml`, `.github/workflows/*` | **ORTAK** | Altyapı | Bağımlılık veya CI kapısı ekleyen PR'da karşı taraf onayı |

## 2. Çakışma Önleme Kuralları

1. **Karşı Dizine Dokunma Yasağı:** Dev A'nın bir PR'ı `crates/ink-doc/` veya `apple/InkForgeApp/PDF/` altında dosya değiştiremez; Dev B'nin bir PR'ı `crates/ink-math/` veya `apple/InkForgeApp/Metal/` altında dosya değiştiremez.
2. **Sözleşme Önce Gelir (Contract-First):** İki taraf arasında yeni bir alan, enum varyantı veya FFI fonksiyonu gerekiyorsa:
   - Önce küçük, izole bir `contract/TXXX-...` PR'ı ile `docs/CONTRACTS.md` + `crates/ink-contracts/` güncellenir.
   - Hem İmran (`@imran`) hem Süleyman (`@suleyman`) onaylayıp `main`'e merge ettikten sonra her iki taraf kendi dalını `main` üzerine rebase edip paralel geliştirmeye devam eder.
3. **Mock / Stub İzolasyonu:** Dev B, Dev A henüz `ink-math`/`Metal` katmanını tamamlamadan kendi görevlerini (`T-024`..`T-042`) `crates/ink-contracts/` tipleri ve sentetik stroke fikstürleriyle `%100` bağımsız geliştirir ve test eder.
4. **Sıcak Yol / Soğuk Yol FFI Ayrımı (`crates/ink-ffi/`):**
   - `crates/ink-ffi/src/hot_path.rs` (240 Hz `extern "C"`): **Dev A** sahibidir.
   - `crates/ink-ffi/src/cold_path.rs` (UniFFI belge/sync/study köprüsü): **Dev B** sahibidir; `lib.rs` yalnızca iki modülü dışa aktarır.
5. **Görev Numaralandırma Sabitliği:**
   - **Dev A (İmran / `@imran`):** `T-001` .. `T-023` (23 görev)
   - **Dev B (Süleyman / `@suleyman`):** `T-024` .. `T-042` (19 görev)
   - Toplam: **42 görev** (`docs/TASKBOARD.md` ile birebir eşleşir).
