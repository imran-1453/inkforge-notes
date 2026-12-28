import Combine
import SwiftUI
import UIKit

/// One open note: a bar with the way back and the title, and the pages below it.
struct EditorScreen: View {
    private let title: String
    private let telemetry: TelemetryHUDModel
    private let vault: VaultController
    private let isInVault: Bool
    private let onClose: () -> Void

    @AppStorage(AppHealth.showsPanelKey) private var showsPerformancePanel = false
    @StateObject private var pages: EditorPages
    @Environment(\.scenePhase) private var scenePhase
    @State private var isLeaving = false
    @State private var isAskingToDiscard = false
    @State private var isChoosingPaper = false
    @State private var isUnlocking = false

    init(
        note: AppDocumentRouter.OpenedNote,
        services: AppServices,
        onClose: @escaping () -> Void
    ) {
        title = note.title
        telemetry = services.telemetry
        vault = services.vault
        isInVault = note.isInVault
        self.onClose = onClose
        _pages = StateObject(wrappedValue: {
            let pages = EditorPages(
                document: note.document, resources: services.resources,
                contactFilter: services.contactFilter, telemetry: services.telemetry
            )
            services.openEditors.add(pages)
            return pages
        }())
    }

    private var isLockedAway: Bool { isInVault && vault.status != .unlocked }

    var body: some View {
        NavigationStack {
            PageScrollView(pages: pages, isEnabled: !isLeaving && !isLockedAway)
                .background(InkTheme.surfaceGrouped.ignoresSafeArea())
                .overlay {
                    if let error = pages.loadError {
                        loadFailure(error)
                    }
                }
                .overlay(alignment: .bottomTrailing) {
                    if showsPerformancePanel {
                        TelemetryHUD(model: telemetry).padding()
                    }
                }
                .safeAreaInset(edge: .top, spacing: 0) {
                    if pages.showsLowMemoryNotice {
                        lowMemoryNotice
                    }
                }
                .navigationTitle(title)
                .navigationBarTitleDisplayMode(.inline)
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
                    if pages.hasSaveFailed {
                        ToolbarItem(placement: .topBarTrailing) {
                            Label("Not Saved", systemImage: "exclamationmark.triangle")
                                .labelStyle(.titleAndIcon)
                                .font(.footnote)
                                .foregroundStyle(InkTheme.statusWarning)
                        }
                    }
                    if pages.canChangePaper {
                        ToolbarItem(placement: .topBarTrailing) {
                            Button {
                                isChoosingPaper = true
                            } label: {
                                Label("Change Paper", systemImage: "doc.text").inkMinimumTapTarget()
                            }
                            .disabled(isLeaving)
                            .accessibilityIdentifier("editor.paper")
                        }
                    }
                    ToolbarItemGroup(placement: .topBarTrailing) {
                        Button {
                            pages.undo()
                        } label: {
                            Label("Undo", systemImage: "arrow.uturn.backward").inkMinimumTapTarget()
                        }
                        .disabled(isLeaving || !pages.canUndo)
                        .keyboardShortcut("z", modifiers: .command)
                        .accessibilityIdentifier("editor.undo")

                        Button {
                            pages.redo()
                        } label: {
                            Label("Redo", systemImage: "arrow.uturn.forward").inkMinimumTapTarget()
                        }
                        .disabled(isLeaving || !pages.canRedo)
                        .keyboardShortcut("z", modifiers: [.command, .shift])
                        .accessibilityIdentifier("editor.redo")
                    }
                }
                .alert("The Latest Changes Are Not Saved", isPresented: $isAskingToDiscard) {
                    Button("Keep Editing", role: .cancel) { isLeaving = false }
                    Button("Discard Changes", role: .destructive) { close() }
                } message: {
                    Text("Keep the note open to try again, for example after freeing some storage.")
                }
        }
        .sheet(isPresented: $isChoosingPaper) {
            TemplateSwitcherSheet(initialTemplate: pages.currentPaper, switcher: pages)
        }
        .overlay {
            // Also hides the note from the picture that the app switcher keeps.
            if isInVault, isLockedAway || scenePhase != .active {
                vaultCover
            }
        }
        .sheet(isPresented: $isUnlocking) {
            VaultUnlockSheet(controller: vault) {
                Task { await pages.flush() }
            }
        }
        .onChange(of: isLockedAway) { _, isLocked in
            if isLocked { closeLockedNote() }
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
        isChoosingPaper = false
        Task {
            if await pages.flush(), isLockedAway { close() }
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
        isLeaving = true
        Task {
            if await pages.flush() {
                close()
            } else {
                isAskingToDiscard = true
            }
        }
    }

    private func close() {
        pages.close()
        onClose()
    }

    private func saveBeforeSuspension() {
        let time = ExtraRunningTime(name: "Save open pages")
        Task {
            await pages.flush()
            time.end()
        }
    }
}

/// A page that is alive: its ink, its picture and the view that takes its touches.
@MainActor
final class EditorPage {
    let session: EditorSession
    let canvas: PageCanvasView
    let touchView = InkTouchView(frame: .zero)
    fileprivate var changes: AnyCancellable?

    fileprivate init(session: EditorSession, canvas: PageCanvasView) {
        self.session = session
        self.canvas = canvas
    }
}

/// The alive pages of one note: those on screen, those that still have to be saved, and the one
/// that undo works on.
@MainActor
final class EditorPages: ObservableObject {
    @Published private(set) var notePages: [NotePage]

    /// Counts the changes of the sessions, so that the screen follows them.
    @Published private var sessionChanges = 0
    /// Undo works on this page.
    @Published private var lastEditedID: String?
    @Published var showsLowMemoryNotice = false

