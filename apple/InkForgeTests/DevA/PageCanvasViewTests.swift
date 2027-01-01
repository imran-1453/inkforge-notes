import InkCoreFFI
import Metal
import os
import simd
import UIKit
import XCTest
@testable import InkForgeApp

@MainActor
final class PageCanvasViewTests: XCTestCase {
    // MARK: - 1. Memory

    func testScrollingThroughPagesNeverMakesAMetalCanvas() async throws {
        let stage = try await Stage()
        for index in 0..<50 {
            let ink = try stage.line(id: index, from: [20, 20], to: [380, 280])
            stage.show(PageInk([ink]), isDark: false)
            XCTAssertEqual(stage.census.snapshot.liveMetalCanvases, 0)
            try await Task.sleep(for: .milliseconds(10))
            stage.page.prepareForReuse()
            XCTAssertEqual(stage.census.snapshot.bitmapBytes, 0, "page \(index)")
        }
        let isQuiet = await eventually { stage.census.snapshot == CanvasCensus.Snapshot() }
        XCTAssertTrue(isQuiet, "\(stage.census.snapshot)")
    }

    func testScrollingAwayFreesTheCanvas() async throws {
        let stage = try await Stage()
        let source = PageInk([])
        stage.show(source, isDark: false)
        let ink = try stage.line(id: 1, role: .highlighter, from: [20, 150], to: [380, 150])

        XCTAssertTrue(stage.page.beginStroke(role: .highlighter))
        XCTAssertTrue(try stage.drawFrame(ink))
        let region = try XCTUnwrap(stage.page.canvas).region
        XCTAssertEqual(stage.census.snapshot.liveMetalCanvases, 1)
        // Three drawables and the scratch texture.
        XCTAssertEqual(stage.census.snapshot.bitmapBytes, 4 * region.byteCount)

        stage.finish(ink, in: source)
        // The base replaces the scratch texture.
        XCTAssertEqual(stage.census.snapshot.bitmapBytes, 4 * region.byteCount)

        stage.page.isVisible = false
        XCTAssertNil(stage.page.canvas)
        XCTAssertEqual(stage.census.snapshot.liveMetalCanvases, 0)
        XCTAssertEqual(stage.census.snapshot.bitmapBytes, 0)
        XCTAssertFalse(stage.page.beginStroke(role: .ink), "an invisible page must not draw")
    }

    func testRepeatedStrokesAndCancelsDoNotLeak() async throws {
        let stage = try await Stage()
        let source = PageInk([])
        stage.show(source, isDark: false)
        let roles: [InkStrokeRole] = [.ink, .isolated, .highlighter]
        for index in 0..<24 {
            let y = Float(20 + index * 10)
            let role = roles[index % 3]
            let ink = try stage.line(id: index, role: role, from: [20, y], to: [380, y])
            XCTAssertTrue(stage.page.beginStroke(role: role))
            _ = try stage.drawFrame(ink)
            XCTAssertEqual(stage.census.snapshot.liveMetalCanvases, 1)
            if index % 4 == 3 {
                stage.page.cancelLiveDrawing()
            } else {
                stage.finish(ink, in: source)
            }
            try await Task.sleep(for: .milliseconds(5))
        }
        let isIdle = await eventually {
            stage.page.canvas == nil && stage.census.snapshot.tilesInFlight == 0
        }
        XCTAssertTrue(isIdle, "an idle page must not own a Metal canvas")
        XCTAssertEqual(stage.census.snapshot.liveMetalCanvases, 0)
        XCTAssertEqual(stage.census.snapshot.bitmapBytes, 0)
        XCTAssertEqual(stage.page.subviews.map(\.alpha), [1, 1, 1, 1])
        XCTAssertEqual(
            stage.page.subviews.map(\.layer.zPosition), [0, 0, 0, 0], "tiles must be visible again"
        )
    }

    func testOnlyOnePageOwnsACanvas() async throws {
        let stage = try await Stage()
        stage.show(PageInk([]), isDark: false)
        let second = PageCanvasView(resources: stage.resources)
        stage.host.addSubview(second)
        second.setInk(PageInk([]), revision: 1, pageSize: Stage.pageSize)
        second.isVisible = true
        second.setViewport(visibleRect: second.bounds, zoom: 1)

        XCTAssertTrue(stage.page.beginStroke(role: .ink))
        stage.page.cancelLiveDrawing()
        XCTAssertTrue(second.beginStroke(role: .ink))
        XCTAssertNil(stage.page.canvas)
        XCTAssertEqual(stage.census.snapshot.liveMetalCanvases, 1)
        second.isVisible = false
        XCTAssertEqual(stage.census.snapshot.liveMetalCanvases, 0)
    }

