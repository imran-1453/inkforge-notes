import SwiftUI

/// Top-sticky editor toolbar: one top bar with leading block, pen case in the middle,
/// trailing block, style toggle, and `•••` overflow menu, with the quick strip directly below.
public struct StickyTopFunctionBar: View {
    public let toolbarModel: ToolbarModel
    public let penCaseModel: PenCaseModel
    public let availableItems: [ToolbarItemSpec]
    public var availableWidth: CGFloat
    public var accentTheme: InkAccentTheme
    public var callbacks: ToolbarPenCaseCallbacks
    public var allowedToolKinds: Set<PenSlotKind>
    public var allowedEraserModes: [EraserMode]
    public var onOpenCustomization: (() -> Void)?

    public init(toolbarModel: ToolbarModel, penCaseModel: PenCaseModel, availableItems: [ToolbarItemSpec], availableWidth: CGFloat, accentTheme: InkAccentTheme = InkTheme.defaultAccent, callbacks: ToolbarPenCaseCallbacks = ToolbarPenCaseCallbacks(), allowedToolKinds: Set<PenSlotKind> = Set(PenSlotKind.allCases), allowedEraserModes: [EraserMode] = EraserMode.allCases, onOpenCustomization: (() -> Void)? = nil) {
        self.toolbarModel = toolbarModel
        self.penCaseModel = penCaseModel
        self.availableItems = availableItems
        self.availableWidth = availableWidth
        self.accentTheme = accentTheme
        self.callbacks = callbacks
        self.allowedToolKinds = allowedToolKinds
        self.allowedEraserModes = allowedEraserModes
        self.onOpenCustomization = onOpenCustomization
    }

    public var body: some View {
        let resolved = toolbarModel.resolvedBlocks(from: availableItems)
        let byID = Dictionary(availableItems.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let visibleSlots = penCaseModel.slots.filter { PenSlotKind(rawValue: $0.tool_kind).map(allowedToolKinds.contains) ?? false }.count
        let penCaseWidth = toolbarModel.isPenCaseCollapsed ? 64 : min(CGFloat(124 + visibleSlots * 50), max(168, availableWidth * 0.48))
        let plan = ToolbarOverflowLayout.plan(leadingIDs: resolved.leading.map(\.id), trailingIDs: resolved.trailing.map(\.id), hiddenIDs: resolved.hidden.map(\.id), availableWidth: max(0, availableWidth - penCaseWidth - 136))

        VStack(spacing: 6) {
            topBarRow(plan: plan, byID: byID, penCaseWidth: penCaseWidth)
            MaxSizeLayout(maxWidth: max(160, availableWidth - 24)) {
                QuickStripView(model: penCaseModel, accentTheme: accentTheme, showsGlassBackground: true, allowedEraserModes: allowedEraserModes, onRequestThicknessPopover: callbacks.onRequestThicknessPopover, onRequestAddColor: callbacks.onRequestAddColor)
            }
            .background { RoundedRectangle(cornerRadius: InkTheme.Radius.floatingOverlay).fill(Color.clear).contentShape(Rectangle()).onTapGesture {} }
            .reportToolbarFrame("sticky.quickStrip")
            .padding(.horizontal, 12)
            .accessibilityIdentifier("toolbar.sticky.quickStrip")
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("toolbar.sticky.container")
    }

    private func topBarRow(plan: ToolbarBarLayoutPlan, byID: [String: ToolbarItemSpec], penCaseWidth: CGFloat) -> some View {
        let collapsed = Binding(get: { toolbarModel.isPenCaseCollapsed }, set: { toolbarModel.setPenCaseCollapsed($0) })
        return HStack(spacing: 6) {
            if !plan.visibleLeadingIDs.isEmpty { itemRow(plan.visibleLeadingIDs, byID: byID) }
            Spacer(minLength: 4)
            MaxSizeLayout(maxWidth: penCaseWidth) {
                CustomPenCaseView(model: penCaseModel, orientation: .horizontal, isCollapsed: collapsed, accentTheme: accentTheme, allowedKinds: allowedToolKinds, onOpenSlotSettings: callbacks.onOpenSlotSettings, onRequestAddTool: callbacks.onRequestAddTool)
            }
            Spacer(minLength: 4)
            HStack(spacing: 4) {
                itemRow(plan.visibleTrailingIDs, byID: byID)
                ToolbarStyleToggleButton(toolbarModel: toolbarModel, accentTheme: accentTheme)
                ToolbarOverflowMenuButton(toolbarModel: toolbarModel, overflowIDs: plan.overflowIDs, byID: byID, availableIDs: availableItems.map(\.id), onDockEdge: nil, onOpenCustomization: onOpenCustomization)
            }
        }
        .padding(.horizontal, 8).padding(.vertical, 6)
        .frame(maxWidth: .infinity, minHeight: 56)
        .background { Rectangle().fill(InkTheme.glassPanelMaterial).contentShape(Rectangle()).onTapGesture {} }
        .overlay(alignment: .bottom) { Rectangle().fill(InkTheme.dividerSubtle).frame(height: 0.5) }
        .shadow(color: Color.black.opacity(0.06), radius: 8, x: 0, y: 2)
        .reportToolbarFrame("sticky.topBar")
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("toolbar.sticky.topBar")
    }

    private func itemRow(_ ids: [String], byID: [String: ToolbarItemSpec]) -> some View {
        HStack(spacing: 4) {
            preparedToolItems(ids, id: \.self) { id in
                if let item = byID[id] {
                    ToolbarActionButton(item: item, toolbarModel: toolbarModel, accentTheme: accentTheme, circularHighlight: false, onOpenCustomization: onOpenCustomization)
                }
            }
        }
    }
}

/// Shared toolbar button used by both `StickyTopFunctionBar` and `FloatingToolBarView`.
struct ToolbarActionButton: View {
    let item: ToolbarItemSpec
    let toolbarModel: ToolbarModel
    let accentTheme: InkAccentTheme
    let circularHighlight: Bool
    let onOpenCustomization: (() -> Void)?
    @ScaledMetric(relativeTo: .body) private var iconSize: CGFloat = 18

    var body: some View {
        let tint = !item.isEnabled ? InkTheme.textTertiary : (item.isSelected ? accentTheme.override.primaryColor : InkTheme.textPrimary)
        Button(action: item.action) {
            Image(systemName: item.systemImage)
                .font(.system(size: min(max(iconSize, 16), 24), weight: .medium))
                .foregroundStyle(tint)
                .inkMinimumTapTarget()
                .background {
                    if item.isSelected {
                        if circularHighlight { Circle().fill(accentTheme.override.tintFillColor).padding(4) }
                        else { RoundedRectangle(cornerRadius: 10, style: .continuous).fill(accentTheme.override.tintFillColor) }
                    }
                }
        }
        .buttonStyle(.plain)
        .disabled(!item.isEnabled)
        .contextMenu {
            if toolbarModel.canHideItem(id: item.id) { Button { _ = toolbarModel.hideItem(id: item.id) } label: { Label("Hide from Toolbar", systemImage: "eye.slash") } }
            if let onOpenCustomization { Button(action: onOpenCustomization) { Label("Customize Toolbar…", systemImage: "slider.horizontal.3") } }
        }
        .accessibilityLabel(item.title)
        .accessibilityAddTraits(item.isSelected ? [.isButton, .isSelected] : [.isButton])
        .accessibilityIdentifier(item.accessibilityIdentifier ?? "toolbar.item.\(item.id)")
    }
}

/// One-tap style toggle shared by both toolbar styles.
struct ToolbarStyleToggleButton: View {
    let toolbarModel: ToolbarModel
    let accentTheme: InkAccentTheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @ScaledMetric(relativeTo: .body) private var iconSize: CGFloat = 18

    var body: some View {
        Button { withAnimation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion)) { toolbarModel.toggleStyle() } } label: {
            Image(systemName: toolbarModel.style.toggled.systemImage)
                .font(.system(size: min(max(iconSize, 16), 24), weight: .medium))
                .foregroundStyle(accentTheme.override.primaryColor)
                .inkMinimumTapTarget()
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Switch to \(toolbarModel.style.toggled.title) Toolbar")
        .accessibilityIdentifier("toolbar.styleToggle")
    }
}

/// Shared `•••` overflow and customization menu.
struct ToolbarOverflowMenuButton: View {
    let toolbarModel: ToolbarModel
    let overflowIDs: [String]
    let byID: [String: ToolbarItemSpec]
    let availableIDs: [String]
    let onDockEdge: ((DockEdge) -> Void)?
    let onOpenCustomization: (() -> Void)?
    @Environment(\.layoutDirection) private var layoutDirection
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @ScaledMetric(relativeTo: .body) private var iconSize: CGFloat = 18

