# Spesifikasyon 07 — CRDT Senkronizasyon, Çoklu Bulut, Sürüm Geçmişi, Gerçek Zamanlı İşbirliği ve LAN Aktarımı (`T-033`..`T-036`)

> **Sahip:** Dev B (Süleyman / `@Suleyman-k` — Storage, Sync, Collaboration, AI & Study Lead)  
> **Kapsam:** `T-033`, `T-034`, `T-035`, `T-036`  
> **Hedef Modüller:** `crates/ink-crdt/`, `crates/ink-sync/`, `apple/InkForgeApp/Workspace/Sync/`, `apple/InkForgeApp/Collab/`, `apple/InkForgeApp/TransferViaHTTP/`  
> **Üst Sözleşmeler:** [00_MASTER_ARCHITECTURE.md](../00_MASTER_ARCHITECTURE.md) · [CONTRACTS.md](../CONTRACTS.md) · [TASKBOARD.md](../TASKBOARD.md) · [05_document_format_storage_and_undo.md](05_document_format_storage_and_undo.md)  
> **Temiz Oda İlkesi:** Bu spesifikasyon %100 özgün temiz oda (*clean-room*) mimarisidir. Freenotes ve CollaNote tersine mühendislik analizlerinden yalnızca mimari dersler, darboğaz önleme ilkeleri ve kullanıcı deneyimi gereksinimleri alınmıştır; kaynak ikili kodu, gömülü sırlar veya üçüncü parti gizli uç noktalar içermez.

---

## Genel Mimari Özet & Çözdüğümüz Temel Problemler

