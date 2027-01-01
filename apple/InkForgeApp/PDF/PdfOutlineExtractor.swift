import Foundation
import PDFKit

/// Converts a `PDFDocument`'s `PDFOutline` hierarchy into `PdfOutlineNode` trees
/// with depth, count, and cycle guards for untrusted documents.
public enum PdfOutlineExtractor {
    public static let maxDepth = 32
    public static let maxNodeCount = 10_000

    public static func extract(from document: PDFDocument) -> [PdfOutlineNode] {
        guard !document.isLocked, let root = document.outlineRoot else { return [] }
        var remaining = maxNodeCount
        var ancestors: Set<ObjectIdentifier> = [ObjectIdentifier(root)]
        return extractChildren(
            of: root,
            in: document,
            prefix: "",
            depth: 0,
            remaining: &remaining,
            ancestors: &ancestors
        )
    }

    private static func extractChildren(
        of parent: PDFOutline,
        in document: PDFDocument,
        prefix: String,
        depth: Int,
        remaining: inout Int,
        ancestors: inout Set<ObjectIdentifier>
    ) -> [PdfOutlineNode] {
        guard depth < maxDepth, remaining > 0 else { return [] }
        let count = parent.numberOfChildren
        guard count > 0 else { return [] }

        var nodes: [PdfOutlineNode] = []
        nodes.reserveCapacity(min(count, remaining))
        let pageCount = document.pageCount

        for index in 0..<count {
            guard remaining > 0, let child = parent.child(at: index) else { break }
            let identifier = ObjectIdentifier(child)
            guard ancestors.insert(identifier).inserted else { continue }
            defer { ancestors.remove(identifier) }

            remaining -= 1
            let nodeID = prefix.isEmpty ? "\(index)" : "\(prefix).\(index)"
            let title = (child.label ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            let destination = child.destination ?? (child.action as? PDFActionGoTo)?.destination
            let targetPageIndex: Int?
            if let page = destination?.page {
                let pageIdx = document.index(for: page)
                targetPageIndex = (pageIdx != NSNotFound && pageIdx >= 0 && pageIdx < pageCount) ? pageIdx : nil
            } else {
                targetPageIndex = nil
            }

            let children = extractChildren(
                of: child,
                in: document,
                prefix: nodeID,
                depth: depth + 1,
                remaining: &remaining,
                ancestors: &ancestors
            )
            nodes.append(
                PdfOutlineNode(
                    id: nodeID,
                    title: title,
                    targetPageIndex: targetPageIndex,
                    children: children
                )
            )
        }
        return nodes
    }
}
