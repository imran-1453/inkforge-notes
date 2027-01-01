import Combine
import InkCoreFFI
import SwiftUI
import UIKit

@MainActor
final class EditorInputReference {
    weak var surface: EditorInputSurface?
}

/// Keeps scroll, hardware interactions, and overlays together for the lifetime of the editor.
@MainActor
final class EditorInputSurface: UIView {
    let scrollView: PageStackScrollView
    let pencil = PencilProCoordinator()
    let undoGestures: MultiFingerUndoGestures

    var openColorPicker: ((String) -> Void)?
    private let pages: EditorPages
    private let tools: EditorTools
    private let hover = HoverPreviewView(frame: .zero)
    private let arc = ArcMenuView(frame: .zero)
    private var ruler: PhysicalRulerView?
    private var toolUpdates: AnyCancellable?
    private var currentPenID: String?
    private var previousPenID: String?

    init(pages: EditorPages, tools: EditorTools, palmRejection: PalmRejectionEngine) {
        self.pages = pages
        self.tools = tools
        scrollView = PageStackScrollView(pages: pages)
        undoGestures = MultiFingerUndoGestures(palmRejection: palmRejection)
        super.init(frame: .zero)

        clipsToBounds = true
        addSubview(scrollView)
        addSubview(hover)
        pencil.attach(to: self)
        undoGestures.attach(to: scrollView)
        undoGestures.onUndo = { [weak self] in
            guard let self, self.undoGestures.isEnabled, !self.arc.isPresented else { return }
            self.pages.undo()
        }
        undoGestures.onRedo = { [weak self] in
            guard let self, self.undoGestures.isEnabled, !self.arc.isPresented else { return }
            self.pages.redo()
        }
        pencil.onDoubleTap = { [weak self] action, _ in self?.handleDoubleTap(action) }
        pencil.onSqueeze = { [weak self] action, point in self?.handleSqueeze(action, at: point) }
        pencil.onHoverChanged = { [weak self] state in self?.showHover(state) }
        pencil.onHoverEnded = { [weak self] in self?.hover.hide() }
        scrollView.onStrokeBegan = { [weak self] point, source in
            guard let self else { return }
            if source == .pencil {
                self.pencil.lastPencilLocation = self.scrollView.convert(point, to: self)
            }
            self.hover.hide()
        }
        configureArc()
        toolUpdates = tools.toolPublisher.sink { [weak self] _ in self?.updatePencilPreferences() }
    }

    required init?(coder: NSCoder) { return nil }

    override func layoutSubviews() {
        super.layoutSubviews()
        scrollView.frame = bounds
        hover.frame = bounds
        if let ruler { fitRuler(ruler) }
    }

    func setInputEnabled(_ enabled: Bool, reading: Bool = false) {
        let editing = enabled && !reading
        scrollView.setReading(reading)
        guard enabled != isUserInteractionEnabled || pencil.isEnabled != editing else { return }
        isUserInteractionEnabled = enabled
        pencil.isEnabled = editing
        undoGestures.isEnabled = editing
        if !editing {
            hover.hide()
            arc.dismiss(animated: false)
        }
    }

    func setRulerVisible(_ visible: Bool) {
        if visible {
            guard ruler == nil else { return }
            let view = PhysicalRulerView()
            view.palmRejection = undoGestures.palmRejection
            view.center = CGPoint(x: bounds.midX, y: bounds.midY)
            view.onGeometryChanged = { [weak self, weak view] _ in
                if let self, let view { self.fitRuler(view) }
            }
            insertSubview(view, belowSubview: hover)
            ruler = view
            scrollView.ruler = view
            fitRuler(view)
        } else {
            scrollView.ruler = nil
            ruler?.removeFromSuperview()
            ruler = nil
        }
    }

    private func fitRuler(_ ruler: PhysicalRulerView) {
        let area = bounds.insetBy(dx: 8, dy: 8)
        guard area.width > 0, area.height > 0 else { return }
        let sine = abs(sin(ruler.angleRadians))
        let cosine = abs(cos(ruler.angleRadians))
        let height = ruler.bounds.height
        let length = min(
            PhysicalRulerView.defaultLengthPt,
            (area.width - height * sine) / max(cosine, 0.001),
            (area.height - height * cosine) / max(sine, 0.001)
        )
        ruler.bounds.size.width = max(height, length)
        let width = ruler.bounds.width
        let halfWidth = min(area.width, width * cosine + height * sine) / 2
        let halfHeight = min(area.height, width * sine + height * cosine) / 2
        ruler.center = CGPoint(
            x: min(max(ruler.center.x, area.minX + halfWidth), area.maxX - halfWidth),
            y: min(max(ruler.center.y, area.minY + halfHeight), area.maxY - halfHeight)
        )
    }

    private func updatePencilPreferences() {
        let prefs = tools.penCase.eraserPreferences
        pencil.doubleTapAction = PencilDoubleTapAction(rawValue: prefs.pencil_double_tap_action) ?? .switchEraser
        pencil.squeezeAction = PencilSqueezeAction(rawValue: prefs.pencil_squeeze_action) ?? .arcMenu
        let slot = tools.penCase.activeSlot
        if EditorTools.isSupportedWritingPen(slot), slot.slot_id != currentPenID {
            previousPenID = currentPenID
            currentPenID = slot.slot_id
        }
    }

