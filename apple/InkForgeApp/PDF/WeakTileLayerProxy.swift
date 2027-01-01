import CoreGraphics
import Foundation
import os
import QuartzCore

/// Background-safe tile renderer invoked by `WeakTileLayerProxy`.
public protocol PdfTileLayerDrawing: AnyObject, Sendable {
    func drawTile(of layer: CALayer, in ctx: CGContext)
}

/// Weakly-referencing `CALayerDelegate` for `CATiledLayer`.
///
/// `CATiledLayer` invokes `draw(_:in:)` on multiple background threads and can race with view
/// teardown on the main thread. Holding the drawer weakly inside an unfair lock ensures a
/// background tile draw either retains a live drawer for the duration of the call or returns
/// immediately once the view has released it.
public final class WeakTileLayerProxy: NSObject, Sendable {
    private struct Box {
        weak var owner: (any PdfTileLayerDrawing)?
    }

    private let box: OSAllocatedUnfairLock<Box>

    public init(owner: any PdfTileLayerDrawing) {
        box = OSAllocatedUnfairLock(uncheckedState: Box(owner: owner))
        super.init()
    }
}

extension WeakTileLayerProxy: CALayerDelegate {
    public nonisolated func draw(_ layer: CALayer, in ctx: CGContext) {
        let owner = box.withLockUnchecked { $0.owner }
        owner?.drawTile(of: layer, in: ctx)
    }

    public nonisolated func action(for layer: CALayer, forKey event: String) -> (any CAAction)? {
        NSNull()
    }
}
