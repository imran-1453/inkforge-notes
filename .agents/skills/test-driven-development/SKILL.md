---
name: test-driven-development
description: Lean Red-Green-Refactor TDD discipline tailored for inkforge-notes Rust crates and Swift bridges. Use before implementing any new algorithm, math filter, brush, polygon eraser, binary codec, undo command, or CRDT rule.
---

# Test-Driven Development (`inkforge-notes`)

> **Demir Kural:** Testi yazmadan üretim algoritması yazma. Kırmızı (başarısız) olduğunu görmediğin bir testin gerçekten doğru şeyi doğruladığını bilemezsin.

## Yalın Kırmızı → Yeşil → Refactor Döngüsü

### 1. RED — Tek Odaklı Başarısız Test Yaz
- İlgili görevin (`docs/specs/01..08.md`) ve sözleşmenin (`docs/CONTRACTS.md`) tek bir davranışını seç.
- Net isimli bir birim testi (`#[test]`) veya özellik testi (`proptest!`) yaz:
  - Matematik (`ink-math`): analitik referans (ör. parabolde `fit ±30 ms` sıfır faz gecikmesi, `|dw/ds| <= 0.3`, `3D RDP` basınç bükülme noktasını korur).
  - Geometri (`ink-brushes`, `ink-eraser`): `DrawnShape` kapalı daire/dörtgen uyumu, `ScribbleToErase` el yazısı `"mmm"` üzerinde `false`, `i_overlay` silgi sonrası geçerli basit poligonlar.
  - Depolama/CRDT (`ink-doc`, `ink-crdt`): binary codec round-trip (`>= %40` boyut kazancı), `minReader` reddi, `OR-Set` sıra-bağımsız yakınsama.
- Komutu çalıştır ve **beklenen nedenle** başarısız olduğunu gör:
  ```powershell
  cargo test -p <crate> <test_name>
  ```

### 2. GREEN — Testi Geçiren En Yalın Temiz Kod
- Yalnızca bu testi ve sözleşmeyi karşılayacak en yalın, okunabilir kodu yaz.
- Sıcak yol crate'lerinde üretim koduna `.unwrap()` / `.expect()` / kontrolsüz `[i]` indeksleme (`#[deny(clippy::indexing_slicing)]`) ve gereksiz `Vec` heap tahsisi SOKMA.
- Testi yeniden çalıştır ve **YEŞİL** olduğunu doğrula.

### 3. REFACTOR — Yeşil Kalırken Temizle
- Tekrarı kaldır, sabitleri `docs/CONTRACTS.md` / spec adlarıyla netleştir, `clippy` uyarılarını sıfırla.
- Tüm crate testlerini yeniden çalıştır:
  ```powershell
  cargo test -p <crate>
  ```

## `inkforge-notes` İçin Hızlı Test Matrisi

| Katman | Zorunlu Test Türleri |
|---|---|
| `ink-contracts` | `#[repr(C)]` `size_of` & `align_of` & alan ofseti kilit testleri, serde/wire round-trip |
| `ink-math` / `ink-brushes` | Analitik sayısal assertler, `NaN`/`dt=0` uç durumları, 240 Hz sentetik CSV replay, `criterion` (`< 60 µs/sample`) |
| `ink-eraser` | `i_overlay` delikli/kesişen poligonlar + `rstar` 100k vuruş `< 10 µs` sorgu + `proptest` fuzz |
| `ink-doc` / `ink-storage` | Round-trip codec, `minReader` kapısı, `strokeCountBeforeSaving` bütünlük testi, WAL crash-recovery, FTS5 Türkçe (`ğ/ş/ı/ç/ö/ü`) |
| `ink-crdt` / `ink-sync` | `proptest` rastgele gecikme/tekrar/kopma yakınsaması, `ScopedUndoManager` işbirlikçi geri alma |
| `ink-ffi` | `null` pointer, `out_cap = 0`, panik yakalama (`catch_unwind`), bellek sızıntısız create/destroy |

## Kota Tasarrufu İpucu
Tüm workspace'i her küçük adımda yeniden derlemek yerine döngü içinde `cargo test -p <hedef_crate>` çalıştır; yalnızca görev bittiğinde tam workspace doğrulamasına geç.
