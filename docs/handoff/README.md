# InkForge Notes — Görev Başına Devir Kayıtları (`docs/handoff/`)

> **Amaç:** Dev A (**İmran / `@imran-1453`**) ve Dev B (**Süleyman / `@Suleyman-k`**) eşzamanlı PR açtığında tek bir `HANDOFF_LOG.md` dosyasında %100 oluşan merge çakışmasını kökten bitirmek.
> **Kural:** Her tamamlanan `T-XXX` görevi için `handoff-releaser` YALNIZCA yeni ve değişmez **`docs/handoff/T-XXX.md`** dosyasını oluşturur (ör. `T-001.md`, `T-024.md`). Mevcut devir dosyaları düzenlenmez!

---

## Standart `docs/handoff/T-XXX.md` Şablonu

```markdown
# [YYYY-AA-GG] — `T-XXX` — <Dev A (İmran) | Dev B (Süleyman)>

- **Alıcı Takım Arkadaşı:** `@Suleyman-k` *(veya `@imran-1453`)*
- **Dal & PR:** `feat/<imran|suleyman>-TXXX-<kisa-ad>` (`#<PR_NO>`)
- **Özet:** <1-2 cümlede ne üretildiği ve hangi spec kriterlerinin karşılandığı>
- **Değişen / Eklenen Dosyalar:**
  - `path/to/file.rs`
- **Yeni Kamuya Açık API / Fonksiyonlar & Çağrı Örneği:**
  - `ink_crate::MyType::new(...)` — <ne işe yarar ve nasıl çağrılır>
- **Uygulamaya Bağlantı:** <`BAĞLANDI`: kullanıcı nereden erişiyor | `BAĞLANMADI`: hangi parça açıkta, hangi `T-XXX` bağlayacak>
- **Ekranda Deneme:** <ne açıldı, hangi adımlar denendi, ne görüldü | ekranı yok: neden>
- **Sözleşme / API Etkisi:** <Yok | izole `contract/*` PR ile `docs/CONTRACTS.md` §X güncellendi>
- **Doğrulama Kanıtı (Gerçek Komut Çıktısı):**
  - `cargo fmt --all -- --check` -> PASS
  - `cargo clippy --workspace --all-targets -- -D warnings` -> PASS
  - `cargo test --workspace` -> <N> passed, 0 failed
  - `cargo test --release -p ink-ffi` -> PASS
- **Karşı Geliştirici (`@Suleyman-k` / `@imran-1453`) İçin Sonraki Adım:**
  - <Hangi görevin kilidinin açıldığı ve dikkat edilmesi gereken kesin noktalar>
```

---

## CI'ın Denetlediği İki Satır

`tools/validate_tasks.py`, `Done` yapılan her yeni görevin devir dosyasında şunları arar; biri eksikse PR'ın `Rust Check` kontrolü kırmızı olur:

- **`Uygulamaya Bağlantı`** satırı `BAĞLANDI` veya `BAĞLANMADI` ile başlar. `BAĞLANMADI` ise bağlayacak görevi (`T-XXX`) adıyla yazar.
- **`Ekranda Deneme`** satırı doludur. "Denenmedi" yazan görev `Done` olamaz. "Ekranı yok" yalnızca kullanıcının görmediği işlerde kabul edilir.

Kuraldan önce biten `T-001`..`T-014` ve `T-024`..`T-027` dosyaları değişmez; onlara bakılmaz. `T-027`'nin açıkta kalan ekran bağlantısını `T-043` kapatır.
