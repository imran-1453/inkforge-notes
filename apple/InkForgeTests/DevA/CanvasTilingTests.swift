import Metal
import os
import UIKit
import XCTest
@testable import InkForgeApp

@MainActor
final class CanvasTilingTests: XCTestCase {
    // MARK: - 1. Tile levels and sizes

    func testTilesAppearWithoutFade() {
        XCTAssertEqual(ZeroFadeTiledLayer.fadeDuration(), 0)
    }

    func testTileLevelsCoverQuarterToEightTimesZoom() {
        let layer = ZeroFadeTiledLayer()
        let sharpest = exp2(Double(layer.levelsOfDetailBias))
        let coarsest = exp2(Double(layer.levelsOfDetailBias - (layer.levelsOfDetail - 1)))
        XCTAssertEqual(sharpest, 8)
        XCTAssertEqual(coarsest, 0.25)
        XCTAssertLessThanOrEqual(layer.tileSize.width * layer.tileSize.height * 4, 4 * 1_024 * 1_024)
    }

    /// Asks Core Animation itself which tiles it wants on screen.
    func testCoreAnimationAsksForSharpAndSmallTiles() throws {
        let displayScale: CGFloat = 2
        let ink = try makeStroke()
        wait("window scene") { windowScene() != nil }
        guard let scene = windowScene() else { throw XCTSkip("No window scene in the test host") }

        for zoom in [0.25, 1, 3, 8] as [CGFloat] {
            let renderer = TilingFakeRenderer(output: .dot)
            let source = TilingFakeSource([ink])
            let drawer = TiledInkDrawer(
                source: source, plane: .ink, renderer: renderer, census: CanvasCensus()
            )
            let page = CGRect(x: 0, y: 0, width: 595.28, height: 841.89)
            let window = UIWindow(windowScene: scene)
            window.rootViewController = UIViewController()
            window.isHidden = false

            let host = CALayer()
            host.anchorPoint = .zero
            host.bounds = page
            host.setAffineTransform(CGAffineTransform(scaleX: zoom, y: zoom))
            let tiled = ZeroFadeTiledLayer()
            tiled.contentsScale = displayScale
            tiled.frame = page
            tiled.delegate = drawer
            host.addSublayer(tiled)
            window.layer.addSublayer(host)
            tiled.setNeedsDisplay()

            let idle = Counter()
            drawer.onIdle = { idle.increment() }
            wait("tiles at zoom \(zoom)", timeout: 20) { idle.value > 0 }

            let regions = renderer.calls.map(\.region)
            let sharpest = regions.map(\.scale).max() ?? 0
            XCTAssertGreaterThanOrEqual(sharpest, zoom * displayScale, "blurry at zoom \(zoom)")
            XCTAssertLessThanOrEqual(
                sharpest, max(zoom * displayScale * 2, displayScale / 4), "wasteful at zoom \(zoom)"
            )
            XCTAssertLessThanOrEqual(regions.map(\.byteCount).max() ?? 0, 4 << 20)

            drawer.shutdown()
            host.removeFromSuperlayer()
            window.isHidden = true
        }
    }

    // MARK: - 2. Tile geometry

    func testTileAsksForItsOwnPartOfThePage() throws {
        let renderer = TilingFakeRenderer()
        let source = TilingFakeSource([try makeStroke()])
        let drawer = makeDrawer(source, renderer)
        let tile = TestTile(x: 256, y: 512, edge: 128, scale: 4)
        tile.draw(with: drawer)

        XCTAssertEqual(renderer.calls.map(\.region), [
            RenderRegion(origin: CGPoint(x: 64, y: 128), scale: 4, pixelWidth: 128, pixelHeight: 128)
        ])
        let query = try XCTUnwrap(source.queries.first)
        XCTAssertEqual(query.plane, .ink)
        XCTAssertTrue(query.rect.contains(CGRect(x: 64, y: 128, width: 32, height: 32)))
        XCTAssertLessThanOrEqual(query.rect.width, 33)
        XCTAssertLessThanOrEqual(query.rect.height, 33)
    }

