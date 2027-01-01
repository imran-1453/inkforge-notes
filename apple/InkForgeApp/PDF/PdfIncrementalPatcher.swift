import Compression
import CoreGraphics
import Foundation
import Darwin

struct PdfImagePatch {
    let objectNumber: Int
    let width: Int
    let height: Int
    let isGrayscale: Bool
    let streamData: Data
}

struct PdfTrailerPatchMetadata {
    var previousStartXref = 0
    var size = 0
    var rootReference = ""
    var infoReference: String?
    var fileID: String?
    var useXrefStream = false
}

enum PdfPatchError: Error {
    case invalidArguments, writeFailed, verificationFailed
}

/// Only the validated reader supplies object numbers, references and stream bytes.
enum PdfIncrementalPatcher {
    static func apply(originalURL: URL, outputURL: URL, original: Data, patches: [PdfImagePatch],
                      trailer: PdfTrailerPatchMetadata) throws -> Int {
        let fm = FileManager.default
        let src = originalURL.resolvingSymlinksInPath().path
        let dst = outputURL.resolvingSymlinksInPath().path
        let source = try fm.attributesOfItem(atPath: src)
        if fm.fileExists(atPath: dst) {
            let destination = try fm.attributesOfItem(atPath: dst)
            guard source[.systemNumber] as? NSNumber != destination[.systemNumber] as? NSNumber ||
                  source[.systemFileNumber] as? NSNumber != destination[.systemFileNumber] as? NSNumber
            else { throw PdfPatchError.invalidArguments }
        }
        guard !patches.isEmpty, patches.count <= 512, (1...200_001).contains(trailer.size),
              original.count <= 512 * 1024 * 1024, original.indices.contains(trailer.previousStartXref)
        else { throw PdfPatchError.invalidArguments }

        let dir = outputURL.deletingLastPathComponent()
        try fm.createDirectory(at: dir, withIntermediateDirectories: true)
        let temp = dir.appendingPathComponent(".inkforge-pdf-\(UUID().uuidString).tmp")
        try Data().write(to: temp, options: .withoutOverwriting)
        defer { try? fm.removeItem(at: temp) }
        let writer = try FileHandle(forWritingTo: temp)
        defer { try? writer.close() }
        var cursor = 0
        func write(_ bytes: Data) throws {
            guard bytes.count <= Int(UInt32.max) - cursor else { throw PdfPatchError.invalidArguments }
            try writer.write(contentsOf: bytes)
            cursor += bytes.count
        }
        func ascii(_ text: String) throws { try write(Data(text.utf8)) }

        for start in stride(from: 0, to: original.count, by: 1 << 20) {
            try Task.checkCancellation()
            try write(original[start..<min(start + (1 << 20), original.count)])
        }
        try ascii("\n")
        var offsets: [(Int, Int)] = []
        for patch in patches {
            try Task.checkCancellation()
            guard patch.objectNumber > (offsets.last?.0 ?? 0), patch.objectNumber < trailer.size,
                  (1...16_384).contains(patch.width), (1...16_384).contains(patch.height),
                  !patch.streamData.isEmpty else { throw PdfPatchError.invalidArguments }
            offsets.append((patch.objectNumber, cursor))
            let space = patch.isGrayscale ? "/DeviceGray" : "/DeviceRGB"
            let filter = patch.isGrayscale ? "/FlateDecode" : "/DCTDecode"
            try ascii("\(patch.objectNumber) 0 obj\n<< /Type /XObject /Subtype /Image /Width \(patch.width) /Height \(patch.height)")
            try ascii(" /ColorSpace \(space) /BitsPerComponent 8 /Filter \(filter) /Length \(patch.streamData.count) >>\nstream\n")
            try write(patch.streamData)
            try ascii("\nendstream\nendobj\n")
        }

        let start = cursor
        var fields = "/Root \(trailer.rootReference) /Prev \(trailer.previousStartXref)"
        if let info = trailer.infoReference { fields += " /Info \(info)" }
        if let id = trailer.fileID {
            let revision = UUID().uuidString.replacingOccurrences(of: "-", with: "")
            fields += " /ID [<\(id)> <\(revision)>]"
        }
        if trailer.useXrefStream {
            offsets.append((trailer.size, start))
            let index = offsets.map { "\($0.0) 1" }.joined(separator: " ")
            var bytes = Data()
            for (_, offset) in offsets {
                bytes.append(1)
                var big = UInt32(offset).bigEndian
                withUnsafeBytes(of: &big) { bytes.append(contentsOf: $0) }
            }
            try ascii("\(trailer.size) 0 obj\n<< /Type /XRef /Size \(trailer.size + 1) \(fields)")
            try ascii(" /W [1 4 0] /Index [\(index)] /Length \(bytes.count) >>\nstream\n")
            try write(bytes)
            try ascii("\nendstream\nendobj\n")
        } else {
            try ascii("xref\n")
            for (number, offset) in offsets {
                try ascii("\(number) 1\n" + String(format: "%010lld 00000 n \n", Int64(offset)))
            }
            try ascii("trailer\n<< /Size \(trailer.size) \(fields) >>\n")
        }
        try ascii("startxref\n\(start)\n%%EOF\n")
        try writer.synchronize()
        try writer.close()

        try Task.checkCancellation()
        guard let result = try? Data(contentsOf: temp, options: .alwaysMapped), result.count == cursor,
              result.prefix(original.count) == original,
              PdfImageShrinker.verify(result, start: start, previous: trailer, patches: patches),
              samePages(originalURL, temp) else { throw PdfPatchError.verificationFailed }
        // Both paths are in the destination directory. Existing readers keep the old inode.
        guard Darwin.rename(temp.path, outputURL.path) == 0 else { throw PdfPatchError.writeFailed }
        return cursor
    }

