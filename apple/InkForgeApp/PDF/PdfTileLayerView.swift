import CoreGraphics
import Foundation
import os
import QuartzCore
import UIKit

/// Renders a single PDF page as the paper layer beneath ink inside `PageCanvasView.paperView`.
///
/// Architecture:
/// - Kept as an isolated `UIView` so future dark-paper / tone passes (`T-016`) can wrap or filter
///   it independently without touching PDF tile rendering.
/// - Shows a fast low-resolution bitmap (`0.5x`, clamped by `PdfMemoryBudget`) first while sharp
///   tiles bake asynchronously in a `ZeroFadeTiledLayer` (`fadeDuration == 0`) via
///   `WeakTileLayerProxy`.
/// - Releases all preview and tile memory immediately when moved off-screen (`window == nil`) or
///   explicitly via `releaseResources()`.
@MainActor
public final class PdfTileLayerView: UIView {
    /// Target low-resolution preview scale in pixels per page point before memory clamping.
    public static let lowResPreviewScale: CGFloat = 0.5
    /// Caps the low-resolution preview edge so oversized PDFs stay fast and light.
    public static let maxLowResEdgePx: CGFloat = 1_024

    private let adapter: any PdfEngineAdapter
    private let pageIndex: Int
    private let pageSize: CGSize
    private let lowResImageView = UIImageView()
    private let lifetime = LifetimeState()

    private var tiles: ZeroFadeTiledLayer?
    private var proxy: WeakTileLayerProxy?

    /// Exposed for tests verifying off-screen teardown.
    var hasActiveTiles: Bool { tiles != nil }
    var hasLowResPreview: Bool { lowResImageView.image != nil }

    public init(adapter: any PdfEngineAdapter, pageIndex: Int, pageSize: CGSize, frame: CGRect) {
        self.adapter = adapter
        self.pageIndex = pageIndex
        self.pageSize = pageSize
        super.init(frame: frame)

        isUserInteractionEnabled = false
        autoresizingMask = [.flexibleWidth, .flexibleHeight]
        backgroundColor = .white

        lowResImageView.frame = bounds
        lowResImageView.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        lowResImageView.contentMode = .scaleToFill
        lowResImageView.isUserInteractionEnabled = false
        lowResImageView.backgroundColor = .white
        addSubview(lowResImageView)
    }

    public required init?(coder: NSCoder) {
        nil
    }

    deinit {
        lifetime.shutdown()
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        lowResImageView.frame = bounds
        guard let tiles, tiles.frame != bounds else { return }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        tiles.frame = bounds
        CATransaction.commit()
        tiles.setNeedsDisplay()
    }

    public override func didMoveToWindow() {
        super.didMoveToWindow()
        if let window {
            activateIfNeeded(displayScale: max(window.screen.scale, 1))
        } else {
            releaseResources()
        }
    }

    /// Tears down the tiled layer, stops in-flight renders, and clears the low-res bitmap.
    public func releaseResources() {
        lifetime.shutdown()
        lowResImageView.image = nil
        tiles?.delegate = nil
        tiles?.removeFromSuperlayer()
        tiles = nil
        proxy = nil
    }

    private func activateIfNeeded(displayScale: CGFloat) {
        if let tiles {
            if tiles.contentsScale != displayScale {
                tiles.contentsScale = displayScale
                tiles.setNeedsDisplay()
            }
            return
        }

        let newDrawer = PdfTileDrawer(adapter: adapter, pageIndex: pageIndex)
        let newProxy = WeakTileLayerProxy(owner: newDrawer)
        let newTiles = ZeroFadeTiledLayer()
        newTiles.delegate = newProxy
        // Transparent until each sharp tile finishes so the fast low-res preview stays visible.
        newTiles.isOpaque = false
        newTiles.contentsScale = displayScale
        newTiles.frame = bounds
        layer.addSublayer(newTiles)

        tiles = newTiles
        proxy = newProxy
        let previewTask = startLowResPreview()
        lifetime.replace(drawer: newDrawer, previewTask: previewTask)
        newTiles.setNeedsDisplay()
    }

    private func startLowResPreview() -> Task<Void, Never> {
        let adapter = adapter
        let pageIndex = pageIndex
        let pageSize = pageSize
        let maxDim = max(pageSize.width, pageSize.height)
        guard maxDim.isFinite, maxDim > 0 else { return Task {} }
        let previewScale = max(min(Self.lowResPreviewScale, Self.maxLowResEdgePx / maxDim), 0.1)
        let cropRect = CGRect(origin: .zero, size: pageSize)

        return Task.detached(priority: .userInitiated) { [weak self] in
            guard !Task.isCancelled else { return }
            guard let cgImage = try? adapter.renderTile(
                pageIndex: pageIndex,
                cropRectPt: cropRect,
                scale: previewScale,
                smartDarkInvert: false
            ) else { return }
            guard !Task.isCancelled else { return }
            await MainActor.run { [weak self] in
                guard let self, self.window != nil, self.tiles != nil else { return }
                self.lowResImageView.image = UIImage(cgImage: cgImage)
            }
        }
    }
}

/// Thread-safe holder cleaned up from both `@MainActor` teardown and `nonisolated deinit`.
private final class LifetimeState: Sendable {
    private struct State: Sendable {
        var drawer: PdfTileDrawer?
        var previewTask: Task<Void, Never>?
    }

    private let lock = OSAllocatedUnfairLock(initialState: State())

    func replace(drawer: PdfTileDrawer, previewTask: Task<Void, Never>) {
        let previous = lock.withLock { state -> State in
            let old = state
            state = State(drawer: drawer, previewTask: previewTask)
            return old
        }
        previous.previewTask?.cancel()
        previous.drawer?.shutdown()
    }

    func shutdown() {
        let previous = lock.withLock { state -> State in
            let old = state
            state = State()
            return old
        }
        previous.previewTask?.cancel()
        previous.drawer?.shutdown()
    }
}

/// Draws individual `ZeroFadeTiledLayer` tiles off the main thread via `PdfEngineAdapter`.
final class PdfTileDrawer: PdfTileLayerDrawing, Sendable {
    private let adapter: any PdfEngineAdapter
    private let pageIndex: Int
    private let isShutDown = OSAllocatedUnfairLock(initialState: false)

    init(adapter: any PdfEngineAdapter, pageIndex: Int) {
        self.adapter = adapter
        self.pageIndex = pageIndex
    }

    func shutdown() {
        isShutDown.withLock { $0 = true }
    }

    func drawTile(of layer: CALayer, in ctx: CGContext) {
        guard !isShutDown.withLock({ $0 }),
              let tile = TilePlacement(context: ctx)
        else { return }

        guard let image = try? adapter.renderTile(
            pageIndex: pageIndex,
            cropRectPt: tile.region.pageRect,
            scale: tile.region.scale,
            smartDarkInvert: false
        ) else { return }

        guard !isShutDown.withLock({ $0 }) else { return }
        tile.draw(image, in: ctx)
    }
}
