import Metal
import simd

// MARK: - Mirrors of ShaderTypes.h
// Swift cannot import that header, so ShaderRenderTests compares these with the compiled shaders.

/// `[[buffer(n)]]` slots.
public enum InkBufferIndex {
    /// `InkRibbonVertex[]`, `InkVertex[]` or `StampInstance[]`.
    public static let vertices = 0
    /// `FrameUniforms`.
    public static let uniforms = 1
    /// `StrokeStyleUniforms`.
    public static let style = 2
}

/// `[[texture(n)]]` slots.
public enum InkTextureIndex {
    /// Compositor: finished ink of the page.
    public static let base = 0
    /// Stamps: brush tip.
    public static let brush = 0
    /// Compositor: isolated active stroke. Bind `nil` when no stroke is active.
    public static let activeStroke = 1
}

/// `[[function_constant(n)]]` slots.
enum InkFunctionConstantIndex {
    static let hasTexture = 0
    static let blendMode = 1
    static let debugPredictedTint = 2
    static let paperMode = 3
}

/// A specialization of the ink fragments. Never applied to a finished composite.
enum PaperMode: UInt32, Sendable {
    case original = 0
    case dark = 1
    case marker = 2

    init(dark: Bool, role: InkStrokeRole) {
        self = dark ? (role == .highlighter ? .marker : .dark) : .original
    }
}

/// How `fragment_dual_compositor` puts the active stroke on the page.
///
/// The highlighter's "automatic" mode is not a shader mode: the caller picks `multiply` on light
/// paper and `screen` on dark paper.
public enum InkCompositeMode: UInt32, CaseIterable, Sendable {
    case sourceOver = 0
    case multiply = 1
    case erase = 2
    case screen = 3
}

/// Uniforms of the compositor and the ephemeral overlay (32 bytes).
public struct StrokeStyleUniforms: Sendable, Equatable {
    /// Extra opacity of the whole active stroke, normally `1`.
    ///
    /// Not the place for `BrushConfigC.opacity`: Rust already multiplies that into the vertex
    /// colours and stamp opacities of every path. Pencil and watercolour exist only as stamps;
    /// the ribbon paths and `ink_stroke_end` return no vertices for them.
    public var activeOpacity: Float
    /// Radius of the laser's hot core relative to the stroke; `0` draws a plain stroke.
    public var laserCoreRatio: Float
    public var reserved: SIMD2<Float> = .zero
    /// Premultiplied.
    public var laserCoreColor: SIMD4<Float>

    public init(
        activeOpacity: Float = 1,
        laserCoreRatio: Float = 0,
        laserCoreColor: SIMD4<Float> = SIMD4(repeating: 1)
    ) {
        self.activeOpacity = activeOpacity
        self.laserCoreRatio = laserCoreRatio
        self.laserCoreColor = laserCoreColor
    }
}

// MARK: - Pipeline key

public enum InkVertexLayout: Sendable {
    /// 24-byte `InkRibbonVertex`.
    case ribbon
    /// 56-byte `InkVertex`.
    case full
}

/// A vertex + fragment function pair with its function constants.
public enum InkShader: Hashable, Sendable {
    /// Largest `[[point_size]]` Apple GPUs rasterize.
    public static let maxPointSizePx: Float = 511

    /// `.triangle`, expanded triangle list.
    case ribbon(InkVertexLayout)
    /// `.point`, one vertex per stamp.
    case pointStamp(textured: Bool)
    /// `.triangleStrip`, four vertices and one instance per stamp.
    case instancedStamp(textured: Bool)
    /// `.triangle`, three vertices, no vertex buffer.
    case compositor(InkCompositeMode)
    /// `.triangle`, `InkRibbonVertex` list: predicted tail or laser trail.
    case ephemeral(debugPredictedTint: Bool)

    /// Picks the stamp path for `radii` (`StampInstance.size`), or for a whole batch when given
    /// its largest stamp. Points are cheaper but cannot be oval or exceed `maxPointSizePx`; both
    /// paths draw the same picture for stamps from 2 to `maxPointSizePx` pixels; only points fade
    /// smaller ones cleanly.
    public static func stamp(radii: SIMD2<Float>, zoomScale: Float, textured: Bool) -> InkShader {
        if radii.x == radii.y, 2 * radii.x * zoomScale <= maxPointSizePx {
            return .pointStamp(textured: textured)
        }
        return .instancedStamp(textured: textured)
    }

    fileprivate var vertexFunction: String {
        switch self {
        case .ribbon(.ribbon), .ephemeral: "vertex_stroke_ribbon"
        case .ribbon(.full): "vertex_stroke_full"
        case .pointStamp: "vertex_point_stamp"
        case .instancedStamp: "vertex_instanced_stamp"
        case .compositor: "vertex_fullscreen_triangle"
        }
    }

    fileprivate var fragmentFunction: String {
        switch self {
        case .ribbon: "fragment_stroke_ribbon"
        case .pointStamp: "fragment_point_stamp"
        case .instancedStamp: "fragment_instanced_stamp"
        case .compositor: "fragment_dual_compositor"
        case .ephemeral: "fragment_ephemeral_overlay"
        }
    }

