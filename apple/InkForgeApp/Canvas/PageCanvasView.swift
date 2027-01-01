import QuartzCore
import UIKit

/// One page: paper, finished ink in tiles and, only while the user draws or erases, a Metal canvas.
///
/// Its bounds are the page in points. The host places it with `center` and zooms it with a
/// transform or a scroll view.
///
/// Bottom to top: paper, highlighter tiles, ink tiles, zoom bridge, live canvas. The highlighter
/// lies under the ink, so writing keeps its full colour on any paper. Between paper and ink normal
/// blending is enough: on white paper it gives exactly the picture of `multiply`, on black paper
/// that of `screen`, and on tinted paper the difference is a few percent. Core Animation has no
/// supported blend modes on iOS, so paper with dark print (PDF) must keep its print readable
/// itself. While the highlighter draws, the live canvas moves between the two planes.
///
/// A stroke must never show both in a tile and above it, because translucent ink would flash
/// darker. The first pen lift therefore draws all finished ink of the plane into the canvas, which
/// takes the place of that plane's tiles until they are ready again.
public final class PageCanvasView: UIView {
    private struct Viewport: Equatable {
        var visibleRect = CGRect.zero
        var zoom: CGFloat = 0
    }

    /// Opacity of the paper while it hides tiles that lie below it. Core Animation redraws no tiles
    /// of a layer that is hidden, nearly transparent or behind something opaque, and without new
    /// tiles there is nothing to hand over to. The last percent cannot be seen.
    private static let coveringPaperAlpha: CGFloat = 0.99
    /// How long to wait for tiles. Core Animation does not tell when it needs no new ones.
    private static let tileTimeout = Duration.seconds(1)
    /// The canvas survives short pauses, so that writing does not rebuild it for every letter.
    private static let canvasLinger = Duration.seconds(1)

    /// The page that owns the live canvas. There is at most one.
    private static weak var canvasOwner: PageCanvasView?

    /// Below all ink. Paper patterns (T-016) and PDF pages (T-029) go in here as subviews.
    public let paperView = UIView()

    public var paperColor: UIColor = .white {
        didSet { updatePaperColor() }
    }

    /// `false` frees the live canvas and the zoom bridge at once, also in the middle of a stroke.
    public var isVisible = false {
        didSet {
            guard isVisible != oldValue else { return }
            if isVisible {
                showBridgeIfNeeded()
            } else {
                releaseTemporaryPictures()
            }
        }
    }

    private(set) var canvas: LazyMetalCanvasView?
    /// `true` when no change is waiting for its tiles.
    private(set) var isSettled = true
    /// Last resort when no covered tile was redrawn in time: they lie above the paper again, below
    /// the canvas. Translucent ink looks too dark for a moment, but none is ever missing.
    private(set) var tilesShowThrough = false

    var renderer: any StrokeRendering { resources.renderer }
    private let resources: CanvasResources
    private let highlighterTiles = InkPlaneView(plane: .highlighter)
    private let inkTiles = InkPlaneView(plane: .ink)
    private var paperPattern: PaperPatternView?
    private(set) var tone = PaperTone()
    private(set) var paperShapes: [PaperShape] = []
    private let bridgeView = UIView()
    private let bridge: VectorTemporaryLayer
    private var bridgeObservation: NSKeyValueObservation?

    private var source: (any PageInkSource)?
    private var revision: UInt64 = 0
    private var viewport = Viewport()
    /// Where the tiles were ready last.
    private var tiledViewport = Viewport()
    private var canvasViewport = Viewport()
    private var isDrawing = false
    private var isBridging = false
    /// Changes the tiles do not know yet.
    private var pendingRects: [InkPlane: CGRect] = [:]
    /// Planes with a visible change that have not finished a tile since.
    private var awaitedPlanes: Set<InkPlane> = []
    /// Waits for tiles or, when settled, for the end of `canvasLinger`.
    private var timer: Task<Void, Never>?
    private var waitStart: CFTimeInterval = 0

