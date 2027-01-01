import Combine
import SwiftUI
import UIKit

/// One open note: a bar with the way back and the title, and the pages below it.
struct EditorScreen: View {
    private let title: String
    private let telemetry: TelemetryHUDModel
    private let vault: VaultController
    private let appearance: AppearanceSettings
    private let tools: EditorTools
    private let palmRejection: PalmRejectionEngine
    private let isInVault: Bool
    private let onClose: () -> Void

    @AppStorage(AppHealth.showsPanelKey) private var showsPerformancePanel = false
    @AppStorage("InkViewportMode") private var mode = ViewportMode.verticalContinuous
    @State private var viewport = EditorViewport()
    @State private var showingAppearance = false
    @StateObject private var pages: EditorPages
    @Environment(\.scenePhase) private var scenePhase
    @State private var isLeaving = false
    @State private var isAskingToDiscard = false
    @State private var isChoosingPaper = false
    @State private var isUnlocking = false
    @State private var activePopup: ActiveToolPopup?
    @State private var inputReference = EditorInputReference()
    @State private var showsRuler = false
    @State private var eyedropper: EditorEyedropper?
    @State private var showsCaptureFailure = false
    @State private var hostGlobalFrame: CGRect = .zero
    @State private var toolbarFrames = ToolbarFrameStore()
    @State private var popupAnchor = CGPoint(x: 200, y: 120)

    init(
        note: AppDocumentRouter.OpenedNote,
        services: AppServices,
        onClose: @escaping () -> Void
    ) {
        title = note.title
        telemetry = services.telemetry
        vault = services.vault
        appearance = services.appearance
        tools = services.tools
        palmRejection = services.contactFilter
        isInVault = note.isInVault
        self.onClose = onClose
        _pages = StateObject(wrappedValue: {
            let pages = EditorPages(
                document: note.document, resources: services.resources,
                contactFilter: services.contactFilter, tools: services.tools,
                telemetry: services.telemetry, tone: PaperTone(services.appearance.config)
            )
            services.openEditors.add(pages)
            return pages
        }())
    }

    private var isLockedAway: Bool { isInVault && vault.status != .unlocked }
    private var showsVaultCover: Bool { isInVault && (isLockedAway || scenePhase != .active) }
    private var reading: Bool { tools.toolbar.payload.reading_focus_mode }
    private var isInputAvailable: Bool { !isLeaving && !showsVaultCover && eyedropper == nil }

    private var accentTheme: InkAccentTheme {
        InkAccentTheme(rawValue: appearance.config.accent_theme_id) ?? InkTheme.defaultAccent
    }

    private var preferredColorScheme: ColorScheme? {
        switch appearance.config.color_scheme {
        case "light": .light
        case "dark": .dark
        default: nil
        }
    }

    private var popupArrowEdge: Edge {
        popupAnchor.y > hostGlobalFrame.height / 2 ? .bottom : .top
    }

    private var popupMaxHeight: CGFloat {
        guard hostGlobalFrame.height > 0 else { return 560 }
        let available = max(popupAnchor.y, hostGlobalFrame.height - popupAnchor.y)
        return min(560, max(280, available - 32))
    }

    private var toolbarItems: [ToolbarItemSpec] {
        var items: [ToolbarItemSpec] = [
            ToolbarItemSpec(
                id: "undo", title: "Undo", systemImage: "arrow.uturn.backward",
                isEnabled: !isLeaving && pages.canUndo, accessibilityIdentifier: "editor.undo"
            ) {
                pages.undo()
            },
            ToolbarItemSpec(
                id: "redo", title: "Redo", systemImage: "arrow.uturn.forward",
                isEnabled: !isLeaving && pages.canRedo, accessibilityIdentifier: "editor.redo"
            ) {
                pages.redo()
            },
            ToolbarItemSpec(
                id: "ruler", title: "Ruler", systemImage: "ruler", isEnabled: isInputAvailable,
                isSelected: showsRuler, accessibilityIdentifier: "editor.ruler"
            ) {
                showsRuler.toggle()
            },
        ]
        if pages.canChangePaper {
            items.append(ToolbarItemSpec(
                id: "paper", title: "Change Paper", systemImage: "doc.text",
                isEnabled: !isLeaving && !pages.historyBusy, accessibilityIdentifier: "editor.paper"
            ) {
                activePopup = nil
                isChoosingPaper = true
            })
        }
        return items
    }

