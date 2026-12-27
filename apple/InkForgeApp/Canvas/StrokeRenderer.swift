import CoreGraphics
import Foundation
import Metal
import os

/// Turns finished strokes into pixels for tiles, the zoom bridge, the live canvas and export.
///
/// One instance serves the whole app. It holds no per-call state, so any number of background
/// threads may draw at the same time.
public final class StrokeRenderer: StrokeRendering {
    /// Scratch textures kept for reuse, all together. A 1024 px tile needs 4 MB at most.
    private static let maxIdleScratchBytes = 32 << 20
    /// Scratch sides are multiples of this, so that strokes of similar size share a texture.
    private static let scratchStep = 256

    private let context: MetalDeviceContext
    private let pipelines: PipelineLibrary
    private let tips: BrushTipAtlas
    private let budget: any BitmapBudget
    private let idleScratches = OSAllocatedUnfairLock(initialState: [ScratchTexture]())

    public init(
        context: MetalDeviceContext,
        tips: BrushTipAtlas,
        budget: any BitmapBudget = SystemBitmapBudget()
    ) {
        self.context = context
        self.pipelines = PipelineLibrary(context: context)
        self.tips = tips
        self.budget = budget
    }

    // MARK: - StrokeRendering

    public func encode(
        _ strokes: [StrokeGeometry],
        in region: RenderRegion,
        into target: any MTLTexture,
        highlighterMode: InkCompositeMode,
        commandBuffer: any MTLCommandBuffer
    ) throws {
        assert(target.width == region.pixelWidth && target.height == region.pixelHeight)
        try encode(
            strokes, in: region, into: target, clearedTo: nil, highlighterMode: highlighterMode,
            commandBuffer: commandBuffer
        )
    }

    public func image(of strokes: [StrokeGeometry], in region: RenderRegion) throws -> CGImage {
        let width = region.pixelWidth
        let height = region.pixelHeight
        guard width > 0, height > 0,
              width <= BitmapLimits.maxAxisPx, height <= BitmapLimits.maxAxisPx,
              width * height <= BitmapLimits.maxTotalPx,
              region.byteCount <= budget.maxSingleBitmapBytes
        else { throw CanvasRenderError.bitmapTooLarge }

        let target = try makeReadableTarget(width: width, height: height)
        try runAndWait { commandBuffer in
            try encode(
                strokes, in: region, into: target, clearedTo: MTLClearColorMake(0, 0, 0, 0),
                highlighterMode: .sourceOver, commandBuffer: commandBuffer
            )
        }
        var pixels = Data(count: region.byteCount)
        Self.readRows(height, of: target, into: &pixels, atRow: 0)
        return try Self.makeImage(from: pixels, width: width, height: height)
    }

    // MARK: - Shared with SnapshotTarget

