import SwiftUI
import UIKit

/// The pages of a note below each other. The pencil draws, two fingers scroll and zoom.
struct PageScrollView: UIViewRepresentable {
    let pages: EditorPages
    let tools: EditorTools
    let palmRejection: PalmRejectionEngine
    let inputReference: EditorInputReference
    let isEnabled: Bool
    let showsRuler: Bool
    let openColorPicker: (String) -> Void

    func makeCoordinator() -> Coordinator {
        Coordinator()
    }

    func makeUIView(context: Context) -> EditorInputSurface {
        let view = EditorInputSurface(pages: pages, tools: tools, palmRejection: palmRejection)
        view.scrollView.delegate = context.coordinator
        inputReference.surface = view
        return view
    }

    func updateUIView(_ view: EditorInputSurface, context: Context) {
        view.openColorPicker = openColorPicker
        view.setInputEnabled(isEnabled)
        view.setRulerVisible(showsRuler)
    }

    static func dismantleUIView(_ view: EditorInputSurface, coordinator: Coordinator) {
        view.openColorPicker = nil
        view.undoGestures.detach()
        view.pencil.detach()
    }

    final class Coordinator: NSObject, UIScrollViewDelegate {
        func viewForZooming(in scrollView: UIScrollView) -> UIView? {
            (scrollView as? PageStackScrollView)?.content
        }

        func scrollViewDidZoom(_ scrollView: UIScrollView) {
            scrollView.setNeedsLayout()
        }
    }
}

/// Only the pages in view are alive. Their pictures lie in the zoomed `content`; their touch views
/// lie beside it, unzoomed, as `InkTouchView` asks.
final class PageStackScrollView: UIScrollView {
    private static let pageGap: CGFloat = 16
    private static let directTouches = [NSNumber(value: UITouch.TouchType.direct.rawValue)]

    let content = UIView()

    private let pages: EditorPages
    /// Where each page lies in `content`, in page points.
    private let pageFrames: [CGRect]
    private var shown: [String: EditorPage] = [:]
    private var hasFittedZoom = false
    var onStrokeBegan: ((CGPoint, InkInputSource) -> Void)?
    weak var ruler: PhysicalRulerView? {
        didSet {
            if oldValue !== ruler {
                for page in shown.values { updateRuler(for: page.touchView) }
            }
        }
    }

    var hasDrawingStroke: Bool { shown.values.contains { $0.touchView.isDrawing } }

    func containsPage(at point: CGPoint) -> Bool {
        shown.values.contains { $0.touchView.frame.contains(point) }
    }

    init(pages: EditorPages) {
        self.pages = pages
        let width = pages.notePages.map(\.size.width).max() ?? 0
        var top: CGFloat = 0
        var frames: [CGRect] = []
        for page in pages.notePages {
            frames.append(CGRect(
                x: (width - page.size.width) / 2, y: top,
                width: page.size.width, height: page.size.height
            ))
            top += page.size.height + Self.pageGap
        }
        pageFrames = frames
        super.init(frame: .zero)

        content.frame = CGRect(x: 0, y: 0, width: width, height: max(top - Self.pageGap, 0))
        content.isUserInteractionEnabled = false
        addSubview(content)
        contentSize = content.frame.size
        minimumZoomScale = 0.25
        maximumZoomScale = 8
        contentInsetAdjustmentBehavior = .never
        delaysContentTouches = false
        panGestureRecognizer.minimumNumberOfTouches = 2
        panGestureRecognizer.allowedTouchTypes = Self.directTouches
        pages.revealHistoryPage = { [weak self] id in self?.revealPage(id) }
    }

    required init?(coder: NSCoder) {
        return nil
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        // There is no pinch recognizer before the delegate is set.
        pinchGestureRecognizer?.allowedTouchTypes = Self.directTouches
    }

