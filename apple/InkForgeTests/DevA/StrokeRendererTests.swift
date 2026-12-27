import CoreGraphics
import InkCoreFFI
import Metal
import os
import simd
import UIKit
import XCTest
@testable import InkForgeApp

/// Draws finished strokes through the real shaders and checks the pixels that come back.
final class StrokeRendererTests: XCTestCase {
    private static let sharedBench: Result<Bench, any Error> = Result { try Bench() }

    override class func setUp() {
        super.setUp()
        // Metal API validation, see ShaderRenderTests.
        setenv("METAL_DEVICE_WRAPPER_TYPE", "1", 1)
    }

    private func makeBench() throws -> Bench {
        try Self.sharedBench.get()
    }

    // MARK: - StrokeRenderer

    func testOrderIsKeptAcrossRoles() throws {
        let bench = try makeBench()
        let red: SIMD4<Float> = [1, 0, 0, 1]
        let green: SIMD4<Float> = [0, 1, 0, 1]
        let blue: SIMD4<Float> = [0, 0, 1, 1]
        let yellow: SIMD4<Float> = [1, 1, 0, 1]
        let picture = try bench.image(of: [
            bench.line([10, 40], [150, 40], width: 20, red),
            bench.line([80, 10], [80, 110], width: 20, blue, role: .isolated),
            bench.line([10, 80], [150, 80], width: 20, green),
            bench.line([120, 10], [120, 110], width: 20, yellow, role: .highlighter)
        ], in: .page(160, 120))
        XCTAssertEqual(picture.rgba(40, 40), red)
        XCTAssertEqual(picture.rgba(80, 40), blue, "isolated above earlier ink")
        XCTAssertEqual(picture.rgba(80, 80), green, "ink above earlier isolated stroke")
        XCTAssertEqual(picture.rgba(120, 40), yellow)
        XCTAssertEqual(picture.rgba(120, 80), yellow, "highlighter above earlier ink")
        XCTAssertEqual(picture.rgba(40, 60), .zero)
    }

    func testStrokeDoesNotDarkenWhereItCrossesItself() throws {
        let bench = try makeBench()
        // Crosses itself at (80, 60).
        let loop: [SIMD2<Float>] = [
            [20, 20], [80, 60], [140, 100], [150, 60], [140, 20], [80, 60], [20, 100]
        ]
        for role in [InkStrokeRole.isolated, .highlighter, .ink] {
            let stroke = try bench.ribbon(loop, width: 18, [0.35, 0.3, 0, 0.35], role: role)
            let picture = try bench.image(of: [stroke], in: .page(160, 120))
            XCTAssertEqual(picture.rgba(50, 40).w, 0.35, accuracy: 0.01, "\(role), single pass")
            if role == .ink {
                XCTAssertEqual(picture.rgba(80, 60).w, 0.58, accuracy: 0.02, "ink adds up")
            } else {
                XCTAssertEqual(picture.rgba(80, 60).w, 0.35, accuracy: 0.01, "\(role), crossing")
            }
            XCTAssertEqual(picture.rgba(5, 60), .zero)
        }
    }

    func testTwoOverlappingHighlighterStrokes() throws {
        let bench = try makeBench()
        let yellow: SIMD4<Float> = [0.4, 0.4, 0, 0.4]
        let cyan: SIMD4<Float> = [0, 0.4, 0.4, 0.4]
        let strokes = [
            try bench.line([10, 60], [150, 60], width: 40, yellow, role: .highlighter),
            try bench.line([80, 10], [80, 110], width: 40, cyan, role: .highlighter)
        ]
        let papers: [(InkCompositeMode, SIMD4<Float>)] = [
            (.sourceOver, .zero), (.multiply, [1, 1, 1, 1]), (.screen, [0.1, 0.1, 0.12, 1])
        ]
        for (mode, paper) in papers {
            let picture = try bench.draw(
                strokes, in: .page(160, 120), over: Picture(width: 160, height: 120, rgba: paper),
                mode: mode
            )
            let once = blend(mode, base: paper, stroke: yellow)
            assertClose(picture.rgba(80, 20), blend(mode, base: paper, stroke: cyan), "\(mode) cyan")
            assertClose(picture.rgba(30, 60), once, "\(mode) yellow")
            assertClose(picture.rgba(80, 60), blend(mode, base: once, stroke: cyan), "\(mode) both")
            assertClose(picture.rgba(30, 20), paper, "\(mode) paper")
        }
    }