    /// Same as the public `encode`, but replaces the old contents of `target` with `clearColor`
    /// unless that is `nil`. `target` may be larger than `region`; only its top left part is used.
    func encode(
        _ strokes: [StrokeGeometry],
        in region: RenderRegion,
        into target: any MTLTexture,
        clearedTo clearColor: MTLClearColor?,
        highlighterMode: InkCompositeMode,
        commandBuffer: any MTLCommandBuffer
    ) throws {
        // Everything that can fail for a reason of its own comes before the first encoder.
        let draws = try strokes.compactMap {
            try makeDraw($0, in: region, highlighterMode: highlighterMode)
        }
        let masked = draws.filter { !$0.composite.isEmpty }
        var scratch: (any MTLTexture)?
        if !masked.isEmpty {
            scratch = try borrowScratch(
                width: masked.reduce(0) { max($0, $1.rect.width) },
                height: masked.reduce(0) { max($0, $1.rect.height) },
                until: commandBuffer
            )
        }

        var pendingClear = clearColor
        var openPass: (any MTLRenderCommandEncoder)?
        defer { openPass?.endEncoding() }
        func targetPass() throws -> any MTLRenderCommandEncoder {
            if let openPass { return openPass }
            let encoder = try makeEncoder(
                on: target, width: region.pixelWidth, height: region.pixelHeight,
                clearColor: pendingClear, commandBuffer: commandBuffer
            )
            encoder.setViewport(region.viewport(shiftedBy: 0, 0))
            setUniforms(of: region, on: encoder)
            pendingClear = nil
            openPass = encoder
            return encoder
        }

        for draw in draws {
            guard !draw.composite.isEmpty, let scratch else {
                encode(draw, on: try targetPass())
                continue
            }
            openPass?.endEncoding()
            openPass = nil
            // Moving the viewport instead of the geometry keeps every vertex on the sub-pixel
            // position it would have in the target.
            let mask = try makeEncoder(
                on: scratch, width: draw.rect.width, height: draw.rect.height,
                clearColor: MTLClearColorMake(0, 0, 0, 0), commandBuffer: commandBuffer
            )
            mask.setViewport(region.viewport(shiftedBy: -draw.rect.x, -draw.rect.y))
            setUniforms(of: region, on: mask)
            encode(draw, on: mask)
            mask.endEncoding()

            composite(scratch, onto: draw.rect, of: region, with: draw.composite, on: try targetPass())
        }
        if pendingClear != nil {
            _ = try targetPass()
        }
    }

    /// Flattens `strokes` on a transparent plane first and then blends that plane with `target`,
    /// as Core Animation does with the highlighter layer above the page.
    func encodePlane(
        _ strokes: [StrokeGeometry],
        in region: RenderRegion,
        onto target: any MTLTexture,
        mode: InkCompositeMode,
        commandBuffer: any MTLCommandBuffer
    ) throws {
        guard !strokes.isEmpty else { return }
        let blend = try compositePipelines(for: mode)
        let plane = try borrowScratch(
            width: region.pixelWidth, height: region.pixelHeight, until: commandBuffer
        )
        try encode(
            strokes, in: region, into: plane, clearedTo: MTLClearColorMake(0, 0, 0, 0),
            highlighterMode: .sourceOver, commandBuffer: commandBuffer
        )
        let encoder = try makeEncoder(
            on: target, width: region.pixelWidth, height: region.pixelHeight, clearColor: nil,
            commandBuffer: commandBuffer
        )
        composite(plane, onto: region.fullRect, of: region, with: blend, on: encoder)
        encoder.endEncoding()
    }

    func makeReadableTarget(width: Int, height: Int) throws -> any MTLTexture {
        try makeTexture(width: width, height: height, storageMode: .shared)
    }

    /// Lets `body` fill a command buffer, runs it and waits for the GPU.
    func runAndWait(_ body: (any MTLCommandBuffer) throws -> Void) throws {
        try autoreleasepool {
            guard let commandBuffer = context.commandQueue.makeCommandBuffer() else {
                throw CanvasRenderError.gpuFailure
            }
            try body(commandBuffer)
            commandBuffer.commit()
            commandBuffer.waitUntilCompleted()
            guard commandBuffer.status == .completed else { throw CanvasRenderError.gpuFailure }
        }
    }

    /// Copies the first `rows` rows of `texture` into the tightly packed picture `pixels`.
    static func readRows(
        _ rows: Int, of texture: any MTLTexture, into pixels: inout Data, atRow firstRow: Int
    ) {
        let bytesPerRow = texture.width * 4
        pixels.withUnsafeMutableBytes { (bytes: UnsafeMutableRawBufferPointer) in
            let offset = firstRow * bytesPerRow
            guard let base = bytes.baseAddress, offset + rows * bytesPerRow <= bytes.count else {
                return assertionFailure("rows outside the picture")
            }
            texture.getBytes(
                base + offset, bytesPerRow: bytesPerRow,
                from: MTLRegionMake2D(0, 0, texture.width, rows), mipmapLevel: 0
            )
        }
    }

