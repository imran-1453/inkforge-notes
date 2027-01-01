import CoreGraphics
import Foundation
import os
import PDFKit

/// Thread-safe `PDFKit` / `CGPDFDocument` implementation of `PdfEngineAdapter`.
///
/// Concurrency safety: `PDFDocument` is not `Sendable` and is not thread-safe for concurrent
/// access, so it is confined inside `OSAllocatedUnfairLock<DocumentState>(uncheckedState:)` and
/// never escapes the lock. Safe to share one adapter instance across background queues.
///
/// Note on `smartDarkInvert`: OKLab smart dark paper inversion belongs to `T-016` (Metal shader
/// pass over rendered tiles); `renderTile` renders onto opaque white paper and treats
/// `smartDarkInvert` as unsupported (no-op) until `T-016` wires the GPU pass.
public final class ApplePdfKitAdapter: PdfEngineAdapter, Sendable {
    private struct DocumentState {
        let document: PDFDocument
    }

    private let url: URL
    private let budget: PdfMemoryBudget
    private let stateLock: OSAllocatedUnfairLock<DocumentState>

    public init(url: URL, budget: PdfMemoryBudget = PdfMemoryBudget()) throws {
        guard FileManager.default.isReadableFile(atPath: url.path(percentEncoded: false)),
              let document = PDFDocument(url: url)
        else {
            throw PdfEngineError.fileUnreadable
        }
        self.url = url
        self.budget = budget
        self.stateLock = OSAllocatedUnfairLock(uncheckedState: DocumentState(document: document))
    }

    public var pageCount: Int {
        stateLock.withLockUnchecked { state in
            state.document.isLocked ? 0 : state.document.pageCount
        }
    }

    public var isLocked: Bool {
        stateLock.withLockUnchecked { $0.document.isLocked }
    }

    public func unlock(password: String) throws {
        try stateLock.withLockUnchecked { state in
            guard state.document.isLocked else { return }
            guard state.document.unlock(withPassword: password), !state.document.isLocked else {
                throw PdfEngineError.wrongPassword
            }
        }
    }

    public func geometry(at pageIndex: Int) throws -> PdfPageGeometry {
        try stateLock.withLockUnchecked { state in
            let page = try Self.unlockedPage(at: pageIndex, in: state.document)
            guard let geom = Self.extractGeometry(from: page, pageIndex: pageIndex) else {
                throw PdfEngineError.corruptPdfStructure("Page \(pageIndex) has an empty or invalid box")
            }
            return geom
        }
    }

    /// Renders only `cropRectPt` (in page display points, top-left origin, y-down) at `scale`,
    /// clamped by `PdfMemoryBudget` (`16,384 px`, `100 MP`, and `avail / 4`) over opaque white paper.
    public func renderTile(
        pageIndex: Int,
        cropRectPt: CGRect,
        scale: CGFloat,
        smartDarkInvert: Bool
    ) throws -> CGImage {
        _ = smartDarkInvert // Unsupported here; handled by T-016 OKLab Metal shader pass.
        return try renderVisibleTile(pageIndex: pageIndex, cropRectPt: cropRectPt, scale: scale) { true }
    }