    public init(resources: CanvasResources) {
        self.resources = resources
        bridge = VectorTemporaryLayer(census: resources.census)
        super.init(frame: .zero)
        clipsToBounds = true
        paperView.layer.allowsGroupOpacity = false
        updatePaperColor()
        bridgeView.isUserInteractionEnabled = false
        bridgeView.layer.addSublayer(bridge)
        for view in [paperView, highlighterTiles, inkTiles, bridgeView] {
            addSubview(view)
        }
        // The bridge appears later than it is asked for, and it covers both planes.
        bridgeObservation = bridge.observe(\.isHidden) { [weak self] _, _ in
            guard let self else { return }
            MainActor.assumeIsolated { self.updateTileOrder() }
        }
    }

    public required init?(coder: NSCoder) {
        return nil
    }

    public override func didMoveToWindow() {
        super.didMoveToWindow()
        if window == nil {
            releaseTemporaryPictures()
        } else {
            showBridgeIfNeeded()
        }
    }

    // MARK: - Page

    /// Shows a page from the start. Sets the size of `bounds`.
    public func setInk(_ newSource: any PageInkSource, revision: UInt64, pageSize: CGSize) {
        releaseTemporaryPictures()
        source = newSource
        self.revision = revision
        tiledViewport = Viewport()
        bounds = CGRect(origin: .zero, size: pageSize)
        for view in [paperView, highlighterTiles, inkTiles, bridgeView] {
            view.frame = bounds
        }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        bridge.frame = bounds
        CATransaction.commit()
        for tiles in [highlighterTiles, inkTiles] {
            let plane = tiles.plane
            tiles.showTiles(of: newSource, resources: resources, darkPaper: tone.dark) { [weak self] in
                self?.tilesDidIdle(on: plane)
            }
        }
        showBridgeIfNeeded()
    }

    /// Shows the drawing list of a paper template, made for the size of this page. The first shape is
    /// the background.
    public func setPaper(_ shapes: [PaperShape]) {
        paperShapes = shapes
        paperPattern?.removeFromSuperview()
        paperPattern = nil
        var pattern = shapes[...]
        if case .fillRect(_, _, _, _, let rgba)? = shapes.first {
            paperColor = tone.color(rgba | 255).uiColor
            pattern = shapes.dropFirst()
        } else {
            paperColor = tone.paper.uiColor
        }
        guard !pattern.isEmpty else { return }
        let view = PaperPatternView(shapes: pattern, frame: paperView.bounds, tone: tone)
        paperView.addSubview(view)
        paperPattern = view
    }

    /// Retire old tile delegates and bridge tickets together. A late result from the
    /// previous palette must never cover a newly coloured stroke. Warmth touches paper only.
    func setTone(_ newTone: PaperTone) {
        guard tone != newTone else { return }
        let inkChanges = tone.dark != newTone.dark
        tone = newTone
        setPaper(paperShapes)
        guard inkChanges, let source else { return }
        let tool = canvas?.tool
        let planes = canvas?.planes
        setInk(source, revision: revision, pageSize: bounds.size)
        // Another window can change the shared preference while this pen is down.
        // The next frame supplies the whole live stroke, including its predicted tail.
        if let tool, let planes { _ = begin(tool, planes: planes) }
    }

    /// Reports a change that did not come from the live canvas: undo, sync, stroke eraser. Update
    /// the source first.
    public func inkChanged(in pageRect: CGRect, revision: UInt64) {
        self.revision = revision
        addPendingChange(in: pageRect, planes: InkPlane.allCases)
        if let canvas, canvas.showsBase || canvas.isLoadingBase {
            coverTiles(with: canvas)
        } else {
            redrawPendingTiles()
        }
        if isBridging {
            showBridge()
        }
    }

    /// - Parameters:
    ///   - visibleRect: visible part in page points; may reach beyond the page.
    ///   - zoom: screen points per page point.
    public func setViewport(visibleRect: CGRect, zoom: CGFloat) {
        let visible = visibleRect.intersection(CGRect(origin: .zero, size: bounds.size))
        let newViewport = Viewport(visibleRect: visible.isNull ? .zero : visible, zoom: zoom)
        guard newViewport != viewport else { return }
        viewport = newViewport
        // A stroke keeps its canvas. One that waits for tiles goes away when they are ready.
        guard isVisible, !isDrawing else { return }
        if canvas != nil {
            guard isSettled else { return }
            closeCanvas()
        }
        showBridgeIfNeeded()
    }

