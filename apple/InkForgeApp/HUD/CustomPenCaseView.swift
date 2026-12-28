import SwiftUI

/// Multi-slot custom pen case: horizontal or vertical, drag-to-reorder, scrolls when tight,
/// collapses to a ~54pt round Liquid Glass bubble, and includes a `+` add-tool trigger.
public struct CustomPenCaseView: View {
    public let model: PenCaseModel
    public var orientation: PenCaseOrientation
    @Binding public var isCollapsed: Bool
    public var accentTheme: InkAccentTheme
    public var allowedKinds: Set<PenSlotKind>
    public var onOpenSlotSettings: ((PenSlotPayload) -> Void)?
    public var onRequestAddTool: (() -> Void)?

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var showingAddSheet = false
    @State private var dropTargetSlotID: String?

    public init(
        model: PenCaseModel, orientation: PenCaseOrientation = .horizontal,
        isCollapsed: Binding<Bool> = .constant(false), accentTheme: InkAccentTheme = InkTheme.defaultAccent,
        allowedKinds: Set<PenSlotKind> = Set(PenSlotKind.allCases),
        onOpenSlotSettings: ((PenSlotPayload) -> Void)? = nil, onRequestAddTool: (() -> Void)? = nil
    ) {
        self.model = model; self.orientation = orientation; self._isCollapsed = isCollapsed
        self.accentTheme = accentTheme; self.allowedKinds = allowedKinds
        self.onOpenSlotSettings = onOpenSlotSettings; self.onRequestAddTool = onRequestAddTool
    }

    private var visibleSlots: [PenSlotPayload] {
        model.slots.filter { PenSlotKind(rawValue: $0.tool_kind).map(allowedKinds.contains) ?? false }
    }

