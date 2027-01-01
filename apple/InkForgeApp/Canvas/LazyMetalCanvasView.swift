import Metal
import os
import QuartzCore
import UIKit

/// GPU objects shared by all pages of the app.
public struct CanvasResources: Sendable {
    public let context: MetalDeviceContext
    public let renderer: any StrokeRendering
    public let tips: BrushTipAtlas
    /// Limits the frames in flight, for the buffers of the frame driver as well. The app installs
    /// its lifecycle observers, which stop all live drawing in the background.
    public let frames: FrameSynchronizer
    public let budget: any BitmapBudget
    public let census: CanvasCensus
    let pipelines: PipelineLibrary

    /// Create it once, off the main thread: it compiles the pipelines of the live canvas, so that
    /// the first stroke does not have to.
    public init(
        context: MetalDeviceContext,
        renderer: any StrokeRendering,
        tips: BrushTipAtlas,
        frames: FrameSynchronizer,
        budget: any BitmapBudget = SystemBitmapBudget(),
        census: CanvasCensus = .shared
    ) throws {
        self.context = context
        self.renderer = renderer
        self.tips = tips
        self.frames = frames
        self.budget = budget
        self.census = census
        let pipelines = PipelineLibrary(context: context)
        self.pipelines = pipelines

        let inkShaders: [InkShader] = [
            .ribbon(.ribbon),
            .pointStamp(textured: false), .pointStamp(textured: true),
            .instancedStamp(textured: false), .instancedStamp(textured: true)
        ]
        for shader in inkShaders {
            for blend in [InkBlend.sourceOver, .maximum] {
                var key = InkPipelineKey(shader, blend: blend)
                for mode in [PaperMode.original, .dark, .marker] where mode != .marker || blend == .maximum {
                    key.paperMode = mode
                    _ = try pipelines.pipelineState(for: key)
                }
            }
        }
        _ = try pipelines.pipelineState(for: InkPipelineKey(.ephemeral(debugPredictedTint: false)))
        _ = try pipelines.pipelineState(for: InkPipelineKey(.compositor(.sourceOver)))
        _ = try pipelines.pipelineState(for: InkPipelineKey(.compositor(.erase)))
    }
}

/// The part of a vertex buffer that one frame draws, in page points.
public struct LiveInk {
    public let content: StrokeGeometry.Content
    public let buffer: any MTLBuffer
    /// Index of the first vertex or stamp.
    public let first: Int

    let isLaser: Bool

    public init(content: StrokeGeometry.Content, buffer: any MTLBuffer, first: Int = 0, isLaser: Bool = false) {
        self.isLaser = isLaser
        self.content = content
        self.buffer = buffer
        self.first = first
    }
}

/// The Metal canvas of the page the user draws on. `PageCanvasView` makes one for the visible part
/// of the page and drops it soon after the last stroke.
///
/// It first shows only the live stroke, above the tiles. Once it has a base picture with all
/// finished ink of `planes`, it shows that too, and the tiles of those planes must be hidden.
final class LazyMetalCanvasView: UIView {
    enum Tool: Equatable {
        case stroke(InkStrokeRole)
        case eraser
    }

    /// With two, `nextDrawable()` would stall the main thread whenever a frame is late.
    private static let drawableCount = 3

    override class var layerClass: AnyClass { CAMetalLayer.self }

    let region: RenderRegion
    /// In drawing order.
    let planes: [InkPlane]
    /// `true` while the canvas replaces the tiles of `planes`.
    private(set) var showsBase = false
    private(set) var isLoadingBase = false

    private let resources: CanvasResources
    private let uniforms: FrameUniforms
    // Reused, so that a frame does not allocate them.
    private let screenPass = LazyMetalCanvasView.makeClearingPass()
    private let scratchPass = LazyMetalCanvasView.makeClearingPass()

    private(set) var tool: Tool?
    private var share: CensusShare?
    /// All finished ink of `planes`.
    private var base: (any MTLTexture)?
    /// The live stroke alone, while its role or the eraser needs it.
    private var scratch: (any MTLTexture)?
    private var baseLoad: Task<Void, Never>?

    /// The pixels of a canvas for `visibleRect`, on the pixel grid of the page.
    static func region(
        covering visibleRect: CGRect, scale: CGFloat, resources: CanvasResources
    ) -> RenderRegion? {
        guard scale > 0 else { return nil }
        // Moving the corner to a whole pixel can add one.
        let size = CGSize(
            width: visibleRect.width + 1 / scale, height: visibleRect.height + 1 / scale
        )
        let allowed = BitmapLimits.clampedScale(scale, for: size, budget: resources.budget)
        if allowed != scale {
            resources.census.update { $0.clampedRenders += 1 }
        }
        guard let allowed else { return nil }
        guard allowed == scale else { return RenderRegion(covering: visibleRect, scale: allowed) }
        let x = (visibleRect.minX * scale).rounded(.down) / scale
        let y = (visibleRect.minY * scale).rounded(.down) / scale
        return RenderRegion(
            covering: CGRect(x: x, y: y, width: visibleRect.maxX - x, height: visibleRect.maxY - y),
            scale: scale
        )
    }

