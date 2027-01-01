import CoreGraphics
import Foundation
import os
import PDFKit
import UIKit

/// Extracts multi-quad PDF links, evaluates `PdfLinkInkMode` hit-testing,
/// and manages the 8-second link-return breadcrumb stack.
public final class PdfLinkNavigator: Sendable {
    public static let breadcrumbTTLSeconds: TimeInterval = 8.0
    public static let maxBreadcrumbDepth = 32
    private static let allowedExternalSchemes: Set<String> = ["http", "https", "mailto", "tel"]

    private struct State: Sendable {
        var inkMode: PdfLinkInkMode
        var breadcrumbs: [LinkReturnBreadcrumb] = []
    }

    private let stateLock: OSAllocatedUnfairLock<State>

    public init(inkMode: PdfLinkInkMode = .doubleTap) {
        self.stateLock = OSAllocatedUnfairLock(initialState: State(inkMode: inkMode))
    }

    public var inkMode: PdfLinkInkMode {
        get { stateLock.withLock { $0.inkMode } }
        set { stateLock.withLock { $0.inkMode = newValue } }
    }

    // MARK: - Link Extraction

    public static func extractLinks(
        from page: PDFPage,
        in document: PDFDocument,
        geometry: PdfPageGeometry
    ) -> [PdfLinkRegion] {
        guard !document.isLocked else { return [] }
        let rawQuadFallback = extractRawLinkQuadPoints(from: page.pageRef)
        var rawFallbackIndex = 0
        var regions: [PdfLinkRegion] = []

        for annotation in page.annotations {
            guard isLinkAnnotation(annotation) else { continue }
            let rawQuads = rawFallbackIndex < rawQuadFallback.count ? rawQuadFallback[rawFallbackIndex] : nil
            rawFallbackIndex += 1

            guard let destination = resolveDestination(for: annotation, in: document, geometry: geometry) else {
                continue
            }

            let pdfQuads = extractPdfQuads(from: annotation, rawFallback: rawQuads)
            let displayQuads = pdfQuads
                .map { geometry.toDisplayRect($0) }
                .filter { !$0.isNull && !$0.isInfinite && $0.width > 0 && $0.height > 0 }
            guard !displayQuads.isEmpty else { continue }
            regions.append(PdfLinkRegion(quadsPt: displayQuads, destination: destination))
        }
        return regions
    }

    // MARK: - Hit Testing & Ink Mode

    public func resolveLink(
        at pointPt: CGPoint,
        in regions: [PdfLinkRegion],
        tapCount: Int,
        isInkMode: Bool,
        hitSlopPt: CGFloat = 2.0
    ) -> PdfLinkRegion? {
        guard tapCount >= 1 else { return nil }
        if isInkMode {
            switch inkMode {
            case .off: return nil
            case .singleTap: break
            case .doubleTap: guard tapCount >= 2 else { return nil }
            }
        }
        return Self.hitTest(at: pointPt, in: regions, hitSlopPt: hitSlopPt)
    }

    public static func hitTest(
        at pointPt: CGPoint,
        in regions: [PdfLinkRegion],
        hitSlopPt: CGFloat = 2.0
    ) -> PdfLinkRegion? {
        let slop = max(0, hitSlopPt)
        return regions.first { region in
            region.quadsPt.contains { $0.insetBy(dx: -slop, dy: -slop).contains(pointPt) }
        }
    }

    // MARK: - Return Breadcrumb Stack (8 s TTL)

    public func pushReturnBreadcrumb(_ breadcrumb: LinkReturnBreadcrumb, now: Date? = nil) {
        let reference = now ?? breadcrumb.pushedAt
        stateLock.withLock { state in
            pruneExpired(&state.breadcrumbs, now: reference)
            if state.breadcrumbs.count >= Self.maxBreadcrumbDepth {
                state.breadcrumbs.removeFirst(state.breadcrumbs.count - Self.maxBreadcrumbDepth + 1)
            }
            state.breadcrumbs.append(breadcrumb)
        }
    }

    public func currentReturnBreadcrumb(now: Date = Date()) -> LinkReturnBreadcrumb? {
        stateLock.withLock { state in
            pruneExpired(&state.breadcrumbs, now: now)
            return state.breadcrumbs.last
        }
    }

    public func popReturnBreadcrumb(now: Date = Date()) -> LinkReturnBreadcrumb? {
        stateLock.withLock { state in
            pruneExpired(&state.breadcrumbs, now: now)
            return state.breadcrumbs.popLast()
        }
    }

    public func clearReturnBreadcrumbs() {
        stateLock.withLock { $0.breadcrumbs.removeAll() }
    }

    private func pruneExpired(_ stack: inout [LinkReturnBreadcrumb], now: Date) {
        stack.removeAll { entry in
            let age = now.timeIntervalSince(entry.pushedAt)
            return age < 0 || age > Self.breadcrumbTTLSeconds
        }
    }

    // MARK: - Private PDFKit / CGPDF Helpers

    private static func isLinkAnnotation(_ annotation: PDFAnnotation) -> Bool {
        guard let rawType = annotation.type else { return false }
        return rawType == "Link" || rawType == "/Link" || rawType == PDFAnnotationSubtype.link.rawValue
    }

