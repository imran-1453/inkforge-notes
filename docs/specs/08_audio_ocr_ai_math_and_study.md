# Spesifikasyon 08 — Ses-Mürekkep Senkronu, Cihaz İçi ASR/OCR, Sıfır-Ağırlıklı AI, On-Demand Matematik CAS ve Öğrenci Çalışma Ekosistemi (`T-037`..`T-042`)

> **Sahip:** Dev B (Süleyman / `@Suleyman-k` — Storage, Sync, Collaboration, AI & Study Lead)  
> **Kapsam:** `T-037`, `T-038`, `T-039`, `T-040`, `T-041`, `T-042`  
> **Hedef Modüller:** `crates/ink-study/`, `crates/ink-ocr-prep/` *(T-039'da eklenir)*, `crates/ink-math-cas/` *(T-041'de eklenir)*, `apple/InkForgeApp/AudioAI/`, `apple/InkForgeApp/Study/`, `apple/Extensions/LiveActivityExtension/`  
> **Üst Sözleşmeler:** [00_MASTER_ARCHITECTURE.md](../00_MASTER_ARCHITECTURE.md) · [CONTRACTS.md](../CONTRACTS.md) *(Bölüm 8 Soğuk Yol UI Sözleşmeleri dahil)* · [TASKBOARD.md](../TASKBOARD.md) · [05_document_format_storage_and_undo.md](./05_document_format_storage_and_undo.md) · [07_crdt_sync_cloud_and_collab.md](./07_crdt_sync_cloud_and_collab.md) · [09_ui_ux_design_system.md](./09_ui_ux_design_system.md)  
> **Temiz Oda İlkesi:** Bu spesifikasyon %100 özgün temiz oda (*clean-room*) mimarisidir. Paket boyutu bütçesi **`< 45 MB`**, gömülü nöral ağırlık miktarı **`0 B`** olarak kilitlenmiştir.

---

## Genel Mimari Özet & Paket Boyutu Disiplini

| Alt Sistem | Görev | Gömülü Ağırlık / Paket Maliyeti | Mimari Avantaj & UX Kazanımı |
| :--- | :--- | ---: | :--- |
| **Kesinti-Dayanıklı Ses, Yüzen Ses Kapsülü (`SegmentedSeekBar`) & Live Activity** | `T-037` | `< 0,4 MB` | 15-dk segmentli sıfır kayıplı kayıt, Liquid Glass yüzen ses kapsülü + yer imi sıçrama noktaları ve Kilit Ekranı kontrolü |
| **Cihaz İçi ASR & Sesli Not Stüdyosu** | `T-038` | `0 MB` (iOS `Speech`) / On-Demand | Sıfır gömülü ASR ağırlığı + sıfır `WebView` yerel SwiftUI özet (~50 MB RAM tasarrufu) |
| **Hibrit El Yazısı OCR, Güzelleştirme Paneli & `FTS5` Arama** | `T-039` | `< 0,2 MB` (`ink-ocr-prep`) | Türkçe `1.08f` aksan desteği + `~300pt` canlı önizlemeli El Yazısı Güzelleştirme kartı + kalıcı SQLite `FTS5` |
| **4 Katmanlı Sıfır-Ağırlıklı AI & Kement `AI / Convert to Text` Merkezi** | `T-040` | **`0 B` nöral ağırlık** | Sürümlemeli JSON istem defteri, canlı LaTeX sohbeti ve 5-birincil eylemli kement çubuğu entegrasyonu |
| **On-Demand Sembolik Matematik CAS** | `T-041` | `~2,5 MB` (çekirdek) / On-Demand | Sıfır zorunlu CPython şişmesi (~44 MB tasarruf) + `< 1 ms` saf Rust sembolik cebir/türev çekirdeği |
| **FSRS-5 + Anki + Hibrit Feynman + Yüzen Sayaç Hapı & `LinkBreadcrumb`** | `T-042` | `< 0,5 MB` (`ink-study`) | Sessiz/metin destekli Feynman, çakışmasız yüzen Pomodoro hapı ve `PageIndicator` entegreli çapraz belge geri dönüş izi |

---

## `T-037` — Kesinti-Dayanıklı Ses-Vuruş Senkronizasyonu, Yüzen Ses Kapsülü (`SegmentedSeekBar`) ve WidgetKit Live Activity

### (1) Görev Özeti & Kapsam
- **Amaç:** Ders ve toplantılarda el yazısı alırken kesinti-dayanıklı ses kaydı yapmak, [09_ui_ux_design_system.md](./09_ui_ux_design_system.md) Bölüm 6 & 8 ile tam uyumlu **Yüzen Ses Kapsülü (`FloatingAudioCapsuleView` + `SegmentedSeekBar`)** üzerinden oynatma sırasında her vuruşun nokta bazlı zaman damgası (`InkPoint.timeOffset`) ile mürekkebi canlı vurgulamak ve Kilit Ekranı / Dynamic Island üzerinde uygulama açmadan kontrol edilebilen WidgetKit Live Activity (`RecordingActivity` + sıfır-CPU `ClockActivity`) sunmak.
- **Temel Tasarım Kararları:**
  - Uzun ders kayıtları tek kırılgan dosya yerine **`900 s` (15 dakikalık)** atomik Opus/AAC segmentlerine bölünür; telefon çağrısı (`AVAudioSession.interruptionNotification`), medya servisi sıfırlanması veya ani uygulama kapanışında o ana kadar kaydedilen tüm parçalar JSON `RecordingLabel` yan dosyasıyla otomatik kurtarılır.
  - **Yüzen Ses Kapsülü (`FloatingAudioCapsuleView` / `AudioPlayerOverlayView.swift`):** Tek kaynaklı **Liquid Glass** semantik token'larını (`.ultraThinMaterial` / iOS 26 `glassEffect`, `~360 × 54pt` açık kapsül, gerçek `1:1 pt` ölçek, tüm düğme ve tutamaçlarda **`≥ 44×44pt` Apple HIG** dokunma hedefi, `tabular-nums` sayaç tipografisi) kullanır. Kapsül tuval üzerinde serbestçe sürüklenip kenarlara yapışır, tek dokunuşla kompakt kenar hapına (`~54pt`) daraltılabilir ve Dev A'nın Yüzer/Sabit Kalem Kutusu (`CustomPenCase`) veya `T-042` Yüzen Zamanlayıcı Hapı ile **asla üst üste binmeyecek** şekilde güvenli kenar boşluklarına kenetlenir.
  - **`SegmentedSeekBar` + Yer İmi Sıçrama İşaretçileri (`SegmentedSeekBarView.swift`):** Zaman çizelgesi 15 dakikalık (`900 s`) kayıt segmenti sınırlarını (`segmentBoundariesSec`) ve birleştirilmiş klipleri görsel çentiklerle yansıtır; normalize `waveformPeaks` genlik zarfını, **sesli yer imi sıçrama işaretçilerini (`AudioBookmarkMarker`)**, `0.5x – 3.0x` oynatma hızı seçicisini (`0.5x, 0.75x, 1.0x, 1.25x, 1.5x, 1.75x, 2.0x, 2.5x, 3.0x`) ve ±5s/±10s sarma denetimlerini barındırır.
  - Oynatma sırasında `CADisplayLink` (60/120 Hz) `SegmentedSeekBar`'ı ve `InkPoint.timeOffset` tabanlı vuruş ilerleme imlecini sürer; kullanıcı dalga formundan, yer imi işaretçisinden veya doğrudan herhangi bir el yazısı vuruşuna dokunarak ilgili saniyeye atlayabilir.
  - Opsiyonel hafif ses seviyelendirme (**WebRTC `GainController2` / AGC2**, yalnızca dijital kazanç + yumuşak sınırlayıcı; gereksiz AEC3/NS yığını bağlanmaz!).
  - `LiveActivityExtension`: `StopRecordingIntent` (`openAppWhenRun = false`), **`43200 s` (12 saat)** zaman aralığı kıskacı ve Pomodoro/Zamanlayıcı için donanım-zamanlı sıfır-CPU `SystemClock` (`Text(timerInterval:...)`).
- **Bağımlılıklar:** `T-024`, `T-025`, `T-027`. Temel 15-dk parça kayıt ve `StrokePoint.dt_micros` / `timeOffset` senkronu bağımsızdır; sesli oda karşılıklı dışlaması (`AudioSessionArbiter`) `T-036` entegrasyonunda sınanır.

### (2) Kesin Dosya & Modül Haritası
```text
apple/InkForgeApp/AudioAI/Recording/
├── AudioRecordingService.swift         # 900s segmentli kayıt, AVAudioSession kesinti & çökme kurtarma
├── AudioSegmentStitcher.swift          # Parçaları birleştirme (AVMutableComposition / Opus mux) + son parça kurtarma
├── AudioLevelingDSP.swift              # Opsiyonel hafif AGC2 (GainController2) + vDSP dalga formu zarfı
├── AudioStrokePlaybackEngine.swift     # CADisplayLink 60/120 Hz seeker, 0.5x..3.0x hız, reachedWhilePlaying hesabı
├── AudioPlayerOverlayView.swift        # Liquid Glass Yüzen Ses Kapsülü (sürüklenebilir/daraltılabilir kenar hapı, >= 44x44pt HIG)
├── SegmentedSeekBarView.swift          # 900s segment bölmeli zaman çizelgesi, dalga formu zarfı & yer imi sıçrama işaretçileri
└── LiveActivityCoordinator.swift       # Ana uygulama <-> ActivityKit durum köprüsü

apple/Extensions/LiveActivityExtension/
├── Info.plist                          # NSSupportsLiveActivities = true, WidgetKit uzantı tanımı
├── InkForgeLiveActivityBundle.swift    # WidgetBundle: RecordingLiveActivity + ClockLiveActivity
├── RecordingActivityAttributes.swift   # Paylaşılan statik/dinamik Live Activity sözleşmesi (App + Appex)
├── RecordingLiveActivityView.swift     # Kilit Ekranı + Dynamic Island (43200 s kıskaçlı ElapsedTime + StopButton)
├── StopRecordingIntent.swift           # LiveActivityIntent (openAppWhenRun = false -> Darwin/AppGroup sinyali)
├── ClockActivityAttributes.swift       # Timer / Stopwatch / Pomodoro Live Activity sözleşmesi
└── ClockLiveActivityView.swift         # Sıfır-CPU SwiftUI Text(timerInterval:pauseTime:countsDown:)
```

### (3) Tam Swift / Protocol Veri Yapıları & API Sözleşmeleri

```swift
// apple/Extensions/LiveActivityExtension/RecordingActivityAttributes.swift
import ActivityKit
import Foundation

public struct RecordingActivityAttributes: ActivityAttributes, Sendable {
    public let noteId: String
    public let noteName: String

    public struct ContentState: Codable, Hashable, Sendable {
        public enum Phase: String, Codable, Hashable, Sendable {
            case recording, interrupted, stopped, saved
        }
        public let phase: Phase
        public let startedAt: Date
        public let clockStoppedAt: Date?
        public let statusText: String
        public let stopTitle: String

        /// 12 saatlik (43200 s) üst sınır kıskacı — durdurulmamış canlı etkinliklerde taşmayı önler.
        public static let maxElapsedClampSeconds: TimeInterval = 43_200.0

        public var clampedTimerRange: ClosedRange<Date> {
            let end = startedAt.addingTimeInterval(Self.maxElapsedClampSeconds)
            return startedAt...end
        }
    }
}

// apple/Extensions/LiveActivityExtension/StopRecordingIntent.swift
import AppIntents

public struct StopRecordingIntent: LiveActivityIntent {
    public static let title: LocalizedStringResource = "Stop Audio Recording"
    /// Uygulamayı öne getirmeden (Kilit Ekranı / Dynamic Island'dan) kaydı güvenle durdurup kaydeder!
    public static let openAppWhenRun: Bool = false

    @Parameter(title: "Note ID")
    public var noteId: String

    public init() { self.noteId = "" }
    public init(noteId: String) { self.noteId = noteId }

    public func perform() async throws -> some IntentResult {
        await RecordingCommandBus.shared.postStopSignal(noteId: noteId)
        return .result()
    }
}
```

```swift
// apple/Extensions/LiveActivityExtension/ClockActivityAttributes.swift
import ActivityKit
import Foundation

public struct ClockActivityAttributes: ActivityAttributes, Sendable {
    public let noteName: String

    public struct ContentState: Codable, Hashable, Sendable {
        public enum Mode: String, Codable, Hashable, Sendable { case timer, stopwatch, pomodoro }
        public enum RunState: String, Codable, Hashable, Sendable { case running, paused, finished }

        public let mode: Mode
        public let runState: RunState
        public let startedAt: Date
        public let endsAt: Date?       // Timer/Pomodoro geri sayımı için
        public let pausedAt: Date?     // Text(timerInterval:pauseTime:) duraklatma desteği
        public let title: String
        public let detail: String
        public let finishedText: String
    }
}
```

