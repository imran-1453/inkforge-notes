import Compression
import CoreGraphics
import Foundation
import PDFKit

public struct PdfImagePatch: Sendable {
    public let objectNumber: Int
    public let width: Int
    public let height: Int
    public let isGrayscale: Bool
    public let streamData: Data

    public init(objectNumber: Int, width: Int, height: Int, isGrayscale: Bool, streamData: Data) {
        self.objectNumber = objectNumber
        self.width = width
        self.height = height
        self.isGrayscale = isGrayscale
        self.streamData = streamData
    }
}

public struct PdfTrailerPatchMetadata: Sendable {
    public let previousStartXref: Int
    public let size: Int
    public let rootReference: String
    public let infoReference: String?
    public let useXrefStream: Bool

    public init(
        previousStartXref: Int,
        size: Int,
        rootReference: String,
        infoReference: String? = nil,
        useXrefStream: Bool = false
    ) {
        self.previousStartXref = previousStartXref
        self.size = size
        self.rootReference = rootReference
        self.infoReference = infoReference
        self.useXrefStream = useXrefStream
    }
}

public enum PdfPatchError: Error, Sendable, Equatable {
    case invalidArguments
    case writeFailed
    case verificationFailed
}

/// Appends patched image XObjects as a PDF incremental update onto a new file, leaving the
/// original file untouched, and smoke-verifies the result with `PDFDocument` and `CGPDFDocument`.
public enum PdfIncrementalPatcher {
    private static let copyChunkBytes = 1024 * 1024

    public static func apply(
        originalURL: URL,
        outputURL: URL,
        patches: [PdfImagePatch],
        trailer: PdfTrailerPatchMetadata
    ) throws -> Int {
        guard originalURL.standardizedFileURL != outputURL.standardizedFileURL,
              !patches.isEmpty,
              trailer.previousStartXref >= 0,
              trailer.size > 0
        else { throw PdfPatchError.invalidArguments }

        let fm = FileManager.default
        let parentDir = outputURL.deletingLastPathComponent()
        try fm.createDirectory(at: parentDir, withIntermediateDirectories: true)
        let tempURL = parentDir.appendingPathComponent(".inkforge-pdf-patch-\(UUID().uuidString).tmp")
        defer { try? fm.removeItem(at: tempURL) }

        guard fm.createFile(atPath: tempURL.path(percentEncoded: false), contents: nil) else {
            throw PdfPatchError.writeFailed
        }

        let finalBytes: Int
        do {
            let reader = try FileHandle(forReadingFrom: originalURL)
            defer { try? reader.close() }
            let writer = try FileHandle(forWritingTo: tempURL)
            defer { try? writer.close() }

            var cursor = 0
            while true {
                guard let chunk = try reader.read(upToCount: copyChunkBytes), !chunk.isEmpty else { break }
                try writer.write(contentsOf: chunk)
                cursor += chunk.count
            }

            func writeData(_ data: Data) throws {
                try writer.write(contentsOf: data)
                cursor += data.count
            }
            func writeASCII(_ string: String) throws {
                try writeData(Data(string.utf8))
            }

            try writeASCII("\n")

            let sortedPatches = patches.sorted { $0.objectNumber < $1.objectNumber }
            var patchedOffsets: [(objNum: Int, offset: Int)] = []
            patchedOffsets.reserveCapacity(sortedPatches.count)

            for patch in sortedPatches {
                let offset = cursor
                patchedOffsets.append((patch.objectNumber, offset))
                let colorSpace = patch.isGrayscale ? "/DeviceGray" : "/DeviceRGB"
                let filter = patch.isGrayscale ? "/FlateDecode" : "/DCTDecode"
                let header = """
                \(patch.objectNumber) 0 obj
                << /Type /XObject /Subtype /Image /Width \(patch.width) /Height \(patch.height) /ColorSpace \(colorSpace) /BitsPerComponent 8 /Filter \(filter) /Length \(patch.streamData.count) >>
                stream\n
                """
                try writeASCII(header)
                try writeData(patch.streamData)
                try writeASCII("\nendstream\nendobj\n")
            }

            let newXrefOffset = cursor
            let maxPatchedObj = sortedPatches.last?.objectNumber ?? 0
            let infoEntry = trailer.infoReference.map { " /Info \($0)" } ?? ""

            if trailer.useXrefStream {
                let xrefObjNum = max(trailer.size, maxPatchedObj + 1)
                let newSize = xrefObjNum + 1
                var entries = patchedOffsets
                entries.append((xrefObjNum, newXrefOffset))
                entries.sort { $0.objNum < $1.objNum }

                let runs = contiguousRuns(entries)
                let use64BitOffset = entries.contains { $0.offset > Int(UInt32.max) }
                let offsetWidth = use64BitOffset ? 8 : 4
                var indexTokens: [String] = []
                var streamBytes = Data()
                streamBytes.reserveCapacity(entries.count * (1 + offsetWidth))
                for run in runs {
                    indexTokens.append("\(run.firstObj) \(run.offsets.count)")
                    for offset in run.offsets {
                        streamBytes.append(1) // type 1: uncompressed object
                        if use64BitOffset {
                            var big = UInt64(offset).bigEndian
                            withUnsafeBytes(of: &big) { streamBytes.append(contentsOf: $0) }
                        } else {
                            var big = UInt32(offset).bigEndian
                            withUnsafeBytes(of: &big) { streamBytes.append(contentsOf: $0) }
                        }
                    }
                }
                let indexStr = indexTokens.joined(separator: " ")
                let xrefHeader = """
                \(xrefObjNum) 0 obj
                << /Type /XRef /Size \(newSize) /Root \(trailer.rootReference)\(infoEntry) /Prev \(trailer.previousStartXref) /W [1 \(offsetWidth) 0] /Index [\(indexStr)] /Length \(streamBytes.count) >>
                stream\n
                """
                try writeASCII(xrefHeader)
                try writeData(streamBytes)
                try writeASCII("\nendstream\nendobj\nstartxref\n\(newXrefOffset)\n%%EOF\n")
            } else {
                let newSize = max(trailer.size, maxPatchedObj + 1)
                try writeASCII("xref\n")
                for run in contiguousRuns(patchedOffsets) {
                    try writeASCII("\(run.firstObj) \(run.offsets.count)\n")
                    for offset in run.offsets {
                        let line = String(format: "%010lld 00000 n \n", Int64(offset))
                        try writeASCII(line)
                    }
                }
                let trailerText = """
                trailer
                << /Size \(newSize) /Root \(trailer.rootReference)\(infoEntry) /Prev \(trailer.previousStartXref) >>
                startxref
                \(newXrefOffset)
                %%EOF\n
                """
                try writeASCII(trailerText)
            }
            try writer.synchronize()
            finalBytes = cursor
        } catch {
            throw PdfPatchError.writeFailed
        }

        guard verifyPatchedPdf(originalURL: originalURL, candidateURL: tempURL) else {
            throw PdfPatchError.verificationFailed
        }

        if fm.fileExists(atPath: outputURL.path(percentEncoded: false)) {
            _ = try fm.replaceItemAt(outputURL, withItemAt: tempURL)
        } else {
            try fm.moveItem(at: tempURL, to: outputURL)
        }
        return finalBytes
    }