    /// Every highlighter mode against its formula on random opaque, translucent and empty pixels.
    func testExistingContentsOfTheTargetAreKept() throws {
        let bench = try makeBench()
        let base = Picture.randomPremultiplied(width: 64, height: 48, seed: 11)
        let color = SIMD4<Float>(102, 77, 20, 128) / 255
        // Covers x 16..<48 completely.
        let stroke = try bench.line([32, -20], [32, 68], width: 32, color, role: .highlighter)
        for mode in InkCompositeMode.allCases {
            let result = try bench.draw([stroke], in: .page(64, 48), over: base, mode: mode)
            var worst: Float = 0
            for y in 0..<48 {
                for x in 0..<64 {
                    if (16..<48).contains(x) {
                        let expected = blend(mode, base: base.rgba(x, y), stroke: color)
                        worst = max(worst, simd_reduce_max(abs(result.rgba(x, y) - expected)))
                    } else {
                        XCTAssertEqual(result.rgba(x, y), base.rgba(x, y), "\(mode) at \(x), \(y)")
                    }
                }
            }
            XCTAssertLessThan(worst, 2.5 / 255, "\(mode)")
        }
        let untouched = try bench.draw([], in: .page(64, 48), over: base, mode: .sourceOver)
        XCTAssertTrue(untouched.bytes == base.bytes)
    }

    func testStrokesOutsideTheRegionAreSkipped() throws {
        let bench = try makeBench()
        let black: SIMD4<Float> = [0, 0, 0, 1]
        for role in [InkStrokeRole.ink, .isolated, .highlighter] {
            let visible = try bench.line([10, 30], [50, 30], width: 10, black, role: role)
            // Same geometry, but its bounds say that it is elsewhere: any pixel would prove that
            // it was drawn.
            let elsewhere = StrokeGeometry(
                id: visible.id, role: role, content: visible.content, buffer: visible.buffer,
                bounds: CGRect(x: 70, y: 0, width: 10, height: 10)
            )
            XCTAssertNil(try bench.image(of: [elsewhere], in: .page(60, 60)).inkBounds, "\(role)")

            let atTheEdge = try bench.line([50, 30], [90, 30], width: 10, black, role: role)
            XCTAssertEqual(
                try bench.image(of: [elsewhere, atTheEdge], in: .page(60, 60)).inkBounds,
                Bounds(minX: 50, minY: 25, maxX: 59, maxY: 34), "\(role)"
            )
        }
    }

    func testRegionOffsetAndScale() throws {
        let bench = try makeBench()
        let region = RenderRegion(
            origin: CGPoint(x: 90, y: 50), scale: 3, pixelWidth: 120, pixelHeight: 90
        )
        for role in [InkStrokeRole.ink, .isolated, .highlighter] {
            // Covers x 100...110 and y 55...65 of the page.
            let box = try bench.line([100, 60], [110, 60], width: 10, [0, 0, 0, 1], role: role)
            let picture = try bench.image(of: [box], in: region)
            XCTAssertEqual(
                picture.inkBounds, Bounds(minX: 30, minY: 15, maxX: 59, maxY: 44), "\(role)"
            )
            XCTAssertEqual(picture.rgba(30, 15).w, 1)
            XCTAssertEqual(picture.rgba(59, 44).w, 1)
        }
    }