    func testTileAtPageEdgeCoversThePartialPixel() throws {
        let tile = TestTile(x: 512, y: 0, edge: 128, scale: 2)
        // The page is 300.3 pt wide: 600.6 px, 88.6 of them in this tile.
        tile.context.clip(to: CGRect(x: 0, y: 0, width: 300.3, height: 400))
        let region = try XCTUnwrap(TilePlacement(context: tile.context)).region
        XCTAssertEqual(region.origin.x, 256, accuracy: 1e-9)
        XCTAssertEqual(region.origin.y, 0, accuracy: 1e-9)
        XCTAssertEqual(region.pixelWidth, 89)
        XCTAssertEqual(region.pixelHeight, 128)
    }

    /// Every pixel of the pattern encodes its own position on the page, so equal pixels mean no
    /// seam, no shift, no blur and no flip.
    func testNeighbouringTilesJoinPixelForPixel() throws {
        let ink = try makeStroke()
        for scale in [0.5, 2, 16] as [CGFloat] {
            for yDown in [true, false] {
                let drawer = makeDrawer(TilingFakeSource([ink]), TilingFakeRenderer())
                for (column, row) in [(5, 7), (6, 7), (5, 8), (6, 8)] {
                    let tile = TestTile(
                        x: column * 64, y: row * 64, edge: 64, scale: scale, yDown: yDown
                    )
                    tile.draw(with: drawer)
                    var expected = pagePattern(x: tile.x, y: tile.y, width: 64, height: 64)
                    if !yDown {
                        expected = stride(from: 63, through: 0, by: -1).flatMap {
                            expected[$0 * 256..<($0 + 1) * 256]
                        }
                    }
                    XCTAssertTrue(
                        tile.bytes == expected,
                        "tile \(column),\(row) at scale \(scale), yDown \(yDown)"
                    )
                }
            }
        }
    }

    func testTileWithoutInkSkipsTheRenderer() {
        let renderer = TilingFakeRenderer()
        let tile = TestTile(x: 0, y: 0, edge: 64, scale: 2)
        tile.draw(with: makeDrawer(TilingFakeSource([]), renderer))
        XCTAssertTrue(renderer.calls.isEmpty)
        XCTAssertTrue(tile.isEmpty)
    }

    // MARK: - 3. Tile lifetime

    func testInvalidateRestartsATileInFlight() throws {
        let target = DrawerBox()
        let renderer = TilingFakeRenderer { call in
            if call == 1 { target.drawer?.invalidate() }
        }
        let source = TilingFakeSource([try makeStroke()])
        let drawer = makeDrawer(source, renderer)
        target.drawer = drawer
        defer { target.drawer = nil }

        let tile = TestTile(x: 64, y: 64, edge: 64, scale: 2)
        tile.draw(with: drawer)
        XCTAssertEqual(source.queries.count, 2, "the new strokes are read")
        XCTAssertEqual(renderer.calls.count, 2)
        XCTAssertFalse(tile.isEmpty)
    }

    func testEndlessInvalidationStillDrawsTheTile() throws {
        let target = DrawerBox()
        let renderer = TilingFakeRenderer { _ in target.drawer?.invalidate() }
        let drawer = makeDrawer(TilingFakeSource([try makeStroke()]), renderer)
        target.drawer = drawer
        defer { target.drawer = nil }

        let layer = RedisplayRecorder()
        let tile = TestTile(x: 64, y: 64, edge: 64, scale: 2)
        tile.draw(with: drawer, layer: layer)
        XCTAssertEqual(renderer.calls.count, TiledInkDrawer.maxAttempts)
        XCTAssertFalse(tile.isEmpty)
        wait("redisplay with current ink") { layer.rects.count == 1 }
    }