    private static func contiguousRuns(_ entries: [(objNum: Int, offset: Int)]) -> [(firstObj: Int, offsets: [Int])] {
        var runs: [(firstObj: Int, offsets: [Int])] = []
        for entry in entries {
            if let last = runs.last, last.firstObj + last.offsets.count == entry.objNum {
                runs[runs.count - 1].offsets.append(entry.offset)
            } else {
                runs.append((entry.objNum, [entry.offset]))
            }
        }
        return runs
    }

    private static func verifyPatchedPdf(originalURL: URL, candidateURL: URL) -> Bool {
        guard let origPdf = PDFDocument(url: originalURL),
              let patchedPdf = PDFDocument(url: candidateURL),
              let cgDoc = CGPDFDocument(candidateURL as CFURL),
              !origPdf.isLocked, !patchedPdf.isLocked
        else { return false }

        let pageCount = origPdf.pageCount
        guard pageCount > 0,
              patchedPdf.pageCount == pageCount,
              cgDoc.numberOfPages == pageCount,
              cgDoc.page(at: 1) != nil
        else { return false }

        let sampleIndices: [Int]
        if pageCount <= 20 {
            sampleIndices = Array(0..<pageCount)
        } else {
            let mid = pageCount / 2
            var indices = Set(0..<10)
            indices.formUnion((mid - 2)...(mid + 2))
            indices.formUnion((pageCount - 5)..<pageCount)
            sampleIndices = indices.sorted()
        }

        for idx in sampleIndices {
            guard let origPage = origPdf.page(at: idx),
                  let patchedPage = patchedPdf.page(at: idx)
            else { return false }
            let origTokens = normalizedTextTokens(origPage.string)
            let patchedTokens = normalizedTextTokens(patchedPage.string)
            if origTokens != patchedTokens { return false }
        }
        return true
    }