    func testStampsUseTheirTipOnBothPaths() throws {
        let bench = try makeBench()
        let region = RenderRegion(origin: .zero, scale: 2, pixelWidth: 200, pixelHeight: 200)
        // Round and small goes through points, the oval one through instanced quads.
        for radii: SIMD2<Float> in [[40, 40], [40, 20]] {
            func alpha(tip: UInt16, atHalfRadius: Bool) throws -> Float {
                let stroke = try bench.stamps([[50, 50]], radii: radii, opacity: 1, tip: tip)
                let picture = try bench.image(of: [stroke], in: region)
                return picture.rgba(100 + (atHalfRadius ? 40 : 0), 100).w
            }
            XCTAssertEqual(try alpha(tip: 0, atHalfRadius: false), 1, accuracy: 0.01)
            XCTAssertEqual(try alpha(tip: 0, atHalfRadius: true), 1, accuracy: 0.01)
            let soft = BrushTip.softBrush.rawValue
            XCTAssertEqual(try alpha(tip: soft, atHalfRadius: false), 1, accuracy: 0.02)
            XCTAssertEqual(try alpha(tip: soft, atHalfRadius: true), 0.5625, accuracy: 0.03)
        }

        // Too large for a point: the tip must still reach its real size.
        let large = try bench.stamps(
            [[50, 50]], radii: [200, 200], opacity: 1, tip: BrushTip.softBrush.rawValue
        )
        let corner = try bench.image(of: [large], in: region).rgba(0, 100).w
        XCTAssertEqual(corner, 0.88, accuracy: 0.03, "a quarter of the radius from the centre")

        // The tip of one stroke must not leak into the next, and overlaps follow the role.
        let pair: [SIMD2<Float>] = [[50, 50], [50, 50]]
        let pencil = try bench.stamps(
            [[20, 20]], radii: [10, 10], opacity: 1, tip: BrushTip.pencil.rawValue
        )
        for (role, expected) in [(InkStrokeRole.ink, Float(0.75)), (.isolated, 0.5)] {
            let disc = try bench.stamps(pair, radii: [20, 20], opacity: 0.5, tip: 0, role: role)
            let picture = try bench.image(of: [pencil, disc], in: region)
            XCTAssertEqual(picture.rgba(100, 100).w, expected, accuracy: 0.01, "\(role)")
            XCTAssertEqual(picture.rgba(130, 100).w, expected, accuracy: 0.01, "\(role)")
        }
    }

    func testConcurrentCallsGiveIdenticalPictures() throws {
        let bench = try makeBench()
        let renderer = bench.renderer
        let strokes = try samplePage(bench, text: [0.1, 0.1, 0.12, 1])
        let regions = (0..<4).map { (i: Int) -> RenderRegion in
            let origin = CGPoint(x: CGFloat(i % 2) * 150, y: CGFloat(i / 2) * 200)
            let scale: CGFloat = 1.5 + CGFloat(i) / 2
            return RenderRegion(
                origin: origin, scale: scale, pixelWidth: 256 + 40 * i, pixelHeight: 300
            )
        }
        let expected = try regions.map { try Picture(renderer.image(of: strokes, in: $0)) }
        XCTAssertTrue(expected.allSatisfy { $0.inkBounds != nil })

        let failures = OSAllocatedUnfairLock(initialState: [String]())
        let queue = DispatchQueue(label: "StrokeRendererTests", attributes: .concurrent)
        let group = DispatchGroup()
        for worker in 0..<8 {
            queue.async(group: group) {
                for round in 0..<6 {
                    let i = (worker + round) % regions.count
                    let picture = try? Picture(renderer.image(of: strokes, in: regions[i]))
                    if picture?.bytes != expected[i].bytes {
                        failures.withLock { $0.append("thread \(worker), round \(round)") }
                    }
                }
            }
        }
        group.wait()
        XCTAssertEqual(failures.withLock { $0 }, [])
    }

    func testImageRefusesRegionsBeyondTheLimits() throws {
        let bench = try makeBench()
        let tight = StrokeRenderer(
            context: bench.context, tips: bench.tips, budget: FixedBudget(maxSingleBitmapBytes: 40_000)
        )
        let cases: [(StrokeRenderer, RenderRegion)] = [
            (bench.renderer, .page(16_385, 4)),
            (bench.renderer, .page(4, 16_385)),
            (bench.renderer, .page(16_000, 16_000)),
            (bench.renderer, .page(0, 10)),
            (tight, .page(101, 100))
        ]
        for (renderer, region) in cases {
            XCTAssertThrowsError(try renderer.image(of: [], in: region)) {
                XCTAssertEqual($0 as? CanvasRenderError, .bitmapTooLarge)
            }
        }
        XCTAssertEqual(try tight.image(of: [], in: .page(100, 100)).width, 100)
    }

    // MARK: - SnapshotTarget

