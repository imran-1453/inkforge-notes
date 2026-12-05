---
name: pr-review
description: Structured peer PR review protocol for Dev A (Imran) <-> Dev B (Friend) in inkforge-notes. Checks ownership isolation, architectural invariants, C-ABI/contract safety, numeric/memory correctness, and clean-room hygiene.
---

# Peer PR Review (`inkforge-notes`)

Dev A (Imran) ve Dev B (Friend) arasındaki her PR incelemesinde — özellikle `crates/ink-contracts/`, `docs/CONTRACTS.md` ve `crates/ink-ffi/` dokunuşlarında — bu 6 maddelik denetim listesini sırayla uygula.

## 1. Kapsam ve Sahiplik Kontrolü
- PR tek bir görev (`T-XXX`) ile mi sınırlı?
- Değişen dosyalar `.agents/rules/ownership.md` sınırlarına uyuyor mu?
- `crates/ink-contracts/` veya `docs/CONTRACTS.md` değiştiyse geriye dönük uyumluluk, `#[repr(C)]` boyut/hizalama ve karşı geliştirici etkisi açıkça belgelenmiş mi?

## 2. Mimari Kırmızı Çizgiler (`.agents/rules/architecture.md`)
- **240 Hz Sıcak Yol:** `UniFFI`, JSON, `String` formatlama, kilit (`Mutex`) veya per-sample heap tahsisi sızmış mı?
- **C-ABI Güvenliği:** Tüm `extern "C"` fonksiyonlarda `catch_unwind`, null pointer kontrolü, `out_cap` denetimi ve sabit genişlikli `#[repr(C)]` tipler var mı?
- **iPad GPU & Paket Boyutu:** `wgpu`/`Vello`, gömülü ML ağırlığı, ağır SDK (OpenAI SDK, CPython, OpenCV) veya `> 500 KB` gereksiz varlık eklenmiş mi?
- **Bellek & Ana İş Parçacığı:** Swift tarafında ana iş parçacığında disk/SQLite/PDF/OCR işi veya tavanı aşan (`avail / 4`, `16384 px / 100 MP`) bitmap tahsisi var mı?

## 3. Doğruluk, Uç Durumlar ve Test Kanıtı
- İlgili `docs/specs/0X_*.md` dosyasındaki denklemler, sabitler (`120 ms`, `±30 ms`, `|dw/ds| <= 0.3`, `45°`, `0.2 pt / max(1, zoom)`, `minReader`, `900 s`, `256 KiB` vb.) birebir uygulanmış mı?
- Uç durum testleri var mı (`NaN`, `dt = 0`, boş stroke, tek nokta, delikli poligon, bozuk chunk, çevrimdışı CRDT çakışması)?
- PR açıklamasında taze `cargo fmt`, `cargo clippy`, `cargo test` (ve gerekiyorsa `criterion` / `macos-15` CI) sonuçları yer alıyor mu?

## 4. Temiz-Oda ve Güvenlik Hijyeni
- Gizli anahtar, API token, yerel yol (`C:\Users\...`), DRM atlatma veya üçüncü parti kopya kod izi var mı? (Tek bulgu bile anında **BLOCKER**!)

## 5. Takip Dosyaları
- `docs/TASKBOARD.md` ilgili `T-XXX` satırı ve `docs/HANDOFF_LOG.md` devir kaydı eksiksiz güncellenmiş mi?

## 6. Yapılandırılmış İnceleme Çıktısı Formatı
İnceleme yorumunu daima 3 kesin seviyede raporla:
- **`[BLOCKER]`** — Merge edilemez: mimari ihlal, UB/panik riski, veri kaybı, sahiplik ihlali, eksik test veya gizlilik/clean-room sorunu. (Kesin `dosya:satır` + somut düzeltme önerisi yaz.)
- **`[MAJOR]`** — Merge öncesi düzeltilmeli: performans sapması, eksik uç durum testi, okunabilirlik/bakım borcu.
- **`[NIT]`** — İsteğe bağlı küçük iyileştirme; merge'i engellemez.

Son satırda tek net hüküm ver: **`APPROVE`** veya **`REQUEST CHANGES`**.
