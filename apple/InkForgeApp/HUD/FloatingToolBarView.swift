import SwiftUI

private enum CapsuleSizeTag {}
private enum ClusterSizeTag {}
private struct FloatingSizeKey<Tag>: PreferenceKey {
    static var defaultValue: CGSize { .zero }
    static func reduce(value: inout CGSize, nextValue: () -> CGSize) {
        let next = nextValue()
        if next.width > 0 || next.height > 0 { value = next }
    }
}

/// Floating toolbar mode: a Liquid Glass function capsule plus a draggable pen case
/// that snaps to any of the 4 edges within 72pt and stays inside the safe area.
public struct FloatingToolBarView: View {
    public let toolbarModel: ToolbarModel
    public let penCaseModel: PenCaseModel
    public let availableItems: [ToolbarItemSpec]
    public var containerSize: CGSize
    public var safeAreaInsets: EdgeInsets
    public var accentTheme: InkAccentTheme
    public var callbacks: ToolbarPenCaseCallbacks
    public var allowedToolKinds: Set<PenSlotKind>
    public var allowedEraserModes: [EraserMode]
    public var onOpenCustomization: (() -> Void)?

    @Environment(\.layoutDirection) private var layoutDirection
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var capsuleSize: CGSize = CGSize(width: 280, height: 52)
    @State private var clusterSize: CGSize = .zero
    @State private var freeCenter: CGPoint?
    @State private var dragTranslation: CGSize = .zero
    @State private var isDragging = false

    public init(toolbarModel: ToolbarModel, penCaseModel: PenCaseModel, availableItems: [ToolbarItemSpec], containerSize: CGSize, safeAreaInsets: EdgeInsets, accentTheme: InkAccentTheme = InkTheme.defaultAccent, callbacks: ToolbarPenCaseCallbacks = ToolbarPenCaseCallbacks(), allowedToolKinds: Set<PenSlotKind> = Set(PenSlotKind.allCases), allowedEraserModes: [EraserMode] = EraserMode.allCases, onOpenCustomization: (() -> Void)? = nil) {
        self.toolbarModel = toolbarModel
        self.penCaseModel = penCaseModel
        self.availableItems = availableItems
        self.containerSize = containerSize
        self.safeAreaInsets = safeAreaInsets
        self.accentTheme = accentTheme
        self.callbacks = callbacks
        self.allowedToolKinds = allowedToolKinds
        self.allowedEraserModes = allowedEraserModes
        self.onOpenCustomization = onOpenCustomization
    }

    private var isRTL: Bool { layoutDirection == .rightToLeft }

    private var safeRect: CGRect {
        let left = isRTL ? safeAreaInsets.trailing : safeAreaInsets.leading
        let right = isRTL ? safeAreaInsets.leading : safeAreaInsets.trailing
        return CGRect(x: left, y: safeAreaInsets.top, width: max(0, containerSize.width - left - right), height: max(0, containerSize.height - safeAreaInsets.top - safeAreaInsets.bottom))
    }