    func testStripsJoinedEqualTheWholePage() throws {
        let bench = try makeBench()
        let target = SnapshotTarget(renderer: bench.renderer)
        let page = InkPage(try samplePage(bench, text: [0.1, 0.1, 0.12, 1]))
        let scale: CGFloat = 2.3
        for background in [SnapshotBackground.transparent, .paper([1, 0.98, 0.94], isDark: false)] {
            let whole = try target.page(
                size: samplePageSize, scale: scale, ink: page, background: background
            )
            let layout = try target.stripLayout(pageSize: samplePageSize, scale: scale)
            XCTAssertEqual(whole.scale, scale)
            XCTAssertEqual(layout.scale, scale)
            XCTAssertEqual(layout.stripCount, 4)
            var joined: [UInt8] = []
            for index in 0..<layout.stripCount {
                let strip = try Picture(
                    target.strip(index, of: layout, ink: page, background: background)
                )
                XCTAssertEqual(strip.width, layout.pixelWidth)
                XCTAssertEqual(strip.height, layout.rows(ofStrip: index).count)
                joined += strip.bytes
            }
            let wholePicture = try Picture(whole.image)
            XCTAssertTrue(joined == wholePicture.bytes, "\(background)")
        }

        // No seams: strips look like a page drawn in one go. Single border pixels may differ,
        // because each strip rounds positions in its own coordinates.
        let ink = page.strokes.filter { $0.role != .highlighter }
        let oneGo = try bench.image(
            of: ink, in: RenderRegion(covering: CGRect(origin: .zero, size: samplePageSize), scale: scale)
        )
        let stripped = try Picture(target.page(
            size: samplePageSize, scale: scale, ink: InkPage(ink), background: .transparent
        ).image)
        XCTAssertEqual(oneGo.width, stripped.width)
        XCTAssertEqual(oneGo.height, stripped.height)
        let different = zip(oneGo.bytes, stripped.bytes).reduce(0) {
            $0 + (abs(Int($1.0) - Int($1.1)) > 3 ? 1 : 0)
        }
        XCTAssertLessThan(different, oneGo.bytes.count / 500)
    }

    func testHighlighterOnLightDarkAndNoPaper() throws {
        let bench = try makeBench()
        let target = SnapshotTarget(renderer: bench.renderer)
        let size = CGSize(width: 60, height: 40)
        let marker: SIMD4<Float> = [0.4, 0.36, 0, 0.4]
        let page = InkPage([
            // Listed first, but the highlighter plane lies above all ink.
            try bench.line([0, 20], [60, 20], width: 20, marker, role: .highlighter),
            try bench.line([20, 0], [20, 40], width: 10, [0, 0, 0, 1])
        ])
        func snapshot(_ background: SnapshotBackground) throws -> Picture {
            try Picture(target.page(size: size, scale: 1, ink: page, background: background).image)
        }

        let light = try snapshot(.paper([1, 1, 1], isDark: false))
        assertClose(light.rgba(40, 20), [1, 0.96, 0.6, 1], "multiplied with white")
        assertClose(light.rgba(20, 20), [0, 0, 0, 1], "text stays black")
        assertClose(light.rgba(40, 5), [1, 1, 1, 1], "paper")

        let paper: SIMD4<Float> = [0.1, 0.1, 0.12, 1]
        let dark = try snapshot(.paper([0.1, 0.1, 0.12], isDark: true))
        assertClose(dark.rgba(40, 20), blend(.screen, base: paper, stroke: marker), "screened")
        assertClose(dark.rgba(20, 20), [0.4, 0.36, 0, 1], "screened text")

        let clear = try snapshot(.transparent)
        XCTAssertEqual(clear.rgba(40, 5), .zero)
        for (x, y) in [(40, 20), (20, 20), (20, 5)] {
            let ink = clear.rgba(x, y)
            assertClose(ink + (1 - ink.w), light.rgba(x, y), "laid on white at \(x), \(y)")
        }
    }

