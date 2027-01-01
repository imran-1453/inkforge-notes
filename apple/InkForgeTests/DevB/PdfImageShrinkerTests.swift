import CoreGraphics
import Foundation
import XCTest
@testable import InkForgeApp

final class PdfImageShrinkerTests: PdfTestCase {
    func testShrink100MpImagePdfIncremental() throws {
        // 10000x10000 1-bit grayscale image wrapped in RFC 1950 stored blocks (~12.5 MB input stream).
        // Stays cheap on CI simulator (~30 MB peak working RAM) while testing true 100 MP downscale.
        let width = 10_000
        let height = 10_000
        let rowBytes = width / 8
        var raw1Bit = Data(count: rowBytes * height)
        raw1Bit.withUnsafeMutableBytes { buf in
            guard let base = buf.baseAddress else { return }
            for y in 0..<height {
                let pattern: UInt8 = (y / 250).isMultiple(of: 2) ? 0xAA : 0x55
                let row = UnsafeMutableRawBufferPointer(start: base.advanced(by: y * rowBytes), count: rowBytes)
                row.initializeMemory(as: UInt8.self, repeating: pattern)
            }
        }
        let storedZlib = makeZlibStoredStream(raw1Bit)
        raw1Bit = Data() // release immediately to keep peak RSS low

        let inputURL = tempDir.appendingPathComponent("hundred_mp.pdf")
        let outputURL = tempDir.appendingPathComponent("hundred_mp_shrunk.pdf")
        let pdfBytes = buildSingleImagePdf(
            width: width,
            height: height,
            bpc: 1,
            imageStream: storedZlib,
            extraDictEntries: "",
            pageText: "InkForge 100MP Document"
        )
        try pdfBytes.write(to: inputURL)

        let footBefore = MemoryBudgetGuard.readSystemPhysFootprintBytes()
        let shrinker = PdfImageShrinker(budget: makeAmpleBudget())
        let report = shrinker.shrink(inputURL: inputURL, outputURL: outputURL)
        let footAfter = MemoryBudgetGuard.readSystemPhysFootprintBytes()

        XCTAssertTrue(report.didPatch, "Refusal: \(String(describing: report.refusalReason))")
        XCTAssertEqual(report.shrunkImageCount, 1)
        XCTAssertNil(report.refusalReason)

        // Original file is never modified, and output starts with the exact original bytes.
        let originalAfter = try Data(contentsOf: inputURL)
        XCTAssertEqual(originalAfter, pdfBytes)
        let outputData = try Data(contentsOf: outputURL)
        XCTAssertGreaterThan(outputData.count, pdfBytes.count)
        XCTAssertEqual(outputData.prefix(pdfBytes.count), pdfBytes)

        // Verify patched PDF opens cleanly, keeps text layer, and shrank the active image <= 16 MP & >= 70% stream reduction.
        let adapter = try ApplePdfKitAdapter(url: outputURL, budget: makeAmpleBudget())
        XCTAssertEqual(adapter.pageCount, 1)
        XCTAssertTrue(adapter.extractFullPageText(at: 0).contains("InkForge 100MP Document"))

        let imgInfo = try XCTUnwrap(inspectFirstPageImage(at: outputURL, name: "Im0"))
        XCTAssertLessThanOrEqual(imgInfo.width, 4096)
        XCTAssertLessThanOrEqual(imgInfo.height, 4096)
        XCTAssertLessThanOrEqual(imgInfo.width * imgInfo.height, 16_000_000)
        XCTAssertLessThanOrEqual(Double(imgInfo.length), Double(storedZlib.count) * 0.30)

        let deltaMB = footAfter > footBefore ? Int((footAfter - footBefore) / (1024 * 1024)) : 0
        XCTAssertLessThan(deltaMB, 150)
    }