    func renderVisibleTile(
        pageIndex: Int, cropRectPt: CGRect, scale: CGFloat, isVisible: () -> Bool
    ) throws -> CGImage {
        try stateLock.withLockUnchecked { state in
            // Recheck after waiting behind other tiles, before allocating the bitmap.
            guard isVisible() else { throw CancellationError() }
            guard scale.isFinite, scale > 0 else {
                throw PdfEngineError.corruptPdfStructure("Invalid render scale \(scale)")
            }
            let crop = cropRectPt.standardized
            guard !crop.isNull, !crop.isInfinite,
                  crop.origin.x.isFinite, crop.origin.y.isFinite,
                  crop.width.isFinite, crop.height.isFinite,
                  crop.width > 0, crop.height > 0
            else {
                throw PdfEngineError.corruptPdfStructure("Invalid cropRectPt")
            }

            let requestedPx = CGSize(width: (crop.width * scale).rounded(.up), height: (crop.height * scale).rounded(.up))
            let tile = try budget.safeTilePixelSize(for: requestedPx)

            guard let colorSpace = CGColorSpace(name: CGColorSpace.sRGB),
                  let context = CGContext(
                      data: nil,
                      width: tile.width,
                      height: tile.height,
                      bitsPerComponent: 8,
                      bytesPerRow: tile.width * 4,
                      space: colorSpace,
                      bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
                  )
            else {
                throw PdfEngineError.lowMemoryRefusal(availableMB: budget.availableMB())
            }

            context.setFillColor(gray: 1.0, alpha: 1.0)
            context.fill(CGRect(x: 0, y: 0, width: tile.width, height: tile.height))
            context.interpolationQuality = .high

            let page = try Self.unlockedPage(at: pageIndex, in: state.document)
            guard let geom = Self.extractGeometry(from: page, pageIndex: pageIndex),
                  let cgPage = page.pageRef
            else {
                throw PdfEngineError.corruptPdfStructure("Page \(pageIndex) is missing geometry or CGPDFPage")
            }

            let sx = CGFloat(tile.width) / crop.width
            let sy = CGFloat(tile.height) / crop.height
            let dispH = geom.displaySizePt.height

            context.saveGState()
            defer { context.restoreGState() }

            // Map display y-up space [0, dispW] x [0, dispH] onto the tile pixel grid.
            context.scaleBy(x: sx, y: sy)
            context.translateBy(x: -crop.minX, y: -(dispH - crop.maxY))

            // Map PDF CropBox + clockwise /Rotate into display y-up space [0, dispW] x [0, dispH].
            let cropBox = geom.cropBoxPt
            switch geom.rotationDeg {
            case 90:
                context.translateBy(x: 0, y: cropBox.width)
                context.rotate(by: -.pi / 2)
            case 180:
                context.translateBy(x: cropBox.width, y: cropBox.height)
                context.rotate(by: .pi)
            case 270:
                context.translateBy(x: cropBox.height, y: 0)
                context.rotate(by: .pi / 2)
            default:
                break
            }
            context.translateBy(x: -cropBox.minX, y: -cropBox.minY)
            context.clip(to: cropBox)
            context.drawPDFPage(cgPage)

            guard let image = context.makeImage() else {
                throw PdfEngineError.lowMemoryRefusal(availableMB: budget.availableMB())
            }
            return image
        }
    }

    public func extractOutlines() -> [PdfOutlineNode] {
        stateLock.withLockUnchecked { PdfOutlineExtractor.extract(from: $0.document) }
    }

    public func extractLinks(at pageIndex: Int) -> [PdfLinkRegion] {
        stateLock.withLockUnchecked { state in
            guard let page = try? Self.unlockedPage(at: pageIndex, in: state.document),
                  let geom = Self.extractGeometry(from: page, pageIndex: pageIndex)
            else { return [] }
            return PdfLinkNavigator.extractLinks(from: page, in: state.document, geometry: geom)
        }
    }

    public func snapTextSelection(at pageIndex: Int, startPt: CGPoint, endPt: CGPoint) -> PdfTextHighlightSnap? {
        stateLock.withLockUnchecked { state in
            guard let page = try? Self.unlockedPage(at: pageIndex, in: state.document),
                  let geom = Self.extractGeometry(from: page, pageIndex: pageIndex)
            else { return nil }
            return PdfTextSelectionBridge.snapSelection(on: page, geometry: geom, startPt: startPt, endPt: endPt)
        }
    }

    public func extractFullPageText(at pageIndex: Int) -> String {
        stateLock.withLockUnchecked { state in
            guard let page = try? Self.unlockedPage(at: pageIndex, in: state.document) else { return "" }
            return PdfTextSelectionBridge.extractFullText(from: page)
        }
    }

    // MARK: - Internal Helpers

    private static func unlockedPage(at pageIndex: Int, in document: PDFDocument) throws -> PDFPage {
        if document.isLocked { throw PdfEngineError.passwordRequired }
        guard pageIndex >= 0, pageIndex < document.pageCount, let page = document.page(at: pageIndex) else {
            throw PdfEngineError.invalidPageIndex(pageIndex)
        }
        return page
    }

    static func extractGeometry(from page: PDFPage, pageIndex: Int) -> PdfPageGeometry? {
        let rawMedia = page.bounds(for: .mediaBox).standardized
        let rawCrop = page.bounds(for: .cropBox).standardized
        let mediaValid = isValidBox(rawMedia)
        let cropValid = isValidBox(rawCrop)

        let mediaBox: CGRect
        let cropBox: CGRect
        if mediaValid && cropValid {
            mediaBox = rawMedia
            let clipped = rawCrop.intersection(rawMedia)
            cropBox = isValidBox(clipped) ? clipped : rawMedia
        } else if mediaValid {
            mediaBox = rawMedia
            cropBox = rawMedia
        } else if cropValid {
            mediaBox = rawCrop
            cropBox = rawCrop
        } else {
            return nil
        }

        return PdfPageGeometry(
            pageIndex: pageIndex,
            mediaBoxPt: mediaBox,
            cropBoxPt: cropBox,
            rotationDeg: page.rotation
        )
    }

    private static func isValidBox(_ rect: CGRect) -> Bool {
        !rect.isNull && !rect.isInfinite &&
            rect.origin.x.isFinite && rect.origin.y.isFinite &&
            rect.width.isFinite && rect.height.isFinite &&
            rect.width > 0 && rect.height > 0
    }
}