    func testSnapshotScaleIsClampedAndReported() throws {
        let bench = try makeBench()
        let empty = InkPage([])
        let paper = SnapshotBackground.paper([1, 1, 1], isDark: false)
        let budget = FixedBudget(maxSingleBitmapBytes: 1 << 20)
        let tight = SnapshotTarget(renderer: bench.renderer, budget: budget)
        let size = CGSize(width: 600, height: 800)

        let clampedBefore = CanvasCensus.shared.snapshot.clampedRenders
        let page = try tight.page(size: size, scale: 4, ink: empty, background: paper)
        XCTAssertLessThan(page.scale, 4)
        XCTAssertEqual(page.image.width, Int((600 * page.scale).rounded(.up)))
        XCTAssertEqual(page.image.height, Int((800 * page.scale).rounded(.up)))
        let bytes = page.image.width * page.image.height * 4
        XCTAssertLessThanOrEqual(bytes, budget.maxSingleBitmapBytes)
        XCTAssertGreaterThan(bytes, budget.maxSingleBitmapBytes * 9 / 10)
        XCTAssertGreaterThan(CanvasCensus.shared.snapshot.clampedRenders, clampedBefore)

        let strips = try tight.stripLayout(pageSize: size, scale: 4)
        XCTAssertTrue((1_000...1_024).contains(strips.pixelWidth), "\(strips.pixelWidth)")
        XCTAssertGreaterThan(strips.scale, page.scale)

        // Hard limits, with plenty of memory.
        let roomy = SnapshotTarget(
            renderer: bench.renderer, budget: FixedBudget(maxSingleBitmapBytes: 1 << 30)
        )
        let wide = try roomy.stripLayout(pageSize: CGSize(width: 20_000, height: 100), scale: 2)
        XCTAssertLessThanOrEqual(wide.pixelWidth, 16_384)
        XCTAssertGreaterThan(wide.pixelWidth, 16_300)
        XCTAssertThrowsError(try roomy.page(
            size: CGSize(width: 1_000_000, height: 1_000_000), scale: 1, ink: empty,
            background: paper
        )) {
            XCTAssertEqual($0 as? CanvasRenderError, .bitmapTooLarge)
        }

        // A board of 160 megapixels: too large for one picture, no problem in strips.
        let board = CGSize(width: 1_000, height: 40_000)
        let tall = try roomy.stripLayout(pageSize: board, scale: 2)
        XCTAssertEqual(tall.scale, 2)
        XCTAssertEqual(tall.pixelHeight, 80_000)
        let mark = InkPage([
            try bench.line([0, 39_990], [1_000, 39_990], width: 10, [0, 0, 1, 1])
        ])
        let last = try Picture(
            roomy.strip(tall.stripCount - 1, of: tall, ink: mark, background: paper)
        )
        XCTAssertEqual(last.height, 80_000 % 256)
        XCTAssertEqual(last.rgba(1_000, last.height - 20), [0, 0, 1, 1])
        XCTAssertEqual(last.rgba(1_000, last.height - 40), [1, 1, 1, 1])

        // Thumbnails may be smaller than the usual minimum scale.
        let thumbnail = try roomy.page(size: board, scale: 0.02, ink: mark, background: paper)
        XCTAssertEqual(thumbnail.scale, 0.02)
        XCTAssertEqual(thumbnail.image.width, 20)
    }

    func testPagePicture() throws {
        let bench = try makeBench()
        let target = SnapshotTarget(renderer: bench.renderer)
        let light = try target.page(
            size: samplePageSize, scale: 2,
            ink: InkPage(try samplePage(bench, text: [0.1, 0.1, 0.12, 1])),
            background: .paper([1, 0.99, 0.96], isDark: false)
        ).image
        let dark = try target.page(
            size: samplePageSize, scale: 2,
            ink: InkPage(try samplePage(bench, text: [0.92, 0.92, 0.9, 1])),
            background: .paper([0.11, 0.11, 0.13], isDark: true)
        ).image

        let context = try XCTUnwrap(CGContext(
            data: nil, width: light.width * 2 + 20, height: light.height, bitsPerComponent: 8,
            bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ))
        let size = CGSize(width: light.width, height: light.height)
        context.draw(light, in: CGRect(origin: .zero, size: size))
        context.draw(dark, in: CGRect(origin: CGPoint(x: light.width + 20, y: 0), size: size))
        let sheet = try XCTUnwrap(context.makeImage())
        let png = try XCTUnwrap(UIImage(cgImage: sheet).pngData())
        let attachment = XCTAttachment(data: png, uniformTypeIdentifier: "public.png")
        attachment.name = "20-page-light-and-dark"
        attachment.lifetime = .keepAlways
        add(attachment)
    }