    var body: some View {
        NavigationStack {
            EditorToolbarHostView(
                toolbarModel: tools.toolbar,
                penCaseModel: tools.penCase,
                availableItems: toolbarItems,
                accentTheme: accentTheme,
                showsToolbar: !showsVaultCover && eyedropper == nil,
                allowedToolKinds: EditorTools.supportedToolKinds,
                allowedEraserModes: EditorTools.supportedEraserModes,
                onOpenSlotSettings: { slot in
                    openPopup(.toolPanel(slotID: slot.slot_id, initial: .settings), anchor: .penCase)
                },
                onRequestAddTool: {
                    openPopup(.addTool, anchor: .penCase)
                },
                onRequestThicknessPopover: { index, _ in
                    openPopup(
                        .thickness(slotID: tools.penCase.activeSlot.slot_id, presetIndex: index),
                        anchor: .quickStrip
                    )
                },
                onRequestAddColor: {
                    openPopup(
                        .toolPanel(slotID: tools.penCase.activeSlot.slot_id, initial: .colorPicker(fromSettings: false)),
                        anchor: .quickStrip
                    )
                }
            ) {
                PageScrollView(
                    pages: pages, tools: tools, palmRejection: palmRejection, inputReference: inputReference,
                    viewport: viewport, mode: mode, reading: reading,
                    isEnabled: isInputAvailable, showsRuler: showsRuler,
                    openColorPicker: { slotID in
                        openPopup(.toolPanel(slotID: slotID, initial: .colorPicker(fromSettings: false)), anchor: .quickStrip)
                    }
                )
                .overlay {
                    if let eyedropper {
                        EditorEyedropperView(eyedropper: eyedropper, onFinish: finishEyedropper)
                    }
                }
            }
                .background(InkTheme.surfaceGrouped.ignoresSafeArea())
                .background { if !reading { keyboardShortcuts } }
                .overlay(alignment: .bottom) {
                    if !reading && isInputAvailable {
                        ZoomLockView(viewport: viewport)
                            .padding(.bottom, tools.toolbar.dockEdge == .bottom ? 128 : 16)
                    }
                }
                .environment(\.toolbarFrameReporter) { [toolbarFrames] id, frame in
                    if frame.isEmpty {
                        toolbarFrames.frames.removeValue(forKey: id)
                    } else {
                        toolbarFrames.frames[id] = frame
                    }
                }
                .onGeometryChange(for: CGRect.self) { proxy in
                    proxy.frame(in: .global)
                } action: { frame in
                    if hostGlobalFrame != frame { hostGlobalFrame = frame }
                }
                .overlay(alignment: .topLeading) {
                    Color.clear
                        .frame(width: 1, height: 1)
                        .allowsHitTesting(false)
                        // Anchor to the 1 pt source before position expands to the editor bounds.
                        .popover(item: $activePopup, arrowEdge: popupArrowEdge) { popup in
                            popupContent(for: popup)
                                .tint(accentTheme.override.primaryColor)
                                .preferredColorScheme(preferredColorScheme)
                        }
                        .position(popupAnchor)
                }
                .overlay {
                    if let error = pages.loadError {
                        loadFailure(error)
                    }
                }
                .overlay(alignment: .bottomTrailing) {
                    if showsPerformancePanel && !reading {
                        TelemetryHUD(model: telemetry).padding()
                    }
                }
                .safeAreaInset(edge: .top, spacing: 0) {
                    if pages.showsLowMemoryNotice && !reading {
                        lowMemoryNotice
                    }
                }
                .navigationTitle(title)
                .navigationBarTitleDisplayMode(.inline)
                .toolbar(reading ? .hidden : .visible, for: .navigationBar)
                .toolbar {
                    ToolbarItem(placement: .topBarLeading) {
                        Button {
                            leave()
                        } label: {
                            Label("Back", systemImage: "chevron.backward").inkMinimumTapTarget()
                        }
                        .disabled(isLeaving)
                        .accessibilityIdentifier("editor.back")
                    }
                    if pages.notePages.count > 1 {
                        ToolbarItem(placement: .topBarTrailing) {
                            PageIndicatorView(viewport: viewport, count: pages.notePages.count)
                        }
                    }
                    ToolbarItem(placement: .topBarTrailing) {
                        Button { showingAppearance = true } label: {
                            Image(systemName: "circle.lefthalf.filled").inkMinimumTapTarget()
                        }
                        .accessibilityLabel("Appearance & Eye Care")
                        .accessibilityIdentifier("editor.appearance")
                        .popover(isPresented: $showingAppearance) {
                            AppearanceEyeCarePopover(appearance: appearance)
                                .tint(accentTheme.override.primaryColor)
                                .preferredColorScheme(preferredColorScheme)
                        }
                    }
                    ToolbarItem(placement: .topBarTrailing) {
                        ViewportMenu(mode: $mode, viewport: viewport) {
                            tools.toolbar.setReadingFocusMode(true)
                        }
                    }
                    if pages.hasSaveFailed {
                        ToolbarItem(placement: .topBarTrailing) {
                            Label("Not Saved", systemImage: "exclamationmark.triangle")
                                .labelStyle(.titleAndIcon)
                                .font(.footnote)
                                .foregroundStyle(InkTheme.statusWarning)
                        }
                    }
                }
                .alert("The Latest Changes Are Not Saved", isPresented: $isAskingToDiscard) {
                    Button("Keep Editing", role: .cancel) { isLeaving = false }
                    Button("Discard Changes", role: .destructive) { close() }
                } message: {
                    Text("Keep the note open to try again, for example after freeing some storage.")
                }
        }
        .statusBarHidden(reading)
        .alert("Could Not Restore the Change", isPresented: $pages.historyError) {
            Button("OK", role: .cancel) {}
        }
        .alert("Could Not Open Eyedropper", isPresented: $showsCaptureFailure) {
            Button("OK", role: .cancel) {}
        }
        .sheet(isPresented: $isChoosingPaper) {
            TemplateSwitcherSheet(initialTemplate: pages.currentPaper, switcher: pages)
        }
        .overlay {
            // Also hides the note from the picture that the app switcher keeps.
            if showsVaultCover {
                vaultCover
            }
        }
        .sheet(isPresented: $isUnlocking) {
            VaultUnlockSheet(controller: vault) {
                Task { await pages.flush() }
            }
        }
        .onChange(of: PaperTone(appearance.config), initial: true) { _, tone in
            pages.setTone(tone)
        }
        .onChange(of: showsVaultCover) { _, covered in
            if covered { eyedropper = nil }
        }
        .onChange(of: isLockedAway) { _, isLocked in
            if isLocked { closeLockedNote() }
        }
        .onChange(of: tools.toolbar.payload.reading_focus_mode) { _, isReading in
            if isReading {
                activePopup = nil
                showingAppearance = false
                eyedropper = nil
                isChoosingPaper = false
            }
        }
        .task {
            // Rust locks the vault by itself after some time and cannot tell the screen.
            while isInVault, !Task.isCancelled {
                try? await Task.sleep(for: .seconds(5))
                await vault.syncStatus()
            }
        }
        .onChange(of: scenePhase) { _, phase in
            // Nothing guarantees that the app gets as far as the background.
            if phase != .active {
                saveBeforeSuspension()
            }
        }
    }

