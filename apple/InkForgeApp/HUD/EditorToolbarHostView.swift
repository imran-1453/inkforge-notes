import SwiftUI

/// Hosts both InkForge editor toolbars (`floating` and `topSticky`) above any canvas/content view.
/// Only the visible bar surfaces intercept touches, so everything beside them passes through to `content`.
public struct EditorToolbarHostView<Content: View>: View {
    public let toolbarModel: ToolbarModel
    public let penCaseModel: PenCaseModel
    public let availableItems: [ToolbarItemSpec]
    public var accentTheme: InkAccentTheme
    public var callbacks: ToolbarPenCaseCallbacks
    private let content: Content

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var showingCustomizationSheet = false

    public init(toolbarModel: ToolbarModel, penCaseModel: PenCaseModel, availableItems: [ToolbarItemSpec], accentTheme: InkAccentTheme = InkTheme.defaultAccent, onOpenSlotSettings: ((PenSlotPayload) -> Void)? = nil, onRequestAddTool: (() -> Void)? = nil, onRequestThicknessPopover: ((Int, Float) -> Void)? = nil, onRequestAddColor: (() -> Void)? = nil, @ViewBuilder content: () -> Content) {
        self.toolbarModel = toolbarModel
        self.penCaseModel = penCaseModel
        self.availableItems = availableItems
        self.accentTheme = accentTheme
        self.callbacks = ToolbarPenCaseCallbacks(onOpenSlotSettings: onOpenSlotSettings, onRequestAddTool: onRequestAddTool, onRequestThicknessPopover: onRequestThicknessPopover, onRequestAddColor: onRequestAddColor)
        self.content = content()
    }

    public var body: some View {
        content
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .overlay { GeometryReader { proxy in hudOverlay(size: proxy.size, safeAreaInsets: proxy.safeAreaInsets) } }
            .sheet(isPresented: $showingCustomizationSheet) {
                ToolbarCustomizationSheet(model: toolbarModel, availableItems: availableItems, accentTheme: accentTheme, onDismiss: { showingCustomizationSheet = false })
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
            FloatingToolBarView(
                toolbarModel: toolbarModel, penCaseModel: penCaseModel, availableItems: availableItems,
                containerSize: size, safeAreaInsets: safeAreaInsets, accentTheme: accentTheme,
                callbacks: callbacks, onOpenCustomization: { showingCustomizationSheet = true }
            )
        } else {
            VStack(spacing: 0) {
                StickyTopFunctionBar(
                    toolbarModel: toolbarModel, penCaseModel: penCaseModel, availableItems: availableItems,
                    availableWidth: size.width, accentTheme: accentTheme, callbacks: callbacks,
                    onOpenCustomization: { showingCustomizationSheet = true }
                )
                .padding(.top, safeAreaInsets.top)
                Spacer(minLength: 0)
            }
            .frame(width: size.width, height: size.height, alignment: .top)
        }
    }

    private var exitReadingModePill: some View {
        Button {
            withAnimation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion)) {
                toolbarModel.setReadingFocusMode(false)
            }
        } label: {
            Label("Exit Reading Mode", systemImage: "book.closed")
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(InkTheme.textPrimary)
                .padding(.horizontal, 16)
                .frame(minWidth: 156, minHeight: InkTheme.HIG.minimumTapTarget)
                .inkGlassCapsuleSurface()
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Exit Reading Mode")
        .accessibilityIdentifier("toolbar.exitReadingMode")
    }
}