    public var body: some View {
        VStack(alignment: .center, spacing: 6) {
            if isCollapsed { collapsedBubble } else { expandedCase }
            if let notice = model.noticeMessage, !isCollapsed { noticePill(notice) }
        }
        .animation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion), value: isCollapsed)
        .animation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion), value: model.slots.map(\.slot_id))
        .popover(isPresented: $showingAddSheet) {
            AddToolSheet(model: model, accentTheme: accentTheme, allowedKinds: allowedKinds, onDismiss: { showingAddSheet = false })
        }
    }

    private var collapsedBubble: some View {
        let active = model.activeSlot
        let spec = PenBarrelSpec(
            slot: active, isSelected: true, orientation: .horizontal,
            eraserMode: active.tool_kind == PenSlotKind.eraser.rawValue ? model.activeEraserMode : nil,
            isDark: colorScheme == .dark
        )
        return Button { withAnimation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion)) { isCollapsed = false } } label: {
            ZStack {
                Circle().fill(InkTheme.glassCapsuleMaterial)
                    .overlay(Circle().strokeBorder(accentTheme.override.primaryColor.opacity(0.65), lineWidth: 1.5))
                    .overlay(Circle().inset(by: 2).strokeBorder(InkTheme.glassBorderHighlight, lineWidth: 0.75))
                    .shadow(color: Color.black.opacity(0.14), radius: 10, x: 0, y: 4)
                PenBarrelView(spec: spec).equatable().frame(width: 22, height: 38)
            }
            .frame(width: 54, height: 54).contentShape(Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Expand pen case, active tool: \(model.displayTitle(for: active))")
        .accessibilityHint("Double tap to expand all tool slots")
        .accessibilityIdentifier("penCase.collapsedBubble")
    }

    private var expandedCase: some View {
        Group {
            if orientation == .horizontal {
                HStack(spacing: 4) {
                    collapseButton
                    dividerLine
                    slotStrip
                    dividerLine
                    addButton
                }
                .padding(.horizontal, 6).padding(.vertical, 4)
            } else {
                VStack(spacing: 4) {
                    collapseButton
                    dividerLine
                    slotStrip
                    dividerLine
                    addButton
                }
                .padding(.horizontal, 4).padding(.vertical, 6)
            }
        }
        .inkGlassPanelSurface(cornerRadius: InkTheme.Radius.floatingOverlay)
        .shadow(color: Color.black.opacity(0.10), radius: 12, x: 0, y: 4)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("penCase.container.\(orientation.rawValue)")
    }

    private var slotStrip: some View {
        ViewThatFits(in: orientation == .horizontal ? .horizontal : .vertical) {
            if orientation == .horizontal { HStack(spacing: 2) { slotItems }.padding(.horizontal, 2) }
            else { VStack(spacing: 2) { slotItems }.padding(.vertical, 2) }
            ScrollView(orientation == .horizontal ? .horizontal : .vertical, showsIndicators: false) {
                if orientation == .horizontal { HStack(spacing: 2) { slotItems }.padding(.horizontal, 2) }
                else { VStack(spacing: 2) { slotItems }.padding(.vertical, 2) }
            }
        }
        .frame(width: orientation == .vertical ? 60 : nil, height: orientation == .horizontal ? 60 : nil)
    }

    private var slotItems: some View {
        let shown = visibleSlots
        return preparedToolItems(Array(shown.enumerated()), id: \.element.slot_id) { idx, slot in
            slotButton(slot: slot, visibleIndex: idx, visibleSlots: shown)
        }
    }

    // Kept in small typed pieces: Swift 6.4 (Xcode 27) gives up on one large expression.
    private func slotButton(slot: PenSlotPayload, visibleIndex: Int, visibleSlots: [PenSlotPayload]) -> some View {
        let selected = slot.slot_id == model.activeSlot.slot_id

        return slotDragTarget(slot: slot, selected: selected)
            .contextMenu { slotMenu(slot: slot, visibleIndex: visibleIndex, visibleSlots: visibleSlots) }
            .accessibilityLabel(slotLabel(slot: slot, isSelected: selected))
            .accessibilityAddTraits(selected ? [.isButton, .isSelected] : [.isButton])
            .accessibilityHint(selected ? "Double tap to open tool settings" : "Double tap to select tool")
            .accessibilityAction(named: "Move Earlier") {
                if let index = earlierSlotIndex(visibleIndex, in: visibleSlots) { _ = model.moveSlot(id: slot.slot_id, to: index) }
            }
            .accessibilityAction(named: "Move Later") {
                if let index = laterSlotIndex(visibleIndex, in: visibleSlots) { _ = model.moveSlot(id: slot.slot_id, to: index) }
            }
            .accessibilityAction(named: "Duplicate") { _ = model.duplicateSlot(id: slot.slot_id) }
            .accessibilityAction(named: "Remove") { _ = model.removeSlot(id: slot.slot_id) }
            .accessibilityIdentifier("penCase.slot.\(slot.slot_id)")
    }

    private func slotDragTarget(slot: PenSlotPayload, selected: Bool) -> some View {
        Button {
            if selected { onOpenSlotSettings?(slot) } else { model.selectSlot(id: slot.slot_id) }
        } label: {
            slotFace(slot: slot, selected: selected)
        }
        .buttonStyle(.plain)
        .draggable(slot.slot_id)
        .dropDestination(for: String.self) { items, _ in
            dropTargetSlotID = nil
            guard let dragged = items.first, dragged != slot.slot_id,
                  let targetIndex = model.slots.firstIndex(where: { $0.slot_id == slot.slot_id }) else { return false }
            return model.moveSlot(id: dragged, to: targetIndex)
        } isTargeted: { hit in
            if hit { dropTargetSlotID = slot.slot_id }
            else if dropTargetSlotID == slot.slot_id { dropTargetSlotID = nil }
        }
    }

    private func slotFace(slot: PenSlotPayload, selected: Bool) -> some View {
        let horizontal = orientation == .horizontal
        let lift: CGFloat = selected ? -6 : 0
        let barrel = CGSize(width: horizontal ? 32 : 48, height: horizontal ? 48 : 32)
        let marker = CGSize(width: horizontal ? 14 : 3, height: horizontal ? 3 : 14)
        let markerEdge: Edge.Set = horizontal ? .bottom : .trailing
        let alignment: Alignment = horizontal ? .bottom : .trailing
        let spec = PenBarrelSpec(
            slot: slot, isSelected: selected, orientation: orientation,
            eraserMode: slot.tool_kind == PenSlotKind.eraser.rawValue ? model.activeEraserMode : nil,
            isDark: colorScheme == .dark
        )

        return ZStack(alignment: alignment) {
            slotBackground(selected: selected, targeted: dropTargetSlotID == slot.slot_id)
            PenBarrelView(spec: spec).equatable()
                .frame(width: barrel.width, height: barrel.height)
                .offset(x: horizontal ? 0 : lift, y: horizontal ? lift : 0)
                .animation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion), value: selected)
            if selected {
                Capsule().fill(InkTheme.textPrimary)
                    .frame(width: marker.width, height: marker.height)
                    .padding(markerEdge, 3)
            }
        }
        .frame(width: horizontal ? 48 : 56, height: horizontal ? 56 : 48)
        .contentShape(Rectangle())
    }

    private func slotBackground(selected: Bool, targeted: Bool) -> some View {
        let shape = RoundedRectangle(cornerRadius: 12, style: .continuous)
        let fill: Color = selected ? accentTheme.override.tintFillColor : .clear
        let border: Color = targeted || selected ? accentTheme.override.primaryColor : .clear
        let lineWidth: CGFloat = targeted ? 2 : (selected ? 1.8 : 0)
        let dash: [CGFloat] = targeted ? [4, 3] : []
        return shape.fill(fill)
            .overlay(shape.strokeBorder(border, style: StrokeStyle(lineWidth: lineWidth, dash: dash)))
    }

    @ViewBuilder
    private func slotMenu(slot: PenSlotPayload, visibleIndex: Int, visibleSlots: [PenSlotPayload]) -> some View {
        let horizontal = orientation == .horizontal
        Button { _ = model.duplicateSlot(id: slot.slot_id) } label: { Label("Duplicate", systemImage: "plus.square.on.square") }.disabled(!model.canAddSlot)
        if let index = earlierSlotIndex(visibleIndex, in: visibleSlots) {
            Button { _ = model.moveSlot(id: slot.slot_id, to: index) } label: { Label("Move Earlier", systemImage: horizontal ? "arrow.left" : "arrow.up") }
        }
        if let index = laterSlotIndex(visibleIndex, in: visibleSlots) {
            Button { _ = model.moveSlot(id: slot.slot_id, to: index) } label: { Label("Move Later", systemImage: horizontal ? "arrow.right" : "arrow.down") }
        }
        Button(role: .destructive) { _ = model.removeSlot(id: slot.slot_id) } label: { Label("Remove", systemImage: "trash") }
    }

    private func earlierSlotIndex(_ visibleIndex: Int, in visibleSlots: [PenSlotPayload]) -> Int? {
        guard visibleIndex > 0 else { return nil }
        let neighborID = visibleSlots[visibleIndex - 1].slot_id
        return model.slots.firstIndex { $0.slot_id == neighborID }
    }

    private func laterSlotIndex(_ visibleIndex: Int, in visibleSlots: [PenSlotPayload]) -> Int? {
        guard visibleIndex < visibleSlots.count - 1 else { return nil }
        let neighborID = visibleSlots[visibleIndex + 1].slot_id
        return model.slots.firstIndex { $0.slot_id == neighborID }
    }

    private var collapseButton: some View {
        Button { withAnimation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion)) { isCollapsed = true } } label: {
            Image(systemName: "arrow.down.right.and.arrow.up.left").font(.system(size: 14, weight: .semibold)).foregroundStyle(InkTheme.textSecondary).inkMinimumTapTarget()
        }
        .buttonStyle(.plain).accessibilityLabel("Collapse pen case").accessibilityIdentifier("penCase.collapse")
    }

    private var addButton: some View {
        Button { if let onRequestAddTool { onRequestAddTool() } else { showingAddSheet = true } } label: {
            Image(systemName: "plus").font(.system(size: 16, weight: .semibold))
                .foregroundStyle(model.canAddSlot ? accentTheme.override.primaryColor : InkTheme.textTertiary).inkMinimumTapTarget()
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Add tool")
        .accessibilityValue("\(model.slots.count) of \(model.effectiveMaxSlots) slots")
        .accessibilityHint(model.canAddSlot ? "Opens brush and tool picker" : "Pen case is full")
        .accessibilityIdentifier("penCase.add")
    }

    private var dividerLine: some View {
        Rectangle().fill(InkTheme.dividerSubtle).frame(width: orientation == .horizontal ? 0.5 : 28, height: orientation == .horizontal ? 28 : 0.5)
    }

    private func noticePill(_ message: String) -> some View {
        Button { model.clearNotice() } label: {
            HStack(spacing: 6) {
                Image(systemName: "exclamationmark.circle.fill").foregroundStyle(InkTheme.statusWarning)
                Text(message).font(.caption).foregroundStyle(InkTheme.textPrimary).multilineTextAlignment(.leading)
            }
            .padding(.horizontal, 12).padding(.vertical, 8).frame(minHeight: InkTheme.HIG.minimumTapTarget).inkGlassCapsuleSurface()
        }
        .buttonStyle(.plain).accessibilityLabel(message).accessibilityHint("Double tap to dismiss").accessibilityIdentifier("penCase.notice")
    }

    private func slotLabel(slot: PenSlotPayload, isSelected: Bool) -> String {
        let title = model.displayTitle(for: slot), state = isSelected ? "Selected" : "Not selected"
        let kind = PenSlotKind(rawValue: slot.tool_kind)
        if kind == .eraser { return "\(title), \(model.activeEraserMode.title) mode, \(fmt(model.eraserPreferences.radius_pt)) points, \(state)" }
        if kind?.supportsColorStrip == true { return "\(title), \(InkPackedColor.accessibleName(for: slot.rgba_packed)), \(fmt(slot.base_width_pt)) points, \(state)" }
        return "\(title), \(state)"
    }

    private func fmt(_ v: Float) -> String { v.truncatingRemainder(dividingBy: 1) == 0 ? "\(Int(v))" : String(format: "%.1f", v) }
}