    func testShrinkSkipsMaskedAndSmallImages() throws {
        // 3000x3000 (9 MP) image with /SMask + 1000x1000 (1 MP) plain image: neither should be patched.
        let smallRaw = Data(repeating: 0x80, count: (1000 / 8) * 1000)
        let smallZlib = try XCTUnwrap(PdfFlateCodec.encodeZlib(smallRaw))
        let maskedRaw = Data(repeating: 0xAA, count: (3000 / 8) * 3000)
        let maskedZlib = makeZlibStoredStream(maskedRaw)
        let maskRaw = Data(repeating: 0xFF, count: 64 * 64)
        let maskZlib = try XCTUnwrap(PdfFlateCodec.encodeZlib(maskRaw))

        let inputURL = tempDir.appendingPathComponent("masked_and_small.pdf")
        let outputURL = tempDir.appendingPathComponent("masked_and_small_out.pdf")
        let pdf = buildClassicPdf(objects: [
            (1, Data("<< /Type /Catalog /Pages 2 0 R >>".utf8)),
            (2, Data("<< /Type /Pages /Kids [3 0 R] /Count 1 >>".utf8)),
            (3, Data("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /XObject << /Im0 4 0 R /Im1 6 0 R >> >> /Contents 7 0 R >>".utf8)),
            (4, makeImageObject(width: 3000, height: 3000, bpc: 1, stream: maskedZlib, extra: "/SMask 5 0 R")),
            (5, makeImageObject(width: 64, height: 64, bpc: 8, stream: maskZlib, extra: "")),
            (6, makeImageObject(width: 1000, height: 1000, bpc: 1, stream: smallZlib, extra: "")),
            (7, makeStreamObject(Data("q 200 0 0 200 50 50 cm /Im0 Do Q q 100 0 0 100 300 50 cm /Im1 Do Q".utf8)))
        ], rootObj: 1)
        try pdf.write(to: inputURL)

        let report = PdfImageShrinker(budget: makeAmpleBudget()).shrink(inputURL: inputURL, outputURL: outputURL)
        XCTAssertFalse(report.didPatch)
        XCTAssertEqual(report.shrunkImageCount, 0)
        XCTAssertEqual(report.refusalReason, .unsupportedColorSpaceOrMask)
        XCTAssertFalse(FileManager.default.fileExists(atPath: outputURL.path(percentEncoded: false)))
    }

    func testShrinkXrefStreamAndObjectStreamPdf() throws {
        // PDF 1.5 with /Type /ObjStm (holding Catalog + Pages) and /Type /XRef stream + 5000x5000 image.
        let w = 5000, h = 5000
        let raw1Bit = Data(repeating: 0xAA, count: (w / 8) * h)
        let storedZlib = makeZlibStoredStream(raw1Bit)
        let inputURL = tempDir.appendingPathComponent("xref_stream.pdf")
        let outputURL = tempDir.appendingPathComponent("xref_stream_shrunk.pdf")
        try buildXrefStreamPdf(width: w, height: h, imageStream: storedZlib, pageText: "XRefStream Page").write(to: inputURL)

        let report = PdfImageShrinker(budget: makeAmpleBudget()).shrink(inputURL: inputURL, outputURL: outputURL)
        XCTAssertTrue(report.didPatch, "Refusal: \(String(describing: report.refusalReason))")
        XCTAssertEqual(report.shrunkImageCount, 1)

        let adapter = try ApplePdfKitAdapter(url: outputURL, budget: makeAmpleBudget())
        XCTAssertEqual(adapter.pageCount, 1)
        XCTAssertTrue(adapter.extractFullPageText(at: 0).contains("XRefStream Page"))
        let img = try XCTUnwrap(inspectFirstPageImage(at: outputURL, name: "Im0"))
        XCTAssertLessThanOrEqual(img.width * img.height, 16_000_000)
    }

