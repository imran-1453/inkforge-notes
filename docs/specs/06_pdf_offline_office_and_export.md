# Spec 06: Yüksek Performanslı PDF Motoru, %100 Çevrimdışı Office-to-PDF, Zengin Ekler/LaTeX/Tarayıcı ve OOM-Korumalı Bantlı Dışa Aktarım (`T-029`..`T-032`)

> **Sahip:** Dev B (Süleyman / `@Suleyman-k` — Core Data, Storage, Sync, PDF & Study Lead)
> **Kapsam:** `T-029`, `T-030`, `T-031`, `T-032`
> **Hedef Modüller:** `apple/InkForgeApp/PDF/`, `apple/InkForgeApp/OfficeConvert/`, `apple/InkForgeApp/Workspace/Attachments/`, `crates/ink-doc/src/export/`
> **Ortak Sözleşmeler:** [CONTRACTS.md](../CONTRACTS.md) · [00_MASTER_ARCHITECTURE.md](../00_MASTER_ARCHITECTURE.md) · [TASKBOARD.md](../TASKBOARD.md) · [05_document_format_storage_and_undo.md](./05_document_format_storage_and_undo.md)
> **Temiz Oda (Clean-Room) İlkesi:** %100 özgün mimari ve kaynak tasarım. Harici sunucu maliyeti/gizlilik sızıntısı yaratmayan çevrimdışı hatlar, 0 MB OpenCV şişkinliği ve OOM-korumalı sabit bellekli dışa aktarım boru hatları.

---

## Genel Mimari ve Boru Hattı Akışı

Bu belirtim, içe aktarılan PDF/Office/kamera belgelerinin `.lnote` (`T-024`) kapsayıcısına **tahribatsız (non-destructive)** biçimde alınmasını, dev taranmış ders kitaplarında iOS Jetsam OOM çökmelerinin önlenmesini, zengin metin / satır içi LaTeX / görsel kırpma eklerinin yönetimini ve 10 metrelik sonsuz beyaz tahtaların dahi sabit bellek (`< 8 MiB`) ile JPEG/PNG/Vector-PDF/OpenXML-PPTX olarak dışa aktarılmasını tanımlar.

```mermaid
flowchart LR
    subgraph Import["İçe Aktarım & Dönüştürme (T-030, T-031, T-032)"]
        OFFICE[".docx / .pptx / .doc / .ppt\n(%100 Çevrimdışı WKWebView + CSP)"]
        SCAN["VisionKit Belge Tarayıcı\n(0 MB OS API) + Subject Cutout"]
        HUB["ReceiveImportHub\n(max_concurrency=2, Zip-Slip koruması)"]
    end

    subgraph PdfCore["PDF Motoru & Zengin Ekler (T-029, T-031)"]
        SHRINK["PdfImageShrinker\n(Artımlı PDF XObject Küçültme)"]
        ADAPT["PdfEngineAdapter\n(iOS PDFKit / Gelecek Android PDFium)"]
        ATTACH["RichText (TextKit 2) +\nSingle-Pool KaTeX/MathLive"]
    end

    subgraph Storage["İçerik-Adresli .lnote (T-024)"]
        LNOTE["pdfs/<sha256>.pdf\n(Değiştirilmez + PdfPagePointer)"]
    end

    subgraph Export["OOM-Korumalı Dışa Aktarım (T-032)"]
        BAND["Rust Banded Streaming\nJPEG/PNG (256 KiB I/O Tamponu)"]
        VPDF["Vector PDF Exporter\n(Form XObject + Vektör Mürekkep + TOC)"]
        PPTX["Pure-Rust OpenXML\n.pptx Sentezleyicisi"]
    end

    OFFICE --> HUB
    SCAN --> HUB
    HUB --> SHRINK --> LNOTE
    LNOTE --> ADAPT
    ATTACH --> LNOTE
    LNOTE --> BAND
    LNOTE --> VPDF
    LNOTE --> PPTX
```

### Görev Haritası ve Bağımlılıklar

| Görev ID | Başlık | Modül / Crate | Ön Koşul | Bağlı Sonraki Görevler |
| :--- | :--- | :--- | :--- | :--- |
| **`T-029`** | Yüksek Performanslı PDF Motoru, `PdfImageShrinker` & Navigasyon | `apple/InkForgeApp/PDF/` | `T-024`, `T-027` | `T-030`, `T-032` |
| **`T-030`** | %100 Çevrimdışı Office-to-PDF Dönüştürücü (`WKWebView` + CSP) | `apple/InkForgeApp/OfficeConvert/` | `T-029` | `T-032` (`ReceiveImportHub`) |
| **`T-031`** | Zengin Metin, Satır İçi LaTeX Kartları & `VisionKit` Tarayıcı/Kırpıcı | `apple/InkForgeApp/Workspace/Attachments/`, `crates/ink-doc/` | `T-024`, `T-026`, `T-027` | `T-032`, `T-040`, `T-041` |
| **`T-032`** | OOM-Korumalı Bantlı Akış Dışa Aktarımı & İçe/Dışa Aktarım Merkezi | `crates/ink-doc/src/export/`, `apple/InkForgeApp/PDF/Export/` | `T-024`, `T-025`, `T-028`, `T-029`, `T-030`, `T-031` | `T-036`, `T-042` |

---

## `T-029`: Yüksek Performanslı PDF Motoru, `PdfImageShrinker` OOM Kalkanı & Navigasyon (`apple/InkForgeApp/PDF/`)

### 1. Görev Özeti & Kapsam

Üniversite ders kitapları ve taranmış akademik PDF'ler tek bir sayfada `100 MP` (400 MB açılmış RGBA!) gömülü tarama görseli içerebilir. Standart `PDFKit` + `PDFView` bunları doğrudan ekrana çizmeye kalktığında iOS Jetsam uygulamayı saniyeler içinde sonlandırır. **`T-029`**, iPadOS'ta `PDFKit`/`CGPDFDocument` üzerine oturan ancak Android `PDFium` (`T-018` eşleniği) ile tek satır UI değişikliği olmadan yer değiştirebilen temiz bir **`PdfEngineAdapter`** katmanı, **artımlı güncelleme tabanlı `PdfImageShrinker` OOM kalkanı**, iki aşamalı döşemeli (tiled) çizim ve tam PDF navigasyon ekosistemi kurar.

**Kapsam:**
- **`PdfEngineAdapter` Çapraz Platform Sözleşmesi:** Sayfa boyutu (`CropBox`/`MediaBox`/`Rotate`), karo rasterizasyonu, TOC/Outline ağacı, çok dörtgenli köprüler (`QuadPoints`), metin seçimi & satır hizalı vurgulama (*highlight snapping*), tam metin araması.
- **`PdfImageShrinker` + Artımlı Güncelleme Yamacısı (`PdfIncrementalPatcher`):** 300 MB'lık bir PDF'i baştan yazmak yerine yalnızca aşırı büyük `/Subtype /Image` XObject akışlarını küçültüp (JPEG `0.82` veya Gri tonlama `FlateDecode`) orijinal PDF sonuna artımlı güncelleme (`appendix` + yeni `xref` + `startxref`) ekler!
- **İki Aşamalı + Sıfır Solma Süreli (`fadeDuration = 0.0`) Karo Çizimi:** Kaydırmada anlık düşük çözünürlüklü önizleme (`0.5×`, `40 ms` debounce), durunca yüksek çözünürlüklü `CATiledLayer` + zayıf sahipli proxy delege (`WeakTileLayerProxy` — arka plan iş parçacığı `dealloc` çökmesini önler!).
- **Parola Korumalı PDF Akışı:** Kullanıcı parolası istemi, geçici bellek oturumu (parola asla `meta.sqlite` içine düz metin yazılmaz!).
- **Anahat (`PDFOutline`), Köprüler & Geri Dönüş Ekmek Kırıntısı (Breadcrumb):** Kalem modundayken araca geçmeden köprüye tıklama (`PdfLinkInkMode`: `off | singleTap | doubleTap`) ve dahili sayfa atlamasından sonra `"← Sayfa 12'ye dön"` geri dönüş hapı.
- **CJK / Unicode Yedek Yazı Tipi Koruması:** iOS üzerinde `CTFontManagerRegisterFontsForURL` (on-demand Noto CJK alt kümesi), gelecek Android `PDFium` bağdaştırıcısında `FPDF_SetSystemFontInfo` kancası.

### 2. Kesin Dosya & Modül Haritası

