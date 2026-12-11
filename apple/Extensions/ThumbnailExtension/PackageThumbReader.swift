import Compression
import CoreGraphics
import Foundation
import ImageIO

/// O(1) thumbnail reader for `.lnote` (`packageV2`) directory packages and `.lnotezip` archives.
/// Strictly obeys QuickLook extension Jetsam limits (< 15 MB peak RSS) by:
/// - Skipping evicted `.icloud` placeholders without triggering downloads.
/// - Reading ONLY `<package>/thumb.webp` (never opening `pages/`, `chunks/`, or `pdfs/`).
/// - Seeking directly to the ZIP Central Directory for `.lnotezip` to extract only `"thumb.webp"`.
/// - Downsampling via `ImageIO` (`CGImageSourceCreateThumbnailAtIndex`) to `maxPixelSize`.
public enum PackageThumbReader: Sendable {
    private static let maxThumbnailBytes: Int = 8 * 1024 * 1024
    private static let maxCentralDirectoryBytes: Int = 4 * 1024 * 1024
    private static let eocdTailReadWindow: Int = 65_557 // 22-byte EOCD + max 65,535-byte ZIP comment
    private static let eocdSignature: UInt32 = 0x0605_4B50
    private static let centralDirHeaderSignature: UInt32 = 0x0201_4B50
    private static let localFileHeaderSignature: UInt32 = 0x0403_4B50

    // MARK: - iCloud Placeholder Guard

    /// Returns `true` if `url` represents an undownloaded iCloud Drive placeholder.
    /// Does NOT initiate any download or coordinated file read.
    public static func isICloudPlaceholder(_ url: URL) -> Bool {
        let fileName = url.lastPathComponent
        if fileName.hasPrefix(".") && fileName.lowercased().hasSuffix(".icloud") {
            return true
        }

        let keys: Set<URLResourceKey> = [
            .isUbiquitousItemKey,
            .ubiquitousItemDownloadingStatusKey
        ]
        if let values = try? url.resourceValues(forKeys: keys),
           values.isUbiquitousItem == true,
           let status = values.ubiquitousItemDownloadingStatus,
           status == .notDownloaded
        {
            return true
        }

        return false
    }

    // MARK: - O(1) Thumbnail Loading

    public static func readThumbnailImage(at url: URL, maxPixelSize: CGFloat) -> CGImage? {
        guard !isICloudPlaceholder(url) else { return nil }
        guard let rawData = readThumbnailBytes(at: url),
              !rawData.isEmpty,
              rawData.count <= maxThumbnailBytes
        else {
            return nil
        }

        return decodeDownsampledThumbnail(from: rawData, maxPixelSize: maxPixelSize)
    }

    public static func readThumbnailBytes(at url: URL) -> Data? {
        var isDirectory: ObjCBool = false
        guard FileManager.default.fileExists(atPath: url.path, isDirectory: &isDirectory) else {
            return nil
        }

        if isDirectory.boolValue {
            return readPackageV2Thumb(in: url)
        } else {
            return readSingleZipEntryThumb(from: url)
        }
    }

    /// Reads ONLY `<package>/thumb.webp` in O(1) time without touching `pages/`, `chunks/`, or `pdfs/`.
    private static func readPackageV2Thumb(in packageURL: URL) -> Data? {
        let thumbURL = packageURL.appendingPathComponent("thumb.webp")
        guard let attrs = try? FileManager.default.attributesOfItem(atPath: thumbURL.path),
              let fileSize = attrs[.size] as? NSNumber,
              fileSize.intValue > 0,
              fileSize.intValue <= maxThumbnailBytes
        else {
            return nil
        }
        return try? Data(contentsOf: thumbURL, options: .mappedIfSafe)
    }

