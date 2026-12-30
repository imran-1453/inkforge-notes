import Foundation
import XCTest
@testable import InkForgeApp

@MainActor
final class WorkspacePersistenceTests: XCTestCase {
    // MARK: - Loading

    func testStartsEmptyAndShowsLoadingUntilTheContentsArrive() async {
        let library = InMemoryNoteLibrary(contents: seed())
        await library.hold(.contents)
        let viewModel = WorkspaceViewModel(library: library)

        XCTAssertEqual(viewModel.loadState, .loading)
        XCTAssertTrue(viewModel.notes.isEmpty)
        XCTAssertTrue(viewModel.folders.isEmpty)

        await waitFor(.contents, in: library)
        await library.release()
        await viewModel.waitForLibrary()

        XCTAssertEqual(viewModel.loadState, .loaded)
        XCTAssertEqual(viewModel.notes.map(\.id), ["n-1", "n-2"])
        XCTAssertEqual(viewModel.folders.map(\.id), ["f-1"])
    }

    func testFailedLoadCanBeRetried() async {
        let library = InMemoryNoteLibrary(contents: seed())
        await library.fail(.contents)
        let viewModel = await loadedViewModel(library)

        XCTAssertEqual(viewModel.loadState, .failed("The disk is full."))

        await library.stopFailing()
        viewModel.reload()
        await viewModel.waitForLibrary()

        XCTAssertEqual(viewModel.loadState, .loaded)
        XCTAssertEqual(viewModel.notes.count, 2)
    }

    func testReloadPicksUpWhatTheEditorStored() async throws {
        let library = InMemoryNoteLibrary(contents: seed())
        let viewModel = await loadedViewModel(library)

        let document = try await library.openNote(id: "n-1")
        let page = try XCTUnwrap(document.pages.first)
        try await document.save([], onPage: page.id)
        viewModel.reload()
        await viewModel.waitForLibrary()

        XCTAssertGreaterThan(viewModel.notes.first { $0.id == "n-1" }?.updatedAtMs ?? 0, 2_000)
    }

    // MARK: - Persistence

    func testASecondViewModelShowsTheSameWorkspace() async throws {
        let library = InMemoryNoteLibrary()
        let first = await loadedViewModel(library)

        first.createFolder(name: "Physics")
        await first.waitForLibrary()
        let folder = try XCTUnwrap(first.folders.first)
        let inFolder = await first.createNote(title: "A", folderID: folder.id)
        let older = await first.createNote(title: "B")
        let newer = await first.createNote(title: "C")
        let a = try XCTUnwrap(inFolder)
        let b = try XCTUnwrap(older)
        let c = try XCTUnwrap(newer)

        first.toggleFavorite(noteID: b.id)
        first.renameNote(noteID: b.id, title: "B2")
        first.reorderNote(draggedID: c.id, targetID: b.id)
        first.enterSelectionMode(selecting: a.id)
        first.performBatchAction(.delete)
        await first.waitForLibrary()
        XCTAssertNil(first.alertMessage)

        let second = await loadedViewModel(library)
        second.sortOption = .customOrder

        XCTAssertEqual(second.folders.map(\.name), ["Physics"])
        XCTAssertEqual(second.visibleNotes.map(\.title), ["C", "B2"])
        second.selectedSection = .favorites
        XCTAssertEqual(second.visibleNotes.map(\.id), [b.id])
        second.selectedSection = .trash
        XCTAssertEqual(second.visibleNotes.map(\.id), [a.id])
    }

