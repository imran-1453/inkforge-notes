import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

public struct PdfImageShrinkConfig: Sendable, Equatable {
    public var maxPixelArea: Int = 16_000_000
    public var triggerPixelArea: Int = 4_000_000
    public var maxEdgePx: Int = 4096
    public var jpegQuality: CGFloat = 0.82
    public var maxIncrementalPatches: Int = 512

    public init() {}
}

public enum PdfShrinkRefusalReason: String, Sendable, Equatable {
    case encryptedOrNoTrailer
    case lowMemory
    case notGenerationZero
    case pageTreeLoop
    case unsupportedColorSpaceOrMask
    case noOversizedImages
    case corruptOrUnsupportedStructure
    case verificationFailed
}

public struct PdfShrinkReport: Sendable, Equatable {
    public let didPatch: Bool
    public let shrunkImageCount: Int
    public let originalBytes: Int
    public let outputBytes: Int
    public let refusalReason: PdfShrinkRefusalReason?

    public init(
        didPatch: Bool,
        shrunkImageCount: Int,
        originalBytes: Int,
        outputBytes: Int,
        refusalReason: PdfShrinkRefusalReason?
    ) {
        self.didPatch = didPatch
        self.shrunkImageCount = shrunkImageCount
        self.originalBytes = originalBytes
        self.outputBytes = outputBytes
        self.refusalReason = refusalReason
    }
}

/// Scans an untrusted PDF via memory-mapped I/O, downscales oversized raster `/Image` XObjects
/// under strict memory/CPU bounds, and appends an incremental update to a new output file.
public struct PdfImageShrinker: Sendable {
    public let config: PdfImageShrinkConfig
    private let budget: PdfMemoryBudget

    public init(config: PdfImageShrinkConfig = PdfImageShrinkConfig(), budget: PdfMemoryBudget = PdfMemoryBudget()) {
        self.config = config
        self.budget = budget
    }

