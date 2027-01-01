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
        lifetime.replace(drawer: newDrawer)
        startLowResPreview(newDrawer)
        newTiles.setNeedsDisplay()
    }

    static func previewScale(longEdge: CGFloat) -> CGFloat {
        min(lowResPreviewScale, maxLowResEdgePx / longEdge)
    }

    private func startLowResPreview(_ drawer: PdfTileDrawer) {
        let edge = max(pageSize.width, pageSize.height)
        guard edge.isFinite, edge > 0 else { return }
        let scale = Self.previewScale(longEdge: edge)
        let rect = CGRect(origin: .zero, size: pageSize)
        PdfPreviewQueue.shared.enqueue(drawer: drawer, rect: rect, scale: scale) { [weak self] image in
            guard let self, self.window != nil, self.tiles != nil else { return }
            self.lowResImageView.image = UIImage(cgImage: image)
        }
    }
}

/// Prioritize newly visible pages, without starting one task per page while scrolling.
/// Sharp tiles use Core Animation's own workers and do not depend on preview delivery.
@MainActor
private final class PdfPreviewQueue {
    static let shared = PdfPreviewQueue()
    private struct Job {
        let drawer: PdfTileDrawer
        let rect: CGRect
        let scale: CGFloat
        let deliver: @MainActor (CGImage) -> Void
    }
    private var waiting: [Job] = []
    private var running = 0

    func enqueue(drawer: PdfTileDrawer, rect: CGRect, scale: CGFloat,
                 deliver: @escaping @MainActor (CGImage) -> Void) {
        waiting.removeAll { !$0.drawer.isActive }
        if waiting.count == 8 { waiting.removeFirst() }
        waiting.append(Job(drawer: drawer, rect: rect, scale: scale, deliver: deliver))
        drain()
    }

    private func drain() {
        while running < 2, let job = waiting.popLast() {
            guard job.drawer.isActive else { continue }
            running += 1
            Task { @MainActor in
                if let image = await job.drawer.preview(rect: job.rect, scale: job.scale), job.drawer.isActive {
                    job.deliver(image)
                }
                running -= 1
                drain()
            }
        }
    }
}

/// Thread-safe holder for main-actor teardown and nonisolated deinit.
private final class LifetimeState: Sendable {
    private let current = OSAllocatedUnfairLock<PdfTileDrawer?>(initialState: nil)

    func replace(drawer: PdfTileDrawer?) {
        let old = current.withLock { value in
            let previous = value
            value = drawer
            return previous
        }
        old?.shutdown()
    }

    func shutdown() { replace(drawer: nil) }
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

    var isActive: Bool { !isShutDown.withLock { $0 } }

    func preview(rect: CGRect, scale: CGFloat) async -> CGImage? {
        render(rect: rect, scale: scale)
    }

    private func render(rect: CGRect, scale: CGFloat) -> CGImage? {
        guard isActive else { return nil }
        if let kit = adapter as? ApplePdfKitAdapter {
            return try? kit.renderVisibleTile(pageIndex: pageIndex, cropRectPt: rect, scale: scale) {
                self.isActive
            }
        }
        return try? adapter.renderTile(
            pageIndex: pageIndex, cropRectPt: rect, scale: scale, smartDarkInvert: false
        )
    }

    func drawTile(of layer: CALayer, in ctx: CGContext) {
        guard !isShutDown.withLock({ $0 }),
              let tile = TilePlacement(context: ctx)
        else { return }

        guard let image = render(rect: tile.region.pageRect, scale: tile.region.scale) else { return }

        guard !isShutDown.withLock({ $0 }) else { return }
        tile.draw(image, in: ctx)
    }
}
