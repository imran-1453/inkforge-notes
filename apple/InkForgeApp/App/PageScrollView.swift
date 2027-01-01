import SwiftUI
import UIKit

/// One scroll view and one zoom transform for all the page arrangements.
struct PageScrollView: UIViewRepresentable {
    let pages: EditorPages
    let tools: EditorTools
    let palmRejection: PalmRejectionEngine
    let inputReference: EditorInputReference
    let viewport: EditorViewport
    let mode: ViewportMode
    let reading: Bool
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
        let scroll = view.scrollView
        scroll.viewport = viewport
        viewport.scroll = scroll
        scroll.setMode(mode)
        scroll.setZoomLocked(viewport.locked)
        view.setInputEnabled(isEnabled, reading: reading)
        view.setRulerVisible(showsRuler && !reading)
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

        func scrollViewDidEndZooming(_ scrollView: UIScrollView, with view: UIView?, atScale scale: CGFloat) {
            (scrollView as? PageStackScrollView)?.viewport?.showZoom()
        }

        func scrollViewDidEndDragging(_ scrollView: UIScrollView, willDecelerate decelerate: Bool) {
            (scrollView as? PageStackScrollView)?.finishSwipe()
        }
    }
}

/// Only the pages in view are alive. Their pictures lie in the zoomed `content`; their touch views
/// lie beside it, unzoomed, as `InkTouchView` asks.
final class PageStackScrollView: UIScrollView {
    private static let directTouches = [NSNumber(value: UITouch.TouchType.direct.rawValue)]

    let content = UIView()

    private let pages: EditorPages
    private var arrangement: PageLayoutEngine
    private var shown: [Int: EditorPage] = [:]
    private var lastSize: CGSize = .zero
    private var mode: ViewportMode = .verticalContinuous
    private var reading = false
    private var locked = false
    private var arranging = false
    private(set) var currentIndex = 0
    var visibleCount: Int { shown.count }
    weak var viewport: EditorViewport?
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
        arrangement = PageLayoutEngine(sizes: [], mode: .verticalContinuous, selected: 0, rtl: false)
        super.init(frame: .zero)

