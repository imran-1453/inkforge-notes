import InkCoreFFI
import Metal
import simd
import UIKit
import XCTest
@testable import InkForgeApp

/// Renders every shader family offscreen, checks real pixel values and attaches pictures.
final class ShaderRenderTests: XCTestCase {
    override class func setUp() {
        super.setUp()
        // Metal API validation: a wrong or missing binding stops the test run instead of drawing
        // garbage. Takes effect when set before the process creates its first device.
        setenv("METAL_DEVICE_WRAPPER_TYPE", "1", 1)
    }

    // MARK: - 1. Spec acceptance tests

    func testPaperShaderAgainstTemplateReference() throws {
        let gpu = try GPU()
        let colors: [SIMD4<Float>] = [
            .zero, [0, 0, 0, 0.25], [0, 0, 0, 1], [1, 1, 1, 1], [0.5, 0.5, 0.5, 1],
            [1, 0, 0, 1], [0, 0.3, 1, 1], [0, 0.7, 0.2, 1], [0.5, 0.47, 0.27, 0.5],
            SIMD4(18, 22, 31, 255) / 255, [0, 1, 0, 1], [0, 0, 1, 1]
        ]
        var input = Picture(width: colors.count, height: 1, rgba: .zero)
        input.bytes = colors.flatMap { Picture(width: 1, height: 1, rgba: $0).bytes }
        let texture = try gpu.texture(input)
        func render(_ mode: PaperMode, warmth: Float = 0) throws -> Picture {
            let descriptor = MTLRenderPipelineDescriptor()
            let library = try gpu.context.requireDefaultLibrary()
            descriptor.vertexFunction = library.makeFunction(name: "vertex_fullscreen_triangle")
            let constants = MTLFunctionConstantValues()
            var value = mode.rawValue
            constants.setConstantValue(&value, type: .uint, index: InkFunctionConstantIndex.paperMode)
            descriptor.fragmentFunction = try library.makeFunction(
                name: "fragment_smart_dark_mode", constantValues: constants
            )
            descriptor.colorAttachments[0].pixelFormat = .bgra8Unorm
            let pipeline = try gpu.device.makeRenderPipelineState(descriptor: descriptor)
            return try gpu.render(input.width, 1) { encoder in
                var warmth = warmth
                encoder.setRenderPipelineState(pipeline)
                encoder.setFragmentTexture(texture, index: 0)
                encoder.setFragmentBytes(&warmth, length: MemoryLayout<Float>.size, index: 1)
                encoder.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3)
            }
        }
        XCTAssertEqual(try render(.original).bytes, input.bytes)
        let cream = try render(.original, warmth: 1)
        XCTAssertEqual(cream.rgba(3, 0), SIMD4(255, 254, 234, 255) / 255)
        let output = try render(.dark)
        XCTAssertEqual(output.rgba(0, 0), .zero)
        XCTAssertEqual(output.rgba(2, 0), SIMD4(234, 236, 239, 255) / 255)
        XCTAssertEqual(output.rgba(3, 0), SIMD4(20, 22, 26, 255) / 255)
        XCTAssertEqual(output.rgba(9, 0), output.rgba(2, 0), "The default Black Fountain Pen")
        let marker = try render(.marker)
        for x in 1..<input.width {
            let src = input.rgba(x, 0)
            let alpha = Double(src.w)
            let rgb = SIMD3<Double>(Double(src.x), Double(src.y), Double(src.z)) / alpha
            let actual = (x == 8 ? marker : output).rgba(x, 0)
            let result = SIMD3<Double>(Double(actual.x), Double(actual.y), Double(actual.z))
            let reference = PaperTone.darkRGB(rgb, marker: x == 8)
            XCTAssertEqual(actual.w, src.w)
            XCTAssertLessThan(simd_reduce_max(simd_abs(result - reference * alpha)), 3.0 / 255)
            if x >= 5 && x != 9 {
                let a = PaperTone.lab(rgb)
                let b = PaperTone.lab(result / alpha)
                let angle = atan2(a.y * b.z - a.z * b.y, a.y * b.y + a.z * b.z)
                XCTAssertLessThan(abs(angle) * 180 / .pi, 2, "sample \(x)")
            }
        }
    }

    func testIsBitmapAllBlackRespectsRowStride() {
        var bytes = [UInt8](repeating: 0, count: 512 * 100)
        for y in 0..<100 {
            bytes[y * 512 + 400] = 99
            for x in 0..<100 { bytes[y * 512 + 4 * x + 3] = 255 }
        }
        func black() -> Bool {
            bytes.withUnsafeBytes {
                BlackFrameGuard.isBitmapAllBlack($0, width: 100, height: 100, bytesPerRow: 512)
            }
        }
        XCTAssertTrue(black())
        bytes[99 * 512 + 99 * 4 + 2] = 1
        XCTAssertFalse(black())
    }

    func testHighlighterNoAlphaBuildup() throws {
        let gpu = try GPU()
        let yellow = packed(255, 224, 0, alpha: 0.35)
        // A loop that crosses itself at (80, 60).
        let loop: [SIMD2<Float>] = [
            [20, 20], [80, 60], [140, 100], [150, 60], [140, 20], [80, 60], [20, 100]
        ]
        let vertices = ribbon(loop, width: 18, rgba: yellow)

        let active = try gpu.render(160, 120) {
            try gpu.draw(.ribbon(.ribbon), blend: .maximum, vertices, page: [160, 120], on: $0)
        }
        XCTAssertEqual(active.rgba(80, 60).w, 0.35, accuracy: 0.01, "crossing")
        XCTAssertEqual(active.rgba(50, 40).w, 0.35, accuracy: 0.01, "single pass")
        XCTAssertEqual(active.rgba(5, 60).w, 0)

        // The same loop drawn with normal blending does build up, so the crossing is real.
        let buildup = try gpu.render(160, 120) {
            try gpu.draw(.ribbon(.ribbon), vertices, page: [160, 120], on: $0)
        }
        XCTAssertGreaterThan(buildup.rgba(80, 60).w, 0.5)

        // Over white paper with black text, and over a transparent page.
        let paper = try gpu.render(160, 120, clear: [1, 1, 1, 1]) { encoder in
            for x in stride(from: Float(30), to: 140, by: 14) {
                let line = self.ribbon([[x, 10], [x, 110]], width: 4, rgba: 0xFF00_0000)
                try gpu.draw(.ribbon(.ribbon), line, page: [160, 120], on: encoder)
            }
        }
        let onPaper = try gpu.composite(.multiply, base: paper, stroke: active)
        XCTAssertLessThan(onPaper.rgba(30, 26).max3, 0.02, "black text stays black")
        let clear = try gpu.render(160, 120) { _ in }
        let onClear = try gpu.composite(.multiply, base: clear, stroke: active)
        attach("02-highlighter-paper-and-transparent", [onPaper, onClear], scale: 3)
    }

    func testDualCompositorNullActiveFastPath() throws {
        let gpu = try GPU()
        var random = SeededRandom(seed: 7)
        let base = Picture.randomPremultiplied(width: 683, height: 511, using: &random)
        for mode in InkCompositeMode.allCases {
            let result = try gpu.composite(mode, base: base, stroke: nil)
            XCTAssertTrue(result.bytes == base.bytes, "\(mode) changed the page without a stroke")
        }
    }

    func testLargeStampExceeding511PxUsesInstancedQuad() throws {
        let gpu = try GPU()
        let shader = InkShader.stamp(radii: [60, 60], zoomScale: 6, textured: true)
        XCTAssertEqual(shader, .instancedStamp(textured: true))
        XCTAssertEqual(
            InkShader.stamp(radii: [42.5, 42.5], zoomScale: 6, textured: true),
            .pointStamp(textured: true)
        )

        let solid = try gpu.alphaTexture(edge: 16) { _, _ in 1 }
        let picture = try gpu.render(760, 760) {
            try gpu.draw(
                shader, [self.stamp([380 / 6, 380 / 6], radius: 60)],
                page: [760, 760], zoom: 6, texture: solid, on: $0
            )
        }
        XCTAssertEqual(picture.inkBounds, Bounds(minX: 20, minY: 20, maxX: 739, maxY: 739))
        XCTAssertEqual(picture.rgba(20, 20).w, 1, "corner is not cut")
        XCTAssertEqual(picture.rgba(739, 739).w, 1, "corner is not cut")
    }

    func testRibbonFwidthAAZeroJaggies() throws {
        let gpu = try GPU()
        let thin = ribbon([[4, 4], [36, 36]], width: 1.5, rgba: 0xFF00_0000)
        let thinPicture = try gpu.render(40, 40) {
            try gpu.draw(.ribbon(.ribbon), thin, page: [40, 40], on: $0)
        }
        for i in 8..<32 {
            XCTAssertGreaterThan(thinPicture.rgba(i, i).w, 0.95, "centre at \(i)")
            for side in [thinPicture.rgba(i + 1, i).w, thinPicture.rgba(i, i + 1).w] {
                XCTAssertEqual(side, 0.54, accuracy: 0.05, "edge pixel at \(i)")
            }
        }

        let wide = ribbon([[10, 10], [70, 70]], width: 12, rgba: 0xFF00_0000)
        let widePicture = try gpu.render(80, 80) {
            try gpu.draw(.ribbon(.ribbon), wide, page: [80, 80], on: $0)
        }
        let shallow = ribbon([[2, 14], [38, 26]], width: 9, rgba: 0xFF00_0000)
        let shallowPicture = try gpu.render(40, 40) {
            try gpu.draw(.ribbon(.ribbon), shallow, page: [40, 40], on: $0)
        }
        attach(
            "01-ribbon-close-up",
            [thinPicture, widePicture.cropped(x: 20, y: 20, 40, 40), shallowPicture],
            scale: 10, paper: [1, 1, 1]
        )
    }

    /// Compiles the real header and lets the GPU echo two consecutive 56-byte vertices.
    func testInkVertexConsecutiveTwoVertexStrideParity() throws {
        let gpu = try GPU()
        let vertices = [
            InkVertex(
                pos: (1, 2), normal: (3, 4), uv: (5, 6), color: (0.1, 0.2, 0.3, 0.4),
                width: 7, arc_length: 8, edge_aa: -1, brush_flags: 0xDEAD_BEEF
            ),
            InkVertex(
                pos: (11, 12), normal: (13, 14), uv: (15, 16), color: (0.5, 0.6, 0.7, 0.8),
                width: 17, arc_length: 18, edge_aa: 1, brush_flags: 0x0000_000B
            )
        ]
        let header = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .appendingPathComponent("../../InkForgeApp/Metal/ShaderTypes.h")
        guard let types = try? String(contentsOf: header, encoding: .utf8) else {
            throw XCTSkip("Sources are readable from the simulator only")
        }
        let source = types + """

        kernel void echo(const device InkVertex* verts [[buffer(0)]],
                         device uint* out [[buffer(1)]], uint i [[thread_position_in_grid]]) {
            InkVertex v = verts[i];
            device uint* o = out + i * 14;
            o[0] = as_type<uint>(v.pos[0]); o[1] = as_type<uint>(v.pos[1]);
            o[2] = as_type<uint>(v.normal[0]); o[3] = as_type<uint>(v.normal[1]);
            o[4] = as_type<uint>(v.uv[0]); o[5] = as_type<uint>(v.uv[1]);
            for (uint c = 0; c < 4; c++) { o[6 + c] = as_type<uint>(v.color[c]); }
            o[10] = as_type<uint>(v.width); o[11] = as_type<uint>(v.arc_length);
            o[12] = as_type<uint>(v.edge_aa); o[13] = v.brush_flags;
        }
        """
        let library = try gpu.device.makeLibrary(source: source, options: nil)
        let function = try XCTUnwrap(library.makeFunction(name: "echo"))
        let pipeline = try gpu.device.makeComputePipelineState(function: function)
        let input = try gpu.buffer(vertices)
        let output = try gpu.buffer([UInt32](repeating: 0, count: 28))

        let commands = try XCTUnwrap(gpu.context.commandQueue.makeCommandBuffer())
        let encoder = try XCTUnwrap(commands.makeComputeCommandEncoder())
        encoder.setComputePipelineState(pipeline)
        encoder.setBuffer(input, offset: 0, index: 0)
        encoder.setBuffer(output, offset: 0, index: 1)
        encoder.dispatchThreadgroups(
            MTLSize(width: 2, height: 1, depth: 1),
            threadsPerThreadgroup: MTLSize(width: 1, height: 1, depth: 1)
        )
        encoder.endEncoding()
        commands.commit()
        commands.waitUntilCompleted()

        let sent = vertices.withUnsafeBytes { Array($0.bindMemory(to: UInt32.self)) }
        let echoed = Array(UnsafeBufferPointer(
            start: output.contents().assumingMemoryBound(to: UInt32.self), count: 28
        ))
        XCTAssertEqual(echoed, sent)
        XCTAssertEqual(echoed[13], 0xDEAD_BEEF)
        XCTAssertEqual(echoed[27], 0x0000_000B)
    }

    // MARK: - 2. Edge falloff

    /// Compares ribbons with the exact area each pixel shares with the ideal line, and measures
    /// how wide they look. Pixels centred outside the geometry are never drawn, so a line may
    /// miss up to about 0.6 px of width at an unlucky position.
    func testRibbonWidthMatchesTruePixelCoverage() throws {
        let gpu = try GPU()
        var report = "true px | angle | measured px at 8 sub-pixel offsets | mean\n"
        for width: Float in [1.5, 2, 3] {
            for degrees: Float in [0, 17, 30, 45, 73, 90] {
                let angle = degrees * .pi / 180
                let along = SIMD2<Float>(cos(angle), sin(angle))
                let across = SIMD2<Float>(-along.y, along.x)
                var measured: [Float] = []
                for step in 0..<8 {
                    let centre = SIMD2<Float>(20, 20) + across * (Float(step) / 8 + 0.03)
                    let line = ribbon(
                        [centre - along * 60, centre + along * 60], width: width, rgba: 0xFF00_0000
                    )
                    let picture = try gpu.render(40, 40) {
                        try gpu.draw(.ribbon(.ribbon), line, page: [40, 40], on: $0)
                    }
                    var ink: Float = 0
                    var trueInk: Float = 0
                    var worst: Float = 0
                    for y in 0..<40 {
                        for x in 0..<40 {
                            let pixel = SIMD2<Float>(Float(x), Float(y)) + 0.5
                            let distance = simd_dot(pixel - centre, across)
                            let truth = areaInside(width / 2 - distance, normal: across)
                                + areaInside(width / 2 + distance, normal: across) - 1
                            let alpha = picture.rgba(x, y).w
                            ink += alpha
                            trueInk += truth
                            if abs(distance) < width / 2 - 0.01 {
                                worst = max(worst, abs(alpha - truth))
                            } else if abs(distance) > width / 2 + 0.01 {
                                XCTAssertEqual(alpha, 0)
                            }
                        }
                    }
                    let name = "\(width) px at \(degrees) degrees, offset \(step)/8"
                    // The linear ramp differs from the exact area of a square pixel by up to
                    // 0.043 at 45 degrees.
                    XCTAssertLessThan(worst, 0.07, name)
                    measured.append(width * ink / trueInk)
                    XCTAssertEqual(measured[step], width - 0.25, accuracy: 0.35, name)
                }
                let mean = measured.reduce(0, +) / 8
                XCTAssertEqual(mean, width - 0.25, accuracy: 0.06, "\(width) px at \(degrees) degrees")
                let list = measured.map { String(format: "%.2f", $0) }.joined(separator: " ")
                report += String(format: "%.1f | %2.0f | ", width, degrees) + list
                    + String(format: " | %.2f\n", mean)
            }
        }
        let table = XCTAttachment(data: Data(report.utf8), uniformTypeIdentifier: "public.plain-text")
        table.name = "01-line-widths"
        table.lifetime = .keepAlways
        add(table)
    }

    /// Known limit: Rust ends the geometry on the border, so a line thinner than a pixel is drawn
    /// only where it covers a pixel centre. When Rust emits a wider strip, this test must change.
    func testLinesThinnerThanAPixelDropOutBetweenPixelCentres() throws {
        let gpu = try GPU()
        func ink(width: Float, centre: Float) throws -> Float {
            let line = ribbon([[centre, -5], [centre, 25]], width: width, rgba: 0xFF00_0000)
            let picture = try gpu.render(20, 20) {
                try gpu.draw(.ribbon(.ribbon), line, page: [20, 20], on: $0)
            }
            return (0..<20).reduce(0) { $0 + picture.rgba($1, 10).w }
        }
        let offsets = (0..<8).map { 10 + (Float($0) + 0.5) / 8 }
        let half = try offsets.map { try ink(width: 0.5, centre: $0) }
        XCTAssertEqual(half.filter { $0 == 0 }.count, 4, "a 0.5 px line misses every second position")
        XCTAssertEqual(half.max() ?? 0, 0.69, accuracy: 0.03)
        XCTAssertEqual(half.reduce(0, +) / 8, 0.31, accuracy: 0.02, "true width is 0.5 px")
        for centre in offsets {
            XCTAssertGreaterThan(try ink(width: 1, centre: centre), 0.5, "1 px lines never vanish")
        }
    }

    // MARK: - 3. Compositing

    /// Compares every mode with the textbook formula on straight colours.
    func testCompositorMatchesReferenceFormulas() throws {
        let gpu = try GPU()
        var random = SeededRandom(seed: 42)
        let base = Picture.randomPremultiplied(width: 32, height: 32, using: &random)
        let stroke = Picture.randomPremultiplied(width: 32, height: 32, using: &random)
        for mode in InkCompositeMode.allCases {
            let result = try gpu.composite(mode, base: base, stroke: stroke)
            var worst: Float = 0
            for y in 0..<32 {
                for x in 0..<32 {
                    let expected = reference(mode, base: base.rgba(x, y), stroke: stroke.rgba(x, y))
                    worst = max(worst, simd_reduce_max(abs(result.rgba(x, y) - expected)))
                }
            }
            XCTAssertLessThan(worst, 2.5 / 255, "\(mode)")
        }
    }

    func testMultiplyKeepsHighlighterColourOnTransparentBase() throws {
        let gpu = try GPU()
        let stroke = Picture(width: 4, height: 4, rgba: [0.35, 0.3, 0, 0.35])
        let clear = Picture(width: 4, height: 4, rgba: .zero)
        let result = try gpu.composite(.multiply, base: clear, stroke: stroke).rgba(1, 1)
        XCTAssertLessThan(simd_reduce_max(abs(result - stroke.rgba(1, 1))), 1.5 / 255)
        XCTAssertGreaterThan(result.x, 0.3, "must not turn black")
    }

    func testScreenHighlighterBrightensDarkPaper() throws {
        let gpu = try GPU()
        let dark = Picture(width: 160, height: 120, rgba: [0.11, 0.11, 0.13, 1])
        let light = Picture(width: 160, height: 120, rgba: [1, 1, 1, 1])
        let line = ribbon(
            [[15, 60], [145, 60]], width: 40, rgba: packed(255, 224, 0, alpha: 0.35)
        )
        let active = try gpu.render(160, 120) {
            try gpu.draw(.ribbon(.ribbon), blend: .maximum, line, page: [160, 120], on: $0)
        }
        let screened = try gpu.composite(.screen, base: dark, stroke: active)
        let multiplied = try gpu.composite(.multiply, base: dark, stroke: active)
        XCTAssertGreaterThan(screened.rgba(80, 60).x, 0.4)
        XCTAssertGreaterThanOrEqual(screened.rgba(80, 60).z, dark.rgba(80, 60).z - 1.5 / 255)
        XCTAssertLessThanOrEqual(multiplied.rgba(80, 60).x, dark.rgba(80, 60).x)
        let onLight = try gpu.composite(.multiply, base: light, stroke: active)
        attach("03-multiply-light-multiply-dark-screen-dark", [onLight, multiplied, screened], scale: 2)
    }

    func testEraserMaskAccumulatesAndIsSubtracted() throws {
        let gpu = try GPU()
        let page: SIMD2<Float> = [160, 120]
        let ink = try gpu.render(160, 120) { encoder in
            for y in stride(from: Float(15), to: 110, by: 15) {
                let line = self.ribbon([[10, y], [150, y]], width: 7, rgba: self.packed(20, 60, 160))
                try gpu.draw(.ribbon(.ribbon), line, page: page, on: encoder)
            }
        }
        let path: [SIMD2<Float>] = [[30, 10], [80, 60], [130, 110], [130, 10], [80, 60], [30, 110]]
        let eraser = ribbon(path, width: 22, rgba: 0xFFFF_FFFF)
        let mask = try gpu.render(160, 120) {
            try gpu.draw(.ribbon(.ribbon), blend: .maximum, eraser, page: page, on: $0)
        }
        XCTAssertEqual(mask.rgba(80, 60).w, 1, "the mask must reach a cleared texture")

        let preview = try gpu.composite(.erase, base: ink, stroke: mask)
        XCTAssertEqual(ink.rgba(80, 60).w, 1)
        XCTAssertEqual(preview.rgba(80, 60), .zero)
        XCTAssertEqual(preview.rgba(12, 60), ink.rgba(12, 60), "ink outside the eraser is untouched")
        let ghost = try gpu.composite(
            .erase, base: ink, stroke: mask, style: StrokeStyleUniforms(activeOpacity: 0.6)
        )
        XCTAssertEqual(ghost.rgba(80, 60).w, 0.4, accuracy: 0.01)

        // Baking straight into the page gives the picture the preview promised.
        let baked = try gpu.render(160, 120, over: ink) {
            try gpu.draw(.ribbon(.ribbon), blend: .destinationOut, eraser, page: page, on: $0)
        }
        XCTAssertLessThan(baked.largestDifference(to: preview, ignoring: { x, y in
            // The two passes over the crossing's soft border multiply instead of taking the maximum.
            mask.rgba(x, y).w > 0 && mask.rgba(x, y).w < 1
        }), 1.5 / 255)
        attach("08-erase-ink-preview-ghost", [ink, preview, ghost], scale: 2)
    }

    // MARK: - 4. Stamps

    func testPointAndInstancedStampsRotateTheSameWay() throws {
        let gpu = try GPU()
        let arrow = try gpu.alphaTexture(edge: 256, arrowTip)
        for angle: Float in [0, .pi / 6, .pi / 2, 2.5, -1] {
            let instance = stamp([150, 150], radius: 120, rotation: angle)
            func draw(_ shader: InkShader) throws -> Picture {
                try gpu.render(300, 300) {
                    try gpu.draw(shader, [instance], page: [300, 300], texture: arrow, on: $0)
                }
            }
            let point = try draw(.pointStamp(textured: true))
            let quad = try draw(.instancedStamp(textured: true))
            // The arrow head lies at +x on the tip; positive angles turn it clockwise on screen.
            func alpha(_ picture: Picture, _ u: Float, _ v: Float) -> Float {
                let x = 150 + 120 * (u * cos(angle) - v * sin(angle))
                let y = 150 + 120 * (u * sin(angle) + v * cos(angle))
                return picture.rgba(Int(x), Int(y)).w
            }
            for picture in [point, quad] {
                XCTAssertGreaterThan(alpha(picture, 0.6, 0), 0.95, "head at \(angle)")
                XCTAssertGreaterThan(alpha(picture, -0.1, 0.5), 0.95, "dot at \(angle)")
                XCTAssertEqual(alpha(picture, -0.1, -0.5), 0.25, accuracy: 0.02, "mirrored")
            }
            XCTAssertLessThan(point.largestDifference(to: quad), 0.06, "paths differ at \(angle)")
        }

        // Zooming across the 511 px limit switches the path but not the picture.
        var panels: [Picture] = []
        for zoom: Float in [5.0, 5.2] {
            let shader = InkShader.stamp(radii: [50, 50], zoomScale: zoom, textured: true)
            XCTAssertEqual(shader, zoom == 5 ? .pointStamp(textured: true) : .instancedStamp(textured: true))
            let centre = 270 / zoom
            panels.append(try gpu.render(540, 540) {
                try gpu.draw(
                    shader, [self.stamp([centre, centre], radius: 50, rotation: .pi / 6)],
                    page: [540, 540], zoom: zoom, texture: arrow, on: $0
                )
            })
        }
        // Compare both at the same places on the tip; the flipped tip shows what a turn would cost.
        var difference: Float = 0
        var flipped: Float = 0
        let c: Float = cos(.pi / 6)
        let s: Float = sin(.pi / 6)
        for row in 0..<100 {
            for column in 0..<100 {
                let u = (Float(column) + 0.5) / 50 - 1
                let v = (Float(row) + 0.5) / 50 - 1
                func alpha(_ panel: Int, _ v: Float) -> Float {
                    let radius: Float = panel == 0 ? 250 : 260
                    let turned = SIMD2<Float>(u * c - v * s, u * s + v * c)
                    let at = turned * radius + 270
                    guard at.min() >= 0, at.max() < 540 else { return 0 }
                    return panels[panel].rgba(Int(at.x), Int(at.y)).w
                }
                difference += abs(alpha(0, v) - alpha(1, v)) / 10_000
                flipped += abs(alpha(0, v) - alpha(1, -v)) / 10_000
            }
        }
        XCTAssertLessThan(difference, 0.01, "500 px point against 520 px quad")
        XCTAssertGreaterThan(flipped, 0.02)
        attach("04-rotated-stamp-500px-point-520px-quad", panels)
    }

    func testUntexturedAndNonSquareStampsUseTheDisc() throws {
        let gpu = try GPU()
        let shader = InkShader.stamp(radii: [60, 60], zoomScale: 6, textured: false)
        XCTAssertEqual(shader, .instancedStamp(textured: false))
        let large = try gpu.render(760, 760) {
            try gpu.draw(
                shader, [self.stamp([380 / 6, 380 / 6], radius: 60)],
                page: [760, 760], zoom: 6, on: $0
            )
        }
        XCTAssertEqual(large.rgba(380, 380).w, 1)
        XCTAssertEqual(large.rgba(24, 24).w, 0, "a disc, not a square")
        XCTAssertEqual(large.rgba(22, 380).w, 1)
        XCTAssertEqual(large.rgba(18, 380).w, 0)

        // A round disc looks the same on both paths.
        let small = [stamp([30, 30], radius: 20)]
        let point = try gpu.render(60, 60) {
            try gpu.draw(.pointStamp(textured: false), small, page: [60, 60], on: $0)
        }
        let quad = try gpu.render(60, 60) {
            try gpu.draw(.instancedStamp(textured: false), small, page: [60, 60], on: $0)
        }
        XCTAssertLessThan(point.largestDifference(to: quad), 0.06)

        // Different radii cannot be a point sprite, however small.
        let ovalShader = InkShader.stamp(radii: [40, 12], zoomScale: 1, textured: false)
        XCTAssertEqual(ovalShader, .instancedStamp(textured: false))
        let oval = try gpu.render(120, 120) {
            try gpu.draw(
                ovalShader, [self.stamp([60, 60], radii: [40, 12], rotation: .pi / 2)],
                page: [120, 120], on: $0
            )
        }
        XCTAssertEqual(oval.rgba(60, 25).w, 1, "long side turned to vertical")
        XCTAssertEqual(oval.rgba(25, 60).w, 0)
        attach("05-discs-point-quad-oval", [point, quad, oval], scale: 4)
    }

    /// The ink of a dot must equal its area wherever it falls between the pixels.
    func testSmallDiscInkMatchesItsAreaAtAnySubPixelPosition() throws {
        let gpu = try GPU()
        let positions: [SIMD2<Float>] = [
            [6, 6], [6.5, 6.5], [6.25, 6.1], [6.5, 6], [6.8, 6.35], [6.37, 6.62]
        ]
        for diameter: Float in [0.5, 1, 2, 3, 5] {
            let area = Float.pi * diameter * diameter / 4
            for position in positions {
                let dot = [stamp(position, radius: diameter / 2)]
                let shaders: [InkShader] = diameter < 2
                    ? [.pointStamp(textured: false)]
                    : [.pointStamp(textured: false), .instancedStamp(textured: false)]
                for shader in shaders {
                    let picture = try gpu.render(12, 12) {
                        try gpu.draw(shader, dot, page: [12, 12], on: $0)
                    }
                    let ink = (0..<144).reduce(Float(0)) { $0 + picture.rgba($1 % 12, $1 / 12).w }
                    XCTAssertEqual(
                        ink, area, accuracy: 0.15 * area, "\(shader), \(diameter) px at \(position)"
                    )
                }
            }
        }
    }

    /// A stamp whose centre lies outside the target but whose disc reaches in.
    func testStampCentredOutsideTheTargetIsStillDrawn() throws {
        let gpu = try GPU()
        let outside: [SIMD2<Float>] = [[-6, 30], [66, 30], [30, -6], [30, 66]]
        for centre in outside {
            let inside = simd_clamp(centre, SIMD2(repeating: 2), SIMD2(repeating: 57))
            for shader in [InkShader.instancedStamp(textured: false), .pointStamp(textured: false)] {
                let picture = try gpu.render(60, 60) {
                    try gpu.draw(shader, [self.stamp(centre, radius: 20)], page: [60, 60], on: $0)
                }
                XCTAssertEqual(picture.rgba(Int(inside.x), Int(inside.y)).w, 1, "\(shader) at \(centre)")
            }
        }
    }

    func testMulticolourStampKeepsTextureColours() throws {
        let gpu = try GPU()
        let texture = try gpu.texture(Picture(width: 8, height: 8, rgba: [0.5, 0.25, 0, 0.5]))
        var instance = stamp([10, 10], radius: 8, rgba: 0xFF00_0000)
        for (flag, expected) in [
            (UInt32(0x8000), SIMD4<Float>(0.5, 0.25, 0, 0.5)), (0, SIMD4<Float>(0, 0, 0, 0.5))
        ] {
            instance.texture_slot_and_seed = flag
            for shader in [InkShader.pointStamp(textured: true), .instancedStamp(textured: true)] {
                let picture = try gpu.render(20, 20) {
                    try gpu.draw(shader, [instance], page: [20, 20], texture: texture, on: $0)
                }
                let difference = simd_reduce_max(abs(picture.rgba(10, 10) - expected))
                XCTAssertLessThan(difference, 1.5 / 255, "\(shader) flag \(flag)")
            }
        }
    }

    // MARK: - 5. Brush tips

    func testBrushTipsAreDistinctAndEmptyOutsideTheCircle() throws {
        let gpu = try GPU()
        let atlas = try BrushTipAtlas(device: gpu.device)
        XCTAssertNil(atlas.texture(forAtlasID: 0))
        XCTAssertNil(atlas.texture(forAtlasID: 4))

        var levels: [[UInt8]] = []
        var panels: [Picture] = []
        for tip in BrushTip.allCases {
            let texture = try XCTUnwrap(atlas.texture(forAtlasID: tip.rawValue))
            XCTAssertLessThanOrEqual(texture.allocatedSize, 64 * 1024, "\(tip)")
            let edge = texture.width
            var bytes = [UInt8](repeating: 0, count: edge * edge)
            texture.getBytes(
                &bytes, bytesPerRow: edge, from: MTLRegionMake2D(0, 0, edge, edge), mipmapLevel: 0
            )
            for y in 0..<edge {
                for x in 0..<edge {
                    let offset = SIMD2<Float>(Float(x), Float(y)) + 0.5 - Float(edge) / 2
                    if simd_length(offset) >= Float(edge) / 2 {
                        XCTAssertEqual(bytes[y * edge + x], 0, "\(tip) at \(x), \(y)")
                    }
                }
            }
            XCTAssertGreaterThan(bytes.max() ?? 0, 200, "\(tip) is too faint")
            levels.append(bytes)
            panels.append(try gpu.render(320, 320) {
                try gpu.draw(
                    .pointStamp(textured: true),
                    [self.stamp([160, 160], radius: 150, rgba: self.packed(40, 44, 60))],
                    page: [320, 320], texture: texture, on: $0
                )
            })
        }
        for (first, second) in [(0, 1), (0, 2), (1, 2)] {
            let total = zip(levels[first], levels[second]).reduce(0) { $0 + abs(Int($1.0) - Int($1.1)) }
            XCTAssertGreaterThan(total / levels[first].count, 12, "tips \(first) and \(second)")
        }
        // Graphite is grainy, the soft brush is not: compare the average step between texels.
        func roughness(_ bytes: [UInt8]) -> Int {
            zip(bytes, bytes.dropFirst()).reduce(0) { $0 + abs(Int($1.0) - Int($1.1)) }
        }
        XCTAssertGreaterThan(roughness(levels[0]), 3 * roughness(levels[2]))

        let again = try BrushTipAtlas(device: gpu.device)
        let repeated = try XCTUnwrap(again.texture(forAtlasID: BrushTip.pencil.rawValue))
        var bytes = [UInt8](repeating: 0, count: levels[0].count)
        repeated.getBytes(
            &bytes, bytesPerRow: repeated.width,
            from: MTLRegionMake2D(0, 0, repeated.width, repeated.height), mipmapLevel: 0
        )
        XCTAssertTrue(bytes == levels[0], "tips must be deterministic")
        attach("06-brush-tips-pencil-watercolor-soft", panels)
    }

    // MARK: - 6. Ephemeral overlay

    func testLaserAndPredictedTail() throws {
        let gpu = try GPU()
        let page: SIMD2<Float> = [320, 80]
        let path = (0...60).map { i -> SIMD2<Float> in
            let t = Float(i) / 60
            return [20 + 280 * t, 40 + 18 * sin(t * 7)]
        }
        // Rust fades the trail by lowering the vertex alpha towards the tail.
        let trail = ribbon(path, width: 22) { self.packed(255, 48, 48, alpha: 0.1 + 0.9 * $0) }
        let laser = try gpu.render(320, 80) {
            try gpu.draw(
                .ephemeral(debugPredictedTint: false), trail, page: page,
                style: StrokeStyleUniforms(laserCoreRatio: 0.42), on: $0
            )
        }
        let head = path[58]
        let core = laser.rgba(Int(head.x), Int(head.y))
        XCTAssertGreaterThan(core.min3, 0.85, "white-hot core")
        let glow = laser.rgba(Int(head.x), Int(head.y + 7))
        XCTAssertGreaterThan(glow.x, 2 * glow.y, "red glow")
        XCTAssertLessThan(laser.rgba(Int(path[3].x), Int(path[3].y)).w, 0.3, "tail has faded")

        let ink = ribbon(path, width: 10, rgba: packed(20, 60, 160))
        func tail(tint: Bool) throws -> Picture {
            try gpu.render(320, 80) {
                try gpu.draw(.ephemeral(debugPredictedTint: tint), ink, page: page, on: $0)
            }
        }
        let plain = try tail(tint: false)
        let tinted = try tail(tint: true)
        let normal = try gpu.render(320, 80) {
            try gpu.draw(.ribbon(.ribbon), ink, page: page, on: $0)
        }
        XCTAssertTrue(plain.bytes == normal.bytes, "the predicted tail must match the real ink")
        for picture in [laser, tinted] {
            for y in 0..<80 {
                for x in 0..<320 {
                    let colour = picture.rgba(x, y)
                    XCTAssertLessThanOrEqual(colour.max3, colour.w + 1.5 / 255, "not premultiplied")
                }
            }
        }
        // A white core disappears on white paper, so the caller tints it there.
        let tintedCore = try gpu.render(320, 80) {
            try gpu.draw(
                .ephemeral(debugPredictedTint: false), trail, page: page,
                style: StrokeStyleUniforms(laserCoreRatio: 0.42, laserCoreColor: [1, 0.55, 0.55, 1]),
                on: $0
            )
        }
        attach("07-laser-on-light-paper", [tintedCore], scale: 3, paper: [1, 1, 1])
        attach("07-laser-on-dark-paper", [laser], scale: 3, paper: [0.11, 0.11, 0.13])
        attach("07-predicted-tail-plain-and-debug-tint", [plain, tinted], scale: 2)
    }

    // MARK: - 7. Real Rust geometry

    func testRustStrokesRenderThroughEveryPath() throws {
        let gpu = try GPU()
        let atlas = try BrushTipAtlas(device: gpu.device)
        let size: SIMD2<Float> = [900, 300]
        let zoom: Float = 3

        func brush(kind: UInt8, width: Float, rgba: UInt32, opacity: Float, spacing: Float) -> BrushConfigC {
            BrushConfigC(
                brush_kind: kind, width_source: 1, nib_rule: 0, rotation_mode: kind == 4 ? 1 : 4,
                base_width: width, min_width_mul: 0.4, max_width_mul: 2.02, nib_angle_rad: .pi / 2,
                nib_thin: 0.6, streamline: 0.1, opacity: opacity, rgba_packed: rgba,
                stamp_spacing: spacing, flags: 0, reserved: 0
            )
        }
        func begin(_ brush: BrushConfigC) throws -> InkEngineHandle {
            let engine = try InkEngineHandle()
            try engine.beginStroke(strokeIdLo: 1, strokeIdHi: 2, brush: brush)
            let samples = (0...150).map { i -> RawTouchSample in
                let t = Float(i) / 150
                return RawTouchSample(
                    x: 20 + 260 * t + 14 * sin(t * 25), y: 50 + 26 * cos(t * 25),
                    force: 0.35 + 0.3 * sin(t * 12), altitude: 1.2, azimuth: 0.3, roll_angle: 0,
                    timestamp_sec: 1 + Double(i) / 240, estimation_update_index: 0,
                    phase: i == 0 ? 0 : 1, input_kind: 0, flags: 0, zoom_scale: 1
                )
            }
            try engine.pushSamples(samples)
            return engine
        }

        let pen = try begin(brush(kind: 0, width: 3, rgba: 0xFF60_2010, opacity: 1, spacing: 0.15))
        let ribbonRing = try TripleBufferRing<InkRibbonVertex>.makeLiveRibbonRing(device: gpu.device)
        let light = try pen.tessellateRibbonInto(ring: ribbonRing)
        XCTAssertGreaterThan(light.elementCount, 100)
        let lightPicture = try gpu.render(900, 300) {
            try gpu.draw(
                .ribbon(.ribbon), buffer: ribbonRing.activeBuffer, first: light.firstOffset,
                count: light.elementCount, page: size, zoom: zoom, on: $0
            )
        }
        XCTAssertGreaterThan(lightPicture.inkPixelCount, 5_000)
        attach("09-rust-fountain-pen", [lightPicture], paper: [1, 1, 1])
        attach(
            "09-rust-fountain-pen-close-up",
            [lightPicture.cropped(x: 325, y: 60, 60, 60), lightPicture.cropped(x: 130, y: 110, 60, 60)],
            scale: 8, paper: [1, 1, 1]
        )

        // Live ribbon, live full and finished stroke must give the same picture for every pen.
        let pens: [(String, BrushConfigC, InkBlend)] = [
            ("fountain", brush(kind: 0, width: 3, rgba: 0xFF60_2010, opacity: 1, spacing: 0.15), .sourceOver),
            ("ballpoint", brush(kind: 1, width: 3, rgba: 0xFF1E_14A0, opacity: 1, spacing: 0.15), .sourceOver),
            ("calligraphy", brush(kind: 3, width: 5, rgba: 0xFF14_1414, opacity: 1, spacing: 0.15), .sourceOver),
            ("highlighter", brush(kind: 5, width: 12, rgba: 0xFF00_C8FF, opacity: 0.35, spacing: 0.15), .maximum)
        ]
        for (name, config, blend) in pens {
            let engine = try begin(config)
            let ribbonRing = try TripleBufferRing<InkRibbonVertex>.makeLiveRibbonRing(device: gpu.device)
            let fullRing = try TripleBufferRing<InkVertex>.makeFullVertexRing(device: gpu.device)
            let ribbon = try engine.tessellateRibbonInto(ring: ribbonRing)
            let ribbonPicture = try gpu.render(900, 300) {
                try gpu.draw(
                    .ribbon(.ribbon), blend: blend, buffer: ribbonRing.activeBuffer,
                    first: ribbon.firstOffset, count: ribbon.elementCount, page: size, zoom: zoom, on: $0
                )
            }
            func fullPicture(first: Int, count: Int) throws -> Picture {
                try gpu.render(900, 300) {
                    try gpu.draw(
                        .ribbon(.full), blend: blend, buffer: fullRing.activeBuffer, first: first,
                        count: count, page: size, zoom: zoom, on: $0
                    )
                }
            }
            let full = try engine.tessellateFullInto(ring: fullRing)
            XCTAssertEqual(full.elementCount, ribbon.elementCount, name)
            let live = try fullPicture(first: full.firstOffset, count: full.elementCount)
            XCTAssertLessThan(ribbonPicture.largestDifference(to: live), 1.5 / 255, name)

            // Lifting the pen simplifies the last few points, which may move single edge pixels.
            let end = try engine.endStrokeInto(ring: fullRing)
            XCTAssertEqual(end.gestureKind, .normalStroke, name)
            let finished = try fullPicture(first: 0, count: end.vertexCount)
            XCTAssertEqual(
                Double(finished.inkPixelCount), Double(ribbonPicture.inkPixelCount),
                accuracy: 0.01 * Double(ribbonPicture.inkPixelCount), name
            )
            for picture in [ribbonPicture, finished] {
                var darkest: Float = 0
                for y in 0..<picture.height {
                    for x in 0..<picture.width { darkest = max(darkest, picture.rgba(x, y).w) }
                }
                XCTAssertEqual(darkest, config.opacity, accuracy: 1.5 / 255, name)
            }
            attach("09-rust-\(name)-live-and-finished", [ribbonPicture, finished], paper: [1, 1, 1])
        }

        func stampStroke(_ brush: BrushConfigC, tip: BrushTip, blend: InkBlend) throws -> Picture {
            let engine = try begin(brush)
            let ring = try TripleBufferRing<StampInstance>.makeStampRing(device: gpu.device)
            let result = try engine.tessellateStampsInto(ring: ring)
            XCTAssertGreaterThan(result.elementCount, 50, "\(tip)")
            let slot = ring.activeRawPointer()[result.firstOffset].texture_slot_and_seed
            XCTAssertEqual(slot & 0x7FFF, UInt32(tip.rawValue))
            return try gpu.render(900, 300) {
                try gpu.draw(
                    .pointStamp(textured: true), blend: blend, buffer: ring.activeBuffer,
                    first: result.firstOffset, count: result.elementCount, page: size, zoom: zoom,
                    texture: atlas.texture(forAtlasID: tip.rawValue), on: $0
                )
            }
        }
        let pencil = try stampStroke(
            brush(kind: 4, width: 5, rgba: packed(48, 48, 52), opacity: 1, spacing: 0.18),
            tip: .pencil, blend: .sourceOver
        )
        let watercolour = try stampStroke(
            brush(kind: 6, width: 14, rgba: packed(32, 104, 212), opacity: 1, spacing: 0.25),
            tip: .watercolor, blend: .maximum
        )
        XCTAssertGreaterThan(pencil.inkPixelCount, 5_000)
        XCTAssertGreaterThan(watercolour.inkPixelCount, 5_000)
        attach("10-rust-pencil", [pencil], paper: [1, 1, 1])
        attach("11-rust-watercolor", [watercolour], paper: [1, 1, 1])

        // The C ABI cannot select the soft brush yet, so lay its stamps out by hand.
        let soft = (0..<170).map { i -> StampInstance in
            let t = Float(i) / 170
            return self.stamp(
                [25 + 250 * t, 50 + 24 * sin(t * 9)], radius: 5, opacity: 0.23, rgba: self.packed(20, 20, 24)
            )
        }
        let softPicture = try gpu.render(900, 300) {
            try gpu.draw(
                .pointStamp(textured: true), soft, page: size, zoom: zoom,
                texture: atlas.texture(forAtlasID: BrushTip.softBrush.rawValue), on: $0
            )
        }
        attach("12-soft-brush", [softPicture], paper: [1, 1, 1])
    }

    // MARK: - 8. Shader and Swift parity

    func testShaderReflectionMatchesSwiftMirrors() throws {
        let gpu = try GPU()

        func reflect(_ shader: InkShader) throws -> MTLRenderPipelineReflection {
            let descriptor = try gpu.pipelines.makeDescriptor(for: InkPipelineKey(shader))
            var reflection: MTLAutoreleasedRenderPipelineReflection?
            _ = try gpu.device.makeRenderPipelineState(
                descriptor: descriptor, options: [.bindingInfo, .bufferTypeInfo], reflection: &reflection
            )
            return try XCTUnwrap(reflection)
        }
        func check(
            _ bindings: [any MTLBinding], _ name: String, index: Int, size: Int, fields: [String: Int?],
            line: UInt = #line
        ) throws {
            let binding = try XCTUnwrap(bindings.first { $0.name == name }, name, line: line)
            XCTAssertEqual(binding.index, index, name, line: line)
            let buffer = try XCTUnwrap(binding as? any MTLBufferBinding, name, line: line)
            XCTAssertEqual(buffer.bufferDataSize, size, name, line: line)
            let type = try XCTUnwrap(
                buffer.bufferStructType ?? buffer.bufferPointerType?.elementStructType(), name, line: line
            )
            let offsets = Dictionary(uniqueKeysWithValues: type.members.map { ($0.name, $0.offset) })
            XCTAssertEqual(offsets, fields.compactMapValues { $0 }, name, line: line)
            XCTAssertEqual(offsets.count, fields.count, name, line: line)
        }

        let frameFields: [String: Int?] = [
            "viewProjection": MemoryLayout<FrameUniforms>.offset(of: \.viewProjection),
            "viewportSizePx": MemoryLayout<FrameUniforms>.offset(of: \.viewportSizePx),
            "zoomScale": MemoryLayout<FrameUniforms>.offset(of: \.zoomScale),
            "timeSec": MemoryLayout<FrameUniforms>.offset(of: \.timeSec)
        ]
        let styleFields: [String: Int?] = [
            "activeOpacity": MemoryLayout<StrokeStyleUniforms>.offset(of: \.activeOpacity),
            "laserCoreRatio": MemoryLayout<StrokeStyleUniforms>.offset(of: \.laserCoreRatio),
            "reserved": MemoryLayout<StrokeStyleUniforms>.offset(of: \.reserved),
            "laserCoreColor": MemoryLayout<StrokeStyleUniforms>.offset(of: \.laserCoreColor)
        ]
        let ribbonFields: [String: Int?] = [
            "pos": MemoryLayout<InkRibbonVertex>.offset(of: \.pos),
            "rgba_packed": MemoryLayout<InkRibbonVertex>.offset(of: \.rgba_packed),
            "edge_dist": MemoryLayout<InkRibbonVertex>.offset(of: \.edge_dist),
            "arc_length": MemoryLayout<InkRibbonVertex>.offset(of: \.arc_length),
            "flags": MemoryLayout<InkRibbonVertex>.offset(of: \.flags)
        ]
        let fullFields: [String: Int?] = [
            "pos": MemoryLayout<InkVertex>.offset(of: \.pos),
            "normal": MemoryLayout<InkVertex>.offset(of: \.normal),
            "uv": MemoryLayout<InkVertex>.offset(of: \.uv),
            "color": MemoryLayout<InkVertex>.offset(of: \.color),
            "width": MemoryLayout<InkVertex>.offset(of: \.width),
            "arc_length": MemoryLayout<InkVertex>.offset(of: \.arc_length),
            "edge_aa": MemoryLayout<InkVertex>.offset(of: \.edge_aa),
            "brush_flags": MemoryLayout<InkVertex>.offset(of: \.brush_flags)
        ]
        let stampFields: [String: Int?] = [
            "center": MemoryLayout<StampInstance>.offset(of: \.center),
            "size": MemoryLayout<StampInstance>.offset(of: \.size),
            "rotation_rad": MemoryLayout<StampInstance>.offset(of: \.rotation_rad),
            "opacity": MemoryLayout<StampInstance>.offset(of: \.opacity),
            "rgba_packed": MemoryLayout<StampInstance>.offset(of: \.rgba_packed),
            "texture_slot_and_seed": MemoryLayout<StampInstance>.offset(of: \.texture_slot_and_seed)
        ]

        let geometry: [(InkShader, String, Int, [String: Int?])] = [
            (.ribbon(.ribbon), "verts", MemoryLayout<InkRibbonVertex>.stride, ribbonFields),
            (.ribbon(.full), "verts", MemoryLayout<InkVertex>.stride, fullFields),
            (.pointStamp(textured: true), "stamps", MemoryLayout<StampInstance>.stride, stampFields),
            (.instancedStamp(textured: true), "stamps", MemoryLayout<StampInstance>.stride, stampFields)
        ]
        for (shader, name, stride, fields) in geometry {
            let bindings = try reflect(shader).vertexBindings
            try check(bindings, name, index: InkBufferIndex.vertices, size: stride, fields: fields)
            try check(
                bindings, "uniforms", index: InkBufferIndex.uniforms,
                size: MemoryLayout<FrameUniforms>.stride, fields: frameFields
            )
        }
        for shader in [InkShader.pointStamp(textured: true), .instancedStamp(textured: true)] {
            let textures = try reflect(shader).fragmentBindings.filter { $0.type == .texture }
            XCTAssertEqual(textures.map(\.index), [InkTextureIndex.brush])
        }
        for shader in [InkShader.pointStamp(textured: false), .instancedStamp(textured: false)] {
            XCTAssertTrue(try reflect(shader).fragmentBindings.isEmpty, "the disc reads no texture")
        }
        let compositor = try reflect(.compositor(.multiply)).fragmentBindings
        XCTAssertEqual(compositor.first { $0.name == "texBase" }?.index, InkTextureIndex.base)
        XCTAssertEqual(
            compositor.first { $0.name == "texActiveStroke" }?.index, InkTextureIndex.activeStroke
        )
        let overlay = try reflect(.ephemeral(debugPredictedTint: false)).fragmentBindings
        for bindings in [compositor, overlay] {
            try check(
                bindings, "style", index: InkBufferIndex.style,
                size: MemoryLayout<StrokeStyleUniforms>.stride, fields: styleFields
            )
        }

        let library = try gpu.context.requireDefaultLibrary()
        var constants: [String: Int] = [:]
        for name in ["fragment_point_stamp", "fragment_dual_compositor", "fragment_ephemeral_overlay"] {
            let function = try XCTUnwrap(library.makeFunction(name: name))
            for (key, value) in function.functionConstantsDictionary { constants[key] = value.index }
        }
        XCTAssertEqual(constants, [
            "kHasTexture": InkFunctionConstantIndex.hasTexture,
            "kPaperMode": InkFunctionConstantIndex.paperMode,
            "kBlendMode": InkFunctionConstantIndex.blendMode,
            "kDebugPredictedTint": InkFunctionConstantIndex.debugPredictedTint
        ])
    }

    func testPipelineLibraryReusesTheContextCache() throws {
        let gpu = try GPU()
        let shaders: [InkShader] = [
            .ribbon(.ribbon), .ribbon(.full),
            .pointStamp(textured: false), .pointStamp(textured: true),
            .instancedStamp(textured: false), .instancedStamp(textured: true),
            .ephemeral(debugPredictedTint: false), .ephemeral(debugPredictedTint: true)
        ] + InkCompositeMode.allCases.map { .compositor($0) }
        var keys: Set<String> = []
        for shader in shaders {
            for blend in InkBlend.allCases {
                for format in [MTLPixelFormat.bgra8Unorm, .rgba16Float] {
                    for samples in [1, 4] {
                        let key = InkPipelineKey(
                            shader, blend: blend, pixelFormat: format, sampleCount: samples
                        ).cacheKey
                        XCTAssertLessThanOrEqual(key.utf8.count, 15, "would allocate")
                        XCTAssertTrue(keys.insert(key).inserted, "duplicate key")
                        for mode in [PaperMode.dark, .marker] {
                            var toned = InkPipelineKey(shader, blend: blend, pixelFormat: format, sampleCount: samples)
                            toned.paperMode = mode
                            XCTAssertTrue(keys.insert(toned.cacheKey).inserted, "duplicate paper key")
                        }
                    }
                }
            }
        }

        gpu.context.clearPipelineCache()
        for shader in shaders {
            let key = InkPipelineKey(shader)
            let first = try gpu.pipelines.pipelineState(for: key)
            let second = try gpu.pipelines.pipelineState(for: key)
            XCTAssertTrue(first === second, "\(shader)")
        }
        XCTAssertEqual(gpu.context.cachedPipelineCount, shaders.count)
    }

    // MARK: - Geometry helpers

    /// Area of a unit pixel on the inner side of a straight border `depth` pixels away from the
    /// pixel's centre.
    private func areaInside(_ depth: Float, normal: SIMD2<Float>) -> Float {
        let a = Double(max(abs(normal.x), abs(normal.y)))
        let b = max(Double(min(abs(normal.x), abs(normal.y))), 1e-4)
        func ramp(_ x: Double) -> Double { x > 0 ? x * x : 0 }
        let d = Double(depth)
        let outer = (a + b) / 2
        let inner = (a - b) / 2
        let area = ramp(d + outer) - ramp(d + inner) - ramp(d - inner) + ramp(d - outer)
        return Float(area / (2 * a * b))
    }

    private func packed(_ r: Float, _ g: Float, _ b: Float, alpha: Float = 1) -> UInt32 {
        let bytes = [r * alpha, g * alpha, b * alpha, 255 * alpha].map { UInt32($0.rounded()) }
        return bytes[0] | bytes[1] << 8 | bytes[2] << 16 | bytes[3] << 24
    }

    /// Expanded triangle list with `edge_dist` -1 / +1 exactly on the borders, as Rust emits it.
    private func ribbon(_ points: [SIMD2<Float>], width: Float, rgba: UInt32) -> [InkRibbonVertex] {
        ribbon(points, width: width) { _ in rgba }
    }

    private func ribbon(
        _ points: [SIMD2<Float>], width: Float, colour: (Float) -> UInt32
    ) -> [InkRibbonVertex] {
        let last = points.count - 1
        let sides = points.indices.map { i -> (InkRibbonVertex, InkRibbonVertex) in
            let tangent = simd_normalize(points[min(i + 1, last)] - points[max(i - 1, 0)])
            let normal = SIMD2<Float>(-tangent.y, tangent.x) * (width / 2)
            let rgba = colour(Float(i) / Float(last))
            func vertex(_ p: SIMD2<Float>, _ edge: Float) -> InkRibbonVertex {
                InkRibbonVertex(
                    pos: (p.x, p.y), rgba_packed: rgba, edge_dist: edge, arc_length: 0, flags: 0
                )
            }
            return (vertex(points[i] + normal, 1), vertex(points[i] - normal, -1))
        }
        return zip(sides, sides.dropFirst()).flatMap { a, b in [a.0, a.1, b.0, b.0, a.1, b.1] }
    }

    private func stamp(
        _ centre: SIMD2<Float>, radius: Float, rotation: Float = 0, opacity: Float = 1,
        rgba: UInt32 = 0xFF00_0000
    ) -> StampInstance {
        stamp(centre, radii: [radius, radius], rotation: rotation, opacity: opacity, rgba: rgba)
    }

    private func stamp(
        _ centre: SIMD2<Float>, radii: SIMD2<Float>, rotation: Float = 0, opacity: Float = 1,
        rgba: UInt32 = 0xFF00_0000
    ) -> StampInstance {
        StampInstance(
            center: (centre.x, centre.y), size: (radii.x, radii.y), rotation_rad: rotation,
            opacity: opacity, rgba_packed: rgba, texture_slot_and_seed: 0
        )
    }

    /// An arrow towards +x with a dot on its +y side, inside a faint disc: turning it the wrong
    /// way or mirroring it is obvious.
    private func arrowTip(_ u: Float, _ v: Float) -> Float {
        guard u * u + v * v < 0.96 else { return 0 }
        let shaft = abs(v) < 0.1 && u > -0.75 && u < 0.4
        let head = u >= 0.4 && u < 0.92 && abs(v) < 0.6 * (0.92 - u)
        let dot = simd_length(SIMD2<Float>(u + 0.1, v - 0.5)) < 0.16
        return shaft || head || dot ? 1 : 0.25
    }

    /// Blend modes as usually written: on straight colours, weighted by both alphas.
    private func reference(
        _ mode: InkCompositeMode, base: SIMD4<Float>, stroke: SIMD4<Float>
    ) -> SIMD4<Float> {
        if mode == .erase { return base * (1 - stroke.w) }
        let cb = base / max(base.w, 1e-6)
        let cs = stroke / max(stroke.w, 1e-6)
        let blended: SIMD4<Float> = switch mode {
        case .multiply: cb * cs
        case .screen: cb + cs - cb * cs
        default: cs
        }
        var result = (1 - base.w) * stroke.w * cs
        result += (1 - stroke.w) * base.w * cb
        result += stroke.w * base.w * blended
        result.w = stroke.w + base.w - stroke.w * base.w
        return result
    }

    // MARK: - Pictures

    /// Attaches the panels side by side, magnified without smoothing. `paper == nil` shows a
    /// checkerboard behind transparent pixels.
    private func attach(
        _ name: String, _ panels: [Picture], scale: Int = 1, paper: SIMD3<Float>? = nil
    ) {
        let gap = 12
        let width = panels.reduce(gap) { $0 + $1.width * scale + gap }
        let height = (panels.map(\.height).max() ?? 0) * scale + 2 * gap
        var bytes = [UInt8](repeating: 128, count: width * height * 4)
        for i in stride(from: 3, to: bytes.count, by: 4) { bytes[i] = 255 }
        var left = gap
        for panel in panels {
            for y in 0..<panel.height * scale {
                for x in 0..<panel.width * scale {
                    let ink = panel.rgba(x / scale, y / scale)
                    let light = (x / 8 + y / 8) % 2 == 0
                    let back = paper ?? SIMD3(repeating: light ? 1 : 0.9)
                    let at = ((y + gap) * width + left + x) * 4
                    for c in 0..<3 {
                        let value = ink[c] + back[c] * (1 - ink.w)
                        bytes[at + c] = UInt8((min(max(value, 0), 1) * 255).rounded())
                    }
                }
            }
            left += panel.width * scale + gap
        }
        guard
            let provider = CGDataProvider(data: Data(bytes) as CFData),
            let image = CGImage(
                width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32,
                bytesPerRow: width * 4, space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue),
                provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent
            ),
            let png = UIImage(cgImage: image).pngData()
        else {
            return XCTFail("could not encode \(name)")
        }
        let attachment = XCTAttachment(data: png, uniformTypeIdentifier: "public.png")
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }
}