    private func loadFailure(_ error: any Error) -> some View {
        ContentUnavailableView {
            Label("This Page Could Not Be Loaded", systemImage: "exclamationmark.triangle")
        } description: {
            Text(AppDocumentRouter.openFailureMessage(for: error))
        } actions: {
            Button {
                pages.retryLoading()
            } label: {
                Text("Try Again").inkMinimumTapTarget()
            }
        }
        .background(InkTheme.surfaceGrouped)
    }

    private var vaultCover: some View {
        ContentUnavailableView {
            Label("Vault Locked", systemImage: "lock.fill")
        } description: {
            Text("Unlock the vault to go on with this note.")
        } actions: {
            if isLockedAway {
                Button {
                    isUnlocking = true
                } label: {
                    Text("Unlock Vault").inkMinimumTapTarget()
                }
                .buttonStyle(.borderedProminent)
                Button {
                    leave()
                } label: {
                    Text("Close Note").inkMinimumTapTarget()
                }
            }
        }
        .background(InkTheme.surfaceGrouped.ignoresSafeArea())
    }

    /// The note goes away with the key, unless its newest ink could not be saved in time. That ink
    /// waits behind the cover until the vault is open again.
    private func closeLockedNote() {
        activePopup = nil
        isChoosingPaper = false
        Task {
            await tools.flush()
            if await pages.flush(), isLockedAway { close() }
        }
    }

    private var keyboardShortcuts: some View {
        HStack(spacing: 0) {
            Button("") { pages.undo() }
                .disabled(!isInputAvailable || !pages.canUndo)
                .keyboardShortcut("z", modifiers: .command)
            Button("") { pages.redo() }
                .disabled(!isInputAvailable || !pages.canRedo)
                .keyboardShortcut("z", modifiers: [.command, .shift])
        }
        .frame(width: 0, height: 0)
        .opacity(0)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    private func openPopup(_ popup: ActiveToolPopup, anchor: PopupAnchorKind) {
        guard isInputAvailable else { return }
        popupAnchor = anchorPoint(for: anchor, in: toolbarFrames.frames)
        activePopup = popup
    }

    private func anchorPoint(for kind: PopupAnchorKind, in frames: [String: CGRect]) -> CGPoint {
        let keys = kind == .penCase
            ? ["floating.penCase", "sticky.topBar", "floating.quickStrip", "sticky.quickStrip"]
            : ["floating.quickStrip", "sticky.quickStrip", "floating.penCase", "sticky.topBar"]
        let width = max(hostGlobalFrame.width, 1)
        let height = max(hostGlobalFrame.height, 1)
        guard let global = keys.compactMap({ frames[$0] }).first, hostGlobalFrame.width > 0 else {
            return CGPoint(x: width / 2, y: min(72, height / 2))
        }
        let localX = min(max(global.midX - hostGlobalFrame.minX, 24), max(24, width - 24))
        let localY = min(max(global.midY - hostGlobalFrame.minY, 24), max(24, height - 24))
        return CGPoint(x: localX, y: localY)
    }

    private func startEyedropper(for slotID: String) {
        activePopup = nil
        guard isInputAvailable, let surface = inputReference.surface else { return }
        // The capture covers the canvas view, outside the toolbar popover.
        eyedropper = EditorEyedropper.capture(in: surface, slotID: slotID, tools: tools, pages: pages)
        showsCaptureFailure = eyedropper == nil
    }

    private func finishEyedropper(_ color: UInt32?) {
        if !isLeaving, !showsVaultCover { eyedropper?.finish(with: color, tools: tools) }
        eyedropper = nil
    }

    @ViewBuilder
    private func popupContent(for popup: ActiveToolPopup) -> some View {
        switch popup {
        case .toolPanel(let slotID, let initial):
            ToolPanelPopoverView(
                tools: tools,
                slotID: slotID,
                initial: initial,
                accentTheme: accentTheme,
                maxHeight: popupMaxHeight,
                onRequestEyedropper: { startEyedropper(for: slotID) },
                onDismiss: { activePopup = nil }
            )

        case .addTool:
            AddToolSheet(
                model: tools.penCase,
                accentTheme: accentTheme,
                allowedKinds: EditorTools.supportedToolKinds,
                onDismiss: { activePopup = nil }
            )
            .frame(width: 280, height: min(520, popupMaxHeight))

        case .thickness(let slotID, let presetIndex):
            ThicknessPopoverView(
                model: tools.penCase,
                slotID: slotID,
                presetIndex: presetIndex,
                accentTheme: accentTheme,
                onDismiss: { activePopup = nil }
            )
        }
    }

    private var lowMemoryNotice: some View {
        HStack(spacing: 12) {
            Label(
                "Memory is low. Close windows you do not need.",
                systemImage: "exclamationmark.triangle"
            )
            .font(.footnote)
            Spacer(minLength: 0)
            Button {
                pages.showsLowMemoryNotice = false
            } label: {
                Text("OK").inkMinimumTapTarget()
            }
        }
        .padding(.horizontal)
        .background(.bar)
    }

    private func leave() {
        activePopup = nil
        eyedropper = nil
        isLeaving = true
        Task {
            await tools.flush()
            if await pages.flush() {
                close()
            } else {
                isAskingToDiscard = true
            }
        }
    }

    private func close() {
        activePopup = nil
        pages.close()
        onClose()
    }

    private func saveBeforeSuspension() {
        let time = ExtraRunningTime(name: "Save open pages")
        Task {
            await tools.flush()
            await pages.flush()
            time.end()
        }
    }
}

private enum PopupAnchorKind { case penCase, quickStrip }

@MainActor
private final class ToolbarFrameStore {
    var frames: [String: CGRect] = [:]
}

private enum ActiveToolPopup: Identifiable, Equatable {
    case toolPanel(slotID: String, initial: ToolPanelDestination)
    case addTool
    case thickness(slotID: String, presetIndex: Int)