    /// Lets go of the page. Call it when the view goes back to a reuse pool.
    public func prepareForReuse() {
        isVisible = false
        releaseTemporaryPictures()
        highlighterTiles.removeTiles()
        inkTiles.removeTiles()
        source = nil
        pendingRects = [:]
        viewport = Viewport()
    }

    // MARK: - Live drawing

    /// Starts a stroke and makes the canvas if there is none. Returns `false` when the stroke
    /// cannot be shown live; recording it still works and `finishStroke` shows it.
    @discardableResult
    public func beginStroke(role: InkStrokeRole) -> Bool {
        begin(.stroke(role), planes: [role == .highlighter ? .highlighter : .ink])
    }

    /// Starts an eraser that removes parts of strokes. Its frames are opaque geometry of the
    /// erased area. An eraser of whole strokes needs no preview: use `inkChanged` instead.
    @discardableResult
    public func beginErasing(highlighterOnly: Bool = false) -> Bool {
        begin(.eraser, planes: highlighterOnly ? [.highlighter] : [.highlighter, .ink])
    }

    /// Draws one frame of the live stroke or eraser, always from its start. Makes no buffer, texture
    /// or array; Metal and `FrameSynchronizer` allocate a few small objects per command buffer.
    ///
    /// Call `CanvasResources.frames.acquireSlot()` first, before writing to `ink.buffer`. This
    /// method takes over that permit in every case.
    ///
    /// - Parameters:
    ///   - slot: handed to `onComplete`, for the buffer ring of the caller.
    ///   - onComplete: runs on a Metal thread. Keep one closure instead of making one per frame.
    /// - Returns: `false` when the frame was skipped. That is normal for a few milliseconds while
    ///   the canvas collects the finished ink; draw again on the next tick.
    @discardableResult
    public func drawFrame(
        _ ink: LiveInk,
        predicted: LiveInk? = nil,
        slot: Int = 0,
        onComplete: @escaping @Sendable (Int, CFTimeInterval) -> Void = { _, _ in }
    ) -> Bool {
        guard let canvas else {
            resources.frames.abandonSlot()
            return false
        }
        return canvas.drawFrame(ink, predicted: predicted, slot: slot, onComplete: onComplete)
    }

    /// Ends the stroke. Add `stroke` to the source first.
    public func finishStroke(_ stroke: StrokeGeometry, revision: UInt64) {
        self.revision = revision
        isDrawing = false
        addPendingChange(in: stroke.bounds, planes: InkPlane.allCases.filter {
            $0.contains(stroke.role)
        })
        if let canvas, !canvas.finishStroke(stroke) {
            coverTiles(with: canvas)
        } else {
            redrawPendingTiles()
        }
    }

    /// Ends the eraser. Update the source first; `pageRect` holds every changed point. The preview
    /// stays until the new ink is ready.
    public func finishErasing(changed pageRect: CGRect, revision: UInt64) {
        self.revision = revision
        isDrawing = false
        addPendingChange(in: pageRect, planes: canvas?.planes ?? InkPlane.allCases)
        if let canvas {
            canvas.finishErasing()
            coverTiles(with: canvas)
        } else {
            redrawPendingTiles()
        }
    }

    /// Ends a stroke or eraser that changed nothing.
    public func cancelLiveDrawing() {
        guard isDrawing else { return }
        isDrawing = false
        canvas?.cancel()
        // Otherwise `settle()` decides.
        guard isSettled else { return }
        if canvasViewport == viewport {
            closeCanvasLater()
        } else {
            closeCanvas()
        }
    }

    private func begin(_ tool: LazyMetalCanvasView.Tool, planes: [InkPlane]) -> Bool {
        guard isVisible, window != nil, source != nil, !viewport.visibleRect.isEmpty else {
            return false
        }
        // Nobody changes the tool or the zoom before the tiles of the last stroke are ready.
        if let canvas, canvas.planes != planes || canvasViewport != viewport {
            closeCanvas()
        }
        guard let canvas = canvas ?? openCanvas(for: planes) else { return false }
        guard canvas.begin(tool) else {
            closeCanvas()
            return false
        }
        isDrawing = true
        if isSettled {
            timer?.cancel()
        }
        if tool == .eraser, !canvas.showsBase, !canvas.isLoadingBase {
            coverTiles(with: canvas)
        }
        return true
    }