    func testShrinkRefusesDamagedAndHostileInputs() throws {
        let shrinker = PdfImageShrinker(budget: makeAmpleBudget())

        // 1. Truncated file
        let truncIn = tempDir.appendingPathComponent("truncated.pdf")
        let truncOut = tempDir.appendingPathComponent("truncated_out.pdf")
        try Data("%PDF-1.7\n1 0 obj\n<< /Type /Catalog".utf8).write(to: truncIn)
        let rTrunc = shrinker.shrink(inputURL: truncIn, outputURL: truncOut)
        XCTAssertFalse(rTrunc.didPatch)
        XCTAssertNotNil(rTrunc.refusalReason)

        // 2. Wrong xref offsets
        let badOffIn = tempDir.appendingPathComponent("bad_offset.pdf")
        let badOffOut = tempDir.appendingPathComponent("bad_offset_out.pdf")
        var badOffsetPdf = Data("%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n".utf8)
        let badXrefOff = badOffsetPdf.count
        badOffsetPdf.append(Data("xref\n0 2\n0000000000 65535 f \n0000000020 00000 n \ntrailer << /Size 2 /Root 1 0 R >>\nstartxref\n\(badXrefOff)\n%%EOF\n".utf8))
        try badOffsetPdf.write(to: badOffIn)
        let rBadOff = shrinker.shrink(inputURL: badOffIn, outputURL: badOffOut)
        XCTAssertFalse(rBadOff.didPatch)
        XCTAssertEqual(rBadOff.refusalReason, .corruptOrUnsupportedStructure)

        // 3. /Prev loop (xref1 -> xref2 -> xref1)
        let loopIn = tempDir.appendingPathComponent("prev_loop.pdf")
        let loopOut = tempDir.appendingPathComponent("prev_loop_out.pdf")
        var loopBytes = Data("%PDF-1.7\n".utf8)
        let xref1Off = loopBytes.count
        let xref1Placeholder = "xref\n0 1\n0000000000 65535 f \ntrailer << /Size 1 /Root 1 0 R /Prev "
        let xref2Off = xref1Off + xref1Placeholder.utf8.count + 10 + " >>\n".utf8.count
        let xref1 = xref1Placeholder + String(format: "%010lld", Int64(xref2Off)) + " >>\n"
        loopBytes.append(Data(xref1.utf8))
        XCTAssertEqual(loopBytes.count, xref2Off)
        let xref2 = "xref\n0 1\n0000000000 65535 f \ntrailer << /Size 1 /Root 1 0 R /Prev \(xref1Off) >>\nstartxref\n\(xref2Off)\n%%EOF\n"
        loopBytes.append(Data(xref2.utf8))
        try loopBytes.write(to: loopIn)
        let rLoop = shrinker.shrink(inputURL: loopIn, outputURL: loopOut)
        XCTAssertFalse(rLoop.didPatch)
        XCTAssertEqual(rLoop.refusalReason, .corruptOrUnsupportedStructure)

        // 3b. Page tree cycle (/Pages -> /Kids -> itself)
        let pageLoopIn = tempDir.appendingPathComponent("page_loop.pdf")
        let pageLoopOut = tempDir.appendingPathComponent("page_loop_out.pdf")
        let pageLoopPdf = buildClassicPdf(objects: [
            (1, Data("<< /Type /Catalog /Pages 2 0 R >>".utf8)),
            (2, Data("<< /Type /Pages /Kids [2 0 R] /Count 1 >>".utf8))
        ], rootObj: 1)
        try pageLoopPdf.write(to: pageLoopIn)
        let rPageLoop = shrinker.shrink(inputURL: pageLoopIn, outputURL: pageLoopOut)
        XCTAssertFalse(rPageLoop.didPatch)
        XCTAssertEqual(rPageLoop.refusalReason, .pageTreeLoop)

        // 4. Huge declared dimensions / length
        let hugeIn = tempDir.appendingPathComponent("huge_declared.pdf")
        let hugeOut = tempDir.appendingPathComponent("huge_declared_out.pdf")
        let hugePdf = buildClassicPdf(objects: [
            (1, Data("<< /Type /Catalog /Pages 2 0 R >>".utf8)),
            (2, Data("<< /Type /Pages /Kids [3 0 R] /Count 1 >>".utf8)),
            (3, Data("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>".utf8)),
            (4, Data("<< /Type /XObject /Subtype /Image /Width 500000 /Height 500000 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode /Length 9999999999 >>\nstream\nabc\nendstream".utf8))
        ], rootObj: 1)
        try hugePdf.write(to: hugeIn)
        let rHuge = shrinker.shrink(inputURL: hugeIn, outputURL: hugeOut)
        XCTAssertFalse(rHuge.didPatch)
        XCTAssertEqual(rHuge.refusalReason, .corruptOrUnsupportedStructure)

        // 5. Flate bomb (high-compression zeros exceeding expected decompressed size for a small declared XRef stream)
        let bombRaw = Data(repeating: 0, count: 4 * 1024 * 1024) // 4 MiB zeros -> ~4 KB zlib
        let bombZlib = try XCTUnwrap(PdfFlateCodec.encodeZlib(bombRaw))
        let bombIn = tempDir.appendingPathComponent("flate_bomb.pdf")
        let bombOut = tempDir.appendingPathComponent("flate_bomb_out.pdf")
        var bombPdf = Data("%PDF-1.5\n".utf8)
        let bombXrefOff = bombPdf.count
        bombPdf.append(Data("1 0 obj\n<< /Type /XRef /Size 2 /W [1 2 0] /Filter /FlateDecode /Length \(bombZlib.count) >>\nstream\n".utf8))
        bombPdf.append(bombZlib)
        bombPdf.append(Data("\nendstream\nendobj\nstartxref\n\(bombXrefOff)\n%%EOF\n".utf8))
        try bombPdf.write(to: bombIn)
        let rBomb = shrinker.shrink(inputURL: bombIn, outputURL: bombOut)
        XCTAssertFalse(rBomb.didPatch)
        XCTAssertEqual(rBomb.refusalReason, .corruptOrUnsupportedStructure)

        // 6. Low-memory gate refusal
        let lowShrinker = PdfImageShrinker(budget: makeLowMemoryBudget())
        let rLow = lowShrinker.shrink(inputURL: hugeIn, outputURL: hugeOut)
        XCTAssertFalse(rLow.didPatch)
        XCTAssertEqual(rLow.refusalReason, .lowMemory)
    }