        content.isUserInteractionEnabled = false
        addSubview(content)
        bouncesZoom = false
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
        pinchGestureRecognizer?.isEnabled = !locked
    }

    func setZoomLocked(_ value: Bool) {
        locked = value
        pinchGestureRecognizer?.isEnabled = !value
    }

    func setReading(_ value: Bool) {
        guard reading != value else { return }
        reading = value
        panGestureRecognizer.minimumNumberOfTouches = value ? 1 : 2
        for page in shown.values { page.touchView.isUserInteractionEnabled = !value }
    }

    func setMode(_ newMode: ViewportMode) {
        guard newMode != mode else { return }
        mode = newMode
        setNeedsLayout()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard !arranging, !bounds.isEmpty, !pages.notePages.isEmpty else { return }
        arranging = true
        defer { arranging = false }
        if lastSize != bounds.size || arrangement.mode != mode {
            rebuild(at: currentIndex)
        }
        centerContent()
        updatePages()
    }

    private func rebuild(at index: Int) {
        let initial = lastSize == .zero
        lastSize = bounds.size
        arrangement = PageLayoutEngine(
            sizes: pages.notePages.map(\.size), mode: mode, selected: index,
            rtl: effectiveUserInterfaceLayoutDirection == .rightToLeft, viewport: bounds.size
        )
        alwaysBounceHorizontal = mode == .singlePage
        // A zoomed view has a non-identity transform. Change bounds and center, never its frame.
        content.bounds = CGRect(origin: .zero, size: arrangement.size)
        content.center = CGPoint(x: arrangement.size.width * zoomScale / 2,
                                 y: arrangement.size.height * zoomScale / 2)
        contentSize = content.frame.size
        minimumZoomScale = arrangement.minimumZoom
        let page = arrangement.frames[index]
        let scale = initial ? min(1, bounds.width / page.width) : zoomScale
        zoomScale = max(minimumZoomScale, scale)
        pinchGestureRecognizer?.isEnabled = !locked
        centerContent()
        position(at: index, alignTop: initial)
    }

    private func centerContent() {
        let horizontal = max((bounds.width - content.frame.width) / 2, 0)
        let vertical = max((bounds.height - content.frame.height) / 2, 0)
        var inset = UIEdgeInsets(top: vertical, left: horizontal, bottom: vertical, right: horizontal)
        // Even a small first or last page can reach the viewport center.
        if let first = arrangement.frames.first, let last = arrangement.frames.last {
            if mode == .verticalContinuous {
                inset.top = max(0, (bounds.height - first.height * zoomScale) / 2)
                inset.bottom = max(0, (bounds.height - last.height * zoomScale) / 2)
            } else if mode == .horizontalContinuous {
                let rtl = effectiveUserInterfaceLayoutDirection == .rightToLeft
                inset.left = max(0, (bounds.width - (rtl ? last : first).width * zoomScale) / 2)
                inset.right = max(0, (bounds.width - (rtl ? first : last).width * zoomScale) / 2)
            }
        }
        if contentInset != inset { contentInset = inset }
        guard !isZooming, !isZoomBouncing, !isDragging else { return }
        if mode != .horizontalContinuous, horizontal > 0, contentOffset.x != -horizontal {
            contentOffset.x = -horizontal
        }
        if mode != .verticalContinuous, vertical > 0, contentOffset.y != -vertical {
            contentOffset.y = -vertical
        }
    }

    private func position(at index: Int, alignTop: Bool = false) {
        let frame = content.convert(arrangement.frames[index], to: self)
        let left = -contentInset.left
        let top = -contentInset.top
        let right = max(left, contentSize.width - bounds.width + contentInset.right)
        let bottom = max(top, contentSize.height - bounds.height + contentInset.bottom)
        let y = alignTop && frame.height >= bounds.height ? frame.minY : frame.midY - bounds.height / 2
        setContentOffset(CGPoint(x: min(max(frame.midX - bounds.width / 2, left), right),
                                 y: min(max(y, top), bottom)), animated: false)
    }

    private func revealPage(_ id: String) {
        layoutIfNeeded()
        guard let index = pages.notePages.firstIndex(where: { $0.id == id }),
              shown[index] == nil else { return }
        jump(to: index, alignTop: true)
    }

    func jump(to index: Int, alignTop: Bool = false) {
        layoutIfNeeded()
        guard arrangement.frames.indices.contains(index), !arranging else { return }
        arranging = true
        if mode == .singlePage, index != currentIndex { rebuild(at: index) }
        position(at: index, alignTop: alignTop)
        updatePages()
        arranging = false
    }

    func zoom(to preset: ZoomPreset) {
        guard arrangement.frames.indices.contains(currentIndex) else { return }
        let page = arrangement.frames[currentIndex]
        let width = bounds.width / page.width
        let scale: CGFloat = switch preset {
        case .fitWidth: width
        case .fitPage: min(width, bounds.height / page.height)
        case .percent(let value): value
        }
        let index = currentIndex
        zoomScale = min(maximumZoomScale, max(minimumZoomScale, scale))
        centerContent()
        jump(to: index)
        pinchGestureRecognizer?.isEnabled = !locked
    }

    /// Let the regular pan recognizer handle both panning and page turns. Only turn
    /// after pulling past an edge, so a zoomed page can still be read across.
    func finishSwipe() {
        guard mode == .singlePage, !isZooming, !hasDrawingStroke else { return }
        let translation = panGestureRecognizer.translation(in: self)
        let dx = translation.x
        guard abs(dx) > abs(translation.y) else { return }
        let left = -contentInset.left
        let right = max(left, contentSize.width - bounds.width + contentInset.right)
        let rtl = effectiveUserInterfaceLayoutDirection == .rightToLeft
        if dx < -50, right - left < 1 || contentOffset.x > right + 12 {
            jump(to: currentIndex + (rtl ? -1 : 1))
        } else if dx > 50, right - left < 1 || contentOffset.x < left - 12 {
            jump(to: currentIndex + (rtl ? 1 : -1))
        }
    }

    private func updatePages() {
        let visible = convert(bounds, to: content)
        let indices = arrangement.visiblePages(in: visible)
        let center = CGPoint(x: visible.midX, y: visible.midY)
        currentIndex = arrangement.page(at: center)
        for i in shown.keys where !indices.contains(i) { hidePage(i) }
        for index in indices {
            let frame = arrangement.frames[index]
            let page = shown[index] ?? showPage(pages.notePages[index], number: index + 1)
            page.canvas.center = CGPoint(x: frame.midX, y: frame.midY)
            page.touchView.frame = content.convert(frame, to: self)
            page.touchView.page = PagePlacement(zoom: zoomScale)
            page.canvas.setViewport(visibleRect: convert(bounds, to: page.canvas), zoom: zoomScale)
        }
        viewport?.report(page: currentIndex, zoom: zoomScale, pinching: isZooming)
    }

    private func showPage(_ notePage: NotePage, number: Int) -> EditorPage {
        let page = pages.show(notePage)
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

        touchView.isUserInteractionEnabled = !reading
        shown[number - 1] = page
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

    private func hidePage(_ index: Int) {
        guard let page = shown.removeValue(forKey: index) else { return }
        page.touchView.removeFromSuperview()
        page.canvas.isVisible = false
        page.canvas.removeFromSuperview()
        pages.release(page.session.page.id)
    }
}
