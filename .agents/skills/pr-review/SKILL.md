---
name: pr-review
description: Structured peer PR & internal audit protocol for /swarm code-verifier and pr-reviewer workers (gemini-4-neon-high) between Dev A (İmran / @imran) and Dev B (Süleyman / @suleyman) in inkforge-notes. Checks ownership isolation, architectural invariants, C-ABI/contract safety, numeric/memory correctness, and clean-room hygiene.
---

# Peer PR Review & Code Audit (`inkforge-notes`)

> **`/swarm` Rolleri & Model:** Bu beceri iki kritik rolde (**her ikisi de `gemini-4-neon-high`**) zorunlu olarak yüklenir:
> 1. **`code-verifier`** — Her `T-001`..`T-042` `/swarm` görevinin 2. katmanında, PR açılmadan önce `impl-*` ajanlarının yazdığı tüm kodu salt-okunur denetlemek için ([`swarm-task-execution`](../swarm-task-execution/SKILL.md)).
> 2. **`pr-reviewer`** — İmran (`@imran`) veya Süleyman (`@suleyman`) oturum başında `git pull` + Tek Tık Günlük Başlangıç Komutunu çalıştırdığında, takım arkadaşının açık GitHub PR'ını denetleyip `gh pr merge --squash` ile birleştirmek (veya düzeltme istemek) için ([`swarm-handoff-sync`](../swarm-handoff-sync/SKILL.md) Bölüm B).

Dev A (**İmran / `@imran`**) ve Dev B (**Süleyman / `@suleyman`**) arasındaki her PR incelemesinde ve her `/swarm` görev içi denetiminde — özellikle `crates/ink-contracts/`, `docs/CONTRACTS.md` ve `crates/ink-ffi/` dokunuşlarında — bu 6 maddelik denetim listesini sırayla uygula.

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

## 5. Takip Dosyaları & Devir Eksiksizliği
- `pr-reviewer` incelemesinde: `docs/TASKBOARD.md` ilgili `T-XXX` satırı ve `docs/HANDOFF_LOG.md` içinde karşı geliştirici (`@suleyman` veya `@imran`) için yeni API/çağrı örnekleri eksiksiz güncellenmiş mi?
- `code-verifier` görev içi denetiminde: `0 [BLOCKER]` ve `0 [MAJOR]` doğrulandığında bu iki dosyanın güncellenmesi + `gh pr create` işlemi `@handoff-releaser [approved]` mesajıyla `handoff-releaser` ajanına devredilir.

## 6. Yapılandırılmış İnceleme Çıktısı Formatı
İnceleme yorumunu daima 3 kesin seviyede raporla:
- **`[BLOCKER]`** — Merge / onay edilemez: mimari ihlal, UB/panik riski, veri kaybı, sahiplik ihlali, eksik test veya gizlilik/clean-room sorunu. (Kesin `dosya:satır` + somut düzeltme önerisi yaz.)
- **`[MAJOR]`** — Merge / onay öncesi düzeltilmeli: performans sapması, eksik uç durum testi, okunabilirlik/bakım borcu.
- **`[NIT]`** — İsteğe bağlı küçük iyileştirme; merge'i engellemez.

Son satırda tek net hüküm ver: **`APPROVE`** (veya `code-verifier` için `@handoff-releaser [approved]`, `pr-reviewer` için `gh pr merge --squash`) ya da **`REQUEST CHANGES`** (veya `code-verifier` için `@impl-<ad> [changes-requested]`).