    private static func resolveDestination(
        for annotation: PDFAnnotation,
        in document: PDFDocument,
        geometry: PdfPageGeometry
    ) -> PdfLinkDestination? {
        if let destination = annotation.destination ?? (annotation.action as? PDFActionGoTo)?.destination,
           let targetPage = destination.page
        {
            let pageIndex = document.index(for: targetPage)
            if pageIndex != NSNotFound, pageIndex >= 0, pageIndex < document.pageCount {
                let rawPt = destination.point
                let targetGeom = ApplePdfKitAdapter.extractGeometry(from: targetPage, pageIndex: pageIndex) ?? geometry
                let displayPt: CGPoint?
                if rawPt.x.isFinite, rawPt.y.isFinite, abs(rawPt.x) < 1e12, abs(rawPt.y) < 1e12 {
                    displayPt = targetGeom.toDisplayPoint(rawPt)
                } else {
                    displayPt = nil
                }
                return .internalPage(pageIndex: pageIndex, pointPt: displayPt)
            }
        }
        if let url = annotation.url ?? (annotation.action as? PDFActionURL)?.url,
           let scheme = url.scheme?.lowercased(),
           allowedExternalSchemes.contains(scheme)
        {
            return .externalURL(url)
        }
        return nil
    }

    private static func extractPdfQuads(from annotation: PDFAnnotation, rawFallback: [CGRect]?) -> [CGRect] {
        if let rawValue = annotation.value(forAnnotationKey: .quadPoints) {
            if let numbers = rawValue as? [NSNumber] {
                let quads = quadsFromFlatNumbers(numbers.map { CGFloat($0.doubleValue) })
                if !quads.isEmpty { return quads }
            } else if let values = rawValue as? [NSValue] {
                let points = values.map(\.cgPointValue)
                let quads = quadsFromPoints(points)
                if !quads.isEmpty { return quads }
            }
        }
        if let rawFallback, !rawFallback.isEmpty {
            return rawFallback
        }
        let bounds = annotation.bounds.standardized
        return (!bounds.isNull && !bounds.isInfinite && bounds.width > 0 && bounds.height > 0) ? [bounds] : []
    }

    private static func extractRawLinkQuadPoints(from pageRef: CGPDFPage?) -> [[CGRect]?] {
        guard let dict = pageRef?.dictionary else { return [] }
        var annotsArray: CGPDFArrayRef?
        guard CGPDFDictionaryGetArray(dict, "Annots", &annotsArray), let annots = annotsArray else { return [] }

        let count = min(CGPDFArrayGetCount(annots), 4096)
        var results: [[CGRect]?] = []
        for idx in 0..<count {
            var annotDict: CGPDFDictionaryRef?
            guard CGPDFArrayGetDictionary(annots, idx, &annotDict), let annot = annotDict else { continue }
            var subtypeName: UnsafePointer<CChar>?
            guard CGPDFDictionaryGetName(annot, "Subtype", &subtypeName),
                  let name = subtypeName,
                  String(cString: name) == "Link"
            else { continue }

            var quadArray: CGPDFArrayRef?
            if CGPDFDictionaryGetArray(annot, "QuadPoints", &quadArray), let quads = quadArray {
                let numCount = min(CGPDFArrayGetCount(quads), 8 * 256)
                var nums: [CGFloat] = []
                nums.reserveCapacity(numCount)
                for nIdx in 0..<numCount {
                    var value: CGPDFReal = 0
                    if CGPDFArrayGetNumber(quads, nIdx, &value) {
                        nums.append(CGFloat(value))
                    }
                }
                let rects = quadsFromFlatNumbers(nums)
                results.append(rects.isEmpty ? nil : rects)
            } else {
                results.append(nil)
            }
        }
        return results
    }

    private static func quadsFromFlatNumbers(_ numbers: [CGFloat]) -> [CGRect] {
        let quadCount = numbers.count / 8
        guard quadCount > 0 else { return [] }
        var rects: [CGRect] = []
        rects.reserveCapacity(quadCount)
        for q in 0..<quadCount {
            let base = q * 8
            let xs = [numbers[base], numbers[base + 2], numbers[base + 4], numbers[base + 6]]
            let ys = [numbers[base + 1], numbers[base + 3], numbers[base + 5], numbers[base + 7]]
            guard xs.allSatisfy(\.isFinite), ys.allSatisfy(\.isFinite),
                  let minX = xs.min(), let maxX = xs.max(),
                  let minY = ys.min(), let maxY = ys.max(),
                  maxX > minX, maxY > minY
            else { continue }
            rects.append(CGRect(x: minX, y: minY, width: maxX - minX, height: maxY - minY))
        }
        return rects
    }

    private static func quadsFromPoints(_ points: [CGPoint]) -> [CGRect] {
        let quadCount = points.count / 4
        guard quadCount > 0 else { return [] }
        var rects: [CGRect] = []
        rects.reserveCapacity(quadCount)
        for q in 0..<quadCount {
            let slice = points[(q * 4)..<(q * 4 + 4)]
            let xs = slice.map(\.x)
            let ys = slice.map(\.y)
            guard xs.allSatisfy(\.isFinite), ys.allSatisfy(\.isFinite),
                  let minX = xs.min(), let maxX = xs.max(),
                  let minY = ys.min(), let maxY = ys.max(),
                  maxX > minX, maxY > minY
            else { continue }
            rects.append(CGRect(x: minX, y: minY, width: maxX - minX, height: maxY - minY))
        }
        return rects
    }
}
