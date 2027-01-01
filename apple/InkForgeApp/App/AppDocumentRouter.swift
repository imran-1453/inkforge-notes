import Foundation
import Observation

/// The workspace of one window and the note it has open.
@MainActor
@Observable
final class AppDocumentRouter: WorkspaceDocumentRouter {
    struct OpenedNote {
        let id: String
        let title: String
        let isInVault: Bool
        let document: any NoteDocument
    }

    let workspace: WorkspaceViewModel
    private(set) var openedNote: OpenedNote?

    private let environment: AppEnvironment
    private let library: any NoteLibrary
    private let vault: VaultController
    @ObservationIgnored private var isOpening = false

    init(environment: AppEnvironment, services: AppServices) {
        self.environment = environment
        library = services.library
        vault = services.vault
        workspace = WorkspaceViewModel(
            library: services.library, appearance: services.appearance, tools: services.tools
        )
        workspace.vault = services.vault
        workspace.documentRouter = self
        workspace.isNoteOpen = { [weak environment] id in environment?.isNoteOpen(id) == true }
    }

    func openDocument(note: WorkspaceNote) {
        guard openedNote == nil, !isOpening else { return }
        guard environment.claimNote(note.id, for: self) else {
            workspace.alertMessage = "This note is already open in another window."
            return
        }
        isOpening = true
        Task {
            defer { isOpening = false }
            do {
                await environment.waitForPictureRead(note.id)
                var document = try await library.openNote(id: note.id)
                #if DEBUG && targetEnvironment(simulator)
                if ProcessInfo.processInfo.arguments.contains("-InkUITestThreePages") {
                    document = ViewportTestNote(id: note.id)
                }
                #endif
                guard !document.pages.isEmpty else { throw NoteLibraryError.damaged }
                if note.isLocked {
                    await vault.syncStatus()
                }
                openedNote = OpenedNote(
                    id: note.id, title: note.title, isInVault: note.isLocked, document: document
                )
            } catch NoteLibraryError.locked {
                environment.releaseNote(note.id)
                await vault.syncStatus()
                workspace.askToUnlock(for: note)
            } catch {
                environment.releaseNote(note.id)
                workspace.alertMessage = Self.openFailureMessage(for: error)
            }
        }
    }

    /// Call it after the editor has saved.
    func close() {
        guard let openedNote else { return }
        environment.releaseNote(openedNote.id)
        self.openedNote = nil
        // Page counts and dates changed while the editor was open.
        workspace.reload()
        environment.workspaceDidChange()
    }

    // The workspace offers none of these while their features are missing.
    func startVoiceRecording(inFolderID: String?) {}
    func exportDocuments(notes: [WorkspaceNote]) {}
    func mergeDocuments(notes: [WorkspaceNote]) {}

    static func openFailureMessage(for error: any Error) -> String {
        switch error as? NoteLibraryError {
        case .locked?:
            "This note is in the vault. Unlock the vault to open it."
        case .needsNewerApp?:
            "This note was saved by a newer version of the app. Update the app to open it. The note was not changed."
        case .damaged?:
            "This note is damaged and cannot be opened. The file was not changed."
        case .notFound?:
            "This note no longer exists."
        case .storage(let reason)?:
            "The note could not be opened. \(reason)"
        case nil:
            "The note could not be opened. \(error.localizedDescription)"
        }
    }
}

#if DEBUG && targetEnvironment(simulator)
/// Isolated from the user's library. The test needs three pages before page creation ships.
private actor ViewportTestNote: NoteDocument {
    let id: String
    let pages = (1...3).map { NotePage(id: String($0), size: CGSize(width: 360, height: 520)) }
    private var ink: [String: [StoredStroke]] = [:]

    init(id: String) { self.id = id }
    func strokes(onPage pageID: String) async throws -> [StoredStroke] { ink[pageID] ?? [] }
    func save(_ strokes: [StoredStroke], onPage pageID: String) async throws { ink[pageID] = strokes }
}
#endif