    func testReuseAndDeinitDuringAStrokeAreSafe() async throws {
        let stage = try await Stage()
        let ink = try stage.line(id: 1, role: .isolated, from: [20, 20], to: [380, 280])
        for _ in 0..<10 {
            stage.show(PageInk([ink]), isDark: false)
            XCTAssertTrue(stage.page.beginStroke(role: .isolated))
            _ = try stage.drawFrame(ink)
            stage.page.prepareForReuse()
            XCTAssertEqual(stage.census.snapshot.liveMetalCanvases, 0)
            XCTAssertEqual(stage.census.snapshot.bitmapBytes, 0)
            XCTAssertFalse(try stage.drawFrame(ink), "a frame after reuse must be dropped")
        }

        for finishes in [true, false] {
            let source = PageInk([ink])
            stage.show(source, isDark: false)
            XCTAssertTrue(stage.page.beginStroke(role: .isolated))
            _ = try stage.drawFrame(ink)
            if finishes {
                stage.finish(ink, in: source)
            }
            weak var oldPage = stage.page
            stage.replacePage()
            let isGone = await eventually { oldPage == nil }
            XCTAssertTrue(isGone, "the page view leaked")
        }
        let isQuiet = await eventually {
            stage.census.snapshot.tilesInFlight == 0 && stage.census.snapshot.bitmapBytes == 0
        }
        XCTAssertTrue(isQuiet, "\(stage.census.snapshot)")
        XCTAssertEqual(stage.census.snapshot.liveMetalCanvases, 0)
    }

    // MARK: - 2. Handover to the tiles

    func testLivePictureStaysUntilTheTilesAreReady() async throws {
        let stage = try await Stage()
        let source = PageInk([])
        stage.show(source, isDark: false)
        let first = try stage.line(id: 1, role: .highlighter, from: [20, 100], to: [380, 100])
        XCTAssertTrue(stage.page.beginStroke(role: .highlighter))
        XCTAssertTrue(try stage.drawFrame(first))
        stage.finish(first, in: source)
        let hasBase = await eventually { stage.page.canvas?.showsBase == true }
        XCTAssertTrue(hasBase, "the finished ink never reached the canvas")

        let second = try stage.line(id: 2, role: .highlighter, from: [20, 200], to: [380, 200])
        XCTAssertTrue(stage.page.beginStroke(role: .highlighter))
        XCTAssertTrue(try stage.drawFrame(second))
        source.holdQueries()
        stage.finish(second, in: source)
        // Core Animation must ask for tiles while the canvas covers them, not after it has gone.
        let isDrawingTiles = await eventually { stage.census.snapshot.tilesInFlight > 0 }
        XCTAssertTrue(isDrawingTiles, "no tile was asked for")
        XCTAssertNotNil(stage.page.canvas, "tiles were asked for only after the canvas had gone")
        XCTAssertFalse(stage.page.tilesShowThrough, "covered tiles are not redrawn")

        // Longer than the timeout and the linger time together.
        try await Task.sleep(for: .milliseconds(2_500))
        XCTAssertEqual(stage.census.snapshot.liveMetalCanvases, 1)
        XCTAssertEqual(stage.page.canvas?.showsBase, true)

        source.releaseQueries()
        let isGone = await eventually { stage.page.canvas == nil }
        XCTAssertTrue(isGone)
        XCTAssertEqual(stage.census.snapshot.bitmapBytes, 0)
    }

    /// Core Animation may ask for a tile when the page already looks settled.
    func testCanvasWaitsForALateTile() async throws {
        let stage = try await Stage()
        let source = PageInk([])
        stage.show(source, isDark: false)
        // On a busy machine the tiles miss their timeout, and then the canvas goes away at once.
        var isLingering = false
        for id in 1...3 where !isLingering {
            let ink = try stage.line(
                id: id, role: .highlighter, from: [20, 100], to: [380, 100]
            )
            XCTAssertTrue(stage.page.beginStroke(role: .highlighter))
            XCTAssertTrue(try stage.drawFrame(ink))
            stage.finish(ink, in: source)
            _ = await eventually { stage.page.isSettled || stage.page.canvas == nil }
            isLingering = stage.page.isSettled && stage.page.canvas?.showsBase == true
        }
        XCTAssertTrue(isLingering)

        source.holdQueries()
        stage.redrawAllTiles()
        let isDrawingTiles = await eventually { stage.census.snapshot.tilesInFlight > 0 }
        XCTAssertTrue(isDrawingTiles, "no tile was asked for")
        XCTAssertNotNil(stage.page.canvas)
        try await Task.sleep(for: .milliseconds(2_500))
        XCTAssertEqual(stage.page.canvas?.showsBase, true, "removed while a tile was being drawn")

        source.releaseQueries()
        let isGone = await eventually { stage.page.canvas == nil }
        XCTAssertTrue(isGone)
    }