    var body: some View {
        let isRTL = layoutDirection == .rightToLeft
        Menu {
            if !overflowIDs.isEmpty {
                Section("More Tools") {
                    preparedToolItems(overflowIDs, id: \.self) { id in
                        if let item = byID[id] {
                            Button(action: item.action) {
                                Label(item.title, systemImage: item.isSelected ? "checkmark" : item.systemImage)
                            }
                            .disabled(!item.isEnabled)
                            .accessibilityAddTraits(item.isSelected ? .isSelected : [])
                            .accessibilityIdentifier(item.accessibilityIdentifier ?? item.id)
                        }
                    }
                }
            }
            if let onDockEdge {
                Section("Pen Case Position") {
                    preparedToolItems(DockEdge.allCases, id: \.id) { edge in
                        Button { onDockEdge(edge) } label: {
                            Label("Dock to \(edge.accessibleTitle(isRightToLeft: isRTL))", systemImage: toolbarModel.dockEdge == edge ? "checkmark" : "arrow.up.and.down.and.arrow.left.and.right")
                        }
                    }
                }
            }
            Section("Toolbar") {
                Button { withAnimation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion)) { toolbarModel.toggleStyle() } } label: {
                    Label("Switch to \(toolbarModel.style.toggled.title)", systemImage: toolbarModel.style.toggled.systemImage)
                }
                if let onOpenCustomization { Button(action: onOpenCustomization) { Label("Customize Toolbar…", systemImage: "slider.horizontal.3") } }
                Button { toolbarModel.swapLeadingAndTrailing(availableIDs: availableIDs) } label: { Label("Swap Left & Right Blocks", systemImage: "arrow.left.arrow.right") }
            }
        } label: {
            Image(systemName: "ellipsis")
                .font(.system(size: min(max(iconSize, 16), 24), weight: .semibold))
                .foregroundStyle(InkTheme.textPrimary)
                .inkMinimumTapTarget()
        }
        .accessibilityLabel("More toolbar options")
        .accessibilityIdentifier("toolbar.overflowMenu")
    }
}