// MARK: - Offscreen GPU

private struct GPU {
    let context: MetalDeviceContext
    let pipelines: PipelineLibrary
    var device: any MTLDevice { context.device }

    init() throws {
        guard let device = MTLCreateSystemDefaultDevice() else {
            throw XCTSkip("No Metal GPU device available on host")
        }
        context = try MetalDeviceContext(
            device: device, shaderBundle: Bundle(for: MetalDeviceContext.self)
        )
        pipelines = PipelineLibrary(context: context)
    }

    func buffer<T>(_ values: [T]) throws -> any MTLBuffer {
        try XCTUnwrap(values.withUnsafeBytes { bytes in
            bytes.baseAddress.flatMap {
                device.makeBuffer(bytes: $0, length: bytes.count, options: .storageModeShared)
            }
        })
    }

    func texture(_ picture: Picture) throws -> any MTLTexture {
        let texture = try makeTexture(.bgra8Unorm, picture.width, picture.height)
        texture.replace(
            region: MTLRegionMake2D(0, 0, picture.width, picture.height), mipmapLevel: 0,
            withBytes: picture.bytes, bytesPerRow: picture.width * 4
        )
        return texture
    }

    /// Fills an alpha-only texture from a function of `u`, `v` in `-1...1`.
    func alphaTexture(edge: Int, _ alpha: (Float, Float) -> Float) throws -> any MTLTexture {
        let texture = try makeTexture(.a8Unorm, edge, edge)
        let bytes = (0..<edge * edge).map { i -> UInt8 in
            let u = (Float(i % edge) + 0.5) / Float(edge) * 2 - 1
            let v = (Float(i / edge) + 0.5) / Float(edge) * 2 - 1
            return UInt8((alpha(u, v) * 255).rounded())
        }
        texture.replace(
            region: MTLRegionMake2D(0, 0, edge, edge), mipmapLevel: 0, withBytes: bytes,
            bytesPerRow: edge
        )
        return texture
    }

