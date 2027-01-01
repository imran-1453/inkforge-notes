import Foundation

/// RGB of a four-byte BGRA or RGBA readback. Ignore alpha and row padding.
/// Check the final opaque picture only. Transparent ink can legitimately be all black.
enum BlackFrameGuard {
    static func isBitmapAllBlack(
        _ bytes: UnsafeRawBufferPointer, width: Int, height: Int, bytesPerRow: Int
    ) -> Bool {
        guard width > 0, height > 0, bytesPerRow > 0, width <= bytesPerRow / 4,
              height <= bytes.count / bytesPerRow else { return false }
        for row in 0..<height {
            let start = row * bytesPerRow
            for offset in stride(from: start, to: start + width * 4, by: 4) {
                if bytes.loadUnaligned(fromByteOffset: offset, as: UInt32.self) & 0x00FF_FFFF != 0 {
                    return false
                }
            }
        }
        return true
    }
}