    func testMoveAndFolderTrashAreStored() async throws {
        let library = InMemoryNoteLibrary(contents: seed())
        let first = await loadedViewModel(library)

        first.enterSelectionMode(selecting: "n-2")
        first.moveSelectedNotes(toFolderID: "f-1")
        XCTAssertTrue(first.deleteFolder(id: "f-1"))
        await first.waitForLibrary()

        let second = await loadedViewModel(library)
        XCTAssertTrue(second.activeFolders.isEmpty)
        XCTAssertEqual(second.trashedFolders.map(\.id), ["f-1"])
        XCTAssertEqual(second.notes.filter { $0.trashedAtMs != nil }.map(\.id), ["n-2"])

        second.restoreFolder(id: "f-1")
        await second.waitForLibrary()

        let third = await loadedViewModel(library)
        XCTAssertEqual(third.activeFolders.map(\.id), ["f-1"])
        XCTAssertTrue(third.trashedFolders.isEmpty)
        XCTAssertEqual(third.notes.first { $0.id == "n-2" }?.folderID, "f-1")
        XCTAssertNil(third.notes.first { $0.id == "n-2" }?.trashedAtMs)
    }

    func testTrashGroupsADeletedFolderTreeUntilItIsRestored() {
        let root = WorkspaceFolder(id: "root", name: "Root", orderKey: "0|h00000:")
        let child = WorkspaceFolder(id: "child", parentID: root.id, name: "Child", orderKey: "0|h00000:")
        let nestedNote = note("nested", folderID: child.id)
        let model = WorkspaceViewModel(folders: [root, child], notes: [nestedNote])

        XCTAssertTrue(model.deleteFolder(id: child.id))
        XCTAssertEqual(model.trashedFolders.map(\.id), [child.id])
        XCTAssertTrue(model.deleteFolder(id: root.id))
        XCTAssertEqual(model.trashedFolders.map(\.id), [root.id])

        // As a second window does that still shows the child in its Trash.
        model.restoreFolder(id: child.id)
        XCTAssertEqual(model.rootFolders.map(\.id), [child.id])
        XCTAssertEqual(model.trashedFolders.map(\.id), [root.id])
        XCTAssertNil(model.notes.first?.trashedAtMs)
    }

    func testRestoringAFolderBringsBackItsTree() {
        let root = WorkspaceFolder(id: "root", name: "Root", orderKey: "0|h00000:")
        let child = WorkspaceFolder(id: "child", parentID: root.id, name: "Child", orderKey: "0|h00000:")
        let model = WorkspaceViewModel(folders: [root, child], notes: [note("nested", folderID: child.id)])
        XCTAssertTrue(model.deleteFolder(id: root.id))

        model.restoreFolder(id: root.id)
        XCTAssertTrue(model.trashedFolders.isEmpty)
        XCTAssertEqual(model.childFolders(of: root.id).map(\.id), [child.id])
        XCTAssertEqual(model.notes.first?.folderID, child.id)
        XCTAssertNil(model.notes.first?.trashedAtMs)
    }

    func testFolderOrderIsStored() async {
        let library = InMemoryNoteLibrary(contents: WorkspaceContents(folders: [
            WorkspaceFolder(id: "f-a", name: "A", orderKey: "0|h00000:"),
            WorkspaceFolder(id: "f-b", name: "B", orderKey: "0|i00000:")
        ]))
        let first = await loadedViewModel(library)

        first.reorderFolder(draggedID: "f-b", targetID: "f-a")
        await first.waitForLibrary()

        let second = await loadedViewModel(library)
        XCTAssertEqual(second.activeFolders.map(\.id), ["f-b", "f-a"])
    }

    func testRestoringANoteWhoseFolderIsStillTrashedMovesItToTheRoot() async {
        let library = InMemoryNoteLibrary(contents: WorkspaceContents(
            folders: [WorkspaceFolder(id: "f-1", name: "Old", orderKey: "0|h00000:", trashedAtMs: 5_000)],
            notes: [note("n-1", folderID: "f-1", trashedAtMs: 5_000)]
        ))
        let viewModel = await loadedViewModel(library)
        viewModel.selectedSection = .trash

        viewModel.enterSelectionMode(selecting: "n-1")
        viewModel.performBatchAction(.recover)

        XCTAssertNil(viewModel.notes.first?.folderID)
        XCTAssertNil(viewModel.notes.first?.trashedAtMs)
        await viewModel.waitForLibrary()
        let reloaded = await loadedViewModel(library)
        XCTAssertNil(reloaded.notes.first?.folderID)
        XCTAssertNil(reloaded.notes.first?.trashedAtMs)
        XCTAssertNotNil(reloaded.folders.first?.trashedAtMs)
    }

