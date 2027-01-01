import InkCoreFFI
import SwiftUI
import UIKit

/// A single bounded snapshot of the editor, paired with the pen the picker opened for.
@MainActor
struct EditorEyedropper {
    let image: CGImage
    let slotID: String
    let oldColor: UInt32

    var pages: [EyedropperPage] = []
    var size: CGSize = .zero

    static func capture(in view: UIView, slotID: String, tools: EditorTools, pages: EditorPages) -> Self? {
        guard let slot = tools.penCase.slots.first(where: { $0.slot_id == slotID }),
              EditorTools.isSupportedWritingPen(slot),
              view.window != nil, !view.bounds.isEmpty else { return nil }
        let bounds = view.bounds
        let scale = view.traitCollection.displayScale
        let requested = CGSize(width: ceil(bounds.width * scale), height: ceil(bounds.height * scale))
        let size = MemoryBudgetGuard.shared.renderSafeSize(requestedPx: requested).safePx
        let width = Int(size.width.rounded(.down))
        let height = Int(size.height.rounded(.down))
        guard width > 0, height > 0,
              let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8,
                                      bytesPerRow: width * 4, space: space,
                                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return nil }

        let background = UIColor(InkTheme.surfaceGrouped).resolvedColor(with: view.traitCollection)
        context.setFillColor(background.cgColor)
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        context.translateBy(x: 0, y: CGFloat(height))
        context.scaleBy(x: CGFloat(width) / bounds.width, y: -CGFloat(height) / bounds.height)
        UIGraphicsPushContext(context)
        defer { UIGraphicsPopContext() }
        guard view.drawHierarchy(in: CGRect(origin: .zero, size: bounds.size), afterScreenUpdates: false),
              let image = context.makeImage() else { return nil }
        return Self(image: image, slotID: slotID, oldColor: slot.rgba_packed,
                    pages: pages.eyedropperPages(in: view), size: bounds.size)
    }

    func finish(with color: UInt32?, tools: EditorTools) {
        if let color { tools.applyInputColor(color, to: slotID) }
    }
}

struct EditorEyedropperView: View {
    let eyedropper: EditorEyedropper
    let onFinish: (UInt32?) -> Void

    var body: some View {
        GeometryReader { proxy in
            let frame = CGRect(origin: .zero, size: proxy.size)
            ZStack {
                Image(decorative: eyedropper.image, scale: 1)
                    .resizable()
                    .frame(width: frame.width, height: frame.height)
                    .accessibilityHidden(true)
                PixelEyedropperOverlay(
                    image: eyedropper.image, imageFrame: frame, oldColor: eyedropper.oldColor,
                    onPick: { onFinish($0) }, onCancel: { onFinish(nil) },
                    storedColor: { [pages = eyedropper.pages, size = eyedropper.size] fraction in
                        let point = CGPoint(x: fraction.x * size.width, y: fraction.y * size.height)
                        guard let page = pages.first(where: { $0.frame.contains(point) }) else { return nil }
                        return await page.color(at: point)
                    }
                )
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("editor.eyedropper")
    }
}

/// Frozen in the screenshot's point coordinates. A single pixel of coverage
/// identifies the top stroke, including gaps in dashes or textured tips.
struct EyedropperPage: Sendable {
    let frame: CGRect
    private let scale: CGFloat
    private let zoom: CGFloat
    private let renderer: any StrokeRendering
    private let ink: (strokes: [StoredStroke], geometry: [StrokeGeometry])
    private let paper: [PaperShape]
    private let isPdf: Bool

    @MainActor
    init(page: EditorPage, frame: CGRect, scale: CGFloat) {
        self.frame = frame
        self.scale = scale
        zoom = frame.width / page.canvas.bounds.width
        renderer = page.canvas.renderer
        ink = page.session.store.eyedropperSnapshot()
        paper = page.canvas.paperShapes
        isPdf = page.session.page.pdf != nil
    }

    /// Called off the main actor. Never try to invert a gamut-clamped display colour.
    func color(at point: CGPoint) async -> UInt32? {
        guard frame.contains(point), scale > 0, zoom > 0 else { return nil }
        let origin = CGPoint(
            x: floor((point.x - frame.minX) * scale / zoom) / scale,
            y: floor((point.y - frame.minY) * scale / zoom) / scale
        )
        let region = RenderRegion(origin: origin, scale: scale, pixelWidth: 1, pixelHeight: 1)
        let rect = region.pageRect.insetBy(dx: -1 / scale, dy: -1 / scale)
        for plane in [InkPlane.ink, .highlighter] {
            for stroke in ink.geometry.reversed() where plane.contains(stroke.role) && stroke.bounds.intersects(rect) {
                guard !Task.isCancelled else { return nil }
                guard let pixel = try? renderer.image(of: [stroke], in: region),
                      let data = pixel.dataProvider?.data, CFDataGetLength(data) >= 4 else { continue }
                var alpha: UInt8 = 0
                CFDataGetBytes(data, CFRange(location: 3, length: 1), &alpha)
                guard alpha != 0 else { continue }
                if let stored = ink.strokes.last(where: { $0.id == stroke.id }) {
                    return stored.brush.rgba_packed
                }
            }
        }
        // A PDF page shows its real colors, so the picked pixel is right.
        if isPdf { return nil }
        if paper.isEmpty { return .max }
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(data: nil, width: 1, height: 1, bitsPerComponent: 8,
                                      bytesPerRow: 4, space: space,
                                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue),
              let bytes = context.data?.assumingMemoryBound(to: UInt8.self) else { return nil }
        context.translateBy(x: 0, y: 1)
        context.scaleBy(x: scale, y: -scale)
        context.translateBy(x: -origin.x, y: -origin.y)
        PaperDrawing.draw(paper, in: context, clippedTo: region.pageRect)
        return InkPackedColor.packBytes(Int(bytes[0]), Int(bytes[1]), Int(bytes[2]))
    }
}