    private static func normalizedTextTokens(_ text: String?) -> [String] {
        (text ?? "").components(separatedBy: .whitespacesAndNewlines).filter { !$0.isEmpty }
    }
}

// MARK: - RFC 1950 Zlib (/FlateDecode) & PNG Predictor Helpers

enum PdfFlateCodec {
    private static let scratchBytes = 64 * 1024

    /// Streaming RFC 1950 zlib inflate with a strict upper bound on emitted bytes (Flate-bomb guard).
    static func decodeZlibStreaming(
        _ input: Data,
        maxOutputBytes: Int,
        onChunk: (UnsafeBufferPointer<UInt8>) -> Bool
    ) -> Bool {
        guard input.count >= 6, maxOutputBytes >= 0 else { return false }
        let cmf = input[input.startIndex]
        let flg = input[input.index(after: input.startIndex)]
        // RFC 1950: CM == 8 (deflate), CINFO <= 7, header checksum mod 31 == 0, no preset dict.
        guard (cmf & 0x0F) == 8,
              (cmf >> 4) <= 7,
              (UInt16(cmf) * 256 + UInt16(flg)) % 31 == 0,
              (flg & 0x20) == 0
        else { return false }

        let streamPtr = UnsafeMutablePointer<compression_stream>.allocate(capacity: 1)
        defer { streamPtr.deallocate() }
        guard compression_stream_init(streamPtr, COMPRESSION_STREAM_DECODE, COMPRESSION_ZLIB) != COMPRESSION_STATUS_ERROR else {
            return false
        }
        defer { compression_stream_destroy(streamPtr) }

        var dst = [UInt8](repeating: 0, count: scratchBytes)
        var totalOut = 0

        return input.withUnsafeBytes { rawSrc -> Bool in
            guard let srcBase = rawSrc.bindMemory(to: UInt8.self).baseAddress else { return false }
            streamPtr.pointee.src_ptr = srcBase.advanced(by: 2)
            streamPtr.pointee.src_size = input.count - 2

            return dst.withUnsafeMutableBufferPointer { dstBuf -> Bool in
                guard let dstBase = dstBuf.baseAddress else { return false }
                while true {
                    streamPtr.pointee.dst_ptr = dstBase
                    streamPtr.pointee.dst_size = scratchBytes
                    let status = compression_stream_process(streamPtr, 0)
                    let produced = scratchBytes - streamPtr.pointee.dst_size
                    if produced > 0 {
                        totalOut += produced
                        if totalOut > maxOutputBytes { return false }
                        let chunk = UnsafeBufferPointer(start: dstBase, count: produced)
                        if !onChunk(chunk) { return false }
                    }
                    switch status {
                    case COMPRESSION_STATUS_OK:
                        if produced == 0 && streamPtr.pointee.src_size == 0 { return false }
                    case COMPRESSION_STATUS_END:
                        return true
                    default:
                        return false
                    }
                }
            }
        }
    }

    static func decodeZlib(_ input: Data, maxOutputBytes: Int) -> Data? {
        var result = Data()
        result.reserveCapacity(min(input.count * 2, min(maxOutputBytes, 1024 * 1024)))
        let ok = decodeZlibStreaming(input, maxOutputBytes: maxOutputBytes) { chunk in
            result.append(chunk)
            return true
        }
        return ok ? result : nil
    }