    init(region: RenderRegion, planes: [InkPlane], resources: CanvasResources) {
        self.region = region
        self.planes = planes
        self.resources = resources
        uniforms = region.uniforms
        super.init(frame: region.pageRect)
        isUserInteractionEnabled = false
        isOpaque = false

        guard let metalLayer = layer as? CAMetalLayer else { return }
        metalLayer.device = resources.context.device
        metalLayer.pixelFormat = .bgra8Unorm
        // The same colour space as the tiles, or colours would change when the pen lifts.
        metalLayer.colorspace = CGColorSpace(name: CGColorSpace.sRGB)
        metalLayer.isOpaque = false
        metalLayer.framebufferOnly = true
        metalLayer.maximumDrawableCount = Self.drawableCount
        metalLayer.presentsWithTransaction = false
        metalLayer.drawableSize = CGSize(width: region.pixelWidth, height: region.pixelHeight)
        share = CensusShare(
            bytes: region.byteCount * Self.drawableCount, census: resources.census
        )
    }

    required init?(coder: NSCoder) {
        return nil
    }

    /// Permanent. Frames in flight keep their own references.
    func releaseGPUResources() {
        baseLoad?.cancel()
        baseLoad = nil
        isLoadingBase = false
        showsBase = false
        tool = nil
        base = nil
        scratch = nil
        share = nil
        removeFromSuperview()
    }

    // MARK: - Live drawing

    /// Returns `false` when there is no memory for the live picture.
    func begin(_ newTool: Tool) -> Bool {
        endTool()
        if newTool != .stroke(.ink) {
            scratch = makeTexture(label: "scratch")
            guard scratch != nil else { return false }
        }
        tool = newTool
        return true
    }

    /// Takes over one permit of `CanvasResources.frames`. Returns `false` when nothing was drawn;
    /// the previous picture then stays on screen.
    func drawFrame(
        _ ink: LiveInk,
        predicted: LiveInk?,
        slot: Int,
        onComplete: @escaping @Sendable (Int, CFTimeInterval) -> Void
    ) -> Bool {
        // While the base loads, the screen may show a finished stroke that is in no picture yet.
        guard let tool, !isLoadingBase, tool != .eraser || showsBase else {
            resources.frames.abandonSlot()
            return false
        }
        return present(
            ink, predicted, withTransaction: false, slot: slot, onComplete: onComplete
        )
    }

    /// Ends the live stroke and adds its final geometry to the base. Returns `false` when there is
    /// no base yet: the last frame then stays on screen until `loadBase` is done.
    func finishStroke(_ stroke: StrokeGeometry) -> Bool {
        endTool()
        guard showsBase, !isLoadingBase, let base, !resources.frames.isBackgrounded,
              let commands = resources.context.commandQueue.makeCommandBuffer()
        else { return false }
        do {
            try resources.renderer.encode(
                [stroke], in: region, into: base, highlighterMode: .sourceOver,
                commandBuffer: commands
            )
        } catch {
            return false
        }
        commands.commit()
        return presentFinishedInk(withTransaction: false)
    }

    /// Ends the eraser and leaves its last preview on screen.
    func finishErasing() {
        endTool()
    }

    /// Removes the live stroke or the eraser preview from the screen.
    func cancel() {
        endTool()
        if !isLoadingBase {
            _ = presentFinishedInk(withTransaction: false)
        }
    }

    private func endTool() {
        tool = nil
        if scratch != nil {
            scratch = nil
            share?.add(-region.byteCount)
        }
    }

    // MARK: - Base picture

    /// Draws all finished ink of `planes` in the background and then shows it.
    ///
    /// `completion` gets `showsBase`. It runs in the transaction that puts the picture on screen,
    /// so tiles hidden there never leave a gap. A new load or `releaseGPUResources()` drops it.
    func loadBase(
        from source: any PageInkSource, completion: @escaping @MainActor (Bool) -> Void
    ) {
        baseLoad?.cancel()
        if base == nil {
            base = makeTexture(label: "base")
        }
        guard let base else {
            completion(false)
            return
        }
        isLoadingBase = true
        let job = BaseJob(
            texture: base, region: region, planes: planes, source: source, resources: resources
        )
        baseLoad = Task { [weak self] in
            let isLoaded = await job.run()
            guard !Task.isCancelled, let self else { return }
            self.isLoadingBase = false
            self.showsBase = isLoaded
            self.showsBase = isLoaded && self.presentFinishedInk(withTransaction: true)
            completion(self.showsBase)
            // The picture waits for the end of the transaction, a live frame does not. Drawn in
            // between, the live stroke would come first and then be wiped off the screen.
            CATransaction.flush()
        }
    }