    private func makeTexture(
        _ format: MTLPixelFormat, _ width: Int, _ height: Int
    ) throws -> any MTLTexture {
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: format, width: width, height: height, mipmapped: false
        )
        descriptor.storageMode = .shared
        descriptor.usage = format == .a8Unorm ? .shaderRead : [.shaderRead, .renderTarget]
        return try XCTUnwrap(device.makeTexture(descriptor: descriptor))
    }

    /// Runs one render pass over `picture`, or over a cleared target, and reads it back.
    func render(
        _ width: Int, _ height: Int, clear: SIMD4<Double> = .zero, over picture: Picture? = nil,
        _ body: (any MTLRenderCommandEncoder) throws -> Void
    ) throws -> Picture {
        let target = try picture.map { try texture($0) } ?? makeTexture(.bgra8Unorm, width, height)
        let pass = MTLRenderPassDescriptor()
        pass.colorAttachments[0].texture = target
        pass.colorAttachments[0].loadAction = picture == nil ? .clear : .load
        pass.colorAttachments[0].storeAction = .store
        pass.colorAttachments[0].clearColor = MTLClearColor(
            red: clear.x, green: clear.y, blue: clear.z, alpha: clear.w
        )
        let commands = try XCTUnwrap(context.commandQueue.makeCommandBuffer())
        let encoder = try XCTUnwrap(commands.makeRenderCommandEncoder(descriptor: pass))
        do {
            try body(encoder)
        } catch {
            encoder.endEncoding()
            throw error
        }
        encoder.endEncoding()
        commands.commit()
        commands.waitUntilCompleted()
        if let error = commands.error { throw error }
        var result = Picture(width: width, height: height, rgba: .zero)
        target.getBytes(
            &result.bytes, bytesPerRow: width * 4, from: MTLRegionMake2D(0, 0, width, height),
            mipmapLevel: 0
        )
        return result
    }

    func composite(
        _ mode: InkCompositeMode, base: Picture, stroke: Picture?,
        style: StrokeStyleUniforms = StrokeStyleUniforms()
    ) throws -> Picture {
        let baseTexture = try texture(base)
        let strokeTexture = try stroke.map { try texture($0) }
        let pipeline = try pipelines.pipelineState(for: InkPipelineKey(.compositor(mode)))
        return try render(base.width, base.height) { encoder in
            var style = style
            encoder.setRenderPipelineState(pipeline)
            encoder.setFragmentTexture(baseTexture, index: InkTextureIndex.base)
            encoder.setFragmentTexture(strokeTexture, index: InkTextureIndex.activeStroke)
            encoder.setFragmentBytes(
                &style, length: MemoryLayout<StrokeStyleUniforms>.stride, index: InkBufferIndex.style
            )
            encoder.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3)
        }
    }

    func draw<T>(
        _ shader: InkShader, blend: InkBlend = .sourceOver, _ elements: [T], page: SIMD2<Float>,
        zoom: Float = 1, style: StrokeStyleUniforms = StrokeStyleUniforms(),
        texture: (any MTLTexture)? = nil, on encoder: any MTLRenderCommandEncoder
    ) throws {
        try draw(
            shader, blend: blend, buffer: buffer(elements), first: 0, count: elements.count, page: page,
            zoom: zoom, style: style, texture: texture, on: encoder
        )
    }

    /// `page` is the target size in pixels; the geometry is in points, `zoom` pixels each.
    func draw(
        _ shader: InkShader, blend: InkBlend = .sourceOver, buffer: any MTLBuffer, first: Int, count: Int,
        page: SIMD2<Float>, zoom: Float = 1, style: StrokeStyleUniforms = StrokeStyleUniforms(),
        texture: (any MTLTexture)? = nil, on encoder: any MTLRenderCommandEncoder
    ) throws {
        let key = InkPipelineKey(shader, blend: blend)
        encoder.setRenderPipelineState(try pipelines.pipelineState(for: key))
        encoder.setVertexBuffer(buffer, offset: 0, index: InkBufferIndex.vertices)
        var uniforms = FrameUniforms(
            viewProjection: simd_float4x4(
                [2 * zoom / page.x, 0, 0, 0], [0, -2 * zoom / page.y, 0, 0], [0, 0, 1, 0], [-1, 1, 0, 1]
            ),
            viewportSizePx: page, zoomScale: zoom
        )
        encoder.setVertexBytes(
            &uniforms, length: MemoryLayout<FrameUniforms>.stride, index: InkBufferIndex.uniforms
        )
        var style = style
        encoder.setFragmentBytes(
            &style, length: MemoryLayout<StrokeStyleUniforms>.stride, index: InkBufferIndex.style
        )
        if let texture { encoder.setFragmentTexture(texture, index: InkTextureIndex.brush) }
        switch shader {
        case .pointStamp:
            encoder.drawPrimitives(type: .point, vertexStart: first, vertexCount: count)
        case .instancedStamp:
            encoder.drawPrimitives(
                type: .triangleStrip, vertexStart: 0, vertexCount: 4, instanceCount: count,
                baseInstance: first
            )
        case .ribbon, .ephemeral, .compositor:
            encoder.drawPrimitives(type: .triangle, vertexStart: first, vertexCount: count)
        }
    }
}