    func testFailedTileIsDrawnAgain() throws {
        let renderer = TilingFakeRenderer { call in
            if call != TiledInkDrawer.maxAttempts + 2 { throw CanvasRenderError.gpuFailure }
        }
        let drawer = makeDrawer(TilingFakeSource([try makeStroke()]), renderer)
        let layer = RedisplayRecorder()
        let tile = TestTile(x: 64, y: 128, edge: 64, scale: 2)

        tile.draw(with: drawer, layer: layer)
        XCTAssertTrue(tile.isEmpty)
        wait("redisplay request") { layer.rects.count == 1 }
        let page = CGRect(x: 32, y: 64, width: 32, height: 32)
        XCTAssertTrue(page.contains(try XCTUnwrap(layer.rects.first)))

        // The first attempt of the second round fails, too, and the next one succeeds.
        tile.draw(with: drawer, layer: layer)
        XCTAssertFalse(tile.isEmpty)
        XCTAssertEqual(renderer.calls.count, TiledInkDrawer.maxAttempts + 2)
    }

    func testShutdownStopsEveryLaterDraw() throws {
        let renderer = TilingFakeRenderer()
        let source = TilingFakeSource([try makeStroke()])
        let drawer = makeDrawer(source, renderer)
        drawer.shutdown()
        let tile = TestTile(x: 0, y: 0, edge: 64, scale: 2)
        tile.draw(with: drawer)
        XCTAssertTrue(source.queries.isEmpty)
        XCTAssertTrue(renderer.calls.isEmpty)
        XCTAssertTrue(tile.isEmpty)
    }

    func testConcurrentDrawsSurviveShutdownAndRelease() throws {
        let census = CanvasCensus()
        let source = TilingFakeSource([try makeStroke()])
        let renderer = TilingFakeRenderer { _ in usleep(100_000) }
        let finished = Counter()
        let layer = ZeroFadeTiledLayer()
        weak var releasedDrawer: TiledInkDrawer?

        autoreleasepool {
            let drawer = TiledInkDrawer(
                source: source, plane: .ink, renderer: renderer, census: census
            )
            releasedDrawer = drawer
            layer.delegate = drawer
            let queue = DispatchQueue(label: "test.tiles", attributes: .concurrent)
            for index in 0..<100 {
                queue.async {
                    TestTile(x: index * 64, y: 0, edge: 64, scale: 2).draw(with: drawer)
                    finished.increment()
                }
            }
            wait("first tiles") { !renderer.calls.isEmpty }
            drawer.shutdown()
        }

        wait("all tiles") { finished.value == 100 }
        wait("release") { releasedDrawer == nil }
        XCTAssertNil(layer.delegate, "the layer must not keep a dead delegate")
        XCTAssertEqual(census.snapshot.tilesInFlight, 0)
        XCTAssertLessThan(renderer.calls.count, 100, "shutdown must stop waiting tiles")
    }

    func testOnIdleRunsOnceWhenTheLastTileFinishes() throws {
        let census = CanvasCensus()
        let gate = DispatchSemaphore(value: 0)
        let renderer = TilingFakeRenderer { call in
            if call == 1 { gate.wait() }
        }
        let drawer = TiledInkDrawer(
            source: TilingFakeSource([try makeStroke()]), plane: .ink, renderer: renderer,
            census: census
        )
        let idle = Counter()
        drawer.onIdle = { idle.increment() }

        DispatchQueue.global().async {
            TestTile(x: 0, y: 0, edge: 64, scale: 2).draw(with: drawer)
        }
        wait("blocked tile") { renderer.calls.count == 1 }
        for index in 1...5 {
            TestTile(x: index * 64, y: 0, edge: 64, scale: 2).draw(with: drawer)
        }
        spin(0.2)
        XCTAssertEqual(idle.value, 0, "one tile is still in flight")
        XCTAssertEqual(census.snapshot.tilesInFlight, 1)

        gate.signal()
        wait("idle") { idle.value > 0 }
        spin(0.2)
        XCTAssertEqual(idle.value, 1)
        XCTAssertEqual(census.snapshot.tilesInFlight, 0)
    }

