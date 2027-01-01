import CoreGraphics
import Foundation
import XCTest
@testable import InkForgeApp

final class PdfImageShrinkerTests: PdfTestCase {
    private var input: URL { tempDir.appendingPathComponent("input.pdf") }
    private var output: URL { tempDir.appendingPathComponent("output.pdf") }
    private var smallConfig: PdfImageShrinkConfig {
        var config = PdfImageShrinkConfig()
        config.triggerPixelArea = 64
        config.maxEdgePx = 8
        return config
    }

    private func shrink(_ pdf: Data, config: PdfImageShrinkConfig? = nil) throws -> PdfShrinkReport {
        try pdf.write(to: input)
        return PdfImageShrinker(config: config ?? smallConfig, budget: makeAmpleBudget())
            .shrink(inputURL: input, outputURL: output)
    }

    private func fixture(_ extra: String = "", count: Int = 1024, bpc: Int = 8) -> Data {
        buildSingleImagePdf(width: 32, height: 32, bpc: bpc,
            imageStream: makeZlibStoredStream(Data(repeating: 255, count: count)),
            extraDictEntries: extra, pageText: "Preserved")
    }

    func testShrink100MpImagePdfIncremental() throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["INKFORGE_PDF_STRESS"] == "1")
        let stream = makeZlibStoredStream(Data(repeating: 0xAA, count: 12_500_000))
        let pdf = buildSingleImagePdf(width: 10_000, height: 10_000, bpc: 1,
            imageStream: stream, extraDictEntries: "", pageText: "100MP")
        XCTAssertTrue(try shrink(pdf, config: .init()).didPatch)
        let image = try XCTUnwrap(inspectFirstPageImage(at: output, name: "Im0"))
        XCTAssertEqual(image.width * image.height, 16_000_000)
        XCTAssertLessThan(image.length, stream.count * 3 / 10)
    }

    func testClassicSharedImageIndirectLengthIDAndNoFinalNewline() throws {
        let stream = makeZlibStoredStream(Data(repeating: 42, count: 1024))
        let page = Data("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /XObject << /Im0 5 0 R >> >> /Contents 7 0 R >>".utf8)
        var image = Data("<< /Type /XObject /Subtype /Image /Width 32 /Height 32 /BitsPerComponent 8 /ColorSpace /DeviceGray /Filter /FlateDecode /Length 6 0 R >>\nstream\n".utf8)
        image.append(stream)
        image.append(Data("\nendstream".utf8))
        var pdf = buildClassicPdf(objects: [
            (1, Data("<< /Type /Catalog /Pages 2 0 R >>".utf8)),
            (2, Data("<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>".utf8)),
            (3, page), (4, page), (5, image), (6, Data("\(stream.count)".utf8)),
            (7, makeStreamObject(Data("q 100 0 0 100 0 0 cm /Im0 Do Q".utf8)))
        ], rootObj: 1)
        pdf.removeLast()
        let oldXref = try XCTUnwrap(pdf.range(of: Data("xref\n".utf8))).lowerBound
        let end = try XCTUnwrap(pdf.range(of: Data(">>\nstartxref".utf8))).lowerBound
        pdf.insert(contentsOf: Data("/ID [<1234><5678>] ".utf8), at: end)
        try Data("previous".utf8).write(to: output)
        XCTAssertEqual(try shrink(pdf).shrunkImageCount, 1)
        XCTAssertEqual(try Data(contentsOf: input), pdf)
        let result = try Data(contentsOf: output)
        XCTAssertEqual(result.prefix(pdf.count), pdf)
        let tail = String(decoding: result.dropFirst(pdf.count), as: UTF8.self)
        XCTAssertTrue(tail.hasPrefix("\n5 0 obj\n"))
        XCTAssertTrue(tail.contains("/Prev \(oldXref)"))
        XCTAssertTrue(tail.contains("/ID [<1234>"))
        for page in 1...2 {
            XCTAssertEqual(inspectFirstPageImage(at: output, name: "Im0", page: page)?.width, 8)
        }
    }

    func testUnsupportedImageSemanticsAndReverseMaskReferences() throws {
        for extra in ["/Decode [1 0]", "/SM#61sk 7 0 R", "/Mask [0 1]", "/ImageMask 7 0 R",
                      "/DecodeParms << /Predictor 2 >>", "/DecodeParms << /Predictor 12 /Columns 1 >>",
                      "/DecodeParms 99 0 R", "/Interpolate true"] {
            XCTAssertFalse(try shrink(fixture(extra)).didPatch, extra)
        }
        for bits in [2, 4, 16] {
            XCTAssertFalse(try shrink(fixture(bpc: bits)).didPatch)
        }
        let stream = makeZlibStoredStream(Data(repeating: 42, count: 1024))
        for key in ["SMask", "Mask"] {
            let pdf = buildClassicPdf(objects: [
                (1, Data("<< /Type /Catalog /Pages 2 0 R >>".utf8)),
                (2, Data("<< /Type /Pages /Kids [3 0 R] /Count 1 >>".utf8)),
                (3, Data("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>".utf8)),
                (4, makeImageObject(width: 32, height: 32, bpc: 8, stream: stream, extra: "")),
                (5, makeImageObject(width: 32, height: 32, bpc: 8, stream: stream, extra: "/\(key) 4 0 R"))
            ], rootObj: 1)
            XCTAssertEqual(try shrink(pdf).refusalReason, .unsupportedColorSpaceOrMask)
        }
        XCTAssertEqual(try shrink(fixture(), config: .init()).refusalReason, .noOversizedImages)
        XCTAssertFalse(FileManager.default.fileExists(atPath: output.path))
    }

    func testRejectsCalibratedAndProfiledImages() throws {
        for (space, n) in [("[/CalGray << /WhitePoint [1 1 1] >>]", 1), ("[/CalRGB << /WhitePoint [1 1 1] >>]", 3),
                           ("[/ICCBased 5 0 R]", 1), ("[/ICCBased 5 0 R]", 3), ("[/ICCBased 5 0 R]", 4)] {
            let raw = makeZlibStoredStream(Data(repeating: 88, count: 1024 * n))
            var image = makeImageObject(width: 32, height: 32, bpc: 8, stream: raw, extra: "")
            image.replaceSubrange(try XCTUnwrap(image.range(of: Data("/DeviceGray".utf8))), with: Data(space.utf8))
            let pdf = buildClassicPdf(objects: [
                (1, Data("<< /Type /Catalog /Pages 2 0 R >>".utf8)),
                (2, Data("<< /Type /Pages /Kids [3 0 R] /Count 1 >>".utf8)),
                (3, Data("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>".utf8)),
                (4, image), (5, Data("<< /N \(n) /Length 1 >>\nstream\nx\nendstream".utf8))
            ], rootObj: 1)
            XCTAssertEqual(try shrink(pdf).refusalReason, .unsupportedColorSpaceOrMask)
        }
    }

    func testPngPredictorProducesExpectedGraySamples() throws {
        var rows = Data()
        for _ in 0..<32 {
            rows.append(1) // Sub: constant gray after the first sample.
            rows.append(42)
            rows.append(Data(repeating: 0, count: 31))
        }
        let pdf = buildSingleImagePdf(width: 32, height: 32, bpc: 8, imageStream: makeZlibStoredStream(rows),
            extraDictEntries: "/DecodeParms << /Predictor 15 /Columns 32 >>", pageText: "PNG")
        XCTAssertTrue(try shrink(pdf).didPatch)
        let tail = try Data(contentsOf: output).dropFirst(pdf.count)
        let start = try XCTUnwrap(tail.range(of: Data("\nstream\n".utf8))).upperBound
        let end = try XCTUnwrap(tail.range(of: Data("\nendstream".utf8))).lowerBound
        XCTAssertEqual(PdfFlateCodec.decodeZlib(tail[start..<end], maxOutputBytes: 64), Data(repeating: 42, count: 64))
    }

    func testRejectsInvalidTrailerAndIndexWithoutPublishing() throws {
        let classic = fixture()
        let range = try XCTUnwrap(classic.range(of: Data("/Size 7".utf8)))
        for entry in ["/Size 1", "/Size \(Int.max)", "/Size 7 /XRefStm 1", "/Size 7 /Root 2 0 R"] {
            var bad = classic
            bad.replaceSubrange(range, with: Data(entry.utf8))
            XCTAssertEqual(try shrink(bad).refusalReason, .corruptOrUnsupportedStructure)
        }
        let stream = try buildXrefStreamPdf(width: 32, height: 32,
            imageStream: makeZlibStoredStream(Data(repeating: 42, count: 128)), pageText: "Index")
        let w = try XCTUnwrap(stream.range(of: Data("/W [1 4 1]".utf8)))
        for entry in ["/W [1 4 1] /Index [0 9 8 1]", "/W [1 4 1] /Index [1 9]", "/W [1 4 1] /Index /Bad",
                      "/W [0 0 0]", "/W [1 9 1]"] {
            var bad = stream
            bad.replaceSubrange(w, with: Data(entry.utf8))
            XCTAssertEqual(try shrink(bad).refusalReason, .corruptOrUnsupportedStructure)
        }
        XCTAssertFalse(FileManager.default.fileExists(atPath: output.path))
    }

    func testRejectsBadConfigAndAliasesWithoutChangingFiles() throws {
        var config = smallConfig
        config.maxEdgePx = .min
        XCTAssertFalse(try shrink(fixture(), config: config).didPatch)
        let pdf = fixture()
        try pdf.write(to: input)
        try FileManager.default.createSymbolicLink(at: output, withDestinationURL: input)
        let shrinker = PdfImageShrinker(config: smallConfig, budget: makeAmpleBudget())
        XCTAssertFalse(shrinker.shrink(inputURL: output, outputURL: input).didPatch)
        XCTAssertEqual(try Data(contentsOf: input), pdf)
        try FileManager.default.removeItem(at: output)
        try FileManager.default.linkItem(at: input, to: output)
        XCTAssertFalse(shrinker.shrink(inputURL: input, outputURL: output).didPatch)
        try FileManager.default.removeItem(at: output)
        try FileManager.default.createDirectory(at: output, withIntermediateDirectories: false)
        XCTAssertFalse(shrinker.shrink(inputURL: input, outputURL: output).didPatch)
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: tempDir.path).sorted(), ["input.pdf", "output.pdf"])
    }

    func testVerificationFailurePreservesPreviousOutput() throws {
        let pdf = fixture(), previous = Data("previous output".utf8)
        try pdf.write(to: input)
        try previous.write(to: output)
        var trailer = PdfTrailerPatchMetadata()
        trailer.size = 7
        trailer.rootReference = "1 0 R"
        trailer.previousStartXref = 1 // Deliberately point into the header.
        let patch = PdfImagePatch(objectNumber: 5, width: 8, height: 8, isGrayscale: true,
                                  streamData: makeZlibStoredStream(Data(repeating: 0, count: 64)))
        XCTAssertThrowsError(try PdfIncrementalPatcher.apply(originalURL: input, outputURL: output,
            original: pdf, patches: [patch], trailer: trailer)) { error in
            guard case PdfPatchError.verificationFailed = error else { return XCTFail("Unexpected error \(error)") }
        }
        XCTAssertEqual(try Data(contentsOf: output), previous)
        XCTAssertEqual(try Data(contentsOf: input), pdf)
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: tempDir.path).count, 2)
    }

    func testExactInflationAndChecksumsOnSlicedData() throws {
        let raw = Data(repeating: 42, count: 65_536)
        let encoded = try XCTUnwrap(PdfFlateCodec.encodeZlib(raw))
        var sliced = (Data([0]) + encoded).dropFirst()
        XCTAssertEqual(PdfFlateCodec.decodeZlib(sliced, maxOutputBytes: raw.count), raw)
        XCTAssertNil(PdfFlateCodec.decodeZlib(sliced, maxOutputBytes: raw.count - 1))
        sliced[sliced.endIndex - 1] ^= 1
        XCTAssertNil(PdfFlateCodec.decodeZlib(sliced, maxOutputBytes: raw.count))
        for count in [1023, 1025, 1056] {
            XCTAssertEqual(try shrink(fixture(count: count)).refusalReason, .corruptOrUnsupportedStructure)
        }
    }

    func testShrinkXrefStreamAndObjectStreamPdf() throws {
        let storedZlib = makeZlibStoredStream(Data(repeating: 0xAA, count: 128))
        let pdf = try buildXrefStreamPdf(width: 32, height: 32, imageStream: storedZlib, pageText: "XRefStream Page")
        let report = try shrink(pdf)
        XCTAssertTrue(report.didPatch, "Refusal: \(String(describing: report.refusalReason))")
        XCTAssertEqual(report.shrunkImageCount, 1)

        let adapter = try ApplePdfKitAdapter(url: output, budget: makeAmpleBudget())
        XCTAssertEqual(adapter.pageCount, 1)
        XCTAssertTrue(adapter.extractFullPageText(at: 0).contains("XRefStream Page"))
        let img = try XCTUnwrap(inspectFirstPageImage(at: output, name: "Im0"))
        XCTAssertEqual(img.width, 8)
        let again = try Data(contentsOf: output)
        XCTAssertEqual(try shrink(again).refusalReason, .noOversizedImages)
        for change in ["/Length 1 0 R", "/Length 2 0 R"] {
            let bad = try buildXrefStreamPdf(width: 32, height: 32, imageStream: storedZlib,
                pageText: "cycle", objectLength: change)
            XCTAssertEqual(try shrink(bad).refusalReason, .corruptOrUnsupportedStructure)
        }
    }

    func testShrinkRefusesDamagedAndHostileInputs() throws {

        // 1. Truncated file
        XCTAssertFalse(try shrink(Data("%PDF-1.7\n1 0 obj".utf8)).didPatch)

        // 2. Wrong xref offsets
        var badOffsetPdf = Data("%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n".utf8)
        let badXrefOff = badOffsetPdf.count
        badOffsetPdf.append(Data("xref\n0 2\n0000000000 65535 f \n0000000020 00000 n \ntrailer << /Size 2 /Root 1 0 R >>\nstartxref\n\(badXrefOff)\n%%EOF\n".utf8))
        let rBadOff = try shrink(badOffsetPdf)
        XCTAssertFalse(rBadOff.didPatch)
        XCTAssertEqual(rBadOff.refusalReason, .corruptOrUnsupportedStructure)

        // 3. /Prev loop (xref1 -> xref2 -> xref1)
        var loopBytes = Data("%PDF-1.7\n".utf8)
        let xref1Off = loopBytes.count
        let xref1Placeholder = "xref\n0 1\n0000000000 65535 f \ntrailer << /Size 1 /Root 1 0 R /Prev "
        let xref2Off = xref1Off + xref1Placeholder.utf8.count + 10 + " >>\n".utf8.count
        let xref1 = xref1Placeholder + String(format: "%010lld", Int64(xref2Off)) + " >>\n"
        loopBytes.append(Data(xref1.utf8))
        XCTAssertEqual(loopBytes.count, xref2Off)
        let xref2 = "xref\n0 1\n0000000000 65535 f \ntrailer << /Size 1 /Root 1 0 R /Prev \(xref1Off) >>\nstartxref\n\(xref2Off)\n%%EOF\n"
        loopBytes.append(Data(xref2.utf8))
        let rLoop = try shrink(loopBytes)
        XCTAssertFalse(rLoop.didPatch)
        XCTAssertEqual(rLoop.refusalReason, .corruptOrUnsupportedStructure)

        // 3b. Page tree cycle (/Pages -> /Kids -> itself)
        let pageLoopPdf = buildClassicPdf(objects: [
            (1, Data("<< /Type /Catalog /Pages 2 0 R >>".utf8)),
            (2, Data("<< /Type /Pages /Kids [2 0 R] /Count 1 >>".utf8))
        ], rootObj: 1)
        let rPageLoop = try shrink(pageLoopPdf)
        XCTAssertFalse(rPageLoop.didPatch)
        XCTAssertEqual(rPageLoop.refusalReason, .pageTreeLoop)

        // 4. Huge declared dimensions / length
        let hugePdf = buildClassicPdf(objects: [
            (1, Data("<< /Type /Catalog /Pages 2 0 R >>".utf8)),
            (2, Data("<< /Type /Pages /Kids [3 0 R] /Count 1 >>".utf8)),
            (3, Data("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>".utf8)),
            (4, Data("<< /Type /XObject /Subtype /Image /Width 500000 /Height 500000 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode /Length 9999999999 >>\nstream\nabc\nendstream".utf8))
        ], rootObj: 1)
        let rHuge = try shrink(hugePdf)
        XCTAssertFalse(rHuge.didPatch)
        XCTAssertEqual(rHuge.refusalReason, .corruptOrUnsupportedStructure)

        // 5. Flate bomb (high-compression zeros exceeding expected decompressed size for a small declared XRef stream)
        let bombRaw = Data(repeating: 0, count: 8192)
        let bombZlib = try XCTUnwrap(PdfFlateCodec.encodeZlib(bombRaw))
        var bombPdf = Data("%PDF-1.5\n".utf8)
        let bombXrefOff = bombPdf.count
        bombPdf.append(Data("1 0 obj\n<< /Type /XRef /Size 2 /W [1 2 0] /Filter /FlateDecode /Length \(bombZlib.count) >>\nstream\n".utf8))
        bombPdf.append(bombZlib)
        bombPdf.append(Data("\nendstream\nendobj\nstartxref\n\(bombXrefOff)\n%%EOF\n".utf8))
        let rBomb = try shrink(bombPdf)
        XCTAssertFalse(rBomb.didPatch)
        XCTAssertEqual(rBomb.refusalReason, .corruptOrUnsupportedStructure)

        // 6. Low-memory gate refusal
        let lowShrinker = PdfImageShrinker(budget: makeLowMemoryBudget())
        let rLow = lowShrinker.shrink(inputURL: input, outputURL: output)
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
            out.append(raw[(raw.startIndex + offset)..<(raw.startIndex + offset + len)])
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

    private func buildXrefStreamPdf(width: Int, height: Int, imageStream: Data, pageText: String, objectLength: String? = nil) throws -> Data {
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
        let length = objectLength ?? "/Length \(objStmZlib.count)"
        var stmBody = Data("<< /Type /ObjStm /N 2 /First \(header.utf8.count) /Filter /FlateDecode \(length) >>\nstream\n".utf8)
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

    private func inspectFirstPageImage(at url: URL, name: String, page: Int = 1) -> (width: Int, height: Int, length: Int)? {
        guard let doc = CGPDFDocument(url as CFURL),
              let page = doc.page(at: page),
              let pageDict = page.dictionary
        else { return nil }
        defer { withExtendedLifetime(doc) {} }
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