    // MARK: - Frames

    private func presentFinishedInk(withTransaction: Bool) -> Bool {
        guard resources.frames.acquireSlot() else { return false }
        return present(
            nil, nil, withTransaction: withTransaction, slot: 0, onComplete: { _, _ in }
        )
    }

    /// Owns a frame permit: the command buffer gets it, or it goes back at once.
    private func present(
        _ ink: LiveInk?,
        _ predicted: LiveInk?,
        withTransaction: Bool,
        slot: Int,
        onComplete: @escaping @Sendable (Int, CFTimeInterval) -> Void
    ) -> Bool {
        let frames = resources.frames
        guard let metalLayer = layer as? CAMetalLayer else {
            frames.abandonSlot()
            return false
        }
        if metalLayer.presentsWithTransaction != withTransaction {
            metalLayer.presentsWithTransaction = withTransaction
        }
        guard let drawable = metalLayer.nextDrawable(),
              let commands = resources.context.commandQueue.makeCommandBuffer(),
              encode(ink, predicted, into: drawable.texture, on: commands)
        else {
            frames.recordDroppedFrame()
            frames.abandonSlot()
            return false
        }
        frames.attachCompletion(to: commands, slotIndex: slot, onComplete: onComplete)
        if withTransaction {
            commands.commit()
            commands.waitUntilScheduled()
            drawable.present()
        } else {
            commands.present(drawable)
            commands.commit()
        }
        return true
    }

    private func encode(
        _ ink: LiveInk?,
        _ predicted: LiveInk?,
        into target: any MTLTexture,
        on commands: any MTLCommandBuffer
    ) -> Bool {
        var isolated: (any MTLTexture)?
        if let ink, let scratch {
            guard let encoder = makeEncoder(scratchPass, on: scratch, commands) else { return false }
            draw(ink, blend: .maximum, on: encoder)
            if let predicted {
                draw(predicted, blend: .maximum, on: encoder)
            }
            encoder.endEncoding()
            isolated = scratch
        }

        guard let encoder = makeEncoder(screenPass, on: target, commands) else { return false }
        if showsBase, let base {
            composite(isolated, over: base, on: encoder)
        } else if let isolated {
            composite(nil, over: isolated, on: encoder)
        }
        if isolated == nil, let ink {
            draw(ink, blend: .sourceOver, on: encoder)
            if let predicted {
                draw(predicted, blend: .sourceOver, on: encoder)
            }
        }
        encoder.endEncoding()
        return true
    }

    private func draw(_ ink: LiveInk, blend: InkBlend, on encoder: any MTLRenderCommandEncoder) {
        let shader: InkShader
        var tip: (any MTLTexture)?
        switch ink.content {
        case .ribbon(let vertexCount):
            guard vertexCount > 0 else { return }
            shader = ink.isLaser ? .ephemeral(debugPredictedTint: false) : .ribbon(.ribbon)
        case .stamps(let count, let largestRadii, let atlasID):
            guard count > 0 else { return }
            tip = resources.tips.texture(forAtlasID: atlasID)
            shader = InkShader.stamp(
                radii: largestRadii, zoomScale: uniforms.zoomScale, textured: tip != nil
            )
        }
        var key = InkPipelineKey(shader, blend: blend)
        if !ink.isLaser, case .stroke(let role) = tool {
            key.paperMode = PaperMode(dark: region.darkPaper, role: role)
        }
        guard let pipeline = try? resources.pipelines.pipelineState(for: key) else { return }

        var frameUniforms = uniforms
        encoder.setRenderPipelineState(pipeline)
        encoder.setVertexBuffer(ink.buffer, offset: 0, index: InkBufferIndex.vertices)
        encoder.setVertexBytes(
            &frameUniforms, length: MemoryLayout<FrameUniforms>.stride,
            index: InkBufferIndex.uniforms
        )
        if ink.isLaser {
            var style = StrokeStyleUniforms(laserCoreRatio: 0.3)
            encoder.setFragmentBytes(
                &style, length: MemoryLayout<StrokeStyleUniforms>.stride, index: InkBufferIndex.style
            )
        }
        if let tip {
            encoder.setFragmentTexture(tip, index: InkTextureIndex.brush)
        }
        switch ink.content {
        case .ribbon(let vertexCount):
            encoder.drawPrimitives(
                type: .triangle, vertexStart: ink.first, vertexCount: vertexCount
            )
        case .stamps(let count, _, _):
            if case .instancedStamp = shader {
                encoder.drawPrimitives(
                    type: .triangleStrip, vertexStart: 0, vertexCount: 4, instanceCount: count,
                    baseInstance: ink.first
                )
            } else {
                encoder.drawPrimitives(type: .point, vertexStart: ink.first, vertexCount: count)
            }
        }
    }