    /// Shrinks oversized images from `inputURL` into a new `outputURL`.
    /// Never modifies `inputURL`; on any refusal or verification failure, keeps `inputURL` intact.
    public func shrink(inputURL: URL, outputURL: URL) -> PdfShrinkReport {
        let originalBytes = (try? inputURL.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0
        func refuse(_ reason: PdfShrinkRefusalReason) -> PdfShrinkReport {
            PdfShrinkReport(didPatch: false, shrunkImageCount: 0, originalBytes: originalBytes, outputBytes: originalBytes, refusalReason: reason)
        }

        guard inputURL.isFileURL, outputURL.isFileURL,
              inputURL.resolvingSymlinksInPath() != outputURL.resolvingSymlinksInPath(),
              (1...16_384).contains(config.maxEdgePx), (1...100_000_000).contains(config.maxPixelArea),
              (0...1).contains(config.jpegQuality), (1...512).contains(config.maxIncrementalPatches),
              config.triggerPixelArea >= 0 else {
            return refuse(.corruptOrUnsupportedStructure)
        }
        if budget.isLowMemory { return refuse(.lowMemory) }
        guard originalBytes > 0, originalBytes <= 512 * 1024 * 1024,
              (try? inputURL.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile) == true,
              let data = try? Data(contentsOf: inputURL, options: [.alwaysMapped]),
              data.count == originalBytes
        else { return refuse(.corruptOrUnsupportedStructure) }

        do {
            let parser = try PdfStructureReader(data: data)
            if let reason = parser.validatePageTree() { return refuse(reason) }
            var patches: [PdfImagePatch] = []
            var reason = PdfShrinkRefusalReason.noOversizedImages
            var remainingPixels = 200_000_000
            var remainingBytes = 32 * 1024 * 1024
            let (images, masks) = try parser.imageObjects()
            for number in images {
                try Task.checkCancellation()
                if patches.count >= config.maxIncrementalPatches { break }
                if budget.isLowMemory { return refuse(.lowMemory) }
                guard case let .uncompressed(offset, gen) = parser.xref[number] else { continue }
                guard gen == 0 else { reason = .notGenerationZero; continue }
                let parsed = try parser.object(number, gen, offset)
                let dict = parsed.value.dictValue ?? [:]
                guard let width = try parser.resolveInt(dict["Width"]),
                      let height = try parser.resolveInt(dict["Height"]),
                      (1...100_000).contains(width), (1...100_000).contains(height)
                else { return refuse(.corruptOrUnsupportedStructure) }
                let area = width * height
                if area <= config.triggerPixelArea { continue }

                // Rebuilding the dictionary would discard masks, calibration, Decode, OC, etc.
                guard !masks.contains(number), dict.keys.allSatisfy(Self.imageKeys.contains),
                      dict["Type"] == nil || dict["Type"]?.nameValue == "XObject",
                      let filter = Self.singleFilterName(dict["Filter"]),
                      filter == "FlateDecode" || filter == "DCTDecode",
                      let color = try parser.resolved(dict["ColorSpace"])?.nameValue,
                      color == "DeviceGray" || color == "DeviceRGB",
                      let bpc = try parser.resolveInt(dict["BitsPerComponent"]),
                      bpc == 8 || (filter == "FlateDecode" && bpc == 1 && color == "DeviceGray")
                else { reason = .unsupportedColorSpaceOrMask; continue }

                let target = targetDimensions(width: width, height: height)
                if target == (width, height) { continue }
                guard area <= remainingPixels else { return refuse(.corruptOrUnsupportedStructure) }
                remainingPixels -= area
                guard target.width * target.height <= budget.maxSingleBitmapBytes / 4 else { return refuse(.lowMemory) }
                let components = color == "DeviceGray" ? 1 : 3
                let stream = try parser.stream(dict, at: parsed.end)
                let encoded: Data?
                if filter == "DCTDecode" {
                    guard dict["DecodeParms"] == nil, area <= 100_000_000,
                          max(width, height) <= 16_384 else { reason = .unsupportedColorSpaceOrMask; continue }
                    encoded = shrinkEncodedImage(stream, width: width, height: height, components: components,
                                                 targetWidth: target.width, targetHeight: target.height)
                } else {
                    let predictor = try parser.pngPredictor(dict["DecodeParms"], columns: width, colors: components, bits: bpc)
                    let pixels = try streamDownscaleFlate(compressed: stream, srcWidth: width, srcHeight: height,
                        components: components, bpc: bpc, hasPngPredictor: predictor,
                        dstWidth: target.width, dstHeight: target.height)
                    encoded = components == 1 ? PdfFlateCodec.encodeZlib(pixels)
                        : encodeRgbJpeg(pixels: pixels, width: target.width, height: target.height)
                }
                guard let encoded else { reason = .unsupportedColorSpaceOrMask; continue }
                guard encoded.count * 100 < stream.count * 85 else { continue }
                guard encoded.count <= remainingBytes else { return refuse(.lowMemory) }
                remainingBytes -= encoded.count
                patches.append(PdfImagePatch(objectNumber: number, width: target.width, height: target.height,
                                              isGrayscale: components == 1, streamData: encoded))
            }

            guard !patches.isEmpty else { return refuse(reason) }
            try Task.checkCancellation()
            let outBytes = try PdfIncrementalPatcher.apply(originalURL: inputURL, outputURL: outputURL,
                original: data, patches: patches, trailer: parser.trailer)
            return PdfShrinkReport(
                didPatch: true,
                shrunkImageCount: patches.count,
                originalBytes: originalBytes,
                outputBytes: outBytes,
                refusalReason: nil
            )
        } catch let err as PdfShrinkAbort {
            return refuse(err.reason)
        } catch PdfPatchError.verificationFailed {
            return refuse(.verificationFailed)
        } catch {
            return refuse(.corruptOrUnsupportedStructure)
        }
    }

    static func verify(_ data: Data, start: Int, previous: PdfTrailerPatchMetadata, patches: [PdfImagePatch]) -> Bool {
        guard let reader = try? PdfStructureReader(data: data), reader.startXrefOffset == start,
              reader.previousOffset == previous.previousStartXref,
              reader.trailer.rootReference == previous.rootReference,
              reader.trailer.infoReference == previous.infoReference, reader.trailer.fileID == previous.fileID,
              reader.trailer.size == previous.size + (previous.useXrefStream ? 1 : 0) else { return false }
        for patch in patches {
            guard case let .uncompressed(offset, 0) = reader.xref[patch.objectNumber],
                  offset > previous.previousStartXref, offset < start,
                  let parsed = try? reader.object(patch.objectNumber, 0, offset),
                  let dict = parsed.value.dictValue, dict["Subtype"]?.nameValue == "Image",
                  dict["Width"]?.intValue == patch.width, dict["Height"]?.intValue == patch.height,
                  dict["ColorSpace"]?.nameValue == (patch.isGrayscale ? "DeviceGray" : "DeviceRGB"),
                  dict["Filter"]?.nameValue == (patch.isGrayscale ? "FlateDecode" : "DCTDecode"),
                  (try? reader.stream(dict, at: parsed.end)) == patch.streamData else { return false }
        }
        return true
    }

    // MARK: - Image Resampling

    private func targetDimensions(width: Int, height: Int) -> (width: Int, height: Int) {
        let maxDim = Double(max(width, height))
        let edgeScale = Double(config.maxEdgePx) / maxDim
        let areaScale = (Double(config.maxPixelArea) / Double(width * height)).squareRoot()
        let scale = min(1.0, min(edgeScale, areaScale))
        var outW = max(1, Int((Double(width) * scale).rounded(.down)))
        var outH = max(1, Int((Double(height) * scale).rounded(.down)))
        while outW * outH > config.maxPixelArea && (outW > 1 || outH > 1) {
            outW = max(1, outW - 1)
            outH = max(1, outH - 1)
        }
        return (min(outW, config.maxEdgePx), min(outH, config.maxEdgePx))
    }

    private static let imageKeys: Set<String> = [
        "Type", "Subtype", "Width", "Height", "ColorSpace", "BitsPerComponent", "Filter", "Length", "DecodeParms", "Name"
    ]

    private func shrinkEncodedImage(
        _ encoded: Data, width: Int, height: Int,
        components: Int,
        targetWidth: Int,
        targetHeight: Int
    ) -> Data? {
        // Restrict ImageIO to JPEG. Adobe transforms, profiles and ambiguous component layouts are unsafe.
        guard encoded.starts(with: [0xff, 0xd8, 0xff]), encoded.suffix(2).elementsEqual([0xff, 0xd9]),
              components == 1 || (encoded.starts(with: [0xff, 0xd8, 0xff, 0xe0]) &&
                                  encoded.dropFirst(6).starts(with: [74, 70, 73, 70, 0])),
              encoded.range(of: Data([0xff, 0xee])) == nil, encoded.range(of: Data([0xff, 0xe2])) == nil,
              let source = CGImageSourceCreateWithData(encoded as CFData, nil),
              CGImageSourceGetType(source) as String? == UTType.jpeg.identifier, CGImageSourceGetCount(source) == 1,
              let props = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              props[kCGImagePropertyPixelWidth] as? Int == width, props[kCGImagePropertyPixelHeight] as? Int == height,
              props[kCGImagePropertyDepth] as? Int == 8,
              props[kCGImagePropertyColorModel] as? String == (components == 1 ? "Gray" : "RGB")
        else { return nil }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceThumbnailMaxPixelSize: max(targetWidth, targetHeight),
            kCGImageSourceCreateThumbnailWithTransform: false,
            kCGImageSourceShouldCacheImmediately: false
        ]
        guard let thumb = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary),
              CGImageSourceGetStatusAtIndex(source, 0) == .statusComplete,
              (1...16_384).contains(thumb.width), (1...16_384).contains(thumb.height),
              thumb.width * thumb.height <= budget.maxSingleBitmapBytes / 4 else { return nil }