    /// Wraps premultiplied BGRA pixels without copying them.
    static func makeImage(from pixels: Data, width: Int, height: Int) throws -> CGImage {
        let layout = CGImageAlphaInfo.premultipliedFirst.rawValue
            | CGBitmapInfo.byteOrder32Little.rawValue
        guard
            let provider = CGDataProvider(data: pixels as CFData),
            let image = CGImage(
                width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32,
                bytesPerRow: width * 4,
                space: CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGBitmapInfo(rawValue: layout), provider: provider, decode: nil,
                shouldInterpolate: true, intent: .defaultIntent
            )
        else { throw CanvasRenderError.allocationFailed }
        return image
    }

    // MARK: - Drawing

    /// One visible stroke with everything needed to encode it.
    private struct Draw {
        let stroke: StrokeGeometry
        let pipeline: any MTLRenderPipelineState
        let instanced: Bool
        let tip: (any MTLTexture)?
        /// Pixels the stroke may touch.
        let rect: MTLScissorRect
        /// Passes that put the finished scratch texture on the target. Empty for `.ink`, which
        /// is drawn straight into the target.
        let composite: [any MTLRenderPipelineState]
    }

    private func makeDraw(
        _ stroke: StrokeGeometry, in region: RenderRegion, highlighterMode: InkCompositeMode
    ) throws -> Draw? {
        guard let rect = region.pixelRect(of: stroke.bounds) else { return nil }
        let shader: InkShader
        var tip: (any MTLTexture)?
        switch stroke.content {
        case .ribbon(let vertexCount):
            guard vertexCount > 0 else { return nil }
            shader = .ribbon(.ribbon)
        case .stamps(let count, let largestRadii, let atlasID):
            guard count > 0 else { return nil }
            tip = tips.texture(forAtlasID: atlasID)
            shader = InkShader.stamp(
                radii: largestRadii, zoomScale: Float(region.scale), textured: tip != nil
            )
        }
        let composite: [any MTLRenderPipelineState]
        switch stroke.role {
        case .ink: composite = []
        case .isolated: composite = try compositePipelines(for: .sourceOver)
        case .highlighter: composite = try compositePipelines(for: highlighterMode)
        }
        let key = InkPipelineKey(shader, blend: stroke.role == .ink ? .sourceOver : .maximum)
        let instanced = if case .instancedStamp = shader { true } else { false }
        return Draw(
            stroke: stroke, pipeline: try pipelines.pipelineState(for: key), instanced: instanced,
            tip: tip, rect: rect, composite: composite
        )
    }

