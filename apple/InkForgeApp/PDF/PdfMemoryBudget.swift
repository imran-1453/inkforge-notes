import CoreGraphics
import Foundation

/// PDF memory gate backed by `MemoryBudgetGuard` (`os_proc_available_memory() / 4`,
/// `phys_footprint`, and `BitmapLimits` 16,384 px / 100 MP caps).
public struct PdfMemoryBudget: Sendable {
    public static let maxRenderEdgePx: Int = BitmapLimits.maxAxisPx
    public static let maxRenderPixels: Int = BitmapLimits.maxTotalPx

    private let provider: any MemoryBudgetProvider

    public init(provider: any MemoryBudgetProvider = MemoryBudgetGuard.shared) {
        self.provider = provider
    }

    public func currentSnapshot() -> MemorySnapshot {
        provider.currentSnapshot()
    }

    public func availableMB() -> Int {
        Int(provider.currentSnapshot().availableHeadroomBytes / (1024 * 1024))
    }

    public var isLowMemory: Bool {
        provider.currentSnapshot().isLowMemoryThresholdHit
    }

    public var maxSingleBitmapBytes: Int {
        provider.maxSingleBitmapBytes
    }

    /// Validates memory pressure and clamps requested tile pixel dimensions to `16,384 px`,
    /// `100 MP`, and `avail / 4`.
    public func safeTilePixelSize(for requestedPx: CGSize) throws -> (width: Int, height: Int, wasClamped: Bool) {
        let snapshot = provider.currentSnapshot()
        if snapshot.isLowMemoryThresholdHit {
            throw PdfEngineError.lowMemoryRefusal(availableMB: Int(snapshot.availableHeadroomBytes / (1024 * 1024)))
        }
        guard requestedPx.width.isFinite, requestedPx.height.isFinite,
              requestedPx.width > 0, requestedPx.height > 0
        else {
            throw PdfEngineError.corruptPdfStructure("Invalid tile pixel dimensions")
        }

        let (safePx, wasClamped) = provider.renderSafeSize(requestedPx: requestedPx)
        let width = Int(safePx.width.rounded(.down))
        let height = Int(safePx.height.rounded(.down))
        guard width >= 1, height >= 1,
              width <= Self.maxRenderEdgePx, height <= Self.maxRenderEdgePx,
              width <= Self.maxRenderPixels / height,
              width * height <= provider.maxSingleBitmapBytes / 4
        else {
            throw PdfEngineError.lowMemoryRefusal(availableMB: Int(snapshot.availableHeadroomBytes / (1024 * 1024)))
        }
        return (width, height, wasClamped)
    }
}
