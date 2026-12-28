import SwiftUI

/// Reports global frames of visible toolbar surfaces so tests verify layout and hit-testing without guessed coordinates.
struct ToolbarBarFramesKey: PreferenceKey {
    static var defaultValue: [String: CGRect] { [:] }
    static func reduce(value: inout [String: CGRect], nextValue: () -> [String: CGRect]) {
        value.merge(nextValue()) { _, new in new }
    }
}

/// Caps a view's maximum width/height while hugging its natural content size when smaller.
struct MaxSizeLayout: Layout {
    var maxWidth: CGFloat?
    var maxHeight: CGFloat?

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard let child = subviews.first else { return .zero }
        let size = child.sizeThatFits(ProposedViewSize(width: cap(proposal.width, maxWidth), height: cap(proposal.height, maxHeight)))
        return CGSize(width: maxWidth.map { min(size.width, $0) } ?? size.width, height: maxHeight.map { min(size.height, $0) } ?? size.height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews.first?.place(at: CGPoint(x: bounds.midX, y: bounds.midY), anchor: .center, proposal: ProposedViewSize(bounds.size))
    }

    private func cap(_ proposed: CGFloat?, _ limit: CGFloat?) -> CGFloat? {
        switch (proposed, limit) {
        case let (p?, l?): min(p, l)
        case let (p?, nil): p
        case let (nil, l?): l
        case (nil, nil): nil
        }
    }
}

private struct ToolbarFrameReporterKey: EnvironmentKey {
    static let defaultValue: (@MainActor @Sendable (String, CGRect) -> Void)? = nil
}

extension EnvironmentValues {
    var toolbarFrameReporter: (@MainActor @Sendable (String, CGRect) -> Void)? {
        get { self[ToolbarFrameReporterKey.self] }
        set { self[ToolbarFrameReporterKey.self] = newValue }
    }
}

private struct ReportToolbarFrameModifier: ViewModifier {
    let id: String
    @State private var globalFrame: CGRect = .zero
    @Environment(\.toolbarFrameReporter) private var reporter

    func body(content: Content) -> some View {
        content
            .onGeometryChange(for: CGRect.self) { proxy in
                proxy.frame(in: .global)
            } action: { frame in
                if globalFrame != frame { globalFrame = frame }
                reporter?(id, frame)
            }
            .onDisappear { reporter?(id, .zero) }
            .preference(key: ToolbarBarFramesKey.self, value: globalFrame.isEmpty ? [:] : [id: globalFrame])
    }
}

extension View {
    func reportToolbarFrame(_ id: String) -> some View {
        modifier(ReportToolbarFrameModifier(id: id))
    }
}

/// Hosts both InkForge editor toolbars (`floating` and `topSticky`) above any canvas/content view.
/// Only the visible bar surfaces intercept touches, so everything beside them passes through to `content`.
public struct EditorToolbarHostView<Content: View>: View {
    public let toolbarModel: ToolbarModel
    public let penCaseModel: PenCaseModel
    public let availableItems: [ToolbarItemSpec]
    public var accentTheme: InkAccentTheme
    public var callbacks: ToolbarPenCaseCallbacks
    public var showsToolbar: Bool
    public var allowedToolKinds: Set<PenSlotKind>
    public var allowedEraserModes: [EraserMode]
    private let content: Content
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var showingCustomizationSheet = false
    @State private var hostSize: CGSize = .zero

    public init(toolbarModel: ToolbarModel, penCaseModel: PenCaseModel, availableItems: [ToolbarItemSpec], accentTheme: InkAccentTheme = InkTheme.defaultAccent, showsToolbar: Bool = true, allowedToolKinds: Set<PenSlotKind> = Set(PenSlotKind.allCases), allowedEraserModes: [EraserMode] = EraserMode.allCases, onOpenSlotSettings: ((PenSlotPayload) -> Void)? = nil, onRequestAddTool: (() -> Void)? = nil, onRequestThicknessPopover: ((Int, Float) -> Void)? = nil, onRequestAddColor: (() -> Void)? = nil, @ViewBuilder content: () -> Content) {
        self.toolbarModel = toolbarModel
        self.penCaseModel = penCaseModel
        self.availableItems = availableItems
        self.accentTheme = accentTheme
        self.showsToolbar = showsToolbar
        self.allowedToolKinds = allowedToolKinds
        self.allowedEraserModes = allowedEraserModes
        self.callbacks = ToolbarPenCaseCallbacks(onOpenSlotSettings: onOpenSlotSettings, onRequestAddTool: onRequestAddTool, onRequestThicknessPopover: onRequestThicknessPopover, onRequestAddColor: onRequestAddColor)
        self.content = content()
    }

    public var body: some View {
        content
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .onGeometryChange(for: CGSize.self) { proxy in
                proxy.size
            } action: { newSize in
                if hostSize != newSize { hostSize = newSize }
            }
            .overlay {
                if showsToolbar, hostSize.width > 0, hostSize.height > 0 {
                    hudOverlay(size: hostSize, safeAreaInsets: EdgeInsets())
                }
            }
            .sheet(isPresented: $showingCustomizationSheet) {
                ToolbarCustomizationSheet(model: toolbarModel, availableItems: availableItems, accentTheme: accentTheme, onDismiss: { showingCustomizationSheet = false })
            }
            .onChange(of: showsToolbar) { _, shown in
                if !shown { showingCustomizationSheet = false }
            }
            .animation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion), value: toolbarModel.style)
            .animation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion), value: toolbarModel.payload.reading_focus_mode)
    }

    @ViewBuilder
    private func hudOverlay(size: CGSize, safeAreaInsets: EdgeInsets) -> some View {
        if toolbarModel.payload.reading_focus_mode {
            VStack {
                exitReadingModePill.padding(.top, safeAreaInsets.top + ToolbarDockingGeometry.edgeInset)
                Spacer(minLength: 0)
            }
            .frame(width: size.width, height: size.height, alignment: .top)
        } else if toolbarModel.style == .floating {
            FloatingToolBarView(toolbarModel: toolbarModel, penCaseModel: penCaseModel, availableItems: availableItems, containerSize: size, safeAreaInsets: safeAreaInsets, accentTheme: accentTheme, callbacks: callbacks, allowedToolKinds: allowedToolKinds, allowedEraserModes: allowedEraserModes, onOpenCustomization: { showingCustomizationSheet = true })
        } else {
            VStack(spacing: 0) {
                StickyTopFunctionBar(toolbarModel: toolbarModel, penCaseModel: penCaseModel, availableItems: availableItems, availableWidth: size.width, accentTheme: accentTheme, callbacks: callbacks, allowedToolKinds: allowedToolKinds, allowedEraserModes: allowedEraserModes, onOpenCustomization: { showingCustomizationSheet = true })
                    .padding(.top, safeAreaInsets.top)
                Spacer(minLength: 0)
            }
            .frame(width: size.width, height: size.height, alignment: .top)
        }
    }

    private var exitReadingModePill: some View {
        Button { withAnimation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion)) { toolbarModel.setReadingFocusMode(false) } } label: {
            Label("Exit Reading Mode", systemImage: "book.closed")
                .font(.subheadline.weight(.semibold)).foregroundStyle(InkTheme.textPrimary)
                .padding(.horizontal, 16).frame(minWidth: 156, minHeight: InkTheme.HIG.minimumTapTarget).inkGlassCapsuleSurface()
        }
        .buttonStyle(.plain).accessibilityLabel("Exit Reading Mode").accessibilityIdentifier("toolbar.exitReadingMode")
    }
}