    /// Runs for every scroll and zoom step.
    override func layoutSubviews() {
        super.layoutSubviews()
        guard bounds.width > 0, bounds.height > 0, content.bounds.width > 0 else { return }
        let isFirstLayout = !hasFittedZoom
        if isFirstLayout {
            hasFittedZoom = true
            // Narrow screens see the whole width; wide ones the real size.
            zoomScale = max(min(bounds.width / content.bounds.width, 1), minimumZoomScale)
        }
        centerContent()
        if isFirstLayout {
            contentOffset = CGPoint(x: -contentInset.left, y: -contentInset.top)
        }
        updatePages()
    }

    private func centerContent() {
        let horizontal = max((bounds.width - content.frame.width) / 2, 0)
        let vertical = max((bounds.height - content.frame.height) / 2, 0)
        let inset = UIEdgeInsets(top: vertical, left: horizontal, bottom: vertical, right: horizontal)
        if contentInset != inset {
            contentInset = inset
        }
        // A new inset alone does not move a page that now fits on the screen.
        guard !isZooming, !isZoomBouncing else { return }
        if horizontal > 0, contentOffset.x != -horizontal {
            contentOffset.x = -horizontal
        }
        if vertical > 0, contentOffset.y != -vertical {
            contentOffset.y = -vertical
        }
    }

    private func revealPage(_ id: String) {
        layoutIfNeeded()
        guard let index = pages.notePages.firstIndex(where: { $0.id == id }),
              pageFrames.indices.contains(index) else { return }
        let frame = content.convert(pageFrames[index], to: self)
        guard !bounds.intersects(frame) else { return }
        let left = -contentInset.left
        let top = -contentInset.top
        let right = max(left, contentSize.width - bounds.width + contentInset.right)
        let bottom = max(top, contentSize.height - bounds.height + contentInset.bottom)
        let target = CGPoint(
            x: min(max(frame.midX - bounds.width / 2, left), right),
            y: min(max(frame.minY, top), bottom)
        )
        setContentOffset(target, animated: false)
        layoutIfNeeded()
    }

    private func updatePages() {
        let visible = convert(bounds, to: content)
        for (index, notePage) in pages.notePages.enumerated() {
            let frame = pageFrames[index]
            guard frame.intersects(visible) else {
                hidePage(notePage.id)
                continue
            }
            let page = shown[notePage.id] ?? showPage(notePage, at: frame, number: index + 1)
            page.touchView.frame = content.convert(frame, to: self)
            page.touchView.page = PagePlacement(zoom: zoomScale)
            page.canvas.setViewport(visibleRect: convert(bounds, to: page.canvas), zoom: zoomScale)
        }
    }

    private func showPage(_ notePage: NotePage, at frame: CGRect, number: Int) -> EditorPage {
        let page = pages.show(notePage)
        page.canvas.center = CGPoint(x: frame.midX, y: frame.midY)
        content.addSubview(page.canvas)
        page.canvas.isVisible = true

        let touchView = page.touchView
        touchView.isAccessibilityElement = true
        touchView.accessibilityTraits.insert(.allowsDirectInteraction)
        touchView.accessibilityLabel = "Page \(number)"
        touchView.accessibilityIdentifier = "editor.page.\(number)"
        addSubview(touchView)
        touchView.onStrokeBegan = { [weak self, weak touchView] point, source in
            guard let self, let touchView else { return }
            self.onStrokeBegan?(touchView.convert(point, to: self), source)
        }
        updateRuler(for: touchView)

        shown[notePage.id] = page
        return page
    }

    private func updateRuler(for touchView: InkTouchView) {
        guard let ruler else {
            touchView.rulerGeometryAtStart = nil
            return
        }
        touchView.rulerGeometryAtStart = { [weak ruler, weak touchView] in
            guard let ruler, let touchView else { return nil }
            return ruler.geometry(in: touchView)
        }
    }

    private func hidePage(_ id: String) {
        guard let page = shown.removeValue(forKey: id) else { return }
        page.touchView.removeFromSuperview()
        page.canvas.isVisible = false
        page.canvas.removeFromSuperview()
        pages.release(id)
    }
}