Mevcut üretim not uygulamalarında senkronizasyon ve işbirliği katmanında dört büyük yapısal kusur gözlemlenmiştir:
1. **İşbirliğinde Geri Alma/Yineleme Devre Dışı Bırakma:** Olay yayınına dayalı (CRDT'siz) sistemler, eşzamanlı düzenleme sırasında dağıtık geri alma (*collaborative undo*) tutarlılığını koruyamadığı için `Undo/Redo` işlevini tamamen kapatmak zorunda kalır. **`T-033`**, Hibrit Mantıksal Saat (**HLC**) + **OR-Set** + **Nedensel Kullanıcı-Bazlı Geri Alma/Yineleme** ile bu kısıtı kesin olarak ortadan kaldırır.
2. **iCloud Drive `com.apple.package` Kısmi Sayfa Tahliyesi (`code 1772`) ve `UIDocument` Presenter Sızıntısı:** Dosya tabanlı `com.apple.package` iCloud Drive senkronizasyonu, iOS'in paket içindeki tekil sayfa dosyalarını habersizce tahliye (*evict*) etmesine ve çoklu `NSFilePresenter` sızıntıları nedeniyle sessiz veri kaybına yol açar. **`T-034`**, iCloud kullanıcıları için gerçek **`CKSyncEngine` (CloudKit)** + içerik-adresli Zstd parça (*content-addressed chunk*) protokolü kullanarak bu sorunu kökünden çözer; aynı protokolü **WebDAV/Nextcloud, Google Drive, OneDrive ve S3/MinIO** BYOC adaptörleriyle paylaşır.
3. **Kaba Taneli Tam Dosya Yeniden Yükleme & Bloklayıcı Senkronizasyon:** 100 MB'lık PDF ekli bir nota tek bir kalem çizgisi eklendiğinde tüm arşivi yeniden yüklemek hem pil/kota israfıdır hem de eşzamanlı çoklu cihaz kullanımında gereksiz çakışmalar üretir. **`T-035` (Faz 2)**, `ink-crdt` bağımlılığı olmadan SHA-256 içerik-adresli Zstd delta senkronizasyonu, SHA-256 sapma/çakışma tespiti, çift kopya koruma (*dual-copy preservation*), `5 auto + 3 pinned` sürüm geçmişi ve Çakışma Kartı (*Conflict Card*) UX'i sağlar; **Faz 3 (`T-033`)** eklendiğinde otomatik CRDT birleştirme devreye girer.
4. **Ağır Video WebRTC Şişmesi (12,4 MB) ve 5 Dakikalık Arka Plan Tam Yeniden İndirme:** Yalnızca sesli çalışma odaları için tam video WebRTC SDK'sı bağlamak paketi >12 MB şişirir; arka plandan dönüşte tam paket indirmek gecikme yaratır. **`T-036`**, kompakt ikili WebSocket delta çerçeveleri, `VersionVector` tabanlı delta yakalama (*catch-up*), opsiyonel **audio-only** LiveKit ses odaları ve **`<= 60 KB`** tarayıcı tabanlı LAN Wi-Fi HTTP/WS aktarım sunucusu tanımlar.

```mermaid
flowchart TB
    subgraph RustCore["Rust Çekirdek (Windows'ta %100 cargo test + proptest ile doğrulanır)"]
        CRDT["crates/ink-crdt\nHLC + OR-Set + LexoRank LWW-Map\nCausal Per-User Undo/Redo"]
        SYNC["crates/ink-sync\nCloudStorageAdapter Trait\nWebDAV / GDrive / OneDrive / S3\nDelta Sync State Machine & History"]
        COLLAB["crates/ink-sync::collab\nBinary WS Frame Codec\nVersionVector Catch-Up & Anti-Spam"]
    end

    subgraph AppleShell["İnce Swift 6 iPadOS Kabuğu"]
        CK["CloudKitSyncAdapter\n(CKSyncEngine + CKAsset)"]
        BG["BGProcessingTask Scheduler\n& ConflictResolutionSheet"]
        VOICE["Audio-Only LiveKit VoiceRoom\n+ NEON/Accelerate MicMeter"]
        LAN["LANTransferServer (NWListener)\nBonjour _http._tcp + <=60 KB WebUI"]
    end

    CRDT -.->|"Faz 3 T-033 CRDT Merge"| SYNC
    CRDT --> COLLAB
    SYNC <-->|"UniFFI Soğuk Yol"| CK
    SYNC <-->|"UniFFI Soğuk Yol"| BG
    COLLAB <-->|"WebSocket / URLSession"| VOICE
    SYNC <-->|"Export/Import .lnote"| LAN
```

---

## `T-033` — Rust HLC + OR-Set CRDT Motoru ve Nedensel Kullanıcı-Bazlı İşbirlikçi Geri Al/Yinele

### (1) Görev Özeti & Kapsam
- **Amaç:** `inkforge-notes` belgelerinin (vuruşlar, katmanlar, sayfalar, ekler, yer imleri ve çalışma kartları) çevrimdışı çoklu cihaz senkronizasyonu (`T-035`) ve gerçek zamanlı çok kullanıcılı işbirliği (`T-036`) altında **Güçlü Nihai Tutarlılık (*Strong Eventual Consistency — SEC*)** garantisiyle çatışmasız birleşmesini sağlayan saf Rust CRDT çekirdeğini (`crates/ink-crdt/`) geliştirmek.
- **Kritik Fark Yaratan Özellik:** Mevcut rakiplerde işbirliği odasında tamamen kapatılan `Undo/Redo` işlevini, **Nedensel Kullanıcı-Bazlı Geri Alma/Yineleme (*Causal Per-User Collaborative Undo/Redo*)** ile canlı işbirliğinde tam çalışır kılmak: Kullanıcı A `Undo` yaptığında yalnızca Kullanıcı A'nın son atomik işlem grubu telafi edici (*compensating*) yeni CRDT operasyonlarıyla geri alınır; Kullanıcı B'nin aynı sayfadaki eşzamanlı vuruşlarına veya düzenlemelerine asla dokunulmaz.
- **Bağımlılıklar:** `T-024`, `T-026`. (`crates/ink-contracts/` Day-0'da kilitlidir; `.lnote` belge modeli ve yerel arena `UndoCommand` işlem grubu kimlikleri üzerine kurulur.)
- **Kapsam Dışı:** Ağ taşıma katmanı (`T-034`, `T-036`), Metal 3 çizim/GPU tamponları (Dev A).

### (2) Kesin Dosya & Modül Haritası
```text
crates/ink-crdt/
├── Cargo.toml                  # serde, bincode/postcard, blake3/sha2, proptest (dev-dep)
└── src/
    ├── lib.rs                  # Public API, CrdtDocumentFacade, UniFFI export yardımcıları
    ├── hlc.rs                  # HlcTimestamp, HybridLogicalClock, VersionVector, ClockDriftGuard
    ├── or_set.rs               # Observed-Remove Set (Add-Wins) genel veri yapısı + tombstone GC
    ├── lww_map.rs              # LwwRegister<V>, LwwMap<K, V>, LexoRank LWW sıralama haritası
    ├── ops.rs                  # DocumentOp, StrokeOp/StrokeOpKind (CONTRACTS.md), StructuralOpEnvelope, PageOp, LayerOp
    ├── doc_state.rs            # DocumentCrdtState: sayfalar, katmanlar, vuruşlar, ekler, özellikler
    ├── causal_undo.rs          # ScopedUndoManager, CompensatingOpGenerator, UndoRecord
    └── compaction.rs           # Causal Stability Frontier + güvenli tombstone budama (GC)
```
> **Sahiplik:** %100 Dev B (`crates/ink-crdt/`). Dev A'nın sıcak yol (`crates/ink-math/`, `crates/ink-ffi/`) dosyalarına dokunulmaz. `crates/ink-contracts/` içinde tanımlı `HlcTimestamp` ve `OpId` tipleri salt okunur kullanılır (değişiklik gerekirse çift onaylı kontrat PR'ı açılır).

### (3) Tam Rust Veri Yapıları & API Sözleşmeleri

```rust
// crates/ink-crdt/src/hlc.rs
// Kanonik HlcTimestamp, OpId, Affine2D, StrokeOp ve StrokeOpKind tipleri
// crates/ink-contracts/ (docs/CONTRACTS.md §6) içinden doğrudan yeniden ihraç (re-export) edilir.
pub use ink_contracts::{Affine2D, HlcTimestamp, InkCoreError, OpId, PdfPagePointer, StrokeOp, StrokeOpKind};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Benzersiz replika (cihaz/oturum) kimliği — 64-bit hashlenmiş u64 (0 geçersiz).
pub type ReplicaId = u64;
/// Benzersiz aktör / kullanıcı kimliği (CONTRACTS.md OpId.actor_id ile birebir uyumlu).
pub type ActorId = u64;
/// Belge/Sayfa/Katman/Vuruş 128-bit UUID/ULID kimliği.
pub type EntityId = [u8; 16];

// Referans — docs/CONTRACTS.md §6 kanonik tanımları (crates/ink-contracts/):
// pub struct HlcTimestamp { pub wall_ms: u64, pub logical: u16, pub replica_id: u64 }
// pub struct OpId         { pub timestamp: HlcTimestamp, pub actor_id: u64, pub seq: u64 }

/// Her replikanın şimdiye kadar gözlemlediği en yüksek HLC zaman damgası.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionVector {
    pub frontier: BTreeMap<ReplicaId, HlcTimestamp>,
}

/// Maksimum izin verilen saat sapması: 60 saniye (ileri saat saldırılarına/NTP zıplamasına karşı koruma).
pub const MAX_HLC_DRIFT_MS: u64 = 60_000;

pub struct HybridLogicalClock {
    replica_id: ReplicaId,
    actor_id: ActorId,
    next_seq: u64,
    last: HlcTimestamp,
}

impl HybridLogicalClock {
    pub fn new(replica_id: ReplicaId, actor_id: ActorId, initial_wall_ms: u64) -> Self;
    /// Yerel yeni operasyon için kesinlikle artan (strictly monotonic) HlcTimestamp & OpId üretir.
    /// logical (u16) taşma sınırı (u16::MAX) aşılırsa Err(InkCoreError::CrdtMergeError) döner.
    pub fn tick(&mut self, now_wall_ms: u64) -> Result<OpId, InkCoreError>;
    /// Uzaktan gelen zaman damgasını birleştirip yeni yerel saati döndürür;
    /// remote.wall_ms > now_wall_ms + MAX_HLC_DRIFT_MS ise Err(InkCoreError::CrdtMergeError) döner.
    pub fn observe(&mut self, now_wall_ms: u64, remote: HlcTimestamp) -> Result<HlcTimestamp, InkCoreError>;
}
```

```rust
// crates/ink-crdt/src/or_set.rs
use std::collections::{BTreeMap, BTreeSet};

/// Add-Wins Observed-Remove Set (OR-Set).
/// Bir eleman (key), en az bir canlı (tombstone'lanmamış) add_tag'a sahipse kümede aktiftir.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrSetEntry<V> {
    pub value: V,
    pub value_ts: HlcTimestamp,
    pub add_tags: BTreeSet<OpId>,
    pub removed_tags: BTreeSet<OpId>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrSet<K: Ord, V> {
    entries: BTreeMap<K, OrSetEntry<V>>,
}

impl<K: Ord + Clone, V: Clone> OrSet<K, V> {
    /// Yeni bir add_tag ile eleman ekler veya günceller (aynı key için LWW value_ts kazanır).
    pub fn apply_add(&mut self, key: K, value: V, tag: OpId);
    /// Yalnızca gönderenin gözlemlediği (observed) add_tags kümesini mezar taşına (tombstone) yazar.
    /// Eşzamanlı başka bir replikanın ürettiği görülmemiş add_tag hayatta kalır (Add-Wins!).
    pub fn apply_remove(&mut self, key: &K, observed_tags: &BTreeSet<OpId>);
    /// Elemanın şu an canlı olup olmadığını döner: !add_tags.is_subset(&removed_tags)
    pub fn is_alive(&self, key: &K) -> bool;
    /// Şu an gözlemlenmiş canlı add_tag kümesini döner (Remove veya Undo üretirken kullanılır).
    pub fn live_tags(&self, key: &K) -> BTreeSet<OpId>;
    /// İki OR-Set durumunu değişmeli (commutative), birleşmeli (associative) ve eşgüçlü (idempotent) birleştirir.
    pub fn merge(&mut self, other: &Self);
    /// Kararlılık ufkunun (causal stability frontier) altındaki tamamen ölü mezar taşlarını budar.
    pub fn compact_below(&mut self, stable_horizon: &VersionVector) -> usize;
}
```

```rust
// crates/ink-crdt/src/lww_map.rs
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LwwRegister<V> {
    pub value: V,
    pub ts: HlcTimestamp,
    pub author: ActorId,
}

impl<V: Clone> LwwRegister<V> {
    /// Yeni değer yalnızca ts > self.ts ise kabul edilir (HlcTimestamp toplam sıralaması deterministiktir).
    pub fn apply(&mut self, value: V, ts: HlcTimestamp, author: ActorId) -> bool;
    pub fn merge(&mut self, other: &Self);
}

/// Sayfa ve katman sırası için kesirli indeksleme (LexoRank) anahtarı.
/// Base-62 ASCII ("0".."z") ile O(1) araya ekleme; çakışma durumunda HlcTimestamp kırıcı.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct LexoRank(pub String);

impl LexoRank {
    pub fn initial() -> Self { Self("U000000".to_string()) }
    /// İki rank arasına deterministik orta nokta üretir; bitişikse hassasiyeti 1 basamak artırır.
    pub fn between(prev: Option<&Self>, next: Option<&Self>) -> Self;
}
```

```rust
// crates/ink-crdt/src/ops.rs
// Vuruş mutasyonları için doğrudan CONTRACTS.md §6 içindeki kanonik `StrokeOp` ve `StrokeOpKind`
// (`Add`, `Tombstone`, `SplitByEraser`, `Transform`, `Restyle`) kullanılır.
// Sayfa, katman, ek ve üstveri mutasyonları `DocumentOp` zarfında birleştirilir:

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DocumentOp {
    /// Kanonik vuruş CRDT operasyonu (CONTRACTS.md §6: Add / Tombstone / SplitByEraser / Transform / Restyle).
    Stroke(StrokeOp),
    /// Sayfa, katman, ek ve belge üstverisi CRDT operasyonları.
    Structural(StructuralOpEnvelope),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StructuralOpEnvelope {
    pub op_id: OpId,
    pub reverses_op: Option<OpId>,
    pub tx_group_id: Option<u64>,
    pub kind: StructuralOpKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StructuralOpKind {
    // Katmanlar
    LayerAdd { page_id: String, layer_id: u32, name: String, order: LexoRank },
    LayerRemove { page_id: String, layer_id: u32, observed_add_ops: Vec<OpId> },
    LayerSetProperty { page_id: String, layer_id: u32, prop: LayerProp },
    // Sayfalar
    PageAdd {
        page_id: String,
        order: LexoRank,
        width_pt: f32,
        height_pt: f32,
        template_spec_json: String,
        pdf_pointer: Option<PdfPagePointer>,
    },
    PageRemove { page_id: String, observed_add_ops: Vec<OpId> },
    PageReorder { page_id: String, new_order: LexoRank },
    // Ekler (Görsel, Metin Kutusu, Köprü, Çıkartma)
    AttachmentAdd { page_id: String, attachment_id: EntityId, kind: u8, payload_json: Vec<u8> },
    AttachmentRemove { page_id: String, attachment_id: EntityId, observed_add_ops: Vec<OpId> },
    AttachmentUpdate { page_id: String, attachment_id: EntityId, payload_json: Vec<u8> },
    // Belge üstverisi
    DocMetaSet { key: String, value_json: String },
}
```

```rust
// crates/ink-crdt/src/causal_undo.rs
/// Her aktörün (`actor_id`) yalnızca kendi işlemlerini geri almasını/yinelemesini sağlayan yönetici.
/// CONTRACTS.md §4.2 `DocumentSessionApi::undo_scoped` / `redo_scoped` sözleşmesini karşılar.
pub struct ScopedUndoManager {
    local_actor: ActorId,
    max_depth: usize, // varsayılan: 200 grup
    undo_stack: Vec<UndoRecord>,
    redo_stack: Vec<UndoRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UndoRecord {
    pub tx_group_id: u64,
    pub entries: Vec<ReversibleEffect>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ReversibleEffect {
    AddedStroke {
        page_id: String,
        layer_id: u32,
        stroke_id: EntityId,
        add_op_id: OpId,
        brush_blob: Vec<u8>,
        codec_points_zst: Vec<u8>,
    },
    TombstonedStroke {
        page_id: String,
        layer_id: u32,
        stroke_id: EntityId,
        removed_add_ops: Vec<OpId>,
        prior_brush_blob: Vec<u8>,
        prior_codec_points_zst: Vec<u8>,
    },
    SplitByEraser {
        page_id: String,
        original_stroke_id: EntityId,
        original_blob: Vec<u8>,
        replacement_add_ops: Vec<(EntityId, OpId)>,
    },
    TransformedStroke { page_id: String, stroke_id: EntityId, before: Affine2D, after: Affine2D, op_ts: HlcTimestamp },
    RestyledStroke { page_id: String, stroke_id: EntityId, before_rgba: Option<u32>, before_layer: Option<u32>, op_ts: HlcTimestamp },
    ReorderedPage { page_id: String, before: LexoRank, after: LexoRank, op_ts: HlcTimestamp },
}

impl ScopedUndoManager {
    /// Yalnızca local_actor tarafından üretilen yerel grubu undo yığınına kaydeder; redo yığınını temizler.
    pub fn record_local_group(&mut self, group: UndoRecord);
    /// En üstteki yerel grubu tersine çeviren YENİ telafi CRDT operasyonları (`reverses_op: Some(...)`) üretir.
    /// Uzak kullanıcı başka bir LWW alanını daha yeni bir zaman damgasıyla değiştirdiyse o tekil LWW geri alması
    /// çakışmasız atlanır (diğer kullanıcının yeni yazımını ezmez) ve loglanır.
    pub fn build_undo_ops(
        &mut self,
        doc: &DocumentCrdtState,
        clock: &mut HybridLogicalClock,
        now_wall_ms: u64,
    ) -> Result<Vec<DocumentOp>, InkCoreError>;
    pub fn build_redo_ops(
        &mut self,
        doc: &DocumentCrdtState,
        clock: &mut HybridLogicalClock,
        now_wall_ms: u64,
    ) -> Result<Vec<DocumentOp>, InkCoreError>;
}
```

### (4) Adım Adım Algoritma, Sabitler & Uç Durumlar
1. **HLC Güncelleme Algoritması (`hlc.rs`):**
   - `tick(now_ms)`: `pt = max(self.last.wall_ms, now_ms)`. Eğer `pt == self.last.wall_ms` ise `logical = self.last.logical + 1` (`u16::MAX` taşma kontrolü -> `Err(InkCoreError::CrdtMergeError)`), aksi halde `logical = 0`. `next_seq += 1` ile `OpId { timestamp, actor_id, seq }` üretilir.
   - `observe(now_ms, remote)`: Önce `remote.wall_ms > now_ms.saturating_add(MAX_HLC_DRIFT_MS)` kontrolü yapılır; aşılırsa hatalı/manipüle edilmiş saat reddedilir (`ClockDriftExceeded`). Ardından `pt = max(now_ms, self.last.wall_ms, remote.wall_ms)`:
     - Üçü de eşit değilse ve `pt == self.last.wall_ms == remote.wall_ms` -> `logical = max(self.last.logical, remote.logical) + 1`.
     - Yalnızca `pt == self.last.wall_ms` -> `logical = self.last.logical + 1`.
     - Yalnızca `pt == remote.wall_ms` -> `logical = remote.logical + 1`.
     - Aksi halde (`pt == now_ms`) -> `logical = 0`.
2. **İdempotent Operasyon Uygulama (`apply_op`):**
   - Her gelen `DocumentOp` (`StrokeOp` / `StructuralOpEnvelope`) önce `applied_op_ids` (veya `VersionVector` + küçük out-of-order pencere kümesi) ile kontrol edilir. Aynı `OpId` iki kez gelirse `ApplyOutcome::DuplicateNoOp` dönülür.
   - `StrokeAdd` -> `or_set.apply_add(stroke_id, blob, op.id)`.
   - `StrokeRemove` -> `or_set.apply_remove(&stroke_id, &observed_tags)`. **Kritik:** Eşzamanlı başka bir kullanıcı aynı vuruşu `Undo` ile dirilttiyse yeni bir `add_tag` üretmiş olur; `observed_tags` yeni etiketi içermediğinden diriltme kazanır (**Add-Wins**).
   - `PageReorder` -> Sayfa listesi deterministik olarak `(page.order_register.value, page_id)` çiftine göre sıralanır; iki kullanıcı aynı anda tam aynı araya sayfa eklese bile `page_id` tie-breaker'ı tüm cihazlarda birebir aynı sayfa sırasını garanti eder!
3. **Nedensel Kullanıcı-Bazlı İşbirlikçi Undo/Redo Akışı:**
   - **Durum A — Vuruş Eklemenin Geri Alınması:** Kullanıcı A `StrokeAdd(S1, tag=T1)` yaptı. `Undo` basıldığında `StrokeRemove(S1, observed_tags=[T1])` yeni `HlcTimestamp T2` ile yayınlanır. Kullanıcı B'nin eşzamanlı çizdiği `S2` hiç etkilenmez.
   - **Durum B — Silmenin Geri Alınması (OR-Set Diriltme):** Kullanıcı A `S1`'i sildi (`removed_tags=[T1]`). `Undo` basıldığında sistem `StrokeAdd(S1, blob=prior_blob, tag=T3)` üretir. `T3 ∉ removed_tags` olduğu için `S1` tüm cihazlarda deterministik olarak geri gelir!
   - **Durum C — LWW Dönüşüm/Renk Geri Alınmasında Başkasının Üzerine Yazma Koruması:** Kullanıcı A vuruş `S1`'i taşıdı (`op_ts = T1`). Arada Kullanıcı B aynı `S1`'i başka yere taşıdı (`current_ts = T5 > T1, current_author = ActorB`). Kullanıcı A `Undo` bastığında `ScopedUndoManager`, `doc.stroke_transform_owner(S1) == ActorA && current_ts == T1` kontrolünü yapar; kayıt artık `ActorB`'ye aitse `S1` dönüşümü geri alınmaz (veya kullanıcıya hafif bildirimle atlanır), böylece **başkasının güncel çalışması asla ezilmez**.
   - **Durum D — Poligon Silgi Bölmesi (`StrokeOpKind::SplitByEraser`) Geri Alınması:** Silgi bölmesi tek bir atomik `StrokeOpKind::SplitByEraser` işlemiyle eski vuruşu mezar taşına alır ve alt-vuruşları ekler; `Undo` basıldığında alt-vuruşların `add_op_id`'leri tombstone'lanıp orijinal vuruş yeni `OpId` ile diriltilir.
4. **Tombstone Budama (Compaction):**
   - Yalnızca bulut manifestinde veya oda sunucusunda tüm aktif replikaların `stable_horizon`'ı onaylandığında (`tombstone_ts < min_active_replica_ts` ve yaş `> 30 gün`), `compact_below()` tamamen ölü mezar taşlarını fiziksel olarak siler. Çevrimdışı kalmış >30 günlük eski cihaz yeniden bağlanırsa `CompactionBarrierExceeded` dönülerek temiz anlık görüntü (*snapshot bootstrap*) indirilir.
5. **Sabitler & Bellek Bütçeleri:**
   - `MAX_HLC_DRIFT_MS = 60_000` (60 s)
   - `DEFAULT_UNDO_DEPTH = 200` grup (belge başına en fazla `16 MiB` undo yükü sınırı; aşılırsa en eski grup FIFO atılır)
   - `MAX_OP_BATCH_SIZE = 256` op / paket
   - `LEXORANK_MAX_LEN = 64` bayt (aşılırsa tek atomik `RebalancePages` operasyonu tetiklenir)

```mermaid
stateDiagram-v2
    [*] --> LiveStroke: "User A: StrokeAdd(S1, tag=T1)"
    LiveStroke --> Tombstoned: "User A: Undo -> StrokeRemove(S1, obs=[T1], ts=T2)"
    Tombstoned --> Resurrected: "User A: Redo -> StrokeAdd(S1, tag=T3)"
    Tombstoned --> Resurrected: "User B (concurrent): StrokeAdd(S1, tag=T4)"
    Resurrected --> Tombstoned: "Remove(S1, obs=[T3, T4])"
    Tombstoned --> Purged: "Compaction (ts < stable_horizon & age > 30d)"
```

### (5) TDD Test Planı & Kabul Kriterleri
- **Test Komutları:**
  - `cargo test -p ink-crdt`
  - `cargo test -p ink-crdt --release -- proptest_` (en az `1.000` rastgele senaryo)
  - `cargo clippy -p ink-crdt --all-targets -- -D warnings`
- **Zorunlu Test Senaryoları:**
  1. `hlc_monotonicity_and_drift_rejection`: Geri giden sistem saatinde (`now < last`) mantıksal sayacın kesin arttığını; `+61 s` sapmalı uzak zaman damgasının `ClockDriftExceeded` ile reddedildiğini doğrula.
  2. `proptest_or_set_commutativity_associativity_idempotence`: Rastgele `Add`/`Remove` operasyon dizileri için 3 replikaya rastgele permütasyon + kopya paketlerle uygulama sonunda `state_a == state_b == state_c`.
  3. `proptest_network_partition_and_concurrent_undo_redo`: 4 eşzamanlı kullanıcı (2'si çevrimdışı bölünmüş), 500 rastgele `StrokeAdd`, `StrokeRemove`, `Transform`, `PageReorder`, `UserUndo`, `UserRedo` üretir; ağ birleşip tüm paketler karışık sırayla teslim edildiğinde:
     - Tüm 4 replika **bit-birebir aynı** `MaterializedDocument` durumuna yakınsar.
     - Kullanıcı A'nın `Undo` dizisi Kullanıcı B'nin hiç silinmemiş vuruşlarının %100'ünü korur.
  4. `lexorank_1000_insertions_at_same_boundary`: Aynı iki sayfa arasına 1.000 kez art arda sayfa eklendiğinde sıralamanın kesin artan kaldığını ve rebalance eşiğinin paniklemediğini doğrula.
  5. `compaction_preserves_live_entries`: 10.000 silinmiş + 100 canlı vuruşta `compact_below` sonrası tüm 100 canlı vuruşun korunduğunu ve bellek kullanımının >%90 düştüğünü doğrula.
  6. `t033_sync_crdt_auto_merge_zero_conflict` *(Faz 3 CRDT + `T-035` Entegrasyonu)*: Cihaz A Sayfa 1'e 50 vuruş, Cihaz B Sayfa 2'ye 50 vuruş çizip aynı anda senkronize ettiğinde `412` CAS yeniden denemesi + `ink-crdt` otomatik birleştirme sonrasında her iki cihazın da `100` vuruşa ve `0` manuel çakışma kartına yakınsadığını doğrula.
- **Kabul Kriteri:** `1.000` `proptest` vakasında `0` yakınsama hatası; `10.000` operasyonluk birleştirme süresi `< 25 ms` (release, tek çekirdek); sıfır `unsafe` kod.

### (6) Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** İşbirliği modunda `Undo/Redo`'yu kapatma (CollaNote'un en büyük işbirliği eksiği) veya `Undo` için geçmiş durumun tamamını LWW üzerine yazarak diğer kullanıcıların vuruşlarını silme.
- **YAPMA:** `SystemTime::now()` duvar saatine ham LWW olarak güvenme — saat ayarı 5 dakika geri olan tek bir iPad tüm grubun yeni çizimlerini yutar! Daima `HlcTimestamp` + `MAX_HLC_DRIFT_MS` kullan.
- **YAPMA:** `HashMap` üzerinde iterasyon yaparak serileştirme veya sıralama üretme — Rust'ta `HashMap` rastgele tohumludur (*RandomState*), deterministik hash ve yakınsama için yalnızca `BTreeMap` / `BTreeSet` kullan.
- **YAPMA:** `T-033` içinde doğrudan disk I/O veya HTTP çağrısı yapma — `ink-crdt` %100 saf, deterministik, `no_std`-dostu bellek içi durum makinesi kalmalıdır.

---

## `T-034` — Birleşik `CloudStorageAdapter` (`CKSyncEngine` CloudKit + WebDAV/Nextcloud + Google Drive + OneDrive + S3/MinIO)

### (1) Görev Özeti & Kapsam
- **Amaç:** Tek bir **içerik-adresli Zstd parça protokolü (*Content-Addressed Zstd Chunk Protocol*)** arkasında hem Apple kullanıcıları için birinci sınıf **Apple CloudKit (`CKSyncEngine`)** hem de çapraz platform / kendi bulutunu getir (**BYOC**) kullanıcıları için **WebDAV/Nextcloud, Google Drive, OneDrive ve S3/MinIO/R2** depolama adaptörlerini (`crates/ink-sync/`) sunmak.
- **Çözülen Kritik Sorunlar:**
  - CollaNote'un `com.apple.package` + `UIDocument` iCloud Drive mimarisinde yaşanan **`code 1772` kısmi sayfa tahliyesi** ve **kayıtlı `NSFilePresenter` sızıntısı** tamamen ortadan kaldırılır: iCloud senkronizasyonu dosya sistemi paketleri yerine **CloudKit `CKSyncEngine` (`CKRecord` + `CKAsset`)** üzerinden yürütülür!
  - Freenotes'un eksik bıraktığı **WebDAV/Nextcloud/Synology NAS** desteği birinci sınıf adaptör olarak eklenir.
  - 100 MB'lık PDF içeren bir nota 1 çizgi eklendiğinde tüm arşivin yeniden yüklenmesi yerine yalnızca değişen `~2–4 KB`'lık Zstd delta parçası yüklenir (**> %90 bant genişliği tasarrufu**).
- **Bağımlılıklar:** `T-024`, `T-027`. Faz 2 içerik-adresli delta sync bağımsız çalışır; şifreli not kasası `T-028` ile uyumludur (*zero-knowledge cloud*) ve otomatik CRDT birleştirme Faz 3'te `T-033` ile eklenir.

### (2) Kesin Dosya & Modül Haritası
```text
crates/ink-sync/
├── Cargo.toml                        # async-trait, bytes, reqwest (rustls-tls), sha2, zstd, quick-xml, hmac, serde
└── src/
    ├── lib.rs
    ├── protocol.rs                   # CloudStorageAdapter trait, RemoteManifest, ChunkRef, ETag, SyncError
    ├── chunk_store.rs                # Content-addressed Zstd chunking, SHA-256 doğrulama, dedup önbelleği
    └── adapters/
        ├── mod.rs                    # AdapterFactory & ortak HTTP retry/rate-limit middleware
        ├── memory.rs                 # InMemoryCloudAdapter (fault injection, latency, ETag CAS simülatörü — TDD için!)
        ├── webdav.rs                 # RFC 4918 WebDAV / Nextcloud / Synology NAS adaptörü
        ├── gdrive.rs                 # Google Drive REST v3 adaptörü (appDataFolder / InkForge klasörü)
        ├── onedrive.rs               # Microsoft Graph OneDrive adaptörü (approot + chunked upload)
        └── s3.rs                     # Saf Rust AWS SigV4 S3 / MinIO / Cloudflare R2 adaptörü (0 MB AWS SDK!)

apple/InkForgeApp/Workspace/Sync/
├── CloudKitSyncAdapter.swift         # iOS 17+ CKSyncEngine + CKRecord/CKAsset + State.Serialization
├── CloudAuthKeychainStore.swift      # OAuth2 PKCE (ASWebAuthenticationSession) + Keychain token yönetimi
└── SyncBridge.swift                  # Rust UniFFI SyncEngine <-> Swift CloudKit & NetworkMonitor köprüsü
```

### (3) Tam Rust/Swift/Protocol Veri Yapıları & API Sözleşmeleri

```rust
// crates/ink-sync/src/protocol.rs
// UniFFI soğuk-yol köprüsü (docs/CONTRACTS.md §4.2) `RemoteObjectMeta` ve `InkCoreError` ile birebir hizalıdır.
use async_trait::async_trait;
use bytes::Bytes;
pub use ink_contracts::{InkCoreError, RemoteObjectMeta};
use serde::{Deserialize, Serialize};

pub type Sha256Hex = String; // 64 lowercase hex chars
pub type DocId = String;     // 26-char ULID string
pub type ETag = String;

/// `list_prefix` sonuçları için yol + kanonik `RemoteObjectMeta` (`etag`, `byte_size`, `updated_unix_ms`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListedRemoteObject {
    pub path: String,
    pub meta: RemoteObjectMeta,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PutOutcome {
    Created { etag: Option<ETag> },
    AlreadyExisted, // İçerik-adresli parça zaten bulutta vardı -> 0 bayt yeniden yazım!
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteManifest {
    pub schema_version: u32,               // 1
    pub min_reader: u32,                   // İleriye dönük uyumluluk kapısı
    pub doc_id: DocId,
    /// Faz 2 monotonik belge revizyon sayacı (ink-crdt bağımlılığı YOK!).
    pub revision_seq: u64,
    /// Önceki üst manifest SHA-256 özeti (Faz 2 eşzamanlı sapma / çakışma tespiti için).
    pub parent_manifest_hash: Option<Sha256Hex>,
    pub base_snapshot_chunk: Sha256Hex,    // Zstd sıkıştırılmış içerik-adresli temel belge anlık görüntüsü
    pub delta_chunks: Vec<Sha256Hex>,      // Anlık görüntü sonrası artımlı içerik-adresli parça deltaları
    pub asset_chunks: Vec<AssetChunkRef>,  // Deduplicated PDF, ses, görsel parçaları
    pub encrypted_vault: bool,             // true ise tüm parçalar ChaCha20-Poly1305 şifreli
    pub updated_by_device: String,
    pub updated_at_ms: i64,
    /// Opsiyonel Faz 3 (`T-033`) CRDT VersionVector genişletme alanı (Faz 2'de daima `None`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crdt_version_vector_bytes: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetChunkRef {
    pub hash: Sha256Hex,
    pub kind: AssetKind, // Pdf | AudioSegment | Image | Thumbnail
    pub raw_size_bytes: u64,
    pub zstd_size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AssetKind { Pdf, AudioSegment, Image, Thumbnail }

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("ETag önkoşulu başarısız (412 Precondition Failed) — eşzamanlı uzak yazma var")]
    PreconditionFailed { remote_etag: Option<ETag> },
    #[error("Kimlik doğrulama süresi doldu (401/403)")]
    AuthExpired,
    #[error("Bulut depolama kotası dolu (507/403 quota)")]
    QuotaExceeded,
    #[error("Hız sınırı aşıldı (429), {retry_after_secs}s bekle")]
    RateLimited { retry_after_secs: u64 },
    #[error("Parça bütünlüğü bozuk: beklenen {expected}, okunan {actual}")]
    ChecksumMismatch { expected: Sha256Hex, actual: Sha256Hex },
    #[error("Ağ erişilemiyor / zaman aşımı: {0}")]
    Network(String),
    #[error("Sağlayıcı hatası ({status}): {message}")]
    Provider { status: u16, message: String },
}

/// Tüm BYOC adaptörlerinin (WebDAV, GDrive, OneDrive, S3/MinIO) uyguladığı tekil sözleşme.
#[async_trait]
pub trait CloudStorageAdapter: Send + Sync {
    fn provider_id(&self) -> &'static str;

    /// Uzak nesne üstverisini (ETag, boyut) çeker; yoksa Ok(None).
    async fn head(&self, remote_path: &str) -> Result<Option<RemoteObjectMeta>, SyncError>;

    /// İçerik-adresli Zstd parçasını indirir ve SHA-256 doğrulamasını zorunlu kılar.
    async fn get_chunk(&self, hash: &Sha256Hex) -> Result<Bytes, SyncError>;

    /// İçerik-adresli parça (chunks/<h0..2>/<h2..4>/<hash>.zst) yoksa atomik yükler;
    /// zaten varsa yüklemeden PutOutcome::AlreadyExisted döner.
    async fn put_chunk_if_absent(
        &self,
        hash: &Sha256Hex,
        zstd_bytes: Bytes,
    ) -> Result<PutOutcome, SyncError>;

    /// Belge manifestini mevcut ETag'iyle birlikte okur.
    async fn get_manifest(&self, doc_id: &DocId) -> Result<Option<(RemoteManifest, ETag)>, SyncError>;

    /// İyimser eşzamanlılık (Optimistic Concurrency / CAS) ile manifesti günceller:
    /// expected_etag == None -> If-None-Match: * (ilk oluşturma)
    /// expected_etag == Some(e) -> If-Match: <e> (eşleşmezse SyncError::PreconditionFailed)
    async fn put_manifest_if_match(
        &self,
        doc_id: &DocId,
        manifest: &RemoteManifest,
        expected_etag: Option<&ETag>,
    ) -> Result<ETag, SyncError>;

    async fn list_prefix(&self, prefix: &str) -> Result<Vec<ListedRemoteObject>, SyncError>;
    async fn delete(&self, remote_path: &str) -> Result<(), SyncError>;
}

impl From<SyncError> for InkCoreError {
    fn from(err: SyncError) -> Self {
        match err {
            SyncError::PreconditionFailed { remote_etag } => InkCoreError::SyncConflict {
                doc_id: String::new(),
                remote_etag: remote_etag.unwrap_or_default(),
            },
            SyncError::ChecksumMismatch { expected, actual } => InkCoreError::CorruptPackage {
                detail: format!("chunk sha256 mismatch: expected {expected}, got {actual}"),
            },
            other => InkCoreError::StorageIo { detail: other.to_string() },
        }
    }
}
```

```swift
// apple/InkForgeApp/Workspace/Sync/CloudKitSyncAdapter.swift
import CloudKit
import Foundation

/// Apple iOS 17+ CKSyncEngine tabanlı birincil iCloud adaptörü.
/// iCloud Drive com.apple.package kısmi tahliye (code 1772) ve UIDocument presenter sızıntısını tamamen ortadan kaldırır.
@available(iOS 17.0, *)
public actor CloudKitSyncAdapter: CKSyncEngineDelegate {
    public static let zoneID = CKRecordZone.ID(zoneName: "InkForgeWorkspaceV1", ownerName: CKCurrentUserDefaultName)

    public enum RecordType {
        static let docManifest = "IFDocManifest"   // JSON manifest + revisionSeq + parentManifestHash + ETag
        static let deltaChunk  = "IFDeltaChunk"    // < 64 KB inline Data veya > 64 KB CKAsset (Faz 2 delta; Faz 3 CRDT oplog)
        static let chunkBlob   = "IFChunkBlob"     // Değişmez SHA-256 Zstd CKAsset (PDF, ses, görsel)
    }

    private var syncEngine: CKSyncEngine!
    private let stateFileURL: URL
    private let localChunkCacheDir: URL

    public func handleEvent(_ event: CKSyncEngine.Event, syncEngine: CKSyncEngine) async {
        // .stateUpdate -> stateSerialization'ı atomik diske yaz
        // .accountChange -> hesap değişiminde yerel senkron önbelleğini güvenli sıfırla
        // .fetchedRecordZoneChanges -> gelen IFDocManifest / IFDeltaChunk / IFChunkBlob kayıtlarını Rust SyncStateMachine'e (T-035) ilet
        // .sentRecordZoneChanges -> .serverRecordChanged (conflict) yakala -> Faz 2'de SHA-256 sapma tespiti + çift kopya yedek & Çakışma Kartı (Faz 3 T-033 ile otomatik CRDT merge)
    }

    public func nextRecordZoneChangeBatch(
        _ context: CKSyncEngine.SendChangesContext,
        syncEngine: CKSyncEngine
    ) async -> CKSyncEngine.RecordZoneChangeBatch? {
        // Bekleyen yerel chunk'ları önce (bottom-up), manifesti en son gönder (referans bütünlüğü!)
    }
}
```

### (4) Adım Adım Algoritma, Sabitler & Uç Durumlar
1. **İçerik-Adresli Dizin Hiyerarşisi (Tüm BYOC Sağlayıcılarında Ortak):**
   - Parça yolu: `inkforge/v1/chunks/<hash[0..2]>/<hash[2..4]>/<hash>.zst` (256×256 sharding — WebDAV/Nextcloud ve Google Drive'da tek klasörde 10.000+ dosya kaynaklı listeleme yavaşlamasını önler!).
   - Manifest yolu: `inkforge/v1/docs/<doc_ulid>/manifest.json`.
   - Sürüm geçmişi yolu: `inkforge/v1/docs/<doc_ulid>/history/<snapshot_id>.json`.
2. **Alttan Üste (Bottom-Up) Referans Bütünlüğü Kuralı:**
   - Bir belge manifesti ASLA referans verdiği tüm yeni `chunk` ve `delta_chunks` nesneleri buluta başarıyla yüklenmeden (`put_chunk_if_absent` OK) güncellenmez! Böylece ağ yarıda kopsa bile başka bir cihaz asla "eksik parçaya işaret eden bozuk manifest" görmez.
3. **Adaptör Bazlı Protokol Ayrıntıları ve Sabitler:**
   - **WebDAV (`webdav.rs`):** Eksik ara dizinler (`chunks/ab/cd/`) için `MKCOL` (405/301 başarı sayılır), `put_chunk_if_absent` için önce `HEAD` (veya destekleyen sunucularda `PUT` + `If-None-Match: *`), `put_manifest_if_match` için standart HTTP `If-Match: <etag>` (412 -> `SyncError::PreconditionFailed`). Nextcloud/OwnCloud/Synology NAS uyumu için XML `PROPFIND` (`Depth: 1`) ayrıştırıcısı `quick-xml` ile sıfır-panik çalışır.
   - **Google Drive (`gdrive.rs`):** `If-Match` desteği olmayan dosya güncellemeleri için `headRevisionId` kontrolü + atomik metadata/media `PATCH`; `> 5 MiB` PDF parçaları için resumable upload (`uploadType=resumable`, `2 MiB` dilim boyutu).
   - **OneDrive (`onedrive.rs`):** `<= 4 MiB` parçalar tek `PUT`, `> 4 MiB` parçalar `createUploadSession` (`3.276.800 B` — 320 KiB katı — dilimler); manifest CAS için `@odata.etag` + `If-Match`.
   - **S3 / MinIO / R2 (`s3.rs`):** Harici ağır AWS SDK'sı (~4,7 MB) bağlanmaz! Saf Rust **AWS Signature Version 4 (`HMAC-SHA256`)** (~350 satır) + `reqwest` (`rustls`). `put_chunk_if_absent` için `If-None-Match: *` (S3/MinIO/R2'de native conditional put destekli, desteklemeyen eski uçlarda `HEAD` yedekli), `> 16 MiB` PDF'ler için S3 Multipart Upload (`8 MiB` parçalar).
   - **CloudKit (`CloudKitSyncAdapter.swift`):** `CKAsset` yalnızca `> 64 KiB` ikili veriler için kullanılır; küçük delta parçaları (`<= 64 KiB`) doğrudan `CKRecord["payload"]` alanında taşınarak ekstra dosya I/O'su sıfırlanır. `CKError.limitExceeded` durumunda gönderim kümesi otomatik yarıya bölünür (*split-half batching*).
4. **Sıkıştırma & Bütünlük Sabitleri:**
   - `ZSTD_SYNC_LEVEL = 3` (yüksek hız/oran dengesi; zaten sıkıştırılmış JPEG/PDF parçaları için `ZSTD_SKIP_IF_INCOMPRESSIBLE` veya level 1 hızlı geçiş).
   - `MAX_SINGLE_CHUNK_BYTES = 16 * 1024 * 1024` (16 MiB; daha büyük PDF'ler 4 MiB içerik-adresli dilimlere bölünür).
   - Her `get_chunk` sonrası sıkıştırılmamış veya ham baytın SHA-256 özeti `expected` hash ile doğrulanır; 1 bit bozulma bile `ChecksumMismatch` fırlatıp önbelleği zehirlemeden yeniden indirir.
5. **Üstel Geri Çekilme (*Exponential Backoff*) ve Hız Sınırı:**
   - `429 Too Many Requests` / `503 Service Unavailable`: `Retry-After` başlığına uyulur; yoksa `min(2^attempt * 1000ms + jitter(0..500ms), 60_000ms)`, maks. 5 deneme.

### (5) TDD Test Planı & Kabul Kriterleri
- **Test Komutları:**
  - `cargo test -p ink-sync --lib adapters::`
  - `cargo test -p ink-sync --test chunk_protocol_tests`
- **Zorunlu Test Senaryoları:**
  1. `content_addressed_dedup_saves_over_90_percent_bandwidth`: 10 MiB PDF ekli bir notta 1 yeni vuruş eklendikten sonra `InMemoryCloudAdapter` üzerinden taşınan toplam baytın `< 16 KiB` olduğunu (`> %99` tasarruf) doğrula.
  2. `manifest_cas_412_precondition_failed`: İki istemci aynı `etag_v1` ile eşzamanlı `put_manifest_if_match` çağırdığında birinin `Ok(etag_v2)`, diğerinin `Err(SyncError::PreconditionFailed)` aldığını doğrula.
  3. `corrupted_chunk_rejected_by_sha256`: Sunucudan dönen parçada 1 bit çevrildiğinde `get_chunk` çağrısının `Err(SyncError::ChecksumMismatch)` döndüğünü ve yerel diske yazmadığını doğrula.
  4. `webdav_and_s3_wiremock_contract_tests`: `wiremock` / yerel HTTP mock sunucusuyla WebDAV (`MKCOL`, `PROPFIND`, `PUT If-Match`), S3 SigV4 imza doğrulama (`AWS4-HMAC-SHA256` resmi test vektörleri!), Google Drive ve OneDrive istek/yanıt başlıklarını doğrula.
  5. `cloudkit_record_split_on_limit_exceeded`: Swift XCTest ile `CKError.limitExceeded` enjeksiyonunda `CloudKitSyncAdapter`'ın yığını ikiye bölüp yeniden gönderdiğini doğrula.
- **Kabul Kriteri:** Tüm 4 Rust BYOC adaptörü tek `CloudStorageAdapter` uyumluluk test paketinden (`adapter_conformance_suite`) %100 geçer; sıfır gömülü statik kimlik/anahtar; S3 istemci ikili maliyeti `< 150 KB`.

### (6) Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** iCloud senkronizasyonu için `UIDocument` + `com.apple.package` + `NSMetadataQuery` kurma! CollaNote'un sahada yaşadığı `code 1772` kısmi sayfa tahliyesi ve `NSFilePresenter` sızıntısı bu mimarinin yapısal kusurudur — daima `CKSyncEngine` kullan.
- **YAPMA:** İstemci ikilisine statik S3/MinIO/OAuth secret gömme. Kullanıcı kendi BYOC hesabına OAuth2 PKCE veya kullanıcı-girişli WebDAV/S3 anahtarıyla (Keychain saklı) bağlanır.
- **YAPMA:** Parçaları yüklemeden önce manifesti güncelleme — yarım kalmış yükleme başka cihazlarda kırık belgeye yol açar.
- **YAPMA:** Ağır `AWSS3.framework` (4,7 MB) veya `GoogleAPIClientForREST` bağlama — saf Rust `reqwest` + SigV4 ve hafif REST çağrıları paketi `< 45 MB` sınırında tutar.

---

## `T-035` — Delta Senkronizasyon Durum Makinesi, Sürüm Geçmişi ve Çakışma Çözüm UX

### (1) Görev Özeti & Kapsam
- **Amaç:** Yalnızca **`T-034`** (`CloudStorageAdapter`, sıfır `ink-crdt` bağımlılığı!) üzerine kurulu deterministik **İçerik-Adresli SHA-256 Delta Senkronizasyon Durum Makinesi**, arka plan zamanlayıcısı (`BGProcessingTask` / gelecek Android `WorkManager`), **`5 auto + 3 pinned` Sürüm Geçmişi** yöneticisi, **çift kopya korumalı SHA-256 Çakışma Algılayıcısı** ve güvenli **Çakışma Kartı UX**'ini geliştirmek.
- **Faz 2 vs. Faz 3 Net Sınırı:**
  - **Faz 2 (`T-035`):** İçerik-adresli delta sync (yalnızca değişen SHA-256 parçalar taşınır, `> %90` bant genişliği tasarrufu), tek yönlü hızlı-ileri (*fast-forward*) güncelleme, eşzamanlı düzenlemelerde `412 PreconditionFailed` / `parent_manifest_hash` SHA-256 çakışma tespiti, **her iki kopyayı da kaybetmeden koruyan otomatik yedek (`ConflictSafetyBackup` / `KeepBothDuplicate`)** ve **Çakışma Kartı UX (`ConflictResolutionSheet`)**.
  - **Faz 3 (`T-033`):** `ink-crdt` eklendiğinde `ReconcilingDelta` kancası üzerinden farklı sayfa/vuruşlardaki eşzamanlı düzenlemelerin otomatik CRDT birleştirilmesi (ve ilgili CRDT merge testleri) devreye girer.
  - `BGProcessingTask` ve ağ politikaları (Wi-Fi-only, Low Data Mode) sayesinde pil tüketimi en aza indirilir; senkronizasyon sürerken ana tuval asla kilitlenmez.
- **Bağımlılıklar:** `T-034`. Faz 2'de içerik-adresli delta sync, SHA-256 çakışma tespiti ve her iki kopyayı koruyan Çakışma Kartı bağımsız çalışır; otomatik CRDT birleştirme Faz 3'te `T-033` ile devreye girer.

### (2) Kesin Dosya & Modül Haritası
```text
crates/ink-sync/src/
├── state_machine.rs          # SyncStateMachine, SyncPhase, SyncPolicy, SyncRunReport
├── history.rs                # SnapshotManager (5 auto FIFO + 3 pinned), ChangeSignature, stroke_delta_threshold
├── conflict.rs               # IrreducibleConflictDetector, ConflictResolutionChoice, SafeBackupGuard
└── error_log.rs              # FailureOnlySyncLog (hata odaklı gözlemlenebilirlik + tanı dışa aktarma)

apple/InkForgeApp/Workspace/Sync/
├── BackgroundSyncScheduler.swift   # BGProcessingTask + BGAppRefreshTask + NWPathMonitor
├── VersionHistorySheet.swift       # SwiftUI 5 Auto / 3 Pinned anlık görüntü tarayıcı & tek dokunuşla geri yükle
├── ConflictResolutionSheet.swift   # Yan yana küçük resim, cihaz adı, "Newer" rozeti, 3 güvenli seçim kartı
└── SyncStatusPillView.swift        # Engellemesiz (non-blocking) araç çubuğu ilerleme/hata rozeti
```

### (3) Tam Rust/Swift/SQL Veri Yapıları & API Sözleşmeleri

```rust
// crates/ink-sync/src/state_machine.rs
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncPhase {
    Idle,
    CheckingRemote,
    PullingMissingChunks,
    ReconcilingDelta,       // Faz 2: SHA-256 fast-forward veya sapma/çakışma tespiti (Faz 3 T-033: CRDT merge kancası)
    PushingLocalChunks,
    CommittingManifest,
    ConflictDetected,
    Synced,
    BackoffWait,
    PausedOffline,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncPolicy {
    pub wifi_only: bool,
    pub respect_low_data_mode: bool,
    pub auto_sync_debounce_ms: u64,        // varsayılan: 3_000 ms (son vuruştan 3 sn sonra delta it)
    pub background_interval_secs: u64,     // varsayılan: 900 s (15 dk)
    pub compact_deltas_after_count: usize, // varsayılan: 64 delta chunk -> yeni base snapshot oluştur
    pub max_concurrent_chunk_transfers: usize, // varsayılan: 4
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncRunReport {
    pub doc_id: DocId,
    pub phase: SyncPhase,
    pub chunks_uploaded: u32,
    pub chunks_downloaded: u32,
    pub bytes_uploaded: u64,
    pub bytes_downloaded: u64,
    pub applied_delta_chunks: u32,
    pub detected_conflict: Option<SyncConflictInfo>,
    pub elapsed_ms: u64,
}
```

```rust
// crates/ink-sync/src/history.rs
pub const MAX_AUTO_SNAPSHOTS: usize = 5;
pub const MAX_PINNED_SNAPSHOTS: usize = 3;
pub const AUTO_SNAPSHOT_INTERVAL_SECS: u64 = 3_600; // 60 dakika
pub const STROKE_DELTA_THRESHOLD: u32 = 20;         // Gereksiz boş snapshot önleyici eşik

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeSignature {
    pub page_ids_hash: [u8; 32],
    pub total_stroke_count: u64,
    pub attachment_ids_hash: [u8; 32],
    pub audio_fingerprint: [u8; 32],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SnapshotKind {
    Auto,
    Pinned { label: String },
    ConflictSafetyBackup { reason: String }, // Çakışma öncesi koruma kopyası (auto kuyruğuna düşer)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionSnapshot {
    pub snapshot_id: String,            // ULID
    pub doc_id: DocId,
    pub kind: SnapshotKind,
    pub manifest_hash: Sha256Hex,       // Var olan immutable parçalara işaret eder (~2 KB!)
    pub thumbnail_hash: Option<Sha256Hex>,
    pub created_at_ms: i64,
    pub device_name: String,
    pub page_count: u32,
    pub stroke_count: u64,
    pub signature: ChangeSignature,
}

pub struct SnapshotManager;
impl SnapshotManager {
    /// Son otomatik anlık görüntüden beri >= 60 dk geçtiyse VE (signature değişti VE |delta_strokes| >= 20
    /// veya sayfa/ek/ses değiştiyse) yeni Auto snapshot alır; > 5 ise en eski Auto'yu FIFO siler.
    pub fn maybe_capture_auto(
        &self,
        existing: &mut Vec<VersionSnapshot>,
        current_sig: ChangeSignature,
        now_ms: i64,
        make_snapshot: impl FnOnce() -> VersionSnapshot,
    ) -> Option<VersionSnapshot>;

    /// En fazla 3 adet manuel/sabitlenmiş (Pinned) anlık görüntü oluşturur; 3 doluysa Err(PinnedLimitReached).
    pub fn pin_manual(
        &self,
        existing: &mut Vec<VersionSnapshot>,
        label: String,
        snapshot: VersionSnapshot,
    ) -> Result<(), HistoryError>;
}
```

```rust
// crates/ink-sync/src/conflict.rs
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConflictReason {
    /// Faz 2: İki cihaz aynı `parent_manifest_hash` üzerinden eşzamanlı sapma üretti (ETag 412 / SHA-256 uyuşmazlığı).
    ConcurrentManifestDivergence {
        base_hash: Option<Sha256Hex>,
        local_hash: Sha256Hex,
        remote_hash: Sha256Hex,
    },
    PdfBinaryReplacedConcurrently,
    VaultKeyEpochDiverged,
    UnsupportedMinReaderVersion { required: u32, supported: u32 },
    CorruptedRemoteManifest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncConflictInfo {
    pub doc_id: DocId,
    pub reason: ConflictReason,
    pub local_summary: VersionCardMeta,
    pub remote_summary: VersionCardMeta,
    /// Çakışma anında otomatik olarak alınan yerel koruma yedeği kimliği (sıfır veri kaybı garantisi!).
    pub safety_backup_snapshot_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionCardMeta {
    pub device_name: String,
    pub modified_at_ms: i64,
    pub page_count: u32,
    pub stroke_count: u64,
    pub thumbnail_chunk: Option<Sha256Hex>,
    pub is_newer: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConflictResolutionChoice {
    KeepLocal,          // Yerel sürümü yeni ETag ile buluta yazar; uzak sürümün manifestini geçmişe yedekler
    KeepCloud,          // ÖNCE yerel sürümü ConflictSafetyBackup olarak tarihçeye kaydeder, sonra bulutu uygular!
    KeepBothDuplicate,  // Yerel kopyayı "<Not Adı> (Çakışma — <Cihaz>)" olarak yeni DocId ile çoğaltır
}
```

### (4) Adım Adım Algoritma, Sabitler & Uç Durumlar

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> CheckingRemote: "Debounce 3s / BGTask / Manuel Tetik"
    CheckingRemote --> PausedOffline: "Ağ Yok veya Wi-Fi-Only/LowData Engeli"
    CheckingRemote --> Synced: "local_etag == remote_etag & local_dirty == false"
    CheckingRemote --> PullingMissingChunks: "remote_etag değişmiş"
    CheckingRemote --> PushingLocalChunks: "remote değişmemiş & local_dirty == true"

    PullingMissingChunks --> ReconcilingDelta: "Tüm eksik Zstd parçaları SHA-256 doğrulandı"
    ReconcilingDelta --> ConflictDetected: "Faz 2 SHA-256 sapması (412 / diverged parent) -> Çift Kopya Yedek!"
    ReconcilingDelta --> Synced: "Fast-forward uzak güncelleme temiz uygulandı (local_dirty == false)"

    PushingLocalChunks --> CommittingManifest: "Bottom-up tüm yeni parçalar yüklendi"
    CommittingManifest --> Synced: "If-Match 200 OK (yeni ETag kaydedildi)"
    CommittingManifest --> PullingMissingChunks: "412 PreconditionFailed -> uzak manifesti çek & sapmayı doğrula"
    CommittingManifest --> BackoffWait: "429 / 5xx / Ağ Kopması"

    ConflictDetected --> Synced: "Kullanıcı KeepLocal / KeepCloud / KeepBothDuplicate seçti"
    BackoffWait --> CheckingRemote: "Üstel geri çekilme zamanlayıcısı doldu"
```

1. **Faz 2 SHA-256 Sapma Tespiti & Çift Kopya Koruma (`412 PreconditionFailed`):** `CommittingManifest` aşamasında başka bir cihaz manifesti güncellediyse sunucu `412` döner. Durum makinesi uzak manifesti ve eksik parçaları çeker (`PullingMissingChunks -> ReconcilingDelta`), her iki cihazın da farklı yerel değişiklikler yaptığını SHA-256 `parent_manifest_hash` üzerinden deterministik olarak tespit eder, **hiçbir veriyi ezmeden** yerel kopyayı derhal `ConflictSafetyBackup` olarak Sürüm Geçmişine kilitler ve kullanıcıya 3 güvenli seçenekli **Çakışma Kartı UX** (`KeepLocal` / `KeepCloud` / `KeepBothDuplicate`) sunar. *(Otomatik CRDT birleştirme kancası Faz 3 `T-033` ile bu aşamaya takılır.)*
2. **Delta Sıkıştırma (Rollup Compaction):** `remote_manifest.delta_chunks.len() >= 64` olduğunda istemci güncel belge durumundan tek bir yeni `base_snapshot_chunk` üretip `delta_chunks = []` olarak kaydeder; böylece yeni açılan bir cihaz yüzlerce küçük delta dosyası indirmek zorunda kalmaz.
3. **Eşzamanlılık Koruması (Sync vs. Manual Backup):** Belge bazlı okuma/yazma kilidi (`DocSyncLease`) kullanılır. Aktif senkronizasyon sürerken kullanıcı açık belgeye **çizim yapmaya kesintisiz devam edebilir** (yeni değişiklikler yerel kuyruğa eklenir ve bir sonraki 3 s debounce turunda itilir); yalnızca tam yerel yedek dışa/içe aktarma (`Manual Backup/Restore`) ile bulut senkronizasyonu karşılıklı dışlanır.
4. **Arka Plan Zamanlayıcısı (`BackgroundSyncScheduler.swift`):**
   - `BGTaskScheduler.shared.register(forTaskWithIdentifier: "app.inkforge.sync.processing", ...)` kaydedilir.
   - `expirationHandler` tetiklendiğinde mevcut HTTP parça yüklemesi temizce iptal edilir; içerik-adresli parçalar atomik olduğundan yarım kalan yükleme bir sonraki uyanışta kaldığı parçadan devam eder (*resumable by design*).
   - `NWPathMonitor` üzerinden `path.isExpensive` (hücresel) ve `path.isConstrained` (Low Data Mode) bayrakları `SyncPolicy` ile denetlenir.
5. **Sürüm Geçmişi & Geri Yükleme Güvenliği:**
   - Geri yükleme işlemi mevcut belge durumunu yok etmez: önce güncel `HEAD` manifesti `ConflictSafetyBackup` olarak anlık görüntüye alınır, ardından seçilen geçmiş anlık görüntüsündeki `base_snapshot_chunk + delta_chunks` yüklenerek bir sonraki `revision_seq` ile yazılır; böylece geri yükleme diğer cihazlara da tutarlı olarak senkronize olur!

### (5) TDD Test Planı & Kabul Kriterleri
- **Test Komutları:**
  - `cargo test --locked -p ink-sync --test state_machine_tests`
  - `cargo test --locked -p ink-sync --test history_and_conflict_tests`
- **Zorunlu Test Senaryoları (Faz 2 — Sıfır `ink-crdt` Bağımlılığı!):**
  1. `concurrent_two_devices_divergence_preserves_both_and_opens_conflict_card`: Cihaz A ve Cihaz B aynı `manifest_v1` üzerinden çevrimdışı farklı düzenlemeler yapıp eşzamanlı senkronize ettiğinde `412 PreconditionFailed` → SHA-256 sapma tespiti → otomatik `ConflictSafetyBackup` kaydı → `SyncPhase::ConflictDetected` (`ConflictReason::ConcurrentManifestDivergence`) üretildiğini ve `KeepBothDuplicate` seçildiğinde **her iki cihazın verisinin %100 eksiksiz korunduğunu** doğrula. *(Otomatik CRDT birleştirme testi Faz 3 `T-033` içindedir.)*
  2. `offline_to_online_mid_upload_crash_recovery`: `InMemoryCloudAdapter` 3. parçada ağ kesintisi enjekte eder; yeniden başlatmada önceki 2 parçanın `AlreadyExisted` ile yeniden yüklenmediğini ve belge bütünlüğünün korunduğunu doğrula.
  3. `history_fifo_5_auto_3_pinned_invariant`: 8 otomatik + 3 sabitlenmiş anlık görüntü üretildiğinde tam olarak son 5 otomatik + 3 sabitlenmişin kaldığını, 4. sabitlenmişin reddedildiğini ve `stroke_delta < 20` iken yeni otomatik anlık görüntü alınmadığını doğrula.
  4. `keep_cloud_conflict_always_saves_local_backup`: Çakışmada `KeepCloud` seçildiğinde yerel sürümün önce `ConflictSafetyBackup` `VersionSnapshot` olarak kaydedildiğini ve tek dokunuşla geri yüklenebilir olduğunu doğrula.
- **Kabul Kriteri:** Faz 2 `ink-sync` derlemesinde `0` `ink-crdt` bağımlılığı; içerik-adresli delta sync'te `> %90` bant genişliği tasarrufu; eşzamanlı sapma ve kesintide `%0` veri kaybı (çift kopya garantisi + Çakışma Kartı); 5 auto + 3 pinned tarihçe kuralı tam uyumlu.

### (6) Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** Senkronizasyon çalışırken kullanıcının not açmasını veya çizim yapmasını kilitleme (Freenotes'un `cannotClickHint` anti-pattern'i).
- **YAPMA:** Her saat başı değişmemiş notların tam kopyasını tarihçeye kopyalayarak GB'larca disk tüketme — mutlaka `ChangeSignature` + içerik-adresli manifest referansı kullan.
- **YAPMA:** `KeepCloud` seçildiğinde yerel sürümü tarihçe yedeği almadan doğrudan silme.
- **YAPMA:** Android tarafında gelecekte uzun süreli senkronizasyon için 6 saatlik `dataSync` FGS sınırını aşan tek servis kurma — daima kesilebilir parça bazlı `WorkManager` / `BGProcessingTask` tasarla.

---

## `T-036` — Gerçek Zamanlı İşbirliği Protokolü, Sesli Çalışma Odaları ve 60 KB Yerel Wi-Fi HTTP Aktarımı

### (1) Görev Özeti & Kapsam
- **Amaç:** İki kritik ağ özelliğini yalın, düşük gecikmeli ve sıfır şişkinlikle teslim etmek:
  1. **Gerçek Zamanlı İşbirliği Protokolü (`crates/ink-sync/src/collab/`):** Kompakt ikili WebSocket delta çerçeveleri (`StrokeAdd`, `StrokeTombstone`, `LaserCursor`, `PageOp`), nesne deposu anlık görüntü önyüklemesi (*object-store snapshot bootstrap*), `VersionVector` delta yakalama (*catch-up* — CollaNote'un 5 dakikalık tam yeniden indirmesinin yerine!), rol ve anti-spam moderasyon modeli ve opsiyonel **audio-only LiveKit WebRTC** sesli çalışma odaları.
  2. **60 KB Yerel Wi-Fi HTTP Tarayıcı Aktarımı (`apple/InkForgeApp/TransferViaHTTP/`):** Aynı Wi-Fi / Hotspot üzerindeki herhangi bir bilgisayar tarayıcısından bulutsuz, kablosuz `.lnote` / PDF / DOCX / PPTX yükleme ve dışa aktarım indirme sunucusu (`Bonjour _http._tcp` + QR kod + tek-cihaz kilidi + sıfır-kopya tarayıcı içi STORED ZIP32).
- **Bağımlılıklar:** `T-025`, `T-032`, `T-033`, `T-034`, `T-035`. (Kompakt vuruş kodeki, dışa aktarım motoru, `ink-crdt` oplog, bulut nesne deposu snapshot önyüklemesi ve delta sync durum makinesi üzerine kurulur.)

### (2) Kesin Dosya & Modül Haritası
```text
crates/ink-sync/src/collab/
├── mod.rs                      # CollabClientState, RoomSessionConfig
├── wire.rs                     # İkili WebSocket çerçeve kodeki (header + postcard + opsiyonel Zstd)
├── catchup.rs                  # VersionVector delta catch-up vs snapshot bootstrap karar motoru
├── moderation.rs               # RoomRole, TokenBucketRateLimiter, PublicRoomGuard
└── lan_zip_validator.rs        # LAN üzerinden gelen ZIP/paketlerde path-traversal & zip-bomb koruması

apple/InkForgeApp/Collab/
├── CollabWebSocketClient.swift # URLSessionWebSocketTask + exponential backoff + auto-rejoin
├── LaserCursorOverlayView.swift# 30 Hz interpolasyonlu kalıcı-olmayan (ephemeral) uzak lazer imleci
├── VoiceRoom/
│   ├── VoiceRoomService.swift  # Kısa ömürlü JWT VoiceTicket (15s timeout) + Audio-Only LiveKit oda yöneticisi
│   ├── VoiceMicMeter.swift     # Accelerate/vDSP vektörlü RMS -> [-50, -10] dBFS normalize ölçer
│   └── VoiceBarView.swift      # Not üstü buzlu cam ses çubuğu + Recording mutual exclusion guard

apple/InkForgeApp/TransferViaHTTP/
├── LANTransferServer.swift     # Apple Network.framework (NWListener) hafif HTTP/1.1 + RFC 6455 WS sunucusu
├── BonjourAdvertiser.swift     # NWListener.Service(type: "_http._tcp") + QR & .local adres çözümleyici
├── LANTransferView.swift       # SwiftUI QR kod, tıklanabilir URL, canlı aktarım ilerleme halkası
└── WebAssets/                  # TOPLAM <= 60 KiB (sıfır harici CDN, sıfır JS framework!)
    ├── index.html              # Sürükle-bırak yükleme + dışa aktarım seçici (~5 KB)
    ├── in-use.html             # Tek-cihaz kilidi bilgi sayfası (~2 KB)
    ├── style.css               # Minimal responsive tema (~8 KB)
    ├── app.js                  # WS ilerleme + reload job adoption + XHR indirme/yükleme (~16 KB)
    └── stored-zip.js           # Sıfır-kopya tarayıcı-içi STORED ZIP32 (8 MiB dilimli CRC-32) (~7 KB)
```

### (3) Tam Rust/Swift/Protocol Veri Yapıları & API Sözleşmeleri

#### A. İkili WebSocket Çerçeve Biçimi (`wire.rs` — `docs/CONTRACTS.md §6` Kanal Önekleri ile Birebir Uyumlu)
Her WebSocket `Binary` mesajı 8 baytlık sabit başlık + gövdeden oluşur (CollaNote'un uzun İngilizce Socket.IO metin olaylarına göre **~5–8× daha küçük**). İlk bayt (`channel_prefix`), `docs/CONTRACTS.md §6` kanonik kanal ayrımına birebir uyar:
- `0x01`: **Ephemeral / Geçici Kanal (30 Hz)** — canlı çizim önizlemesi, imleç, `LaserCursor` (CRDT/diske ASLA yazılmaz).
- `0x02`: **Durable / Kalıcı CRDT Kanalı** — `DocumentOp` / `StrokeOp` ikili paketi (`~150–400 B`), `CatchUpDelta`, sohbet, moderasyon.
- `0x03`: **Snapshot / Bootstrap Kanalı** — geç katılan istemci için içerik-adresli parça listesi + `VersionVector`.

```text
+-------------------+---------------+---------------+-------------------------------+
| channel (1 B)     | version (1 B) | flags (1 B)   | reserved (1 B)                |
| 0x01 / 0x02 / 0x03| 0x01          | bit0: ZSTD    | 0x00                          |
+-------------------+---------------+---------------+-------------------------------+
| payload_len (u32 BE, 4 B, maks. 4 MiB / çerçeve)                                  |
+-----------------------------------------------------------------------------------+
| postcard-encoded CollabFrame (flags & 1 ise Zstd sıkıştırılmış)                   |
+-----------------------------------------------------------------------------------+
```

```rust
// crates/ink-sync/src/collab/wire.rs
use ink_crdt::{ActorId, DocumentOp, EntityId, VersionVector};
use serde::{Deserialize, Serialize};

pub const CHANNEL_EPHEMERAL: u8 = 0x01; // 30 Hz geçici imleç/lazer/canlı önizleme
pub const CHANNEL_DURABLE: u8   = 0x02; // Kalıcı CRDT StrokeOp / DocumentOp / CatchUpDelta
pub const CHANNEL_SNAPSHOT: u8  = 0x03; // Snapshot bootstrap manifest + VersionVector
pub const WIRE_VERSION: u8 = 1;
pub const FLAG_ZSTD_COMPRESSED: u8 = 0x01;
pub const MAX_WS_FRAME_BYTES: usize = 4 * 1024 * 1024;
pub const DELTA_COMPACTION_CATCHUP_LIMIT: usize = 5_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum RoomRole {
    Banned = 0,
    Viewer = 1,
    Commenter = 2,
    Editor = 3,
    Moderator = 4,
    Owner = 5,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CollabFrame {
    // Oturum & Varlık (CHANNEL_DURABLE)
    Hello { protocol_version: u8, replica_id: u64, device_name: String },
    JoinRoom { room_id: String, auth_ticket: String, last_known_vv: VersionVector },
    JoinAck {
        room_id: String,
        assigned_role: RoomRole,
        online_users: Vec<OnlineParticipant>,
        catchup_plan: CatchUpPlan,
    },
    PresenceUpdate { actor_id: ActorId, display_name: String, role: RoomRole, active_page_id: Option<String>, is_online: bool },

    // CRDT Delta Operasyonları (CHANNEL_DURABLE — CONTRACTS.md §6 StrokeOp / DocumentOp)
    OpBatch { ops: Vec<DocumentOp> },
    OpAck { highest_seq: u64 },

    // Geçici (CHANNEL_EPHEMERAL 0x01 — diske veya CRDT'ye ASLA yazılmaz, 30 Hz throttled)
    LaserCursor { actor_id: ActorId, page_id: String, x: f32, y: f32, rgba: u32, active: bool },

    // Delta Yakalama & Snapshot Bootstrap (CHANNEL_DURABLE / CHANNEL_SNAPSHOT 0x03)
    CatchUpRequest { since_vv: VersionVector },
    CatchUpDelta { ops: Vec<DocumentOp>, has_more: bool },
    SnapshotRequired { manifest_url: String, manifest_sha256: String, snapshot_vv: VersionVector },

    // Sohbet & Moderasyon (CHANNEL_DURABLE)
    ChatMessage { msg_id: EntityId, sender: ActorId, text: String, reply_to: Option<EntityId>, sent_at_ms: i64 },
    ModerationCommand { target_actor: ActorId, action: ModerationAction },
    RateLimitWarning { retry_after_ms: u32, reason: RateLimitReason },
    Ping { nonce: u64 },
    Pong { nonce: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CatchUpPlan {
    UpToDate,
    SendDeltas { estimated_ops: u32 },
    BootstrapFromSnapshot { manifest_url: String, manifest_sha256: String, snapshot_vv: VersionVector },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModerationAction {
    MuteVoice,
    KickFromRoom,
    TempBan { duration_secs: u32, reason_code: u8 }, // örn. 300 s (5 dk)
    PermanentBan,
    SetRole(RoomRole),
    DeleteChatMessage(EntityId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RateLimitReason { StrokeFlood, BulkEraseGuard, OversizedStrokeGuard, InviteCooldown }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnlineParticipant {
    pub actor_id: ActorId,
    pub display_name: String,
    pub role: RoomRole,
    pub is_mic_on: bool,
}
```

#### B. Audio-Only Sesli Çalışma Odası Sözleşmesi (`VoiceRoomService.swift`)
```swift
// apple/InkForgeApp/Collab/VoiceRoom/VoiceRoomService.swift
public struct VoiceTicket: Codable, Sendable {
    public let url: URL              // LiveKit SFU wss:// adresi
    public let token: String         // Kısa ömürlü JWT (canPublish sunucu tarafından role göre kısıtlı)
    public let identity: String
    public let canTalk: Bool         // Misafir veya banned -> false (yalnızca dinleyici)
    public let isModerator: Bool
    public let reason: String?
}

public protocol AudioSessionArbiter: Sendable {
    /// T-037 yerel ses kaydı ile LiveKit sesli çalışma odası arasında karşılıklı dışlama (mutual exclusion).
    func requestVoiceRoomStart() async throws
    func releaseVoiceRoom() async
}
```

#### C. Yerel Wi-Fi HTTP/WS Aktarım Uç Noktaları (`LANTransferServer.swift`)
| Yöntem & Yol | Amaç | Güvenlik / Sözleşme |
| :--- | :--- | :--- |
| `GET /` | Ana tek-sayfa LAN aktarım arayüzü (`index.html`) | Aktif başka WS istemcisi varsa `in-use.html` (`423 Locked` / tek-cihaz kilidi) |
| `GET /ws` | RFC 6455 WebSocket ilerleme & varlık kanalı | Bağlantı açılışında tek-cihaz kilidi alır, `beforeunload` / kopmada serbest bırakır |
| `POST /upload` | Multipart `.lnote`, `.pdf`, `.docx`, `.pptx`, görsel yükleme | Maks. dosya boyutu kontrolü + `lan_zip_validator.rs` path-traversal/zip-bomb doğrulaması |
| `GET /export/catalog` | Aktif notun sayfa sayısı ve desteklenen biçimler | JSON `{ docName, pageCount, formats: ["lnote","pdf","pngZip","pptx"] }` |
| `POST /export` | Asenkron arka plan dışa aktarım işi başlatma (`T-032`) | `{ format, firstPage, lastPage }` -> `{ jobId }` (HTTP zaman aşımını önler!) |
| `GET /export/file?job=<id>` | Hazır çıktıyı akışlı indirme | RFC 5987 `Content-Disposition: attachment; filename*=UTF-8''...` |

### (4) Adım Adım Algoritma, Sabitler & Uç Durumlar
1. **Delta Yakalama (*Catch-Up*) vs. Snapshot Bootstrap:**
   - İstemci odaya ilk kez katıldığında (`last_known_vv` boş) sunucu `CatchUpPlan::BootstrapFromSnapshot` döner -> istemci nesne deposundan (`T-034`) sıkıştırılmış anlık görüntüyü indirir, ardından `CatchUpRequest { since_vv: snapshot_vv }` göndererek anlık görüntü alındıktan sonra gerçekleşen canlı deltaları kesintisiz uygular.
   - İstemci arka planda 5–60 dakika uyuyup döndüğünde CollaNote gibi körlemesine tüm `.cnote` dosyasını yeniden indirmez! `JoinRoom { last_known_vv }` gönderir; kaçırılan op sayısı `<= 5_000` (`DELTA_COMPACTION_CATCHUP_LIMIT`) ise yalnızca eksik `DocumentOp` paketi milisaniyeler içinde akar. Yalnızca `> 5_000` op kaçırılmışsa `BootstrapFromSnapshot`'a düşer.
2. **Anti-Spam & Moderasyon Korumaları (`moderation.rs`):**
   - Her `Editor` için token-bucket hız sınırı: `MAX_STROKES_PER_SEC = 25`, patlama (*burst*) `60`; genel odalarda `MAX_BULK_ERASE_PER_10S = 40` vuruş (toplu vandalizm koruması); tek vuruş sınır kutusu sayfa alanının `%85`'ini aşarsa (ve kullanıcı `Moderator`/`Owner` değilse) reddedilir (`OversizedStrokeGuard`).
   - `Viewer` ve `Banned` rollerinden gelen tüm mutasyon çerçeveleri sunucu ve istemci doğrulamasında reddedilir.
3. **Audio-Only WebRTC Bütçesi & NEON/vDSP Mikrofon Ölçer (`VoiceMicMeter.swift`):**
   - LiveKit bağımlılığı özel **audio-only** derleme/yapılandırma profiliyle (video codec ve `ScreenCaptureKit` hariç; hedef `<= 4 MB`) ve opsiyonel modül olarak bağlanır; varsayılan katılımda mikrofon daima kapalıdır (`isMicOn = false`).
   - Mikrofon tepe/RMS hesabı `Accelerate` (`vDSP_rmsqv`) ile vektörel yürütülür:
     $$\text{rms} = \max(10^{-6},\; \text{vDSP\_rmsqv}(s)), \quad \text{dB} = 20 \log_{10}(\text{rms}), \quad \text{level} = \text{clamp}\!\left(\frac{\text{dB} + 50.0}{40.0},\; 0.0,\; 1.0\right)$$
   - `VoiceRoomService` REST bilet isteklerinin zaman aşımı kesin olarak **`15.0 s`** ayarlanır. `T-037` yerel ses kaydı aktifse `AudioSessionArbiter` ses odasına katılımı engeller (`"Önce not ses kaydını durdurun"`).
4. **LAN HTTP Aktarımı — Sıfır-Kopya Tarayıcı STORED ZIP32 & Güvenlik:**
   - macOS Finder'dan tarayıcıya sürüklenen `.lnote` paket klasörleri `webkitGetAsEntry().isDirectory` ile algılanır; `stored-zip.js` DEFLATE sıkıştırması çalıştırmadan (`method = 0`, `UTF-8 flag = 0x0800`) **8 MiB dilimli IEEE 802.3 CRC-32 (`0xedb88320`)** hesaplayıp `[localHeader, fileHandle, ..., centralDir, eocd]` dizisini tek bir `Blob` olarak akıtır — 1 GB'lık paket tarayıcı RAM'inde çift kopyalanmaz!
   - Sunucu tarafında (`lan_zip_validator.rs`) her ZIP girdisi kontrol edilir: `..` içeren yollar, mutlak yollar (`/etc/...`), symlink girdileri ve açılmış boyut `> 4 GiB` veya sıkıştırma oranı `> 100×` (zip-bomb) anında reddedilir.
   - `Info.plist` içinde **YALNIZCA `NSAllowsLocalNetworking: true`** + `NSBonjourServices: ["_http._tcp"]` + `NSLocalNetworkUsageDescription` tanımlanır; asla global `NSAllowsArbitraryLoads: true` açılmaz!
   - Tarayıcı dışa aktarım sırasında yenilenirse (*page reload*), `/ws` yeniden bağlandığında aktif `exportProgress`/`exportReady` işini otomatik devralır (*reload job adoption*).

### (5) TDD Test Planı & Kabul Kriterleri
- **Test Komutları:**
  - `cargo test -p ink-sync --lib collab::`
  - `cargo test -p ink-sync --test lan_security_tests`
- **Zorunlu Test Senaryoları:**
  1. `wire_codec_roundtrip_and_zstd_threshold`: `> 512 B` `OpBatch` çerçevelerinin `FLAG_ZSTD_COMPRESSED` ile sıkıştırıldığını, `< 512 B` `LaserCursor` çerçevelerinin sıkıştırmasız `< 64 B` kaldığını ve round-trip eşitliğini doğrula.
  2. `catchup_decision_delta_vs_snapshot`: 200 eksik op için `SendDeltas`, 5.500 eksik op için `BootstrapFromSnapshot` kararı verildiğini doğrula.
  3. `anti_spam_rate_limiter_blocks_vandalism`: `Editor` 1 saniyede 100 vuruş veya 10 saniyede 60 toplu silme gönderdiğinde `RateLimitWarning` üretildiğini; `Owner`/`Moderator`'un engellenmediğini doğrula.
  4. `lan_zip_validator_blocks_path_traversal_and_zip_bomb`: `../../evil.sh`, `/abs/path`, ve sahte `10 GiB` boyutlu zip başlıklarının `Err(UnsafeArchive)` ile reddedildiğini doğrula.
  5. `web_assets_bundle_size_under_60kb`: CI testinde `apple/InkForgeApp/TransferViaHTTP/WebAssets/` toplam dosya boyutunun **`<= 61.440 B` (60 KiB)** ve dış `http://`/`https://` CDN referans sayısının **`0`** olduğunu doğrula.
- **Kabul Kriteri:** LAN aktarım web paketi `<= 60 KiB`, sıfır CDN; `LaserCursor` çerçeve boyutu `<= 48 B`; işbirliği odasında `Undo/Redo` canlı çalışır; arka plandan dönüşte `< 5.000` op farkında sıfır tam paket indirmesi.

### (6) Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** Socket.IO + Starscream bağlayıp İngilizce cümlelerle JSON olayları yayınlama — saf `URLSessionWebSocketTask` + ikili `CollabFrame` hem 1 MB+ framework tasarrufu hem 5× bant genişliği kazancı sağlar.
- **YAPMA:** Sesli çalışma odası için tam video destekli 12,4 MB'lık `LiveKitWebRTC.framework` gömme — audio-only derleme ve opsiyonel modül sınırını koru.
- **YAPMA:** LAN HTTP sunucusu için `NSAllowsArbitraryLoads: true` açma — `NSAllowsLocalNetworking: true` yerel ağ için yeterlidir ve genel HTTPS güvenliğini delmez.
- **YAPMA:** `LaserCursor` paketlerini CRDT oplog'una veya diske kaydetme — lazer işaretçi %100 geçicidir (*ephemeral*).
