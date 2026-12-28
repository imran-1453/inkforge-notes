import SwiftUI
import UIKit

/// A single bounded snapshot of the editor, paired with the pen the picker opened for.
@MainActor
struct EditorEyedropper {
    let image: CGImage
    let slotID: String
    let oldColor: UInt32

    static func capture(in view: UIView, slotID: String, tools: EditorTools) -> Self? {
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
        return Self(image: image, slotID: slotID, oldColor: slot.rgba_packed)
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
                    onPick: { onFinish($0) }, onCancel: { onFinish(nil) }
                )
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("editor.eyedropper")
    }
}