    private static func samePages(_ original: URL, _ result: URL) -> Bool {
        guard let before = CGPDFDocument(original as CFURL), let after = CGPDFDocument(result as CFURL),
              !before.isEncrypted, !after.isEncrypted, (1...50_000).contains(before.numberOfPages),
              before.numberOfPages == after.numberOfPages else { return false }
        let count = before.numberOfPages
        // Avoid extracting unbounded strings from arbitrary page content streams.
        for index in Set([1, (count + 1) / 2, count]) {
            guard let a = before.page(at: index), let b = after.page(at: index),
                  a.rotationAngle == b.rotationAngle, a.getBoxRect(.mediaBox) == b.getBoxRect(.mediaBox),
                  a.getBoxRect(.cropBox) == b.getBoxRect(.cropBox) else { return false }
        }
        return true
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
        guard input.count > 6, maxOutputBytes >= 0 else { return false }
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
            streamPtr.pointee.src_size = input.count - 6
            let checksum = input.suffix(4).reduce(UInt32(0)) { ($0 << 8) | UInt32($1) }
            var adler: UInt32 = 1

            return dst.withUnsafeMutableBufferPointer { dstBuf -> Bool in
                guard let dstBase = dstBuf.baseAddress else { return false }
                while true {
                    streamPtr.pointee.dst_ptr = dstBase
                    streamPtr.pointee.dst_size = scratchBytes
                    let before = streamPtr.pointee.src_size
                    let status = compression_stream_process(streamPtr, Int32(COMPRESSION_STREAM_FINALIZE.rawValue))
                    let produced = scratchBytes - streamPtr.pointee.dst_size
                    if produced > 0 {
                        guard produced <= maxOutputBytes - totalOut else { return false }
                        totalOut += produced
                        let chunk = UnsafeBufferPointer(start: dstBase, count: produced)
                        adler = adler32(chunk, initial: adler)
                        if !onChunk(chunk) { return false }
                    }
                    switch status {
                    case COMPRESSION_STATUS_OK:
                        if produced == 0 && streamPtr.pointee.src_size == before { return false }
                    case COMPRESSION_STATUS_END:
                        return streamPtr.pointee.src_size == 0 && adler == checksum
                    default:
                        return false
                    }
                }
            }
        }
    }

    static func decodeZlib(_ input: Data, maxOutputBytes: Int) -> Data? {
        var result = Data()
        guard maxOutputBytes >= 0 else { return nil }
        let ok = decodeZlibStreaming(input, maxOutputBytes: maxOutputBytes) { chunk in
            result.append(contentsOf: chunk)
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
                    let before = streamPtr.pointee.src_size
                    let status = compression_stream_process(streamPtr, Int32(COMPRESSION_STREAM_FINALIZE.rawValue))
                    let produced = scratchBytes - streamPtr.pointee.dst_size
                    if produced > 0 { output.append(dstBase, count: produced) }
                    switch status {
                    case COMPRESSION_STATUS_OK:
                        if produced == 0 && before == streamPtr.pointee.src_size { return false }
                    case COMPRESSION_STATUS_END: return streamPtr.pointee.src_size == 0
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

    static func adler32<S: Sequence>(_ data: S, initial: UInt32 = 1) -> UInt32 where S.Element == UInt8 {
        var s1 = initial & 0xffff
        var s2 = initial >> 16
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
        guard rowBytes > 0, rowBytes < filtered.count, bytesPerPixel >= 1 else { return nil }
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
