import CoreGraphics
import Foundation
import os
import PDFKit
import UIKit
import XCTest
@testable import InkForgeApp

class PdfTestCase: XCTestCase {
    var tempDir: URL!

    override func setUpWithError() throws {
        try super.setUpWithError()
        tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("inkforge-pdf-tests-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        if let tempDir { try? FileManager.default.removeItem(at: tempDir) }
        try super.tearDownWithError()
    }

    func makeAmpleBudget() -> PdfMemoryBudget {
        let suite = "com.inkforge.tests.pdf.ample.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suite) ?? .standard
        let guardObj = MemoryBudgetGuard(
            userDefaults: defaults,
            readPhysFootprint: { 128 * 1024 * 1024 },
            readAvailableMemory: { 2_048 * 1024 * 1024 }
        )
        return PdfMemoryBudget(provider: guardObj)
    }

    func makeLowMemoryBudget() -> PdfMemoryBudget {
        let suite = "com.inkforge.tests.pdf.low.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suite) ?? .standard
        let guardObj = MemoryBudgetGuard(
            userDefaults: defaults,
            readPhysFootprint: { 1_900 * 1024 * 1024 },
            readAvailableMemory: { 64 * 1024 * 1024 }
        )
        return PdfMemoryBudget(provider: guardObj)
    }

    func makeStreamObject(_ content: Data) -> Data {
        var d = Data("<< /Length \(content.count) >>\nstream\n".utf8)
        d.append(content)
        d.append(Data("\nendstream".utf8))
        return d
    }

    func buildClassicPdf(objects: [(Int, Data)], rootObj: Int) -> Data {
        var pdf = Data("%PDF-1.7\n".utf8)
        var offsets: [Int: Int] = [:]
        let sorted = objects.sorted { $0.0 < $1.0 }
        for (num, body) in sorted {
            offsets[num] = pdf.count
            pdf.append(Data("\(num) 0 obj\n".utf8))
            pdf.append(body)
            pdf.append(Data("\nendobj\n".utf8))
        }
        let maxObj = sorted.last?.0 ?? 0
        let xrefOff = pdf.count
        pdf.append(Data("xref\n0 \(maxObj + 1)\n0000000000 65535 f \n".utf8))
        for num in 1...maxObj {
            if let off = offsets[num] {
                pdf.append(Data(String(format: "%010lld 00000 n \n", Int64(off)).utf8))
            } else {
                pdf.append(Data("0000000000 65535 f \n".utf8))
            }
        }
        pdf.append(Data("trailer\n<< /Size \(maxObj + 1) /Root \(rootObj) 0 R >>\nstartxref\n\(xrefOff)\n%%EOF\n".utf8))
        return pdf
    }
}

final class PdfEngineTests: PdfTestCase {
    @MainActor
    func testPasswordProtectedPdfFlow() throws {
        let plainURL = tempDir.appendingPathComponent("plain.pdf")
        let lockedURL = tempDir.appendingPathComponent("locked.pdf")
        let renderer = UIGraphicsPDFRenderer(bounds: CGRect(x: 0, y: 0, width: 400, height: 400))
        let plainData = renderer.pdfData { ctx in
            ctx.beginPage()
            ("Secret Page One" as NSString).draw(at: CGPoint(x: 24, y: 24), withAttributes: [.font: UIFont.systemFont(ofSize: 18)])
            ctx.beginPage()
            ("Secret Page Two" as NSString).draw(at: CGPoint(x: 24, y: 24), withAttributes: [.font: UIFont.systemFont(ofSize: 18)])
        }
        try plainData.write(to: plainURL)

        let doc = try XCTUnwrap(PDFDocument(url: plainURL))
        XCTAssertTrue(doc.write(to: lockedURL, withOptions: [
            .userPasswordOption: "ink-user-42",
            .ownerPasswordOption: "ink-owner-99"
        ]))

        let adapter = try ApplePdfKitAdapter(url: lockedURL, budget: makeAmpleBudget())
        XCTAssertTrue(adapter.isLocked)
        XCTAssertEqual(adapter.pageCount, 0)
        XCTAssertThrowsError(try adapter.geometry(at: 0)) { error in
            XCTAssertEqual(error as? PdfEngineError, .passwordRequired)
        }
        XCTAssertThrowsError(try adapter.unlock(password: "wrong-pass")) { error in
            XCTAssertEqual(error as? PdfEngineError, .wrongPassword)
        }
        XCTAssertTrue(adapter.isLocked)

        try adapter.unlock(password: "ink-user-42")
        XCTAssertFalse(adapter.isLocked)
        XCTAssertEqual(adapter.pageCount, 2)
        XCTAssertTrue(adapter.extractFullPageText(at: 0).contains("Secret Page One"))
    }