    // MARK: - Sample page

    private let samplePageSize = CGSize(width: 300, height: 400)

    /// Handwriting-like lines in two pens, highlighted words, pencil shading and a wash.
    private func samplePage(_ bench: Bench, text: SIMD4<Float>) throws -> [StrokeGeometry] {
        var strokes: [StrokeGeometry] = []
        let blue: SIMD4<Float> = [0.15, 0.4, 0.85, 1]
        for row in 0..<7 {
            var x: Float = 24
            for word in 0..<4 {
                let length = Float(34 + (row * 17 + word * 29) % 38)
                guard x + length < 280 else { break }
                let y = Float(50 + row * 28)
                let steps = Int(length * 3)
                let points = (0...steps).map { step -> SIMD2<Float> in
                    let along = Float(step) / 3
                    let height: Float = 0.6 + 0.4 * sin(along * 0.37 + Float(row + word))
                    let sway: Float = 1.6 * sin(along * 1.1)
                    let rise: Float = 5.5 * height * cos(along * 1.1)
                    return SIMD2(x + along + sway, y - rise)
                }
                let isHeading = row == 0
                strokes.append(try bench.ribbon(
                    points, width: isHeading ? 2.6 : 1.4, isHeading ? blue : text
                ))
                x += length + 11
            }
        }
        strokes.append(try bench.line(
            [22, 106], [150, 106], width: 15, [0.4, 0.36, 0, 0.4], role: .highlighter
        ))
        strokes.append(try bench.line(
            [100, 134], [230, 134], width: 15, [0, 0.36, 0.2, 0.4], role: .highlighter
        ))
        strokes.append(try bench.line(
            [140, 98], [140, 142], width: 15, [0.4, 0.1, 0.24, 0.4], role: .highlighter
        ))

        let shading = (0..<900).map { i -> SIMD2<Float> in
            let t = Float(i) / 900
            let sweep: Float = abs((t * 18).truncatingRemainder(dividingBy: 2) - 1)
            let shift: Float = 90 * t + 14 * sweep
            return SIMD2(30 + shift, 270 + 90 * sweep)
        }
        strokes.append(try bench.stamps(
            shading, radii: [2.2, 2.2], opacity: 0.55, tip: BrushTip.pencil.rawValue,
            [0.45, 0.45, 0.48, 1]
        ))
        let wash = (0..<160).map { i -> SIMD2<Float> in
            let angle: Float = Float(i) / 160 * 8.2
            return SIMD2(215 + 34 * cos(angle), 315 + 34 * sin(angle))
        }
        strokes.append(try bench.stamps(
            wash, radii: [16, 16], opacity: 0.5, tip: BrushTip.watercolor.rawValue,
            [0.85, 0.3, 0.2, 1], role: .isolated
        ))
        strokes.append(try bench.line([160, 375], [275, 255], width: 5, blue))
        return strokes
    }

    // MARK: - Reference

    /// Premultiplied forms of the blend modes, as in `fragment_dual_compositor`.
    private func blend(
        _ mode: InkCompositeMode, base: SIMD4<Float>, stroke: SIMD4<Float>
    ) -> SIMD4<Float> {
        let baseRest = base * (1 - stroke.w)
        var result: SIMD4<Float>
        switch mode {
        case .erase: return baseRest
        case .sourceOver: result = stroke + baseRest
        case .multiply: result = stroke * (1 - base.w) + baseRest + stroke * base
        case .screen: result = stroke + base - stroke * base
        }
        result.w = stroke.w + baseRest.w
        return result
    }

    private func assertClose(
        _ actual: SIMD4<Float>, _ expected: SIMD4<Float>, _ message: String,
        line: UInt = #line
    ) {
        XCTAssertLessThan(
            simd_reduce_max(abs(actual - expected)), 3.5 / 255,
            "\(message): \(actual) instead of \(expected)", line: line
        )
    }
}

// MARK: - Fixtures

private struct FixedBudget: BitmapBudget {
    let maxSingleBitmapBytes: Int
}

private final class InkPage: PageInkSource {
    let strokes: [StrokeGeometry]

    init(_ strokes: [StrokeGeometry]) { self.strokes = strokes }

