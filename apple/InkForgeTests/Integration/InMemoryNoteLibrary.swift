import CoreGraphics
import Foundation
@testable import InkForgeApp

/// The `NoteLibrary` of the tests: the rules of the storage (docs/CONTRACTS.md section 4.3) without a disk.
///
/// `fail(_:with:)` makes a kind of call throw and `hold(_:)` keeps it waiting until `release()`.
/// A call that fails changes nothing.
actor InMemoryNoteLibrary: NoteLibrary {
    enum Call: Hashable, Sendable {
        case contents, openNote
        case createNote, renameNote, moveNotes, reorderNote, setFavorite, trashNote, restoreNote, deletePermanently
        case createFolder, reorderFolder, trashFolder, restoreFolder
        case strokes, save
    }

    /// A4 in page points.
    static let pageSize = CGSize(width: 595.276, height: 841.89)

    private var folders: [WorkspaceFolder]
    private var notes: [WorkspaceNote]
    /// Note ID, then page ID.
    private var pageStrokes: [String: [String: [StoredStroke]]] = [:]
    private var failures: [Call: NoteLibraryError] = [:]
    private var openFailures: [String: NoteLibraryError] = [:]
    private var held: Set<Call> = []
    private var waiting: [CheckedContinuation<Void, Never>] = []

    /// Every call that arrived, failed ones included.
    private(set) var calls: [Call] = []

    init(contents: WorkspaceContents = WorkspaceContents()) {
        folders = contents.folders
        notes = contents.notes
    }

    // MARK: - Test Controls

    func fail(_ call: Call, with error: NoteLibraryError = .storage("The disk is full.")) {
        failures[call] = error
    }

    /// Makes one note fail to open, for example with `.needsNewerApp`.
    func failToOpen(noteID: String, with error: NoteLibraryError) {
        openFailures[noteID] = error
    }

    func stopFailing() {
        failures.removeAll()
        openFailures.removeAll()
    }

    func hold(_ call: Call) {
        held.insert(call)
    }

    func release() {
        held.removeAll()
        let resumed = waiting
        waiting.removeAll()
        for continuation in resumed {
            continuation.resume()
        }
    }

    // MARK: - NoteLibrary

    func contents() async throws -> WorkspaceContents {
        try await begin(.contents)
        return WorkspaceContents(folders: folders, notes: notes)
    }

    func createNote(title: String, folderID: String?) async throws -> WorkspaceNote {
        try await begin(.createNote)
        try requireName(title)
        if let folderID {
            _ = try folderIndex(folderID)
        }
        let now = Self.nowMs()
        let lastKey = notes.filter { $0.folderID == folderID && $0.trashedAtMs == nil }.map(\.orderKey).max()
        let note = WorkspaceNote(
            id: UUID().uuidString,
            folderID: folderID,
            title: title,
            orderKey: WorkspaceLexoRank.between(lastKey, nil),
            createdAtMs: now,
            updatedAtMs: now
        )
        notes.append(note)
        return note
    }

    func renameNote(id: String, title: String) async throws {
        try await begin(.renameNote)
        try requireName(title)
        try updateNote(id) { $0.title = title }
    }

    func moveNotes(ids: [String], toFolder folderID: String?) async throws {
        try await begin(.moveNotes)
        if let folderID {
            _ = try folderIndex(folderID)
        }
        let now = Self.nowMs()
        for index in notes.indices where ids.contains(notes[index].id) {
            notes[index].folderID = folderID
            notes[index].updatedAtMs = now
        }
    }

    func reorderNote(id: String, after previousKey: String?, before nextKey: String?) async throws -> String {
        try await begin(.reorderNote)
        let key = try rank(after: previousKey, before: nextKey)
        try updateNote(id) { $0.orderKey = key }
        return key
    }

    func setFavorite(id: String, _ isFavorite: Bool) async throws {
        try await begin(.setFavorite)
        try updateNote(id) { $0.isFavorite = isFavorite }
    }

    func trashNote(id: String) async throws {
        try await begin(.trashNote)
        let now = Self.nowMs()
        try updateNote(id) { $0.trashedAtMs = now }
    }

    func deletePermanently(ids: [String]) async throws {
        try await begin(.deletePermanently)
        let selected = Set(ids)
        let eligible = notes.filter { selected.contains($0.id) && $0.trashedAtMs != nil && !$0.isLocked }
        guard eligible.count == ids.count else {
            throw NoteLibraryError.storage("Only notes in the Trash can be deleted.")
        }
        notes.removeAll { selected.contains($0.id) }
        for id in ids { pageStrokes[id] = nil }
    }

    func restoreNote(id: String) async throws {
        try await begin(.restoreNote)
        let trashedFolderIDs = Set(folders.filter { $0.trashedAtMs != nil }.map(\.id))
        try updateNote(id) { note in
            note.trashedAtMs = nil
            if let folderID = note.folderID, trashedFolderIDs.contains(folderID) {
                note.folderID = nil
            }
        }
    }

    func createFolder(name: String, parentID: String?, colorHex: String) async throws -> WorkspaceFolder {
        try await begin(.createFolder)
        try requireName(name)
        if let parentID {
            _ = try folderIndex(parentID)
        }
        let lastKey = folders.filter { $0.parentID == parentID && $0.trashedAtMs == nil }.map(\.orderKey).max()
        let folder = WorkspaceFolder(
            id: UUID().uuidString,
            parentID: parentID,
            name: name,
            orderKey: WorkspaceLexoRank.between(lastKey, nil),
            colorHex: colorHex
        )
        folders.append(folder)
        return folder
    }

    func reorderFolder(id: String, after previousKey: String?, before nextKey: String?) async throws -> String {
        try await begin(.reorderFolder)
        let key = try rank(after: previousKey, before: nextKey)
        let index = try folderIndex(id)
        folders[index].orderKey = key
        return key
    }

    func trashFolder(id: String) async throws {
        try await begin(.trashFolder)
        _ = try folderIndex(id)
        let subtree = subtreeIDs(of: id)
        let holdsLockedNote = notes.contains { note in
            guard note.isLocked, let folderID = note.folderID else { return false }
            return subtree.contains(folderID)
        }
        if holdsLockedNote {
            throw NoteLibraryError.storage("The folder contains locked notes.")
        }
        let now = Self.nowMs()
        for index in folders.indices where subtree.contains(folders[index].id) {
            folders[index].trashedAtMs = folders[index].trashedAtMs ?? now
        }
        for index in notes.indices {
            if let folderID = notes[index].folderID, subtree.contains(folderID) {
                notes[index].trashedAtMs = notes[index].trashedAtMs ?? now
            }
        }
    }

    func restoreFolder(id: String) async throws {
        try await begin(.restoreFolder)
        _ = try folderIndex(id)
        let subtree = subtreeIDs(of: id)
        for index in folders.indices where subtree.contains(folders[index].id) {
            folders[index].trashedAtMs = nil
        }
        let restored = try folderIndex(id)
        if let parentID = folders[restored].parentID,
           folders.contains(where: { $0.id == parentID && $0.trashedAtMs != nil }) {
            folders[restored].parentID = nil
        }
        for index in notes.indices {
            if let folderID = notes[index].folderID, subtree.contains(folderID) {
                notes[index].trashedAtMs = nil
            }
        }
    }

    func openNote(id: String) async throws -> any NoteDocument {
        try await begin(.openNote)
        if let error = openFailures[id] {
            throw error
        }
        _ = try noteIndex(id)
        return InMemoryNoteDocument(
            id: id,
            pages: [NotePage(id: "\(id)-page-1", size: Self.pageSize)],
            library: self
        )
    }

    // MARK: - Pages (used by `InMemoryNoteDocument`)

    func strokes(noteID: String, pageID: String) async throws -> [StoredStroke] {
        try await begin(.strokes)
        try requirePage(pageID, of: noteID)
        return pageStrokes[noteID]?[pageID] ?? []
    }

    func save(_ strokes: [StoredStroke], noteID: String, pageID: String) async throws {
        try await begin(.save)
        try requirePage(pageID, of: noteID)
        pageStrokes[noteID, default: [:]][pageID] = strokes
        let strokeCount = pageStrokes[noteID]?.values.reduce(0) { $0 + $1.count } ?? 0
        let now = Self.nowMs()
        try updateNote(noteID) { note in
            note.strokeCount = strokeCount
            note.updatedAtMs = now
        }
    }

    // MARK: - Helpers

    private func begin(_ call: Call) async throws {
        calls.append(call)
        if held.contains(call) {
            await withCheckedContinuation { waiting.append($0) }
        }
        if let error = failures[call] {
            throw error
        }
    }

    private func requireName(_ name: String) throws {
        if name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            throw NoteLibraryError.storage("The name is empty.")
        }
    }

    private func requirePage(_ pageID: String, of noteID: String) throws {
        _ = try noteIndex(noteID)
        if pageID != "\(noteID)-page-1" {
            throw NoteLibraryError.notFound
        }
    }

    private func noteIndex(_ id: String) throws -> Int {
        guard let index = notes.firstIndex(where: { $0.id == id }) else {
            throw NoteLibraryError.notFound
        }
        return index
    }

    private func folderIndex(_ id: String) throws -> Int {
        guard let index = folders.firstIndex(where: { $0.id == id }) else {
            throw NoteLibraryError.notFound
        }
        return index
    }

    private func updateNote(_ id: String, _ change: (inout WorkspaceNote) -> Void) throws {
        let index = try noteIndex(id)
        change(&notes[index])
        notes[index].updatedAtMs = Self.nowMs()
    }

    /// Like the Rust ranks, refuses neighbours that are not in order.
    private func rank(after previousKey: String?, before nextKey: String?) throws -> String {
        if let previousKey, let nextKey, previousKey >= nextKey {
            throw NoteLibraryError.storage("The new position is not valid.")
        }
        return WorkspaceLexoRank.between(previousKey, nextKey)
    }

    private func subtreeIDs(of rootID: String) -> Set<String> {
        var result: Set<String> = [rootID]
        var queue = [rootID]
        while let current = queue.popLast() {
            for folder in folders where folder.parentID == current && !result.contains(folder.id) {
                result.insert(folder.id)
                queue.append(folder.id)
            }
        }
        return result
    }

    private static func nowMs() -> Int64 {
        Int64(Date().timeIntervalSince1970 * 1000.0)
    }
}

struct InMemoryNoteDocument: NoteDocument {
    let id: String
    let pages: [NotePage]
    let library: InMemoryNoteLibrary

    func strokes(onPage pageID: String) async throws -> [StoredStroke] {
        try await library.strokes(noteID: id, pageID: pageID)
    }

    func save(_ strokes: [StoredStroke], onPage pageID: String) async throws {
        try await library.save(strokes, noteID: id, pageID: pageID)
    }
}
