import CoreGraphics
import Metal
import os
import simd

// Types shared by the page canvas, its tiles, the live Metal canvas and export.

// MARK: - Strokes

public struct StrokeID: Hashable, Sendable {
    public let lo: UInt64
    public let hi: UInt64

    public init(lo: UInt64, hi: UInt64) {
        self.lo = lo
        self.hi = hi
    }
}

/// How a finished stroke mixes with what is already on the page.
public enum InkStrokeRole: Sendable, Equatable {
    /// Pens and pencil: overlapping parts add up.
    case ink
    /// Watercolour: a stroke that crosses itself does not get denser.
    case isolated
    /// Like `isolated`, and drawn on the highlighter plane.
    case highlighter
}

/// Finished geometry of one stroke in page points.
///
/// Concurrency safety (`@unchecked Sendable`): `buffer` is never written after `init`.
public struct StrokeGeometry: @unchecked Sendable {
    public enum Content: Sendable, Equatable {
        /// `InkRibbonVertex` triangle list.
        case ribbon(vertexCount: Int)
        /// `StampInstance` array. `largestRadii` picks the stamp path for the whole stroke;
        /// `atlasID` picks the brush tip.
        case stamps(count: Int, largestRadii: SIMD2<Float>, atlasID: UInt16)
    }

    public let id: StrokeID
    public let role: InkStrokeRole
    public let content: Content
    public let buffer: any MTLBuffer
    /// Every painted point lies inside.
    public let bounds: CGRect

    public init(
        id: StrokeID,
        role: InkStrokeRole,
        content: Content,
        buffer: any MTLBuffer,
        bounds: CGRect
    ) {
        self.id = id
        self.role = role
        self.content = content
        self.buffer = buffer
        self.bounds = bounds
    }
}

/// The two stacked ink planes of a page. The highlighter has its own so that it can multiply with
/// the paper below.
public enum InkPlane: Sendable, CaseIterable {
    case ink
    case highlighter

    public func contains(_ role: InkStrokeRole) -> Bool {
        (role == .highlighter) == (self == .highlighter)
    }
}

/// Read access to the finished strokes of one page. Called from several background threads at
/// once, so implementations hand out immutable snapshots.
public protocol PageInkSource: AnyObject, Sendable {
    /// Strokes of `plane` whose bounds touch `pageRect`, in drawing order.
    /// Soft edges reach half a pixel past the bounds, so ask for one pixel more than you draw.
    func strokes(in pageRect: CGRect, plane: InkPlane) -> [StrokeGeometry]
}

// MARK: - Rendering

/// A rectangle of the page (points, y down) mapped onto a pixel grid.
public struct RenderRegion: Sendable, Equatable {
    /// Top left corner in page points.
    public let origin: CGPoint
    /// Pixels per page point, display scale included.
    public let scale: CGFloat
    public let pixelWidth: Int
    public let pixelHeight: Int
    /// Copied into each display job. Export and thumbnails keep the original palette.
    var darkPaper = false

    public init(origin: CGPoint, scale: CGFloat, pixelWidth: Int, pixelHeight: Int) {
        self.origin = origin
        self.scale = scale
        self.pixelWidth = pixelWidth
        self.pixelHeight = pixelHeight
    }

    /// Smallest whole-pixel region that covers `pageRect`.
    public init(covering pageRect: CGRect, scale: CGFloat) {
        self.init(
            origin: pageRect.origin,
            scale: scale,
            pixelWidth: max(1, Int((pageRect.width * scale).rounded(.up))),
            pixelHeight: max(1, Int((pageRect.height * scale).rounded(.up)))
        )
    }

    /// The part of the page the pixels really cover.
    public var pageRect: CGRect {
        CGRect(
            x: origin.x,
            y: origin.y,
            width: CGFloat(pixelWidth) / scale,
            height: CGFloat(pixelHeight) / scale
        )
    }

    public var byteCount: Int { pixelWidth * pixelHeight * 4 }

    public var uniforms: FrameUniforms {
        let rect = pageRect
        let sx = Float(2 / rect.width)
        let sy = Float(-2 / rect.height)
        return FrameUniforms(
            viewProjection: simd_float4x4(
                SIMD4(sx, 0, 0, 0),
                SIMD4(0, sy, 0, 0),
                SIMD4(0, 0, 1, 0),
                SIMD4(-1 - Float(rect.minX) * sx, 1 - Float(rect.minY) * sy, 0, 1)
            ),
            viewportSizePx: SIMD2(Float(pixelWidth), Float(pixelHeight)),
            zoomScale: Float(scale)
        )
    }
}