```swift
// apple/InkForgeApp/AudioAI/Recording/AudioRecordingService.swift
public struct RecordingLabel: Codable, Sendable {
    public let sessionId: String
    public let noteId: String
    public let noteName: String
    public let pageId: String
    public let startedAtEpochMs: Int64
    public let segmentIndex: Int
    public let codec: AudioCodec // .aacM4a | .opusOgg
}

public struct AudioBookmarkMarker: Codable, Hashable, Sendable, Identifiable {
    public let id: String                     // ULID
    public let offsetSec: Double              // [0.0, durationSec] sıçrama saniyesi
    public let label: String                  // Örn: "Önemli Teorem" veya sayfa/vuruş etiketi
    public let linkedPageId: String?
}

public struct AudioTrackMeta: Codable, Sendable {
    public let audioId: String
    public let chunkSha256: String
    public let startedAtEpochMs: Int64
    public let durationSec: Double
    public let segmentBoundariesSec: [Double] // 900.0s (15 dk) parça sınırları — SegmentedSeekBar çentikleri için
    public let bookmarks: [AudioBookmarkMarker] // SegmentedSeekBar üzerindeki tek dokunuş yer imi pinleri
    public let displayName: String
    public let waveformPeaks: [UInt8] // 256-512 normalize genlik örneği (anlık scrubbing çizimi için)
    public let transcriptRef: String?
}

public enum AudioCapsuleCollapseState: String, Codable, Sendable {
    case expandedCapsule   // ~360x54pt Liquid Glass oynatıcı + SegmentedSeekBar + hız + yer imi
    case compactEdgePill   // ~54pt kenara yapışık minimal hap (canlı dalga/süre göstergeli)
    case dockedInSidebar   // Sol/Sağ yeniden boyutlandırılabilir Ses/Transkript yan paneline kenetli
}

public struct PlaybackSyncCursor: Sendable {
    public let audioId: String
    public let playheadEpochMs: Int64         // audio.startedAtEpochMs + Int64(currentTime * 1000)
    public let activeStrokeId: String?        // O an çizilmekte olan vuruş (parlak vurgu)
    public let activePointProgress: Float     // [0.0, 1.0] vuruş içi nokta ilerlemesi
}
```

### (4) Adım Adım Algoritma, Sabitler & Uç Durumlar
1. **15 Dakikalık Segment Rotasyonu ve Çökme Kurtarma:**
   - Sabitler: `SEGMENT_DURATION_SEC = 900.0` (15 dk); debug bayrağı `INKFORGE_DEV_60S_AUDIO_SEGMENTS` ile `60.0 s`; sahipsiz parça temizleme süresi `ORPHAN_RETENTION_DAYS = 30`.
   - Kayıt başlamadan önce: (a) `AudioSessionArbiter.requestRecordingStart()` ile `T-036` sesli odasıyla karşılıklı dışlama kontrol edilir, (b) disk boş alanı `>= 50 MiB` doğrulanır, (c) `Application Support/Recordings/<sessionId>/label.json` atomik yazılır.
   - Her `900.0 s` dolduğunda mevcut kodlayıcı dosyası kapatılır (`seg_000.m4a`), boşluksuz (*gapless*) yeni dosya (`seg_001.m4a`) açılır.
   - Telefon çağrısı / Siri / başka uygulama mikrofonu aldığında (`AVAudioSession.InterruptionType.began`), mevcut segment anında diske `flush` edilip kapatılır, Live Activity `phase = .interrupted` durumuna güncellenir ve o ana kadar kaydedilen kısım belgeye güvenceye alınır.
   - Kayıt durdurulduğunda `AudioSegmentStitcher` tüm segmentleri tek `merged.m4a` (veya Opus) akışında birleştirir ve SHA-256 içerik-adresli parça olarak `.lnote` içine kaydeder. Birleştirme başarısız olursa (ör. düşük disk alanı) parçalar silinmez; en son sağlam segment veya çoklu parça listesi nota eklenerek sıfır veri kaybı sağlanır.
   - Uygulama açılışında `recoverOrphanRecordings()` `Recordings/` klasörünü tarar; tamamlanmamış `label.json` bulursa ilgili `noteId`'ye otomatik kurtarma kaydı olarak bağlar, 30 günden eski sahipsiz klasörleri siler.
2. **Nokta Bazlı Ses-Mürekkep Oynatma Senkronu (`AudioStrokePlaybackEngine`):**
   - Her `CADisplayLink` karesinde `t_play_ms = audio.startedAtEpochMs + Int64(player.currentTime * 1000.0)` hesaplanır.
   - `CONTRACTS.md §2.2` `StrokePoint.dt_micros` alanlarının kümülatif toplamı her noktanın milisaniye cinsinden `timeOffset` değerini verir (`point_time_offset_ms[i] = sum(dt_micros[0..=i]) / 1000`).
   - Her vuruşun `t_start = stroke.audio_offset_ms ?? stroke.created_at_ms` ve son noktasının `t_end = t_start + point_time_offset_ms.last` aralığına göre:
     - `t_end <= t_play_ms` -> `opacity = 1.0` (tamamlanmış vuruş).
     - `t_start <= t_play_ms < t_end` -> $O(\log N)$ ikili arama (*binary search*) ile `point_time_offset_ms[i] <= (t_play_ms - t_start)` olan son nokta bulunur; vuruş o noktaya kadar çizilir + aktif uç noktada yumuşak vurgu halkası gösterilir!
     - `t_start > t_play_ms` -> `opacity = 0.22` (henüz zamanı gelmemiş, soluk hayalet görünüm).
   - **Vuruşa Dokunarak Sese Atlama (*Tap-Stroke-to-Seek*):** Kullanıcı oynatma modunda herhangi bir el yazısı vuruşuna dokunduğunda `seekOffset = (stroke.created_at_ms - audio.startedAtEpochMs) / 1000.0` hesaplanır; `[0, duration]` aralığındaysa oynatıcı anında o saniyeye atlar.
   - Desteklenen hızlar: `0.5x, 0.75x, 1.0x, 1.25x, 1.5x, 1.75x, 2.0x, 2.5x, 3.0x` (perde korumalı *time-stretching*).
3. **Opsiyonel Hafif AGC2 Ses Seviyelendirme:**
   - Mono 10 ms çerçeveler (`160` örnek @ `16 kHz` veya `480` örnek @ `48 kHz`), yalnızca `GainController2` (sabit dijital kazanç + adaptif konuşma seviyesi + yumuşak kırpılma sınırlayıcı; hedef `-16 dBFS`, tavan `-1 dBFS`). Kullanıcı ayarlardan açıp kapatabilir (müzik dersi kayıtları için kapatılabilir!).
4. **Yüzen Ses Kapsülü & `SegmentedSeekBar` Ergonomisi ([09_ui_ux_design_system.md](./09_ui_ux_design_system.md) §6):**
   - `AudioPlayerOverlayView`, `.ultraThinMaterial` / Liquid Glass yüzeyi üzerinde tüm etkileşimli kontrollerde (`Oynat/Duraklat`, `±10s`, `0.5x–3.0x Hız`, `Yer İmi Ekle`, `Daralt`) **`≥ 44×44pt`** dokunma alanı (`contentShape(Rectangle())`) sunar.
   - `SegmentedSeekBarView`, her `900 s` segment sınırını ince dikey boşluklarla ayırır ve `AudioBookmarkMarker` pinlerini etkileşimli sıçrama noktaları olarak çizer; sürükleme sırasında parmak/kalem altında anlık zaman önizleme balonu ve hafif haptik geri bildirim üretir.
   - Kenara sürüklenip bırakıldığında (`compactEdgePill` veya `expandedCapsule`), tuval güvenli alan koordinatörü üzerinden Yüzer/Sabit Kalem Kutusu (`CustomPenCase`) ve `StudyClockPillView` ile çakışmayacak kenar ofsetine yumuşak yay animasyonuyla oturur.

```mermaid
sequenceDiagram
    participant User as "Kullanıcı / Apple Pencil"
    participant Rec as "AudioRecordingService (900s Seg)"
    participant LA as "LiveActivityExtension"
    participant Doc as ".lnote (T-024/T-025)"
    participant Play as "AudioStrokePlaybackEngine (CADisplayLink)"

    User->>Rec: "Kayıt Başlat (AudioSessionArbiter OK)"
    Rec->>LA: "Activity.request(phase=.recording, maxClamp=43200s)"
    loop Her 900 s Segment
        User->>Doc: "Stroke(created_at_ms) + InkPoint(time_offset)"
        Rec->>Rec: "seg_N.m4a atomik yazım + RecordingLabel"
    end
    User->>LA: "Kilit Ekranı: StopRecordingIntent (openAppWhenRun=false)"
    LA->>Rec: "AppGroup Stop Sinyali"
    Rec->>Doc: "Stitch -> SHA-256 Chunk + AudioTrackMeta"
    Rec->>LA: "Activity.update(phase=.saved)"
    User->>Play: "Oynat (0.5x..3.0x) veya Vuruşa Dokun"
    Play->>Doc: "t_play_ms = startedAt + currentTime -> Binary Search time_offset"
```

### (5) TDD Test Planı & Kabul Kriterleri
- **Test Komutları:**
  - `xcodebuild test -scheme InkForgeApp -only-testing:InkForgeTests/AudioSyncTests` (macOS CI)
  - Rust tarafı zaman damgası eşleme ve `waveformPeaks` özetleyici için: `cargo test -p ink-study -- audio_sync`
- **Zorunlu Test Senaryoları:**
  1. `segment_rollover_at_60s_dev_flag_produces_gapless_stitch`: `INKFORGE_DEV_60S_AUDIO_SEGMENTS` ile 130 saniyelik sentetik PCM kaydının 3 parçaya bölünüp `130.0 ± 0.1 s` tek dosyada kayıpsız birleştiğini doğrula.
  2. `orphan_recovery_restores_unclosed_recording_after_crash`: `label.json` + 2 segment bırakılıp servis yeniden başlatıldığında kaydın hedef `noteId`'ye otomatik eklendiğini; 31 günlük sahipsiz kaydın temizlendiğini doğrula.
  3. `stroke_point_binary_search_seek_accuracy`: `1.000` noktalı vuruşta `t_play_ms` değişiminde aktif nokta indeksinin `< 5 ms` hata payıyla ve `< 0.1 ms` CPU maliyetinde hesaplandığını doğrula.
  4. `live_activity_clamps_to_43200_seconds`: `RecordingActivityAttributes.ContentState.clampedTimerRange` üst sınırının kesin `startedAt + 43200 s` olduğunu ve `StopRecordingIntent.openAppWhenRun == false` olduğunu doğrula.
  5. `segmented_seekbar_boundaries_and_bookmark_jump`: 42 dakikalık (`2520 s`) kayıtta `segmentBoundariesSec == [900.0, 1800.0]` üretildiğini, `AudioBookmarkMarker` dokunuşunun oynatıcıyı ve `PlaybackSyncCursor`'u tam hedef saniyeye taşıdığını doğrula.
- **Kabul Kriteri:** Kesinti/çökmede `%0` ses kaybı; 120 Hz oynatmada `CADisplayLink` bütçesi `< 1.0 ms`; `ClockLiveActivity` saniyede `0` arka plan uyanması.

### (6) Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** 2 saatlik dersi tek bir açık `.m4a` dosyasına `moov` atomu yazılmadan kaydetme — uygulama çökerse tüm 2 saat bozuk dosya olur! Daima 15 dk segmentasyon + atomik kapatma kullan.
- **YAPMA:** `LiveActivityExtension` içinde `Timer.scheduledTimer` ile her saniye `Activity.update` çağırıp iOS bütçesini tüketme — daima SwiftUI `Text(timerInterval:...)` kullan.
- **YAPMA:** AGC2 için tüm WebRTC AEC3 (121 sembol) + video yığınını bağlama — yalnızca hafif ses seviyelendirme/sınırlayıcı çekirdeğini kullan.

---

## `T-038` — Cihaz İçi Konuşmadan Metne (STT) ve Sesli Not Stüdyosu