// MARK: - Read-back picture

private struct Bounds: Equatable {
    var minX, minY, maxX, maxY: Int
}

/// Premultiplied BGRA8 pixels.
private struct Picture {
    let width: Int
    let height: Int
    var bytes: [UInt8]

    init(width: Int, height: Int, rgba: SIMD4<Float>) {
        self.width = width
        self.height = height
        let pixel = [rgba.z, rgba.y, rgba.x, rgba.w].map { UInt8(($0 * 255).rounded()) }
        bytes = (0..<width * height).flatMap { _ in pixel }
    }

    static func randomPremultiplied(
        width: Int, height: Int, using random: inout SeededRandom
    ) -> Picture {
        var picture = Picture(width: width, height: height, rgba: .zero)
        for i in stride(from: 0, to: picture.bytes.count, by: 4) {
            // Transparent and opaque pixels are the interesting ones: a quarter of each.
            let alpha: UInt8 = switch random.next() % 4 {
            case 0: 0
            case 1: 255
            default: UInt8(random.next() % 256)
            }
            for c in 0..<3 { picture.bytes[i + c] = UInt8(random.next() % (UInt64(alpha) + 1)) }
            picture.bytes[i + 3] = alpha
        }
        return picture
    }

    func rgba(_ x: Int, _ y: Int) -> SIMD4<Float> {
        let i = (y * width + x) * 4
        let raw = SIMD4<Float>(
            Float(bytes[i + 2]), Float(bytes[i + 1]), Float(bytes[i]), Float(bytes[i + 3])
        )
        return raw / 255
    }