    enum ToolPanelDestination: Equatable {
        case settings
        case colorPicker(fromSettings: Bool)
        case paletteManager(fromSettings: Bool)
    }

    var id: String {
        switch self {
        case .toolPanel(let slotID, let initial): "toolPanel.\(slotID).\(initial)"
        case .addTool: "addTool"
        case .thickness(let slotID, let presetIndex): "thickness.\(slotID).\(presetIndex)"
        }
    }
}

/// Switches in place between tool settings, color picker, and palette manager inside one popover.
private struct ToolPanelPopoverView: View {
    let tools: EditorTools
    let slotID: String
    let accentTheme: InkAccentTheme
    let maxHeight: CGFloat
    let onRequestEyedropper: () -> Void
    let onDismiss: () -> Void
    @State private var destination: ActiveToolPopup.ToolPanelDestination

    init(
        tools: EditorTools, slotID: String, initial: ActiveToolPopup.ToolPanelDestination,
        accentTheme: InkAccentTheme, maxHeight: CGFloat,
        onRequestEyedropper: @escaping () -> Void, onDismiss: @escaping () -> Void
    ) {
        self.tools = tools; self.slotID = slotID; self.accentTheme = accentTheme
        self.maxHeight = maxHeight; self.onDismiss = onDismiss
        self.onRequestEyedropper = onRequestEyedropper
        _destination = State(initialValue: initial)
    }

    private var slotKind: PenSlotKind {
        let slot = tools.penCase.slots.first { $0.slot_id == slotID } ?? tools.penCase.activeSlot
        return PenSlotKind(rawValue: slot.tool_kind) ?? .fountain
    }

    private var colorBinding: Binding<UInt32> {
        Binding(
            get: { tools.penCase.slots.first { $0.slot_id == slotID }?.rgba_packed ?? tools.penCase.activeSlot.rgba_packed },
            set: { _ = tools.penCase.setColor(rgbaPacked: $0, forSlot: slotID) }
        )
    }

    var body: some View {
        switch destination {
        case .settings:
            ToolSettingsPopoverView(
                model: tools.penCase, slotID: slotID, accentTheme: accentTheme,
                onRequestColorPicker: { destination = .colorPicker(fromSettings: true) },
                onClearLayer: nil, onSlotRemoved: onDismiss
            )
            .frame(width: 300, height: maxHeight)

        case .colorPicker(let fromSettings):
            VStack(spacing: 0) {
                header(title: "Color", backTitle: fromSettings ? "Back" : nil,
                       onBack: fromSettings ? { destination = .settings } : nil, doneID: "colorPicker.done")
                Divider().overlay(InkTheme.dividerSubtle)
                ColorPickerSheet(
                    model: tools.palettes, tool: slotKind, color: colorBinding,
                    onManagePalettes: { destination = .paletteManager(fromSettings: fromSettings) },
                    onRequestEyedropper: onRequestEyedropper
                )
            }
            .frame(width: 300, height: min(520, maxHeight))
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("colorPicker.container")

        case .paletteManager(let fromSettings):
            VStack(spacing: 0) {
                header(title: "Palettes", backTitle: "Color",
                       onBack: { destination = .colorPicker(fromSettings: fromSettings) }, doneID: "paletteManager.done")
                Divider().overlay(InkTheme.dividerSubtle)
                PaletteManagerView(model: tools.palettes, tool: slotKind)
            }
            .frame(width: 320, height: min(480, maxHeight))
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("paletteManager.container")
        }
    }