### (1) Görev Özeti & Kapsam
- **Amaç:** İki katmanlı, sıfır gömülü ağırlıklı bir konuşma tanıma (*ASR*) soyutlaması ve tam ekran **Sesli Not Stüdyosu (*Voice Note Studio*)** inşa etmek:
  1. **iPadOS Varsayılan Motor (`0 MB` gömülü ağırlık):** Apple `Speech.framework` — iOS 26+ uzun ders kayıtları için birincil **`SpeechAnalyzer` + `SpeechTranscriber`** + `AssetInventory` (`DictationTranscriber` yalnızca kısa dikte/arama için opsiyonel) ve iOS 17–25 cihazlar için klasik `SFSpeechRecognizer` **60 saniye sınırı aşan kesintisiz segment devir (*rollover*) motoru** (`16.000 Hz` mono yeniden örnekleme + `segmentConfirmedBase`). Tüm iOS 26+ sembolleri `if #available(iOS 26.0, *)` + SDK derleme korumasıyla sarılır (`macos-15` / Xcode 16 SDK'sında sıfır hata ile derlenir!).
  2. **Temiz `AsrBackend` Arayüzü (Gelecek Android `:asr` Süreci ve İsteğe Bağlı Çevrimdışı Pro Mod):** İndirilebilir/izole **Sherpa-ONNX** (VAD + konuşmacı ayrımı + noktalama + opsiyonel OpenFST ITN) arka ucunu tek sözleşmeyle tak-çıkar hale getirmek.
  3. **Birleşik Belge Modelli Sesli Not Stüdyosu:** Canlı dalga formu, konuşmacı etiketli senkronize transkript, **zaman damgalı Hızlı Not / Karalama Defteri (`Scratchpad`)**, yerel SwiftUI Markdown AI Özeti (sıfır `WebView`!) ve Ses / Markdown / PDF / `.lnote` dışa aktarımı.
- **Bağımlılıklar:** `T-037`. AI Akıllı Özet ve İki Dilli Çeviri kancaları `T-040` ile bağlanır.

### (2) Kesin Dosya & Modül Haritası
```text
crates/ink-study/src/
└── transcript.rs                 # TranscriptDocument, TranscriptSegment, SpeakerProfile, Markdown/SRT dışa aktarıcı

apple/InkForgeApp/AudioAI/Transcription/
├── AsrBackend.swift              # AsrBackend protokolü, AsrEvent (partial/final/speaker/error), AsrLocaleStatus
├── AppleSpeechAsrBackend.swift   # iOS 26+ SpeechAnalyzer+SpeechTranscriber (+ opsiyonel DictationTranscriber) & iOS 17–25 SFSpeechRecognizer rollover (#available + SDK guard)
├── Pcm16kResampler.swift         # AVAudioConverter 48/44.1 kHz -> 16.000 Hz mono PCM16 yeniden örnekleyici
└── SherpaOnnxAdapterStub.swift   # Opsiyonel/izole indirilebilir Sherpa-ONNX (VAD+Diarization+Punct) protokol bağdaştırıcısı

apple/InkForgeApp/AudioAI/VoiceNote/
├── VoiceNoteStudioView.swift     # 3 sekmeli detay (Transcript / Quick Notes / Smart Summary) + <= 720pt okuma sütunu
├── LiveVoiceRecordingView.swift  # Canlı dalga formu, akan transkript, zaman damgalı scratchpad çekmecesi, küçültme hapı
├── ScratchpadCanvasView.swift    # Metin + fotoğraf + küçük mürekkep karalaması (her öğe recordingOffsetMs etiketli!)
└── VoiceNoteExportSheet.swift    # Audio (.m4a/.opus) / Markdown (.md) / PDF / .lnote çoklu dışa aktarım
```

### (3) Tam Rust/Swift Veri Yapıları & API Sözleşmeleri

```rust
// crates/ink-study/src/transcript.rs
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeakerProfile {
    pub speaker_id: String,        // "spk_0", "spk_1"
    pub display_name: String,      // Varsayılan: "Konuşmacı 1" (kullanıcı düzenleyebilir)
    pub color_rgba: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptSegment {
    pub segment_id: String,        // ULID
    pub start_ms: u64,
    pub end_ms: u64,
    pub speaker_id: Option<String>,
    pub raw_text: String,          // Orijinal ASR çıktısı (ASLA üzerine yazılmaz!)
    pub enhanced_text: Option<String>, // Opsiyonel AI iyileştirilmiş metin
    pub translated_text: Option<String>,
    pub confidence: f32,
    pub is_final: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimestampedScratchItem {
    pub item_id: String,
    pub recording_offset_ms: u64,  // Tıklandığında ses kaydını tam bu milisaniyeye atlatır!
    pub kind: ScratchItemKind,     // TextNote(String) | PhotoRef(Sha256Hex) | MiniInkRef(EntityId)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ScratchItemKind {
    TextNote(String),
    PhotoRef { chunk_hash: String, caption: String },
    MiniInkRef { page_id: [u8; 16] },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TranscriptDocument {
    pub audio_id: String,
    pub locale: String,            // BCP-47: "tr-TR", "en-US"
    pub backend_id: String,        // "apple_speech" | "sherpa_onnx" | "cloud_advanced"
    pub speakers: Vec<SpeakerProfile>,
    pub segments: Vec<TranscriptSegment>,
    pub scratch_items: Vec<TimestampedScratchItem>,
    pub full_summary_md: Option<String>,
    pub chapter_summary_md: Option<String>,
}

impl TranscriptDocument {
    /// Zaman damgalı temiz Markdown çıktısı üretir ([00:12] Konuşmacı 1: ...).
    pub fn export_markdown(&self, include_enhanced: bool, include_summary: bool, include_scratch: bool) -> String;
    /// Standart SRT altyazı çıktısı üretir.
    pub fn export_srt(&self) -> String;
}
```

```swift
// apple/InkForgeApp/AudioAI/Transcription/AsrBackend.swift
public enum AsrCapabilities: OptionSet, Sendable {
    public let rawValue: UInt32
    public init(rawValue: UInt32) { self.rawValue = rawValue }
    public static let offlineCapable     = AsrCapabilities(rawValue: 1 << 0)
    public static let speakerDiarization = AsrCapabilities(rawValue: 1 << 1)
    public static let autoPunctuation    = AsrCapabilities(rawValue: 1 << 2)
    public static let liveStreaming      = AsrCapabilities(rawValue: 1 << 3)
}

public enum AsrStreamEvent: Sendable {
    case partial(segmentId: String, startMs: UInt64, text: String)
    case finalized(segmentId: String, startMs: UInt64, endMs: UInt64, speakerId: String?, text: String, confidence: Float)
    case degradedToAudioOnly(reason: String) // ASR çökse veya izin yoksa ses kaydı KESİNTİSİZ sürer!
}

public protocol AsrBackend: Sendable {
    var backendId: String { get }
    var capabilities: AsrCapabilities { get }
    func localeStatus(for locale: Locale) async -> AsrLocaleStatus
    func prepareModel(for locale: Locale, progress: @Sendable (Double) -> Void) async throws
    func startStream(locale: Locale) async throws -> AsyncStream<AsrStreamEvent>
    func feedPcm16kMono(_ samples: UnsafeBufferPointer<Int16>, timestampMs: UInt64) async
    func finishStream() async
}
```

### (4) Adım Adım Algoritma, Sabitler & Uç Durumlar
1. **Kesintisiz 60 Saniye Rollover Algoritması (`AppleSpeechAsrBackend`):**
   - `AVAudioEngine` donanım tap çıktısı (48 kHz / 44,1 kHz) `Pcm16kResampler` ile **`16.000 Hz`** mono `Int16` akışına dönüştürülür (aynı akış `T-037` kodlayıcısına ve aktif `AsrBackend`'e fan-out edilir).
   - iOS 26+ cihazlarda uzun ders/toplantı kayıtları için birincil motor **`SpeechAnalyzer` + `SpeechTranscriber`** + `AssetInventory.assetInstallationRequest` kullanılır (`DictationTranscriber` yalnızca kısa arama/dikte girişleri için opsiyoneldir). Tüm iOS 26+ sembolleri `if #available(iOS 26.0, *)` ve SDK/derleyici korumasıyla sarılır ki `macos-15` / Xcode 16 SDK'sında kesintisiz derlensin.
   - iOS 17–25 klasik `SFSpeechRecognizer` yolunda her **`50.0 s`** eşiğinde (`ROLLOVER_THRESHOLD_SEC = 50.0`, Apple'ın 60 s sınırından 10 s önce!):
     1. Yeni `SFSpeechAudioBufferRecognitionRequest` (tercihen `requiresOnDeviceRecognition = true`) hazırlanır.
     2. Önceki görev `finishingRecognitionTask` alanına alınıp `endAudio()` çağrılır; son kesinleşen metin `segmentConfirmedBase`'e eklenir.
     3. Gelen yeni PCM tamponları sıfır kelime kaybıyla yeni isteğe yönlendirilir (`~500 ms` örtüşen halka tamponu ile cümle ortası kesintisi önlenir).
2. **Zarif Bozulma (*Graceful Degradation*):**
   - `NSSpeechRecognitionUsageDescription` reddedilmişse, cihaz içi dil paketi indirilmemişse veya gelecekte Android `:asr` süreci OOM ile çökerse `AsrStreamEvent.degradedToAudioOnly` yayınlanır; **`T-037` ses kaydı ASLA durdurulmaz!**
3. **Birleşik Belge Modeli & Standart Nota Geçiş:**
   - Sesli Not ayrı bir dosya biçimi değildir: tek ses kaydı + `0` el yazısı vuruşu içeren standart bir `.lnote` belgesidir. Kullanıcı bu nota tam sayfa el yazısı veya ikinci bir ses kaydı eklerse uygulama standart tuval görünümüne sorunsuz geçer; tüm transkript, hızlı notlar ve özet korunur.
4. **Geniş Ekran Okunabilirliği:**
   - iPad ekranlarında transkript ve özet metni satır uzunluğu **`maxWidth = 720 pt`** merkez sütununda sınırlanır; AI Özeti `WebView` yerine yerel SwiftUI `AttributedString` (Markdown + tıklanabilir `[mm:ss]` zaman bağlantıları) ile çizilir (**~50 MB RAM tasarrufu**).
5. **Android / Pro Mod Sherpa-ONNX Kuralı:**
   - Gelecekte Android'de veya Pro çevrimdışı modda Sherpa-ONNX eklendiğinde CMake bayraklarıyla (`-DSHERPA_ONNX_ENABLE_TTS=OFF -DSHERPA_ONNX_ENABLE_C_API=OFF`) yalnızca **ASR + Silero VAD + Punctuation + Speaker Diarization** derlenir, izole `:asr` sürecinde çalıştırılır ve `SharedMemory` halka tamponuyla beslenir.

### (5) TDD Test Planı & Kabul Kriterleri
- **Test Komutları:**
  - `cargo test -p ink-study -- transcript`
  - `xcodebuild test -scheme InkForgeApp -only-testing:InkForgeTests/AsrAndVoiceStudioTests`
- **Zorunlu Test Senaryoları:**
  1. `transcript_markdown_and_srt_export_roundtrip`: Çok konuşmacılı, Türkçe karakterli (`ğüşiçöİ`), AI-iyileştirilmiş ve zaman damgalı scratchpad öğeli `TranscriptDocument` dışa aktarımının geçerli Markdown ve SRT (`HH:MM:SS,mmm --> HH:MM:SS,mmm`) ürettiğini doğrula.
  2. `asr_rollover_preserves_continuity_past_60s`: Mock `AsrBackend` ile 135 saniyelik akışta 2 rollover geçişinde hiçbir `finalized` segmentin silinmediğini veya zaman damgasının sıfırlanmadığını doğrula.
  3. `asr_failure_never_aborts_audio_recording`: ASR `degradedToAudioOnly` fırlattığında `AudioRecordingService`'in aktif kalmaya devam ettiğini doğrula.
  4. `scratchpad_item_tap_seeks_audio_exact_ms`: Kaydın `04:12` saniyesinde eklenen tahta fotoğrafı öğesine tıklandığında oynatıcının `252.0 s` konumuna atladığını doğrula.
- **Kabul Kriteri:** iOS temel pakette ASR model ağırlığı = **`0 B`**; AI özet görünümünde `WebView` sayısı = **`0`**; 60 sn üzeri canlı transkripsiyon kesintisiz.

### (6) Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** İki ayrı statik ONNX çalışma zamanı kütüphanesini birlikte bağlayıp çekirdeği iki kez paketleme (~5 MB gereksiz şişme) veya kullanılmayan TTS motorlarını derleme.
- **YAPMA:** Akıllı Özet ekranı için `WKWebView` açıp 50–80 MB RAM harcama — yerel SwiftUI Markdown + `SelectionContainer` kullan.
- **YAPMA:** AI-Enhanced transkript üretildiğinde `raw_text`'i silme — kullanıcı daima ham orijinal döküme geri dönebilmelidir.

---

## `T-039` — Sıfır-Ağırlıklı Hibrit El Yazısı Tanıma (OCR), El Yazısı Güzelleştirme Paneli ve Tam Metin SQLite `FTS5` Araması

### (1) Görev Özeti & Kapsam
- **Amaç:** Paket boyutuna **0 B nöral ağırlık** ekleyerek iPadOS'ta yüksek doğruluklu el yazısı tanıma, kement 5-birincil aksiyon çubuğundan `"AI / Convert to Text"` (*Metne Dönüştür*), [09_ui_ux_design_system.md](./09_ui_ux_design_system.md) Bölüm 4 ile uyumlu yerinde (**in-place `~300pt` kart**) **El Yazısı Güzelleştirme Paneli (`HandwritingBeautificationPopover`)** ve tüm defterler arası `< 30 ms` tam metin el yazısı araması sunmak.
- **Hibrit Mimari:**
  1. **Birincil Vektör Motoru (iOS 27+ / desteklenen OS):** Apple `PencilKit.PKStrokeRecognizer` (actor-izole, vuruş noktalarının geometrik mesafe aralığıyla seyreltilmesi + `PKStroke.id <-> InkStroke.id` birebir vuruş eşleme haritası; `macos-15` / Xcode 16–26 SDK'larında derleme kırılmasını önlemek için `if #available(iOS 27.0, *)` + `#if compiler(...)` / SDK derleme koruması ZORUNLUDUR).
  2. **Evrensel Raster Yedek Motoru (iOS 17+):** Apple `Vision.VNRecognizeTextRequest` (desteklenmeyen dillerde otomatik İngilizce yedekli + normalize dikdörtgen kutudan `rstar` R-Tree vuruş eşleme).
  3. **Saf Rust Geometrik Satır/Blok Segmenter & Hizalama Motoru (`crates/ink-ocr-prep/`):** %100 özgün temiz-oda geometrik düzen çözümleyici; `[-30°, +30°]` projeksiyon histogramı vadi kesimi, `created_at_ms` zamansal yazım sırası koruması, üst üste CJK/Hangul tek karakter birleştirme ve **dil-duyarlı diyakritik baş boşluğu** profilleri (**Türkçe `1.08f`**, Portekizce `1.07f`, Almanca/İspanyolca `1.05f`, İtalyanca `1.03f`, İngilizce `1.00f` — hem çapraz platform OCR hem de El Yazısı Güzelleştirme satır hizalama/düzenlilik motoru tarafından doğrudan kullanılır!).
  4. **Birleşik `~300pt` El Yazısı Güzelleştirme Paneli (`HandwritingBeautificationPopover.swift`):** [09_ui_ux_design_system.md](./09_ui_ux_design_system.md) Bölüm 4'teki ortak `~300pt` Liquid Glass popover kart kabuğunu (`Reset | El Yazısı Güzelleştirme | Bitti`, üst üste modal pencere yığmadan yerinde geçiş, tüm kontrollerde **`≥ 44×44pt`** dokunma alanı) kullanır; kartın üstünde **canlı etkileşimli önizleme (`BeautificationPreviewCanvas`)**, satır içi aktif/pasif anahtar (`isEnabled`), **düzenlilik / satır hizalama kuvveti kaydırıcısı (`neatnessStrength: 0.0..1.0` + 5 kademeli `Zayıf ↔ Standart ↔ Güçlü` çentik + `±` ince adım butonları)** ve `Dynamic Bold` (orijinal kalem kalınlık dinamiklerini koruma) anahtarı sunar. Uygulanan düzeltme yıkıcı değildir; `T-026` `UndoEngine` üzerinde tek adımda geri alınabilir vektör dönüşümü olarak kaydedilir.
  5. **Arka Plan `ocrDirty` Kuyruğu & SQLite `FTS5` İndeksleyici:** Değişen sayfalar (`drawing_revision` arttığında `ocr_dirty = 1`) düşük öncelikli arka plan iş parçacığında tanınıp `T-027` `meta.sqlite` içindeki `ocr_fts5` sanal tablosuna ve vuruş/kutu koordinat tablosuna yazılır.
- **Bağımlılıklar:** `T-011`, `T-027`. (`rstar` vuruş sınır kutuları ile `meta.sqlite` `ocr_fts5` tablosu & `LassoFilterMask` üzerine kurulur.)

### (2) Kesin Dosya & Modül Haritası
> **Workspace & Sahiplik Notu (Çift Onay Sınırı):** Kök `Cargo.toml`, `Cargo.lock` ve `.github/CODEOWNERS` ortak altyapı dosyalarıdır (`feat/suleyman-T039` dalında doğrudan değiştirilmez!). Bu nedenle `T-039` için iki temiz yoldan biri seçilir: **(A — Tercih Edilen Sıfır-Bloker Yol)** saf Rust segmentasyon modülü doğrudan Dev B'ye münhasır **`crates/ink-study/src/ocr_prep/`** altında geliştirilir (`pub mod ocr_prep;`), veya **(B — Ayrı Crate Yolu)** önce izole çift onaylı **`contract/T039-ocr-prep-crate`** ön-PR'ı ile `crates/ink-ocr-prep/` kök `Cargo.toml` + `Cargo.lock` + `.github/CODEOWNERS` içine eklenir ve `crates/ink-study/` tarafından `pub use ink_ocr_prep as ocr_prep;` ile yeniden ihraç edilir.
```text
crates/ink-study/src/ocr_prep/    # (veya çift onaylı contract/T039-ocr-prep-crate ön-PR'ı sonrası crates/ink-ocr-prep/)
├── mod.rs (veya lib.rs)          # segment_handwriting_lines(strokes, lang_code) & compute_beautification_offsets(...)
├── profiles.rs                   # 12+ dil profili JSON/statik tablo (tr-TR: 1.08f, en-US: 1.00f, CJK, RTL/Arabic)
├── histogram.rs                  # Yatay/dikey projeksiyon histogramı, near-zero vadi kesimi, bant atama
├── skew.rs                       # [-30°, +30°] açı taraması, %78 nokta dağılım doğrulaması, temporal guard
└── merge.rs                      # DFS komşu satır birleştirme, küçük noktalama/aksan absorbe, stacked CJK merge

crates/ink-storage/src/
└── ocr_index.rs                  # ocr_dirty kuyruk sorguları, ocr_fts5 upsert, FTS5 MATCH + snippet + bounds arama

apple/InkForgeApp/AudioAI/OCR/
├── HandwritingOcrCoordinator.swift       # Dual-engine router (.appleVector vs .visionRaster) + dual-budget LRU
├── AppleVectorStrokeEngine.swift         # actor: iOS 27+ PKStrokeRecognizer (#available + SDK derleme korumalı) + mesafe seyreltme + idMap
├── VisionRasterOcrEngine.swift           # actor: VNRecognizeTextRequest (accurate/fast) + boundingBox -> stroke eşleme
├── BackgroundOcrQueue.swift              # Boşta/düşük-öncelikli ocrDirty işçisi + bellek baskısı duraklatma
├── HandwritingBeautificationPopover.swift# Ortak ~300pt Liquid Glass kart: canlı önizleme, neatnessStrength slider + ±, Dynamic Bold, toggle
└── ConvertToTextSheet.swift              # Kement 5-Birincil Eylem Çubuğu ("AI / Convert to Text") çift kaynaklı (.handwriting + .screenshot) UI
```

### (3) Tam Rust/Swift/SQL Veri Yapıları & API Sözleşmeleri

```rust
// crates/ink-ocr-prep/src/profiles.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptFamily {
    LatinDiacritic, // tr, de, es, pt, it, en, fr
    CjkSquare,      // zh-Hans, zh-Hant, ja, ko
    RtlCursive,     // ar, he
}

#[derive(Debug, Clone, Copy)]
pub struct LanguageSegmentationProfile {
    pub family: ScriptFamily,
    pub abnormal_len_ratio: f32,      // ör. TR: 6.0, EN: 5.5, ZH: 9.0
    pub line_gap_ratio: f32,          // ör. TR: 2.10, EN: 2.00, ZH: 1.20
    pub max_band_factor: f32,         // 8.0
    pub col_split_ratio: f32,         // ör. TR: 1.95, EN: 1.70, ZH: 3.10
    /// Etkin karakter ölçeği: Latin -> diacritic_headroom * med_h; CJK -> 0.5 * (med_h + cjk_w_weight * med_w)
    pub diacritic_headroom: f32,      // EN: 1.00, IT: 1.03, ES/DE: 1.05, PT: 1.07, TR: 1.08!
    pub cjk_width_weight: f32,        // ZH/JA: 0.80, KO: 0.90, Latin: 0.0
    pub y_assign_h_weight: f32,       // Latin: 0.40, CJK: 0.50
    pub y_assign_w_weight: f32,       // Latin: 0.60, CJK: 0.50
}

pub fn profile_for_bcp47(lang_code: &str) -> LanguageSegmentationProfile;
```

```rust
// crates/ink-ocr-prep/src/lib.rs
#[derive(Debug, Clone)]
pub struct OcrStrokeInput {
    pub stroke_id: [u8; 16],
    pub created_at_ms: i64,
    /// Düzleştirilmiş dünya koordinatları: [(x0, y0), (x1, y1), ...]
    pub points_xy: Vec<[f32; 2]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SegmentedLine {
    pub stroke_indices: Vec<usize>,
    pub skew_angle_rad: f32, // [-0.5236, +0.5236] (-30°..+30°)
    pub baseline_y: f32,
    pub bounds: [f32; 4],    // [min_x, min_y, max_x, max_y]
}

pub fn segment_handwriting_lines(
    strokes: &[OcrStrokeInput],
    lang_code: &str,
) -> Vec<SegmentedLine>;
```

```sql
-- crates/ink-storage/src/ocr_index.rs (meta.sqlite üzerine T-027 ile bütünleşik)
CREATE TABLE IF NOT EXISTS page_ocr_state (
    doc_id            TEXT NOT NULL,
    page_id           TEXT NOT NULL,
    drawing_revision  INTEGER NOT NULL,
    lang_code         TEXT NOT NULL,
    ocr_dirty         INTEGER NOT NULL DEFAULT 1, -- 1 = arka planda taranmayı bekliyor
    is_known_empty    INTEGER NOT NULL DEFAULT 0, -- Boş sayfalar 0 ms'de atlanır
    indexed_at_ms     INTEGER,
    PRIMARY KEY (doc_id, page_id)
);

CREATE TABLE IF NOT EXISTS page_ocr_spans (
    span_id           INTEGER PRIMARY KEY AUTOINCREMENT,
    doc_id            TEXT NOT NULL,
    page_id           TEXT NOT NULL,
    line_index        INTEGER NOT NULL,
    recognized_text   TEXT NOT NULL,
    min_x             REAL NOT NULL,
    min_y             REAL NOT NULL,
    max_x             REAL NOT NULL,
    max_y             REAL NOT NULL,
    stroke_ids_json   TEXT NOT NULL -- Eşleşen InkStroke UUID listesi (doğrudan vuruş vurgulama!)
);

-- FTS5 tam metin arama indeksi (unicode61 + remove_diacritics 2 ile Türkçe İ/ı/ş/ğ/ç/ö/ü uyumlu)
CREATE VIRTUAL TABLE IF NOT EXISTS ocr_fts5 USING fts5(
    doc_id UNINDEXED,
    page_id UNINDEXED,
    span_id UNINDEXED,
    recognized_text,
    tokenize = 'unicode61 remove_diacritics 2'
);
```

### (4) Adım Adım Algoritma, Sabitler & Uç Durumlar
1. **Saf Rust 6 Aşamalı Satır/Blok Segmentasyonu (`crates/ink-ocr-prep/`):**
   - **Aşama 1 (Özyinelemeli Yatay/Dikey Vadi Kesimi):** Medyan vuruş yüksekliği `med_h` ve genişliği `med_w` hesaplanır; `scale = profile.effective_scale(med_h, med_w)` (Türkçe için `1.08 * med_h`). Y ekseni projeksiyon histogramında sıfıra yakın vadi eşiği (`0.05..0.08`) ile satır adayları kesilir; çok sütunlu bloklarda X ekseni dikey kesimi özyinelemeli uygulanır.
   - **Aşama 2 (Anormal Vuruş Ayıklama):** Uzun alt çizgiler/ayırıcılar (`length > abnormal_len_ratio * scale`) ana histogramı kirletmemesi için geçici ayrılır.
   - **Aşama 3 (Y-Mesafesi Yeniden Atama):** Ayıklanmış ve noktalama/aksan (`i`, `ğ`, `ş`, `ü`) vuruşları en yakın satıra `y_assign_h_weight * med_h + y_assign_w_weight * med_w` eşiğiyle atanır (sıfır eğimde önbellekli hızlı yol).
   - **Aşama 4 (DFS Komşu Birleştirme & Kapsanan Aksan Absorbsiyonu):** Kenar karakter yükseklik benzerliği (`>= 0.64`) ve küçük vuruş kapsama oranı (`>= 0.50` / `0.95`, `±5.0 pt` tolerans) ile parçalanmış satırlar birleştirilir.
   - **Aşama 5 (Eğim Tespiti `[-30°, +30°]` + Zamansal Koruma):** Önce `created_at_ms` sırasının mevcut satır bölümlemesiyle uyumu kontrol edilir (*temporal writing order guard*); tutarlıysa eğim araması atlanır. Değilse `1°` adımla `[-30°, +30°]` yönelimli histogram puanlanır; en iyi açı en az **`%78`** nokta dağılım uyumu ve `±20°` en küçük kareler doğrulaması geçerse uygulanır.
   - **Aşama 6 (Dikey Parçalı Tek Karakter Birleştirme):** Üst-alt radikalli CJK/Hangul karakterlerinin (zaman farkı küçük + yatay örtüşme yüksek + en-boy oranı `< 2.2`) iki ayrı satıra bölünmesi engellenir.
2. **İki Kademeli Önbellekli Vektör/Raster OCR & `ocrDirty` İşçisi:**
   - Sayfadaki vuruş değiştiğinde `page_ocr_state.ocr_dirty = 1` ve `drawing_revision += 1` işaretlenir.
   - `BackgroundOcrQueue` kullanıcı çizimi durduktan **`2.5 s`** sonra (`OCR_IDLE_DEBOUNCE_MS = 2_500`) düşük öncelikli (`TaskPriority.utility`) arka plan görevinde yalnızca kirli sayfaları işler; aktif dokunuş başladığında anında duraklatılır (240 Hz mürekkep yoluna `0 ms` müdahale!).
   - Vektör yolunda (`AppleVectorStrokeEngine`), ham 240 Hz noktalar **`spacing = 2.0 pt`** geometrik mesafeyle seyreltilir (`%60–75` daha az nokta -> çok daha hızlı tanıma!), bellek koruması için çift bütçeli LRU (`pageLimit = 24`, `pointLimit = 120_000`) uygulanır.
   - Sistem düşük bellek uyarısı (`didReceiveMemoryWarning`) gelirse önbellek anında boşaltılır ve kuyruk uyku moduna alınır.
3. **Kement 5-Birincil Eylem Çubuğu (`"AI / Convert to Text"`) & `~300pt` El Yazısı Güzelleştirme Paneli Akışı ([09_ui_ux_design_system.md](./09_ui_ux_design_system.md) §4):**
   - Dev A'nın kement bağlamsal çubuğu (`Color`, `Duplicate`, `Delete`, `Cut/Copy`, **`AI / Convert to Text`**, artı `•••`) [CONTRACTS.md](../CONTRACTS.md) Bölüm 8'deki `LassoFilterMask` süzgecini (`Handwriting`, `Highlighter`, `Images`, `TextBoxes`, `MaskingTapes`) uygular. Kullanıcı **`AI / Convert to Text`** düğmesine dokunduğunda seçili bölgede el yazısı vuruşları varsa vektör/satır OCR, altında PDF/görsel varsa paralel `VNRecognizeTextRequest` çalıştırılır; tek panelde `Kopyala`, `Metin Kutusu Ekle` veya `AI Asistanına Gönder` (`T-040`) sunulur.
   - `HandwritingBeautificationPopover`, diğer 10 araç popup'ı ile aynı `~300pt` Liquid Glass kart mimarisini paylaşır: üstte canlı `BeautificationPreviewCanvas`, altında gerçek zamanlı güzelleştirme anahtarı, 5 kademeli `neatnessStrength` kaydırıcısı (`±` ince ayar butonları, `≥ 44×44pt` hedef), `Dynamic Bold` anahtarı ve dil seçici yer alır; alt görünümler yeni modal yığmadan aynı kart içinde açılır.

### (5) TDD Test Planı & Kabul Kriterleri
- **Test Komutları:**
  - `cargo test -p ink-ocr-prep`
  - `cargo test -p ink-storage -- ocr_index`
- **Zorunlu Test Senaryoları:**
  1. `turkish_diacritics_stay_attached_to_parent_line`: Türkçe `ğ, ş, İ, ö, ü` üst/alt noktalı sentetik el yazısı satırlarında `1.08f` profiliyle hiçbir nokta/şapkanın komşu satıra kaçmadığını doğrula.
  2. `skewed_20deg_three_lines_segmented_accurately`: `+18°` eğik yazılmış 3 satırlık sentetik vuruş kümesinin 3 ayrı satır olarak doğru ayrıldığını ve açı hatasının `< 3°` olduğunu doğrula.
  3. `temporal_guard_preserves_clean_horizontal_lines`: Düzgün yatay yazılmış 2 sütunlu notta zaman damgası korumasının gereksiz eğim bozulmasını engellediğini doğrula.
  4. `fts5_cross_notebook_search_latency_under_30ms`: `meta.sqlite` içine `10.000` sayfa / `50.000` OCR satırı doldurulduktan sonra Türkçe aksanlı ve aksansız `FTS5 MATCH` aramasının **`< 30 ms`** döndüğünü doğrula.
- **Kabul Kriteri:** `0 B` gömülü OCR ağırlığı; `50.000` satırda `< 30 ms` çapraz defter araması; Türkçe diyakritik segmentasyon doğruluğu `>= %98`.

### (6) Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** APK/IPA içine 30+ MB Google ML Kit veya TFLite/ONNX OCR ağırlığı gömme (iPadOS'ta Apple `PKStrokeRecognizer` + `Vision` zaten OS içinde `0 B` maliyetle mevcut!).
- **YAPMA:** El yazısı aramasını yalnızca geçici bellek içi önbellekte tutup uygulama kapanınca kaybetme — mutlaka SQLite `FTS5`'e kalıcı yaz ki **tüm defterler arası anlık arama** çalışsın.
- **YAPMA:** `ocrDirty` işçisini kullanıcı kalemle çizim yaparken ana iş parçacığında veya yüksek öncelikle koşturma.

---

## `T-040` — Sıfır-Ağırlıklı 4 Katmanlı AI Asistanı ve Kement `AI / Convert to Text` Merkezi

### (1) Görev Özeti & Kapsam
- **Amaç:** Uygulama paketine **tek bir bayt dahi nöral ağırlık eklemeden (`0 B`)** [09_ui_ux_design_system.md](./09_ui_ux_design_system.md) Bölüm 4'teki **Kement 5-Birincil + `•••` Bağlamsal Eylem Çubuğunun `AI / Convert to Text` giriş noktasıyla** ve yeniden boyutlandırılabilir Sol/Sağ yan panel ↔ modal sohbetle çalışan 4 katmanlı yapay zekâ asistanı inşa etmek:
  - **Katman 1 (Cihaz İçi OS LLM — `0 B`):** Zayıf bağlı (`LC_LOAD_WEAK_DYLIB`) Apple **`FoundationModels`** (`SystemLanguageModel(useCase: .general, guardrails: .permissiveContentTransformations)` + `@Generable` yapısal çıktı + cihaz-içi RAG için **`SearchMyNotesTool`** [`T-027`/`T-039` `FTS5` sorgulayan `FoundationModels.Tool`!] + 4.096-token bağlam sıkıştırma).
  - **Katman 2 (BYOK / Bulut LLM — İnce SSE İstemcisi):** Kullanıcının kendi API anahtarı (OpenAI / Gemini / Anthropic / OpenRouter — Keychain saklı) veya opsiyonel bulut ağ geçidiyle akışlı (*streaming SSE*) sohbet, yerel Markdown + **canlı KaTeX/LaTeX formül işleme**!
  - **Katman 3 & 4 (Cihaz İçi OS Medya & Dil):** Apple **`ImagePlayground`** (`ImageCreator` + `ImagePlaygroundViewController`) ile çıkartma/illüstrasyon üretimi + Apple **`Translation.framework`** (iOS 26+ `TranslationSession` + iOS 18+ gizli `1×1 pt` `.translationTask` köprüsü + `NaturalLanguage` çevrimdışı dil algılama).
- **Mimari & UX Tasarım İlkeleri:**
  - İkili dosya içine sabit kodlanan kırılgan gizli istem dizeleri yerine **sürümlemeli konfigürasyon istem kayıt defteri (`ai_prompt_registry.json`)** kullanılır.
  - Kement seçiminde 12 öğeli kalabalık yatay kaydırma şeridi yerine Apple-native **5 Birincil Aksiyon (`Color`, `Duplicate`, `Delete`, `Cut/Copy`, `AI / Convert to Text`) + `•••`** düzeni kullanılır; **`AI / Convert to Text`** seçildiğinde `AIPenCoordinator` seçili `LassoFilterMask` nesnelerini (`Handwriting`, `Images`, `TextBoxes` + alt PDF bölgesi) değerlendirip `Explain`, `Summarize`, `Quiz`, `Convert to Text`, `Solve Math`, `Generate Sticker` ve `Beautify Handwriting` eylemlerini `≥ 44×44pt` dokunma hedefleriyle sunar.
  - Canlı satır içi ve blok LaTeX/KaTeX formül oluşturma doğrudan yerel Liquid Glass sohbet balonlarına eklenir; ~400 satırlık yalın `URLSession` SSE istemcisiyle sıfır ağır 3. parti SDK şişmesi korunur.
- **Bağımlılıklar:** `T-031`, `T-039`, `T-041`. (Satır içi KaTeX/LaTeX oluşturucu, `Convert to Text` OCR & Güzelleştirme köprüsü ve `Solve Math` CAS çekirdeği üzerine kurulur.)

### (2) Kesin Dosya & Modül Haritası
```text
crates/ink-study/src/
└── ai_prompts.rs                 # PromptRegistry (sürümlemeli JSON), PromptTemplate, ContextChunker (token tahmin + pencere bütçesi)

apple/InkForgeApp/AudioAI/Assistant/
├── AIPenCoordinator.swift        # Birleşik kement menüsü: Explain / Summarize / Quiz / ConvertToText / SolveMath / Sticker
├── AiRouter.swift                # 4 katmanlı yönlendirici (Tier1 FoundationModels -> Tier2 BYOK SSE) + uygunluk denetimi
├── Tier1FoundationModels.swift   # Weak-linked FoundationModels, permissiveContentTransformations, @Generable, Compaction
├── SearchMyNotesTool.swift       # FoundationModels.Tool: T-027/T-039 SQLite FTS5 (SearchHitRecord) ile %100 yerel RAG
├── Tier2StreamingLlmClient.swift # Yalın URLSession SSE istemcisi (OpenAI / Gemini / Anthropic adaptörleri, 0 ağır SDK)
├── AiChatView.swift              # Modal <-> Sidebar geçişli sohbet UI, 60 ms throttled streaming, Markdown + canlı KaTeX, Paste to Canvas
├── ImagePlaygroundBridge.swift   # ImageCreator (headless) + ImagePlaygroundViewController + uygunluk yedek akışı
└── HybridTranslationService.swift# NLLanguageRecognizer + iOS 26 Direct TranslationSession + iOS 18 1x1pt .translationTask
```

### (3) Tam Rust/Swift Veri Yapıları & API Sözleşmeleri

```rust
// crates/ink-study/src/ai_prompts.rs
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum AiActionKind {
    Explain,
    Summarize,
    GenerateQuiz,
    GrammarCheck,
    Brainstorm,
    SolveMath,
    FeynmanEvaluate,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptTemplate {
    pub action: AiActionKind,
    pub version: u32,
    pub system_template: String,     // "{locale_instruction}", "{level}" yer tutuculu — binary'ye gömülmez!
    pub user_template: String,
    pub allow_latex_output: bool,    // true -> $...$ ve $$...$$ izinli (Markdown yasaklama yamasına gerek yok!)
    pub max_context_tokens: usize,   // Tier 1: 3_200, Tier 2: 32_000+
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptRegistry {
    pub schema_version: u32,
    pub templates: BTreeMap<AiActionKind, PromptTemplate>,
}

impl PromptRegistry {
    /// Uzak config veya yerel overrides JSON'undan yükler; yoksa yerleşik varsayılan JSON asset'ine düşer.
    pub fn load_with_override(default_json: &str, remote_override_json: Option<&str>) -> Result<Self, StudyError>;
    /// Uzun PDF/transkript bağlamını token bütçesine göre anlamlı paragraf sınırlarından parçalar (chunking).
    pub fn chunk_context_for_budget(text: &str, max_tokens: usize, overlap_tokens: usize) -> Vec<String>;
}
```

```swift
// apple/InkForgeApp/AudioAI/Assistant/Tier1FoundationModels.swift
import Foundation
#if canImport(FoundationModels)
import FoundationModels
#endif

public enum Tier1Availability: Sendable, Equatable {
    case available
    case deviceNotEligible
    case appleIntelligenceDisabled
    case modelNotReady
    case osUnsupported
}

/// @Generable uyumlu yapısal çıktı modelleri (Tier 1 constrained decoding + Tier 2 JSON schema ortak şeması)
public struct StructuredQuizResponse: Codable, Sendable {
    public struct Question: Codable, Sendable {
        public let prompt: String
        public let choices: [String]
        public let correctIndex: Int
        public let explanation: String
    }
    public let topic: String
    public let questions: [Question]
}

public struct StructuredNoteSummary: Codable, Sendable {
    public let title: String
    public let keyPoints: [String]
    public let actionItems: [String]
}

/// Cihaz içi RAG aracı: FoundationModels oturumuna bağlanarak kullanıcının kendi notlarındaki
/// el yazısı OCR, PDF metni ve ses dökümlerini (CONTRACTS.md SearchHitRecord / FTS5) yerel arar.
public struct SearchMyNotesTool: Sendable {
    public let name = "search_my_notes"
    public let description = "Search the user's local notebooks, handwritten OCR, PDF text, and audio transcripts."
    public struct Arguments: Codable, Sendable {
        public let query: String
        public let maxResults: Int // maks. 5 parça (4.096 token bütçesini korumak için)
    }
    public func call(arguments: Arguments) async throws -> String {
        // UniFFI DocumentSessionApi.searchFts5(query: arguments.query, limit: UInt32(min(arguments.maxResults, 5)))
        // Sonuçları "[NotAdı s.N] <snippet>" biçiminde kompakt string olarak döner.
        return ""
    }
}

public actor Tier1FoundationModelsEngine {
    public static let contextCompactionThresholdChars = 10_000 // ~3.200 token güvenli eşik (4.096 penceresi için)

    public func availability() -> Tier1Availability { /* runtime #available + SystemLanguageModel.availability */ }

    /// Kullanıcının kendi notlarını/ders dökümlerini özetlerken yanlış pozitif reddetmeleri önlemek için
    /// guardrails: .permissiveContentTransformations kullanır.
    public func streamReply(
        action: AiActionKind,
        prompt: String,
        systemInstruction: String
    ) -> AsyncThrowingStream<String, Error> { /* streamResponse + exceededContextWindowSize -> auto compact & retry */ }
}
```

```swift
// apple/InkForgeApp/AudioAI/Assistant/AIPenCoordinator.swift
public enum AiPenCommand: String, CaseIterable, Sendable {
    case explain         // -> AiRouter (Tier1 / Tier2)
    case summarize       // -> AiRouter (permissiveContentTransformations)
    case quiz            // -> StructuredQuizResponse -> 1 tıkla T-042 Flashcard destesine ekle!
    case convertToText   // -> T-039 HandwritingOcrCoordinator
    case solveMath       // -> T-041 MathCasCoordinator (yerel Rust/MathLive -> opsiyonel CAS)
    case generateSticker // -> ImagePlaygroundBridge (CGImage konsepti olarak seçili çizim!)
}
```

### (4) Adım Adım Algoritma, Sabitler & Uç Durumlar
1. **Zayıf Bağlama ve Uygunluk Akışı:** `FoundationModels.framework` Xcode hedefinde **Optional (Weak)** olarak bağlanır. `Tier1Availability != .available` ise uygulama çökmeden kullanıcıya net durum (ör. *"Cihaz Apple Intelligence desteklemiyor — BYOK bulut sağlayıcısı seçin"*) gösterir ve otomatik Tier 2'ye yönlendirir.
2. **4.096 Token Bağlam Penceresi Sıkıştırması (*Context Compaction*):**
   - Sohbet geçmişi `contextCompactionThresholdChars` eşiğini geçtiğinde veya `LanguageModelSession.GenerationError.exceededContextWindowSize` yakalandığında:
     1. Önceki mesajlar `permissiveContentTransformations` kullanan kısa bir özetleme çağrısıyla ~300 kelimelik yapısal özete sıkıştırılır.
     2. Yeni temiz bir `LanguageModelSession` açılır ve özet başlangıç bağlamı olarak enjekte edilip son kullanıcı sorusu otomatik yeniden çalıştırılır.
3. **60 ms Seyreltilmiş Akış & Canlı LaTeX:**
   - Hem Tier 1 `ResponseStream` hem Tier 2 `SSE` parçaları `60 ms` (`STREAM_UI_THROTTLE_MS = 60`) penceresinde toplanır; Markdown AST (`CommonMark`) satır içi `$...$` ve blok `$$...$$` düğümlerini ayırıp `T-031` KaTeX bileşeniyle çizer — 120 Hz kaydırmada sıfır layout titreşimi (*jank*).
4. **Sıfır-Kopya Tuval Döngüsü:**
   - Her asistan yanıtının altında 4 tek dokunuş eylemi yer alır: `Tuvale Yapıştır` (zengin metin + LaTeX bloğu olarak), `Bilgi Kartı Yap` (`T-042` FSRS destesine doğrudan kart ekleme!), `Kopyala`, `Yeniden Üret`.
5. **Hibrit Çeviri (iOS 18 / iOS 26 Köprüsü):**
   - Kaynak dil önce `NLLanguageRecognizer` ile çevrimdışı tahmin edilir. iOS 26+ cihazlarda doğrudan `TranslationSession(installedSource:target:)` kullanılır; iOS 18–25 cihazlarda eksik dil paketi indirimi için UI hiyerarşisinde görünmez `1×1 pt` SwiftUI `.translationTask` köprüsü barındırılır.

### (5) TDD Test Planı & Kabul Kriterleri
- **Test Komutları:**
  - `cargo test -p ink-study -- ai_prompts`
  - `xcodebuild test -scheme InkForgeApp -only-testing:InkForgeTests/AiAssistantTests`
- **Zorunlu Test Senaryoları:**
  1. `prompt_registry_override_replaces_without_binary_rebuild`: Uzak JSON geçersiz kılma verildiğinde `Explain` ve `SolveMath` şablon sürümünün yükseltildiğini, geçersiz JSON'da varsayılana güvenle dönüldüğünü doğrula.
  2. `context_chunker_respects_token_budget_and_overlap`: `15.000` kelimelik ders transkriptinin `max_tokens = 2.000` bütçesiyle paragraf ortasından bölmeden tutarlı parçalara ayrıldığını doğrula.
  3. `sse_parser_handles_partial_utf8_and_latex_chunks`: Bölünmüş çok baytlı Türkçe UTF-8 ve `$$\int_0^1 x^2 dx$$` SSE çerçevelerinin sıfır karakter bozulmasıyla birleştiğini doğrula.
  4. `binary_contains_zero_bundled_model_weights`: CI betiğinde `.app` paketinde `.mlmodelc`, `.onnx`, `.tflite`, `.gguf`, `.safetensors` sayısının **`0`** olduğunu doğrula.
- **Kabul Kriteri:** `0 B` gömülü nöral ağırlık; Tier 2 SSE istemci kodu `< 600` satır (sıfır 1.560-tiplik SDK şişmesi); canlı LaTeX formül desteği `100%` çalışır.

### (6) Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** Paket içine CoreML/ONNX/GGUF ağırlığı gömme veya ana iş parçacığında ML modeli yükleme (1,5–8 s ana iş parçacığı donması yaratır).
- **YAPMA:** Sistem istemlerini kaynak koda/strings dosyasına gömüp LaTeX çakışması yüzünden Markdown'ı yasaklama!
- **YAPMA:** BYOK API anahtarlarını `UserDefaults` veya düz JSON'da saklama — yalnızca iOS Keychain (`kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`) kullan.

---

## `T-041` — İsteğe Bağlı (On-Demand) Çevrimdışı Sembolik Matematik CAS ve Bilimsel Hesap Makinesi

### (1) Görev Özeti & Kapsam
- **Amaç:** Zengin çevrimdışı sembolik matematik/CAS yeteneği sunarken, geleneksel eğitim uygulamalarında her kullanıcıya zorla yüklenen **~44 MB CPython + SymPy paket şişmesini tamamen ortadan kaldırmak**.
- **İki Katmanlı Temiz Mimari:**
  1. **Çekirdek Paket (`~2,5 MB` veya on-demand web varlığı + `< 250 KB` saf Rust CAS):**
     - **Saf Rust Sembolik Matematik Çekirdeği (`crates/ink-math-cas/`):** Sıfır başlatma gecikmesi (`< 1 ms`, Python boot beklemesi yok!). LaTeX alt kümesi ayrıştırıcı + katı parantez normalleştirici (`\frac12 -> \frac{1}{2}`, `\sqrt5x -> \sqrt{5}x`), kesin kesirli/rasyonel aritmetik (`BigRational`), devirli ondalık biçimlendirici (`8/3 -> 2.(6)`), cebirsel sadeleştirme, sembolik türev (`d/dx`), 1./2./3. derece adım adım polinom denklem çözücü, **gerçek tanım kümesi yalancı kök süzgeci** (`log(x<=0)` ve çift dereceli kök `< 0` elemesi), karmaşık kök ayrımı, açı birimi (Derece/Radyan) sezgiseli ve bilimsel birim dönüştürücü!
     - **MathLive + KaTeX Etkileşimli Hesap Makinesi Arayüzü (`apple/InkForgeApp/Study/MathCAS/`):** Çevrimdışı `WKWebView` (sıfır CDN, sıkı CSP) içinde `<math-field>` + bilimsel tuş takımı + `AI Pen -> Solve Math` ve el yazısı matematik köprüsü (`window.InkMathBridge.showLatex(...)`).
  2. **İsteğe Bağlı İndirilebilir İleri CAS Paketi (On-Demand SymPy/WASM Pack — Temel Pakette `0 B`!):**
     - İleri sembolik integraller, diferansiyel denklemler, matris özdeğerleri ve 52 kurallı adım-adım sadeleştirme ağacı isteyen STEM kullanıcıları Ayarlar'dan tek tıkla **WASM tabanlı SymPy/Pyodide** (veya izole arka plan) paketini indirir.
     - **Önleyici Zaman Aşımı Koruması (*Preemptive Timeout Watchdog*):** İleri CAS çağrıları sıkı izin listeli (*allowlist*) 6 fonksiyonla sınırlandırılır ve **`5.0 s`** (`DEFAULT_CAS_TIMEOUT_MS = 5_000`) dolduğunda WASM epoch kesmesi (veya CPython `BaseException` `CalculationTimeout` enjeksiyonu) ile kilitlenen integraller anında kesilir.
- **Bağımlılıklar:** `T-031`. Metin/LaTeX tabanlı CAS çekirdeği OCR veya AI gerektirmez; `AI Pen -> Solve Math` bağlantısı `T-040` kapsamındadır (`T-040` ↔ `T-041` döngüsü yoktur).

### (2) Kesin Dosya & Modül Haritası
> **Workspace & Sahiplik Notu (Çift Onay Sınırı):** Kök `Cargo.toml`, `Cargo.lock` ve `.github/CODEOWNERS` ortak altyapı dosyalarıdır (`feat/suleyman-T041` dalında doğrudan değiştirilmez!). Bu nedenle `T-041` için iki temiz yoldan biri seçilir: **(A — Tercih Edilen Sıfır-Bloker Yol)** saf Rust CAS modülü doğrudan Dev B'ye münhasır **`crates/ink-study/src/math_cas/`** altında geliştirilir (`pub mod math_cas;`), veya **(B — Ayrı Crate Yolu)** önce izole çift onaylı **`contract/T041-math-cas-crate`** ön-PR'ı ile `crates/ink-math-cas/` kök `Cargo.toml` + `Cargo.lock` + `.github/CODEOWNERS` içine eklenir ve `crates/ink-study/` tarafından `pub use ink_math_cas as math_cas;` ile yeniden ihraç edilir.
```text
crates/ink-study/src/math_cas/    # (veya çift onaylı contract/T041-math-cas-crate ön-PR'ı sonrası crates/ink-math-cas/)
├── mod.rs (veya lib.rs)          # CasEngine::evaluate_latex(latex, opts) -> CasResponse (UniFFI export)
├── latex_norm.rs                 # Katı süslü parantez normalleştirici (\frac12, \sqrt5x, \mleft/\mright)
├── parser.rs                     # Recursive-descent Pratt parser -> Expr AST
├── ast.rs                        # Expr (Rational, Float, Var, Const, Add, Mul, Pow, Func, Eq)
├── simplify.rs                   # Deterministik cebirsel sadeleştirme + adım-adım iz (StepTrace)
├── differentiate.rs              # Sembolik türev (çarpım, bölüm, zincir, trig, exp/ln kuralları)
├── solver.rs                     # Doğrusal, Karesel (Δ), Kübik çözücü + real-domain extraneous root filter
├── recurring.rs                  # Rasyonel -> devirli ondalık biçimlendirici (MAX_RECURRING_DIGITS = 9)
└── units.rs                      # Fizik/mühendislik birim dönüşümü & sabit kataloğu

apple/InkForgeApp/Study/MathCAS/
├── MathCasCoordinator.swift      # Tier A: Rust ink-math-cas (<1ms) -> yetmezse Tier B: On-Demand WASM CAS
├── OnDemandCasPackManager.swift  # SHA-256 doğrulamalı isteğe bağlı CAS paket indirici/silici
├── CalculatorWebView.swift       # WKWebView + WKURLSchemeHandler + WKScriptMessageHandlerWithReply + zero-CDN CSP
└── WebAssets/                    # ~2,5 MB toplam: MathLive + KaTeX WOFF2 + minimal bilimsel klavye UI
```

### (3) Tam Rust/Swift Veri Yapıları & API Sözleşmeleri

```rust
// crates/ink-math-cas/src/lib.rs
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AngleUnit { Radians, Degrees }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CasOptions {
    pub angle_unit: AngleUnit,
    pub include_steps: bool,
    pub include_complex_roots: bool,
    pub timeout_ms: u64,          // varsayılan: 5_000 ms (Rust CAS'ta düğüm/adım bütçesiyle)
    pub max_ast_nodes: usize,     // varsayılan: 2_048 (exponential blowup koruması)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SolutionRoot {
    pub latex: String,
    pub decimal: Option<String>,  // örn. "2.(6)" veya "1.41421356"
    pub is_complex: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SolutionStep {
    pub rule_name: String,        // "combine_like_terms", "quadratic_formula", "chain_rule"
    pub explanation_key: String,  // Yerelleştirme anahtarı (TR/EN/...)
    pub latex_before: String,
    pub latex_after: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CasOutcomeStatus {
    Solved,
    NeedsAdvancedCasPack,         // Örn. belirsiz sembolik integral veya 4+ derece sembolik denklem
    Timeout,
    SyntaxError { position: usize, message: String },
    DomainEmpty,                  // Gerçek tanım kümesinde çözüm yok (\emptyset)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CasResponse {
    pub status: CasOutcomeStatus,
    pub normalized_latex: String,
    pub simplified_latex: Option<String>,
    pub numeric_decimal: Option<String>,
    pub real_roots: Vec<SolutionRoot>,
    pub complex_roots: Vec<SolutionRoot>,
    pub domain_conditions_latex: Vec<String>, // örn. ["x > 0", "x \\neq 2"]
    pub steps: Vec<SolutionStep>,
    pub elapsed_us: u64,
}
```

### (4) Adım Adım Algoritma, Sabitler & Uç Durumlar
1. **LaTeX Normalleştirme (`latex_norm.rs`):**
   - MathLive kısaltmaları ayrıştırılmadan önce standart biçime çevrilir: `\mleft`/`\mright` -> `\left`/`\right`, `\exponentialE` -> `e`, `\imaginaryI` -> `i`, `\frac12` -> `\frac{1}{2}`, `\sqrt5x` -> `\sqrt{5}x`, örtük çarpma (`2x`, `3\sin(x)`, `(x+1)(x-1)`) açık `*` operatörüne dönüştürülür.
2. **Gerçek Tanım Kümesi Yalancı Kök Süzgeci (`solver.rs`):**
   - Denklem çözülürken (ör. $\log(x-2) - \log(x-4) = \log(1/2)$ veya $\sqrt{x+1} = x - 1$), bulunan her aday gerçek kök $r$ orijinal AST'deki tüm kısıt noktalarında sınanır:
     - Her $\log(g(x))$ veya $\ln(g(x))$ için $g(r) > 0$.
     - Her çift dereceli kök $\sqrt[2k]{g(x)}$ için $g(r) \ge 0$.
     - Her payda $d(x)$ için $d(r) \neq 0$.
     - Kökün orijinal eşitliği $|LHS(r) - RHS(r)| < 10^{-9}$ ile doğrulaması zorunludur; sağlamayan yalancı kökler elenir!
3. **Devirli Ondalık Biçimlendirici (`recurring.rs`):**
   - Kesin rasyonel $p/q$ bölmesinde kalan tablosu (*remainder map*) izlenerek tekrar eden basamak bloğu bulunur; periyot `<= 9` (`MAX_RECURRING_DIGITS = 9`) ise `8/3 -> 2.(6)`, `1/7 -> 0.(142857)` döndürülür.
4. **İki Katmanlı Yönlendirme & Zaman Aşımı Koruması:**
   - Her istek önce `< 1 ms` çalışan `crates/ink-math-cas/` motoruna girer (adım bütçesi `MAX_SIMPLIFY_NODES = 256`, `MAX_DEPTH = 12`).
   - Rust motoru `CasOutcomeStatus::NeedsAdvancedCasPack` döndürürse (ör. sembolik integral, Taylor açılımı, matris tersi):
     - On-Demand WASM CAS paketi yüklüyse allowlist'teki 6 fonksiyondan (`solve_latex`, `simplify_tree`, `solve_steps`, `integral_steps`, `decimal_of`, `angle_analyze`) ilgili olanı **`5.0 s`** önleyici kesme (*epoch interrupt* / `CalculationTimeout`) bekçisi altında çağrılır.
     - Paket yüklü değilse kullanıcıya tek tıkla *"İleri Sembolik Matematik Paketini İndir (~18 MB, tamamen çevrimdışı)"* kartı sunulur.
5. **Sıfır-CDN Güvenlik Duvarı:** `CalculatorWebView` üzerinde `Content-Security-Policy: default-src 'none'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; font-src 'self';` uygulanır; tek bir harici CDN bağlantısı (`jsdelivr` vb.) barındırılmaz!

### (5) TDD Test Planı & Kabul Kriterleri
- **Test Komutları:**
  - `cargo test -p ink-math-cas`
  - `cargo clippy -p ink-math-cas --all-targets -- -D warnings`
- **Zorunlu Test Senaryoları:**
  1. `latex_normalizer_handles_mathlive_shorthands`: `\frac12 + \sqrt4`, `2\sin(30^\circ)`, `\mleft(x+1\mright)^2` girdilerinin hatasız AST'ye dönüştüğünü doğrula.
  2. `real_domain_filter_rejects_extraneous_roots`: `\sqrt{x+3} = x - 3` denkleminde $x=1$ yalancı kökünün elenip yalnızca $x=6$'nın; `\ln(x-2) = \ln(-1)` denkleminde `DomainEmpty` döndüğünü doğrula.
  3. `symbolic_derivative_and_quadratic_steps`: `\frac{d}{dx}(x^3 \sin(x))` türevini ve `2x^2 - 5x + 2 = 0` adım adım çözümünü (`x_1 = 2`, `x_2 = 1/2`) doğrula.
  4. `recurring_decimal_formatting`: `8/3 -> "2.(6)"`, `1/7 -> "0.(142857)"`, `1/4 -> "0.25"` doğrulaması.
  5. `pathological_nested_expression_respects_node_budget`: `(x+1)^{100}` gibi üstel patlama üreten girdilerde paniklemeden/OOM olmadan `Timeout` veya `NeedsAdvancedCasPack` döndüğünü doğrula.
- **Kabul Kriteri:** Temel IPA'da **0 B CPython/SymPy ağırlığı**; Rust CAS yaygın okul/üniversite cebir-türev ifadelerinde `< 2 ms` yanıt; `0` harici CDN çağrısı.

### (6) Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** Temel IPA paketine 44,3 MB'lık CPython + budanmamış `unittest`/`email`/`pdb` standart kütüphanesi gömme!
- **YAPMA:** İleri CAS katmanında `eval()` / keyfi kod yürütmeye izin verme — kesin fonksiyon izin listesi (*allowlist*) ve önleyici zaman aşımı kesmesi (*preemptive timeout*) zorunludur.
- **YAPMA:** `CalculatorWebView` HTML'inde unutulmuş `cdn.jsdelivr.net` bağlantısı bırakma (çevrimdışı testte 0 dış ağ isteği doğrulanmalı).

---

## `T-042` — Öğrenci Çalışma Ekosistemi (FSRS-5 Bilgi Kartları, Çift Yönlü Anki `.apkg`, 6 Aşamalı Hibrit Feynman, Pomodoro, Çapraz Köprüler, Planlayıcılar & `#Etiketler`)

### (1) Görev Özeti & Kapsam
- **Amaç:** `inkforge-notes`'u yalnızca bir çizim aracı değil, rakipsiz bir **öğrenci çalışma işletim sistemi** haline getiren 6 bütünleşik çalışma modülünü saf Rust çekirdek (`crates/ink-study/`) + ince SwiftUI katmanıyla teslim etmek:
  1. **5 Durumlu FSRS-5 Aralıklı Tekrar Bilgi Kartları (*Spaced-Repetition Flashcards*):** `.lnote` sayfalarına gömülü (ön/arka yüz el yazısı + metin + LaTeX + ses kaydı), bilimsel **FSRS-5** algoritmasıyla çalışan ve 3B yay fiziğiyle çevrilen bilgi kartları.
  2. **Çift Yönlü Anki `.apkg` İçe/Dışa Aktarıcısı:** Standart Anki `.apkg` (ZIP + SQLite `collection.anki2`/`anki21` + `media`) destelerini **10 alan içeriği tipini** (`Text`, `Image`, `Audio`, `Video`, `MathJaxInline`, `MathJaxBlock`, `MathJaxChemistry \ce{}`, `Latex`, `LatexEquation`, `LatexMathEnv`) koruyarak `.lnote` destesine çevirir VE InkForge destelerini geri `.apkg` olarak dışa aktarır!
  3. **6 Aşamalı Hibrit Ses + Metin Feynman Aktif Hatırlama Modu:** Yalnızca mikrofonla sınırlı kalıp kütüphanede/sessiz ortamda kullanılamayan aktif hatırlama akışlarının aksine, **Aşama 5 etkileşim döngüsünde hem Ses hem Klavye/El Yazısı Metin** girişini birinci sınıf destekler; kullanıcının açık notundan bağlam alarak 0–100 rubrik puanı ve kavram eksikleri özeti üretir.
  4. **Yüzen Pomodoro / Kronometre Hapı (`StudyClockPillView`) & Oturum Günlüğü ([09_ui_ux_design_system.md](./09_ui_ux_design_system.md) §6):** Yarı saydam Liquid Glass sürüklenebilir kompakt hap (`~48–52pt`, `tabular-nums`, tüm dokunma hedefleri **`≥ 44×44pt`**); tuval kenarlarına yapışırken Yüzer/Sabit Kalem Kutusu (`CustomPenCase`) veya `T-037` Yüzen Ses Kapsülü ile **çakışmayacak** şekilde güvenli kenar yuvasına yerleşir, dokunulduğunda tam ekran modal açmadan **yerinde genişleyerek (`expand-on-tap`)** `25/5/15` ön ayarlarını ve `Timer`/`Stopwatch` kontrollerini sunar; monotonik `ContinuousClock`/`SystemClock` (sıfır sapma), `T-037` `ClockLiveActivity` ve `meta.sqlite` haftalık çalışma istatistikleriyle tam entegredir.
  5. **Çapraz Belge & Bölge Köprüleri (`pageID + relativeRect`) + `LinkBreadcrumb` Geri Dönüş Yığını + Backlinks:** Sayfa sırası değişse bile asla kırılmayan UUID tabanlı iç köprüler, Dev A (`İmran`)'ın `PageIndicator` HUD bileşeni tarafından doğrudan tüketilen 20 derinlikli **`LinkBreadcrumb`** geri dönüş durumu (`↩ Geri Dön`), otomatik `Backlinks` (*Bu sayfaya bağlantı veren notlar*) ve dış URL güvenlik onayı.
  6. **Dijital Planlayıcı Şablonları & Semantik `#Etiket` / Filtreleme Sistemi:** Pazartesi/Pazar varyantlı hiper-bağlantılı planlayıcı desteği + klasörden bağımsız çoklu `#etiket` (`#vize`, `#anatomi`, `#tekrar`) sistemi.
- **Bağımlılıklar:** `T-008`, `T-027`, `T-028`, `T-032`, `T-037`, `T-038`, `T-040`. (Maskeleme Bandı çalışma anahtarı, `meta.sqlite`, prosedürel şablonlar, köprü korumalı PDF dışa aktarım, `ClockLiveActivity` & yüzen katman koordinasyonu, ses/STT ve Feynman AI değerlendirici üzerine kurulur.)

### (2) Kesin Dosya & Modül Haritası
```text
crates/ink-study/
├── Cargo.toml                  # serde, rusqlite, zip, regex, chrono/time
└── src/
    ├── lib.rs
    ├── fsrs5.rs                # FSRS-5 (19 ağırlık parametresi w[0..19]), 5 durum, 4 değerlendirme, kuyruk seçici
    ├── anki.rs                 # Çift yönlü Anki .apkg importer & exporter (10 AnkiFieldContentType + media + LaTeX/MathJax)
    ├── feynman.rs              # 6 aşamalı Feynman durum makinesi, rubrik puanlayıcı & oturum geçmişi
    ├── pomodoro.rs             # Drift-free monotonik Pomodoro/Timer/Stopwatch durum makinesi + oturum kaydı
    ├── hyperlinks.rs           # Cross-doc/region RegionAnchor (UUID + relativeRect), 20-deep LinkBackStack + LinkBreadcrumb, Backlinks
    └── tags.rs                 # Semantik #etiket normalleştirme, çoklu AND/OR filtre sorgusu

apple/InkForgeApp/Study/
├── Flashcards/
│   ├── FlashcardDeckView.swift       # 3B yay fiziği (flipAngle/lean/haptic), ses otomatik oynatma, 4 butonlu FSRS bar
│   └── AnkiImportExportSheet.swift   # .apkg seçici, alan eşleme, önizleme ve dışa aktarım
├── Feynman/
│   └── FeynmanSessionView.swift      # 6 aşamalı hibrit Ses + Metin/El Yazısı akışı, dairesel puan halkası, özet maddeleri
├── Clock/
│   └── StudyClockPillView.swift      # Liquid Glass sürüklenebilir/çakışmasız yüzen hap (>= 44x44pt, expand-on-tap 25/5/15, LiveActivity)
├── Links/
│   ├── HyperlinkEditorSheet.swift    # İç bağlantı (not + küçük resimli sayfa + bölge seçimi) / Dış URL + Backlinks paneli
│   └── LinkReturnPillView.swift      # Dev A PageIndicator HUD ile paylaşılan LinkBreadcrumb geri dönüş kapsülü (>= 44x44pt)
└── TagsAndPlanners/
    ├── TagFilterBarView.swift        # Çoklu #etiket yönetimi ve renkli filtre çipleri
    └── DigitalPlannerPickerView.swift# Pazartesi/Pazar başlangıçlı planlayıcı şablon varyant seçici
```

### (3) Tam Rust/SQL Veri Yapıları & API Sözleşmeleri

```rust
// crates/ink-study/src/fsrs5.rs
use serde::{Deserialize, Serialize};

/// FSRS-5 varsayılan 19 küresel ağırlık parametresi (açık FSRS-5 standardı).
pub const FSRS5_DEFAULT_WEIGHTS: [f64; 19] = [
    0.40255, 1.18385, 3.173, 15.69105, 7.1949, 0.5345, 1.4604, 0.0046,
    1.54575, 0.1192, 1.01925, 1.9395, 0.11, 0.29605, 2.2698, 0.2315,
    2.9898, 0.51655, 0.6621,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CardState {
    New,        // Hiç görülmemiş
    Learning,   // Kısa adım öğrenme aşaması
    Relearning, // Unutulmuş, yeniden öğreniliyor
    Review,     // Uzun aralıklı tekrar aşaması
    Mastered,   // Stability >= 21.0 gün & reps >= 3 (UI'da "Hatırlandı" rozeti)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReviewRating {
    Again = 1,
    Hard  = 2,
    Good  = 3,
    Easy  = 4,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FsrsCard {
    pub card_id: [u8; 16],      // Gömülü sayfa/kart ULID'si
    pub page_id: [u8; 16],      // .lnote içindeki CPage/Page ID referansı
    pub state: CardState,
    pub stability: f64,         // S (gün cinsinden bellek kararlılığı)
    pub difficulty: f64,        // D in [1.0, 10.0]
    pub elapsed_days: f64,
    pub scheduled_days: u32,
    pub reps: u32,
    pub lapses: u32,
    pub due_epoch_ms: i64,
    pub last_review_epoch_ms: Option<i64>,
}

pub struct Fsrs5Scheduler {
    pub weights: [f64; 19],
    pub request_retention: f64, // varsayılan: 0.90 (%90 hatırlama hedefi)
    pub max_interval_days: u32, // varsayılan: 36_500 (100 yıl)
}

impl Fsrs5Scheduler {
    /// Hatırlanabilirlik: R(t, S) = (1 + (19/81) * t / S)^(-0.5)
    pub fn retrievability(elapsed_days: f64, stability: f64) -> f64;
    /// Bir sonraki gözden geçirme aralığını, yeni S, D ve CardState değerlerini deterministik hesaplar.
    pub fn schedule(&self, card: &FsrsCard, rating: ReviewRating, now_epoch_ms: i64) -> FsrsCard;
}
```

```rust
// crates/ink-study/src/anki.rs
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnkiFieldContentType {
    Text,
    Image,
    Audio,
    Video,
    MathJaxInline,    // \( ... \)
    MathJaxBlock,     // \[ ... \]
    MathJaxChemistry, // \ce{ ... }
    Latex,            // [latex]...[/latex]
    LatexEquation,    // [$]...[/$]
    LatexMathEnv,     // [$$]...[/$$]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnkiCardFragment {
    pub content_type: AnkiFieldContentType,
    pub text: String,
    pub media_filename: Option<String>,
    pub media_bytes: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnkiDeckPackage {
    pub deck_id: i64,
    pub name: String,
    pub cards: Vec<AnkiCardEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnkiCardEntry {
    pub note_guid: String,
    pub front: Vec<AnkiCardFragment>,
    pub back: Vec<AnkiCardFragment>,
    pub tags: Vec<String>,
    pub fsrs_hint: Option<(f64, f64, i64)>, // (stability, difficulty, due_ms)
}

pub fn import_apkg(apkg_bytes: &[u8]) -> Result<AnkiDeckPackage, StudyError>;
pub fn export_apkg(deck: &AnkiDeckPackage) -> Result<Vec<u8>, StudyError>;
```

```rust
// crates/ink-study/src/feynman.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FeynmanStage {
    Intro,
    TopicSelection,
    StudyLevel,    // HighSchool | College | Master | Other
    ModeSelection, // ExplainLikeTen | ActiveRecallTest
    InteractiveLoop,
    SummaryReport,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StudyLevelKind { HighSchool, College, Master, Other }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FeynmanMode { Explain, Test }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FeynmanInputChannel { VoiceTranscript, KeyboardText, HandwrittenOcr }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeynmanSummaryPoint {
    pub concept: String,
    pub mastered: bool,     // true -> yeşil tik, false -> eksik/düzeltme kartı
    pub feedback: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeynmanReport {
    pub topic: String,
    pub level: StudyLevelKind,
    pub mode: FeynmanMode,
    pub score_0_to_100: u8, // Dairesel puan halkası için 0..100
    pub points: Vec<FeynmanSummaryPoint>,
    pub suggested_flashcards: Vec<(String, String)>, // Tek tıkla FSRS destesine aktarılabilir!
}
```

```rust
// crates/ink-study/src/hyperlinks.rs
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegionAnchor {
    pub doc_id: String,                    // Hedef belge ULID (çapraz belge!)
    pub page_id: String,                   // Sabit sayfa ULID (sıra değişse de kırılmaz!)
    pub relative_rect: Option<[f32; 4]>,   // [rx, ry, rw, rh] in [0.0, 1.0] (sayfa içi bölge odaklama!)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum HyperlinkTarget {
    Internal(RegionAnchor),
    ExternalUrl { url: String, require_confirmation: bool },
}

pub const MAX_LINK_RETURN_STACK: usize = 20;

/// Dev A (İmran)'nın sağ üst PageIndicator HUD bileşeni (T-021/T-023) tarafından doğrudan tüketilen geri dönüş izi
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkBreadcrumb {
    pub origin: RegionAnchor,
    pub source_doc_title: String,
    pub source_page_number: u32, // 1-tabanlı görüntüleme sayfa numarası (örn. "↩ Ders 3 · s.12")
    pub stack_depth: u8,         // 1..=20
}

pub struct LinkBackStack {
    entries: std::collections::VecDeque<LinkBreadcrumb>,
}

impl LinkBackStack {
    pub fn push(&mut self, crumb: LinkBreadcrumb);
    pub fn pop(&mut self) -> Option<LinkBreadcrumb>;
    pub fn peek(&self) -> Option<&LinkBreadcrumb>;
}
```

```sql
-- crates/ink-storage / meta.sqlite çalışma ekosistemi tabloları
CREATE TABLE IF NOT EXISTS note_links (
    link_id         TEXT PRIMARY KEY,
    source_doc_id   TEXT NOT NULL,
    source_page_id  TEXT NOT NULL,
    target_doc_id   TEXT NOT NULL,
    target_page_id  TEXT NOT NULL,
    target_rect_json TEXT,
    created_at_ms   INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_note_links_target ON note_links(target_doc_id, target_page_id);

CREATE TABLE IF NOT EXISTS document_tags (
    doc_id          TEXT NOT NULL,
    page_id         TEXT,           -- NULL ise belge düzeyi etiket, doluysa sayfa düzeyi etiket
    tag_normalized  TEXT NOT NULL,  -- küçük harf, '#' olmadan (örn. "anatomi", "vize-2026")
    display_tag     TEXT NOT NULL,
    color_rgba      INTEGER NOT NULL,
    PRIMARY KEY (doc_id, page_id, tag_normalized)
);
CREATE INDEX IF NOT EXISTS idx_tags_lookup ON document_tags(tag_normalized);

CREATE TABLE IF NOT EXISTS study_sessions (
    session_id      TEXT PRIMARY KEY,
    doc_id          TEXT,
    mode            TEXT NOT NULL,  -- 'pomodoro' | 'timer' | 'stopwatch' | 'fsrs' | 'feynman'
    elapsed_secs    INTEGER NOT NULL,
    completed_at_ms INTEGER NOT NULL
);
```

### (4) Adım Adım Algoritma, Sabitler & Uç Durumlar
1. **FSRS-5 Zamanlama Formülleri (`fsrs5.rs`):**
   - İlk değerlendirme (`New`): başlangıç kararlılığı $S_0(G) = w_{G-1}$ ($G \in \{1,2,3,4\}$), başlangıç zorluğu $D_0(G) = \text{clamp}(w_4 - e^{w_5 (G - 1)} + 1,\; 1.0,\; 10.0)$.
   - Sonraki tekrarlarda hatırlanabilirlik $R = \left(1 + \frac{19}{81} \cdot \frac{t}{S}\right)^{-0.5}$ hesaplanır; `Again` durumunda *lapse* artar ve unutma kararlılığı $S'_f = w_{11} D^{-w_{12}} ((S+1)^{w_{13}} - 1) e^{w_{14}(1-R)}$ uygulanır. `Hard`/`Good`/`Easy` durumunda kararlılık $S'_r = S \cdot \left(1 + e^{w_8} (11 - D) S^{-w_9} (e^{w_{10}(1-R)} - 1) \cdot h_p \cdot e_b\right)$ ile güncellenir ($h_p = w_{15}$ yalnızca `Hard`, $e_b = w_{16}$ yalnızca `Easy`).
   - Hedef aralık: $I(r, S) = \text{clamp}\!\left(\text{round}\!\left(\frac{S}{19/81} (r^{-2} - 1)\right),\; 1,\; \text{max\_interval\_days}\right)$ (burada $r = 0.90$ için $r^{-2} - 1 \approx 0.23457$, yani $I \approx S$).
   - **Kuyruk Önceliklendirme:** (1) Süresi dolmuş `Learning`/`Relearning` kartları, (2) Süresi dolmuş `Review` kartları (en düşük $R$ önce), (3) Günlük yeni kart bütçesi içindeki `New` kartlar.
2. **Anki `.apkg` Çift Yönlü Dönüştürücü (`anki.rs`):**
   - **İçe Aktarım:** ZIP güvenli doğrulanır (path-traversal/zip-bomb korumalı) -> `collection.anki21` (yoksa `collection.anki2`) geçici bellek SQLite veritabanına açılır -> `notes` tablosundaki `flds` (`\x1f` ayırıcılı) ayrıştırılır -> HTML içindeki `<img src="...">`, `[sound:...]`, `\(...\)`, `\[...\]`, `\ce{...}`, `[latex]...[/latex]`, `[$]...[/$]`, `[$$]...[/$$]` belirteçleri sırayla 10 `AnkiFieldContentType` parçasına ayrılır ve `media` JSON haritasından ilgili ikili varlıklar SHA-256 içerik-adresli `.lnote` parçalarına dönüştürülür.
   - **Dışa Aktarım:** InkForge bilgi kartları geçerli Anki SQLite şeması (`col`, `notes`, `cards`, `revlog`) + numaralı medya dosyaları (`0`, `1`, ...) + `media` JSON eşleme dosyasıyla geçerli `.apkg` ZIP arşivi olarak paketlenir (Anki Desktop/iOS/AnkiDroid tarafından doğrudan açılabilir!).
3. **6 Aşamalı Hibrit Ses + Metin Feynman Modu (`feynman.rs`):**

```mermaid
stateDiagram-v2
    [*] --> Intro
    Intro --> TopicSelection: "Başla (veya açık not başlığını ön-doldur)"
    TopicSelection --> StudyLevel: "Konu + isteğe bağlı not sayfa bağlamı"
    StudyLevel --> ModeSelection: "HighSchool / College / Master / Other"
    ModeSelection --> InteractiveLoop: "Explain veya Active Recall Test"
    state InteractiveLoop {
        [*] --> AwaitingUserInput
        AwaitingUserInput --> VoiceInput: "Mikrofon (T-038 ASR)"
        AwaitingUserInput --> TextOrInkInput: "Klavye veya El Yazısı (Sessiz Kütüphane Modu!)"
        VoiceInput --> Evaluating: "T-040 AI Rubrik Değerlendirmesi"
        TextOrInkInput --> Evaluating: "T-040 AI Rubrik Değerlendirmesi"
        Evaluating --> AwaitingUserInput: "Takip sorusu / basit benzetme"
    }
    InteractiveLoop --> SummaryReport: "Oturumu Bitir -> 0-100 Puan + Kavram Listesi"
    SummaryReport --> [*]: "Eksik kavramları tek tıkla FSRS Kartlarına ekle"
```

4. **Çapraz Belge Köprüleri, `LinkBreadcrumb` & Çakışmasız Yüzen Sayaç Hapı ([09_ui_ux_design_system.md](./09_ui_ux_design_system.md) §6):**
   - Hedef not veya sayfa silinmişse bağlantı çökmez; kullanıcıya *"Hedef sayfa silindi veya taşındı"* uyarısıyla bağlantıyı düzenleme/silme seçeneği sunar.
   - İç bağlantıya veya PDF içi köprüye tıklandığında mevcut görünüm konumu `LinkBreadcrumb` olarak `LinkBackStack`'e (maks. `20`) itilir; Dev A'nın sağ üst `PageIndicator` HUD bileşeni `peek()` değerini okuyarak `< 3/24 >` göstergesinin hemen yanında **`≥ 44×44pt`** dokunma hedefli 1 dokunuşluk `↩ Geri Dön` kapsülünü (`LinkReturnPillView`) gösterir (4 yönlü Split Screen ve `Reading in Duplicate` pencerelerinde her bölme kendi bağımsız `LinkBackStack` yığınına sahiptir!).
   - `StudyClockPillView`, yarı saydam Liquid Glass kapsül olarak tuval köşelerine sürüklenebilir; kenetleme mantığı Dev A'nın Yüzer/Sabit Kalem Kutusunun (`CustomPenCase`) ve `T-037` Yüzen Ses Kapsülünün aktif kenarlarını sorgulayarak otomatik güvenli ofset uygular (sıfır üst üste binme). Hapa dokunulduğunda tam ekran modal açmadan yerinde genişleyerek (`expand-on-tap`) `25/5/15` Pomodoro, `Timer` ve `Stopwatch` denetimlerini açar.
   - Dış URL bağlantılarında (`http://`, `https://`, özel şemalar) her zaman güvenlik onay diyaloğu gösterilir; `javascript:` / `file:` gibi tehlikeli şemalar kesin olarak engellenir.

### (5) TDD Test Planı & Kabul Kriterleri
- **Test Komutları:**
  - `cargo test -p ink-study`
  - `cargo clippy -p ink-study --all-targets -- -D warnings`
- **Zorunlu Test Senaryoları:**
  1. `fsrs5_matches_reference_stability_and_intervals`: Yeni karta sırasıyla `Good -> Good -> Hard -> Again -> Good` verildiğinde `stability`, `difficulty`, `lapses` ve `scheduled_days` değerlerinin FSRS-5 referans vektörleriyle `±0.01` toleransla örtüştüğünü ve `Mastered` geçişini doğrula.
  2. `anki_apkg_bidirectional_roundtrip_preserves_mathjax_chemistry_media`: MathJax (`\(E=mc^2\)`), Kimya (`\ce{H2O}`), LaTeX (`[$$]...[/$$]`), PNG görsel ve MP3 ses içeren `.apkg` paketinin `import_apkg -> export_apkg -> import_apkg` döngüsünde %100 kayıpsız korunduğunu doğrula.
  3. `feynman_six_stage_works_without_microphone_permission`: Yalnızca `FeynmanInputChannel::KeyboardText` ve `HandwrittenOcr` girdileriyle 6 aşamanın eksiksiz tamamlanıp `0..100` puanlı `FeynmanReport` ürettiğini doğrula.
  4. `hyperlink_survives_page_reorder_and_backstack_caps_at_20`: Sayfa sırası 5 kez değiştirildikten sonra `RegionAnchor(doc_id, page_id, relative_rect)` hedefinin doğru sayfaya çözümlendiğini, `25` atlama sonunda yığının `20` öğede sınırlı kaldığını ve `note_links` backlink sorgusunun kaynak sayfayı döndüğünü doğrula.
  5. `pomodoro_monotonic_clock_immune_to_wall_clock_jump`: Duvar saati 2 saat ileri/geri alındığında monotonik saat kullanan Pomodoro sayacının sapmadığını doğrula.
  6. `tags_turkish_normalization_and_multi_filter`: `#Vize2026`, `#vize2026` ve `#Anatomi` etiketlerinin normalize edilip AND/OR sorgusuyla `< 5 ms` döndüğünü doğrula.
- **Kabul Kriteri:** Tüm `cargo test -p ink-study` testleri Windows'ta %100 yeşil; FSRS-5 referans vektör uyumu `±0.01`; `.apkg` çift yönlü round-trip kayıpsız; Feynman sessiz/metin modunda %100 işlevsel.

### (6) Hata Tuzakları & Yapılmayacaklar
- **YAPMA:** Bilgi kartı zamanlamasını rastgele 4-havuz kuyruğuyla bırakma — bilimsel FSRS-5 hem çok daha yüksek hatırlama oranı sağlar hem de saf Rust'ta `< 250` satırdır.
- **YAPMA:** Feynman modunu yalnızca mikrofona kilitleme — sessiz kütüphane kullanımı için metin ve el yazısı girişi birinci sınıf vatandaş olmalıdır.
- **YAPMA:** İç bağlantılarda sayısal `pageIndex` saklayıp sayfa eklenince tüm dijital planlayıcı bağlantılarını kaydırma — daima sabit `page_id` (ULID) + `relative_rect` ve `LinkBreadcrumb` kullan.
- **YAPMA:** `StudyClockPillView` kapsülünü Yüzer/Sabit Kalem Kutusu veya Yüzen Ses Kapsülü üzerine çakışacak biçimde sabitleme ya da `< 44×44pt` dokunma hedefi bırakma.
- **YAPMA:** Dış bağlantılarda `javascript:`, `file:`, `tel:` gibi şemaları kullanıcı onayı olmadan çalıştırma.