    private func handleDoubleTap(_ action: PencilDoubleTapAction) {
        switch action {
        case .switchEraser: tools.penCase.toggleEraser()
        case .switchLastTool: switchToLastPen()
        case .showColorPalette:
            arc.dismiss(animated: false)
            if let slot = tools.inputWritingSlot { openColorPicker?(slot.slot_id) }
        case .none: break
        }
    }

    private func handleSqueeze(_ action: PencilSqueezeAction, at point: CGPoint?) {
        switch action {
        case .arcMenu:
            hover.hide()
            arc.toggle(at: point ?? CGPoint(x: bounds.midX, y: bounds.midY), in: self,
                       configuration: tools.arcConfiguration(canUndo: pages.canUndo))
        case .switchEraser: tools.penCase.toggleEraser()
        case .switchLastTool: switchToLastPen()
        case .undo: pages.undo()
        }
    }

    private func switchToLastPen() {
        let id = tools.penCase.isEraserActive ? currentPenID : previousPenID
        if let id, tools.penCase.slots.contains(where: { $0.slot_id == id && EditorTools.isSupportedWritingPen($0) }) {
            tools.penCase.selectSlot(id: id)
        } else if tools.penCase.isEraserActive, let slot = tools.inputWritingSlot {
            tools.penCase.selectSlot(id: slot.slot_id)
        }
    }

    private func configureArc() {
        arc.onSelectSlot = { [weak tools] id in tools?.penCase.selectSlot(id: id) }
        arc.onSelectThickness = { [weak tools] _, width in
            guard let tools, let slot = tools.inputWritingSlot else { return }
            tools.penCase.setThickness(Float(width), forSlot: slot.slot_id)
        }
        arc.onSelectColor = { [weak tools] index, _ in
            guard let tools, let slot = tools.inputWritingSlot else { return }
            let colors = tools.penCase.quickColorsByTool[slot.tool_kind] ?? []
            if colors.indices.contains(index) { tools.applyInputColor(colors[index], to: slot.slot_id) }
        }
        arc.onToggleEraser = { [weak tools] in tools?.penCase.toggleEraser() }
        arc.onUndo = { [weak pages] in pages?.undo() }
    }

    private func showHover(_ state: PencilHoverState) {
        let inScroll = convert(state.location, to: scrollView)
        guard !arc.isPresented, !scrollView.hasDrawingStroke, scrollView.containsPage(at: inScroll) else {
            hover.hide()
            return
        }
        let tool = tools.activeTool
        let eraser = tool.touchOptions.isEraserSelected
        hover.nibAngleRad = CGFloat(tool.brush.nib_angle_rad)
        hover.nibAspectRatio = eraser || tool.brush.nib_rule == 0 ? 1 : CGFloat(tool.brush.nib_thin)
        hover.followBarrelRoll = !eraser && tools.penCase.activeSlot.follow_barrel_roll
        let color = eraser ? UIColor.label : UIColor(InkPackedColor.color(from: tools.penCase.activeSlot.rgba_packed))
        hover.updateHover(
            state: state, brushWidthPt: CGFloat(eraser ? (tool.eraser.mode == .lasso ? 2 : 2 * tool.eraser.radius) : tool.brush.base_width),
            zoomScale: scrollView.zoomScale, brushColor: color
        )
    }
}

extension EditorTools {
    static func isSupportedWritingPen(_ slot: PenSlotPayload) -> Bool {
        guard let kind = PenSlotKind(rawValue: slot.tool_kind) else { return false }
        return kind.isWritingPen && supportedToolKinds.contains(kind)
    }

    var inputWritingSlot: PenSlotPayload? {
        let active = penCase.activeSlot
        if Self.isSupportedWritingPen(active) { return active }
        return penCase.slots.first {
            $0.slot_id == penCase.payload.previous_writing_slot_id && Self.isSupportedWritingPen($0)
        } ?? penCase.slots.first(where: Self.isSupportedWritingPen)
    }

    func arcConfiguration(canUndo: Bool) -> ArcMenuConfiguration {
        let active = penCase.activeSlot
        let slots = penCase.slots.filter(Self.isSupportedWritingPen).map {
            ArcMenuSlot(slotId: $0.slot_id, title: penCase.displayTitle(for: $0),
                        symbolName: "pencil.tip", tint: UIColor(InkPackedColor.color(from: $0.rgba_packed)),
                        isSelected: $0.slot_id == active.slot_id)
        }
        let slot = inputWritingSlot
        let widths = slot?.quick_thickness_presets_pt ?? []
        let colors = penCase.quickColorsByTool[slot?.tool_kind ?? ""] ?? []
        return ArcMenuConfiguration(
            slots: slots, quickThicknesses: widths.map { CGFloat($0) },
            selectedThicknessIndex: widths.firstIndex { $0 == slot?.base_width_pt },
            quickColors: colors.map { UIColor(InkPackedColor.color(from: $0)) },
            selectedColorIndex: colors.prefix(ArcMenuConfiguration.quickColorCount).firstIndex { $0 == slot?.rgba_packed },
            isEraserSelected: penCase.isEraserActive, canUndo: canUndo
        )
    }

    func applyInputColor(_ color: UInt32, to slotID: String) {
        guard let slot = penCase.slots.first(where: { $0.slot_id == slotID }),
              Self.isSupportedWritingPen(slot), let kind = PenSlotKind(rawValue: slot.tool_kind) else { return }
        let selected = palettes.selectColor(color, replacing: slot.rgba_packed, for: kind)
        penCase.setColor(rgbaPacked: selected, forSlot: slotID)
    }
}