    private func header(title: String, backTitle: String?, onBack: (() -> Void)?, doneID: String) -> some View {
        HStack(spacing: 4) {
            if let backTitle, let onBack {
                Button(action: onBack) {
                    HStack(spacing: 3) {
                        Image(systemName: "chevron.backward").font(.subheadline.weight(.semibold))
                        Text(backTitle).font(.subheadline.weight(.medium))
                    }
                    .foregroundStyle(accentTheme.override.primaryColor).padding(.horizontal, 6)
                    .inkMinimumTapTarget(alignment: .leading)
                }
                .buttonStyle(.plain).accessibilityIdentifier("toolPopup.panelBack")
            } else {
                Color.clear.frame(width: InkTheme.HIG.minimumTapTarget, height: InkTheme.HIG.minimumTapTarget)
                    .accessibilityHidden(true)
            }
            Text(title).font(.headline).foregroundStyle(InkTheme.textPrimary)
                .frame(maxWidth: .infinity).accessibilityAddTraits(.isHeader)
            Button(action: onDismiss) {
                Text("Done").font(.subheadline.weight(.semibold)).foregroundStyle(accentTheme.override.primaryColor)
                    .padding(.horizontal, 6).inkMinimumTapTarget(alignment: .trailing)
            }
            .buttonStyle(.plain).accessibilityIdentifier(doneID)
        }
        .padding(.horizontal, 8).padding(.vertical, 4)
    }
}

/// Compact popover for editing one of the 3 quick thickness presets on the active tool.
private struct ThicknessPopoverView: View {
    let model: PenCaseModel
    let slotID: String
    let presetIndex: Int
    let accentTheme: InkAccentTheme
    let onDismiss: () -> Void

    var body: some View {
        let slot = model.slots.first { $0.slot_id == slotID } ?? model.activeSlot
        let kind = PenSlotKind(rawValue: slot.tool_kind) ?? .fountain
        let isEraser = kind == .eraser
        let range: ClosedRange<Double> = isEraser
            ? Double(PenCaseModel.eraserRadiusRange.lowerBound)...Double(PenCaseModel.eraserRadiusRange.upperBound)
            : Double(PenCaseModel.widthRange.lowerBound)...Double(PenCaseModel.widthRange.upperBound)
        let step: Double = isEraser ? 1.0 : ((kind == .highlighter || kind == .watercolor) ? 0.5 : 0.1)
        let current = isEraser ? model.eraserPreferences.radius_pt : slot.base_width_pt
        let formatted = isEraser ? "\(Int(current.rounded())) pt" : String(format: "%.1f pt", current)

        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text(isEraser ? "Eraser Size" : "Thickness").font(.headline).foregroundStyle(InkTheme.textPrimary)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 8)
                Button(action: onDismiss) {
                    Text("Done").font(.subheadline.weight(.semibold)).foregroundStyle(accentTheme.override.primaryColor)
                        .inkMinimumTapTarget(alignment: .trailing)
                }
                .buttonStyle(.plain).accessibilityIdentifier("thicknessPopover.done")
            }
            Divider().overlay(InkTheme.dividerSubtle)
            ToolPrecisionSlider(
                title: isEraser ? "Size" : "Width",
                value: Binding(
                    get: { Double(current) },
                    set: { _ = model.setThickness(Float($0), forSlot: slot.slot_id, presetIndex: presetIndex) }
                ),
                in: kind == .laser ? 2...14 : range, step: step, formattedValue: formatted,
                accessibilityIdentifierPrefix: "thicknessPopover.width", accentTheme: accentTheme
            )
        }
        .padding(16).frame(width: 280).fixedSize(horizontal: false, vertical: true)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("thicknessPopover.container")
    }
}

/// A page that is alive: its ink, its picture and the view that takes its touches.
@MainActor
final class EditorPage {
    let session: EditorSession
    let canvas: PageCanvasView
    let touchView = InkTouchView(frame: .zero)
    fileprivate var pdfBackground: PdfTileLayerView?
    fileprivate var changes: AnyCancellable?
    private var readiness: AnyCancellable?

    fileprivate init(session: EditorSession, canvas: PageCanvasView) {
        self.session = session
        self.canvas = canvas
        readiness = session.$loadState.sink { [weak touchView] state in
            if case .ready = state {
                touchView?.accessibilityTraits.remove(.notEnabled)
            } else {
                touchView?.accessibilityTraits.insert(.notEnabled)
            }
        }
    }

    fileprivate func clearPdfBackground() {
        pdfBackground?.releaseResources()
        pdfBackground?.removeFromSuperview()
        pdfBackground = nil
    }
}

/// The alive pages of one note: those on screen, those that still have to be saved, and the one
/// that undo works on.
@MainActor
final class EditorPages: ObservableObject {
    @Published private(set) var notePages: [NotePage]

    /// Counts the changes of the sessions, so that the screen follows them.
    @Published private var sessionChanges = 0
    private enum Edit {
        case ink([InkChange])
        case paper
    }

    private struct Step {
        let pageID: String
        let edit: Edit
    }

    private var past: [Step] = []
    private var future: [Step] = []
    private var pendingStep: Task<Void, Never>?
    private var loadingHistoryPageID: String?
    @Published private(set) var historyBusy = false
    @Published var historyError = false
    /// Used to pick the current page when two pages are visible.
    @Published private var lastEditedID: String?
    @Published var showsLowMemoryNotice = false

    private let document: any NoteDocument
    private let resources: CanvasResources
    private let paperSource: any PaperTemplateSource
    private let contactFilter: any ContactFilter
    private let tools: EditorTools
    private let telemetry: TelemetryHUDModel?
    private let memory: MemoryBudgetGuard
    private var memoryRelief: MemoryRelief?
    private var toolUpdates: AnyCancellable?
    private var hasShownLowMemoryNotice = false
    private var tone: PaperTone
    let engineBudget = LiveEngineBudget()
    private let pageIndices: [String: Int]
    private var alive: [String: EditorPage] = [:]
    private var onScreen: Set<String> = []
    private var pdfAdapters: [String: any PdfEngineAdapter] = [:]
    private var pdfAdapterTasks: [String: Task<any PdfEngineAdapter, any Error>] = [:]
    private var pdfLoadError: (any Error)?
    var revealHistoryPage: ((String) -> Void)?