    func testEraserWaitsForTheVisibleInk() async throws {
        let stage = try await Stage()
        let ink = try stage.line(id: 1, from: [20, 150], to: [380, 150])
        let source = PageInk([ink])
        stage.show(source, isDark: false)
        await stage.settle()

        let area = try stage.line(id: 2, width: 40, from: [200, 100], to: [200, 200])
        XCTAssertTrue(stage.page.beginErasing())
        XCTAssertFalse(try stage.drawFrame(area), "there is nothing to erase from yet")
        let isReady = await eventually { stage.page.canvas?.showsBase == true }
        XCTAssertTrue(isReady)
        XCTAssertTrue(try stage.drawFrame(area))
        stage.attachSnapshot("eraser-preview")

        stage.page.cancelLiveDrawing()
        let isGone = await eventually { stage.page.canvas == nil }
        XCTAssertTrue(isGone)
        XCTAssertEqual(stage.census.snapshot.bitmapBytes, 0)
    }

    // MARK: - 3. Picture

    func testPageLooksRightOnLightAndDarkPaper() async throws {
        let stage = try await Stage()
        for isDark in [false, true] {
            let paper = isDark ? "dark" : "light"
            let pen: UInt32 = 0xFF00_0000
            var strokes = [
                try stage.line(id: 1, width: 12, rgba: pen, from: [40, 60], to: [360, 60]),
                try stage.line(id: 2, width: 12, rgba: 0xFFC8_3C1E, from: [40, 100], to: [360, 100]),
                try stage.pencil(id: 3, rgba: pen, from: [40, 230], to: [360, 260])
            ]
            // Drawn after the pens, and still below them. Premultiplied yellow at 40 %.
            strokes.append(try stage.line(
                id: 4, role: .highlighter, width: 60, rgba: 0x6600_5966, from: [200, 20], to: [200, 160]
            ))
            stage.show(PageInk(strokes), isDark: isDark)

            for zoom in [1, 4] as [CGFloat] {
                stage.zoom(to: zoom, around: CGPoint(x: 200, y: 60))
                await stage.settle()
                let picture = try stage.snapshot()
                stage.attach(picture.image, name: "page-\(paper)-zoom-\(Int(zoom))")

                let crossing = picture.color(at: stage.windowPoint(CGPoint(x: 200, y: 60)))
                let penAlone = picture.color(at: stage.windowPoint(CGPoint(x: 160, y: 60)))
                let marked = picture.color(at: stage.windowPoint(CGPoint(x: 200, y: 80)))
                let plain = picture.color(at: stage.windowPoint(CGPoint(x: 160, y: 80)))
                let penColor: SIMD3<Float> = isDark ? SIMD3(234, 236, 239) / 255 : .zero
                let paperColor: SIMD3<Float> = isDark ? SIMD3(20, 22, 26) / 255 : SIMD3(repeating: 1)
                let markedColor: SIMD3<Float> = isDark ? [0.45, 0.40, 0.06] : [1, 0.95, 0.6]
                assertClose(crossing, penColor, "pen below highlighter, \(paper), zoom \(zoom)")
                assertClose(penAlone, penColor, "pen, \(paper), zoom \(zoom)")
                assertClose(marked, markedColor, "highlighter, \(paper), zoom \(zoom)")
                assertClose(plain, paperColor, "paper, \(paper), zoom \(zoom)")
            }
            stage.zoom(to: 1, around: CGPoint(x: 200, y: 150))
        }
    }