```text
apple/InkForgeApp/PDF/
├── PdfEngineAdapter.swift        # Platform-agnostik Swift protokolü (PDFKit / gelecek PDFium eşleniği)
├── ApplePdfKitAdapter.swift      # PDFKit + CGPDFDocument uygulaması + CJK font kaydı
├── PdfImageShrinker.swift        # PDF XRef / Object Stream tarayıcı + dev bitmap küçültücü
├── PdfIncrementalPatcher.swift   # Orijinal PDF baytlarını kopyalamadan artımlı XRef/appendix yazıcı
├── PdfTileLayerView.swift        # İki aşamalı düşük/yüksek kalite görünüm + fadeDuration=0 CATiledLayer
├── WeakTileLayerProxy.swift      # Zayıf sahipli CALayerDelegate (background thread UAF koruması)
├── PdfOutlineExtractor.swift     # Hiyerarşik PDFOutline -> PdfOutlineNode dönüştürücü
├── PdfLinkNavigator.swift        # Multi-quad link hit-test, PdfLinkInkMode & geri dönüş yığını
├── PdfTextSelectionBridge.swift  # PDFSelection -> karakter kutuları & metin vurgulayıcı kenetlenmesi
├── PdfPasswordSheet.swift        # Şifreli PDF parola giriş arayüzü
└── PdfMemoryBudget.swift         # task_info phys_footprint + min(avail*0.20, 400 MB) kapısı

apple/InkForgeTests/DevB/
└── PdfEngineTests.swift          # 100 MP shrink, artımlı PDF geçerlilik, parola, outline, link testleri
```

### 3. Tam Swift / Rust Veri Yapıları & API Sözleşmeleri

```swift
import CoreGraphics
import Foundation

public struct PdfPageGeometry: Sendable, Equatable {
    public let pageIndex: Int
    public let mediaBoxPt: CGRect
    public let cropBoxPt: CGRect          // Her zaman görünür alan olarak CropBox esas alınır!
    public let rotationDeg: Int           // {0, 90, 180, 270}
    public var displaySizePt: CGSize {
        rotationDeg % 180 == 90
            ? CGSize(width: cropBoxPt.height, height: cropBoxPt.width)
            : cropBoxPt.size
    }
}

public struct PdfOutlineNode: Sendable, Identifiable, Equatable {
    public let id: String
    public let title: String
    public let targetPageIndex: Int?      // nil => yalnızca grup başlığı
    public let children: [PdfOutlineNode]
}

public enum PdfLinkDestination: Sendable, Equatable {
    case internalPage(pageIndex: Int, pointPt: CGPoint?)
    case externalURL(URL)
}

public struct PdfLinkRegion: Sendable, Equatable {
    public let quadsPt: [CGRect]          // Çok satırlı bağlantılar için QuadPoints dörtgenleri
    public let destination: PdfLinkDestination
}

public enum PdfLinkInkMode: Int, Sendable, Codable {
    case off = 0
    case singleTap = 1
    case doubleTap = 2                    // Apple Pencil ile kalem modundan çıkmadan çift dokunuşla atla
}

public struct PdfTextHighlightSnap: Sendable, Equatable {
    public let selectedText: String
    public let lineRectsPt: [CGRect]      // Satır bazlı temiz vurgulayıcı dikdörtgenleri
}

public struct LinkReturnBreadcrumb: Sendable, Equatable {
    public let sourcePageId: String
    public let sourcePageNumber: Int
    public let sourceScrollOffset: CGPoint
    public let pushedAt: Date
}

public enum PdfEngineError: Error, Sendable, Equatable {
    case fileUnreadable
    case passwordRequired
    case wrongPassword
    case invalidPageIndex(Int)
    case lowMemoryRefusal(availableMB: Int)
    case corruptPdfStructure(String)
}

/// iPadOS PDFKit ve gelecekteki Android PDFium / Rust köprüsü için ortak arayüz
public protocol PdfEngineAdapter: Sendable {
    var pageCount: Int { get }
    var isLocked: Bool { get }
    func unlock(password: String) throws
    func geometry(at pageIndex: Int) throws -> PdfPageGeometry
    func renderTile(
        pageIndex: Int,
        cropRectPt: CGRect,
        scale: CGFloat,
        smartDarkInvert: Bool
    ) throws -> CGImage
    func extractOutlines() -> [PdfOutlineNode]
    func extractLinks(at pageIndex: Int) -> [PdfLinkRegion]
    func snapTextSelection(at pageIndex: Int, startPt: CGPoint, endPt: CGPoint) -> PdfTextHighlightSnap?
    func extractFullPageText(at pageIndex: Int) -> String
}

/// Dev gömülü PDF görsellerini OOM olmadan küçültme yapılandırması
public struct PdfImageShrinkConfig: Sendable {
    public var maxPixelArea: Int = 16_000_000   // 16 MP tavan (100 MP taramaları güvenle indirger)
    public var triggerPixelArea: Int = 4_000_000 // 4 MP üzerindeki görseller incelenir
    public var maxEdgePx: Int = 4096
    public var jpegQuality: CGFloat = 0.82
    public var maxIncrementalPatches: Int = 512
    public init() {}
}

public enum PdfShrinkRefusalReason: String, Sendable {
    case encryptedOrNoTrailer
    case lowMemory
    case notGenerationZero
    case pageTreeLoop
    case unsupportedColorSpaceOrMask
    case noOversizedImages
}

public struct PdfShrinkReport: Sendable {
    public let didPatch: Bool
    public let shrunkImageCount: Int
    public let originalBytes: Int
    public let outputBytes: Int
    public let refusalReason: PdfShrinkRefusalReason?
}
```

### 4. Adım Adım Algoritma, Sabitler & Uç Durumlar

**Sabitler:**
- `TILE_FADE_DURATION = 0.0` (`CATiledLayer.fadeDuration()` her zaman `0.0` döner — bulanık solma animasyonu yok!).
- `MAX_RENDER_EDGE_APPLE3 = 16_384`, `MAX_RENDER_EDGE_LEGACY = 8_192`, `MAX_RENDER_PIXELS = 100_000_000` (`100 MP`).
- `LOW_QUALITY_PREVIEW_SCALE = 0.5`, `HIGH_QUALITY_DEBOUNCE_MS = 40`.
- `LOW_MEMORY_THRESHOLD_MB = min(availableLimitMB * 0.20, 400.0)` (`task_info(TASK_VM_INFO)` `phys_footprint` üzerinden).
- `BREADCRUMB_TTL_SECONDS = 8.0`.

**`PdfImageShrinker` & Artımlı Güncelleme Algoritması:**
1. **Bellek Kapısı:** `PdfMemoryBudget.availableMB() < LOW_MEMORY_THRESHOLD_MB` ise hemen `didPatch = false, refusalReason = .lowMemory` ile güvenli geçiş (*passthrough*) yap.
2. **XRef & PDF 1.5 Object Stream Taraması:** Son `1024 B` içinde `startxref` bulunur; klasik XRef tablosu veya `/Type /XRef` akışı ayrıştırılır. Şifreli (`/Encrypt` var) veya `trailer` okunamıyorsa `refusalReason = .encryptedOrNoTrailer` dönülür.
3. **Büyük Görüntü Adaylarını Bulma:** `/Type /XObject /Subtype /Image` nesneleri taranır:
   - `generation != 0` olan nesneler atlanır.
   - `/ImageMask true`, `/SMask`, `/Mask`, `/SMaskInData` veya `/Indexed` paletli görseller **bozulmamak için dokunulmadan bırakılır**.
   - `width * height <= triggerPixelArea` (`4 MP`) ise atlanır.
   - `/Filter` ∈ `{/DCTDecode, /FlateDecode, /JPXDecode}` ve `/ColorSpace` ∈ `{/DeviceRGB, /CalRGB, /DeviceGray, /CalGray, /ICCBased}` ise küçültme adayına eklenir.
4. **Düşük Bellekli Yeniden Örnekleme:**
   - Hedef ölçek: `s = min(maxEdgePx / max(w, h), sqrt(maxPixelArea / (w * h)))`.
   - Görsel `CGImageSourceCreateThumbnailAtIndex` (veya `vImageScale_ARGB8888`) ile yeni `(w', h')` boyutuna indirilir.
   - RGB görseller `/BitsPerComponent 8 /Filter /DCTDecode` (`quality = 0.82`), tek kanallı gri taramalar `/DeviceGray /BitsPerComponent 8 /Filter /FlateDecode` olarak kodlanır.
   - Yalnızca `newStreamLen < oldStreamLen * 0.85` ise yama listesine eklenir (aksi halde orijinal korunur!).
5. **PDF Artımlı Güncelleme (`PdfIncrementalPatcher`):**
   - Orijinal PDF baytları hiç değiştirilmeden kopyalanır/eklenir; sonuna yalnızca yenilenen nesne gövdeleri (`<objNum> 0 obj ... endobj`), yeni XRef tablosu (`/Prev <oldStartXref>`) ve `%%EOF` yazılır.
   - Sonuç `CGPDFDocument` ile doğrulama açılışından (`smoke check`) geçirilir; başarısız olursa orijinal PDF baytlarına sessizce geri dönülür (`0` veri bozulması!).

**İki Aşamalı Karo Çizimi ve Zayıf Delege Koruması:**
- `PdfTileLayerView` altında `lowResImageView` (anlık `0.5×`) ve üstünde `CATiledLayer` bulunur.
- `CATiledLayer.delegate` asla doğrudan `self` (UIView) olarak atanmaz! `WeakTileLayerProxy(owner: self)` atanır: arka plan çizim iş parçacığı `draw(_ layer: CALayer, in ctx: CGContext)` çağırırken `guard let owner = weakOwner else { return }` denetimi yapar; sayfa hızlı kaydırmada serbest bırakıldıysa `UAF / EXC_BAD_ACCESS` çökmesi imkansızlaşır.
- `CGContextDrawPDFPage` çağrısı öncesinde mutlaka `CropBox` + `rotationDeg` afin dönüşümü (`page.getDrawingTransform(.cropBox, rect: bounds, rotate: 0, preserveAspectRatio: true)`) uygulanır.