    private func openCanvas(for planes: [InkPlane]) -> LazyMetalCanvasView? {
        guard var region = LazyMetalCanvasView.region(
            covering: viewport.visibleRect, scale: viewport.zoom * displayScale,
            resources: resources
        ) else { return nil }
        region.darkPaper = tone.dark
        if let owner = Self.canvasOwner, owner !== self {
            owner.closeCanvas()
        }
        Self.canvasOwner = self
        let canvas = LazyMetalCanvasView(region: region, planes: planes, resources: resources)
        if planes == [.highlighter] {
            insertSubview(canvas, aboveSubview: highlighterTiles)
        } else {
            addSubview(canvas)
        }
        self.canvas = canvas
        canvasViewport = viewport
        return canvas
    }

    private func closeCanvas() {
        isDrawing = false
        canvas?.releaseGPUResources()
        canvas = nil
        tilesShowThrough = false
        updateTileOrder()
        if !pendingRects.isEmpty {
            redrawPendingTiles()
        }
    }

    private func closeCanvasLater() {
        startTimer(Self.canvasLinger) { view in
            // Core Animation can ask for a tile late, after everything looked settled.
            if view.resources.census.snapshot.tilesInFlight > 0 {
                view.waitForTiles()
            } else {
                view.closeCanvas()
            }
        }
    }

    private func releaseTemporaryPictures() {
        closeCanvas()
        timer?.cancel()
        isSettled = true
        isBridging = false
        awaitedPlanes = []
        bridge.clear()
    }

    // MARK: - Tiles

    private func tiles(of plane: InkPlane) -> InkPlaneView {
        plane == .ink ? inkTiles : highlighterTiles
    }

    private func addPendingChange(in pageRect: CGRect, planes: [InkPlane]) {
        // Soft edges reach up to a pixel beyond the bounds of a stroke.
        let rect = pageRect.insetBy(dx: -2, dy: -2)
        for plane in planes {
            pendingRects[plane] = pendingRects[plane]?.union(rect) ?? rect
        }
    }

    /// Redraws the changed tiles only after the canvas has taken their place.
    private func coverTiles(with canvas: LazyMetalCanvasView) {
        guard let source else { return }
        isSettled = false
        timer?.cancel()
        canvas.loadBase(from: source) { [weak self] isShown in
            guard let self else { return }
            if isShown {
                self.isBridging = false
                self.bridge.clear()
            }
            self.updateTileOrder()
            self.redrawPendingTiles()
        }
    }

    private func redrawPendingTiles() {
        for (plane, rect) in pendingRects {
            tiles(of: plane).redraw(in: rect)
            if rect.intersects(viewport.visibleRect) {
                awaitedPlanes.insert(plane)
            }
        }
        pendingRects = [:]
        waitForTiles()
    }

    private func waitForTiles() {
        isSettled = false
        waitStart = CACurrentMediaTime()
        startTimer(Self.tileTimeout) { view in
            if view.resources.census.snapshot.tilesInFlight > 0 {
                view.waitForTiles()
            } else if !view.awaitedPlanes.isEmpty, view.canvas?.showsBase == true,
                      !view.tilesShowThrough {
                view.tilesShowThrough = true
                view.updateTileOrder()
                view.waitForTiles()
            } else {
                view.settle()
            }
        }
    }

    private func tilesDidIdle(on plane: InkPlane) {
        // Any earlier report is about tiles from before the change.
        guard !isSettled, CACurrentMediaTime() - waitStart >= TiledInkDrawer.idleDelay else {
            return
        }
        awaitedPlanes.remove(plane)
        guard awaitedPlanes.isEmpty, pendingRects.isEmpty, canvas?.isLoadingBase != true,
              resources.census.snapshot.tilesInFlight == 0
        else { return }
        settle()
    }

    private func settle() {
        timer?.cancel()
        isSettled = true
        isBridging = false
        awaitedPlanes = []
        let closesNow = tilesShowThrough
        tilesShowThrough = false
        bridge.clear()
        updateTileOrder()
        tiledViewport = viewport
        guard let canvas, !isDrawing else { return }
        if canvas.showsBase, canvasViewport == viewport, !closesNow {
            closeCanvasLater()
        } else {
            closeCanvas()
        }
    }