    func testDarkStrokeMatchesLiveBaseAndRedrawnTiles() async throws {
        let stage = try await Stage()
        let source = PageInk([])
        stage.show(source, isDark: false)
        stage.page.setTone(PaperTone(dark: true))
        await stage.settle()
        let line = try stage.line(id: 1, width: 16, rgba: 0xFF00_00FF, from: [40, 150], to: [360, 150])
        let point = stage.windowPoint(CGPoint(x: 200, y: 150))
        func redPixel() -> SIMD3<Float>? {
            guard let color = try? stage.snapshot().color(at: point), color.x > color.y + 0.3 else { return nil }
            return color
        }
        XCTAssertTrue(stage.page.beginStroke(role: .ink))
        XCTAssertTrue(try stage.drawFrame(line))
        let visible = await eventually { redPixel() != nil }
        XCTAssertTrue(visible)
        let live = try XCTUnwrap(redPixel())
        stage.finish(line, in: source)
        let loaded = await eventually { stage.page.canvas?.showsBase == true }
        XCTAssertTrue(loaded)
        assertClose(try XCTUnwrap(redPixel()), live, "lift", within: 0.015)
        let tiled = await eventually { stage.page.canvas == nil && redPixel() != nil }
        XCTAssertTrue(tiled)
        assertClose(try XCTUnwrap(redPixel()), live, "tiles", within: 0.015)
        stage.page.setTone(PaperTone(warmth: 1))
        let original = await eventually { (redPixel()?.x ?? 0) > 0.97 }
        XCTAssertTrue(original)
        let paper = try stage.snapshot().color(at: stage.windowPoint(CGPoint(x: 200, y: 100)))
        assertClose(paper, SIMD3(255, 254, 234) / 255, "cream", within: 0.02)
    }

    /// The highlighter must look the same while drawing, after the pen lift and in the tiles.
    func testHighlighterKeepsItsColourFromPenToTiles() async throws {
        let stage = try await Stage()
        let pen = try stage.line(id: 1, width: 12, from: [40, 150], to: [360, 150])
        let source = PageInk([pen])
        stage.show(source, isDark: false)
        await stage.settle()

        func check(_ name: String) throws {
            let picture = try stage.snapshot()
            stage.attach(picture.image, name: name)
            let marked = picture.color(at: stage.windowPoint(CGPoint(x: 200, y: 90)))
            let crossing = picture.color(at: stage.windowPoint(CGPoint(x: 200, y: 150)))
            assertClose(marked, [1, 0.95, 0.6], "highlighter, \(name)", within: 0.06)
            assertClose(crossing, [0, 0, 0], "pen, \(name)", within: 0.06)
        }

        let marker = try stage.line(
            id: 2, role: .highlighter, width: 60, rgba: 0x6600_5966, from: [200, 40], to: [200, 260]
        )
        XCTAssertTrue(stage.page.beginStroke(role: .highlighter))
        XCTAssertTrue(try stage.drawFrame(marker))
        try await Task.sleep(for: .milliseconds(100))
        try check("highlighter-1-live")

        stage.finish(marker, in: source)
        let hasBase = await eventually { stage.page.canvas?.showsBase == true }
        XCTAssertTrue(hasBase)
        try check("highlighter-2-pen-lifted")

        // Without a pause: the tiles must be there when the canvas goes.
        let isGone = await eventually { stage.page.canvas == nil }
        XCTAssertTrue(isGone)
        try check("highlighter-3-tiles")
        try await Task.sleep(for: .seconds(1))
        try check("highlighter-4-one-second-later")
    }

    private func assertClose(
        _ color: SIMD3<Float>, _ expected: SIMD3<Float>, _ name: String,
        within tolerance: Float = 0.08,
        file: StaticString = #filePath, line: UInt = #line
    ) {
        let difference = simd_reduce_max(simd_abs(color - expected))
        XCTAssertLessThan(difference, tolerance, "\(name): \(color)", file: file, line: line)
    }
}

// MARK: - Helpers

/// Waits up to ten seconds.
@MainActor
private func eventually(_ condition: () -> Bool) async -> Bool {
    let end = ContinuousClock.now + .seconds(10)
    while ContinuousClock.now < end {
        if condition() { return true }
        try? await Task.sleep(for: .milliseconds(10))
    }
    return condition()
}

private final class PageInk: PageInkSource {
    private let strokes: OSAllocatedUnfairLock<[StrokeGeometry]>
    private let isHeld = OSAllocatedUnfairLock(initialState: false)

    init(_ strokes: [StrokeGeometry]) {
        self.strokes = OSAllocatedUnfairLock(initialState: strokes)
    }

    func append(_ stroke: StrokeGeometry) {
        strokes.withLock { $0.append(stroke) }
    }

    /// Lets every query wait, at most ten seconds.
    func holdQueries() {
        isHeld.withLock { $0 = true }
    }

    func releaseQueries() {
        isHeld.withLock { $0 = false }
    }

