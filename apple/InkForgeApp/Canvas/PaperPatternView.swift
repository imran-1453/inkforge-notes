import QuartzCore
import UIKit

/// The lines and dots of the paper, drawn in tiles, so that they stay sharp at every zoom and only
/// the part in view costs memory.
final class PaperPatternView: UIView {
    private let tiles = ZeroFadeTiledLayer()
    private let drawer: PaperTileDrawer

    /// `shapes` without the background, in page points.
    init(shapes: ArraySlice<PaperShape>, frame: CGRect, tone: PaperTone) {
        drawer = PaperTileDrawer(shapes: shapes, tone: tone)
        super.init(frame: frame)
        isUserInteractionEnabled = false
        autoresizingMask = [.flexibleWidth, .flexibleHeight]
        tiles.delegate = drawer
        tiles.isOpaque = false
        tiles.frame = bounds
        layer.addSublayer(tiles)
    }

    required init?(coder: NSCoder) {
        return nil
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard tiles.frame != bounds else { return }
        tiles.frame = bounds
        tiles.setNeedsDisplay()
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        guard let scale = window?.screen.scale else { return }
        if tiles.contentsScale != scale {
            tiles.contentsScale = scale
        }
        tiles.setNeedsDisplay()
    }
}

/// `CALayer.delegate` is weak and a tile that already runs keeps the drawer alive, so nothing can
/// be left behind when the paper changes.
private final class PaperTileDrawer: NSObject, Sendable {
    private let shapes: ArraySlice<PaperShape>
    private let tone: PaperTone

    init(shapes: ArraySlice<PaperShape>, tone: PaperTone) {
        self.tone = tone
        self.shapes = shapes
    }
}

extension PaperTileDrawer: CALayerDelegate {
    /// Core Animation calls this on several background threads at once.
    nonisolated func draw(_ layer: CALayer, in ctx: CGContext) {
        PaperDrawing.draw(shapes, in: ctx, clippedTo: ctx.boundingBoxOfClipPath, tone: tone)
    }

    nonisolated func action(for layer: CALayer, forKey event: String) -> (any CAAction)? {
        NSNull()
    }
}
