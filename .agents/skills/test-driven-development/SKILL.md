---
name: test-driven-development
description: Lean Red-Green-Refactor TDD discipline for /swarm impl-* workers (model from .agents/model-policy.json) in inkforge-notes Rust crates and Swift bridges. Load before implementing any new algorithm, math filter, brush, polygon eraser, binary codec, undo command, or CRDT rule.
---

# Test-Driven Development (`inkforge-notes`)

> **`/swarm` Rolü & Model:** Bu beceriyi her `T-001`..`T-042` görevindeki tüm **uygulama ajanları (`impl-*`, model: [`.agents/model-policy.json`](../../model-policy.json) -> `default_swarm_model`)** zorunlu olarak yükler. Üst akış: [`swarm-task-execution`](../swarm-task-execution/SKILL.md), beklenmedik hata durumlarında [`systematic-debugging`](../systematic-debugging/SKILL.md) ile birlikte çalışır.
>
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

## `/swarm` Devir ve Hızlı Döngü İpucu
- Tüm workspace'i her küçük adımda yeniden derlemek yerine döngü içinde `cargo test -p <hedef_crate>` çalıştır.
- Kendi sahip olduğun dosyalarda (İmran `@imran-1453` / Süleyman `@Suleyman-k` görev dilimi) tüm yeni testler yeşil ve `clippy` temiz olduğunda `@code-verifier [ready] <dosyalar + test özeti>` ile salt-okunur denetçiye devret (`swarm-task-execution`). Tam workspace doğrulaması ve PR/handoff kapanışı sırasıyla `code-verifier` ve `handoff-releaser` (`swarm-handoff-sync`) tarafından yürütülür.