/// Draws finished strokes. The only code that turns `StrokeGeometry` into pixels, so tiles, the
/// zoom bridge, the live canvas and export all look the same.
public protocol StrokeRendering: Sendable {
    /// Encodes `strokes` in order on top of what `target` holds. `target` is `.bgra8Unorm`,
    /// premultiplied, and has the pixel size of `region`.
    ///
    /// - Parameter highlighterMode: `sourceOver` on a plane of its own that is blended with the
    ///   paper later, otherwise `multiply` on light and `screen` on dark paper.
    func encode(
        _ strokes: [StrokeGeometry],
        in region: RenderRegion,
        into target: any MTLTexture,
        highlighterMode: InkCompositeMode,
        commandBuffer: any MTLCommandBuffer
    ) throws

    /// Draws `strokes` on a transparent background and waits for the GPU. Never call it on the
    /// main thread.
    func image(of strokes: [StrokeGeometry], in region: RenderRegion) throws -> CGImage
}

public enum CanvasRenderError: Error, Sendable, Equatable {
    /// The region exceeds the bitmap limits even at the smallest allowed scale.
    case bitmapTooLarge
    case allocationFailed
    case gpuFailure
}

// MARK: - Memory

/// Upper bound for a single bitmap or texture. T-018 replaces the system implementation with its
/// full memory guard.
public protocol BitmapBudget: Sendable {
    var maxSingleBitmapBytes: Int { get }
}

/// A quarter of the memory the process may still allocate, backed by `MemoryBudgetGuard`.
public struct SystemBitmapBudget: BitmapBudget {
    private let provider: any MemoryBudgetProvider

    public init(provider: any MemoryBudgetProvider = MemoryBudgetGuard.shared) {
        self.provider = provider
    }

    public var maxSingleBitmapBytes: Int {
        provider.maxSingleBitmapBytes
    }
}

/// Hard limits of every bitmap (`architecture.md` section 5).
public enum BitmapLimits {
    public static let maxAxisPx = 16_384
    public static let maxTotalPx = 100_000_000

    /// Largest scale up to `scale` at which `size` (points) respects all limits, or `nil` when
    /// that would be below `minimum`.
    public static func clampedScale(
        _ scale: CGFloat,
        for size: CGSize,
        budget: any BitmapBudget,
        minimum: CGFloat = 0.1
    ) -> CGFloat? {
        guard size.width > 0, size.height > 0, scale > 0,
              size.width.isFinite, size.height.isFinite, scale.isFinite
        else { return nil }
        let maxPx = min(CGFloat(maxTotalPx), CGFloat(budget.maxSingleBitmapBytes / 4))
        var result = scale
        // Rounding each side up to whole pixels can cross a limit again, so shrink until it fits.
        for _ in 0..<32 {
            let width = (size.width * result).rounded(.up)
            let height = (size.height * result).rounded(.up)
            let shrink = min(
                CGFloat(maxAxisPx) / max(width, height), (maxPx / (width * height)).squareRoot()
            )
            if shrink >= 1 { return result >= minimum ? result : nil }
            result *= shrink * 0.9999
            if result < minimum { return nil }
        }
        return nil
    }
}

// MARK: - Census

/// Live counts of the expensive canvas objects, for tests and the T-018 debug panel.
public final class CanvasCensus: Sendable {
    public struct Snapshot: Sendable, Equatable {
        /// Pages that currently own a `CAMetalLayer` drawable pool.
        public var liveMetalCanvases = 0
        /// Bytes of textures and bitmaps held by live canvases and zoom bridges.
        public var bitmapBytes = 0
        public var tilesInFlight = 0
        /// Renders that were drawn smaller, or not at all, because of `BitmapLimits`.
        public var clampedRenders = 0

        public init() {}
    }

    public static let shared = CanvasCensus()

    private let state = OSAllocatedUnfairLock(initialState: Snapshot())

    public init() {}

    public var snapshot: Snapshot { state.withLock { $0 } }

    public func update(_ change: @Sendable (inout Snapshot) -> Void) {
        state.withLock { change(&$0) }
    }
}