        if components == 1 {
            let colorSpace = CGColorSpaceCreateDeviceGray()
            var gray = Data(count: targetWidth * targetHeight)
            let drawn = gray.withUnsafeMutableBytes { raw -> Bool in
                guard let ctx = CGContext(
                    data: raw.baseAddress, width: targetWidth, height: targetHeight,
                    bitsPerComponent: 8, bytesPerRow: targetWidth,
                    space: colorSpace, bitmapInfo: CGImageAlphaInfo.none.rawValue
                ) else { return false }
                ctx.interpolationQuality = .high
                ctx.draw(thumb, in: CGRect(x: 0, y: 0, width: targetWidth, height: targetHeight))
                return true
            }
            return drawn ? PdfFlateCodec.encodeZlib(gray) : nil
        }

        let colorSpace = CGColorSpaceCreateDeviceRGB()
        guard let ctx = CGContext(
            data: nil, width: targetWidth, height: targetHeight,
            bitsPerComponent: 8, bytesPerRow: targetWidth * 4,
            space: colorSpace, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue
        ) else { return nil }
        ctx.interpolationQuality = .high
        ctx.draw(thumb, in: CGRect(x: 0, y: 0, width: targetWidth, height: targetHeight))
        guard let resized = ctx.makeImage() else { return nil }
        return encodeJpegImage(resized)
    }

    private func streamDownscaleFlate(
        compressed: Data,
        srcWidth: Int,
        srcHeight: Int,
        components: Int,
        bpc: Int,
        hasPngPredictor: Bool,
        dstWidth: Int,
        dstHeight: Int
    ) throws -> Data {
        let rawRowBytes = (srcWidth * components * bpc + 7) / 8
        let stride = rawRowBytes + (hasPngPredictor ? 1 : 0)
        let maxOutBytes = stride * srcHeight
        guard maxOutBytes <= 256 * 1024 * 1024 else { throw malformed }
        var dxMap = [Int](repeating: 0, count: srcWidth)
        var colWeights = [UInt64](repeating: 0, count: dstWidth)
        for x in 0..<srcWidth {
            let dx = (x * dstWidth) / srcWidth
            dxMap[x] = dx
            colWeights[dx] += 1
        }

        var output = Data(count: dstWidth * dstHeight * components)
        var accum = [UInt64](repeating: 0, count: dstWidth * components)
        var prevRow = [UInt8](repeating: 0, count: rawRowBytes)
        var currRow = [UInt8](repeating: 0, count: rawRowBytes)
        var rowBuf = [UInt8](repeating: 0, count: stride)
        var rowFilled = 0
        var srcY = 0
        var currentDstY = 0
        var rowsInBand: UInt64 = 0
        let bpp = max(1, (components * bpc + 7) / 8)

        func flushBand(to dstY: Int) {
            guard rowsInBand > 0, dstY < dstHeight else { return }
            let dstRowBase = dstY * dstWidth * components
            for index in accum.indices {
                let weight = colWeights[index / components] * rowsInBand
                output[dstRowBase + index] = UInt8(accum[index] / weight)
                accum[index] = 0
            }
            rowsInBand = 0
        }

        func consumeRow() -> Bool {
            if Task.isCancelled { return false }
            guard srcY < srcHeight else { return false }
            let dstY = (srcY * dstHeight) / srcHeight
            if dstY != currentDstY {
                flushBand(to: currentDstY)
                currentDstY = dstY
            }

            let pixelSource: [UInt8]
            if hasPngPredictor {
                let ok = rowBuf.withUnsafeBufferPointer { buf -> Bool in
                    let slice = UnsafeBufferPointer(start: buf.baseAddress?.advanced(by: 1), count: rawRowBytes)
                    return PdfFlateCodec.unfilterPngRow(
                        filterByte: buf[0], srcRow: slice, prevRow: prevRow, bytesPerPixel: bpp, outRow: &currRow
                    )
                }
                guard ok else { return false }
                swap(&prevRow, &currRow)
                pixelSource = prevRow
            } else {
                pixelSource = rowBuf
            }

            for x in 0..<srcWidth {
                if bpc == 1 {
                    if pixelSource[x / 8] & (0x80 >> (x % 8)) != 0 { accum[dxMap[x]] += 255 }
                } else {
                    for c in 0..<components {
                        accum[dxMap[x] * components + c] += UInt64(pixelSource[x * components + c])
                    }
                }
            }
            rowsInBand += 1
            srcY += 1
            return true
        }

        let decodedOK = PdfFlateCodec.decodeZlibStreaming(compressed, maxOutputBytes: maxOutBytes) { chunk in
            var offset = 0
            while offset < chunk.count {
                let take = min(stride - rowFilled, chunk.count - offset)
                for i in 0..<take { rowBuf[rowFilled + i] = chunk[offset + i] }
                rowFilled += take
                offset += take
                if rowFilled == stride {
                    rowFilled = 0
                    if !consumeRow() { return false }
                }
            }
            return true
        }
        guard decodedOK, srcY == srcHeight, rowFilled == 0 else {
            throw malformed
        }
        flushBand(to: currentDstY)
        return output
    }

    private func encodeRgbJpeg(pixels: Data, width: Int, height: Int) -> Data? {
        guard let provider = CGDataProvider(data: pixels as CFData),
              let image = CGImage(
                  width: width, height: height,
                  bitsPerComponent: 8, bitsPerPixel: 24, bytesPerRow: width * 3,
                  space: CGColorSpaceCreateDeviceRGB(),
                  bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.none.rawValue),
                  provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent
              )
        else { return nil }
        return encodeJpegImage(image)
    }

    private func encodeJpegImage(_ image: CGImage) -> Data? {
        guard let out = CFDataCreateMutable(nil, 0),
              let dest = CGImageDestinationCreateWithData(out, UTType.jpeg.identifier as CFString, 1, nil)
        else { return nil }
        let props = [kCGImageDestinationLossyCompressionQuality: config.jpegQuality] as CFDictionary
        CGImageDestinationAddImage(dest, image, props)
        guard CGImageDestinationFinalize(dest) else { return nil }
        return out as Data
    }

    fileprivate static func singleFilterName(_ value: PdfValue?) -> String? {
        switch value {
        case let .name(name): return name
        case let .array(items) where items.count == 1: return items[0].nameValue
        default: return nil
        }
    }
}

