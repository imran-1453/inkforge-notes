import CoreGraphics
import Foundation
import os
import QuartzCore

/// Tiled page layer whose tiles appear at once instead of fading in.
///
/// `tileSize` counts pixels and `contentsScale` multiplies every level, so with the owner's
/// `contentsScale` set to the display scale the sharpest level holds `8 x` display resolution.
public final class ZeroFadeTiledLayer: CATiledLayer {
    /// 1024 x 1024 px BGRA is exactly 4 MB.
    public static let tileEdgePx = 1_024
    /// Levels above 1x: 2x, 4x and 8x.
    public static let magnifiedLevels = 3
    /// Levels below 1x: 1/2 and 1/4. Without them a zoomed-out page would bake every 1x tile.
    public static let reducedLevels = 2

    public override class func fadeDuration() -> CFTimeInterval { 0 }

    public override init() {
        super.init()
        configure()
    }

    public override init(layer: Any) {
        super.init(layer: layer)
    }

    public required init?(coder: NSCoder) {
        super.init(coder: coder)
        configure()
    }

    private func configure() {
        tileSize = CGSize(width: Self.tileEdgePx, height: Self.tileEdgePx)
        // The total includes the 1x level and the magnified ones; the bias only says how many of
        // them lie above 1x.
        levelsOfDetail = Self.magnifiedLevels + 1 + Self.reducedLevels
        levelsOfDetailBias = Self.magnifiedLevels
    }
}

/// Draws the tiles of one ink plane.
///
/// Ownership: the page view owns both the layer and this drawer. `CALayer.delegate` is weak, so a
/// layer that outlives the view finds no delegate instead of a dead one. A tile that already runs
/// keeps the drawer, and through it the source and the renderer, alive until it returns. The
/// drawer never refers to the view and holds the layer only weakly, so there is no cycle.
public final class TiledInkDrawer: NSObject, Sendable {
    public typealias IdleAction = @MainActor @Sendable () -> Void

    private struct State: Sendable {
        var generation: UInt64 = 0
        var isShutDown = false
        var inFlight = 0
        var idleCheckScheduled = false
        var onIdle: IdleAction?
    }

    private struct WeakLayer: @unchecked Sendable {
        weak var layer: CALayer?
    }

    static let maxAttempts = 3
    static let retryDelay: TimeInterval = 0.5
    /// Core Animation starts the next tile and puts the finished one on screen a moment later.
    static let idleDelay: TimeInterval = 0.05

    private let source: any PageInkSource
    private let plane: InkPlane
    private let renderer: any StrokeRendering
    private let darkPaper: Bool
    private let census: CanvasCensus
    private let state = OSAllocatedUnfairLock(initialState: State())

    public init(
        source: any PageInkSource,
        plane: InkPlane,
        renderer: any StrokeRendering,
        census: CanvasCensus = .shared,
        darkPaper: Bool = false
    ) {
        self.source = source
        self.plane = plane
        self.renderer = renderer
        self.darkPaper = darkPaper
        self.census = census
        super.init()
    }

    /// Runs on the main actor shortly after the last tile in flight finished.
    public var onIdle: IdleAction? {
        get { state.withLock { $0.onIdle } }
        set { state.withLock { $0.onIdle = newValue } }
    }

    /// Call after the strokes changed. Tiles in flight drop their old result and start over with
    /// the new strokes, so none of them ends up empty. Tiles that are already finished need
    /// `setNeedsDisplay` on the layer as well.
    public func invalidate() {
        state.withLock { $0.generation &+= 1 }
    }

    /// Permanent. Tiles in flight stop at their next check and later ones return at once.
    public func shutdown() {
        state.withLock {
            $0.generation &+= 1
            $0.isShutDown = true
            $0.onIdle = nil
        }
    }

    // MARK: - Tiles

    private func drawTile(of layer: CALayer, in context: CGContext) {
        guard let tile = TilePlacement(context: context), begin() else { return }
        defer { finish() }
        if !render(tile, in: context) {
            requestRedisplay(of: tile, in: layer)
        }
    }

    /// Returns `false` when the tile has to be drawn again.
    private func render(_ tile: TilePlacement, in context: CGContext) -> Bool {
        for attempt in 1...Self.maxAttempts {
            guard let generation = activeGeneration() else { return true }
            // On the last attempt outdated ink is better than a hole.
            let mayRestart = attempt < Self.maxAttempts
            let strokes = source.strokes(in: tile.queryRect, plane: plane)
            if mayRestart, activeGeneration() != generation { continue }
            if !strokes.isEmpty {
                var region = tile.region
                region.darkPaper = darkPaper
                guard let image = try? renderer.image(of: strokes, in: region) else { continue }
                if mayRestart, activeGeneration() != generation { continue }
                tile.draw(image, in: context)
            }
            return activeGeneration() == generation
        }
        return false
    }