    private let document: any NoteDocument
    private let resources: CanvasResources
    private let paperSource: any PaperTemplateSource
    private let contactFilter: any ContactFilter
    private let telemetry: TelemetryHUDModel?
    private let memory: MemoryBudgetGuard
    private var memoryRelief: MemoryRelief?
    private var hasShownLowMemoryNotice = false
    private var alive: [String: EditorPage] = [:]
    private var onScreen: Set<String> = []

    init(
        document: any NoteDocument, resources: CanvasResources, contactFilter: any ContactFilter,
        telemetry: TelemetryHUDModel? = nil, memory: MemoryBudgetGuard = .shared,
        paperSource: any PaperTemplateSource = RustPaperTemplateSource()
    ) {
        self.document = document
        self.paperSource = paperSource
        self.resources = resources
        self.contactFilter = contactFilter
        self.telemetry = telemetry
        self.memory = memory
        notePages = document.pages
        memoryRelief = MemoryRelief(memory: memory, label: "Pages off screen") { [weak self] in
            await self?.relieveMemory(openWindowCount: UIApplication.shared.connectedScenes.count)
        }
    }

    var hasSaveFailed: Bool {
        for page in alive.values {
            if case .failed = page.session.saveState { return true }
        }
        return false
    }

    var loadError: (any Error)? {
        for page in alive.values {
            if case .failed(let error) = page.session.loadState { return error }
        }
        return nil
    }

    // MARK: - Undo

    var canUndo: Bool { lastEditedPage?.session.canUndo ?? false }
    var canRedo: Bool { lastEditedPage?.session.canRedo ?? false }

    func undo() {
        lastEditedPage?.session.undo()
    }

    func redo() {
        lastEditedPage?.session.redo()
    }

    private var lastEditedPage: EditorPage? {
        lastEditedID.flatMap { alive[$0] }
    }

    private func didEdit(_ id: String) {
        guard lastEditedID != id else { return }
        let previous = lastEditedID
        lastEditedID = id
        // It stayed alive only for undo.
        if let previous, !onScreen.contains(previous) {
            release(previous)
        }
    }

    // MARK: - Pages

    func retryLoading() {
        for page in alive.values {
            if case .failed = page.session.loadState {
                page.session.open()
            }
        }
    }

    /// The page, made and loaded if needed. Call `release` when it leaves the screen.
    func show(_ notePage: NotePage) -> EditorPage {
        onScreen.insert(notePage.id)
        if let page = alive[notePage.id] { return page }

        let session = EditorSession(document: document, page: notePage, resources: resources)
        let canvas = PageCanvasView(resources: resources)
        let page = EditorPage(session: session, canvas: canvas)
        page.touchView.handler = session
        page.touchView.contactFilter = contactFilter
        // A resting hand would erase ink. T-020 can tell it from a pen and turns this on again.
        page.touchView.options.isHoldToEraseEnabled = false
        session.onEdit = { [weak self] in self?.didEdit(notePage.id) }
        if let telemetry {
            session.onFrame = { time, workMicros in
                telemetry.recordFrame(timestampSec: time, cpuMicros: workMicros)
            }
        }
        session.attach(to: canvas)
        session.open()
        // Only now: the call may come from inside a view update, which must not publish.
        page.changes = session.objectWillChange.sink { [weak self] _ in
            self?.sessionChanges += 1
        }
        alive[notePage.id] = page
        showPaper(onPage: notePage.id)
        return page
    }

    /// Saves a page that left the screen and lets go of it. One that cannot be saved is kept, and
    /// so is the last edited one, or scrolling away would end undo.
    func release(_ id: String) {
        onScreen.remove(id)
        guard let page = alive[id] else { return }
        Task {
            guard await page.session.flush(), !onScreen.contains(id), id != lastEditedID,
                  alive[id] === page
            else { return }
            page.session.close()
            alive[id] = nil
        }
    }

    /// The system needs memory, or it ends the app. The page that is alive only for undo goes,
    /// unless its ink cannot be saved.
    func relieveMemory(openWindowCount: Int) async {
        if let id = lastEditedID, !onScreen.contains(id), let page = alive[id],
           await page.session.flush(), id == lastEditedID, !onScreen.contains(id),
           alive[id] === page {
            page.session.close()
            alive[id] = nil
            lastEditedID = nil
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
        for page in alive.values {
            page.session.close()
        }
        alive = [:]
    }
}

// MARK: - Paper

extension EditorPages: TemplateSwitching {
    var canChangePaper: Bool { document is any PaperNoteDocument }

    var currentPaper: PaperTemplate {
        notePages.first { $0.id == currentPageID }?.paper ?? .blank
    }

    func applyTemplate(_ template: PaperTemplate, scope: PaperTemplateScope) async throws {
        guard let document = document as? any PaperNoteDocument, let id = currentPageID else {
            throw NoteLibraryError.notFound
        }
        notePages = try await document.setPaper(template, scope: scope, onPage: id)
        for id in alive.keys {
            showPaper(onPage: id)
        }
    }

    /// The page the user worked on last, while it is in view.
    private var currentPageID: String? {
        if let lastEditedID, onScreen.contains(lastEditedID) { return lastEditedID }
        return notePages.first { onScreen.contains($0.id) }?.id
    }

    private func showPaper(onPage id: String) {
        guard let notePage = notePages.first(where: { $0.id == id }), let paper = notePage.paper else {
            return
        }
        Task {
            guard let shapes = try? await paperSource.shapes(for: paper.fitted(to: notePage.size)),
                  notePages.first(where: { $0.id == id })?.paper == paper
            else { return }
            alive[id]?.canvas.setPaper(shapes)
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
