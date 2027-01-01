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
    private enum Limits {
        static let maxFileBytes = 512 * 1024 * 1024
        static let maxObjectCount = 200_000
        static let maxPrevChainDepth = 64
        static let maxNestingDepth = 32
        static let maxTokensPerObject = 50_000
        static let maxXrefStreamBytes = 64 * 1024 * 1024
        static let maxObjStmBytes = 32 * 1024 * 1024
        static let maxObjStmObjects = 50_000
        static let maxImageStreamBytes = 64 * 1024 * 1024
        static let maxImageDimension = 100_000
        static let maxFlateImageDecodedBytes = 256 * 1024 * 1024
        static let maxPageTreeDepth = 64
        static let maxPageCount = 50_000
    }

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

        guard inputURL.standardizedFileURL != outputURL.standardizedFileURL else {
            return refuse(.corruptOrUnsupportedStructure)
        }
        if budget.isLowMemory { return refuse(.lowMemory) }
        guard originalBytes > 0, originalBytes <= Limits.maxFileBytes,
              let data = try? Data(contentsOf: inputURL, options: [.mappedIfSafe]),
              data.count == originalBytes
        else { return refuse(.corruptOrUnsupportedStructure) }

        do {
            var parser = try PdfStructureReader(data: data)
            if parser.isEncrypted || parser.rootRef == nil || parser.trailerSize <= 0 {
                return refuse(.encryptedOrNoTrailer)
            }
            if let cycleErr = parser.validatePageTree() { return refuse(cycleErr) }

            var patches: [PdfImagePatch] = []
            var sawNonZeroGen = false
            var sawUnsupported = false

            for objNum in parser.uncompressedObjectNumbers {
                if patches.count >= config.maxIncrementalPatches { break }
                if budget.isLowMemory { return refuse(.lowMemory) }

                guard let entry = parser.xref[objNum], case let .uncompressed(offset, gen) = entry else { continue }
                guard let parsed = try parser.parseIndirectObjectHeaderAndDict(expectedObj: objNum, expectedGen: gen, at: offset) else {
                    return refuse(.corruptOrUnsupportedStructure)
                }
                guard parsed.dict["Subtype"]?.nameValue == "Image" else { continue }
                guard let streamSlice = try parser.extractStreamSlice(dict: parsed.dict, afterDictOffset: parsed.afterDictOffset) else {
                    return refuse(.corruptOrUnsupportedStructure)
                }

                guard let width = try parser.resolveInt(parsed.dict["Width"]),
                      let height = try parser.resolveInt(parsed.dict["Height"]),
                      width > 0, height > 0,
                      width <= Limits.maxImageDimension, height <= Limits.maxImageDimension
                else { return refuse(.corruptOrUnsupportedStructure) }

                let pixelArea = width * height
                if pixelArea <= config.triggerPixelArea { continue }

                if gen != 0 { sawNonZeroGen = true; continue }
                if parsed.dict["ImageMask"]?.boolValue == true ||
                    parsed.dict["SMask"] != nil ||
                    parsed.dict["Mask"] != nil ||
                    parsed.dict["SMaskInData"] != nil ||
                    parsed.dict["Decode"] != nil
                {
                    sawUnsupported = true
                    continue
                }

                guard let filter = Self.singleFilterName(parsed.dict["Filter"]),
                      ["DCTDecode", "FlateDecode", "JPXDecode"].contains(filter),
                      let components = try parser.resolveSupportedColorSpaceComponents(parsed.dict["ColorSpace"])
                else {
                    sawUnsupported = true
                    continue
                }

                let target = targetDimensions(width: width, height: height)
                guard target.width < width || target.height < height else { continue }

                guard let reencoded = try shrinkImageStream(
                    streamData: streamSlice,
                    dict: parsed.dict,
                    filter: filter,
                    width: width,
                    height: height,
                    components: components,
                    targetWidth: target.width,
                    targetHeight: target.height,
                    parser: &parser
                ) else {
                    sawUnsupported = true
                    continue
                }

                // Keep original unless the new stream is at least 15% smaller.
                if reencoded.count * 100 < streamSlice.count * 85 {
                    patches.append(
                        PdfImagePatch(
                            objectNumber: objNum,
                            width: target.width,
                            height: target.height,
                            isGrayscale: components == 1,
                            streamData: reencoded
                        )
                    )
                }
            }

            guard !patches.isEmpty else {
                if sawNonZeroGen { return refuse(.notGenerationZero) }
                if sawUnsupported { return refuse(.unsupportedColorSpaceOrMask) }
                return refuse(.noOversizedImages)
            }

            guard let rootRef = parser.rootRef else { return refuse(.encryptedOrNoTrailer) }
            let trailer = PdfTrailerPatchMetadata(
                previousStartXref: parser.startXrefOffset,
                size: parser.trailerSize,
                rootReference: "\(rootRef.0) \(rootRef.1) R",
                infoReference: parser.infoRef.map { "\($0.0) \($0.1) R" },
                useXrefStream: parser.primaryXrefWasStream
            )
            let outBytes = try PdfIncrementalPatcher.apply(
                originalURL: inputURL,
                outputURL: outputURL,
                patches: patches,
                trailer: trailer
            )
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

    private func shrinkImageStream(
        streamData: Data,
        dict: [String: PdfValue],
        filter: String,
        width: Int,
        height: Int,
        components: Int,
        targetWidth: Int,
        targetHeight: Int,
        parser: inout PdfStructureReader
    ) throws -> Data? {
        guard streamData.count <= Limits.maxImageStreamBytes else {
            throw PdfShrinkAbort(.corruptOrUnsupportedStructure)
        }
        if filter == "DCTDecode" || filter == "JPXDecode" {
            return shrinkEncodedImage(streamData, components: components, targetWidth: targetWidth, targetHeight: targetHeight)
        }

        // FlateDecode path: streaming inflate + box-filter downscale directly into target buffer.
        let bpc = try parser.resolveInt(dict["BitsPerComponent"]) ?? 8
        guard bpc == 1 || bpc == 8 else { return nil }
        if bpc == 1 && components != 1 { return nil }

        let predictor = try parser.resolveDecodePredictor(dict["DecodeParms"])
        guard predictor == 1 || (10...15).contains(predictor) else { return nil }

        let hasPngPredictor = (10...15).contains(predictor)
        let rowBits = width.multipliedReportingOverflow(by: components * bpc)
        guard !rowBits.overflow else { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }
        let rawRowBytes = (rowBits.partialValue + 7) / 8
        let strideBytes = rawRowBytes + (hasPngPredictor ? 1 : 0)
        let expected = strideBytes.multipliedReportingOverflow(by: height)
        guard !expected.overflow, expected.partialValue <= Limits.maxFlateImageDecodedBytes else {
            throw PdfShrinkAbort(.corruptOrUnsupportedStructure)
        }
        let maxOutBytes = min(expected.partialValue + 4096, Limits.maxFlateImageDecodedBytes)

        let downscaled = try streamDownscaleFlate(
            compressed: streamData,
            srcWidth: width,
            srcHeight: height,
            components: components,
            bpc: bpc,
            rawRowBytes: rawRowBytes,
            hasPngPredictor: hasPngPredictor,
            maxOutBytes: maxOutBytes,
            dstWidth: targetWidth,
            dstHeight: targetHeight
        )

        if components == 1 {
            return PdfFlateCodec.encodeZlib(downscaled)
        }
        return encodeRgbJpeg(pixels: downscaled, width: targetWidth, height: targetHeight)
    }

    private func shrinkEncodedImage(
        _ encoded: Data,
        components: Int,
        targetWidth: Int,
        targetHeight: Int
    ) -> Data? {
        guard let source = CGImageSourceCreateWithData(encoded as CFData, nil) else { return nil }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceThumbnailMaxPixelSize: max(targetWidth, targetHeight),
            kCGImageSourceCreateThumbnailWithTransform: false,
            kCGImageSourceShouldCacheImmediately: false
        ]
        guard let thumb = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else { return nil }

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
        rawRowBytes: Int,
        hasPngPredictor: Bool,
        maxOutBytes: Int,
        dstWidth: Int,
        dstHeight: Int
    ) throws -> Data {
        let stride = rawRowBytes + (hasPngPredictor ? 1 : 0)
        var dxMap = [Int](repeating: 0, count: srcWidth)
        var colWeights = [UInt32](repeating: 0, count: dstWidth)
        for x in 0..<srcWidth {
            let dx = (x * dstWidth) / srcWidth
            dxMap[x] = dx
            colWeights[dx] &+= 1
        }

        var output = Data(count: dstWidth * dstHeight * components)
        var accum = [UInt32](repeating: 0, count: dstWidth * components)
        var prevRow = [UInt8](repeating: 0, count: rawRowBytes)
        var currRow = [UInt8](repeating: 0, count: rawRowBytes)
        var rowBuf = [UInt8](repeating: 0, count: stride)
        var rowFilled = 0
        var srcY = 0
        var currentDstY = 0
        var rowsInBand: UInt32 = 0
        let bpp = max(1, (components * bpc + 7) / 8)

        func flushBand(to dstY: Int) {
            guard rowsInBand > 0, dstY < dstHeight else { return }
            let dstRowBase = dstY * dstWidth * components
            output.withUnsafeMutableBytes { outRaw in
                guard let outBase = outRaw.bindMemory(to: UInt8.self).baseAddress else { return }
                for dx in 0..<dstWidth {
                    let denom = max(1, colWeights[dx] * rowsInBand)
                    for c in 0..<components {
                        let idx = dx * components + c
                        outBase[dstRowBase + idx] = UInt8(min(255, accum[idx] / denom))
                        accum[idx] = 0
                    }
                }
            }
            rowsInBand = 0
        }

        func consumeRow() -> Bool {
            guard srcY < srcHeight else { return true }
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
                prevRow = currRow
                pixelSource = currRow
            } else {
                pixelSource = rowBuf
            }

            pixelSource.withUnsafeBufferPointer { srcPtr in
                dxMap.withUnsafeBufferPointer { mapPtr in
                    accum.withUnsafeMutableBufferPointer { accPtr in
                        if bpc == 1 {
                            for byteIdx in 0..<rawRowBytes {
                                let byte = srcPtr[byteIdx]
                                if byte == 0 { continue }
                                let xBase = byteIdx << 3
                                let limit = min(8, srcWidth - xBase)
                                for bit in 0..<limit where (byte & (0x80 >> bit)) != 0 {
                                    accPtr[mapPtr[xBase + bit]] &+= 255
                                }
                            }
                        } else if components == 1 {
                            for x in 0..<srcWidth {
                                accPtr[mapPtr[x]] &+= UInt32(srcPtr[x])
                            }
                        } else {
                            for x in 0..<srcWidth {
                                let srcOff = x * 3
                                let dstOff = mapPtr[x] * 3
                                accPtr[dstOff] &+= UInt32(srcPtr[srcOff])
                                accPtr[dstOff + 1] &+= UInt32(srcPtr[srcOff + 1])
                                accPtr[dstOff + 2] &+= UInt32(srcPtr[srcOff + 2])
                            }
                        }
                    }
                }
            }
            rowsInBand &+= 1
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
        guard decodedOK, srcY == srcHeight else {
            throw PdfShrinkAbort(.corruptOrUnsupportedStructure)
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

private enum PdfXrefEntry {
    case free
    case uncompressed(offset: Int, gen: Int)
    case compressed(objStmNum: Int, index: Int)
}

private indirect enum PdfValue {
    case null, bool(Bool), int(Int), real(Double), name(String), string(Data)
    case array([PdfValue]), dict([String: PdfValue]), ref(Int, Int)

    var intValue: Int? { if case let .int(v) = self { return v }; return nil }
    var boolValue: Bool? { if case let .bool(v) = self { return v }; return nil }
    var nameValue: String? { if case let .name(v) = self { return v }; return nil }
    var dictValue: [String: PdfValue]? { if case let .dict(v) = self { return v }; return nil }
    var arrayValue: [PdfValue]? { if case let .array(v) = self { return v }; return nil }
    var refValue: (Int, Int)? { if case let .ref(o, g) = self { return (o, g) }; return nil }
}

private struct PdfStructureReader {
    let data: Data
    var xref: [Int: PdfXrefEntry] = [:]
    var startXrefOffset = 0
    var primaryXrefWasStream = false
    var trailerSize = 0
    var isEncrypted = false
    var rootRef: (Int, Int)?
    var infoRef: (Int, Int)?
    private var objStmCache: [Int: (first: Int, offsets: [(Int, Int)], decoded: Data)] = [:]

    var uncompressedObjectNumbers: [Int] {
        xref.compactMap { objNum, entry in
            if case .uncompressed = entry { return objNum }
            return nil
        }.sorted()
    }

    init(data: Data) throws {
        self.data = data
        guard data.count >= 16,
              let startOffset = Self.findStartXref(in: data)
        else { throw PdfShrinkAbort(.encryptedOrNoTrailer) }
        self.startXrefOffset = startOffset
        try parseXrefChain(startingAt: startOffset)
    }

    mutating func parseXrefChain(startingAt initialOffset: Int) throws {
        var visited: Set<Int> = []
        var nextOffset: Int? = initialOffset
        var isFirst = true

        while let offset = nextOffset {
            guard offset >= 0, offset < data.count else { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }
            guard visited.insert(offset).inserted, visited.count <= 64 else {
                throw PdfShrinkAbort(.corruptOrUnsupportedStructure)
            }

            var scanner = PdfScanner(data: data, offset: offset)
            scanner.skipWhitespaceAndComments()
            let trailerDict: [String: PdfValue]
            if scanner.consumeKeyword("xref") {
                trailerDict = try parseClassicXrefSection(&scanner)
                if let xrefStmOffset = trailerDict["XRefStm"]?.intValue {
                    guard visited.insert(xrefStmOffset).inserted, visited.count <= 64 else {
                        throw PdfShrinkAbort(.corruptOrUnsupportedStructure)
                    }
                    let stmDict = try parseXrefStreamSection(at: xrefStmOffset)
                    if stmDict["Encrypt"] != nil { isEncrypted = true }
                }
            } else {
                if isFirst { primaryXrefWasStream = true }
                trailerDict = try parseXrefStreamSection(at: offset)
            }

            if trailerDict["Encrypt"] != nil { isEncrypted = true }
            if isFirst {
                trailerSize = trailerDict["Size"]?.intValue ?? 0
                rootRef = trailerDict["Root"]?.refValue
                infoRef = trailerDict["Info"]?.refValue
                isFirst = false
            } else {
                if trailerSize == 0, let sz = trailerDict["Size"]?.intValue { trailerSize = sz }
                if rootRef == nil { rootRef = trailerDict["Root"]?.refValue }
                if infoRef == nil { infoRef = trailerDict["Info"]?.refValue }
            }

            if let prev = trailerDict["Prev"]?.intValue {
                nextOffset = prev
            } else if trailerDict["Prev"] != nil {
                throw PdfShrinkAbort(.corruptOrUnsupportedStructure)
            } else {
                nextOffset = nil
            }
        }
    }

    private mutating func parseClassicXrefSection(_ scanner: inout PdfScanner) throws -> [String: PdfValue] {
        var totalEntries = 0
        while true {
            scanner.skipWhitespaceAndComments()
            if scanner.consumeKeyword("trailer") { break }
            guard let firstObj = scanner.readInt(),
                  let count = scanner.readInt(),
                  firstObj >= 0, count >= 0,
                  count <= 200_000 - totalEntries,
                  count <= 200_000 - xref.count,
                  firstObj <= Int.max - count
            else { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }
            totalEntries += count
            for i in 0..<count {
                guard let byteOffset = scanner.readInt(),
                      let gen = scanner.readInt(),
                      let flag = scanner.readWord(),
                      flag == "n" || flag == "f"
                else { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }
                let objNum = firstObj + i
                if xref[objNum] == nil {
                    if flag == "f" {
                        xref[objNum] = .free
                    } else {
                        guard byteOffset >= 0, byteOffset < data.count else {
                            throw PdfShrinkAbort(.corruptOrUnsupportedStructure)
                        }
                        xref[objNum] = .uncompressed(offset: byteOffset, gen: gen)
                    }
                }
            }
        }
        guard let trailer = try scanner.parseValue(depth: 0).dictValue else {
            throw PdfShrinkAbort(.encryptedOrNoTrailer)
        }
        return trailer
    }

    private mutating func parseXrefStreamSection(at offset: Int) throws -> [String: PdfValue] {
        guard offset >= 0, offset < data.count else { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }
        var scanner = PdfScanner(data: data, offset: offset)
        guard scanner.readInt() != nil, scanner.readInt() != nil, scanner.consumeKeyword("obj"),
              let dict = try scanner.parseValue(depth: 0).dictValue,
              dict["Type"]?.nameValue == "XRef",
              let wArr = dict["W"]?.arrayValue, wArr.count == 3,
              let w0 = wArr[0].intValue, let w1 = wArr[1].intValue, let w2 = wArr[2].intValue,
              (0...8).contains(w0), (0...8).contains(w1), (0...8).contains(w2),
              w0 + w1 + w2 > 0,
              let size = dict["Size"]?.intValue, size > 0
        else { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }

        let indexValues: [Int]
        if let idxArr = dict["Index"]?.arrayValue {
            guard idxArr.count >= 2, idxArr.count % 2 == 0 else {
                throw PdfShrinkAbort(.corruptOrUnsupportedStructure)
            }
            var parsed: [Int] = []
            for v in idxArr {
                guard let n = v.intValue, n >= 0 else { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }
                parsed.append(n)
            }
            indexValues = parsed
        } else {
            indexValues = [0, size]
        }

        var totalEntries = 0
        for i in stride(from: 0, to: indexValues.count, by: 2) {
            let firstObj = indexValues[i]
            let count = indexValues[i + 1]
            guard count <= 200_000 - totalEntries, firstObj <= Int.max - count else {
                throw PdfShrinkAbort(.corruptOrUnsupportedStructure)
            }
            totalEntries += count
        }
        let entryWidth = w0 + w1 + w2
        guard let rawStream = try extractStreamSlice(dict: dict, afterDictOffset: scanner.offset) else {
            throw PdfShrinkAbort(.corruptOrUnsupportedStructure)
        }
        let predictor = try resolveDecodePredictor(dict["DecodeParms"])
        let expectedRaw = totalEntries * (entryWidth + ((10...15).contains(predictor) ? 1 : 0))
        let maxDecode = min(expectedRaw + 4096, 64 * 1024 * 1024)

        let decoded: Data
        if let filter = PdfImageShrinker.singleFilterName(dict["Filter"]) {
            guard filter == "FlateDecode",
                  let inflated = PdfFlateCodec.decodeZlib(rawStream, maxOutputBytes: maxDecode)
            else { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }
            if (10...15).contains(predictor) {
                guard let un = PdfFlateCodec.decodePngPredictorData(inflated, rowBytes: entryWidth, bytesPerPixel: 1) else {
                    throw PdfShrinkAbort(.corruptOrUnsupportedStructure)
                }
                decoded = un
            } else if predictor == 1 {
                decoded = inflated
            } else {
                throw PdfShrinkAbort(.corruptOrUnsupportedStructure)
            }
        } else if dict["Filter"] == nil {
            decoded = rawStream
        } else {
            throw PdfShrinkAbort(.corruptOrUnsupportedStructure)
        }

        guard decoded.count >= totalEntries * entryWidth else {
            throw PdfShrinkAbort(.corruptOrUnsupportedStructure)
        }

        var cursor = 0
        for pair in stride(from: 0, to: indexValues.count, by: 2) {
            let firstObj = indexValues[pair]
            let count = indexValues[pair + 1]
            for i in 0..<count {
                let objNum = firstObj + i
                let f0 = w0 == 0 ? 1 : readBigEndianInt(decoded, offset: cursor, length: w0)
                let f1 = readBigEndianInt(decoded, offset: cursor + w0, length: w1)
                let f2 = readBigEndianInt(decoded, offset: cursor + w0 + w1, length: w2)
                cursor += entryWidth
                guard xref[objNum] == nil else { continue }
                switch f0 {
                case 0: xref[objNum] = .free
                case 1:
                    guard f1 >= 0, f1 < data.count else { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }
                    xref[objNum] = .uncompressed(offset: f1, gen: f2)
                case 2:
                    guard f1 > 0, f2 >= 0 else { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }
                    xref[objNum] = .compressed(objStmNum: f1, index: f2)
                default:
                    throw PdfShrinkAbort(.corruptOrUnsupportedStructure)
                }
            }
        }
        return dict
    }

    func parseIndirectObjectHeaderAndDict(
        expectedObj: Int,
        expectedGen: Int,
        at offset: Int
    ) throws -> (dict: [String: PdfValue], afterDictOffset: Int)? {
        guard offset >= 0, offset < data.count else { return nil }
        var scanner = PdfScanner(data: data, offset: offset)
        guard let objNum = scanner.readInt(),
              let gen = scanner.readInt(),
              objNum == expectedObj, gen == expectedGen,
              scanner.consumeKeyword("obj")
        else { return nil }
        if scanner.consumeKeyword("endobj") {
            return ([:], scanner.offset)
        }
        let value = try scanner.parseValue(depth: 0)
        guard let dict = value.dictValue else {
            return ([:], scanner.offset)
        }
        return (dict, scanner.offset)
    }

    mutating func extractStreamSlice(dict: [String: PdfValue], afterDictOffset: Int) throws -> Data? {
        var scanner = PdfScanner(data: data, offset: afterDictOffset)
        scanner.skipWhitespaceAndComments()
        guard scanner.consumeKeyword("stream") else { return nil }
        guard scanner.offset < data.count else { return nil }
        if data[scanner.offset] == 0x0D {
            scanner.offset += 1
            if scanner.offset < data.count, data[scanner.offset] == 0x0A { scanner.offset += 1 }
        } else if data[scanner.offset] == 0x0A {
            scanner.offset += 1
        } else {
            return nil
        }

        guard let length = try resolveInt(dict["Length"]), length >= 0 else { return nil }
        let streamStart = scanner.offset
        guard length <= data.count - streamStart else { return nil }
        let streamEnd = streamStart + length

        var tail = PdfScanner(data: data, offset: streamEnd)
        tail.skipWhitespaceAndComments()
        guard tail.consumeKeyword("endstream") else { return nil }
        return data.subdata(in: streamStart..<streamEnd)
    }

    mutating func resolveObject(_ ref: (Int, Int)) throws -> PdfValue? {
        guard let entry = xref[ref.0] else { return nil }
        switch entry {
        case .free: return nil
        case let .uncompressed(offset, gen):
            guard gen == ref.1 else { return nil }
            var scanner = PdfScanner(data: data, offset: offset)
            guard let o = scanner.readInt(), let g = scanner.readInt(),
                  o == ref.0, g == ref.1, scanner.consumeKeyword("obj")
            else { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }
            return try scanner.parseValue(depth: 0)
        case let .compressed(objStmNum, index):
            guard ref.1 == 0 else { return nil }
            let stm = try loadObjStm(objStmNum)
            guard index < stm.offsets.count, stm.offsets[index].0 == ref.0 else {
                throw PdfShrinkAbort(.corruptOrUnsupportedStructure)
            }
            let rel = stm.offsets[index].1
            guard rel >= 0, rel < stm.decoded.count - stm.first else {
                throw PdfShrinkAbort(.corruptOrUnsupportedStructure)
            }
            let start = stm.first + rel
            var scanner = PdfScanner(data: stm.decoded, offset: start)
            return try scanner.parseValue(depth: 0)
        }
    }

    private mutating func loadObjStm(_ objStmNum: Int) throws -> (first: Int, offsets: [(Int, Int)], decoded: Data) {
        if let cached = objStmCache[objStmNum] { return cached }
        guard case let .uncompressed(offset, gen) = xref[objStmNum],
              let parsed = try parseIndirectObjectHeaderAndDict(expectedObj: objStmNum, expectedGen: gen, at: offset),
              parsed.dict["Type"]?.nameValue == "ObjStm",
              let n = parsed.dict["N"]?.intValue, n > 0, n <= 50_000,
              let first = parsed.dict["First"]?.intValue, first >= 0,
              let raw = try extractStreamSlice(dict: parsed.dict, afterDictOffset: parsed.afterDictOffset)
        else { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }

        let decoded: Data
        if PdfImageShrinker.singleFilterName(parsed.dict["Filter"]) == "FlateDecode" {
            guard let inflated = PdfFlateCodec.decodeZlib(raw, maxOutputBytes: 32 * 1024 * 1024) else {
                throw PdfShrinkAbort(.corruptOrUnsupportedStructure)
            }
            decoded = inflated
        } else if parsed.dict["Filter"] == nil {
            decoded = raw
        } else {
            throw PdfShrinkAbort(.corruptOrUnsupportedStructure)
        }
        guard first <= decoded.count else { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }

        var header = PdfScanner(data: decoded, offset: 0)
        var pairs: [(Int, Int)] = []
        pairs.reserveCapacity(n)
        for _ in 0..<n {
            guard let o = header.readInt(), let rel = header.readInt(), rel >= 0 else {
                throw PdfShrinkAbort(.corruptOrUnsupportedStructure)
            }
            pairs.append((o, rel))
        }
        let result = (first: first, offsets: pairs, decoded: decoded)
        if objStmCache.count >= 16 { objStmCache.removeAll(keepingCapacity: true) }
        objStmCache[objStmNum] = result
        return result
    }

    mutating func validatePageTree() -> PdfShrinkRefusalReason? {
        guard let rootRef, let catalog = try? resolveObject(rootRef)?.dictValue,
              let pagesRef = catalog["Pages"]?.refValue
        else { return .corruptOrUnsupportedStructure }

        var visited: Set<Int> = []
        var stack: [(ref: (Int, Int), depth: Int)] = [(pagesRef, 0)]
        var pageCount = 0

        while let current = stack.popLast() {
            if current.depth > 64 { return .pageTreeLoop }
            if !visited.insert(current.ref.0).inserted { return .pageTreeLoop }
            guard let node = try? resolveObject(current.ref)?.dictValue else {
                return .corruptOrUnsupportedStructure
            }
            let typeName = node["Type"]?.nameValue
            if typeName == "Pages" {
                if let kids = node["Kids"]?.arrayValue {
                    for kid in kids {
                        guard let kidRef = kid.refValue else { return .corruptOrUnsupportedStructure }
                        stack.append((kidRef, current.depth + 1))
                    }
                }
            } else if typeName == "Page" {
                pageCount += 1
                if pageCount > 50_000 { return .corruptOrUnsupportedStructure }
            }
        }
        return nil
    }

    mutating func resolveInt(_ value: PdfValue?) throws -> Int? {
        switch value {
        case let .int(v): return v
        case let .ref(o, g): return try resolveObject((o, g))?.intValue
        default: return nil
        }
    }

    mutating func resolveDecodePredictor(_ value: PdfValue?) throws -> Int {
        guard let value else { return 1 }
        let dict: [String: PdfValue]?
        switch value {
        case let .dict(d): dict = d
        case let .ref(o, g): dict = try resolveObject((o, g))?.dictValue
        case let .array(arr) where arr.count == 1:
            if case let .dict(d) = arr[0] { dict = d }
            else if case let .ref(o, g) = arr[0] { dict = try resolveObject((o, g))?.dictValue }
            else { dict = nil }
        default: dict = nil
        }
        return dict?["Predictor"]?.intValue ?? 1
    }

    mutating func resolveSupportedColorSpaceComponents(_ value: PdfValue?) throws -> Int? {
        guard let value else { return nil }
        let resolved: PdfValue
        if case let .ref(o, g) = value {
            guard let obj = try resolveObject((o, g)) else { return nil }
            resolved = obj
        } else {
            resolved = value
        }
        switch resolved {
        case let .name(name):
            switch name {
            case "DeviceRGB", "CalRGB": return 3
            case "DeviceGray", "CalGray": return 1
            default: return nil
            }
        case let .array(items) where !items.isEmpty:
            switch items[0].nameValue {
            case "CalRGB": return 3
            case "CalGray": return 1
            case "ICCBased" where items.count >= 2:
                guard let ref = items[1].refValue,
                      let iccDict = try resolveObject(ref)?.dictValue,
                      let n = iccDict["N"]?.intValue, n == 1 || n == 3
                else { return nil }
                return n
            default: return nil
            }
        default:
            return nil
        }
    }

    private func readBigEndianInt(_ bytes: Data, offset: Int, length: Int) -> Int {
        var value: UInt64 = 0
        for i in 0..<length {
            value = (value << 8) | UInt64(bytes[offset + i])
        }
        return Int(min(value, UInt64(Int.max)))
    }

    private static func findStartXref(in data: Data) -> Int? {
        let searchLen = min(data.count, 2048)
        let start = data.count - searchLen
        let needle = Array("startxref".utf8)
        var pos = data.count - needle.count
        while pos >= start {
            var matched = true
            for i in 0..<needle.count where data[pos + i] != needle[i] {
                matched = false
                break
            }
            if matched {
                var scanner = PdfScanner(data: data, offset: pos + needle.count)
                if let xrefOffset = scanner.readInt(), xrefOffset >= 0, xrefOffset < data.count {
                    return xrefOffset
                }
            }
            pos -= 1
        }
        return nil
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
        guard depth < 32, tokenBudget > 0 else { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }
        tokenBudget -= 1
        skipWhitespaceAndComments()
        guard offset < data.count else { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }

        let b = data[offset]
        switch b {
        case 0x2F: // '/'
            offset += 1
            let start = offset
            while offset < data.count && !Self.isWhitespace(data[offset]) && !Self.isDelimiter(data[offset]) {
                offset += 1
                if offset - start > 256 { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }
            }
            return .name(String(decoding: data[start..<offset], as: UTF8.self))
        case 0x3C: // '<' or '<<'
            if offset + 1 < data.count, data[offset + 1] == 0x3C {
                offset += 2
                var dict: [String: PdfValue] = [:]
                while true {
                    skipWhitespaceAndComments()
                    guard offset + 1 < data.count else { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }
                    if data[offset] == 0x3E && data[offset + 1] == 0x3E { offset += 2; return .dict(dict) }
                    guard case let .name(key) = try parseValue(depth: depth + 1) else {
                        throw PdfShrinkAbort(.corruptOrUnsupportedStructure)
                    }
                    dict[key] = try parseValue(depth: depth + 1)
                }
            }
            offset += 1
            let start = offset
            while offset < data.count && data[offset] != 0x3E {
                offset += 1
                if offset - start > 256_000 { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }
            }
            guard offset < data.count else { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }
            let raw = data.subdata(in: start..<offset)
            offset += 1
            return .string(raw)
        case 0x5B: // '['
            offset += 1
            var items: [PdfValue] = []
            while true {
                skipWhitespaceAndComments()
                guard offset < data.count else { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }
                if data[offset] == 0x5D { offset += 1; return .array(items) }
                items.append(try parseValue(depth: depth + 1))
            }
        case 0x28: // '(' literal string
            offset += 1
            let start = offset
            var parens = 1
            while offset < data.count && parens > 0 {
                let ch = data[offset]
                if ch == 0x5C { offset = min(offset + 2, data.count); continue } // backslash escape
                if ch == 0x28 { parens += 1 } else if ch == 0x29 { parens -= 1 }
                offset += 1
                if offset - start > 256_000 || parens > 32 { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }
            }
            guard parens == 0 else { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }
            return .string(data.subdata(in: start..<(offset - 1)))
        default:
            guard let word = readWord() else { throw PdfShrinkAbort(.corruptOrUnsupportedStructure) }
            if word == "true" { return .bool(true) }
            if word == "false" { return .bool(false) }
            if word == "null" { return .null }
            if let num = Int(word) {
                let saved = offset
                if num >= 0, let gen = readInt(), gen >= 0, consumeKeyword("R") {
                    return .ref(num, gen)
                }
                offset = saved
                return .int(num)
            }
            if let dbl = Double(word) { return .real(dbl) }
            throw PdfShrinkAbort(.corruptOrUnsupportedStructure)
        }
    }

    private static func isWhitespace(_ b: UInt8) -> Bool {
        b == 0x00 || b == 0x09 || b == 0x0A || b == 0x0C || b == 0x0D || b == 0x20
    }

    private static func isDelimiter(_ b: UInt8) -> Bool {
        b == 0x28 || b == 0x29 || b == 0x3C || b == 0x3E ||
            b == 0x5B || b == 0x5D || b == 0x7B || b == 0x7D ||
            b == 0x2F || b == 0x25
    }
}