    /// Reads ONLY `"thumb.webp"` from a `.lnotezip` archive by seeking straight to the End of Central Directory
    /// and Central Directory, avoiding decompressing or mapping the full archive (e.g., 200 MB PDF payload).
    private static func readSingleZipEntryThumb(from zipURL: URL) -> Data? {
        guard let handle = try? FileHandle(forReadingFrom: zipURL) else {
            return nil
        }
        defer { try? handle.close() }

        guard let fileSizeU64 = try? handle.seekToEnd(),
              fileSizeU64 >= 22
        else {
            return nil
        }

        let tailLength = Int(min(fileSizeU64, UInt64(eocdTailReadWindow)))
        let tailOffset = fileSizeU64 - UInt64(tailLength)
        guard (try? handle.seek(toOffset: tailOffset)) != nil,
              let tailData = try? handle.read(upToCount: tailLength),
              tailData.count >= 22
        else {
            return nil
        }

        guard let eocdIndex = findEOCDOffset(in: tailData) else {
            return nil
        }

        let cdSize = Int(readUInt32LE(tailData, at: eocdIndex + 12))
        let cdOffset = UInt64(readUInt32LE(tailData, at: eocdIndex + 16))
        guard cdSize > 0,
              cdSize <= maxCentralDirectoryBytes,
              cdOffset + UInt64(cdSize) <= fileSizeU64
        else {
            return nil
        }

        guard (try? handle.seek(toOffset: cdOffset)) != nil,
              let cdData = try? handle.read(upToCount: cdSize),
              cdData.count == cdSize
        else {
            return nil
        }

        guard let entry = findThumbEntryInCentralDirectory(cdData) else {
            return nil
        }

        guard entry.compressedSize > 0,
              entry.compressedSize <= maxThumbnailBytes,
              entry.uncompressedSize <= maxThumbnailBytes,
              entry.localHeaderOffset + 30 <= fileSizeU64
        else {
            return nil
        }

        guard (try? handle.seek(toOffset: entry.localHeaderOffset)) != nil,
              let localHeader = try? handle.read(upToCount: 30),
              localHeader.count == 30,
              readUInt32LE(localHeader, at: 0) == localFileHeaderSignature
        else {
            return nil
        }

        let localNameLen = UInt64(readUInt16LE(localHeader, at: 26))
        let localExtraLen = UInt64(readUInt16LE(localHeader, at: 28))
        let payloadOffset = entry.localHeaderOffset + 30 + localNameLen + localExtraLen
        guard payloadOffset + UInt64(entry.compressedSize) <= fileSizeU64 else {
            return nil
        }

        guard (try? handle.seek(toOffset: payloadOffset)) != nil,
              let payload = try? handle.read(upToCount: entry.compressedSize),
              payload.count == entry.compressedSize
        else {
            return nil
        }

        switch entry.compressionMethod {
        case 0:
            // Stored (uncompressed) entry — zero extra copies.
            return payload
        case 8:
            // Raw Deflate entry — bounded decompression with Compression framework.
            return inflateRawDeflate(payload, expectedSize: entry.uncompressedSize)
        default:
            return nil
        }
    }

    // MARK: - ImageIO Bounded Downsampling (< 15 MB RSS)

