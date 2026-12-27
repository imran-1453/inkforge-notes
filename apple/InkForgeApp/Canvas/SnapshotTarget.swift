import CoreGraphics
import Foundation
import Metal

/// What lies behind the ink of a snapshot.
public enum SnapshotBackground: Sendable, Equatable {
    case transparent
    /// Opaque paper in display-encoded sRGB, `0...1`. The highlighter darkens light paper and
    /// brightens dark paper.
    case paper(SIMD3<Double>, isDark: Bool)

    fileprivate var clearColor: MTLClearColor {
        switch self {
        case .transparent: MTLClearColorMake(0, 0, 0, 0)
        case .paper(let color, _): MTLClearColorMake(color.x, color.y, color.z, 1)
        }
    }

    /// Multiplying is also right without paper: laid on white later, the picture looks as if it
    /// had been drawn there, and highlighted text stays dark.
    fileprivate var highlighterMode: InkCompositeMode {
        if case .paper(_, isDark: true) = self { .screen } else { .multiply }
    }
}

/// Pixel grid of one page, cut into horizontal strips of `SnapshotTarget.stripRows` rows. The last
/// strip may be shorter.
public struct StripLayout: Sendable, Equatable {
    public let pageSize: CGSize
    /// Pixels per page point really used. Smaller than requested when a limit was hit.
    public let scale: CGFloat
    public let pixelWidth: Int
    public let pixelHeight: Int

    fileprivate init(pageSize: CGSize, scale: CGFloat) {
        self.pageSize = pageSize
        self.scale = scale
        pixelWidth = Int((pageSize.width * scale).rounded(.up))
        pixelHeight = Int((pageSize.height * scale).rounded(.up))
    }

    public var stripCount: Int {
        (pixelHeight + SnapshotTarget.stripRows - 1) / SnapshotTarget.stripRows
    }

    /// Pixel rows of the page that strip `index` holds.
    public func rows(ofStrip index: Int) -> Range<Int> {
        let first = index * SnapshotTarget.stripRows
        return first..<min(first + SnapshotTarget.stripRows, pixelHeight)
    }
}

/// Renders pages without a screen, for thumbnails and export: both ink planes over plain paper or
/// nothing.
///
/// Whole pages are drawn strip by strip too. Joined strips therefore equal the whole page exactly,
/// and the GPU never holds more than a few strips. Every call waits for the GPU: never use it on
/// the main thread.
public final class SnapshotTarget: Sendable {
    /// Height of a strip, the band height of the export module.
    public static let stripRows = 256

    private let renderer: StrokeRenderer
    private let budget: any BitmapBudget

    public init(renderer: StrokeRenderer, budget: any BitmapBudget = SystemBitmapBudget()) {
        self.renderer = renderer
        self.budget = budget
    }

    /// The whole page, scaled down until it fits into one bitmap. `scale` in the result is the one
    /// really used.
    public func page(
        size: CGSize, scale: CGFloat, ink: any PageInkSource, background: SnapshotBackground
    ) throws -> (image: CGImage, scale: CGFloat) {
        let layout = StripLayout(
            pageSize: size, scale: try allowedScale(scale, forBitmapOf: size)
        )
        let picture = try image(
            of: 0..<layout.stripCount, in: layout, ink: ink, background: background
        )
        return (picture, layout.scale)
    }

    /// Grid for `strip(_:of:ink:background:)`. Only a single strip has to fit into a bitmap, so
    /// very tall pages keep their full scale.
    public func stripLayout(pageSize: CGSize, scale: CGFloat) throws -> StripLayout {
        guard scale > 0, pageSize.width > 0, pageSize.height.isFinite else {
            throw CanvasRenderError.bitmapTooLarge
        }
        // Strips always have the same number of rows, so the budget only limits their width.
        let widest = CGFloat(budget.maxSingleBitmapBytes / (Self.stripRows * 4))
        let fitting = min(scale, widest / pageSize.width)
        let strip = CGSize(
            width: pageSize.width, height: min(pageSize.height, CGFloat(Self.stripRows) / fitting)
        )
        return StripLayout(
            pageSize: pageSize,
            scale: try allowedScale(scale, notAbove: fitting, forBitmapOf: strip)
        )
    }

    /// One strip of the page, for exports that never hold the whole picture.
    public func strip(
        _ index: Int, of layout: StripLayout, ink: any PageInkSource,
        background: SnapshotBackground
    ) throws -> CGImage {
        precondition((0..<layout.stripCount).contains(index), "strip outside the page")
        return try image(of: index..<index + 1, in: layout, ink: ink, background: background)
    }

    // MARK: - Private

    private func allowedScale(
        _ scale: CGFloat, notAbove limit: CGFloat = .infinity, forBitmapOf size: CGSize
    ) throws -> CGFloat {
        // Thumbnails may ask for less than the usual minimum scale.
        let allowed = BitmapLimits.clampedScale(
            min(scale, limit), for: size, budget: budget, minimum: min(scale, 0.1)
        )
        if allowed != scale {
            CanvasCensus.shared.update { $0.clampedRenders += 1 }
        }
        guard let allowed else { throw CanvasRenderError.bitmapTooLarge }
        return allowed
    }

    private func image(
        of strips: Range<Int>, in layout: StripLayout, ink: any PageInkSource,
        background: SnapshotBackground
    ) throws -> CGImage {
        let width = layout.pixelWidth
        let firstRow = strips.lowerBound * Self.stripRows
        let height = min(strips.upperBound * Self.stripRows, layout.pixelHeight) - firstRow
        // Always a full strip, also at the bottom of the page: equal draw calls, equal pixels.
        let target = try renderer.makeReadableTarget(width: width, height: Self.stripRows)
        var pixels = Data(count: width * height * 4)
        for strip in strips {
            try draw(strip, of: layout, ink: ink, background: background, into: target)
            let rows = layout.rows(ofStrip: strip)
            StrokeRenderer.readRows(
                rows.count, of: target, into: &pixels, atRow: rows.lowerBound - firstRow
            )
        }
        return try StrokeRenderer.makeImage(from: pixels, width: width, height: height)
    }

    private func draw(
        _ strip: Int, of layout: StripLayout, ink: any PageInkSource,
        background: SnapshotBackground, into target: any MTLTexture
    ) throws {
        let region = RenderRegion(
            origin: CGPoint(x: 0, y: CGFloat(strip * Self.stripRows) / layout.scale),
            scale: layout.scale, pixelWidth: layout.pixelWidth, pixelHeight: Self.stripRows
        )
        // Soft edges reach up to a pixel beyond the bounds of a stroke.
        let visible = region.pageRect.insetBy(dx: -1 / layout.scale, dy: -1 / layout.scale)
        let inkStrokes = ink.strokes(in: visible, plane: .ink)
        let highlights = ink.strokes(in: visible, plane: .highlighter)
        try renderer.runAndWait { commandBuffer in
            try renderer.encode(
                inkStrokes, in: region, into: target, clearedTo: background.clearColor,
                highlighterMode: .sourceOver, commandBuffer: commandBuffer
            )
            try renderer.encodePlane(
                highlights, in: region, onto: target, mode: background.highlighterMode,
                commandBuffer: commandBuffer
            )
        }
    }
}