    var inkBounds: Bounds {
        var bounds = Bounds(minX: width, minY: height, maxX: -1, maxY: -1)
        for y in 0..<height {
            for x in 0..<width where bytes[(y * width + x) * 4 + 3] > 0 {
                bounds.minX = min(bounds.minX, x)
                bounds.minY = min(bounds.minY, y)
                bounds.maxX = max(bounds.maxX, x)
                bounds.maxY = max(bounds.maxY, y)
            }
        }
        return bounds
    }

    var inkPixelCount: Int {
        stride(from: 3, to: bytes.count, by: 4).reduce(0) { $0 + (bytes[$1] > 0 ? 1 : 0) }
    }

    func cropped(x: Int, y: Int, _ width: Int, _ height: Int) -> Picture {
        var result = Picture(width: width, height: height, rgba: .zero)
        for row in 0..<height {
            let from = ((y + row) * self.width + x) * 4
            result.bytes.replaceSubrange(
                row * width * 4..<(row + 1) * width * 4, with: bytes[from..<from + width * 4]
            )
        }
        return result
    }

    func largestDifference(
        to other: Picture, ignoring skip: (Int, Int) -> Bool = { _, _ in false }
    ) -> Float {
        var worst: Float = 0
        for y in 0..<height {
            for x in 0..<width where !skip(x, y) {
                worst = max(worst, simd_reduce_max(abs(rgba(x, y) - other.rgba(x, y))))
            }
        }
        return worst
    }
}

private extension SIMD4<Float> {
    var max3: Float { Swift.max(x, y, z) }
    var min3: Float { Swift.min(x, y, z) }
}

/// SplitMix64: the same "random" pixels in every run.
private struct SeededRandom {
    private var state: UInt64

    init(seed: UInt64) { state = seed }

    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
        z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
        return z ^ (z >> 31)
    }
}