    init(
        document: any NoteDocument, resources: CanvasResources, contactFilter: any ContactFilter,
        tools: EditorTools = EditorTools(), telemetry: TelemetryHUDModel? = nil,
        memory: MemoryBudgetGuard = .shared,
        paperSource: any PaperTemplateSource = RustPaperTemplateSource(),
        tone: PaperTone = PaperTone()
    ) {
        self.tone = tone
        self.document = document
        self.paperSource = paperSource
        self.resources = resources
        self.contactFilter = contactFilter
        self.tools = tools
        self.telemetry = telemetry
        self.memory = memory
        let pages = document.pages
        notePages = pages
        pageIndices = Dictionary(
            pages.enumerated().map { ($0.element.id, $0.offset) }, uniquingKeysWith: { first, _ in first }
        )
        memoryRelief = MemoryRelief(memory: memory, label: "Pages off screen") { [weak self] in
            await self?.relieveMemory(openWindowCount: UIApplication.shared.connectedScenes.count)
        }
        toolUpdates = tools.toolPublisher.dropFirst().sink { [weak self] state in
            self?.applyTool(state)
        }
    }

    var hasSaveFailed: Bool {
        for page in alive.values {
            if case .failed = page.session.saveState { return true }
        }
        return false
    }

    var loadError: (any Error)? {
        if let pdfLoadError { return pdfLoadError }
        for (id, page) in alive where onScreen.contains(id) {
            if case .failed(let error) = page.session.loadState { return error }
        }
        return nil
    }

    // MARK: - Undo

    var canUndo: Bool { !historyBusy && !past.isEmpty }
    var canRedo: Bool { !historyBusy && !future.isEmpty }

    func undo() { step(redo: false) }
    func redo() { step(redo: true) }

    private func record(_ edit: Edit, on id: String) {
        past.append(Step(pageID: id, edit: edit))
        if past.count > EditorSession.maxUndoSteps { past.removeFirst() }
        future.removeAll()
        didEdit(id)
        sessionChanges += 1
    }

    private func step(redo: Bool) {
        guard !historyBusy, !alive.values.contains(where: { $0.session.isDrawing }),
              let next = redo ? future.last : past.last else { return }

        switch next.edit {
        case .ink(let changes):
            guard let target = notePages.first(where: { $0.id == next.pageID }) else { return }
            let session = page(for: target).session
            if case .ready = session.loadState {
                complete(.ink(session.applyHistory(changes)), on: target.id, redo: redo)
                return
            }
            session.open()
            historyBusy = true
            loadingHistoryPageID = target.id
            pendingStep = Task {
                defer { endStep() }
                await session.waitForLoad()
                guard !Task.isCancelled else { return }
                guard case .ready = session.loadState, alive[target.id]?.session === session else {
                    if !onScreen.contains(target.id), case .saved = session.saveState,
                       alive[target.id]?.session === session {
                        alive[target.id]?.clearPdfBackground()
                        session.close()
                        alive[target.id] = nil
                    }
                    historyError = true
                    return
                }
                complete(.ink(session.applyHistory(changes)), on: target.id, redo: redo)
            }
        case .paper:
            guard let document = document as? any PaperNoteDocument else {
                forgetPaperSteps()
                return
            }
            historyBusy = true
            pendingStep = Task {
                defer { endStep() }
                do {
                    let restored = try await document.stepPaper(redo: redo)
                    guard !Task.isCancelled else { return }
                    refreshPaper(restored)
                    complete(.paper, on: next.pageID, redo: redo)
                } catch {
                    // Never let a lost or failed paper step block ink undo.
                    forgetPaperSteps()
                    historyError = true
                }
            }
        }
    }

    private func complete(_ inverse: Edit, on id: String, redo: Bool) {
        let step = Step(pageID: id, edit: inverse)
        if redo {
            future.removeLast()
            past.append(step)
        } else {
            past.removeLast()
            future.append(step)
        }
        didEdit(id)
        sessionChanges += 1
        revealHistoryPage?(id)
    }

    private func endStep() {
        pendingStep = nil
        let id = loadingHistoryPageID
        loadingHistoryPageID = nil
        historyBusy = false
        if let id, !onScreen.contains(id) { release(id) }
    }

    private func forgetPaperSteps() {
        func isPaper(_ step: Step) -> Bool {
            if case .paper = step.edit { return true }
            return false
        }
        past.removeAll(where: isPaper)
        future.removeAll(where: isPaper)
        sessionChanges += 1
    }

    private func didEdit(_ id: String) {
        if lastEditedID != id { lastEditedID = id }
    }

    // MARK: - Pages

    func retryLoading() {
        if pdfLoadError != nil {
            pdfLoadError = nil
            pdfAdapters.removeAll()
            for id in alive.keys {
                showPaper(onPage: id)
            }
        }
        for page in alive.values {
            if case .failed = page.session.loadState {
                page.session.open()
            }
        }
    }

    /// The page, made and loaded if needed. Call `release` when it leaves the screen.
    func show(_ notePage: NotePage) -> EditorPage {
        onScreen.insert(notePage.id)
        return page(for: notePage)
    }