    /// Puts tiles below the paper while the bridge or the canvas shows their ink.
    private func updateTileOrder() {
        var covered: [InkPlane] = []
        if !bridge.isHidden {
            covered = InkPlane.allCases
        } else if let canvas, canvas.showsBase, !tilesShowThrough {
            covered = canvas.planes
        }
        UIView.performWithoutAnimation {
            for tiles in [highlighterTiles, inkTiles] {
                // Unlike a new position among the subviews this keeps the layer tree unchanged.
                tiles.layer.zPosition = covered.contains(tiles.plane) ? -1 : 0
            }
            paperView.alpha = covered.isEmpty ? 1 : Self.coveringPaperAlpha
        }
    }

    // MARK: - Zoom bridge

    /// Slow scrolling adds few tiles at a time and needs no bridge.
    private func showBridgeIfNeeded() {
        let tiled = tiledViewport.visibleRect
        let nearby = tiled.insetBy(dx: -tiled.width / 4, dy: -tiled.height / 4)
        let sameZoom = abs(viewport.zoom - tiledViewport.zoom) < 0.05 * viewport.zoom
        if !isBridging, sameZoom, nearby.contains(viewport.visibleRect) { return }
        showBridge()
    }

    private func showBridge() {
        guard isVisible, window != nil, let source, !viewport.visibleRect.isEmpty else { return }
        isBridging = true
        bridge.schedule(
            visibleRect: viewport.visibleRect, pageBounds: bounds,
            scale: viewport.zoom * displayScale, revision: revision, source: source,
            renderer: resources.renderer, budget: resources.budget, darkPaper: tone.dark
        )
        waitForTiles()
    }

    // MARK: - Helpers

    private func updatePaperColor() {
        paperView.backgroundColor = paperColor
        // Seen through the paper while that covers tiles.
        backgroundColor = paperColor
    }

    private var displayScale: CGFloat {
        window?.screen.scale ?? max(traitCollection.displayScale, 1)
    }

    /// Replaces the running timer.
    private func startTimer(
        _ delay: Duration, _ action: @escaping @MainActor (PageCanvasView) -> Void
    ) {
        timer?.cancel()
        timer = Task { [weak self] in
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled, let self else { return }
            action(self)
        }
    }
}

/// The tiles of one ink plane.
private final class InkPlaneView: UIView {
    let plane: InkPlane
    private var drawer: TiledInkDrawer?
    private var tiles: ZeroFadeTiledLayer?

    init(plane: InkPlane) {
        self.plane = plane
        super.init(frame: .zero)
        isUserInteractionEnabled = false
    }

    required init?(coder: NSCoder) {
        return nil
    }

    deinit {
        // Stops tiles in flight before the layer goes away.
        drawer?.shutdown()
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        updateScale()
    }

    func showTiles(
        of source: any PageInkSource,
        resources: CanvasResources,
        darkPaper: Bool,
        onIdle: @escaping @MainActor @Sendable () -> Void
    ) {
        removeTiles()
        let newDrawer = TiledInkDrawer(
            source: source, plane: plane, renderer: resources.renderer, census: resources.census, darkPaper: darkPaper
        )
        newDrawer.onIdle = onIdle
        let newTiles = ZeroFadeTiledLayer()
        newTiles.delegate = newDrawer
        newTiles.isOpaque = false
        newTiles.frame = bounds
        drawer = newDrawer
        tiles = newTiles
        updateScale()
        layer.addSublayer(newTiles)
        newTiles.setNeedsDisplay()
    }

    func removeTiles() {
        drawer?.shutdown()
        drawer = nil
        tiles?.delegate = nil
        tiles?.removeFromSuperlayer()
        tiles = nil
    }

    func redraw(in pageRect: CGRect) {
        drawer?.invalidate()
        tiles?.setNeedsDisplay(pageRect)
    }

    private func updateScale() {
        guard let scale = window?.screen.scale, let tiles, tiles.contentsScale != scale else {
            return
        }
        tiles.contentsScale = scale
        tiles.setNeedsDisplay()
    }
}