    // MARK: - 4. Bridge

    func testBridgeRendersOnlyWhenTheLastBitmapNoLongerFits() throws {
        let bridge = try BridgeFixture()
        let visible = CGRect(x: 200, y: 200, width: 100, height: 200)
        bridge.schedule(visible)
        wait("first bitmap") { !bridge.layer.isHidden }
        XCTAssertEqual(bridge.renderer.calls.first?.roles, [.highlighter, .ink], "both planes")
        XCTAssertEqual(
            bridge.layer.bitmapLayer.frame, CGRect(x: 175, y: 150, width: 150, height: 300)
        )

        bridge.schedule(visible.offsetBy(dx: 25, dy: -50))
        bridge.schedule(visible, scale: 2.04)
        spin(0.1)
        XCTAssertEqual(bridge.renderer.calls.count, 1, "still covered")

        bridge.schedule(visible.offsetBy(dx: 26, dy: 0))
        wait("moved out") { bridge.renderer.calls.count == 2 }
        bridge.schedule(visible, scale: 2.1)
        wait("zoomed") { bridge.renderer.calls.count == 3 }
        bridge.schedule(visible, scale: 2.1, revision: 2)
        wait("edited") { bridge.renderer.calls.count == 4 }
    }

    func testBridgeStaysInsideThePage() throws {
        let bridge = try BridgeFixture()
        bridge.schedule(CGRect(x: -50, y: 700, width: 200, height: 400))
        wait("bitmap") { !bridge.layer.isHidden }
        XCTAssertEqual(
            bridge.layer.bitmapLayer.frame, CGRect(x: 0, y: 600, width: 200, height: 400)
        )
        bridge.schedule(CGRect(x: 0, y: 2_000, width: 200, height: 400))
        XCTAssertTrue(bridge.layer.isHidden, "nothing of the page is visible")
    }

    func testBridgeDropsOvertakenResults() throws {
        let gate = DispatchSemaphore(value: 0)
        let bridge = try BridgeFixture { call in
            if call == 1 { gate.wait() }
        }
        bridge.schedule(CGRect(x: 0, y: 0, width: 100, height: 100), revision: 1)
        wait("first render") { bridge.renderer.calls.count == 1 }
        bridge.schedule(CGRect(x: 300, y: 300, width: 100, height: 100), revision: 2)
        bridge.schedule(CGRect(x: 600, y: 600, width: 100, height: 100), revision: 3)
        spin(0.1)
        gate.signal()
        wait("newest bitmap") { !bridge.layer.isHidden }
        XCTAssertEqual(
            bridge.layer.bitmapLayer.frame, CGRect(x: 575, y: 575, width: 150, height: 150)
        )
        XCTAssertEqual(bridge.renderer.calls.count, 2, "the second request never renders")
    }

    func testBridgeClearHidesAndFreesTheBitmap() throws {
        let gate = DispatchSemaphore(value: 0)
        let bridge = try BridgeFixture { call in
            if call == 2 { gate.wait() }
        }
        let visible = CGRect(x: 100, y: 100, width: 100, height: 100)
        bridge.schedule(visible)
        wait("bitmap") { !bridge.layer.isHidden }
        XCTAssertEqual(bridge.census.snapshot.bitmapBytes, 300 * 300 * 4)

        bridge.schedule(visible, revision: 2)
        wait("second render") { bridge.renderer.calls.count == 2 }
        bridge.layer.clear()
        XCTAssertTrue(bridge.layer.isHidden)
        XCTAssertNil(bridge.layer.bitmapLayer.contents)
        XCTAssertNil(bridge.layer.animationKeys())
        XCTAssertNil(bridge.layer.bitmapLayer.animationKeys())
        XCTAssertEqual(bridge.census.snapshot.bitmapBytes, 0)

        gate.signal()
        spin(0.2)
        XCTAssertTrue(bridge.layer.isHidden, "a cleared render must not come back")
        XCTAssertEqual(bridge.census.snapshot.bitmapBytes, 0)
    }