    private func encode(_ draw: Draw, on encoder: any MTLRenderCommandEncoder) {
        encoder.setRenderPipelineState(draw.pipeline)
        encoder.setVertexBuffer(draw.stroke.buffer, offset: 0, index: InkBufferIndex.vertices)
        if let tip = draw.tip {
            encoder.setFragmentTexture(tip, index: InkTextureIndex.brush)
        }
        switch draw.stroke.content {
        case .ribbon(let vertexCount):
            encoder.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: vertexCount)
        case .stamps(let count, _, _) where draw.instanced:
            encoder.drawPrimitives(
                type: .triangleStrip, vertexStart: 0, vertexCount: 4, instanceCount: count
            )
        case .stamps(let count, _, _):
            encoder.drawPrimitives(type: .point, vertexStart: 0, vertexCount: count)
        }
    }

    /// Puts the top left part of `source` on `rect`, texel on pixel.
    private func composite(
        _ source: any MTLTexture,
        onto rect: MTLScissorRect,
        of region: RenderRegion,
        with blend: [any MTLRenderPipelineState],
        on encoder: any MTLRenderCommandEncoder
    ) {
        // The full-screen triangle spans the whole texture, the scissor cuts out the used part.
        encoder.setViewport(MTLViewport(
            originX: Double(rect.x), originY: Double(rect.y),
            width: Double(source.width), height: Double(source.height), znear: 0, zfar: 1
        ))
        encoder.setScissorRect(rect)
        encoder.setFragmentTexture(source, index: InkTextureIndex.base)
        encoder.setFragmentTexture(nil, index: InkTextureIndex.activeStroke)
        var style = StrokeStyleUniforms()
        encoder.setFragmentBytes(
            &style, length: MemoryLayout<StrokeStyleUniforms>.stride, index: InkBufferIndex.style
        )
        for pipeline in blend {
            encoder.setRenderPipelineState(pipeline)
            encoder.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3)
        }
        encoder.setViewport(region.viewport(shiftedBy: 0, 0))
        encoder.setScissorRect(region.fullRect)
    }

    private func setUniforms(of region: RenderRegion, on encoder: any MTLRenderCommandEncoder) {
        var uniforms = region.uniforms
        encoder.setVertexBytes(
            &uniforms, length: MemoryLayout<FrameUniforms>.stride, index: InkBufferIndex.uniforms
        )
    }

    private func makeEncoder(
        on texture: any MTLTexture,
        width: Int,
        height: Int,
        clearColor: MTLClearColor?,
        commandBuffer: any MTLCommandBuffer
    ) throws -> any MTLRenderCommandEncoder {
        let pass = MTLRenderPassDescriptor()
        // Clears and stores no more of a scratch texture than the stroke needs.
        pass.renderTargetWidth = width
        pass.renderTargetHeight = height
        pass.colorAttachments[0].texture = texture
        pass.colorAttachments[0].loadAction = clearColor == nil ? .load : .clear
        pass.colorAttachments[0].storeAction = .store
        if let clearColor {
            pass.colorAttachments[0].clearColor = clearColor
        }
        guard let encoder = commandBuffer.makeRenderCommandEncoder(descriptor: pass) else {
            throw CanvasRenderError.gpuFailure
        }
        return encoder
    }

    // MARK: - Composite pipelines

    private enum PlaneBlend: String {
        case multiplyCovered
        case multiplyUncovered
        case screen
    }

    /// Passes that blend a finished texture with the target.
    ///
    /// They use fixed-function blending with the target itself, so there is no copy of the page
    /// to make and the target need not be readable. The results equal
    /// `fragment_dual_compositor` for any alpha of the target.
    private func compositePipelines(
        for mode: InkCompositeMode
    ) throws -> [any MTLRenderPipelineState] {
        switch mode {
        case .sourceOver:
            [try pipelines.pipelineState(for: InkPipelineKey(.compositor(.sourceOver)))]
        case .erase:
            [try pipelines.pipelineState(
                for: InkPipelineKey(.compositor(.sourceOver), blend: .destinationOut)
            )]
        case .multiply:
            [try planePipeline(.multiplyCovered), try planePipeline(.multiplyUncovered)]
        case .screen:
            [try planePipeline(.screen)]
        }
    }

    private func planePipeline(_ blend: PlaneBlend) throws -> any MTLRenderPipelineState {
        try context.pipelineState(forKey: "plane.\(blend.rawValue)") {
            // Without an active stroke the compositor returns its base texture unchanged.
            let descriptor = try pipelines.makeDescriptor(
                for: InkPipelineKey(.compositor(.sourceOver))
            )
            descriptor.label = "plane \(blend.rawValue)"
            let color = descriptor.colorAttachments[0]
            switch blend {
            case .multiplyCovered:
                // S * D + D * (1 - Sa), alpha unchanged
                color?.sourceRGBBlendFactor = .destinationColor
                color?.destinationRGBBlendFactor = .oneMinusSourceAlpha
                color?.sourceAlphaBlendFactor = .zero
                color?.destinationAlphaBlendFactor = .one
            case .multiplyUncovered:
                // + S * (1 - Da), nothing on opaque paper
                color?.sourceRGBBlendFactor = .oneMinusDestinationAlpha
                color?.destinationRGBBlendFactor = .one
                color?.sourceAlphaBlendFactor = .oneMinusDestinationAlpha
                color?.destinationAlphaBlendFactor = .one
            case .screen:
                // S + D * (1 - S)
                color?.sourceRGBBlendFactor = .one
                color?.destinationRGBBlendFactor = .oneMinusSourceColor
                color?.sourceAlphaBlendFactor = .one
                color?.destinationAlphaBlendFactor = .oneMinusSourceAlpha
            }
            return try context.device.makeRenderPipelineState(descriptor: descriptor)
        }
    }

    // MARK: - Textures

    /// Concurrency safety (`@unchecked Sendable`): in the pool or with exactly one command buffer.
    private struct ScratchTexture: @unchecked Sendable {
        let texture: any MTLTexture
        var byteCount: Int { texture.width * texture.height * 4 }
    }

    /// A texture of at least the given size, with undefined contents. It goes back to the pool
    /// when `commandBuffer` is done, because the next user may be on another queue.
    private func borrowScratch(
        width: Int, height: Int, until commandBuffer: any MTLCommandBuffer
    ) throws -> any MTLTexture {
        let pooled = idleScratches.withLock { idle -> ScratchTexture? in
            idle.firstIndex { $0.texture.width >= width && $0.texture.height >= height }
                .map { idle.remove(at: $0) }
        }
        let step = Self.scratchStep
        let scratch = try pooled ?? ScratchTexture(texture: makeTexture(
            width: (width + step - 1) / step * step, height: (height + step - 1) / step * step,
            storageMode: .private
        ))
        commandBuffer.addCompletedHandler { @Sendable [self] _ in
            recycle(scratch)
        }
        return scratch.texture
    }

    private func recycle(_ scratch: ScratchTexture) {
        let limit = Self.maxIdleScratchBytes
        guard scratch.byteCount <= limit else { return }
        idleScratches.withLock { idle in
            idle.append(scratch)
            while idle.reduce(0, { $0 + $1.byteCount }) > limit {
                idle.removeFirst()
            }
        }
    }

    private func makeTexture(
        width: Int, height: Int, storageMode: MTLStorageMode
    ) throws -> any MTLTexture {
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: .bgra8Unorm, width: width, height: height, mipmapped: false
        )
        descriptor.storageMode = storageMode
        descriptor.usage = [.renderTarget, .shaderRead]
        guard let texture = context.device.makeTexture(descriptor: descriptor) else {
            throw CanvasRenderError.allocationFailed
        }
        return texture
    }
}

