import CoreGraphics
import Foundation
import os
import QuartzCore

/// Shows one bitmap of the visible area while the tiles below are still being made.
///
/// Its coordinates are page points: give it the page's bounds as frame and place it above both ink
/// planes.
public final class VectorTemporaryLayer: CALayer {
    static let margin: CGFloat = 0.25
    static let scaleTolerance: CGFloat = 0.05
    static let minimumScale: CGFloat = 0.1

    private struct Request {
        let rect: CGRect
        let scale: CGFloat
        let revision: UInt64
        let darkPaper: Bool

        func covers(_ visible: CGRect, scale: CGFloat, revision: UInt64) -> Bool {
            revision == self.revision
                && abs(scale - self.scale) < VectorTemporaryLayer.scaleTolerance
                // Rects that share a page edge can differ in the last digit.
                && rect.insetBy(dx: -0.01, dy: -0.01).contains(visible)
        }
    }

    /// Concurrency safety (`@unchecked Sendable`): a `CGImage` is immutable.
    private enum Outcome: @unchecked Sendable {
        case bitmap(CGImage)
        case noInk
        case failed
    }

    /// Counts the bytes of the shown bitmap for as long as it is held, also when the whole layer
    /// goes away.
    private final class BitmapLease: Sendable {
        private let bytes: Int
        private let census: CanvasCensus

        init(bytes: Int, census: CanvasCensus) {
            self.bytes = bytes
            self.census = census
            census.update { $0.bitmapBytes += bytes }
        }

        deinit {
            let bytes = self.bytes
            census.update { $0.bitmapBytes -= bytes }
        }
    }

    let bitmapLayer = CALayer()

    private let census: CanvasCensus
    private let queue = DispatchQueue(
        label: "com.inkforge.vector-temporary-layer",
        qos: .userInitiated,
        autoreleaseFrequency: .workItem
    )
    /// Number of the newest request. Older ones neither render nor show up.
    private let latestTicket = OSAllocatedUnfairLock(initialState: UInt64(0))

    /// The last accepted request, finished or not.
    @MainActor private var request: Request?
    @MainActor private var lease: BitmapLease?

    public init(census: CanvasCensus) {
        self.census = census
        super.init()
        isHidden = true
        addSublayer(bitmapLayer)
    }

    public override convenience init() {
        self.init(census: .shared)
    }

    /// Core Animation's copies for presentation.
    public override init(layer: Any) {
        census = (layer as? VectorTemporaryLayer)?.census ?? .shared
        super.init(layer: layer)
    }

    public required init?(coder: NSCoder) {
        return nil
    }

    /// - Parameter scale: pixels per page point, zoom and display scale included.
    @MainActor
    public func schedule(
        visibleRect: CGRect,
        pageBounds: CGRect,
        scale: CGFloat,
        revision: UInt64,
        source: any PageInkSource,
        renderer: any StrokeRendering,
        budget: any BitmapBudget,
        darkPaper: Bool = false
    ) {
        let visible = visibleRect.intersection(pageBounds)
        guard !visible.isEmpty else {
            clear()
            return
        }
        if let request, request.darkPaper == darkPaper, request.covers(visible, scale: scale, revision: revision) { return }

        let expanded = visibleRect
            .insetBy(dx: -visibleRect.width * Self.margin, dy: -visibleRect.height * Self.margin)
            .intersection(pageBounds)
        let newRequest = Request(rect: expanded, scale: scale, revision: revision, darkPaper: darkPaper)
        let wantedScale = max(scale, Self.minimumScale)
        guard let safeScale = BitmapLimits.clampedScale(
            wantedScale,
            for: expanded.size,
            budget: budget,
            minimum: Self.minimumScale
        ) else {
            census.update { $0.clampedRenders += 1 }
            clear()
            request = newRequest
            return
        }
        if safeScale < wantedScale {
            census.update { $0.clampedRenders += 1 }
        }

        request = newRequest
        let ticket = takeTicket()
        var region = RenderRegion(covering: expanded, scale: safeScale)
        region.darkPaper = darkPaper
        let queue = self.queue
        let latestTicket = self.latestTicket
        Task { @MainActor [weak self] in
            let outcome = await VectorTemporaryLayer.render(
                region, source: source, renderer: renderer, on: queue,
                isCurrent: { latestTicket.withLock { $0 } == ticket }
            )
            guard let self, latestTicket.withLock({ $0 }) == ticket else { return }
            self.finish(outcome, region: region)
        }
    }

    /// Hides the layer at once, frees its bitmap and drops a render that is still running.
    @MainActor
    public func clear() {
        _ = takeTicket()
        request = nil
        show(nil)
    }

    // MARK: - Private

    @MainActor
    private func takeTicket() -> UInt64 {
        latestTicket.withLock { ticket -> UInt64 in
            ticket += 1
            return ticket
        }
    }

    @MainActor
    private func finish(_ outcome: Outcome, region: RenderRegion) {
        switch outcome {
        case .bitmap(let image):
            show(image, region: region)
        case .noInk:
            show(nil)
        case .failed:
            // The previous bitmap stays and the next call tries again.
            request = nil
        }
    }

    @MainActor
    private func show(_ image: CGImage?, region: RenderRegion? = nil) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        if let region {
            bitmapLayer.frame = region.pageRect
        }
        bitmapLayer.contents = image
        isHidden = image == nil
        CATransaction.commit()
        lease = region.map { BitmapLease(bytes: $0.byteCount, census: census) }
    }

    private static func render(
        _ region: RenderRegion,
        source: any PageInkSource,
        renderer: any StrokeRendering,
        on queue: DispatchQueue,
        isCurrent: @escaping @Sendable () -> Bool
    ) async -> Outcome {
        await withCheckedContinuation { continuation in
            queue.async {
                continuation.resume(
                    returning: paint(region, source: source, renderer: renderer, isCurrent: isCurrent)
                )
            }
        }
    }

    private static func paint(
        _ region: RenderRegion,
        source: any PageInkSource,
        renderer: any StrokeRendering,
        isCurrent: () -> Bool
    ) -> Outcome {
        guard isCurrent() else { return .failed }
        // One pixel more for soft edges that reach past a stroke's bounds.
        let rect = region.pageRect.insetBy(dx: -1 / region.scale, dy: -1 / region.scale)
        // Highlighter first, as on the page, so writing keeps its colour.
        let strokes = source.strokes(in: rect, plane: .highlighter)
            + source.strokes(in: rect, plane: .ink)
        guard !strokes.isEmpty else { return .noInk }
        guard isCurrent(), let image = try? renderer.image(of: strokes, in: region) else {
            return .failed
        }
        return .bitmap(image)
    }
}