**Köprü Etkileşimi & Geri Dönüş Ekmek Kırıntısı:**
- Kullanıcı bir dahili PDF bağlantısına tıkladığında (`internalPage(targetIdx)`), mevcut `(pageId, pageNumber, scrollOffset)` `LinkReturnBreadcrumb` yığınına itilir; hedef sayfaya atlanır ve ekran alt-ortasında 8 saniyelik `"← Sayfa N'ye dön"` hapı belirir.

### 5. TDD Test Planı & Kabul Kriterleri

**Çalıştırma Komutu (macOS CI / Xcode):**
```bash
xcodebuild test -scheme InkForgeApp -destination 'platform=iOS Simulator,name=iPad Pro 13-inch (M4)' -only-testing:InkForgeTests/PdfEngineTests
```

| Test Adı | Senaryo | Kabul Kriteri |
| :--- | :--- | :--- |
| `testShrink100MpImagePdfIncremental` | İçinde `10000×10000` (100 MP) gömülü raster görsel bulunan sentetik PDF | `didPatch == true`, çıktı görsel alanı `<= 16 MP`, dosya boyutu `>= %70` küçülür, `PDFDocument` + metin katmanı hatasız açılır, pik RSS `< 150 MB` |
| `testShrinkSkipsMaskedAndSmallImages` | `/SMask` şeffaflık maskeli görsel + `1000×1000` görsel içeren PDF | Hiçbir görsel bozulmaz (`shrunkImageCount == 0`, `didPatch == false`) |
| `testPasswordProtectedPdfFlow` | AES-256 kullanıcı parolalı PDF aç, yanlış parola ver, sonra doğru parola ver | İlk açılış `isLocked == true`, yanlış parola `wrongPassword`, doğru parola `pageCount > 0` |
| `testCropBoxAndRotatedPageGeometry` | `/Rotate 90` ve `/MediaBox != /CropBox` tanımlı test PDF'i | `displaySizePt` en/boy takaslı ve `CropBox` boyutlarına birebir eşit |
| `testOutlineAndMultiQuadLinkExtraction` | 3 seviyeli içindekiler + satır kırılımlı bağlantılı PDF | Tüm hiyerarşi eksiksiz çıkarılır; `quadsPt.count == 2` |
| `testTiledLayerFadeDurationZero` | `InkTiledLayer.fadeDuration()` | Kesin `== 0.0` |

### 6. Hata Tuzakları & Yapılmayacaklar

- **ASLA `CATiledLayer.delegate = self` yapma:** Arka plan çizim iş parçacığı ile ana iş parçacığı `deinit` yarışı üretimde en sık görülen PDF çökmesidir; mutlaka `WeakTileLayerProxy` kullan.
- **ASLA yüksek yakınlaştırmada (ör. `8×` zoom) tek seferde tam sayfa `CGImage` üretme:** Daima görünür `cropRectPt` karolarını çiz ve kenarı `16384 px` / alanı `100 MP` ile sınırla.
- **ASLA orijinal `pdfs/<sha256>.pdf` dosyasının üzerine mürekkep düzleştirme:** Mürekkep daima üst katmanda tahribatsız kalır.
- **ASLA şifreli PDF parolasını diske düz metin kaydetme.**

---

## `T-030`: %100 Çevrimdışı Office-to-PDF Dönüştürücü (`apple/InkForgeApp/OfficeConvert/`)

### 1. Görev Özeti & Kapsam

Freenotes `.docx`/`.pptx` dosyalarını dönüştürmek için kullanıcının özel belgelerini `25 MB` sınırıyla uzak sunucuya yükler (hem sunucu maliyeti hem gizlilik sızıntısı hem de çevrimdışı çalışmama sorunu!). **`T-030`**, bu sorunu kökten çözen **%100 çevrimdışı, sıfır sunucu maliyetli ve sıfır ağ erişimli** yerel Office-to-PDF dönüştürme hattını kurar:
- Modern **`.docx`** → Paket içi `jszip` + `docx-preview` (senkron sayfa bölmeli) + `WKWebView` → sayfa bazlı vektör PDF yakalama.
- Modern **`.pptx`** → Paket içi `pptx-preview` (720 px vektörel SVG slayt render) + `WKWebView` → slayt bazlı vektör PDF yakalama.
- Eski ikili **`.doc`** ve **`.ppt`** (OLE2) → WebKit'in yerleşik Office motoruna doğrudan yerel yükleme + DOM koordinat ölçümü + `UIPrintPageRenderer` (`UIGraphicsPDFRenderer`).
- **Katı Sıfır-Ağ Güvenliği:** `WKContentRuleList` ile tüm dış URL'ler engellenir + katı CSP (`default-src 'none'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src data: blob:; font-src data: 'self'; connect-src 'none';`) + yalnızca `inkforge-office://` özel şeması (`OfflineSchemeHandler`) üzerinden yerel JS/dosya akışı!

### 2. Kesin Dosya & Modül Haritası

```text
apple/InkForgeApp/OfficeConvert/
├── OfficeFormat.swift            # OfficeFormat (.docx, .pptx, .doc, .ppt) & sihirli bayt doğrulaması
├── OfficeConverter.swift         # Ana orkestratör, zaman aşımı (60s), 1x WebProcess çökme yeniden denemesi
├── OfflineSchemeHandler.swift    # WKURLSchemeHandler ("inkforge-office://"): vendor JS + girdi ikili akışı
├── DocxWebConverter.swift        # .docx -> DOM sayfa kırılımı -> sayfa bazlı WKWebView.createPDF
├── PptxWebConverter.swift        # .pptx -> SVG slaytlar -> slayt bazlı WKWebView.createPDF
├── LegacyOleWebConverter.swift   # .doc / .ppt -> WebKit yerleşik OLE2 + DOM slayt/genişlik ölçümü
├── PrintPagePdfRenderer.swift    # UIPrintPageRenderer + UIGraphicsPDFRenderer vektör PDF üretici
└── Resources/OfficeBundle/       # Toplam <= 2.2 MB sıkıştırılmamış (~700 KB IPA içi!)
    ├── docx-shell.html           # Sıfır-ağ CSP + docx-preview köprüsü
    ├── pptx-shell.html           # Sıfır-ağ CSP + pptx-preview SVG köprüsü
    └── vendor/
        ├── jszip.min.js          # MIT — OOXML ZIP okuyucu
        ├── docx-preview.min.js   # MIT — senkron sayfa bölmeli DOCX render
        └── pptx-preview.umd.js   # MIT — SVG PPTX slayt render
```

### 3. Tam Swift & JS Köprü Sözleşmeleri

#### 3.1 Swift API Sözleşmesi

```swift
import Foundation
import CoreGraphics

public enum OfficeFormat: String, Sendable, CaseIterable {
    case docx, pptx, doc, ppt

    public static func detect(url: URL, headerBytes: Data) -> OfficeFormat? {
        let ext = url.pathExtension.lowercased()
        // PK\x03\x04 (ZIP/OOXML) vs D0 CF 11 E0 (OLE2) sihirli bayt doğrulaması
        let isZip = headerBytes.starts(with: [0x50, 0x4B, 0x03, 0x04])
        let isOle = headerBytes.starts(with: [0xD0, 0xCF, 0x11, 0xE0])
        switch ext {
        case "docx" where isZip: return .docx
        case "pptx" where isZip: return .pptx
        case "doc" where isOle: return .doc
        case "ppt" where isOle: return .ppt
        default: return nil
        }
    }
}

public struct OfficeConvertConfig: Sendable {
    public var maxInputBytes: Int64 = 100 * 1024 * 1024 // 100 MiB yerel sınır
    public var timeoutSeconds: TimeInterval = 60.0
    public var defaultPageSizePt: CGSize = CGSize(width: 595.28, height: 841.89) // ISO A4
    public var slideWidthPx: Int = 720
    public init() {}
}

public struct OfficeConvertProgress: Sendable {
    public enum Phase: Sendable { case preparing, renderingDom, capturingPages, assemblingPdf }
    public let phase: Phase
    public let currentPage: Int
    public let totalPages: Int
}

public struct OfficeConvertResult: Sendable {
    public let outputPdfURL: URL
    public let pageCount: Int
    public let elapsedMs: Int
    public let format: OfficeFormat
}

public enum OfficeConvertError: Error, Sendable, Equatable {
    case unsupportedOrCorruptFormat
    case fileTooLarge(bytes: Int64, maxBytes: Int64)
    case timeout
    case webProcessTerminated
    case jsBridgeFailed(String)
    case emptyDocument
    case cancelled
}

public protocol OfficeConverterProtocol: Sendable {
    func convert(
        inputURL: URL,
        outputPdfURL: URL,
        config: OfficeConvertConfig,
        onProgress: @escaping @Sendable (OfficeConvertProgress) -> Void
    ) async throws -> OfficeConvertResult
}
```