    func strokes(in pageRect: CGRect, plane: InkPlane) -> [StrokeGeometry] {
        let end = Date(timeIntervalSinceNow: 10)
        while isHeld.withLock({ $0 }), Date() < end {
            Thread.sleep(forTimeInterval: 0.005)
        }
        return strokes.withLock { $0 }.filter {
            plane.contains($0.role) && $0.bounds.intersects(pageRect)
        }
    }
}

/// A window with one page in its middle.
@MainActor
private final class Stage {
    static let pageSize = CGSize(width: 400, height: 300)

    let census = CanvasCensus()
    let resources: CanvasResources
    private(set) var page: PageCanvasView
    var host: UIView { controller.view }

    private let window: UIWindow
    private let controller = UIViewController()
    private var revision: UInt64 = 0

    init() async throws {
        guard let device = MTLCreateSystemDefaultDevice() else {
            throw XCTSkip("No Metal GPU device available on host")
        }
        _ = await eventually { Stage.windowScene != nil }
        guard let scene = Stage.windowScene else {
            throw XCTSkip("No window scene in the test host")
        }
        let context = try MetalDeviceContext(
            device: device, shaderBundle: Bundle(for: MetalDeviceContext.self)
        )
        let tips = try BrushTipAtlas(device: device)
        resources = try CanvasResources(
            context: context, renderer: StrokeRenderer(context: context, tips: tips), tips: tips,
            frames: FrameSynchronizer(), census: census
        )
        page = PageCanvasView(resources: resources)
        window = UIWindow(windowScene: scene)
        window.rootViewController = controller
        window.isHidden = false
        controller.view.backgroundColor = .gray
        controller.view.addSubview(page)
    }

    private static var windowScene: UIWindowScene? {
        UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
    }

    // MARK: Page

    func show(_ source: PageInk, isDark: Bool) {
        revision += 1
        page.setTone(PaperTone(dark: isDark))
        page.setInk(source, revision: revision, pageSize: Self.pageSize)
        page.isVisible = true
        zoom(to: 1, around: CGPoint(x: Self.pageSize.width / 2, y: Self.pageSize.height / 2))
    }

    func replacePage() {
        page.removeFromSuperview()
        page = PageCanvasView(resources: resources)
        controller.view.addSubview(page)
    }

    /// Puts `point` of the page in the middle of the window.
    func zoom(to zoom: CGFloat, around point: CGPoint) {
        page.transform = CGAffineTransform(scaleX: zoom, y: zoom)
        page.center = CGPoint(
            x: window.bounds.midX + (Self.pageSize.width / 2 - point.x) * zoom,
            y: window.bounds.midY + (Self.pageSize.height / 2 - point.y) * zoom
        )
        page.setViewport(visibleRect: page.convert(window.bounds, from: window), zoom: zoom)
    }

    func windowPoint(_ point: CGPoint) -> CGPoint {
        page.convert(point, to: window)
    }

    /// Waits until the tiles are ready and on screen.
    func settle() async {
        _ = await eventually { page.isSettled }
        try? await Task.sleep(for: .milliseconds(200))
    }

    /// Marks the tiles as outdated without telling the page view.
    func redrawAllTiles() {
        func visit(_ layer: CALayer) {
            if layer is ZeroFadeTiledLayer {
                layer.setNeedsDisplay()
            }
            for sublayer in layer.sublayers ?? [] {
                visit(sublayer)
            }
        }
        visit(page.layer)
    }

    func drawFrame(_ stroke: StrokeGeometry) throws -> Bool {
        // One try waits 16 ms, which a busy simulator can exceed.
        guard (0..<20).contains(where: { _ in resources.frames.acquireSlot() }) else {
            XCTFail("no free frame")
            return false
        }
        return page.drawFrame(LiveInk(content: stroke.content, buffer: stroke.buffer))
    }

    func finish(_ stroke: StrokeGeometry, in source: PageInk) {
        revision += 1
        source.append(stroke)
        page.finishStroke(stroke, revision: revision)
    }

    // MARK: Strokes