// MARK: - Pixel geometry

private extension RenderRegion {
    var fullRect: MTLScissorRect {
        MTLScissorRect(x: 0, y: 0, width: pixelWidth, height: pixelHeight)
    }

    func viewport(shiftedBy x: Int, _ y: Int) -> MTLViewport {
        MTLViewport(
            originX: Double(x), originY: Double(y),
            width: Double(pixelWidth), height: Double(pixelHeight), znear: 0, zfar: 1
        )
    }

    /// Pixels touched by something inside `bounds`, or `nil` when it lies outside the region.
    /// One extra pixel on every side holds soft edges and stamps enlarged to the minimum size.
    func pixelRect(of bounds: CGRect) -> MTLScissorRect? {
        let left = max(((bounds.minX - origin.x) * scale).rounded(.down) - 1, 0)
        let top = max(((bounds.minY - origin.y) * scale).rounded(.down) - 1, 0)
        let right = min(((bounds.maxX - origin.x) * scale).rounded(.up) + 1, CGFloat(pixelWidth))
        let bottom = min(((bounds.maxY - origin.y) * scale).rounded(.up) + 1, CGFloat(pixelHeight))
        guard left < right, top < bottom else { return nil }
        return MTLScissorRect(
            x: Int(left), y: Int(top), width: Int(right - left), height: Int(bottom - top)
        )
    }
}