#### 3.2 Katı Sıfır-Ağ CSP & JS Köprü Sözleşmesi (`docx-shell.html` / `pptx-shell.html`)

```html
<!doctype html>
<html>
<head>
  <meta charset="utf-8" />
  <meta http-equiv="Content-Security-Policy"
        content="default-src 'none'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src data: blob:; font-src data: 'self'; connect-src 'self';" />
  <style>
    html, body { margin: 0; padding: 0; background: #ffffff; }
    /* Word 'At least' satır aralığı ve ince tablo kenarlığı düzeltmeleri */
    .docx p span { line-height: max(var(--docx-at-least, 1.15em), 1.15em); }
    table, tr, td { border-collapse: collapse; }
  </style>
  <script src="inkforge-office://vendor/jszip.min.js"></script>
  <script src="inkforge-office://vendor/docx-preview.min.js"></script>
</head>
<body>
  <div id="doc-root"></div>
  <script>
    // Swift tarafından callAsyncJavaScript ile çağrılır; dosya inkforge-office://payload/<token> üzerinden
    // sıfır Base64 şişirmesiyle ArrayBuffer olarak çekilir!
    window.__inkforgeRenderDocx = async function(token) {
      const resp = await fetch(`inkforge-office://payload/${token}`);
      const buf = await resp.arrayBuffer();
      const root = document.getElementById('doc-root');
      root.innerHTML = '';
      await docx.renderAsync(buf, root, null, {
        inWrapper: false,
        hideWrapperOnPrint: true,
        breakPages: true,
        experimental: true
      });
      const sections = Array.from(root.querySelectorAll('section.docx'));
      const nodes = sections.length > 0 ? sections : [root];
      return nodes.map(el => {
        const r = el.getBoundingClientRect();
        return { x: r.left + window.scrollX, y: r.top + window.scrollY, w: r.width, h: r.height };
      });
    };
  </script>
</body>
</html>
```

### 4. Adım Adım Algoritma, Sabitler & Uç Durumlar

**Sabitler:**
- `OFFICE_SCHEME = "inkforge-office"` (yalnızca bu şema + `data:`/`blob:` erişilebilir).
- `CONVERSION_TIMEOUT_SECONDS = 60.0`.
- `MAX_WEB_PROCESS_RETRIES = 1`.
- `MAX_OUTPUT_PAGES = 1_000` (sonsuz döngü/bozuk belge koruması).

**Çevrimdışı Dönüştürme Boru Hattı:**
1. **Güvenli `WKWebView` Kurulumu (`@MainActor`):**
   - `config.websiteDataStore = .nonPersistent()` (hiçbir belge artığı önbelleğe/diske yazılmaz!).
   - `WKContentRuleListStore` ile `url-filter: "^https?://"` blok kuralı derlenip eklenir (ek derinlemesine savunma: harici görsel/izleme pikseli içeren `.docx` dosyaları bile 1 bayt ağ trafiği çıkaramaz!).
   - `OfflineSchemeHandler` yalnızca `inkforge-office://shell/*`, `inkforge-office://vendor/*` ve tek-kullanımlık rastgele `UUID` belirteçli `inkforge-office://payload/<token>` isteklerine yanıt verir; diğer tüm URL'leri `NSURLErrorNoPermissionsToReadFile` ile reddeder.
   - `WKWebView` pencere dışına (`CGRect(x: 0, y: 0, width: 794, height: 1123)`, `isHidden = false`, alpha `0.01` offscreen host) yerleştirilir ki WebKit düzen motoru tam boyutlu layout üretsin.
2. **`.docx` ve `.pptx` Akışı:**
   - Girdi dosyası tek kullanımlık `token` ile `OfflineSchemeHandler`'a kaydedilir (`fetch` ile doğrudan ham `ArrayBuffer` okunur — Base64'ün %33 bellek şişirmesini ve JS string kopyalamasını tamamen önler!).
   - `callAsyncJavaScript("return await window.__inkforgeRenderDocx(token)", arguments: ["token": token])` çağrılır ve her sayfanın/slaydın `[{x, y, w, h}]` DOM dikdörtgen listesi döner.
   - `0..<rects.count` döngüsünde her sayfa için `WKPDFConfiguration.rect = rects[i]` ile `try await webView.pdf(configuration:)` çağrılır (vektörel metin %100 aranabilir ve keskin kalır!).
   - Yakalanan tek sayfalık PDF'ler `autoreleasepool` içinde `PDFDocument` nesnesinde birleştirilir ve atomik `.tmp -> rename` ile `outputPdfURL`'ye yazılır.
3. **Eski `.doc` / `.ppt` Akışı (`LegacyOleWebConverter`):**
   - `webView.loadFileURL(inputURL, allowingReadAccessTo: inputURL.deletingLastPathComponent())` ile WebKit'in yerleşik Office motoru devreye alınır.
   - `.ppt` için `div.slide` elemanlarının koordinatları JS ile toplanıp slayt bazlı yakalanır; `.doc` için `PrintPagePdfRenderer` (`UIPrintPageRenderer` + `webView.viewPrintFormatter()`) ile çok sayfalı A4 PDF'e yazdırılır.
4. **Hata, Zaman Aşımı ve Temizlik:**
   - `Task.withThrowingTaskGroup` ile `60 s` zaman aşımı yarıştırılır; iptal veya hata durumunda `webView.stopLoading()`, `schemeHandler.revoke(token)` ve `webView.loadHTMLString("", baseURL: nil)` çalıştırılarak WebContent süreci anında boşaltılır.
   - `webViewWebContentProcessDidTerminate` tetiklenirse en fazla **1 kez** temiz `WKWebView` ile yeniden denenir; yine çökerse `OfficeConvertError.webProcessTerminated` dönülür.

### 5. TDD Test Planı & Kabul Kriterleri

**Çalıştırma Komutu (macOS CI / Xcode):**
```bash
xcodebuild test -scheme InkForgeApp -destination 'platform=iOS Simulator,name=iPad Pro 13-inch (M4)' -only-testing:InkForgeTests/OfficeConvertTests
```

| Test Adı | Senaryo | Kabul Kriteri |
| :--- | :--- | :--- |
| `testZeroNetworkExternalImageBlocked` | İçinde `<img src="https://example.com/tracker.png">` barındıran `.docx` dönüştür | `OfflineSchemeHandler` + `WKContentRuleList` **0 harici ağ isteği** geçirir; dönüştürme başarıyla tamamlanır |
| `testDocxTurkishUtf8SearchablePdf` | Türkçe karakterli (`ğüşiöçİĞÜŞÖÇ`), tablolu, 3 sayfalık `.docx` dönüştür | Çıktı `PDFDocument.pageCount == 3`; `pdf.string` tüm Türkçe metni içerir (vektörel metin!) |
| `testPptxTenSlidesVectorSvg` | 10 slaytlık `.pptx` dönüştür | Çıktı `PDFDocument.pageCount == 10`, her slayt 16:9 oranında ve boş sayfa yok |
| `testCorruptAndDisguisedFileRejected` | `.docx` uzantılı düz metin dosyası ver | `OfficeConvertError.unsupportedOrCorruptFormat` (sihirli bayt koruması!) |
| `testBundleSizeUnderBudget` | `OfficeBundle/` dizin boyutu kontrolü | Sıkıştırılmamış `<= 2.5 MB`, ZIP/IPA sıkıştırılmış `<= 850 KB` |
| `testCancellationAndCleanup` | Dönüştürme ortasında `Task.cancel()` çağır | `< 500 ms` içinde `OfficeConvertError.cancelled` döner, `.tmp` artığı bırakmaz |

### 6. Hata Tuzakları & Yapılmayacaklar

- **ASLA `.docx`/`.pptx` dönüştürmesi için harici bulut API'si kullanma:** Tüm işlem %100 cihaz içi (offline) olmalıdır.
- **ASLA bundled HTML içinde CDN `<script src="https://cdn.jsdelivr.net/...">` bırakma:** CI statik taraması tüm `http://` / `https://` script kaynaklarını reddeder!
- **ASLA varsayılan kalıcı `WKWebsiteDataStore.default()` kullanma:** Kullanıcı belgelerinin disk önbelleğine sızmasına yol açar; daima `.nonPersistent()` kullan.
- **ASLA 50 MB'lık bir `.pptx` dosyasını `evaluateJavaScript("render('\(hugeBase64)')")` içine satır içi gömme:** JS ayrıştırıcısını OOM ile çökertir; `inkforge-office://payload/<token>` akışını kullan.

---

## `T-031`: Zengin Metin Kutusu, Satır İçi LaTeX Matematik Kartları & `VisionKit` Belge Tarayıcı / Görsel Kırpıcı

### 1. Görev Özeti & Kapsam