    private func page(for notePage: NotePage) -> EditorPage {
        if let page = alive[notePage.id] {
            page.session.open()
            return page
        }

        let session = EditorSession(document: document, page: notePage, resources: resources)
        session.engineBudget = engineBudget
        let canvas = PageCanvasView(resources: resources)
        canvas.setTone(displayTone(of: notePage))
        let page = EditorPage(session: session, canvas: canvas)
        page.touchView.handler = session
        page.touchView.contactFilter = contactFilter
        applyTool(tools.activeTool, to: page)
        page.touchView.onOneShotEraserUsed = { [weak tools] in
            tools?.handleOneShotEraserUsed()
        }
        session.canBeginGesture = { [weak self] in
            guard let self else { return false }
            return !historyBusy && !alive.values.contains { $0.session.isCutting }
        }
        session.onEdit = { [weak self] changes in self?.record(.ink(changes), on: notePage.id) }
        if let telemetry {
            session.onFrame = { time, workMicros in
                telemetry.recordFrame(timestampSec: time, cpuMicros: workMicros)
            }
        }
        session.attach(to: canvas)
        session.open()
        // Only now: the call may come from inside a view update, which must not publish.
        page.changes = session.objectWillChange.sink { [weak self, weak page] _ in
            guard let self else { return }
            sessionChanges += 1
            guard !onScreen.contains(notePage.id) else { return }
            // A background retry may have succeeded. Read the new state after willChange.
            Task { @MainActor [weak self, weak page] in
                if let page { self?.discardIfSaved(notePage.id, page) }
            }
        }
        alive[notePage.id] = page
        showPaper(onPage: notePage.id)
        return page
    }

    /// Clean pages leave synchronously, even if their load has not finished. Dirty pages
    /// keep their ink through save failures, without tying up an engine for each failed write.
    func release(_ id: String) {
        onScreen.remove(id)
        guard let page = alive[id], id != loadingHistoryPageID else { return }
        let session = page.session
        if id != lastEditedID, !session.isDrawing, case .saved = session.saveState {
            discardIfSaved(id, page)
            return
        }
        // Let undo in the same event reuse the session before detaching the input state.
        Task {
            guard !onScreen.contains(id), alive[id] === page, id != loadingHistoryPageID else { return }
            session.park()
            if await session.flush() {
                discardIfSaved(id, page)
            } else if !onScreen.contains(id), id != loadingHistoryPageID, alive[id] === page {
                // A lasso worker may have held the engine during the first park attempt.
                session.park()
            }
        }
    }

    private func discardIfSaved(_ id: String, _ page: EditorPage) {
        guard !onScreen.contains(id), id != loadingHistoryPageID, alive[id] === page,
              !page.session.isDrawing, case .saved = page.session.saveState else { return }
        page.clearPdfBackground()
        page.session.close()
        alive[id] = nil
    }

    /// Evict the last edit too, retaining its independent undo records.
    func relieveMemory(openWindowCount: Int) async {
        for (id, page) in alive where !onScreen.contains(id) && id != loadingHistoryPageID {
            guard await page.session.flush(), !onScreen.contains(id), !historyBusy,
                  alive[id] === page, !page.session.isDrawing else { continue }
            discardIfSaved(id, page)
        }
        if !onScreen.contains(where: { id in notePages.first(where: { $0.id == id })?.pdf != nil }) {
            for task in pdfAdapterTasks.values { task.cancel() }
            pdfAdapterTasks.removeAll()
            pdfAdapters.removeAll()
        }
        if memory.shouldShowUserLowMemoryBanner(
            openWindowCount: openWindowCount, alreadyShownForDocument: hasShownLowMemoryNotice
        ) {
            hasShownLowMemoryNotice = true
            showsLowMemoryNotice = true
        }
    }

    /// - Returns: `false` when some ink is not on disk.
    @discardableResult
    func flush() async -> Bool {
        await pendingStep?.value
        var isSaved = true
        for page in Array(alive.values) {
            if await !page.session.flush() {
                isSaved = false
            }
        }
        return isSaved
    }

    /// Call `flush()` first.
    func close() {
        pendingStep?.cancel()
        for task in pdfAdapterTasks.values { task.cancel() }
        pdfAdapterTasks.removeAll()
        pdfAdapters.removeAll()
        for page in alive.values {
            page.clearPdfBackground()
            page.session.close()
        }
        alive = [:]
    }

    private func applyTool(_ state: ActiveToolState) {
        for page in alive.values {
            applyTool(state, to: page)
        }
    }

    private func applyTool(_ state: ActiveToolState, to page: EditorPage) {
        page.session.brush = state.brush
        page.session.laserFadeDuration = state.laserFadeDuration
        page.session.scribblesErase = state.scribblesErase
        page.session.eraser = state.eraser
        page.touchView.options = state.touchOptions
    }
}

// MARK: - Paper

extension EditorPages: TemplateSwitching {
    var canChangePaper: Bool {
        guard document is any PaperNoteDocument, notePages.contains(where: { $0.pdf == nil }) else {
            return false
        }
        if let currentPageID, let current = notePages.first(where: { $0.id == currentPageID }) {
            return current.pdf == nil
        }
        return true
    }

    var currentPaper: PaperTemplate {
        notePages.first { $0.id == currentPageID }?.paper ?? .blank
    }