    private func makeZlibStoredStream(_ raw: Data) -> Data {
        var out = Data([0x78, 0x01])
        let maxBlock = 65_535
        out.reserveCapacity(raw.count + (raw.count / maxBlock + 1) * 5 + 6)
        if raw.isEmpty {
            out.append(contentsOf: [0x01, 0x00, 0x00, 0xFF, 0xFF])
        }
        var offset = 0
        while offset < raw.count {
            let len = min(maxBlock, raw.count - offset)
            let isLast = (offset + len) == raw.count
            out.append(isLast ? 0x01 : 0x00)
            let l16 = UInt16(len)
            let nl16 = ~l16
            out.append(UInt8(l16 & 0xFF))
            out.append(UInt8(l16 >> 8))
            out.append(UInt8(nl16 & 0xFF))
            out.append(UInt8(nl16 >> 8))
            out.append(raw[offset..<(offset + len)])
            offset += len
        }
        var adler = PdfFlateCodec.adler32(raw).bigEndian
        withUnsafeBytes(of: &adler) { out.append(contentsOf: $0) }
        return out
    }

    private func makeImageObject(width: Int, height: Int, bpc: Int, stream: Data, extra: String) -> Data {
        var d = Data("<< /Type /XObject /Subtype /Image /Width \(width) /Height \(height) /ColorSpace /DeviceGray /BitsPerComponent \(bpc) /Filter /FlateDecode \(extra) /Length \(stream.count) >>\nstream\n".utf8)
        d.append(stream)
        d.append(Data("\nendstream".utf8))
        return d
    }

    private func buildSingleImagePdf(width: Int, height: Int, bpc: Int, imageStream: Data, extraDictEntries: String, pageText: String) -> Data {
        let content = Data("BT /F1 16 Tf 36 720 Td (\(pageText)) Tj ET\nq 400 0 0 400 72 200 cm /Im0 Do Q\n".utf8)
        return buildClassicPdf(objects: [
            (1, Data("<< /Type /Catalog /Pages 2 0 R >>".utf8)),
            (2, Data("<< /Type /Pages /Kids [3 0 R] /Count 1 >>".utf8)),
            (3, Data("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> /XObject << /Im0 5 0 R >> >> /Contents 6 0 R >>".utf8)),
            (4, Data("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".utf8)),
            (5, makeImageObject(width: width, height: height, bpc: bpc, stream: imageStream, extra: extraDictEntries)),
            (6, makeStreamObject(content))
        ], rootObj: 1)
    }