    public var body: some View {
        let rect = safeRect
        let topClearance = capsuleSize.height + ToolbarDockingGeometry.edgeInset + 8
        let effectiveCluster = resolvedClusterSize(in: rect, topClearance: topClearance)
        let baseCenter = freeCenter.map { ToolbarDockingGeometry.clampedCenter($0, itemSize: effectiveCluster, in: rect) }
            ?? ToolbarDockingGeometry.dockedCenter(for: toolbarModel.dockEdge, itemSize: effectiveCluster, in: rect, topClearance: topClearance, isRightToLeft: isRTL)
        let rawCenter = CGPoint(x: baseCenter.x + dragTranslation.width, y: baseCenter.y + dragTranslation.height)
        let liveCenter = ToolbarDockingGeometry.clampedCenter(rawCenter, itemSize: effectiveCluster, in: rect)
        let snapPreview = isDragging ? ToolbarDockingGeometry.nearestEdge(for: liveCenter, in: rect, isRightToLeft: isRTL) : nil

        ZStack(alignment: .topLeading) {
            if let snapPreview { edgeLandingIndicator(for: snapPreview, in: rect).allowsHitTesting(false).transition(.opacity) }
            functionCapsule(maxWidth: max(120, rect.width - 24))
                .background(sizeMeasurer(key: FloatingSizeKey<CapsuleSizeTag>.self))
                .onPreferenceChange(FloatingSizeKey<CapsuleSizeTag>.self) { if $0.width > 0 { capsuleSize = $0 } }
                .offset(x: physicalOffsetX(rect.midX - capsuleSize.width * 0.5, childWidth: capsuleSize.width), y: rect.minY + ToolbarDockingGeometry.edgeInset)
            penCaseCluster(in: rect, topClearance: topClearance, baseCenter: baseCenter)
                .background(sizeMeasurer(key: FloatingSizeKey<ClusterSizeTag>.self))
                .onPreferenceChange(FloatingSizeKey<ClusterSizeTag>.self) { if $0.width > 0 { clusterSize = $0 } }
                .offset(x: physicalOffsetX(liveCenter.x - effectiveCluster.width * 0.5, childWidth: effectiveCluster.width), y: liveCenter.y - effectiveCluster.height * 0.5)
        }
        .frame(width: containerSize.width, height: containerSize.height, alignment: .topLeading)
        .animation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion), value: toolbarModel.dockEdge)
        .animation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion), value: toolbarModel.isPenCaseCollapsed)
        .animation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion), value: toolbarModel.isQuickExtensionExpanded)
        .accessibilityElement(children: .contain).accessibilityIdentifier("toolbar.floating.container")
    }

    private func functionCapsule(maxWidth: CGFloat) -> some View {
        let resolved = toolbarModel.resolvedBlocks(from: availableItems)
        let byID = Dictionary(availableItems.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let plan = ToolbarOverflowLayout.planSingleRow(itemIDs: resolved.leading.map(\.id) + resolved.trailing.map(\.id), hiddenIDs: resolved.hidden.map(\.id), availableWidth: max(0, maxWidth - 128))
        return HStack(spacing: 4) {
            ForEach(plan.visibleLeadingIDs, id: \.self) { id in
                if let item = byID[id] {
                    ToolbarActionButton(item: item, toolbarModel: toolbarModel, accentTheme: accentTheme, circularHighlight: true, onOpenCustomization: onOpenCustomization)
                }
            }
            if !plan.visibleLeadingIDs.isEmpty { Rectangle().fill(InkTheme.dividerSubtle).frame(width: 0.5, height: 24).padding(.horizontal, 2) }
            ToolbarStyleToggleButton(toolbarModel: toolbarModel, accentTheme: accentTheme)
            ToolbarOverflowMenuButton(toolbarModel: toolbarModel, overflowIDs: plan.overflowIDs, byID: byID, availableIDs: availableItems.map(\.id), onDockEdge: { dock(to: $0) }, onOpenCustomization: onOpenCustomization)
        }
        .padding(.horizontal, 8).padding(.vertical, 4)
        .background { Capsule().fill(Color.clear).contentShape(Capsule()).onTapGesture {} }
        .inkGlassCapsuleSurface().reportToolbarFrame("floating.functionBar")
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("toolbar.floating.functionBar")
    }

    private func penCaseCluster(in rect: CGRect, topClearance: CGFloat, baseCenter: CGPoint) -> some View {
        let orientation = toolbarModel.dockEdge.orientation
        let usableW = max(120, rect.width - ToolbarDockingGeometry.edgeInset * 2)
        let usableH = max(120, rect.height - topClearance - ToolbarDockingGeometry.edgeInset * 2)
        let collapsed = Binding(get: { toolbarModel.isPenCaseCollapsed }, set: { toolbarModel.setPenCaseCollapsed($0) })
        let drag = penCaseDragGesture(baseCenter: baseCenter, in: rect, topClearance: topClearance)

        let penCaseCore = MaxSizeLayout(maxWidth: orientation == .horizontal ? max(140, usableW - 100) : nil, maxHeight: orientation == .vertical ? max(140, usableH - 100) : nil) {
            CustomPenCaseView(model: penCaseModel, orientation: orientation, isCollapsed: collapsed, accentTheme: accentTheme, allowedKinds: allowedToolKinds, onOpenSlotSettings: callbacks.onOpenSlotSettings, onRequestAddTool: callbacks.onRequestAddTool)
        }
        .background {
            if !toolbarModel.isPenCaseCollapsed { RoundedRectangle(cornerRadius: InkTheme.Radius.floatingOverlay).fill(Color.clear).contentShape(Rectangle()).onTapGesture {} }
        }
        .reportToolbarFrame("floating.penCase")

        let quickStrip = MaxSizeLayout(maxWidth: orientation == .vertical ? min(320, max(140, usableW - 82)) : usableW) {
            QuickStripView(model: penCaseModel, accentTheme: accentTheme, showsGlassBackground: true, allowedEraserModes: allowedEraserModes, onRequestThicknessPopover: callbacks.onRequestThicknessPopover, onRequestAddColor: callbacks.onRequestAddColor)
        }
        .background { RoundedRectangle(cornerRadius: InkTheme.Radius.floatingOverlay).fill(Color.clear).contentShape(Rectangle()).onTapGesture {} }
        .reportToolbarFrame("floating.quickStrip")

        let content = Group {
            if toolbarModel.isPenCaseCollapsed {
                penCaseCore.simultaneousGesture(drag)
            } else if orientation == .horizontal {
                VStack(spacing: 8) {
                    if toolbarModel.dockEdge == .bottom && toolbarModel.isQuickExtensionExpanded { quickStrip }
                    HStack(spacing: 6) {
                        dragHandle(drag: drag)
                        penCaseCore
                        quickExtensionToggleButton
                    }
                    if toolbarModel.dockEdge == .top && toolbarModel.isQuickExtensionExpanded { quickStrip }
                }
            } else {
                HStack(alignment: .center, spacing: 8) {
                    if toolbarModel.dockEdge == .trailing && toolbarModel.isQuickExtensionExpanded { quickStrip }
                    VStack(spacing: 6) {
                        dragHandle(drag: drag)
                        penCaseCore
                        quickExtensionToggleButton
                    }
                    if toolbarModel.dockEdge == .leading && toolbarModel.isQuickExtensionExpanded { quickStrip }
                }
            }
        }
        return content
            .accessibilityElement(children: .contain)
            .accessibilityAction(named: "Move Pen Case to Top Edge") { dock(to: .top) }
            .accessibilityAction(named: "Move Pen Case to Bottom Edge") { dock(to: .bottom) }
            .accessibilityAction(named: "Move Pen Case to \(DockEdge.leading.accessibleTitle(isRightToLeft: isRTL)) Edge") { dock(to: .leading) }
            .accessibilityAction(named: "Move Pen Case to \(DockEdge.trailing.accessibleTitle(isRightToLeft: isRTL)) Edge") { dock(to: .trailing) }
            .accessibilityAction(named: toolbarModel.isQuickExtensionExpanded ? "Hide Quick Strip" : "Show Quick Strip") { toolbarModel.toggleQuickExtension() }
            .accessibilityIdentifier("toolbar.floating.penCaseCluster")
    }

    private func dragHandle(drag: some Gesture) -> some View {
        Image(systemName: "line.3.horizontal")
            .font(.system(size: 14, weight: .semibold)).foregroundStyle(InkTheme.textSecondary)
            .inkMinimumTapTarget().inkGlassCapsuleSurface()
            .reportToolbarFrame("floating.dragHandle")
            .gesture(drag)
            .onTapGesture(count: 2) { withAnimation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion)) { toolbarModel.setPenCaseCollapsed(true) } }
            .accessibilityLabel("Move pen case")
            .accessibilityHint("Drag to move or double tap to collapse. Use actions to dock to another edge.")
            .accessibilityIdentifier("toolbar.floating.dragHandle")
    }

    private var quickExtensionToggleButton: some View {
        let expanded = toolbarModel.isQuickExtensionExpanded
        return Button { withAnimation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion)) { toolbarModel.toggleQuickExtension() } } label: {
            Image(systemName: expanded ? "slider.horizontal.below.rectangle" : "slider.horizontal.3")
                .font(.system(size: 15, weight: .semibold))
                .foregroundStyle(expanded ? accentTheme.override.primaryColor : InkTheme.textSecondary)
                .inkMinimumTapTarget().inkGlassCapsuleSurface()
        }
        .buttonStyle(.plain).reportToolbarFrame("floating.quickToggle")
        .accessibilityLabel(expanded ? "Hide quick thickness and color strip" : "Show quick thickness and color strip")
        .accessibilityIdentifier("toolbar.floating.quickExtensionToggle")
    }

    private func edgeLandingIndicator(for edge: DockEdge, in rect: CGRect) -> some View {
        let accent = accentTheme.override.primaryColor
        let horiz = edge.orientation == .horizontal
        let length = min(260, max(80, (horiz ? rect.width : rect.height) * 0.42))
        let w: CGFloat = horiz ? length : 5
        let h: CGFloat = horiz ? 5 : length
        let pos: CGPoint = switch edge {
        case .top: CGPoint(x: rect.midX - w * 0.5, y: rect.minY + 4)
        case .bottom: CGPoint(x: rect.midX - w * 0.5, y: rect.maxY - h - 4)
        case .leading: CGPoint(x: isRTL ? rect.maxX - w - 4 : rect.minX + 4, y: rect.midY - h * 0.5)
        case .trailing: CGPoint(x: isRTL ? rect.minX + 4 : rect.maxX - w - 4, y: rect.midY - h * 0.5)
        }
        return Capsule().fill(accent.opacity(0.85)).shadow(color: accent.opacity(0.45), radius: 8).frame(width: w, height: h)
            .offset(x: physicalOffsetX(pos.x, childWidth: w), y: pos.y).accessibilityIdentifier("toolbar.floating.snapIndicator.\(edge.rawValue)")
    }

    private func penCaseDragGesture(baseCenter: CGPoint, in rect: CGRect, topClearance: CGFloat) -> some Gesture {
        DragGesture(minimumDistance: 8, coordinateSpace: .global)
            .onChanged { value in
                isDragging = true
                dragTranslation = value.translation
            }
            .onEnded { value in
                let raw = CGPoint(x: baseCenter.x + value.translation.width, y: baseCenter.y + value.translation.height)
                let clamped = ToolbarDockingGeometry.clampedCenter(raw, itemSize: resolvedClusterSize(in: rect, topClearance: topClearance), in: rect)
                let snapped = ToolbarDockingGeometry.nearestEdge(for: clamped, in: rect, isRightToLeft: isRTL)
                withAnimation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion)) {
                    if let snapped { freeCenter = nil } else { freeCenter = clamped }
                    if let snapped { toolbarModel.setDockEdge(snapped) }
                    dragTranslation = .zero
                    isDragging = false
                }
            }
    }

    private func dock(to edge: DockEdge) {
        withAnimation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion)) {
            freeCenter = nil
            toolbarModel.setDockEdge(edge)
        }
    }

    private func resolvedClusterSize(in rect: CGRect, topClearance: CGFloat) -> CGSize {
        if clusterSize.width > 0 && clusterSize.height > 0 { return clusterSize }
        if toolbarModel.isPenCaseCollapsed { return CGSize(width: 54, height: 54) }
        let usableW = max(120, rect.width - 24)
        let usableH = max(120, rect.height - topClearance - 24)
        let visibleSlots = penCaseModel.slots.filter { PenSlotKind(rawValue: $0.tool_kind).map(allowedToolKinds.contains) ?? false }.count
        let span = CGFloat(124 + visibleSlots * 50)
        if toolbarModel.dockEdge.orientation == .horizontal {
            return CGSize(width: min(span + 100, usableW), height: toolbarModel.isQuickExtensionExpanded ? 132 : 68)
        }
        let sideW = toolbarModel.isQuickExtensionExpanded ? min(320, max(140, usableW - 82)) + 76 : 68
        return CGSize(width: min(sideW, usableW), height: min(span + 100, usableH))
    }

    private func physicalOffsetX(_ physicalMinX: CGFloat, childWidth: CGFloat) -> CGFloat {
        isRTL ? physicalMinX - (containerSize.width - childWidth) : physicalMinX
    }

    private func sizeMeasurer<K: PreferenceKey>(key: K.Type) -> some View where K.Value == CGSize {
        GeometryReader { proxy in Color.clear.allowsHitTesting(false).preference(key: K.self, value: proxy.size) }
    }
}