// MARK: - Untrusted PDF XRef / Object Stream Parser

private struct PdfShrinkAbort: Error {
    let reason: PdfShrinkRefusalReason
    init(_ reason: PdfShrinkRefusalReason) { self.reason = reason }
}

private let malformed = PdfShrinkAbort(.corruptOrUnsupportedStructure)

private enum PdfXrefEntry {
    case free
    case uncompressed(offset: Int, gen: Int)
    case compressed(objStmNum: Int, index: Int)
}

private indirect enum PdfValue {
    case null, bool(Bool), int(Int), real(Double), name(String), hex(Data), literal
    case array([PdfValue]), dict([String: PdfValue]), ref(Int, Int)

    var intValue: Int? { if case let .int(v) = self { return v }; return nil }
    var nameValue: String? { if case let .name(v) = self { return v }; return nil }
    var dictValue: [String: PdfValue]? { if case let .dict(v) = self { return v }; return nil }
    var arrayValue: [PdfValue]? { if case let .array(v) = self { return v }; return nil }
    var refValue: (Int, Int)? { if case let .ref(o, g) = self { return (o, g) }; return nil }
}

private final class PdfStructureReader {
    typealias Dict = [String: PdfValue]
    typealias Ref = (Int, Int)
    private typealias ObjectStream = (offsets: [(Int, Int)], decoded: Data)
    let data: Data
    var xref: [Int: PdfXrefEntry] = [:]
    let startXrefOffset: Int
    private var rootRef: Ref?
    private(set) var previousOffset: Int?
    private var cache: [Int: ObjectStream] = [:]
    private var metadataLeft = 64 * 1024 * 1024
    private var objectBytesLeft = 32 * 1024 * 1024
    private var entriesLeft = 200_000
    private var streamBytesLeft = 512 * 1024 * 1024
    private(set) var trailer = PdfTrailerPatchMetadata()

    init(data: Data) throws {
        self.data = data
        let tail = data.suffix(2048).split(whereSeparator: PdfScanner.isWhitespace).suffix(3)
        guard data.startIndex == 0, data.starts(with: "%PDF-".utf8), tail.count == 3,
              tail.first?.elementsEqual("startxref".utf8) == true,
              tail.last?.elementsEqual("%%EOF".utf8) == true,
              let start = Int(String(decoding: tail[tail.startIndex + 1], as: UTF8.self))
        else { throw PdfShrinkAbort(.encryptedOrNoTrailer) }
        startXrefOffset = start
        try parseXrefChain()
    }