    /// Encodes `raw` as a standards-compliant RFC 1950 zlib stream (`78 9C` + deflate + Adler-32).
    static func encodeZlib(_ raw: Data) -> Data? {
        let streamPtr = UnsafeMutablePointer<compression_stream>.allocate(capacity: 1)
        defer { streamPtr.deallocate() }
        guard compression_stream_init(streamPtr, COMPRESSION_STREAM_ENCODE, COMPRESSION_ZLIB) != COMPRESSION_STATUS_ERROR else {
            return nil
        }
        defer { compression_stream_destroy(streamPtr) }

        var output = Data([0x78, 0x9C])
        output.reserveCapacity(raw.count / 2 + 64)
        var dst = [UInt8](repeating: 0, count: scratchBytes)

        let encoded: Bool = raw.withUnsafeBytes { rawSrc in
            let srcPtr = rawSrc.bindMemory(to: UInt8.self).baseAddress
            return dst.withUnsafeMutableBufferPointer { dstBuf -> Bool in
                guard let dstBase = dstBuf.baseAddress else { return false }
                streamPtr.pointee.src_ptr = srcPtr ?? UnsafePointer(dstBase)
                streamPtr.pointee.src_size = raw.count
                while true {
                    streamPtr.pointee.dst_ptr = dstBase
                    streamPtr.pointee.dst_size = scratchBytes
                    let status = compression_stream_process(streamPtr, Int32(COMPRESSION_STREAM_FINALIZE.rawValue))
                    let produced = scratchBytes - streamPtr.pointee.dst_size
                    if produced > 0 { output.append(dstBase, count: produced) }
                    switch status {
                    case COMPRESSION_STATUS_OK: continue
                    case COMPRESSION_STATUS_END: return true
                    default: return false
                    }
                }
            }
        }
        guard encoded else { return nil }

        var adler = adler32(raw).bigEndian
        withUnsafeBytes(of: &adler) { output.append(contentsOf: $0) }
        return output
    }

    static func adler32(_ data: Data) -> UInt32 {
        var s1: UInt32 = 1
        var s2: UInt32 = 0
        for byte in data {
            s1 += UInt32(byte)
            if s1 >= 65521 { s1 -= 65521 }
            s2 += s1
            if s2 >= 65521 { s2 -= 65521 }
        }
        return (s2 << 16) | s1
    }

    /// Reverses PDF PNG predictor filtering (Predictor 10..15) in-place onto `outRow`.
    static func unfilterPngRow(
        filterByte: UInt8,
        srcRow: UnsafeBufferPointer<UInt8>,
        prevRow: [UInt8],
        bytesPerPixel: Int,
        outRow: inout [UInt8]
    ) -> Bool {
        let count = srcRow.count
        guard outRow.count == count, prevRow.count == count, bytesPerPixel >= 1 else { return false }
        switch filterByte {
        case 0: // None
            for i in 0..<count { outRow[i] = srcRow[i] }
        case 1: // Sub
            for i in 0..<count {
                let left = i >= bytesPerPixel ? outRow[i - bytesPerPixel] : 0
                outRow[i] = srcRow[i] &+ left
            }
        case 2: // Up
            for i in 0..<count { outRow[i] = srcRow[i] &+ prevRow[i] }
        case 3: // Average
            for i in 0..<count {
                let left = i >= bytesPerPixel ? Int(outRow[i - bytesPerPixel]) : 0
                let up = Int(prevRow[i])
                outRow[i] = srcRow[i] &+ UInt8((left + up) >> 1)
            }
        case 4: // Paeth
            for i in 0..<count {
                let a = i >= bytesPerPixel ? Int(outRow[i - bytesPerPixel]) : 0
                let b = Int(prevRow[i])
                let c = i >= bytesPerPixel ? Int(prevRow[i - bytesPerPixel]) : 0
                let p = a + b - c
                let pa = abs(p - a), pb = abs(p - b), pc = abs(p - c)
                let pred = (pa <= pb && pa <= pc) ? a : (pb <= pc ? b : c)
                outRow[i] = srcRow[i] &+ UInt8(pred)
            }
        default:
            return false
        }
        return true
    }

    static func decodePngPredictorData(_ filtered: Data, rowBytes: Int, bytesPerPixel: Int) -> Data? {
        guard rowBytes > 0, bytesPerPixel >= 1 else { return nil }
        let stride = rowBytes + 1
        guard filtered.count % stride == 0 else { return nil }
        let rowCount = filtered.count / stride
        var out = Data(capacity: rowCount * rowBytes)
        var prev = [UInt8](repeating: 0, count: rowBytes)
        var curr = [UInt8](repeating: 0, count: rowBytes)

        let ok = filtered.withUnsafeBytes { raw -> Bool in
            guard let base = raw.bindMemory(to: UInt8.self).baseAddress else { return rowCount == 0 }
            for row in 0..<rowCount {
                let rowStart = row * stride
                let filter = base[rowStart]
                let slice = UnsafeBufferPointer(start: base.advanced(by: rowStart + 1), count: rowBytes)
                guard unfilterPngRow(filterByte: filter, srcRow: slice, prevRow: prev, bytesPerPixel: bytesPerPixel, outRow: &curr) else {
                    return false
                }
                out.append(contentsOf: curr)
                swap(&prev, &curr)
            }
            return true
        }
        return ok ? out : nil
    }
}