    func testCropBoxAndRotatedPageGeometry() throws {
        let url = tempDir.appendingPathComponent("rotated_crop.pdf")
        let pdf = buildClassicPdf(objects: [
            (1, Data("<< /Type /Catalog /Pages 2 0 R >>".utf8)),
            (2, Data("<< /Type /Pages /Kids [3 0 R] /Count 1 >>".utf8)),
            (3, Data("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /CropBox [50 40 350 640] /Rotate 90 /Contents 4 0 R >>".utf8)),
            (4, makeStreamObject(Data()))
        ], rootObj: 1)
        try pdf.write(to: url)

        let adapter = try ApplePdfKitAdapter(url: url, budget: makeAmpleBudget())
        let geom = try adapter.geometry(at: 0)
        XCTAssertEqual(geom.mediaBoxPt, CGRect(x: 0, y: 0, width: 600, height: 800))
        XCTAssertEqual(geom.cropBoxPt, CGRect(x: 50, y: 40, width: 300, height: 600))
        XCTAssertEqual(geom.rotationDeg, 90)
        XCTAssertEqual(geom.displaySizePt, CGSize(width: 600, height: 300))

        // Verify coordinate round-trip across all 4 rotations.
        let sample = CGPoint(x: 120, y: 210)
        for deg in [0, 90, 180, 270] {
            let g = PdfPageGeometry(pageIndex: 0, mediaBoxPt: geom.mediaBoxPt, cropBoxPt: geom.cropBoxPt, rotationDeg: deg)
            let roundTripped = g.toPdfPoint(g.toDisplayPoint(sample))
            XCTAssertEqual(roundTripped.x, sample.x, accuracy: 0.001)
            XCTAssertEqual(roundTripped.y, sample.y, accuracy: 0.001)
        }
    }

    func testOutlineAndMultiQuadLinkExtraction() throws {
        let url = tempDir.appendingPathComponent("outline_links.pdf")
        let pdf = buildClassicPdf(objects: [
            (1, Data("<< /Type /Catalog /Pages 2 0 R /Outlines 7 0 R >>".utf8)),
            (2, Data("<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>".utf8)),
            (3, Data("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Annots [6 0 R] >>".utf8)),
            (4, Data("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] >>".utf8)),
            (5, Data("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] >>".utf8)),
            (6, Data("<< /Type /Annot /Subtype /Link /Rect [50 670 250 720] /QuadPoints [50 700 250 700 50 720 250 720 50 670 180 670 50 690 180 690] /Dest [5 0 R /XYZ 0 800 0] >>".utf8)),
            (7, Data("<< /Type /Outlines /First 8 0 R /Last 8 0 R /Count 3 >>".utf8)),
            (8, Data("<< /Title (Chapter 1) /Parent 7 0 R /First 9 0 R /Last 9 0 R /Count 2 /Dest [3 0 R /Fit] >>".utf8)),
            (9, Data("<< /Title (Section 1.1) /Parent 8 0 R /First 10 0 R /Last 10 0 R /Count 1 /Dest [4 0 R /Fit] >>".utf8)),
            (10, Data("<< /Title (Sub 1.1.1) /Parent 9 0 R /Dest [5 0 R /Fit] >>".utf8))
        ], rootObj: 1)
        try pdf.write(to: url)

        let adapter = try ApplePdfKitAdapter(url: url, budget: makeAmpleBudget())
        let outlines = adapter.extractOutlines()
        XCTAssertEqual(outlines.count, 1)
        let chapter = try XCTUnwrap(outlines.first)
        XCTAssertEqual(chapter.title, "Chapter 1")
        XCTAssertEqual(chapter.targetPageIndex, 0)
        XCTAssertEqual(chapter.children.first?.title, "Section 1.1")
        XCTAssertEqual(chapter.children.first?.targetPageIndex, 1)
        XCTAssertEqual(chapter.children.first?.children.first?.title, "Sub 1.1.1")
        XCTAssertEqual(chapter.children.first?.children.first?.targetPageIndex, 2)

        let links = adapter.extractLinks(at: 0)
        XCTAssertEqual(links.count, 1)
        let link = try XCTUnwrap(links.first)
        XCTAssertEqual(link.quadsPt.count, 2)
        let quad = try XCTUnwrap(link.quadsPt.last)
        if case let .internalPage(pageIndex, _) = link.destination {
            XCTAssertEqual(pageIndex, 2)
        } else {
            XCTFail("Expected internal page destination")
        }

        // Test PdfLinkNavigator ink modes and 8-second breadcrumb TTL.
        let nav = PdfLinkNavigator(inkMode: .doubleTap)
        let hitPt = CGPoint(x: quad.midX, y: quad.midY)
        XCTAssertNil(nav.resolveLink(at: hitPt, in: links, tapCount: 1, isInkMode: true))
        XCTAssertNotNil(nav.resolveLink(at: hitPt, in: links, tapCount: 2, isInkMode: true))
        nav.inkMode = .singleTap
        XCTAssertNotNil(nav.resolveLink(at: hitPt, in: links, tapCount: 1, isInkMode: true))
        nav.inkMode = .off
        XCTAssertNil(nav.resolveLink(at: hitPt, in: links, tapCount: 2, isInkMode: true))

        let t0 = Date(timeIntervalSince1970: 1_000)
        let crumb = LinkReturnBreadcrumb(sourcePageId: "p0", sourcePageNumber: 1, sourceScrollOffset: .zero, pushedAt: t0)
        nav.pushReturnBreadcrumb(crumb, now: t0)
        XCTAssertEqual(nav.currentReturnBreadcrumb(now: t0.addingTimeInterval(7.9)), crumb)
        XCTAssertNil(nav.currentReturnBreadcrumb(now: t0.addingTimeInterval(8.1)))
    }