    private func buildXrefStreamPdf(width: Int, height: Int, imageStream: Data, pageText: String) throws -> Data {
        // Objects 1 (Catalog) and 2 (Pages) live inside ObjStm (object 7).
        let obj1 = "<< /Type /Catalog /Pages 2 0 R >>"
        let obj2 = "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"
        let header = "1 0 2 \(obj1.utf8.count + 1) "
        let objStmRaw = Data("\(header)\(obj1) \(obj2)".utf8)
        let objStmZlib = try XCTUnwrap(PdfFlateCodec.encodeZlib(objStmRaw))
        let content = Data("BT /F1 16 Tf 36 720 Td (\(pageText)) Tj ET\nq 300 0 0 300 72 200 cm /Im0 Do Q\n".utf8)

        var pdf = Data("%PDF-1.5\n".utf8)
        var offsets: [Int: Int] = [:]
        func appendObj(_ num: Int, _ body: Data) {
            offsets[num] = pdf.count
            pdf.append(Data("\(num) 0 obj\n".utf8))
            pdf.append(body)
            pdf.append(Data("\nendobj\n".utf8))
        }

        appendObj(3, Data("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> /XObject << /Im0 5 0 R >> >> /Contents 6 0 R >>".utf8))
        appendObj(4, Data("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".utf8))
        appendObj(5, makeImageObject(width: width, height: height, bpc: 1, stream: imageStream, extra: ""))
        appendObj(6, makeStreamObject(content))
        var stmBody = Data("<< /Type /ObjStm /N 2 /First \(header.utf8.count) /Filter /FlateDecode /Length \(objStmZlib.count) >>\nstream\n".utf8)
        stmBody.append(objStmZlib)
        stmBody.append(Data("\nendstream".utf8))
        appendObj(7, stmBody)

        // XRef stream is object 8, W [1 4 1], Size 9 (entries 0..8)
        let xrefOff = pdf.count
        var xrefRaw = Data()
        func addEntry(_ type: UInt8, _ f1: UInt32, _ f2: UInt8) {
            xrefRaw.append(type)
            var be = f1.bigEndian
            withUnsafeBytes(of: &be) { xrefRaw.append(contentsOf: $0) }
            xrefRaw.append(f2)
        }
        addEntry(0, 0, 255)                   // 0: free
        addEntry(2, 7, 0)                     // 1: Catalog in ObjStm 7 idx 0
        addEntry(2, 7, 1)                     // 2: Pages in ObjStm 7 idx 1
        for num in 3...7 { addEntry(1, UInt32(offsets[num] ?? 0), 0) }
        addEntry(1, UInt32(xrefOff), 0)       // 8: XRef stream itself

        let xrefZlib = try XCTUnwrap(PdfFlateCodec.encodeZlib(xrefRaw))
        pdf.append(Data("8 0 obj\n<< /Type /XRef /Size 9 /Root 1 0 R /W [1 4 1] /Filter /FlateDecode /Length \(xrefZlib.count) >>\nstream\n".utf8))
        pdf.append(xrefZlib)
        pdf.append(Data("\nendstream\nendobj\nstartxref\n\(xrefOff)\n%%EOF\n".utf8))
        return pdf
    }

    private func inspectFirstPageImage(at url: URL, name: String) -> (width: Int, height: Int, length: Int)? {
        guard let doc = CGPDFDocument(url as CFURL),
              let page = doc.page(at: 1),
              let pageDict = page.dictionary
        else { return nil }
        var resDict: CGPDFDictionaryRef?
        guard CGPDFDictionaryGetDictionary(pageDict, "Resources", &resDict), let res = resDict else { return nil }
        var xobjDict: CGPDFDictionaryRef?
        guard CGPDFDictionaryGetDictionary(res, "XObject", &xobjDict), let xobj = xobjDict else { return nil }
        var streamRef: CGPDFStreamRef?
        guard CGPDFDictionaryGetStream(xobj, name, &streamRef), let stream = streamRef,
              let imgDict = CGPDFStreamGetDictionary(stream)
        else { return nil }
        var w: CGPDFInteger = 0, h: CGPDFInteger = 0, len: CGPDFInteger = 0
        guard CGPDFDictionaryGetInteger(imgDict, "Width", &w),
              CGPDFDictionaryGetInteger(imgDict, "Height", &h),
              CGPDFDictionaryGetInteger(imgDict, "Length", &len)
        else { return nil }
        return (Int(w), Int(h), Int(len))
    }
}
