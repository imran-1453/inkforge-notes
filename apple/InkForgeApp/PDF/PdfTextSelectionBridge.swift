import CoreGraphics
import Foundation
import PDFKit

/// Bridges `PDFSelection` to line-aligned highlight rectangles in page display coordinates.
public enum PdfTextSelectionBridge {
    public static func snapSelection(
        on page: PDFPage,
        geometry: PdfPageGeometry,
        startPt: CGPoint,
        endPt: CGPoint
    ) -> PdfTextHighlightSnap? {
        guard startPt.x.isFinite, startPt.y.isFinite, endPt.x.isFinite, endPt.y.isFinite else {
            return nil
        }
        let pdfStart = geometry.toPdfPoint(startPt)
        let pdfEnd = geometry.toPdfPoint(endPt)
        guard let selection = page.selection(from: pdfStart, to: pdfEnd),
              let rawText = selection.string,
              !rawText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else { return nil }

        let lineSelections = selection.selectionsByLine()
        var lineRects: [CGRect] = []
        lineRects.reserveCapacity(max(1, lineSelections.count))

        for line in lineSelections {
            let rect = geometry.toDisplayRect(line.bounds(for: page))
            if isValidNonEmpty(rect) {
                lineRects.append(rect)
            }
        }
        if lineRects.isEmpty {
            let fallback = geometry.toDisplayRect(selection.bounds(for: page))
            if isValidNonEmpty(fallback) {
                lineRects.append(fallback)
            }
        }
        guard !lineRects.isEmpty else { return nil }
        lineRects.sort { lhs, rhs in
            if abs(lhs.minY - rhs.minY) > 2.0 { return lhs.minY < rhs.minY }
            return lhs.minX < rhs.minX
        }
        return PdfTextHighlightSnap(selectedText: rawText, lineRectsPt: lineRects)
    }

    public static func extractFullText(from page: PDFPage) -> String {
        page.string ?? ""
    }

    private static func isValidNonEmpty(_ rect: CGRect) -> Bool {
        !rect.isNull && !rect.isInfinite &&
            rect.origin.x.isFinite && rect.origin.y.isFinite &&
            rect.width.isFinite && rect.height.isFinite &&
            rect.width > 0 && rect.height > 0
    }
}