    func applyTemplate(_ template: PaperTemplate, scope: PaperTemplateScope) async throws {
        guard let document = document as? any PaperNoteDocument, let id = currentPageID else {
            throw NoteLibraryError.notFound
        }
        guard !historyBusy, !alive.values.contains(where: { $0.session.isDrawing }) else {
            throw NoteLibraryError.storage("Finish the current edit first.")
        }
        historyBusy = true
        defer { historyBusy = false }
        let updated = try await document.setPaper(template, scope: scope, onPage: id)
        refreshPaper(updated)
        record(.paper, on: id)
    }

    private func refreshPaper(_ updated: [NotePage]) {
        notePages = updated
        for id in alive.keys {
            showPaper(onPage: id)
        }
    }

    /// The page the user worked on last, while it is in view.
    private var currentPageID: String? {
        if let lastEditedID, onScreen.contains(lastEditedID) { return lastEditedID }
        return notePages.first { onScreen.contains($0.id) }?.id
    }

    /// Freeze the same page positions and strokes as the screenshot, even if the window resizes.
    func eyedropperPages(in surface: UIView) -> [EyedropperPage] {
        onScreen.compactMap { id in
            guard let page = alive[id], page.canvas.isDescendant(of: surface) else { return nil }
            let frame = page.canvas.convert(page.canvas.bounds, to: surface)
            guard !frame.isEmpty, page.canvas.bounds.width > 0 else { return nil }
            let scale = frame.width / page.canvas.bounds.width * surface.traitCollection.displayScale
            return EyedropperPage(page: page, frame: frame, scale: scale)
        }
    }

    func setTone(_ newTone: PaperTone) {
        guard tone != newTone else { return }
        tone = newTone
        for page in alive.values { page.canvas.setTone(displayTone(of: page.session.page)) }
    }

    /// A PDF page stays white, so its ink must not turn white either.
    private func displayTone(of page: NotePage) -> PaperTone {
        page.pdf == nil ? tone : PaperTone()
    }

    private func showPaper(onPage id: String) {
        guard let index = pageIndices[id], notePages.indices.contains(index),
              let editorPage = alive[id]
        else { return }
        let notePage = notePages[index]
        if let pdf = notePage.pdf {
            editorPage.canvas.setPaper([])
            if let adapter = pdfAdapters[pdf.pdfHash] {
                attachPdfBackground(adapter: adapter, pdf: pdf, pageSize: notePage.size, to: editorPage)
                return
            }
            Task { [weak self] in
                guard let self else { return }
                do {
                    let adapter = try await self.loadPdfAdapter(forHash: pdf.pdfHash)
                    guard !Task.isCancelled,
                          let current = self.alive[id],
                          self.notePages[index].pdf == pdf
                    else { return }
                    self.attachPdfBackground(adapter: adapter, pdf: pdf, pageSize: notePage.size, to: current)
                } catch is CancellationError {
                    return
                } catch {
                    self.pdfLoadError = error
                    self.sessionChanges += 1
                }
            }
            return
        }
        editorPage.clearPdfBackground()
        guard let paper = notePage.paper else {
            editorPage.canvas.setPaper([])
            return
        }
        Task { [weak self] in
            guard let self, self.alive[id] != nil,
                  let shapes = try? await self.paperSource.shapes(for: paper.fitted(to: notePage.size)),
                  self.notePages.indices.contains(index), self.notePages[index].paper == paper
            else { return }
            alive[id]?.canvas.setPaper(shapes)
        }
    }

    private func attachPdfBackground(
        adapter: any PdfEngineAdapter,
        pdf: NotePdfPage,
        pageSize: CGSize,
        to editorPage: EditorPage
    ) {
        editorPage.clearPdfBackground()
        let view = PdfTileLayerView(
            adapter: adapter,
            pageIndex: pdf.pageIndex,
            pageSize: pageSize,
            frame: editorPage.canvas.paperView.bounds
        )
        editorPage.canvas.paperView.addSubview(view)
        editorPage.pdfBackground = view
    }

    private func loadPdfAdapter(forHash pdfHash: String) async throws -> any PdfEngineAdapter {
        if let existing = pdfAdapters[pdfHash] { return existing }
        if let task = pdfAdapterTasks[pdfHash] { return try await task.value }
        guard let pdfDoc = document as? any PdfBackedNoteDocument else {
            throw NoteLibraryError.damaged
        }
        let task = Task<any PdfEngineAdapter, any Error> {
            let url = try await pdfDoc.pdfURL(forHash: pdfHash)
            return try await Task.detached(priority: .userInitiated) {
                try ApplePdfKitAdapter(url: url)
            }.value
        }
        pdfAdapterTasks[pdfHash] = task
        do {
            let adapter = try await task.value
            pdfAdapterTasks[pdfHash] = nil
            pdfAdapters[pdfHash] = adapter
            return adapter
        } catch {
            pdfAdapterTasks[pdfHash] = nil
            throw error
        }
    }
}

/// Time from the system to finish some work after the app left the screen.
@MainActor
final class ExtraRunningTime {
    private var identifier = UIBackgroundTaskIdentifier.invalid

    init(name: String) {
        identifier = UIApplication.shared.beginBackgroundTask(withName: name) { [weak self] in
            self?.end()
        }
    }

    func end() {
        guard identifier != .invalid else { return }
        UIApplication.shared.endBackgroundTask(identifier)
        identifier = .invalid
    }
}