    func testReleasedBridgeGivesItsBytesBack() throws {
        let census = CanvasCensus()
        try autoreleasepool {
            let bridge = try BridgeFixture(census: census)
            bridge.schedule(CGRect(x: 100, y: 100, width: 100, height: 100))
            wait("bitmap") { !bridge.layer.isHidden }
            XCTAssertGreaterThan(census.snapshot.bitmapBytes, 0)
        }
        wait("release") { census.snapshot.bitmapBytes == 0 }
    }

    func testBridgeRetriesAfterAFailure() throws {
        let bridge = try BridgeFixture { call in
            if call == 1 { throw CanvasRenderError.gpuFailure }
        }
        let visible = CGRect(x: 100, y: 100, width: 100, height: 100)
        bridge.schedule(visible)
        wait("failed render") { bridge.renderer.calls.count == 1 }
        spin(0.1)
        XCTAssertTrue(bridge.layer.isHidden)
        bridge.schedule(visible)
        wait("bitmap") { !bridge.layer.isHidden }
    }

    func testBridgeReducesA20000PixelRequest() throws {
        let page = CGRect(x: 0, y: 0, width: 10_000, height: 10_000)
        let bridge = try BridgeFixture(page: page)
        bridge.schedule(page)
        wait("bitmap") { !bridge.layer.isHidden }
        let region = try XCTUnwrap(bridge.renderer.calls.first).region
        XCTAssertLessThanOrEqual(region.pixelWidth, BitmapLimits.maxAxisPx)
        XCTAssertLessThanOrEqual(region.pixelHeight, BitmapLimits.maxAxisPx)
        XCTAssertLessThanOrEqual(region.pixelWidth * region.pixelHeight, BitmapLimits.maxTotalPx)
        XCTAssertGreaterThan(region.pixelWidth, 9_900, "not smaller than needed")
        XCTAssertEqual(bridge.census.snapshot.clampedRenders, 1)
        XCTAssertEqual(bridge.census.snapshot.bitmapBytes, region.byteCount)

        // Not even the smallest allowed scale fits: no render, no crash, no stale picture.
        bridge.schedule(page, revision: 2, budget: 1_000)
        XCTAssertTrue(bridge.layer.isHidden)
        XCTAssertEqual(bridge.renderer.calls.count, 1)
        XCTAssertEqual(bridge.census.snapshot.clampedRenders, 2)
        XCTAssertEqual(bridge.census.snapshot.bitmapBytes, 0)
    }

    // MARK: - Helpers

    private func makeDrawer(
        _ source: TilingFakeSource,
        _ renderer: TilingFakeRenderer
    ) -> TiledInkDrawer {
        TiledInkDrawer(source: source, plane: .ink, renderer: renderer, census: CanvasCensus())
    }

    private func windowScene() -> UIWindowScene? {
        UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
    }

    private func spin(_ seconds: TimeInterval) {
        RunLoop.main.run(until: Date(timeIntervalSinceNow: seconds))
    }

    /// Keeps the main run loop going, so main-actor work can finish in the meantime.
    private func wait(
        _ what: String,
        timeout: TimeInterval = 10,
        line: UInt = #line,
        until condition: () -> Bool
    ) {
        let deadline = Date(timeIntervalSinceNow: timeout)
        var turns = 0
        while !condition() {
            // Right after the start of the app one turn of the main thread can take a minute on a
            // slow build machine. That time does not count.
            turns += 1
            guard Date() < deadline || turns < 400 else {
                XCTFail("Timed out waiting for: \(what)", line: line)
                return
            }
            spin(0.005)
        }
    }
}

// MARK: - Fakes