    private func parseXrefChain() throws {
        var offset = startXrefOffset
        var lastSize = 200_001
        for depth in 0..<64 {
            guard data.indices.contains(offset), metadataLeft > 0 else { throw malformed }
            var scanner = PdfScanner(data: data.prefix(offset + min(metadataLeft, 8 * 1024 * 1024)), offset: offset)
            let classic = scanner.consumeKeyword("xref")
            let dict: Dict
            if classic { dict = try parseClassicXrefSection(&scanner) }
            else { dict = try parseXrefStreamSection(&scanner) }
            metadataLeft -= scanner.offset - offset
            guard dict["Encrypt"] == nil else { throw PdfShrinkAbort(.encryptedOrNoTrailer) }
            // A hybrid's supplemental stream can override free entries in the table.
            guard dict["XRefStm"] == nil, let size = dict["Size"]?.intValue,
                  size > 0, size <= lastSize
            else { throw malformed }
            lastSize = size
            if depth == 0 {
                guard let root = dict["Root"]?.refValue else { throw PdfShrinkAbort(.encryptedOrNoTrailer) }
                previousOffset = dict["Prev"]?.intValue
                rootRef = root
                trailer.previousStartXref = offset
                trailer.size = size
                trailer.rootReference = "\(root.0) \(root.1) R"
                trailer.useXrefStream = !classic
                if let info = dict["Info"] {
                    guard let (o, g) = info.refValue, o < size else { throw malformed }
                    trailer.infoReference = "\(o) \(g) R"
                }
            }
            if trailer.fileID == nil, let id = dict["ID"] {
                guard let pair = id.arrayValue, pair.count == 2,
                      case let .hex(first) = pair[0], case .hex = pair[1],
                      !first.isEmpty, first.count <= 256 else { throw malformed }
                trailer.fileID = String(decoding: first, as: UTF8.self)
            }
            guard let previous = dict["Prev"] else { return }
            guard let prev = previous.intValue, prev >= 0, prev < offset else { throw malformed }
            offset = prev
        }
        throw malformed
    }

    private func parseClassicXrefSection(_ scanner: inout PdfScanner) throws -> Dict {
        var seen: Set<Int> = []
        while !scanner.consumeKeyword("trailer") {
            guard let first = scanner.readInt(), let count = scanner.readInt(),
                  count > 0, count <= entriesLeft, first >= 0, first <= 200_001 - count else { throw malformed }
            entriesLeft -= count
            for number in first..<(first + count) {
                guard seen.insert(number).inserted, let offset = scanner.readInt(), offset >= 0,
                      let gen = scanner.readInt(), (0...65535).contains(gen),
                      let flag = scanner.readWord(), flag == "n" || flag == "f" else { throw malformed }
                if flag == "n" && (number == 0 || offset >= data.count || gen == 65535) { throw malformed }
                if xref[number] == nil {
                    xref[number] = flag == "f" ? .free : .uncompressed(offset: offset, gen: gen)
                }
            }
        }
        guard let dict = try scanner.parseValue(depth: 0).dictValue,
              let size = dict["Size"]?.intValue, (seen.max() ?? 0) < size else { throw malformed }
        return dict
    }