    public static func decodeDownsampledThumbnail(from data: Data, maxPixelSize: CGFloat) -> CGImage? {
        let sourceOptions: [CFString: Any] = [
            kCGImageSourceShouldCache: false
        ]
        guard let source = CGImageSourceCreateWithData(data as CFData, sourceOptions as CFDictionary) else {
            return nil
        }

        let clampedPixels = max(32, min(Int(ceil(maxPixelSize)), 2048))
        let thumbnailOptions: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: false,
            kCGImageSourceThumbnailMaxPixelSize: clampedPixels
        ]
        return CGImageSourceCreateThumbnailAtIndex(source, 0, thumbnailOptions as CFDictionary)
    }

    // MARK: - Drawing Helpers (Pure CoreGraphics, Swift 6 Safe)

    public static func drawAspectFitCentered(_ image: CGImage, in context: CGContext, size: CGSize) {
        guard size.width > 0, size.height > 0, image.width > 0, image.height > 0 else { return }

        let imgWidth = CGFloat(image.width)
        let imgHeight = CGFloat(image.height)
        let scale = min(size.width / imgWidth, size.height / imgHeight)
        let scaledSize = CGSize(width: imgWidth * scale, height: imgHeight * scale)
        let origin = CGPoint(
            x: 0.5 * (size.width - scaledSize.width),
            y: 0.5 * (size.height - scaledSize.height)
        )
        let drawRect = CGRect(origin: origin, size: scaledSize)

        context.saveGState()
        context.interpolationQuality = .high
        let cornerRadius = min(scaledSize.width, scaledSize.height) * 0.04
        let clipPath = CGPath(
            roundedRect: drawRect,
            cornerWidth: cornerRadius,
            cornerHeight: cornerRadius,
            transform: nil
        )
        context.addPath(clipPath)
        context.clip()
        context.draw(image, in: drawRect)
        context.restoreGState()
    }

    @discardableResult
    public static func drawPlaceholderIcon(
        in context: CGContext,
        size: CGSize,
        isICloudPlaceholder: Bool
    ) -> Bool {
        guard size.width > 0, size.height > 0 else { return false }

        let margin = min(size.width, size.height) * 0.08
        let pageWidth = min(size.width - 2 * margin, (size.height - 2 * margin) * 0.75)
        let pageHeight = pageWidth / 0.75
        let pageRect = CGRect(
            x: 0.5 * (size.width - pageWidth),
            y: 0.5 * (size.height - pageHeight),
            width: pageWidth,
            height: pageHeight
        )
        let cornerRadius = pageWidth * 0.08

        context.saveGState()

        // Clean paper sheet background
        let cardPath = CGPath(
            roundedRect: pageRect,
            cornerWidth: cornerRadius,
            cornerHeight: cornerRadius,
            transform: nil
        )
        context.setFillColor(red: 0.98, green: 0.985, blue: 0.995, alpha: 1.0)
        context.addPath(cardPath)
        context.fillPath()

        context.setStrokeColor(red: 0.0, green: 0.0, blue: 0.0, alpha: 0.12)
        context.setLineWidth(max(1.0, pageWidth * 0.008))
        context.addPath(cardPath)
        context.strokePath()

        // Top accent bar (InkBlue or muted gray for iCloud placeholder)
        let accentRect = CGRect(
            x: pageRect.minX + pageWidth * 0.12,
            y: pageRect.maxY - pageHeight * 0.18,
            width: pageWidth * 0.76,
            height: pageHeight * 0.06
        )
        if isICloudPlaceholder {
            context.setFillColor(red: 0.55, green: 0.58, blue: 0.64, alpha: 0.85)
        } else {
            context.setFillColor(red: 0.0, green: 0.478, blue: 1.0, alpha: 0.90)
        }
        let accentPath = CGPath(
            roundedRect: accentRect,
            cornerWidth: accentRect.height * 0.5,
            cornerHeight: accentRect.height * 0.5,
            transform: nil
        )
        context.addPath(accentPath)
        context.fillPath()

        // Subtle ruled notebook lines
        context.setStrokeColor(red: 0.32, green: 0.35, blue: 0.40, alpha: 0.18)
        context.setLineWidth(max(1.0, pageHeight * 0.006))
        for row in 0..<5 {
            let y = pageRect.maxY - pageHeight * (0.30 + CGFloat(row) * 0.12)
            let rightInset = (row == 4) ? pageWidth * 0.35 : pageWidth * 0.12
            context.move(to: CGPoint(x: pageRect.minX + pageWidth * 0.12, y: y))
            context.addLine(to: CGPoint(x: pageRect.maxX - rightInset, y: y))
        }
        context.strokePath()

        context.restoreGState()
        return true
    }

    // MARK: - Minimal Single-Entry ZIP Central Directory Parser

    private struct ZipEntryLocation: Sendable {
        let compressionMethod: UInt16
        let compressedSize: Int
        let uncompressedSize: Int
        let localHeaderOffset: UInt64
    }

    private static func findEOCDOffset(in tail: Data) -> Int? {
        guard tail.count >= 22 else { return nil }
        var idx = tail.count - 22
        while idx >= 0 {
            if readUInt32LE(tail, at: idx) == eocdSignature {
                let commentLen = Int(readUInt16LE(tail, at: idx + 20))
                if idx + 22 + commentLen == tail.count {
                    return idx
                }
            }
            if idx == 0 { break }
            idx -= 1
        }
        return nil
    }

    private static func findThumbEntryInCentralDirectory(_ cdData: Data) -> ZipEntryLocation? {
        var offset = 0
        while offset + 46 <= cdData.count {
            guard readUInt32LE(cdData, at: offset) == centralDirHeaderSignature else {
                break
            }
            let compressionMethod = readUInt16LE(cdData, at: offset + 10)
            let compressedSize = Int(readUInt32LE(cdData, at: offset + 20))
            let uncompressedSize = Int(readUInt32LE(cdData, at: offset + 24))
            let nameLen = Int(readUInt16LE(cdData, at: offset + 28))
            let extraLen = Int(readUInt16LE(cdData, at: offset + 30))
            let commentLen = Int(readUInt16LE(cdData, at: offset + 32))
            let localHeaderOffset = UInt64(readUInt32LE(cdData, at: offset + 42))

            let nameStart = offset + 46
            let nameEnd = nameStart + nameLen
            guard nameEnd <= cdData.count else { break }

            if let name = String(data: cdData.subdata(in: nameStart..<nameEnd), encoding: .utf8) {
                let normalized = name.lowercased()
                if normalized == "thumb.webp" || normalized.hasSuffix("/thumb.webp") {
                    return ZipEntryLocation(
                        compressionMethod: compressionMethod,
                        compressedSize: compressedSize,
                        uncompressedSize: uncompressedSize,
                        localHeaderOffset: localHeaderOffset
                    )
                }
            }

            offset = nameEnd + extraLen + commentLen
        }
        return nil
    }

    private static func inflateRawDeflate(_ compressed: Data, expectedSize: Int) -> Data? {
        guard expectedSize > 0, expectedSize <= maxThumbnailBytes else { return nil }
        var destination = Data(count: expectedSize)
        let decodedCount = destination.withUnsafeMutableBytes { dstRaw in
            compressed.withUnsafeBytes { srcRaw in
                guard let dstPtr = dstRaw.bindMemory(to: UInt8.self).baseAddress,
                      let srcPtr = srcRaw.bindMemory(to: UInt8.self).baseAddress
                else {
                    return 0
                }
                return compression_decode_buffer(
                    dstPtr,
                    expectedSize,
                    srcPtr,
                    compressed.count,
                    nil,
                    COMPRESSION_ZLIB
                )
            }
        }
        guard decodedCount > 0 else { return nil }
        if decodedCount < expectedSize {
            destination.removeSubrange(decodedCount..<expectedSize)
        }
        return destination
    }

    private static func readUInt16LE(_ data: Data, at offset: Int) -> UInt16 {
        let b0 = UInt16(data[data.startIndex + offset])
        let b1 = UInt16(data[data.startIndex + offset + 1])
        return b0 | (b1 << 8)
    }

    private static func readUInt32LE(_ data: Data, at offset: Int) -> UInt32 {
        let b0 = UInt32(data[data.startIndex + offset])
        let b1 = UInt32(data[data.startIndex + offset + 1])
        let b2 = UInt32(data[data.startIndex + offset + 2])
        let b3 = UInt32(data[data.startIndex + offset + 3])
        return b0 | (b1 << 8) | (b2 << 16) | (b3 << 24)
    }
}