    /// Without `active` the shader copies `under`.
    private func composite(
        _ active: (any MTLTexture)?,
        over under: any MTLTexture,
        on encoder: any MTLRenderCommandEncoder
    ) {
        let mode: InkCompositeMode = tool == .eraser ? .erase : .sourceOver
        let key = InkPipelineKey(.compositor(mode))
        guard let pipeline = try? resources.pipelines.pipelineState(for: key) else { return }
        var style = StrokeStyleUniforms()
        encoder.setRenderPipelineState(pipeline)
        encoder.setFragmentTexture(under, index: InkTextureIndex.base)
        encoder.setFragmentTexture(active, index: InkTextureIndex.activeStroke)
        encoder.setFragmentBytes(
            &style, length: MemoryLayout<StrokeStyleUniforms>.stride, index: InkBufferIndex.style
        )
        encoder.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3)
    }

    private func makeEncoder(
        _ pass: MTLRenderPassDescriptor,
        on texture: any MTLTexture,
        _ commands: any MTLCommandBuffer
    ) -> (any MTLRenderCommandEncoder)? {
        pass.colorAttachments[0].texture = texture
        // The descriptor must not keep a drawable alive.
        defer { pass.colorAttachments[0].texture = nil }
        return commands.makeRenderCommandEncoder(descriptor: pass)
    }

    private static func makeClearingPass() -> MTLRenderPassDescriptor {
        let pass = MTLRenderPassDescriptor()
        pass.colorAttachments[0].loadAction = .clear
        pass.colorAttachments[0].storeAction = .store
        pass.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 0)
        return pass
    }

    private func makeTexture(label: String) -> (any MTLTexture)? {
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: .bgra8Unorm, width: region.pixelWidth, height: region.pixelHeight,
            mipmapped: false
        )
        descriptor.storageMode = .private
        descriptor.usage = [.renderTarget, .shaderRead]
        guard let share, let texture = resources.context.device.makeTexture(descriptor: descriptor)
        else { return nil }
        texture.label = "com.inkforge.canvas.\(label)"
        share.add(region.byteCount)
        return texture
    }
}

/// Draws all finished ink of some planes into the base texture.
///
/// Concurrency safety (`@unchecked Sendable`): after `init` only the GPU touches `texture`.
private struct BaseJob: @unchecked Sendable {
    private static let queue = DispatchQueue(
        label: "com.inkforge.canvas.base", qos: .userInteractive, autoreleaseFrequency: .workItem
    )

    let texture: any MTLTexture
    let region: RenderRegion
    let planes: [InkPlane]
    let source: any PageInkSource
    let resources: CanvasResources

    func run() async -> Bool {
        await withCheckedContinuation { continuation in
            Self.queue.async {
                continuation.resume(returning: render())
            }
        }
    }

    private func render() -> Bool {
        // Soft edges reach up to a pixel beyond the bounds of a stroke.
        let rect = region.pageRect.insetBy(dx: -1 / region.scale, dy: -1 / region.scale)
        let strokes = planes.flatMap { source.strokes(in: rect, plane: $0) }

        let clear = MTLRenderPassDescriptor()
        clear.colorAttachments[0].texture = texture
        clear.colorAttachments[0].loadAction = .clear
        clear.colorAttachments[0].storeAction = .store
        clear.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 0)
        guard !resources.frames.isBackgrounded,
              let commands = resources.context.commandQueue.makeCommandBuffer(),
              let encoder = commands.makeRenderCommandEncoder(descriptor: clear)
        else { return false }
        encoder.endEncoding()
        do {
            try resources.renderer.encode(
                strokes, in: region, into: texture, highlighterMode: .sourceOver,
                commandBuffer: commands
            )
        } catch {
            return false
        }
        commands.commit()
        commands.waitUntilCompleted()
        return commands.status == .completed
    }
}

/// One canvas in the census. Whatever it counted is taken back when it goes away, however the
/// canvas ends.
private final class CensusShare: Sendable {
    private let census: CanvasCensus
    private let bytes: OSAllocatedUnfairLock<Int>

    init(bytes: Int, census: CanvasCensus) {
        self.census = census
        self.bytes = OSAllocatedUnfairLock(initialState: bytes)
        census.update {
            $0.liveMetalCanvases += 1
            $0.bitmapBytes += bytes
        }
    }

    func add(_ count: Int) {
        bytes.withLock { $0 += count }
        census.update { $0.bitmapBytes += count }
    }

    deinit {
        let held = bytes.withLock { $0 }
        census.update {
            $0.liveMetalCanvases -= 1
            $0.bitmapBytes -= held
        }
    }
}