    private func requestRedisplay(of tile: TilePlacement, in layer: CALayer) {
        let target = WeakLayer(layer: layer)
        let rect = tile.innerRect
        DispatchQueue.main.asyncAfter(deadline: .now() + Self.retryDelay) { [weak self] in
            guard let self, self.activeGeneration() != nil else { return }
            target.layer?.setNeedsDisplay(rect)
        }
    }

    // MARK: - State

    /// `nil` after `shutdown()`.
    private func activeGeneration() -> UInt64? {
        state.withLock { $0.isShutDown ? nil : $0.generation }
    }

    private func begin() -> Bool {
        let started = state.withLock { state -> Bool in
            guard !state.isShutDown else { return false }
            state.inFlight += 1
            return true
        }
        if started {
            census.update { $0.tilesInFlight += 1 }
        }
        return started
    }

    private func finish() {
        census.update { $0.tilesInFlight -= 1 }
        let schedulesCheck = state.withLock { state -> Bool in
            state.inFlight -= 1
            guard state.inFlight == 0, !state.idleCheckScheduled, state.onIdle != nil else {
                return false
            }
            state.idleCheckScheduled = true
            return true
        }
        guard schedulesCheck else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + Self.idleDelay) { [weak self] in
            guard let self else { return }
            MainActor.assumeIsolated { self.reportIdle() }
        }
    }

    @MainActor
    private func reportIdle() {
        // A tile that started in the meantime schedules its own check when it finishes.
        let action = state.withLock { state -> IdleAction? in
            state.idleCheckScheduled = false
            return state.inFlight == 0 ? state.onIdle : nil
        }
        action?()
    }
}

extension TiledInkDrawer: CALayerDelegate {
    /// Core Animation calls this on several background threads at once.
    public nonisolated func draw(_ layer: CALayer, in ctx: CGContext) {
        drawTile(of: layer, in: ctx)
    }

    /// No implicit animations when the page view moves or resizes the layer.
    public nonisolated func action(for layer: CALayer, forKey event: String) -> (any CAAction)? {
        NSNull()
    }
}

/// Where the tile of a drawing context lies, on the page and on the context's pixel grid.
struct TilePlacement {
    let region: RenderRegion
    /// Whole pixels in device space.
    private let pixels: CGRect
    private let pageToDevice: CGAffineTransform

    init?(context: CGContext) {
        let transform = context.ctm
        let clip = context.boundingBoxOfClipPath
        guard transform.a > 0, transform.d != 0, !clip.isEmpty, !clip.isInfinite else { return nil }

        // Rounding outwards covers a partial pixel at the page edge. The tolerance keeps noise in
        // the last digits from adding a row or column.
        let noise: CGFloat = 0.001
        let device = clip.applying(transform)
        let minX = (device.minX + noise).rounded(.down)
        let minY = (device.minY + noise).rounded(.down)
        let maxX = (device.maxX - noise).rounded(.up)
        let maxY = (device.maxY - noise).rounded(.up)
        guard maxX > minX, maxY > minY else { return nil }

        pixels = CGRect(x: minX, y: minY, width: maxX - minX, height: maxY - minY)
        pageToDevice = transform
        // Device y points up, so on a y-down page the top row is the largest device y.
        let top = transform.d < 0 ? maxY : minY
        region = RenderRegion(
            origin: CGPoint(
                x: (minX - transform.tx) / transform.a,
                y: (top - transform.ty) / transform.d
            ),
            scale: transform.a,
            pixelWidth: Int(maxX - minX),
            pixelHeight: Int(maxY - minY)
        )
    }

    /// One pixel larger than the tile, for the soft edge of strokes that end at its border.
    var queryRect: CGRect {
        region.pageRect.insetBy(dx: -1 / region.scale, dy: -1 / region.scale)
    }

    /// Slightly smaller than the tile, so that it touches no neighbour.
    var innerRect: CGRect {
        region.pageRect.insetBy(dx: 0.25 / region.scale, dy: 0.25 / region.scale)
    }

    /// Copies `image` pixel for pixel, with its first row at the top of the region.
    func draw(_ image: CGImage, in context: CGContext) {
        context.saveGState()
        defer { context.restoreGState() }
        context.concatenate(pageToDevice.inverted())
        if pageToDevice.d > 0 {
            context.translateBy(x: 0, y: pixels.minY + pixels.maxY)
            context.scaleBy(x: 1, y: -1)
        }
        context.interpolationQuality = .none
        context.setShouldAntialias(false)
        context.draw(image, in: pixels)
    }
}
