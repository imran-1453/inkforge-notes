import CoreGraphics
import Foundation
import QuickLookThumbnailing

/// O(1) QuickLook thumbnail extension provider for `com.inkforge.lnote` packages and `.lnotezip` archives.
/// Reads ONLY `thumb.webp` (never touches `pages/`, `chunks/`, or embedded `pdfs/`) and stays well
/// under the iOS 30 MB extension memory ceiling (< 15 MB peak RSS via `ImageIO` downsampling).
public final class ThumbnailProvider: QLThumbnailProvider {
    public override func provideThumbnail(
        for request: QLFileThumbnailRequest,
        _ handler: @escaping (QLThumbnailReply?, Error?) -> Void
    ) {
        let fileURL = request.fileURL
        let maxSize = request.maximumSize
        let scale = max(request.scale, 1.0)
        let maxPixelSize = max(maxSize.width, maxSize.height) * scale

        let reply = QLThumbnailReply(contextSize: maxSize, drawing: { context in
            // 1. iCloud placeholder guard: never force synchronous download of an evicted file.
            if PackageThumbReader.isICloudPlaceholder(fileURL) {
                return PackageThumbReader.drawPlaceholderIcon(
                    in: context,
                    size: maxSize,
                    isICloudPlaceholder: true
                )
            }

            // 2. O(1) direct thumb.webp read (packageV2 directory or single-entry .lnotezip CD lookup).
            guard let image = PackageThumbReader.readThumbnailImage(
                at: fileURL,
                maxPixelSize: maxPixelSize
            ) else {
                return PackageThumbReader.drawPlaceholderIcon(
                    in: context,
                    size: maxSize,
                    isICloudPlaceholder: false
                )
            }

            // 3. Aspect-fit centered drawing within requested context size.
            PackageThumbReader.drawAspectFitCentered(image, in: context, size: maxSize)
            return true
        })

        handler(reply, nil)
    }
}
