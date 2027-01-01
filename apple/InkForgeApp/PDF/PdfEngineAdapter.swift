import CoreGraphics
import Foundation

public struct PdfPageGeometry: Sendable, Equatable {
    public let pageIndex: Int
    public let mediaBoxPt: CGRect
    public let cropBoxPt: CGRect
    public let rotationDeg: Int

    public init(pageIndex: Int, mediaBoxPt: CGRect, cropBoxPt: CGRect, rotationDeg: Int) {
        self.pageIndex = pageIndex
        self.mediaBoxPt = mediaBoxPt
        self.cropBoxPt = cropBoxPt
        let normalized = ((rotationDeg % 360) + 360) % 360
        self.rotationDeg = (normalized / 90) * 90
    }

    public var displaySizePt: CGSize {
        rotationDeg % 180 == 90
            ? CGSize(width: cropBoxPt.height, height: cropBoxPt.width)
            : cropBoxPt.size
    }

    /// Converts a PDF user-space point (bottom-left origin) to page display space (top-left, y-down).
    public func toDisplayPoint(_ pdfPoint: CGPoint) -> CGPoint {
        let u = pdfPoint.x - cropBoxPt.minX
        let v = pdfPoint.y - cropBoxPt.minY
        let cw = cropBoxPt.width
        let ch = cropBoxPt.height
        switch rotationDeg {
        case 90: return CGPoint(x: v, y: u)
        case 180: return CGPoint(x: cw - u, y: v)
        case 270: return CGPoint(x: ch - v, y: cw - u)
        default: return CGPoint(x: u, y: ch - v)
        }
    }

    /// Converts a page display point (top-left, y-down) to PDF user space (bottom-left origin).
    public func toPdfPoint(_ displayPoint: CGPoint) -> CGPoint {
        let dx = displayPoint.x
        let dy = displayPoint.y
        let cw = cropBoxPt.width
        let ch = cropBoxPt.height
        switch rotationDeg {
        case 90: return CGPoint(x: cropBoxPt.minX + dy, y: cropBoxPt.minY + dx)
        case 180: return CGPoint(x: cropBoxPt.minX + (cw - dx), y: cropBoxPt.minY + dy)
        case 270: return CGPoint(x: cropBoxPt.minX + (cw - dy), y: cropBoxPt.minY + (ch - dx))
        default: return CGPoint(x: cropBoxPt.minX + dx, y: cropBoxPt.minY + (ch - dy))
        }
    }

    /// Converts an axis-aligned PDF user-space rectangle to page display space (top-left, y-down).
    public func toDisplayRect(_ pdfRect: CGRect) -> CGRect {
        let r = pdfRect.standardized
        let p1 = toDisplayPoint(CGPoint(x: r.minX, y: r.minY))
        let p2 = toDisplayPoint(CGPoint(x: r.maxX, y: r.maxY))
        return CGRect(
            x: min(p1.x, p2.x),
            y: min(p1.y, p2.y),
            width: abs(p2.x - p1.x),
            height: abs(p2.y - p1.y)
        )
    }
}

public struct PdfOutlineNode: Sendable, Identifiable, Equatable {
    public let id: String
    public let title: String
    public let targetPageIndex: Int?
    public let children: [PdfOutlineNode]

    public init(id: String, title: String, targetPageIndex: Int?, children: [PdfOutlineNode] = []) {
        self.id = id
        self.title = title
        self.targetPageIndex = targetPageIndex
        self.children = children
    }
}

public enum PdfLinkDestination: Sendable, Equatable {
    case internalPage(pageIndex: Int, pointPt: CGPoint?)
    case externalURL(URL)
}

public struct PdfLinkRegion: Sendable, Equatable {
    public let quadsPt: [CGRect]
    public let destination: PdfLinkDestination

    public init(quadsPt: [CGRect], destination: PdfLinkDestination) {
        self.quadsPt = quadsPt
        self.destination = destination
    }
}

public enum PdfLinkInkMode: Int, Sendable, Codable {
    case off = 0
    case singleTap = 1
    case doubleTap = 2
}

public struct PdfTextHighlightSnap: Sendable, Equatable {
    public let selectedText: String
    public let lineRectsPt: [CGRect]

    public init(selectedText: String, lineRectsPt: [CGRect]) {
        self.selectedText = selectedText
        self.lineRectsPt = lineRectsPt
    }
}

public struct LinkReturnBreadcrumb: Sendable, Equatable {
    public let sourcePageId: String
    public let sourcePageNumber: Int
    public let sourceScrollOffset: CGPoint
    public let pushedAt: Date

    public init(
        sourcePageId: String,
        sourcePageNumber: Int,
        sourceScrollOffset: CGPoint,
        pushedAt: Date = Date()
    ) {
        self.sourcePageId = sourcePageId
        self.sourcePageNumber = sourcePageNumber
        self.sourceScrollOffset = sourceScrollOffset
        self.pushedAt = pushedAt
    }
}

public enum PdfEngineError: Error, Sendable, Equatable {
    case fileUnreadable
    case passwordRequired
    case wrongPassword
    case invalidPageIndex(Int)
    case lowMemoryRefusal(availableMB: Int)
    case corruptPdfStructure(String)
}

/// Cross-platform PDF engine contract (iPadOS PDFKit today, Android PDFium later).
/// All geometric inputs and outputs use page display coordinates (points, top-left origin, y-down).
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