    private func parseXrefStreamSection(_ scanner: inout PdfScanner) throws -> Dict {
        let xrefOffset = scanner.offset
        guard let number = scanner.readInt(), number > 0, scanner.readInt() == 0, scanner.consumeKeyword("obj"),
              let dict = try scanner.parseValue(depth: 0).dictValue, dict["Type"]?.nameValue == "XRef",
              let widths = dict["W"]?.arrayValue, widths.count == 3,
              let w0 = widths[0].intValue, let w1 = widths[1].intValue, let w2 = widths[2].intValue,
              (0...8).contains(w0), (0...8).contains(w1), (0...8).contains(w2), w0 + w1 + w2 > 0,
              let size = dict["Size"]?.intValue, number < size, size <= 200_001,
              dict["Length"]?.intValue != nil, dict["DecodeParms"]?.refValue == nil
        else { throw malformed }

        var indexValues = [0, size]
        if let index = dict["Index"] {
            guard let items = index.arrayValue, !items.isEmpty, items.count.isMultiple(of: 2) else { throw malformed }
            indexValues = items.compactMap(\.intValue)
            guard indexValues.count == items.count else { throw malformed }
        }
        var totalEntries = 0, end = 0
        for i in stride(from: 0, to: indexValues.count, by: 2) {
            let first = indexValues[i], count = indexValues[i + 1]
            guard count > 0, count <= entriesLeft, first >= end, first <= size - count else { throw malformed }
            entriesLeft -= count
            totalEntries += count
            end = first + count
        }
        let entryWidth = w0 + w1 + w2
        let raw = try stream(dict, at: scanner.offset)
        let png = try pngPredictor(dict["DecodeParms"], columns: entryWidth, colors: 1, bits: 8, direct: true)
        let decoded: Data
        if dict["Filter"] == nil && dict["DecodeParms"] == nil {
            decoded = raw
        } else {
            guard PdfImageShrinker.singleFilterName(dict["Filter"]) == "FlateDecode",
                  let inflated = PdfFlateCodec.decodeZlib(raw, maxOutputBytes: totalEntries * (entryWidth + (png ? 1 : 0)))
            else { throw malformed }
            if png {
                guard let rows = PdfFlateCodec.decodePngPredictorData(inflated, rowBytes: entryWidth, bytesPerPixel: 1)
                else { throw malformed }
                decoded = rows
            } else { decoded = inflated }
        }
        guard decoded.count == totalEntries * entryWidth else { throw malformed }

        var cursor = 0, indexedSelf = false
        for pair in stride(from: 0, to: indexValues.count, by: 2) {
            let firstObj = indexValues[pair]
            let count = indexValues[pair + 1]
            for i in 0..<count {
                let objNum = firstObj + i
                let f0 = w0 == 0 ? 1 : readBigEndianInt(decoded, offset: cursor, length: w0)
                let f1 = readBigEndianInt(decoded, offset: cursor + w0, length: w1)
                let f2 = readBigEndianInt(decoded, offset: cursor + w0 + w1, length: w2)
                cursor += entryWidth
                if objNum == number { indexedSelf = f0 == 1 && f1 == xrefOffset && f2 == 0 }
                guard xref[objNum] == nil else { continue }
                switch f0 {
                case 0: xref[objNum] = .free
                case 1:
                    guard objNum > 0, f1 >= 0, f1 < data.count, f2 < 65535 else { throw malformed }
                    xref[objNum] = .uncompressed(offset: f1, gen: f2)
                case 2:
                    guard objNum > 0, f1 > 0, f1 < size, f1 != objNum, f2 < 50_000 else { throw malformed }
                    xref[objNum] = .compressed(objStmNum: f1, index: f2)
                default:
                    throw malformed
                }
            }
        }
        guard indexedSelf else { throw malformed }
        return dict
    }

    func object(_ number: Int, _ gen: Int, _ offset: Int) throws -> (value: PdfValue, end: Int) {
        guard data.indices.contains(offset), metadataLeft > 0 else { throw malformed }
        var scanner = PdfScanner(data: data.prefix(offset + min(metadataLeft, 1024 * 1024)), offset: offset)
        guard scanner.readInt() == number, scanner.readInt() == gen, scanner.consumeKeyword("obj") else { throw malformed }
        let value = try scanner.parseValue(depth: 0)
        let end = scanner.offset
        guard scanner.consumeKeyword("endobj") || (value.dictValue != nil && scanner.consumeKeyword("stream"))
        else { throw malformed }
        metadataLeft -= scanner.offset - offset
        return (value, end)
    }

    func imageObjects() throws -> ([Int], Set<Int>) {
        var images: [Int] = [], masks: Set<Int> = []
        for (number, entry) in xref {
            try Task.checkCancellation()
            guard case let .uncompressed(offset, gen) = entry,
                  let dict = try object(number, gen, offset).value.dictValue else { continue }
            for key in ["SMask", "Mask"] {
                if let ref = dict[key]?.refValue { masks.insert(ref.0) }
            }
            if dict["Subtype"]?.nameValue == "Image" { images.append(number) }
        }
        return (images.sorted(), masks)
    }

    func stream(_ dict: Dict, at offset: Int) throws -> Data {
        var scanner = PdfScanner(data: data.prefix(offset + 4096), offset: offset)
        guard dict["F"] == nil, scanner.consumeKeyword("stream"), scanner.offset < data.count else { throw malformed }
        if data[scanner.offset] == 13 { scanner.offset += 1 }
        guard scanner.offset < data.count, data[scanner.offset] == 10,
              let length = try resolveInt(dict["Length"]), length > 0,
              length <= min(streamBytesLeft, 64 * 1024 * 1024) else { throw malformed }
        let start = scanner.offset + 1, end = start + length
        guard end <= data.count else { throw malformed }
        var tail = PdfScanner(data: data.prefix(end + 4096), offset: end)
        guard tail.consumeKeyword("endstream"), tail.consumeKeyword("endobj") else { throw malformed }
        streamBytesLeft -= length
        return data.subdata(in: start..<end)
    }

    func resolved(_ value: PdfValue?) throws -> PdfValue? {
        guard let ref = value?.refValue else { return value }
        return try resolveObject(ref)
    }

    private func resolveObject(_ ref: Ref) throws -> PdfValue? {
        switch xref[ref.0] {
        case let .uncompressed(offset, gen) where gen == ref.1:
            return try object(ref.0, gen, offset).value
        case let .compressed(number, index) where ref.1 == 0:
            let stm = try loadObjStm(number)
            guard stm.offsets.indices.contains(index), stm.offsets[index].0 == ref.0 else { throw malformed }
            let start = stm.offsets[index].1
            let end = index + 1 < stm.offsets.count ? stm.offsets[index + 1].1 : stm.decoded.count
            guard end - start <= metadataLeft else { throw malformed }
            metadataLeft -= end - start
            var scanner = PdfScanner(data: stm.decoded.prefix(end), offset: start)
            let value = try scanner.parseValue(depth: 0)
            scanner.skipWhitespaceAndComments()
            guard scanner.offset == end else { throw malformed }
            return value
        default: return nil
        }
    }