    func strokes(in pageRect: CGRect, plane: InkPlane) -> [StrokeGeometry] {
        strokes.filter { plane.contains($0.role) && $0.bounds.intersects(pageRect) }
    }
}

private extension RenderRegion {
    /// One pixel per point from the top left corner of the page.
    static func page(_ width: Int, _ height: Int) -> RenderRegion {
        RenderRegion(origin: .zero, scale: 1, pixelWidth: width, pixelHeight: height)
    }
}

private struct Bench: Sendable {
    let context: MetalDeviceContext
    let tips: BrushTipAtlas
    let renderer: StrokeRenderer

    init() throws {
        guard let device = MTLCreateSystemDefaultDevice() else {
            throw XCTSkip("No Metal GPU device available on host")
        }
        context = try MetalDeviceContext(
            device: device, shaderBundle: Bundle(for: MetalDeviceContext.self)
        )
        tips = try BrushTipAtlas(device: device)
        renderer = StrokeRenderer(context: context, tips: tips)
    }

    func image(of strokes: [StrokeGeometry], in region: RenderRegion) throws -> Picture {
        try Picture(renderer.image(of: strokes, in: region))
    }

    /// Runs `encode` on a target that already holds `base`.
    func draw(
        _ strokes: [StrokeGeometry], in region: RenderRegion, over base: Picture,
        mode: InkCompositeMode
    ) throws -> Picture {
        let target = try renderer.makeReadableTarget(width: base.width, height: base.height)
        target.replace(
            region: MTLRegionMake2D(0, 0, base.width, base.height), mipmapLevel: 0,
            withBytes: base.bytes, bytesPerRow: base.width * 4
        )
        try renderer.runAndWait { commandBuffer in
            try renderer.encode(
                strokes, in: region, into: target, highlighterMode: mode,
                commandBuffer: commandBuffer
            )
        }
        var pixels = Data(count: base.bytes.count)
        StrokeRenderer.readRows(base.height, of: target, into: &pixels, atRow: 0)
        return Picture(width: base.width, height: base.height, bytes: [UInt8](pixels))
    }

    // `color` is premultiplied everywhere.

    func line(
        _ start: SIMD2<Float>, _ end: SIMD2<Float>, width: Float, _ color: SIMD4<Float>,
        role: InkStrokeRole = .ink
    ) throws -> StrokeGeometry {
        try ribbon([start, end], width: width, color, role: role)
    }

    /// Expanded triangle list with `edge_dist` -1 / +1 exactly on the borders, as Rust emits it.
    func ribbon(
        _ points: [SIMD2<Float>], width: Float, _ color: SIMD4<Float>, role: InkStrokeRole = .ink
    ) throws -> StrokeGeometry {
        let last = points.count - 1
        let rgba = packed(color)
        func vertex(_ p: SIMD2<Float>, _ edge: Float) -> InkRibbonVertex {
            InkRibbonVertex(
                pos: (p.x, p.y), rgba_packed: rgba, edge_dist: edge, arc_length: 0, flags: 0
            )
        }
        var vertices: [InkRibbonVertex] = []
        var previous: (InkRibbonVertex, InkRibbonVertex)?
        for i in points.indices {
            let tangent = simd_normalize(points[min(i + 1, last)] - points[max(i - 1, 0)])
            let normal = SIMD2<Float>(-tangent.y, tangent.x) * (width / 2)
            let side = (vertex(points[i] + normal, 1), vertex(points[i] - normal, -1))
            if let previous {
                vertices += [previous.0, previous.1, side.0, side.0, previous.1, side.1]
            }
            previous = side
        }
        return try stroke(
            vertices, .ribbon(vertexCount: vertices.count), role: role, around: points,
            reach: SIMD2(repeating: width / 2)
        )
    }

    func stamps(
        _ centres: [SIMD2<Float>], radii: SIMD2<Float>, opacity: Float, tip: UInt16,
        _ color: SIMD4<Float> = [0, 0, 0, 1], role: InkStrokeRole = .ink
    ) throws -> StrokeGeometry {
        let stamps = centres.map { centre in
            StampInstance(
                center: (centre.x, centre.y), size: (radii.x, radii.y), rotation_rad: 0,
                opacity: opacity, rgba_packed: packed(color), texture_slot_and_seed: UInt32(tip)
            )
        }
        return try stroke(
            stamps, .stamps(count: stamps.count, largestRadii: radii, atlasID: tip), role: role,
            around: centres, reach: radii
        )
    }

