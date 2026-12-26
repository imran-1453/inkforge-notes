---
name: systematic-debugging
description: Evidence-driven 4-phase root-cause debugging for /swarm impl-* and code-verifier workers (model from .agents/model-policy.json) in inkforge-notes (Rust math/geometry/FFI, Metal 3 shaders, CRDT sync, and storage). Use whenever a test fails, numeric output drifts, i_overlay clips incorrectly, FFI crashes, or latency spikes occur.
---

# Systematic Debugging (`inkforge-notes`)

> **`/swarm` Rolü & Model:** Herhangi bir test başarısızlığında, sayısal sapmada, `i_overlay` köşe bozulmasında veya FFI/CRDT hatasında **`debug-*` / `impl-*` uygulama ajanları** (ve kök neden teşhisinde **`code-verifier`**) bu beceriyi [`.agents/model-policy.json`](../../model-policy.json) (`skill_models["systematic-debugging"]` -> **`gemini-4-neon-high`**) üzerinde zorunlu olarak yükler. Üst akış: [`swarm-task-execution`](../swarm-task-execution/SKILL.md).
>
> **Demir Kural:** Kök neden somut kanıtla kanıtlanmadan **tek satır düzeltme kodu yazma**. Tahminle yama yapmak zaman ve kota yakar, üstelik `ink-math` / `i_overlay` / `ink-crdt` içinde sessiz regresyon üretir.

## 4 Aşamalı Protokol

### Aşama 1 — Kök Neden İncelemesi (Root-Cause Investigation)
1. **Hatayı Eksiksiz Oku:** `cargo test`, `clippy`, `proptest` minimal failing seed, `Metal` shader derleme hatası veya `criterion` regresyon çıktısını son satırına kadar oku.
2. **Deterministik Yeniden Üret (Reproduce):**
   - Rust'ta en küçük başarısız girdiyi tek bir `#[test]` içine sabitle (240 Hz CSV/JSON fikstürü, `proptest` seed'i, veya bozuk `.lnote` bayt dizisi).
   - Eğer sorun sıcak yol gecikmesiyse, `criterion` veya `ink-sandbox` histogramıyla tam mikrosaniye değerini ölç.
3. **Sınır İzleme (Trace Across Boundaries):**
   - `InkTouchView` -> `extern "C"` -> `ink-math` -> `MTLBuffer` hattında hangi sınırda değer bozuldu? (`NaN`/`Inf`, `dt == 0`, `out_cap` taşması, `#[repr(C)]` hizalama kayması, `estimationUpdateIndex` sırası?)
   - `git diff` ile son çalışan durumdan bu yana neyin değiştiğini kontrol et.

### Aşama 2 — Örüntü ve Hipotez Testi (Pattern & Hypothesis)
1. **Tek Değişkenli Hipotez Kur:** "Hata X fonksiyonunun Y kenar durumunda Z varsayımını ihlal etmesinden kaynaklanıyor" biçiminde tek, yanlışlanabilir bir hipotez yaz.
2. **En Ucuz Kanıtla Doğrula:** Tek bir hedef test (`cargo test -p <crate> <test_name> -- --nocapture`) veya `ink-sandbox` debug katmanı (normaller, fold noktaları, chunk sınırları) ile hipotezi doğrula ya da çürüt.
3. **Üç Başarısız Deneme Kuralı:** Aynı varsayımla **3 düzeltme** başarısız olduysa dur! Sorun muhtemelen lokal kodda değil, yanlış mimari/sözleşme varsayımındadır — `docs/CONTRACTS.md` ve ilgili `docs/specs/*.md` dosyasını yeniden oku.

### Aşama 3 — Önce Kırmızı Regresyon Testi, Sonra Minimal Düzeltme
1. Kök nedeni kanıtlayan, şu an **KIRMIZI (fail)** olan izole bir birim/property test yaz.
2. Yalnızca kök nedeni ortadan kaldıran en küçük, temiz düzeltmeyi uygula (aynı anda ilgisiz refactor YAPMA).
3. Testin **YEŞİL (pass)** olduğunu gözlerinle gör.

### Aşama 4 — Regresyon Kalkanı & `inkforge-notes` Özel Kontrolleri
- **Sıcak Yol / Geometri:** `NaN`/`Inf`, sıfır uzunluklu segment (`ds == 0`), `dt == 0`, sabit kalem (`mergeTimeLimit = 100 ms`), `splitAngle = 45°` ve boş poligon (`i_overlay`) uç durumlarını kontrol et.
- **C-ABI / FFI:** `std::mem::size_of` / `align_of` sabit testlerini ve `catch_unwind` + `null`/`cap=0` güvenlik testlerini çalıştır.
- **CRDT / Depolama:** Deterministik seed ile `proptest` (yeniden sıralama + kopya paket + çevrimdışı ayrılma) koş.
- Düzeltme yeşil olduğunda `@code-verifier [ready]` ile yeniden denetime gönder; `code-verifier` ve `handoff-releaser` sırasıyla [`verification-before-completion`](../verification-before-completion/SKILL.md) ve [`swarm-handoff-sync`](../swarm-handoff-sync/SKILL.md) kapılarından geçirir.