    func testANoteCreatedInFavoritesIsStoredAsFavorite() async {
        let library = InMemoryNoteLibrary()
        let viewModel = await loadedViewModel(library)
        viewModel.selectedSection = .favorites

        _ = await viewModel.createNote(title: "Starred")
        await viewModel.waitForLibrary()

        let reloaded = await loadedViewModel(library)
        XCTAssertEqual(reloaded.notes.map(\.isFavorite), [true])
    }

    // MARK: - Failures

    func testFailedNoteWritesAreTakenBack() async {
        let library = InMemoryNoteLibrary(contents: seed())
        let viewModel = await loadedViewModel(library)
        let before = viewModel.notes
        for call in [InMemoryNoteLibrary.Call.renameNote, .setFavorite, .moveNotes, .reorderNote, .trashNote] {
            await library.fail(call)
        }

        viewModel.renameNote(noteID: "n-1", title: "Changed")
        XCTAssertEqual(viewModel.notes.first?.title, "Changed")
        viewModel.toggleFavorite(noteID: "n-1")
        XCTAssertEqual(viewModel.notes.first?.isFavorite, true)
        viewModel.enterSelectionMode(selecting: "n-1")
        viewModel.moveSelectedNotes(toFolderID: "f-1")
        XCTAssertEqual(viewModel.notes.first?.folderID, "f-1")
        viewModel.reorderNote(draggedID: "n-2", targetID: "n-1")
        viewModel.enterSelectionMode(selecting: "n-2")
        viewModel.performBatchAction(.delete)
        await viewModel.waitForLibrary()

        XCTAssertEqual(viewModel.notes, before)
        XCTAssertNotNil(viewModel.alertMessage)
    }

    func testFailedFolderWritesAreTakenBack() async {
        let library = InMemoryNoteLibrary(contents: seed())
        let viewModel = await loadedViewModel(library)
        let folders = viewModel.folders
        await library.fail(.createFolder)
        await library.fail(.trashFolder)

        viewModel.createFolder(name: "New")
        XCTAssertTrue(viewModel.deleteFolder(id: "f-1"))
        XCTAssertTrue(viewModel.activeFolders.isEmpty)
        await viewModel.waitForLibrary()

        XCTAssertEqual(viewModel.folders, folders)
        XCTAssertNotNil(viewModel.alertMessage)
    }

    func testFailedNoteCreationAddsNothing() async {
        let library = InMemoryNoteLibrary()
        let viewModel = await loadedViewModel(library)
        await library.fail(.createNote)

        let created = await viewModel.createNote(title: "Lost")

        XCTAssertNil(created)
        XCTAssertTrue(viewModel.notes.isEmpty)
        XCTAssertFalse(viewModel.isCreatingNote)
        XCTAssertNotNil(viewModel.alertMessage)
    }

    func testAnOlderFailureKeepsNewerChanges() async {
        let library = InMemoryNoteLibrary(contents: seed())
        let viewModel = await loadedViewModel(library)
        await library.fail(.setFavorite)

        viewModel.toggleFavorite(noteID: "n-1")
        viewModel.renameNote(noteID: "n-1", title: "Kept")
        await viewModel.waitForLibrary()

        XCTAssertEqual(viewModel.notes.first?.isFavorite, false)
        XCTAssertEqual(viewModel.notes.first?.title, "Kept")
    }

    // MARK: - Timing