Freenotes'un STEM (matematik/fizik/mühendislik) öğrencilerindeki en büyük eksikliği satır içi LaTeX matematik kartı olmaması, en büyük teknik borcu ise yalnızca belge taramak için **`19.32 MB` tam OpenCV** (`libopencv_java4.so`) paketlemesidir. **`T-031`**, her iki sorunu da sıfır gereksiz ikili ağırlıkla çözer:
1. **Yerel Zengin Metin Kutusu (`TextKit 2` + CommonMark Markdown + Kullanıcı Fontları):** `H1`–`H4`, `B/I/U/S`, madde/tire (`-`)/numara listeleri, hizalama, girinti, metin rengi/vurgulama, kayıtlı favori stiller, iOS Scribble aç/kapa ve `com.apple.developer.user-fonts` desteği.
2. **Satır İçi LaTeX Matematik Kartı (`Single-WebView LatexRendererPool` + `KaTeX`/`MathLive`):** Dokunarak LaTeX düzenleme (görsel matematik klavyesi veya ham TeX), onaylandığında `SHA-256(latex + color + size)` anahtarıyla önbelleklenmiş keskin vektör SVG / 3× PNG olarak tuvale gömme — sayfada 50 denklem varken **0 aktif `WKWebView`** tüketir!
3. **`VisionKit` Belge Tarayıcı (`VNDocumentCameraViewController` — 0 MB OS API):** Perspektif düzeltmeli, çok sayfalı kamera taramasını doğrudan `.lnote` sayfalarına veya görsel eklerine aktarır (19.3 MB OpenCV'yi tamamen eler!).
4. **Vision Ön Plan Nesne/Çıkartma Kesici (`VNGenerateForegroundInstanceMaskRequest`) & Dikdörtgen/Serbest El (`Freehand`) Görsel Kırpıcı:** Tek dokunuşla fotoğrafın arka planını kaldırıp çıkartmaya çevirme ("Tamamı" vs "Kesilmiş Nesne") + serbest el kapalı poligon kırpıcı + kayıpsız WebP çıkartma kaydetme (`<= 1024×1024 px`).

### 2. Kesin Dosya & Modül Haritası

```text
crates/ink-doc/src/
└── attachments.rs                # AttachmentRecord, RichTextPayload, LatexMathPayload, ImagePayload, HyperlinkPayload

apple/InkForgeApp/Workspace/Attachments/
├── RichTextAttachmentView.swift  # TextKit 2 (NSTextLayoutManager) + Scribble anahtarı + otomatik boyutlandırma
├── RichTextToolbar.swift         # Tek satırlı biçimlendirme çubuğu (H1-H4, B/I/U/S, -, •, 1., Font, Renk)
├── MarkdownBridge.swift          # CommonMark Markdown <-> NSAttributedString <-> RichTextPayload
├── LatexMathCardView.swift       # Tıklanabilir satır içi/blok LaTeX kartı (idle: CGImage/SVG; edit: MathLive)
├── LatexRendererPool.swift       # Tekil paylaşımlı offscreen WKWebView + KaTeX offline havuzu (sıfır ağ CSP!)
├── DocumentScannerCoordinator.swift # VNDocumentCameraViewController sarmalayıcısı (0 MB OS tarayıcı)
├── SubjectCutoutService.swift    # Vision VNGenerateForegroundInstanceMaskRequest (iOS 17+) arka plan kesici
├── ImageCropperView.swift        # Dikdörtgen + Serbest El (Freehand CGPath eoFill) kırpıcı UI
└── StickerSaver.swift            # WebP kayıpsız çıkartma dönüştürücü + boyut koruması (<= 1024 px, <= 2 MiB)

crates/ink-doc/tests/
└── attachment_tests.rs           # Attachment serde round-trip + sınır doğrulama testleri
```

### 3. Tam Rust / Swift Veri Yapıları & API Sözleşmeleri

#### 3.1 Rust Kanonik Ek Veri Modeli (`crates/ink-doc/src/attachments.rs`)

```rust
use serde::{Deserialize, Serialize};
use crate::Sha256Hex;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentRecord {
    pub id: String,               // ULID
    pub z_placement: AttachmentZPlacement, // Mürekkebin altında (Fotoğraf) veya üstünde (Metin/LaTeX)
    pub bounds_pt: [f32; 4],      // [x, y, width, height] sayfa koordinatları
    pub rotation_deg: f32,
    pub locked: bool,
    pub payload: AttachmentPayload,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AttachmentZPlacement {
    BelowInk, // Fotoğraf, taranmış sayfa parçası — kullanıcı üzerine mürekkeple çizebilir!
    AboveInk, // Zengin metin kutusu, LaTeX kartı, çıkartma, etkileşimli bağlantı
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AttachmentPayload {
    RichText(RichTextPayload),
    LatexMath(LatexMathPayload),
    Image(ImagePayload),
    Sticker(StickerPayload),
    Hyperlink(HyperlinkPayload),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RichTextPayload {
    pub markdown: String,                  // Platformlar arası (iOS/Android/Web) temiz kanonik metin
    pub spans: Vec<TextStyleSpan>,         // Zengin renk, font, vurgu, hizalama aralıkları
    pub default_font_family: String,       // Örn: "SF Pro" veya kullanıcı fontu
    pub default_font_size_pt: f32,         // [8.0..144.0]
    pub default_color_rgba: u32,
    pub auto_fit_font_on_resize: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TextStyleSpan {
    pub utf16_start: u32,
    pub utf16_len: u32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub heading_level: u8,                 // 0: normal, 1..4: H1..H4
    pub list_style: u8,                    // 0: yok, 1: bullet (•), 2: dash (-), 3: numbered (1.)
    pub color_rgba: Option<u32>,
    pub highlight_rgba: Option<u32>,
    pub font_family: Option<String>,
    pub font_size_pt: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LatexMathPayload {
    pub latex_source: String,              // Örn: "\\int_0^{\\infty} e^{-x^2}\\,dx = \\frac{\\sqrt{\\pi}}{2}"
    pub display_mode: LatexDisplayMode,    // Inline vs DisplayBlock
    pub font_size_pt: f32,
    pub color_rgba: u32,
    pub background_rgba: u32,              // Varsayılan şeffaf (0x00000000)
    pub cached_svg_chunk: Option<Sha256Hex>, // chunks/<sha256>.zst (hızlı yeniden açılış için)
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum LatexDisplayMode { Inline, DisplayBlock }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImagePayload {
    pub image_chunk: Sha256Hex,            // Kırpılmış/işlenmiş nihai görsel (WebP/JPEG)
    pub original_chunk: Option<Sha256Hex>, // Tahribatsız yeniden kırpma için opsiyonel ham kaynak
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub crop_polygon_norm: Option<Vec<[f32; 2]>>, // [0..1] normalize serbest el kırpma maskesi
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StickerPayload {
    pub sticker_id: String,
    pub image_chunk: Sha256Hex,            // Kayıpsız WebP (<= 1024x1024 px)
    pub is_user_cutout: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HyperlinkPayload {
    pub label: String,
    pub target: HyperlinkTarget,
    pub style: u8,                         // 0: transparent, 1: outline, 2: pill, 3: image
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum HyperlinkTarget {
    InternalPage { doc_id: String, page_id: String, rel_rect: Option<[f32; 4]> },
    ExternalUrl { url: String },
}
```

#### 3.2 Swift `LatexRendererPool` & `ImageCropper` Sözleşmesi

```swift
import CoreGraphics
import Foundation

public struct LatexRenderRequest: Hashable, Sendable {
    public let latexSource: String
    public let displayMode: Bool
    public let fontSizePt: CGFloat
    public let colorRGBA: UInt32
}

public struct LatexRenderOutput: Sendable {
    public let svgData: Data               // Vektör PDF dışa aktarımı ve sonsuz yakınlaştırma için
    public let rasterImage: CGImage        // Tuvalde 0-WebView 120 Hz çizim için 3x Retina PNG/CGImage
    public let intrinsicSizePt: CGSize
}

public enum LatexRenderError: Error, Sendable {
    case syntaxError(message: String, position: Int?)
    case timeout
    case poolUnavailable
}

/// Uygulama genelinde YALNIZCA 1 adet offscreen WKWebView tutan aktör!
public actor LatexRendererPool {
    public static let shared = LatexRendererPool()
    public func render(_ req: LatexRenderRequest) async throws -> LatexRenderOutput { fatalError("Spec") }
}

public enum ImageCropMode: Sendable {
    case rectangle(normalizedRect: CGRect)
    case freehandPolygon(normalizedPoints: [CGPoint])
    case foregroundSubjectCutout           // iOS 17+ VNGenerateForegroundInstanceMaskRequest
}

public struct StickerSavePolicy: Sendable {
    public static let maxEdgePx: Int = 1024
    public static let maxBytes: Int = 2 * 1024 * 1024 // 2 MiB
    public static let maxInputImageEdgePx: Int = 4096 // Kırpıcı OOM tavanı
}
```

### 4. Adım Adım Algoritma, Sabitler & Uç Durumlar

1. **Tek-WebView `LatexRendererPool` Mimarisi:**
   - Sayfada 50 farklı LaTeX denklemi olsa bile tuvalde **sıfır canlı `WKWebView`** barındırılır; her kart kendi önbelleklenmiş `CGImage`/SVG katmanını çizer (`120 Hz` kaydırmada `0 ms` maliyet).
   - Kullanıcı yeni denklem yazdığında veya düzenlediğinde istek `LatexRendererPool.shared.render(req)` kuyruğuna girer.
   - Önbellek anahtarı: `SHA-256(latexSource | displayMode | fontSizePt | colorRGBA)`. Önbellekte varsa `< 0.5 ms` sürede döner.
   - Yoksa tekil offscreen `WKWebView` (sıfır ağ CSP + paketli `katex.min.js` + `katex.min.css` + WOFF2 fontlar) `katex.renderToString(src, { throwOnError: true, output: "htmlAndMathml" })` çalıştırır, kesin `getBoundingClientRect()` ölçer ve `3×` ölçekte `CGImage` + PDF vektör anlık görüntüsü üretir.
   - Geçersiz TeX (ör. `\frac{1}{`) kullanıcıya kırmızı satır içi sözdizimi uyarısı olarak döner (`LatexRenderError.syntaxError`), asla çökmez.
2. **`TextKit 2` Zengin Metin & Markdown Köprüsü:**
   - `UITextView(usingTextLayoutManager: true)` kullanılır; iOS Scribble kapatma tercihi aktifse `UIScribbleInteraction(delegate:)` üzerinden `scribbleInteraction(_:shouldBeginAt:) -> false` döndürülür.
   - AI sohbetinden (`T-040`) veya dış kaynaktan yapıştırılan CommonMark Markdown (`# Başlık`, `**kalın**`, `- liste`, `` `kod` ``), `MarkdownBridge` ile kayıpsız `RichTextPayload` (`markdown` + `spans`) haline çevrilir.
3. **`VisionKit` Belge Tarayıcı (`0 MB` İkili Maliyet):**
   - `VNDocumentCameraViewController.isSupported` denetlenir (desteklemeyen cihazda/Simülatörde zarif uyarı gösterilir).
   - Taranan her sayfa EXIF yönü normalize edilir, en uzun kenarı `<= 3508 px` (`A4 @ 300 DPI`) olarak kelepçelenir, JPEG (`0.88`) sıkıştırılıp `chunks/<sha256>.zst` altına yazılır ve tek bir `AddPage` Undo işlemi (`T-026`) ile belgeye eklenir.
4. **Vision Ön Plan Kesici & Serbest El Kırpıcı:**
   - **Ön Plan Kesici (`SubjectCutoutService`):** `VNImageRequestHandler(cgImage:)` üzerinde `VNGenerateForegroundInstanceMaskRequest` çalıştırılır → `result.generateScaledMaskForImage(forInstances: result.allInstances, from: handler)` → `CIFilter.blendWithMask()` ile şeffaf arka planlı çıktı üretilir → alfa kanalı `> 8` olan en dar sınırlayıcı kutuya (*tight alpha bounding box*) kırpılır!
   - **Serbest El Kırpıcı (`ImageCropperView`):** Kullanıcının çizdiği kapalı poligon `[0..1]` normalize edilir, görüntü `maxInputImageEdgePx = 4096` altına ölçeklenir, `CGContext` üzerinde `addLines(between:)` + `closePath()` + `clip(using: .evenOdd)` ile şeffaf maskeli yeni `RGBA8888` görsel üretilir ve dar sınırlayıcı kutusuna kırpılır.
   - **Çıkartma Kaydetme (`StickerSaver`):** Boyut `1024×1024 px` içine sığdırılır ve kayıpsız WebP (`<= 2 MiB`) olarak kaydedilir; `2 MiB` aşılırsa `quality = 0.90` kayıplı WebP'ye otomatik düşülür.

### 5. TDD Test Planı & Kabul Kriterleri

**Çalıştırma Komutu:**
```powershell
cargo test -p ink-doc --test attachment_tests
```

| Test Adı | Senaryo | Kabul Kriteri |
| :--- | :--- | :--- |
| `test_attachment_all_5_variants_roundtrip` | `RichText`, `LatexMath`, `Image`, `Sticker`, `Hyperlink` JSON + Zstd chunk round-trip | Tüm alanlar bit-birebir eşit; `z_placement` korunur |
| `test_markdown_richtext_turkish_roundtrip` (XCTest) | H1-H4, kalın/italik, `-` / `•` / `1.` listeleri + Türkçe karakterler | `Markdown -> RichTextPayload -> NSAttributedString -> Markdown` anlamsal olarak %100 korunur |
| `test_latex_pool_50_equations_single_webview` (XCTest) | 50 farklı matematik denklemini sırayla `LatexRendererPool`'a gönder | Toplam süre `< 1.5 s`, bellek içi `WKWebView` sayısı `== 1`, hatalı LaTeX `syntaxError` döner |
| `test_freehand_polygon_crop_alpha_and_bbox` (XCTest) | `1000×1000` kırmızı karede merkez `400×400` elmas poligonu kırp | Çıktı boyutu `400×400 ± 2 px`, köşe pikselleri `alpha == 0`, merkez `alpha == 255` |
| `test_oversized_12k_image_clamped_no_oom` (XCTest) | `12000×12000` görseli kırpıcıya/çıkartmaya ver | `<= 4096 px` (kırpıcı) / `<= 1024 px` (çıkartma) kelepçelenir, OOM oluşmaz |

### 6. Hata Tuzakları & Yapılmayacaklar

- **ASLA `OpenCV` (19.3 MB) veya özel C++ kenar algılayıcı ekleme:** iPadOS'ta yerleşik `VNDocumentCameraViewController` (0 MB) çok daha hızlı ve kalitelidir.
- **ASLA her LaTeX kartı için ayrı bir canlı `WKWebView` oluşturma:** 15 denklemli bir ders sayfasında iPad'i OOM ile öldürür; daima tekil `LatexRendererPool` + önbellekli görsel/SVG kullan.
- **ASLA kırpılan görselde orijinal alfa dışı boş kenarları bırakma:** Daima dar alfa sınırlayıcı kutusuna (*tight bbox*) kırp ki seçim kutusu nesneye tam otursun.

---

## `T-032`: OOM-Korumalı Bantlı Akış Dışa Aktarımı & Çok Biçimli İçe/Dışa Aktarım Merkezi (`crates/ink-doc/src/export/` + `apple/InkForgeApp/PDF/Export/`)

### 1. Görev Özeti & Kapsam

Sonsuz bir beyaz tahta (`4096 × 20000 px`, `RGBA8888`) tek bir bitmap olarak belleğe açılmaya kalkıldığında tek başına **327 MB bitişik RAM** ister ve iPad'de anında Jetsam OOM çökmesine yol açar. **`T-032`**, Freenotes'un `libjpegexport.so` bantlı akış dehasını saf **Rust** (çapraz platform: iOS + Windows + Android!) üzerine taşıyarak hem **Bantlı Akış JPEG/PNG**, hem **Vektör PDF**, hem **saf Rust OpenXML `.pptx`**, hem de **`.lnote` Arşiv Paylaşımı & `ReceiveImport` Merkezi** bileşenlerini tek çatıda birleştirir.

**Kapsam:**
1. **Rust Bantlı Akış JPEG & PNG Kodlayıcı (`crates/ink-doc/src/export/`):**
   - Sabit **`256 KiB` (`262,144 B`) G/Ç çıktı tamponu** (`BufWriter::with_capacity(262_144, tmp_file)`).
   - Sabit yükseklikli yatay raster bandı (`band_height_px = 256`, `width × 256 × 4 B` — 4K genişlikte bile yalnızca `4 MiB`!).
   - Tek geçişli baseline JPEG (`optimize_coding = false`, `progressive = false`, 4:2:0 alt örnekleme, `quality ∈ [85, 100]`, doğrudan `RGBA -> YCbCr` tarama satırı tüketimi — sıfır tam-görüntü alfa ayıklama kopyası!) + satır satır akışlı PNG kodlayıcı (`png` crate, şeffaf arka plan ve keskin diyagramlar için).
   - **$O(\text{width} \times \text{bandHeight})$ sabit bellek garantisi:** `10 metrelik` (`4096 × 40000 px`) sonsuz tuval dışa aktarılırken bile pik dışa aktarım tamponu `< 8 MiB` kalır!
2. **Vektör & Düzleştirilmiş PDF Dışa Aktarıcı (`VectorPdfExporter.swift`):**
   - **Standart (Vektör / Düzenlenebilir) PDF:** Orijinal `pdfs/<sha256>.pdf` sayfalarını vektör olarak gömer, üzerine mürekkep vuruşlarını vektör Bézier/poligon yolu olarak çizer, seçilebilir zengin metin + LaTeX vektörleri + tıklanabilir iç/dış köprüler (`PDFAnnotation` Link) + yer imleri + hiyerarşik `PDFOutline` (TOC) ekler!
   - **Görüntü (Düzleştirilmiş / Arşiv) PDF:** Bantlı yüksek çözünürlüklü JPEG sayfalarını tek PDF'e gömer.
   - Kullanıcı anahtarları: `include_background`, `include_annotations`, `include_hyperlinks`, `include_masking_tape`, `smart_dark_mode`.
   - **PDF Dışa Aktarım Çökme Bekçisi (`ExportCrashSentinel`):** İşlem başında `pdf-export-in-progress.json` yazar, bitişte siler; OS çizim sırasında uygulamayı sonlandırırsa bir sonraki açılışta sorunlu sayfa kullanıcıya raporlanır.
3. **Saf Rust OpenXML `.pptx` Slayt Dışa Aktarıcısı (`crates/ink-doc/src/export/pptx_writer.rs`):**
   - Harici sunucu veya ağır SDK olmadan geçerli Microsoft PowerPoint `.pptx` (OOXML ZIP) paketini doğrudan sayfa sayfa akışla sentezler (`[Content_Types].xml`, `docProps/{core,app}.xml`, `ppt/presentation.xml`, `slideMaster1.xml`, `slideLayout1.xml`, `theme1.xml`, `ppt/media/slideN.jpg`, `ppt/slides/slideN.xml` + `_rels`).
4. **`.lnote` Paylaşım Zarfı (Kanonik UTI: `com.inkforge.lnote`) & `ReceiveImportHub`:**
   - `.lnote` (`packageV2`, kanonik Apple UTI: `com.inkforge.lnote`) -> `.lnotezip` tek dosya paylaşımı (AirDrop / WhatsApp / Android; `com.inkforge.notes.lnote` varyantı KULLANILMAZ).
   - `ReceiveImportHub`: `.pdf`, görseller (`.jpg`/`.png`/`.heic`), Office (`.docx`/`.pptx`/`.doc`/`.ppt` → `T-030`), `.lnote`/`.lnotezip` alımı; eşzamanlı içe aktarım sınırı **`max_concurrent_imports = 2`**, boş disk alanı ön kontrolü, kilitli not dışa aktarımında kasa doğrulaması!

### 2. Kesin Dosya & Modül Haritası

```text
crates/ink-doc/src/export/
├── mod.rs                # Public ExportFacade & ExportError
├── options.rs            # ExportFormat, ExportQuality, PageRangeSpec, ExportOptions
├── band_buffer.rs        # RasterBandBuffer (strict bounds-checked copy_tile_rgba)
├── banded_jpeg.rs        # StreamingJpegWriter (256 KiB I/O buf, baseline 4:2:0, RGBA direct scanlines)
├── banded_png.rs         # StreamingPngWriter (256 KiB I/O buf, satır satır RGBA/RGB akış)
└── pptx_writer.rs        # Pure-Rust OpenXML .pptx akış sentezleyicisi (12,700 EMU/pt)

apple/InkForgeApp/PDF/Export/
├── ExportCoordinator.swift    # Tüm dışa aktarım akışlarının tek giriş noktası + iptal + kasa kapısı
├── VectorPdfExporter.swift    # autoreleasepool per-page vektör PDF + TOC + köprü + şablon çizici
├── ExportCrashSentinel.swift  # pdf-export-in-progress.json yaz/sil/kurtarma bildirimi
├── ExportOptionsSheet.swift   # 4 biçim kartı, sayfa aralığı, kalite (Standard/UltraHD) ve 5 içerik anahtarı
└── ReceiveImportHub.swift     # Share Sheet / Open-In / Files içe aktarım kuyruğu (concurrency=2)

crates/ink-doc/tests/
└── export_tests.rs            # 4096x20000 OOM stres testi, PNG şeffaflık, PPTX XML doğrulama, abort temizliği
```

### 3. Tam Rust / Swift Veri Yapıları & API Sözleşmeleri

#### 3.1 Rust Bantlı Dışa Aktarım & `.pptx` Sözleşmesi (`crates/ink-doc/src/export/`)

```rust
use std::path::{Path, PathBuf};

pub const EXPORT_IO_BUFFER_BYTES: usize = 262_144; // 256 KiB gömülü çıktı tamponu
pub const DEFAULT_BAND_HEIGHT_PX: u32 = 256;
pub const MAX_JPEG_DIMENSION_PX: u32 = 65_535;     // JPEG SOF0 üst sınırı
pub const MIN_EXPORT_JPEG_QUALITY: u8 = 85;
pub const MAX_EXPORT_JPEG_QUALITY: u8 = 100;
pub const PPTX_EMU_PER_PT: u64 = 12_700;           // 1 inch = 72 pt = 914,400 EMU
pub const MAX_CONCURRENT_IMPORTS: usize = 2;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ExportFormat {
    VectorPdf,
    FlattenedPdf,
    BandedJpeg,
    BandedPng,
    Pptx,
    LnoteArchive,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ExportQuality {
    Standard, // 150 DPI, JPEG quality 90
    UltraHd,  // 300 DPI, JPEG quality 96
}

impl ExportQuality {
    pub fn dpi(self) -> f32 { match self { Self::Standard => 150.0, Self::UltraHd => 300.0 } }
    pub fn jpeg_quality(self) -> u8 { match self { Self::Standard => 90, Self::UltraHd => 96 } }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PageRangeSpec {
    All,
    Current(String), // PageId
    Indices(Vec<usize>),
    RangeInclusive { start: usize, end: usize },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExportOptions {
    pub format: ExportFormat,
    pub quality: ExportQuality,
    pub page_range: PageRangeSpec,
    pub include_background: bool,
    pub include_annotations: bool,
    pub include_hyperlinks: bool,
    pub include_masking_tape: bool,
    pub smart_dark_mode: bool,
}

/// Sabit boyutlu yatay RGBA8888 bant tamponu — O(width * band_height) bellek garantisi!
pub struct RasterBandBuffer {
    width_px: u32,
    band_height_px: u32,
    rgba: Vec<u8>,
}

impl RasterBandBuffer {
    pub fn new(width_px: u32, band_height_px: u32) -> Result<Self, ExportError>;
    pub fn clear_rgba(&mut self, fill: [u8; 4]);
    /// Sıkı sınır kontrollü satır-satır karo kopyalama (tile -> band)
    pub fn copy_tile_rgba(
        &mut self,
        tile_rgba: &[u8],
        tile_width_px: u32,
        tile_height_px: u32,
        tile_stride_bytes: usize,
        dst_x: u32,
        dst_y: u32,
        src_x: u32,
        src_y: u32,
        copy_width_px: u32,
        copy_height_px: u32,
    ) -> Result<(), ExportError>;
    pub fn row_slice(&self, row: u32) -> &[u8];
    pub fn as_bytes(&self) -> &[u8];
    pub fn byte_len(&self) -> usize { self.rgba.len() }
}

/// Hem JPEG hem PNG bantlı yazıcıların ortak atomik akış arayüzü
pub trait StreamingImageWriter {
    fn write_band_rows(&mut self, band: &RasterBandBuffer, valid_rows: u32) -> Result<(), ExportError>;
    /// Akışı tamamlar, 256 KiB tamponu boşaltır, fsync + atomik rename ile nihai dosyayı yayınlar
    fn finish(self: Box<Self>) -> Result<PathBuf, ExportError>;
    /// İptal/hata durumunda yarım kalan .tmp dosyasını derhal siler (0 artık dosya!)
    fn abort(self: Box<Self>);
}

pub struct PptxSlideSpec {
    pub width_pt: f32,
    pub height_pt: f32,
    pub image_jpeg_bytes: Vec<u8>, // Sayfa başına akışla yazılır ve hemen serbest bırakılır
}

pub struct PptxStreamWriter { /* ZIP + 256 KiB BufWriter + atomik .tmp */ }
impl PptxStreamWriter {
    pub fn create(output_path: &Path, title: &str, slide_width_pt: f32, slide_height_pt: f32) -> Result<Self, ExportError>;
    pub fn append_slide(&mut self, slide: PptxSlideSpec) -> Result<u32, ExportError>;
    pub fn finish(self) -> Result<PathBuf, ExportError>;
    pub fn abort(self);
}

#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    #[error("invalid dimensions: {width}x{height} (must be 1..=65535)")]
    InvalidDimensions { width: u32, height: u32 },
    #[error("invalid JPEG quality {0} (must be 85..=100)")]
    InvalidQuality(u8),
    #[error("invalid tile copy bounds: {0}")]
    InvalidTileBounds(&'static str),
    #[error("row count overflow: written={written} + added={added} > height={height}")]
    RowOverflow { written: u32, added: u32, height: u32 },
    #[error("incomplete image: written={written} < expected_height={expected}")]
    IncompleteImage { written: u32, expected: u32 },
    #[error("encoder error: {0}")]
    Encoder(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
```

#### 3.2 Swift `ExportCrashSentinel` & `ReceiveImportHub` Sözleşmesi

```swift
public struct ExportCrashMarker: Codable, Sendable {
    public let docId: String
    public let docTitle: String
    public let currentPageIndex: Int
    public let totalPages: Int
    public let startedAtMs: Int64
}

public enum ImportPayloadKind: Sendable {
    case pdf(URL)
    case images([URL])
    case office(URL, OfficeFormat)     // T-030 çevrimdışı dönüştürücüye yönlenir
    case lnotePackage(URL)
    case lnoteZip(URL)
}
```

### 4. Adım Adım Algoritma, Sabitler & Uç Durumlar

**1. Bantlı Akış JPEG/PNG Döngüsü (Sabit Bellekli Sonsuz Tuval):**
1. Hedef boyutlar doğrulanır (`1 <= width, height <= 65_535`, JPEG için `85 <= quality <= 100`).
2. `output_path` ile aynı klasörde `.export_<ulid>.tmp` dosyası açılır ve **`256 KiB` (`262,144 B`)** `BufWriter` bağlanır.
3. Tek bir `RasterBandBuffer::new(width, min(256, height))` ayrılır (`4096 × 256 × 4 = 4 MiB` sabit).
4. `for band_y in (0..height).step_by(band_height)`:
   - `rows_in_band = min(band_height, height - band_y)`.
   - Bant arka plan rengiyle temizlenir (`clear_rgba`).
   - Bu yatay bantla kesişen tüm Metal/PDF/vuruş karoları (`tile`) sırayla rasterize edilip `copy_tile_rgba` ile banda kopyalanır (sıkı sınır kontrolü: `dst_x + copy_w <= band_w`, `dst_y + copy_h <= band_h`, `src_x + copy_w <= tile_w`, `src_y + copy_h <= tile_h`).
   - `writer.write_band_rows(&band, rows_in_band)` çağrılır:
     - **JPEG yolunda:** `RGBA -> YCbCr` 4:2:0 tarama satırı blokları `8` veya `16` satırlık MCU grupları halinde tek geçişte kodlanıp `256 KiB` tampona yazılır (`optimize_coding = false`, `progressive = false` → tüm görüntünün DCT katsayıları bellekte tutulmaz!).
     - **PNG yolunda:** `png::StreamWriter` her satırı artımlı Deflate akışıyla `256 KiB` tampona basar.
   - Kullanıcı iptal ettiyse `writer.abort()` çağrılır → `.tmp` dosyası anında silinir.
5. `written_rows == height` teyit edilip `writer.finish()` çağrılır → tampon boşaltılır, `fsync` yapılır ve `.tmp -> output_path` atomik yeniden adlandırılır.

**2. Vektör PDF Dışa Aktarımı (`VectorPdfExporter.swift`):**
1. `ExportCrashSentinel.markStart(docId, docTitle, totalPages)` diske `pdf-export-in-progress.json` yazar.
2. `CGContext(tempPdfURL, mediaBox: nil, auxiliaryInfo: pdfMetadata)` açılır.
3. Seçilen her sayfa için **`autoreleasepool { ... }`** içinde:
   - `ExportCrashSentinel.updatePage(index)` güncellenir.
   - `beginPDFPage(pageBoxDict)` başlatılır.
   - `include_background == true` ise: ya `pdfs/<pdf_hash>.pdf` kaynak sayfası vektörel `CGContextDrawPDFPage` ile çizilir ya da `T-028` `generate_template_primitives` vektör çizgileri/noktaları doğrudan `CGContext` yolları olarak basılır!
   - `BelowInk` ekleri (görseller) çizilir.
   - `include_annotations == true` ise: görünür tüm katmanlardaki vuruşlar (`T-025`) vektör `CGPath` konturları / damga katmanı olarak (fosforlu kalemler `.multiply` harmanlama ile metnin altında!) çizilir.
   - `AboveInk` ekleri: zengin metinler vektör `CoreText` glifleri olarak (aranabilir!), LaTeX kartları SVG/vektör olarak, `include_masking_tape == true` ise çalışma bantları çizilir.
   - `include_hyperlinks == true` ise: dahili sayfa hedefleri (`CGPDFContextAddDestinationAtPoint` + `CGPDFContextSetDestinationForRect`) ve dış URL'ler (`CGPDFContextSetURLForRect`) gömülür.
   - `endPDFPage()` kapatılır (geçici tüm CoreGraphics nesneleri `autoreleasepool` sonunda anında serbest bırakılır!).
4. `PDFDocument(url: tempPdfURL)` üzerine hiyerarşik `PDFOutline` (TOC) ağacı eklenir, atomik rename ile yayınlanır ve `ExportCrashSentinel.clear()` işaret dosyasını siler.

**3. Saf Rust OpenXML `.pptx` Sentezi (`pptx_writer.rs`):**
- Slayt boyutları EMU cinsine çevrilir: `cx = round(width_pt * 12700.0)`, `cy = round(height_pt * 12700.0)`.
- Her sayfa `append_slide` çağrısında `ppt/media/slide{N}.jpg` (STORE sıkıştırma — JPEG zaten sıkıştırılmış olduğundan 0 CPU kaybı!), `ppt/slides/slide{N}.xml` (`<p:pic><p:blipFill><a:blip r:embed="rId1"/>...`) ve `ppt/slides/_rels/slide{N}.xml.rels` doğrudan ZIP akışına yazılır.
- `finish()` aşamasında `[Content_Types].xml`, `_rels/.rels`, `docProps/core.xml` (`<dc:creator>InkForge Notes</dc:creator>`), `docProps/app.xml`, `ppt/presentation.xml`, `ppt/_rels/presentation.xml.rels`, `ppt/slideMasters/slideMaster1.xml`, `ppt/slideLayouts/slideLayout1.xml` ve `ppt/theme/theme1.xml` yazılır ve atomik olarak yayınlanır.

**4. `ReceiveImportHub` & Kilitli Not Koruması:**
- `ReceiveImportHub` en fazla **`2`** eşzamanlı içe aktarım görevini (`AsyncSemaphore(value: 2)`) yürütür; fazla dosyalar sıraya alınır (RAM ve disk I/O patlamasını önler).
- Kilitli (`is_locked == true`) bir not veya kilitli not içeren klasör dışa aktarılmak istendiğinde, `ExportCoordinator` önce `T-028` `VaultSession` kilidinin açılmasını zorunlu kılar.
- Paylaşılan dışa aktarım dosyaları yalnızca özel `Caches/Exports/` alt dizininden sunulur; hiçbir zaman genel dosya sistemi kökü paylaşılmaz.

### 5. TDD Test Planı & Kabul Kriterleri

**Çalıştırma Komutu:**
```powershell
cargo test -p ink-doc --test export_tests -- --nocapture
```

| Test Adı | Senaryo | Kabul Kriteri |
| :--- | :--- | :--- |
| `test_banded_jpeg_4096x20000_constant_memory` | `4096 × 20000 px` (327 MB ham RGBA!) sentetik sonsuz tuvali `band_height = 256` ile akışla JPEG'e yaz | `RasterBandBuffer` boyutu `== 4 MiB`, I/O tamponu `== 256 KiB` (toplam `< 8 MiB`); çıktı JPEG `SOF0` başlığı geçerli `4096 × 20000` döner |
| `test_banded_png_transparency_roundtrip` | `1024 × 2048 px` yarı saydam RGBA desenini `StreamingPngWriter` ile yaz ve geri oku | Çözülen pikseller girdiyle **%100 bit-birebir** eşit |
| `test_copy_tile_rgba_strict_bounds` | Taşan `dst_x + copy_w > band_w`, taşan `src_y + copy_h > tile_h` ve `0` boyutlu çağrılar | Tümü `Err(ExportError::InvalidTileBounds)` döner, sıfır panic |
| `test_abort_deletes_tmp_zero_orphans` | 5 bant yazdıktan sonra `abort()` çağır | Geçici `.tmp` dosyası diskte yok, nihai dosya oluşturulmamış |
| `test_pptx_ooxml_structure_and_xml_valid` | 5 slaytlı `.pptx` sentezle; ZIP'i aç ve tüm XML parçalarını `quick-xml` ile doğrula | `[Content_Types].xml`, `ppt/presentation.xml`, `slide1..5.xml`, `media/slide1..5.jpg` mevcut ve geçerli XML |
| `test_jpeg_quality_and_dimension_guards` | `quality = 50`, `width = 0`, `height = 70000` dene | `InvalidQuality(50)` ve `InvalidDimensions` hataları döner |
| `test_vector_pdf_and_crash_sentinel` (iOS XCTest) | 20 sayfalı notu Vector PDF dışa aktar + simüle çökme işaretçisi testi | Metin aranabilir, köprüler tıklanabilir, TOC mevcut; işaretçi açılışta doğru belge adını raporlar |

### 6. Hata Tuzakları & Yapılmayacaklar

- **ASLA sonsuz tuval dışa aktarımında tam boyutlu tek bir `CGImage` / `UIImage` / `Vec<u8>` ayırma:** `4096 × 20000 px` tuvalde anında Jetsam OOM tetikler; her zaman `RasterBandBuffer` (256 satır) akışı kullan.
- **ASLA çok sayfalı iOS PDF dışa aktarım döngüsünde `autoreleasepool` unutma:** 300 sayfalık dışa aktarımda geçici Objective-C/CoreGraphics nesneleri havuzda birikerek bellek tavanını deler.
- **ASLA doğrudan nihai hedef dosya adına yazma:** Yarıda kesilen/iptal edilen dışa aktarım bozuk dosya bırakır; daima `.tmp -> fsync -> rename` ve iptalde `abort()` kullan.
- **ASLA `ReceiveImportHub` içinde sınırsız paralel içe aktarım başlatma:** `MAX_CONCURRENT_IMPORTS = 2` sınırı çoklu büyük PDF/Office içe aktarımlarında OOM'u engeller.
- **ASLA `.pptx` içindeki JPEG slaytlarını Deflate ile yeniden sıkıştırma:** `CompressionMethod::Stored` kullan (zaten sıkıştırılmış JPEG'i Deflate etmek 0 bayt kazandırıp CPU'yu 5× yavaşlatır).