    private func loadObjStm(_ number: Int) throws -> ObjectStream {
        if let cached = cache[number] { return cached }
        // Only direct lengths here: resolving a compressed length can re-enter this loader.
        guard case let .uncompressed(offset, 0) = xref[number] else { throw malformed }
        let parsed = try object(number, 0, offset)
        guard let dict = parsed.value.dictValue, dict["Type"]?.nameValue == "ObjStm",
              dict["Length"]?.intValue != nil, dict["DecodeParms"] == nil,
              let n = dict["N"]?.intValue, (1...50_000).contains(n),
              let first = dict["First"]?.intValue, first > 0 else { throw malformed }
        let raw = try stream(dict, at: parsed.end)
        let decoded: Data
        if dict["Filter"] == nil { decoded = raw }
        else {
            guard PdfImageShrinker.singleFilterName(dict["Filter"]) == "FlateDecode",
                  let bytes = PdfFlateCodec.decodeZlib(raw, maxOutputBytes: objectBytesLeft) else { throw malformed }
            decoded = bytes
        }
        guard first < decoded.count, decoded.count + n * 16 <= objectBytesLeft else { throw malformed }
        objectBytesLeft -= decoded.count + n * 16
        var header = PdfScanner(data: decoded.prefix(first), offset: 0)
        var offsets: [(Int, Int)] = []
        for _ in 0..<n {
            guard let o = header.readInt(), o > 0, let rel = header.readInt(),
                  rel >= 0, rel < decoded.count - first, first + rel > (offsets.last?.1 ?? 0) else { throw malformed }
            offsets.append((o, first + rel))
        }
        header.skipWhitespaceAndComments()
        guard header.offset == first else { throw malformed }
        let result = (offsets: offsets, decoded: decoded)
        cache[number] = result
        return result
    }

    func validatePageTree() -> PdfShrinkRefusalReason? {
        guard let rootRef, let catalog = try? resolveObject(rootRef)?.dictValue, catalog["Type"]?.nameValue == "Catalog",
              let pagesRef = catalog["Pages"]?.refValue
        else { return .corruptOrUnsupportedStructure }

        var visited: Set<Int> = []
        var stack: [(ref: (Int, Int), depth: Int)] = [(pagesRef, 0)]
        var pageCount = 0, expectedPages = 0

        while let current = stack.popLast() {
            if Task.isCancelled { return .corruptOrUnsupportedStructure }
            if current.depth > 64 { return .pageTreeLoop }
            if !visited.insert(current.ref.0).inserted { return .pageTreeLoop }
            guard let node = try? resolveObject(current.ref)?.dictValue else {
                return .corruptOrUnsupportedStructure
            }
            let typeName = node["Type"]?.nameValue
            if typeName == "Pages" {
                guard let kids = node["Kids"]?.arrayValue, kids.count + stack.count <= 50_000,
                      let count = node["Count"]?.intValue, (1...50_000).contains(count)
                else { return .corruptOrUnsupportedStructure }
                if current.depth == 0 { expectedPages = count }
                for kid in kids {
                    guard let kidRef = kid.refValue else { return .corruptOrUnsupportedStructure }
                    stack.append((kidRef, current.depth + 1))
                }
            } else if typeName == "Page" {
                pageCount += 1
                if pageCount > 50_000 { return .corruptOrUnsupportedStructure }
            } else { return .corruptOrUnsupportedStructure }
        }
        return pageCount > 0 && pageCount == expectedPages ? nil : .corruptOrUnsupportedStructure
    }

    func resolveInt(_ value: PdfValue?) throws -> Int? { try resolved(value)?.intValue }

    func pngPredictor(_ value: PdfValue?, columns: Int, colors: Int, bits: Int, direct: Bool = false) throws -> Bool {
        guard var params = value else { return false }
        if let items = params.arrayValue {
            guard items.count == 1 else { throw malformed }
            params = items[0]
        }
        guard !direct || params.refValue == nil, let d = try resolved(params)?.dictValue else { throw malformed }
        func integer(_ key: String, _ fallback: Int) throws -> Int {
            guard let item = d[key] else { return fallback }
            guard let n = item.intValue else { throw malformed }
            return n
        }
        let predictor = try integer("Predictor", 1)
        guard d.keys.allSatisfy({ ["Predictor", "Colors", "BitsPerComponent", "Columns"].contains($0) })
        else { throw malformed }
        if predictor == 1 { return false }
        guard (10...15).contains(predictor), try integer("Columns", 1) == columns,
              try integer("Colors", 1) == colors, try integer("BitsPerComponent", 8) == bits else { throw malformed }
        return true
    }

    private func readBigEndianInt(_ bytes: Data, offset: Int, length: Int) -> Int {
        var value: UInt64 = 0
        for i in 0..<length {
            value = (value << 8) | UInt64(bytes[bytes.startIndex + offset + i])
        }
        return Int(min(value, UInt64(Int.max)))
    }

}