    func testALateLoadKeepsNewerChanges() async {
        let library = InMemoryNoteLibrary(contents: seed())
        let viewModel = await loadedViewModel(library)
        await library.hold(.setFavorite)

        viewModel.reload()
        viewModel.toggleFavorite(noteID: "n-1")
        // The favorite write starts only after the older load has been shown.
        await waitFor(.setFavorite, in: library)

        XCTAssertEqual(viewModel.notes.first?.isFavorite, true)
        await library.release()
        await viewModel.waitForLibrary()
        XCTAssertEqual(viewModel.notes.first?.isFavorite, true)
    }

    func testQuickRepeatedTogglesEndInTheLastState() async {
        let library = InMemoryNoteLibrary(contents: seed())
        let viewModel = await loadedViewModel(library)

        for _ in 0..<5 {
            viewModel.toggleFavorite(noteID: "n-1")
        }
        await viewModel.waitForLibrary()

        XCTAssertEqual(viewModel.notes.first?.isFavorite, true)
        let reloaded = await loadedViewModel(library)
        XCTAssertEqual(reloaded.notes.first?.isFavorite, true)
    }

    func testPressingCreateTwiceMakesOneNote() async {
        let library = InMemoryNoteLibrary()
        let viewModel = await loadedViewModel(library)
        await library.hold(.createNote)

        let first = Task { await viewModel.createNote(title: "Once") }
        await waitFor(.createNote, in: library)
        let second = await viewModel.createNote(title: "Twice")
        await library.release()
        let created = await first.value

        XCTAssertNil(second)
        XCTAssertEqual(created?.title, "Once")
        XCTAssertEqual(viewModel.notes.map(\.title), ["Once"])
    }

    func testPermanentDeleteWaitsForConfirmationAndUsesTheConfirmedIDs() async {
        let library = InMemoryNoteLibrary(contents: WorkspaceContents(notes: [
            note("one", trashedAtMs: 1), note("two", trashedAtMs: 2), note("active")
        ]))
        let model = await loadedViewModel(library)
        model.selectedSection = .trash
        model.enterSelectionMode(selecting: "one")
        model.performBatchAction(.delete)
        XCTAssertEqual(model.pendingDeletion, ["one"])
        model.pendingDeletion = nil // Cancel
        await model.waitForLibrary()
        XCTAssertEqual(model.notes.count, 3)
        let calls = await library.calls
        XCTAssertFalse(calls.contains(.deletePermanently))

        model.performBatchAction(.delete)
        model.toggleNoteSelection("two")
        model.confirmDeletion(model.pendingDeletion ?? [])
        await model.waitForLibrary()
        XCTAssertEqual(model.notes.map(\.id), ["two", "active"])
        let reopened = await loadedViewModel(library)
        XCTAssertEqual(reopened.notes, model.notes)
    }

    func testEmptyTrashIncludesSearchResultsAndHiddenTrashAndRollsBackOnFailure() async {
        let library = InMemoryNoteLibrary(contents: WorkspaceContents(notes: [
            note("one", trashedAtMs: 1), note("two", trashedAtMs: 2), note("active")
        ]))
        let model = await loadedViewModel(library)
        model.selectedSection = .trash
        model.searchText = "nothing matches"
        model.requestEmptyTrash()
        XCTAssertEqual(model.pendingDeletion, ["one", "two"])
        await library.fail(.deletePermanently)
        model.confirmDeletion(model.pendingDeletion ?? [])
        await model.waitForLibrary()
        XCTAssertEqual(model.notes.count, 3)
        XCTAssertTrue(model.alertMessage?.contains("The disk is full.") == true)

        await library.stopFailing()
        model.requestEmptyTrash()
        model.confirmDeletion(model.pendingDeletion ?? [])
        await model.waitForLibrary()
        XCTAssertEqual(model.notes.map(\.id), ["active"])
        XCTAssertFalse(model.hasTrashedNotes)
    }