/// A stroke that touches every rectangle the tests ask for. The fakes never read its buffer.
private func makeStroke(_ role: InkStrokeRole = .ink) throws -> StrokeGeometry {
    guard let device = MTLCreateSystemDefaultDevice(),
          let buffer = device.makeBuffer(length: 64, options: .storageModeShared)
    else { throw XCTSkip("No Metal GPU device available on host") }
    return StrokeGeometry(
        id: StrokeID(lo: 1, hi: 0),
        role: role,
        content: .ribbon(vertexCount: 3),
        buffer: buffer,
        bounds: CGRect(x: 0, y: 0, width: 100_000, height: 100_000)
    )
}

private final class TilingFakeSource: PageInkSource {
    struct Query: Sendable {
        let rect: CGRect
        let plane: InkPlane
    }

    private let content: [StrokeGeometry]
    private let log = OSAllocatedUnfairLock(initialState: [Query]())

    init(_ content: [StrokeGeometry]) {
        self.content = content
    }

    var queries: [Query] { log.withLock { $0 } }

    func strokes(in pageRect: CGRect, plane: InkPlane) -> [StrokeGeometry] {
        log.withLock { $0.append(Query(rect: pageRect, plane: plane)) }
        return content.filter { plane.contains($0.role) && $0.bounds.intersects(pageRect) }
    }
}

private final class TilingFakeRenderer: StrokeRendering {
    enum Output: Sendable {
        case pattern
        /// One pixel, for requests whose size matters but whose content does not.
        case dot
    }

    struct Call: Sendable {
        let region: RenderRegion
        let roles: [InkStrokeRole]
    }

    private let output: Output
    private let onCall: @Sendable (Int) throws -> Void
    private let log = OSAllocatedUnfairLock(initialState: [Call]())

    /// - Parameter onCall: runs inside every render with its number, starting at 1.
    init(output: Output = .pattern, onCall: @escaping @Sendable (Int) throws -> Void = { _ in }) {
        self.output = output
        self.onCall = onCall
    }

    var calls: [Call] { log.withLock { $0 } }

    func encode(
        _ strokes: [StrokeGeometry],
        in region: RenderRegion,
        into target: any MTLTexture,
        highlighterMode: InkCompositeMode,
        commandBuffer: any MTLCommandBuffer
    ) throws {
        throw CanvasRenderError.gpuFailure
    }

    func image(of strokes: [StrokeGeometry], in region: RenderRegion) throws -> CGImage {
        XCTAssertFalse(Thread.isMainThread && output == .dot, "rendered on the main thread")
        let call = Call(region: region, roles: strokes.map(\.role))
        let number = log.withLock { calls -> Int in
            calls.append(call)
            return calls.count
        }
        try onCall(number)
        switch output {
        case .pattern:
            return try makeImage(
                pagePattern(
                    x: Int((region.origin.x * region.scale).rounded()),
                    y: Int((region.origin.y * region.scale).rounded()),
                    width: region.pixelWidth,
                    height: region.pixelHeight
                ),
                width: region.pixelWidth,
                height: region.pixelHeight
            )
        case .dot:
            return try makeImage([0, 0, 0, 255], width: 1, height: 1)
        }
    }
}

/// RGBA rows, top row first. Red follows x, green follows y and blue tells far regions apart.
private func pagePattern(x: Int, y: Int, width: Int, height: Int) -> [UInt8] {
    var bytes: [UInt8] = []
    bytes.reserveCapacity(width * height * 4)
    for row in y..<(y + height) {
        for column in x..<(x + width) {
            bytes.append(UInt8(truncatingIfNeeded: column))
            bytes.append(UInt8(truncatingIfNeeded: row))
            bytes.append(UInt8(truncatingIfNeeded: (column >> 8) * 16 + (row >> 8)))
            bytes.append(255)
        }
    }
    return bytes
}