private struct PdfScanner {
    let data: Data
    var offset: Int
    var tokenBudget = 50_000

    mutating func skipWhitespaceAndComments() {
        while offset < data.count {
            let b = data[offset]
            if Self.isWhitespace(b) {
                offset += 1
            } else if b == 0x25 { // '%'
                while offset < data.count && data[offset] != 0x0A && data[offset] != 0x0D { offset += 1 }
            } else {
                break
            }
        }
    }

    mutating func consumeKeyword(_ keyword: String) -> Bool {
        skipWhitespaceAndComments()
        let bytes = Array(keyword.utf8)
        guard offset + bytes.count <= data.count else { return false }
        for i in 0..<bytes.count where data[offset + i] != bytes[i] { return false }
        let after = offset + bytes.count
        if after < data.count && !Self.isWhitespace(data[after]) && !Self.isDelimiter(data[after]) {
            return false
        }
        offset = after
        return true
    }

    mutating func readWord() -> String? {
        skipWhitespaceAndComments()
        let start = offset
        while offset < data.count && !Self.isWhitespace(data[offset]) && !Self.isDelimiter(data[offset]) {
            offset += 1
            if offset - start > 128 { return nil }
        }
        guard offset > start else { return nil }
        return String(decoding: data[start..<offset], as: UTF8.self)
    }

    mutating func readInt() -> Int? {
        let saved = offset
        guard let word = readWord(), let val = Int(word) else { offset = saved; return nil }
        return val
    }

    mutating func parseValue(depth: Int) throws -> PdfValue {
        guard depth < 32, tokenBudget > 0 else { throw malformed }
        tokenBudget -= 1
        skipWhitespaceAndComments()
        guard offset < data.count else { throw malformed }

        let b = data[offset]
        switch b {
        case 0x2F: // '/'
            offset += 1
            let start = offset
            while offset < data.count && !Self.isWhitespace(data[offset]) && !Self.isDelimiter(data[offset]) {
                offset += 1
                if data[offset - 1] == 35 || offset - start > 256 { throw malformed }
            }
            return .name(String(decoding: data[start..<offset], as: UTF8.self))
        case 0x3C: // '<' or '<<'
            if offset + 1 < data.count, data[offset + 1] == 0x3C {
                offset += 2
                var dict: [String: PdfValue] = [:]
                while true {
                    skipWhitespaceAndComments()
                    guard offset + 1 < data.count else { throw malformed }
                    if data[offset] == 0x3E && data[offset + 1] == 0x3E { offset += 2; return .dict(dict) }
                    guard case let .name(key) = try parseValue(depth: depth + 1), dict[key] == nil else {
                        throw malformed
                    }
                    dict[key] = try parseValue(depth: depth + 1)
                }
            }
            offset += 1
            let start = offset
            while offset < data.count && data[offset] != 0x3E {
                offset += 1
                if offset - start > 256_000 { throw malformed }
            }
            guard offset < data.count else { throw malformed }
            let raw = data.subdata(in: start..<offset)
            offset += 1
            guard raw.allSatisfy({ Self.isWhitespace($0) || (48...57).contains($0) ||
                (65...70).contains($0) || (97...102).contains($0) }) else { throw malformed }
            return .hex(raw)
        case 0x5B: // '['
            offset += 1
            var items: [PdfValue] = []
            while true {
                skipWhitespaceAndComments()
                guard offset < data.count else { throw malformed }
                if data[offset] == 0x5D { offset += 1; return .array(items) }
                items.append(try parseValue(depth: depth + 1))
            }
        case 0x28: // '(' literal string
            offset += 1
            let start = offset
            var parens = 1
            while offset < data.count && parens > 0 {
                let ch = data[offset]
                guard offset - start <= 256_000 else { throw malformed }
                if ch == 0x5C { offset = min(offset + 2, data.count); continue } // backslash escape
                if ch == 0x28 { parens += 1 } else if ch == 0x29 { parens -= 1 }
                offset += 1
                if offset - start > 256_000 || parens > 32 { throw malformed }
            }
            guard parens == 0 else { throw malformed }
            return .literal
        default:
            guard let word = readWord() else { throw malformed }
            if word == "true" { return .bool(true) }
            if word == "false" { return .bool(false) }
            if word == "null" { return .null }
            if let num = Int(word) {
                let saved = offset
                if num >= 0, let gen = readInt(), gen >= 0, consumeKeyword("R") {
                    guard num > 0, gen < 65535 else { throw malformed }
                    return .ref(num, gen)
                }
                offset = saved
                return .int(num)
            }
            if let dbl = Double(word), dbl.isFinite { return .real(dbl) }
            throw malformed
        }
    }

    static func isWhitespace(_ b: UInt8) -> Bool {
        b == 0x00 || b == 0x09 || b == 0x0A || b == 0x0C || b == 0x0D || b == 0x20
    }

    private static func isDelimiter(_ b: UInt8) -> Bool {
        b == 0x28 || b == 0x29 || b == 0x3C || b == 0x3E ||
            b == 0x5B || b == 0x5D || b == 0x7B || b == 0x7D ||
            b == 0x2F || b == 0x25
    }
}
