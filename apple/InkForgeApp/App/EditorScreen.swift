import Combine
import SwiftUI
import UIKit

/// One open note: a bar with the way back and the title, and the pages below it.
struct EditorScreen: View {
    private let title: String
    private let onClose: () -> Void

    @StateObject private var pages: EditorPages
    @Environment(\.scenePhase) private var scenePhase
    @State private var isLeaving = false
    @State private var isAskingToDiscard = false

    init(
        note: AppDocumentRouter.OpenedNote,
        resources: CanvasResources,
        onClose: @escaping () -> Void
    ) {
        title = note.title
        self.onClose = onClose
        _pages = StateObject(wrappedValue: EditorPages(document: note.document, resources: resources))
    }

    var body: some View {
        NavigationStack {
            PageScrollView(pages: pages, isEnabled: !isLeaving)
                .background(InkTheme.surfaceGrouped.ignoresSafeArea())
                .overlay {
                    if let error = pages.loadError {
                        loadFailure(error)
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
                }
                .alert("The Latest Changes Are Not Saved", isPresented: $isAskingToDiscard) {
                    Button("Keep Editing", role: .cancel) { isLeaving = false }
                    Button("Discard Changes", role: .destructive) { close() }
                } message: {
                    Text("Keep the note open to try again, for example after freeing some storage.")
                }
        }
        .onChange(of: scenePhase) { _, phase in
            if phase == .background {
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

/// The alive pages of one note: those on screen, and those that still have to be saved.
@MainActor
final class EditorPages: ObservableObject {
    let notePages: [NotePage]

    /// Counts the changes of the sessions, so that the screen follows them.
    @Published private var sessionChanges = 0

    private let document: any NoteDocument
    private let resources: CanvasResources
    /// Shared, so that once a pencil was seen, fingers draw on no page.
    private let contactFilter = PencilFirstFilter()
    private var alive: [String: EditorPage] = [:]
    private var onScreen: Set<String> = []

    init(document: any NoteDocument, resources: CanvasResources) {
        self.document = document
        self.resources = resources
        notePages = document.pages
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
        session.attach(to: canvas)
        session.open()
        // Only now: the call may come from inside a view update, which must not publish.
        page.changes = session.objectWillChange.sink { [weak self] _ in
            self?.sessionChanges += 1
        }
        alive[notePage.id] = page
        return page
    }

    /// Saves a page that left the screen and lets go of it. One that cannot be saved is kept.
    func release(_ id: String) {
        onScreen.remove(id)
        guard let page = alive[id] else { return }
        Task {
            guard await page.session.flush(), !onScreen.contains(id), alive[id] === page else {
                return
            }
            page.session.close()
            alive[id] = nil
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

/// Time from the system to finish some work after the app left the screen.
@MainActor
private final class ExtraRunningTime {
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