    fileprivate var constantValues: MTLFunctionConstantValues {
        var hasTexture = false
        var blendMode = InkCompositeMode.sourceOver.rawValue
        var debugTint = false
        switch self {
        case .pointStamp(let textured), .instancedStamp(let textured): hasTexture = textured
        case .compositor(let mode): blendMode = mode.rawValue
        case .ephemeral(let tint): debugTint = tint
        case .ribbon: break
        }
        let values = MTLFunctionConstantValues()
        values.setConstantValue(&hasTexture, type: .bool, index: InkFunctionConstantIndex.hasTexture)
        values.setConstantValue(&blendMode, type: .uint, index: InkFunctionConstantIndex.blendMode)
        values.setConstantValue(
            &debugTint, type: .bool, index: InkFunctionConstantIndex.debugPredictedTint
        )
        return values
    }

    /// Unique 4-bit code used in `InkPipelineKey.cacheKey`.
    fileprivate var code: UInt64 {
        switch self {
        case .ribbon(.ribbon): 0
        case .ribbon(.full): 1
        case .pointStamp(let textured): textured ? 3 : 2
        case .instancedStamp(let textured): textured ? 5 : 4
        case .ephemeral(let tint): tint ? 7 : 6
        case .compositor(let mode): 8 + UInt64(mode.rawValue)
        }
    }
}

/// Fixed-function blending of premultiplied colours into the render target.
public enum InkBlend: UInt8, CaseIterable, Sendable {
    /// Normal ink, and the compositor.
    case sourceOver = 0
    /// Highlighter, watercolour and the live eraser mask inside `texActiveStroke`: a stroke that
    /// crosses itself does not get denser.
    case maximum = 1
    /// Bakes an eraser stroke into `texBase`. Useless on a cleared target; preview the eraser
    /// with `.maximum` into `texActiveStroke` and `InkCompositeMode.erase`.
    case destinationOut = 2
}

/// Everything that makes one `MTLRenderPipelineState` different from another.
public struct InkPipelineKey: Hashable, Sendable {
    public var shader: InkShader
    public var blend: InkBlend
    /// Must be a non-sRGB format: ink colours are display-encoded already.
    public var pixelFormat: MTLPixelFormat
    public var sampleCount: Int
    var paperMode: PaperMode = .original

    public init(
        _ shader: InkShader,
        blend: InkBlend = .sourceOver,
        pixelFormat: MTLPixelFormat = .bgra8Unorm,
        sampleCount: Int = 1
    ) {
        self.shader = shader
        self.blend = blend
        self.pixelFormat = pixelFormat
        self.sampleCount = sampleCount
    }

    /// Key for `MetalDeviceContext`'s cache. At most 15 characters, which Swift keeps inside the
    /// `String` value, so a lookup does not touch the heap.
    var cacheKey: String {
        let packed = shader.code
            | UInt64(blend.rawValue) << 4
            | UInt64(paperMode.rawValue) << 6
            | UInt64(truncatingIfNeeded: sampleCount & 0xFF) << 8
            | UInt64(pixelFormat.rawValue) << 16
        return String(packed, radix: 16)
    }
}

// MARK: - PipelineLibrary

/// Builds specialized ink pipelines on demand and keeps them in `MetalDeviceContext`'s cache.
///
/// The first request for a key compiles it and can take milliseconds: request the pipelines a
/// canvas needs before its first frame.
public struct PipelineLibrary: Sendable {
    public let context: MetalDeviceContext

    public init(context: MetalDeviceContext) {
        self.context = context
    }

    public func pipelineState(for key: InkPipelineKey) throws -> any MTLRenderPipelineState {
        try context.pipelineState(forKey: key.cacheKey) {
            try context.device.makeRenderPipelineState(descriptor: makeDescriptor(for: key))
        }
    }

    func makeDescriptor(for key: InkPipelineKey) throws -> MTLRenderPipelineDescriptor {
        let library = try context.requireDefaultLibrary()
        let constants = key.shader.constantValues
        var mode = key.paperMode.rawValue
        constants.setConstantValue(&mode, type: .uint, index: InkFunctionConstantIndex.paperMode)
        let descriptor = MTLRenderPipelineDescriptor()
        descriptor.label = "\(key.shader) \(key.blend)"
        descriptor.vertexFunction = try library.makeFunction(
            name: key.shader.vertexFunction, constantValues: constants
        )
        descriptor.fragmentFunction = try library.makeFunction(
            name: key.shader.fragmentFunction, constantValues: constants
        )
        descriptor.rasterSampleCount = key.sampleCount

        let color = descriptor.colorAttachments[0]
        color?.pixelFormat = key.pixelFormat
        color?.isBlendingEnabled = true
        color?.sourceRGBBlendFactor = key.blend == .destinationOut ? .zero : .one
        color?.sourceAlphaBlendFactor = key.blend == .destinationOut ? .zero : .one
        // `.max` ignores both factors.
        color?.destinationRGBBlendFactor = .oneMinusSourceAlpha
        color?.destinationAlphaBlendFactor = .oneMinusSourceAlpha
        color?.rgbBlendOperation = key.blend == .maximum ? .max : .add
        color?.alphaBlendOperation = key.blend == .maximum ? .max : .add
        return descriptor
    }
}