    private func stroke<T>(
        _ elements: [T], _ content: StrokeGeometry.Content, role: InkStrokeRole,
        around points: [SIMD2<Float>], reach: SIMD2<Float>
    ) throws -> StrokeGeometry {
        let buffer = try XCTUnwrap(elements.withUnsafeBytes { bytes in
            bytes.baseAddress.flatMap {
                context.device.makeBuffer(
                    bytes: $0, length: bytes.count, options: .storageModeShared
                )
            }
        })
        let first = points.first ?? .zero
        let low = points.reduce(first) { simd_min($0, $1) } - reach
        let high = points.reduce(first) { simd_max($0, $1) } + reach
        return StrokeGeometry(
            id: StrokeID(lo: 1, hi: 0), role: role, content: content, buffer: buffer,
            bounds: CGRect(
                x: CGFloat(low.x), y: CGFloat(low.y),
                width: CGFloat(high.x - low.x), height: CGFloat(high.y - low.y)
            )
        )
    }

    private func packed(_ color: SIMD4<Float>) -> UInt32 {
        let bytes = [color.x, color.y, color.z, color.w].map { UInt32(($0 * 255).rounded()) }
        return bytes[0] | bytes[1] << 8 | bytes[2] << 16 | bytes[3] << 24
    }
}

private struct Bounds: Equatable {
    var minX, minY, maxX, maxY: Int
}

/// Premultiplied BGRA8 pixels.
private struct Picture: Sendable {
    let width: Int
    let height: Int
    let bytes: [UInt8]

    init(width: Int, height: Int, bytes: [UInt8]) {
        self.width = width
        self.height = height
        self.bytes = bytes
    }

    init(width: Int, height: Int, rgba: SIMD4<Float>) {
        let pixel = [rgba.z, rgba.y, rgba.x, rgba.w].map { UInt8(($0 * 255).rounded()) }
        self.init(
            width: width, height: height, bytes: (0..<width * height).flatMap { _ in pixel }
        )
    }

    init(_ image: CGImage) throws {
        let data = try XCTUnwrap(image.dataProvider?.data) as Data
        XCTAssertEqual(image.alphaInfo, .premultipliedFirst)
        XCTAssertEqual(image.bytesPerRow, image.width * 4)
        XCTAssertEqual(data.count, image.width * image.height * 4)
        self.init(width: image.width, height: image.height, bytes: [UInt8](data))
    }

    /// The same mix of empty, opaque and translucent pixels in every run.
    static func randomPremultiplied(width: Int, height: Int, seed: UInt32) -> Picture {
        var state = seed
        func next(below limit: UInt32) -> UInt32 {
            state = state &* 1_664_525 &+ 1_013_904_223
            return (state >> 8) % limit
        }
        var bytes: [UInt8] = []
        for _ in 0..<width * height {
            let alpha: UInt32 = switch next(below: 4) {
            case 0: 0
            case 1: 255
            default: next(below: 256)
            }
            for _ in 0..<3 { bytes.append(UInt8(next(below: alpha + 1))) }
            bytes.append(UInt8(alpha))
        }
        return Picture(width: width, height: height, bytes: bytes)
    }

    func rgba(_ x: Int, _ y: Int) -> SIMD4<Float> {
        let i = (y * width + x) * 4
        let raw = SIMD4<Float>(
            Float(bytes[i + 2]), Float(bytes[i + 1]), Float(bytes[i]), Float(bytes[i + 3])
        )
        return raw / 255
    }

    /// Smallest box around everything that is not empty.
    var inkBounds: Bounds? {
        var bounds: Bounds?
        for y in 0..<height {
            for x in 0..<width where bytes[(y * width + x) * 4 + 3] > 0 {
                let old = bounds ?? Bounds(minX: x, minY: y, maxX: x, maxY: y)
                bounds = Bounds(
                    minX: min(old.minX, x), minY: old.minY, maxX: max(old.maxX, x), maxY: y
                )
            }
        }
        return bounds
    }
}