    func testEmptyTrashRefusesTheBatchIfAnotherWindowIsEditingANote() async {
        let library = InMemoryNoteLibrary(contents: WorkspaceContents(notes: [
            note("one", trashedAtMs: 1), note("two", trashedAtMs: 2)
        ]))
        let model = await loadedViewModel(library)
        model.selectedSection = .trash
        model.requestEmptyTrash()
        model.isNoteOpen = { $0 == "two" }
        model.confirmDeletion(model.pendingDeletion ?? [])
        await model.waitForLibrary()
        XCTAssertEqual(model.notes.count, 2)
        XCTAssertNotNil(model.alertMessage)
        let calls = await library.calls
        XCTAssertFalse(calls.contains(.deletePermanently))
    }

    func testContextMenuRecoverActsOnOneNoteOnly() async {
        let library = InMemoryNoteLibrary(contents: WorkspaceContents(notes: [
            note("one", trashedAtMs: 1), note("two", trashedAtMs: 2)
        ]))
        let model = await loadedViewModel(library)
        model.selectedSection = .trash
        model.enterSelectionMode(selecting: "two")
        model.recoverNotes(["one"])
        await model.waitForLibrary()
        XCTAssertEqual(model.visibleNotes.map(\.id), ["two"])
    }

    // MARK: - Actions Without an Implementation

    func testActionsNothingImplementsAreNotOffered() async {
        let library = InMemoryNoteLibrary(contents: WorkspaceContents(notes: [note("n-1", trashedAtMs: 5_000)]))
        let viewModel = await loadedViewModel(library)

        XCTAssertEqual(viewModel.availableBatchActions, [.selectAll, .move, .recover, .delete, .close])
        XCTAssertFalse(viewModel.canRecordVoice)
        XCTAssertFalse(viewModel.canUseVault)
        XCTAssertFalse(viewModel.canAdjustPaperTone)
        XCTAssertEqual(
            viewModel.availableSettingsCategories,
            [.appearanceAndIcons, .penCaseAndPencil, .cloudAndSync, .privacyAndVault]
        )

        viewModel.selectedSection = .trash
        viewModel.enterSelectionMode(selecting: "n-1")
        XCTAssertTrue(viewModel.canDeletePermanently)
    }

    func testWithoutALibraryTheWorkspaceWorksAsBefore() async {
        let viewModel = WorkspaceViewModel()

        XCTAssertEqual(viewModel.loadState, .loaded)
        XCTAssertEqual(viewModel.notes.count, 3)
        XCTAssertEqual(viewModel.availableBatchActions, WorkspaceBatchAction.allCases)
        XCTAssertTrue(viewModel.canRecordVoice)
        XCTAssertEqual(viewModel.availableSettingsCategories, WorkspaceSettingsCategory.allCases)

        let created = await viewModel.createNote(title: "  ")

        XCTAssertEqual(created?.title, "Untitled Note")
        XCTAssertEqual(viewModel.notes.count, 4)
    }

    // MARK: - Helpers

    private func loadedViewModel(_ library: InMemoryNoteLibrary) async -> WorkspaceViewModel {
        let viewModel = WorkspaceViewModel(library: library)
        await viewModel.waitForLibrary()
        return viewModel
    }

    private func waitFor(_ call: InMemoryNoteLibrary.Call, in library: InMemoryNoteLibrary) async {
        for _ in 0..<1_000 {
            if await library.calls.contains(call) { return }
            try? await Task.sleep(for: .milliseconds(2))
        }
        XCTFail("The library never received \(call)")
    }

    private func seed() -> WorkspaceContents {
        WorkspaceContents(
            folders: [WorkspaceFolder(id: "f-1", name: "Physics", orderKey: "0|h00000:")],
            notes: [note("n-1", orderKey: "0|h00000:"), note("n-2", orderKey: "0|i00000:")]
        )
    }

    private func note(
        _ id: String,
        folderID: String? = nil,
        orderKey: String = "0|h00000:",
        trashedAtMs: Int64? = nil
    ) -> WorkspaceNote {
        WorkspaceNote(
            id: id,
            folderID: folderID,
            title: id,
            orderKey: orderKey,
            trashedAtMs: trashedAtMs,
            createdAtMs: 1_000,
            updatedAtMs: 2_000
        )
    }
}