    func line(
        id: Int, role: InkStrokeRole = .ink, width: Float = 6, rgba: UInt32 = 0xFF00_0000,
        from start: SIMD2<Float>, to end: SIMD2<Float>
    ) throws -> StrokeGeometry {
        let direction = simd_normalize(end - start)
        let normal = SIMD2<Float>(-direction.y, direction.x) * (width / 2)
        func vertex(_ point: SIMD2<Float>, _ edge: Float) -> InkRibbonVertex {
            InkRibbonVertex(
                pos: (point.x, point.y), rgba_packed: rgba, edge_dist: edge, arc_length: 0, flags: 0
            )
        }
        let corners = [
            vertex(start + normal, 1), vertex(start - normal, -1),
            vertex(end + normal, 1), vertex(end - normal, -1)
        ]
        let vertices = [0, 1, 2, 2, 1, 3].map { corners[$0] }
        return StrokeGeometry(
            id: StrokeID(lo: UInt64(id), hi: 0), role: role,
            content: .ribbon(vertexCount: vertices.count), buffer: try buffer(vertices),
            bounds: bounds(start, end, margin: width / 2)
        )
    }

    func pencil(
        id: Int, rgba: UInt32, from start: SIMD2<Float>, to end: SIMD2<Float>
    ) throws -> StrokeGeometry {
        let radius: Float = 5
        let count = Int(simd_distance(start, end) / 1.5)
        let stamps = (0..<count).map { index -> StampInstance in
            let center = start + (end - start) * (Float(index) / Float(count))
            return StampInstance(
                center: (center.x, center.y), size: (radius, radius),
                rotation_rad: Float(index) * 2.4, opacity: 0.5, rgba_packed: rgba,
                texture_slot_and_seed: UInt32(BrushTip.pencil.rawValue)
            )
        }
        return StrokeGeometry(
            id: StrokeID(lo: UInt64(id), hi: 0), role: .ink,
            content: .stamps(
                count: count, largestRadii: SIMD2(radius, radius), atlasID: BrushTip.pencil.rawValue
            ),
            buffer: try buffer(stamps), bounds: bounds(start, end, margin: radius)
        )
    }

    private func bounds(
        _ start: SIMD2<Float>, _ end: SIMD2<Float>, margin: Float
    ) -> CGRect {
        let low = simd_min(start, end) - margin
        let size = simd_max(start, end) + margin - low
        return CGRect(
            x: CGFloat(low.x), y: CGFloat(low.y), width: CGFloat(size.x), height: CGFloat(size.y)
        )
    }

    private func buffer<T>(_ values: [T]) throws -> any MTLBuffer {
        let device = resources.context.device
        return try XCTUnwrap(values.withUnsafeBytes { bytes in
            bytes.baseAddress.flatMap {
                device.makeBuffer(bytes: $0, length: bytes.count, options: .storageModeShared)
            }
        })
    }

    // MARK: Pictures

    func snapshot() throws -> Snapshot {
        let window = self.window
        let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
            _ = window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
        }
        return try Snapshot(image: image)
    }

    func attachSnapshot(_ name: String) {
        do {
            attach(try snapshot().image, name: name)
        } catch {
            XCTFail("no snapshot \(name): \(error)")
        }
    }

    func attach(_ image: UIImage, name: String) {
        let attachment = XCTAttachment(image: image)
        attachment.name = name
        attachment.lifetime = .keepAlways
        XCTContext.runActivity(named: name) { $0.add(attachment) }
    }
}

/// Pixels of a window in sRGB.
private struct Snapshot {
    let image: UIImage
    private let width: Int
    private let height: Int
    private let bytes: [UInt8]

    init(image: UIImage) throws {
        self.image = image
        let picture = try XCTUnwrap(image.cgImage)
        let width = picture.width
        let height = picture.height
        var pixels = [UInt8](repeating: 0, count: width * height * 4)
        let isDrawn = pixels.withUnsafeMutableBytes { buffer -> Bool in
            guard let space = CGColorSpace(name: CGColorSpace.sRGB),
                  let context = CGContext(
                      data: buffer.baseAddress, width: width, height: height, bitsPerComponent: 8,
                      bytesPerRow: width * 4, space: space,
                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
                  )
            else { return false }
            context.draw(picture, in: CGRect(x: 0, y: 0, width: width, height: height))
            return true
        }
        XCTAssertTrue(isDrawn)
        self.width = width
        self.height = height
        bytes = pixels
    }

    /// Colour at a point of the window.
    func color(at point: CGPoint) -> SIMD3<Float> {
        let x = Int(point.x * image.scale)
        let y = Int(point.y * image.scale)
        guard (0..<width).contains(x), (0..<height).contains(y) else {
            XCTFail("\(point) lies outside the window")
            return .zero
        }
        let index = (y * width + x) * 4
        return SIMD3(Float(bytes[index]), Float(bytes[index + 1]), Float(bytes[index + 2])) / 255
    }
}