private func makeImage(_ bytes: [UInt8], width: Int, height: Int) throws -> CGImage {
    guard let provider = CGDataProvider(data: Data(bytes) as CFData),
          let image = CGImage(
              width: width,
              height: height,
              bitsPerComponent: 8,
              bitsPerPixel: 32,
              bytesPerRow: width * 4,
              space: CGColorSpaceCreateDeviceRGB(),
              bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
              provider: provider,
              decode: nil,
              shouldInterpolate: true,
              intent: .defaultIntent
          )
    else { throw CanvasRenderError.allocationFailed }
    return image
}

/// A context set up the way Core Animation hands one to a tile: page points with y down, moved so
/// that the tile starts at the context's corner.
private final class TestTile {
    /// Top left corner in page pixels.
    let x: Int
    let y: Int
    let context: CGContext

    /// - Parameter yDown: `false` leaves out the usual flip, so that the page lies upside down on
    ///   the bitmap.
    init(x: Int, y: Int, edge: Int, scale: CGFloat, yDown: Bool = true) {
        self.x = x
        self.y = y
        guard let context = CGContext(
            data: nil,
            width: edge,
            height: edge,
            bitsPerComponent: 8,
            bytesPerRow: edge * 4,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ) else { preconditionFailure("CGContext for a \(edge) px tile") }
        context.translateBy(x: CGFloat(-x), y: CGFloat(yDown ? edge + y : -y))
        context.scaleBy(x: scale, y: yDown ? -scale : scale)
        self.context = context
    }

    func draw(with drawer: TiledInkDrawer, layer: CALayer = CALayer()) {
        drawer.draw(layer, in: context)
    }

    var bytes: [UInt8] {
        guard let data = context.data else { return [] }
        return [UInt8](UnsafeRawBufferPointer(
            start: data, count: context.bytesPerRow * context.height
        ))
    }

    var isEmpty: Bool { bytes.allSatisfy { $0 == 0 } }
}

/// Used on the main thread only.
private final class RedisplayRecorder: CALayer {
    private(set) var rects: [CGRect] = []

    override func setNeedsDisplay(_ r: CGRect) {
        rects.append(r)
    }
}

private final class Counter: Sendable {
    private let count = OSAllocatedUnfairLock(initialState: 0)

    var value: Int { count.withLock { $0 } }

    func increment() {
        count.withLock { $0 += 1 }
    }
}

/// Lets a renderer reach the drawer that is made after it.
private final class DrawerBox: Sendable {
    private let content = OSAllocatedUnfairLock<TiledInkDrawer?>(initialState: nil)

    var drawer: TiledInkDrawer? {
        get { content.withLock { $0 } }
        set { content.withLock { $0 = newValue } }
    }
}

private struct FixedBudget: BitmapBudget {
    let maxSingleBitmapBytes: Int
}

@MainActor
private final class BridgeFixture {
    let census: CanvasCensus
    let layer: VectorTemporaryLayer
    let renderer: TilingFakeRenderer
    private let source: TilingFakeSource
    private let page: CGRect

    init(
        page: CGRect = CGRect(x: 0, y: 0, width: 800, height: 1_000),
        census: CanvasCensus = CanvasCensus(),
        onCall: @escaping @Sendable (Int) throws -> Void = { _ in }
    ) throws {
        self.page = page
        self.census = census
        layer = VectorTemporaryLayer(census: census)
        renderer = TilingFakeRenderer(output: .dot, onCall: onCall)
        source = TilingFakeSource([try makeStroke(.ink), try makeStroke(.highlighter)])
    }

    func schedule(
        _ visible: CGRect,
        scale: CGFloat = 2,
        revision: UInt64 = 1,
        budget: Int = 1 << 30
    ) {
        layer.schedule(
            visibleRect: visible,
            pageBounds: page,
            scale: scale,
            revision: revision,
            source: source,
            renderer: renderer,
            budget: FixedBudget(maxSingleBitmapBytes: budget)
        )
    }
}