    @MainActor
    func testRenderTileCropTextSelectionMemoryGateAndConcurrency() throws {
        let url = tempDir.appendingPathComponent("render_tile.pdf")
        let renderer = UIGraphicsPDFRenderer(bounds: CGRect(x: 0, y: 0, width: 200, height: 200))
        let data = renderer.pdfData { ctx in
            ctx.beginPage()
            UIColor.red.setFill()
            ctx.fill(CGRect(x: 0, y: 0, width: 100, height: 100))
            ("InkForge Line One" as NSString).draw(
                at: CGPoint(x: 10, y: 120),
                withAttributes: [.font: UIFont.systemFont(ofSize: 16), .foregroundColor: UIColor.black]
            )
        }
        try data.write(to: url)

        let adapter = try ApplePdfKitAdapter(url: url, budget: makeAmpleBudget())
        let topLeft = try adapter.renderTile(pageIndex: 0, cropRectPt: CGRect(x: 0, y: 0, width: 100, height: 100), scale: 2.0, smartDarkInvert: false)
        XCTAssertEqual(topLeft.width, 200)
        XCTAssertEqual(topLeft.height, 200)
        let redPx = samplePixelRGBA(topLeft, x: 100, y: 100)
        XCTAssertGreaterThan(redPx.r, 200)
        XCTAssertLessThan(redPx.g, 40)

        let bottomRight = try adapter.renderTile(pageIndex: 0, cropRectPt: CGRect(x: 100, y: 100, width: 100, height: 100), scale: 2.0, smartDarkInvert: false)
        let whitePx = samplePixelRGBA(bottomRight, x: 150, y: 150)
        XCTAssertGreaterThan(whitePx.r, 240)
        XCTAssertGreaterThan(whitePx.g, 240)
        XCTAssertGreaterThan(whitePx.b, 240)
        XCTAssertEqual(whitePx.a, 255)

        let snap = adapter.snapTextSelection(at: 0, startPt: CGPoint(x: 8, y: 125), endPt: CGPoint(x: 180, y: 135))
        XCTAssertNotNil(snap)
        XCTAssertTrue(snap?.selectedText.contains("InkForge") ?? false)
        XCTAssertFalse(snap?.lineRectsPt.isEmpty ?? true)

        // Low-memory refusal gate on renderTile
        let lowAdapter = try ApplePdfKitAdapter(url: url, budget: makeLowMemoryBudget())
        XCTAssertThrowsError(try lowAdapter.renderTile(pageIndex: 0, cropRectPt: CGRect(x: 0, y: 0, width: 100, height: 100), scale: 1.0, smartDarkInvert: false)) { err in
            if case .lowMemoryRefusal = (err as? PdfEngineError) { } else { XCTFail("Expected lowMemoryRefusal, got \(err)") }
        }

        // Concurrent background usage of one adapter instance
        let errors = OSAllocatedUnfairLock(initialState: [String]())
        DispatchQueue.concurrentPerform(iterations: 8) { i in
            do {
                let rect = CGRect(x: CGFloat((i % 2) * 100), y: 0, width: 100, height: 100)
                let tile = try adapter.renderTile(pageIndex: 0, cropRectPt: rect, scale: 1.0, smartDarkInvert: false)
                if tile.width != 100 { errors.withLock { $0.append("Bad width \(tile.width)") } }
                if !adapter.extractFullPageText(at: 0).contains("InkForge") {
                    errors.withLock { $0.append("Missing text") }
                }
            } catch {
                errors.withLock { $0.append("\(error)") }
            }
        }
        XCTAssertTrue(errors.withLock { $0 }.isEmpty)
    }

    private func samplePixelRGBA(_ image: CGImage, x: Int, y: Int) -> (r: UInt8, g: UInt8, b: UInt8, a: UInt8) {
        var pixel = [UInt8](repeating: 0, count: 4)
        let cs = CGColorSpaceCreateDeviceRGB()
        pixel.withUnsafeMutableBytes { raw in
            guard let ctx = CGContext(
                data: raw.baseAddress, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 4,
                space: cs, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
            ) else { return XCTFail("Could not allocate sample context") }
            ctx.draw(image, in: CGRect(x: -x, y: -(image.height - 1 - y), width: image.width, height: image.height))
        }
        return (pixel[0], pixel[1], pixel[2], pixel[3])
    }
}
