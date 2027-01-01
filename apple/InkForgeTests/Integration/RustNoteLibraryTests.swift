import CoreGraphics
import InkCoreFFI
import SwiftUI
import XCTest
@testable import InkForgeApp

/// The real storage in a folder of its own: SQLite, `.lnote` packages and the Swift adapter.
final class RustNoteLibraryTests: XCTestCase {
    private var folder = URL.temporaryDirectory

    override func setUpWithError() throws {
        // A space, like in "Application Support".
        folder = .temporaryDirectory.appending(
            path: "Note Library \(UUID().uuidString)", directoryHint: .isDirectory
        )
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try FileManager.default.removeItem(at: folder)
    }

    // MARK: - Paper

    @MainActor
    func testWorkspacePaperDefaultsPersistAndReachQuickCreation() async throws {
        let library = try RustNoteLibrary(folder: folder)
        let presets = try await RustPaperTemplateSource().presets()
        XCTAssertEqual(presets.map(\.style), PaperTemplate.Style.allCases)

        let workspaceID = folder.lastPathComponent
        func makeModel() -> WorkspaceViewModel {
            let defaults = PaperDefaultsSettings(workspaceID: workspaceID, presets: presets)
            return WorkspaceViewModel(library: library, appearance: AppearanceSettings(paperDefaults: defaults))
        }

        let model = makeModel()
        defer { UserDefaults.standard.removeObject(forKey: "InkPaperDefaults.\(workspaceID)") }
        XCTAssertTrue(model.availableSettingsCategories.contains(.paperAndDefaults))
        model.defaultPaperSize = .a5
        model.defaultPaperTemplate = .collegeRule

        let reopened = makeModel()
        let preset = try XCTUnwrap(presets.first { $0.style == .collegeRule })
        var expected = preset
        expected.paperSize = .init(.a5)
        XCTAssertEqual(reopened.newNotePaper, expected)

        let created = await reopened.createNote(title: "Lecture")
        let note = try XCTUnwrap(created)
        let document = try await library.openNote(id: note.id)
        XCTAssertEqual(document.pages.first?.paper, expected)

        reopened.tools.penCase.setHoldToEraseEnabled(false)
        reopened.resetPaperPreferences()
        XCTAssertFalse(reopened.tools.penCase.eraserPreferences.hold_to_erase_enabled)
        XCTAssertEqual(makeModel().defaultPaperSize, .a4)
        XCTAssertEqual(makeModel().defaultPaperTemplate, .blank)
    }

    func testPaperIsKeptAndChanged() async throws {
        let library = try RustNoteLibrary(folder: folder)
        let presets = try await RustPaperTemplateSource().presets()
        let grid = try XCTUnwrap(presets.first { $0.style == .grid })
        let ruled = try XCTUnwrap(presets.first { $0.style == .ruled })
        let id = try await library.createNote(title: "Maths", folderID: nil, template: grid, inVault: false).id
        let opened = try await library.openNote(id: id)
        let note = try XCTUnwrap(opened as? any PaperNoteDocument)
        let page = try XCTUnwrap(note.pages.first)
        XCTAssertEqual(page.paper, grid)
        try await note.save([stroke(1, brush: .defaultPen)], onPage: page.id)

        let changed = try await note.setPaper(ruled, scope: .currentPage, onPage: page.id)
        XCTAssertEqual(changed.map(\.paper), [ruled])
        let undone = try await note.stepPaper(redo: false)
        XCTAssertEqual(undone.map(\.paper), [grid])
        let redone = try await note.stepPaper(redo: true)
        XCTAssertEqual(redone.map(\.paper), [ruled])
        _ = try await note.setPaper(grid, scope: .allPages, onPage: page.id)
        let allUndone = try await note.stepPaper(redo: false)
        XCTAssertEqual(allUndone.map(\.paper), [ruled])
        let reopened = try await RustNoteLibrary(folder: folder).openNote(id: id)
        XCTAssertEqual(reopened.pages.map(\.paper), [ruled])
        XCTAssertEqual(reopened.pages.map(\.size), [page.size])
        let ink = try await reopened.strokes(onPage: page.id)
        XCTAssertEqual(ink.count, 1)
    }

    // MARK: - Vault

    /// The vault can lock itself while a note is on screen. The newest ink is then still in memory
    /// and has to reach the disk once the vault is open again.
    func testVaultNoteGoesOnAfterLockAndUnlock() async throws {
        let library = try RustNoteLibrary(folder: folder)
        let vault = RustNoteVault(workspaceFolder: folder)
        let passphrase = Data("Sample1234".utf8)
        let before = try await vault.status()
        XCTAssertEqual(before, .notCreated)
        let recovery = try await vault.create(passphrase: passphrase, deviceKey: nil)
        XCTAssertEqual(recovery.count, 24)

        let created = try await library.createNote(title: "Diary", folderID: nil, template: .blank, inVault: true)
        XCTAssertTrue(created.isLocked)
        let note = try await library.openNote(id: created.id)
        let page = try XCTUnwrap(note.pages.first)
        try await note.save([stroke(1, brush: .defaultPen)], onPage: page.id)

        try await vault.lock()
        await assertThrows(.locked) { _ = try await library.openNote(id: created.id) }
        await assertThrows(.locked) { _ = try await note.strokes(onPage: page.id) }
        let ink = [stroke(1, brush: .defaultPen), stroke(2, brush: .defaultPen)]
        await assertThrows(.locked) { try await note.save(ink, onPage: page.id) }
        let hidden = try await library.contents().notes
        XCTAssertFalse(hidden.contains { $0.title == "Diary" })

        try await vault.unlock(method: .recovery, secret: recovery)
        try await note.save(ink, onPage: page.id)
        let saved = try await note.strokes(onPage: page.id)
        XCTAssertEqual(saved.map(\.id), ink.map(\.id))
        let shown = try await library.contents().notes
        XCTAssertEqual(shown.map(\.title), ["Diary"])
    }

    // MARK: - Ink

    func testInkIsUnchangedAfterReopening() async throws {
        let strokes = [
            stroke(1, brush: .defaultPen), stroke(2, brush: Self.unusualBrush),
            stroke(3, brush: .defaultPen)
        ]
        let noteID: String
        do {
            let library = try RustNoteLibrary(folder: folder)
            noteID = try await library.createNote(title: "Physics", folderID: nil).id
            let note = try await library.openNote(id: noteID)
            let page = try XCTUnwrap(note.pages.first)
            XCTAssertEqual(note.pages.count, 1)
            XCTAssertEqual(page.size.width, 595.276, accuracy: 0.01)
            XCTAssertEqual(page.size.height, 841.89, accuracy: 0.01)
            let empty = try await note.strokes(onPage: page.id)
            XCTAssertTrue(empty.isEmpty)
            try await note.save(strokes, onPage: page.id)
        }

        let library = try RustNoteLibrary(folder: folder)
        let listed = try await library.contents().notes
        XCTAssertEqual(listed.map(\.id), [noteID])
        XCTAssertEqual(listed.map(\.title), ["Physics"])
        XCTAssertEqual(listed.map(\.strokeCount), [3])
        let note = try await library.openNote(id: noteID)
        let page = try XCTUnwrap(note.pages.first)
        let reopened = try await note.strokes(onPage: page.id)
        XCTAssertEqual(reopened.map(contents), strokes.map(contents))

        // Saving again without the second stroke, as after an eraser.
        try await note.save([strokes[0], strokes[2]], onPage: page.id)
        let remaining = try await note.strokes(onPage: page.id)
        XCTAssertEqual(remaining.map(\.id), [strokes[0].id, strokes[2].id])
    }

    /// After "Discard Changes" the note must open with the ink that is on disk.
    func testInkOfAFailedSaveDoesNotComeBack() async throws {
        let library = try RustNoteLibrary(folder: folder)
        let noteID = try await library.createNote(title: "Full Disk", folderID: nil).id
        let note = try await library.openNote(id: noteID)
        let page = try XCTUnwrap(note.pages.first)
        let first = stroke(1, brush: .defaultPen)
        let second = stroke(2, brush: .defaultPen)
        try await note.save([first], onPage: page.id)

        // Reading still works, but no new file can be added.
        let chunks = folder.appending(path: "\(noteID).lnote/chunks").path(percentEncoded: false)
        try setPermissions(0o555, of: chunks)
        defer { try? setPermissions(0o755, of: chunks) }
        do {
            try await note.save([first, second], onPage: page.id)
            XCTFail("The save must fail")
        } catch {
            guard case .storage? = error as? NoteLibraryError else {
                return XCTFail("\(error)")
            }
        }
        let afterFailure = try await note.strokes(onPage: page.id)
        XCTAssertEqual(afterFailure.map(\.id), [first.id])
        let reopened = try await library.openNote(id: noteID)
        let afterReopening = try await reopened.strokes(onPage: page.id)
        XCTAssertEqual(afterReopening.map(\.id), [first.id])

        try setPermissions(0o755, of: chunks)
        try await reopened.save([first, second], onPage: page.id)
        let saved = try await reopened.strokes(onPage: page.id)
        XCTAssertEqual(saved.map(contents), [first, second].map(contents))
    }

    func testBrushBlobHasTheContractLayout() throws {
        let blob = Self.unusualBrush.blob
        XCTAssertEqual([UInt8](blob), [
            1, 5, 1, 2, 1, // version, kind, width source, nib rule, rotation mode
            0x00, 0x00, 0x40, 0x41, // base_width 12
            0x00, 0x00, 0x00, 0x3F, // min_width_mul 0.5
            0x00, 0x00, 0xC0, 0x3F, // max_width_mul 1.5
            0x00, 0x00, 0x80, 0x3E, // nib_angle_rad 0.25
            0x00, 0x00, 0x40, 0x3F, // nib_thin 0.75
            0x00, 0x00, 0x00, 0x3E, // streamline 0.125
            0x00, 0x00, 0xC0, 0x3E, // opacity 0.375
            0x44, 0x33, 0x22, 0x60, // rgba_packed
            0x00, 0x00, 0x20, 0x3E, // stamp_spacing 0.15625
            0x02, 0x00, 0x00, 0x00, // flags
            0x00, 0x00, 0x00, 0x00
        ])
        XCTAssertEqual(try XCTUnwrap(BrushConfigC(blob: blob)).blob, blob)
        XCTAssertNil(BrushConfigC(blob: blob.dropLast()))
        XCTAssertNil(BrushConfigC(blob: Data([2]) + blob.dropFirst()))
        XCTAssertNil(BrushConfigC(blob: blob.dropLast() + Data([1])))
    }

    // MARK: - Notes that must not be touched

    func testNoteOfANewerAppIsNotOpenedOrChanged() async throws {
        let library = try RustNoteLibrary(folder: folder)
        let noteID = try await library.createNote(title: "Future", folderID: nil).id
        let manifest = folder.appending(path: "\(noteID).lnote/manifest.lnm")
        var fields = try XCTUnwrap(
            JSONSerialization.jsonObject(with: Data(contentsOf: manifest)) as? [String: Any]
        )
        XCTAssertNotNil(fields["minReader"])
        fields["minReader"] = 99
        let newer = try JSONSerialization.data(withJSONObject: fields)
        try newer.write(to: manifest)

        await assertThrows(.needsNewerApp) { _ = try await library.openNote(id: noteID) }
        XCTAssertEqual(try Data(contentsOf: manifest), newer)
    }

    func testDamagedAndMissingNotesAreReported() async throws {
        let library = try RustNoteLibrary(folder: folder)
        let noteID = try await library.createNote(title: "Broken", folderID: nil).id
        let manifest = folder.appending(path: "\(noteID).lnote/manifest.lnm")
        try Data("not a manifest".utf8).write(to: manifest)

        await assertThrows(.damaged) { _ = try await library.openNote(id: noteID) }
        XCTAssertEqual(try Data(contentsOf: manifest), Data("not a manifest".utf8))
        await assertThrows(.notFound) { _ = try await library.openNote(id: "no-such-note") }
    }

    // MARK: - Workspace

    func testPermanentDeleteRequiresTrashAndRemovesThePackageAcrossReopens() async throws {
        let library = try RustNoteLibrary(folder: folder)
        let id = try await library.createNote(title: "Remove", folderID: nil).id
        let active = try await library.createNote(title: "Keep", folderID: nil).id
        let stale = try await library.openNote(id: id)
        let page = try XCTUnwrap(stale.pages.first)
        let path = folder.appending(path: "\(id).lnote").path(percentEncoded: false)
        try await library.trashNote(id: id)
        do {
            try await library.deletePermanently(ids: [id, active])
            XCTFail("A batch containing an active note must fail.")
        } catch NoteLibraryError.storage { }
        XCTAssertTrue(FileManager.default.fileExists(atPath: path))
        try await library.deletePermanently(ids: [id])
        do {
            try await stale.save([], onPage: page.id)
            XCTFail("A stale editor must not recreate a deleted note.")
        } catch NoteLibraryError.storage { }
        XCTAssertFalse(FileManager.default.fileExists(atPath: path))
        let reopened = try RustNoteLibrary(folder: folder)
        let contents = try await reopened.contents()
        XCTAssertEqual(contents.notes.map(\.id), [active])
        await assertThrows(.notFound) { _ = try await reopened.openNote(id: id) }
    }

    func testWorkspaceChangesSurviveReopening() async throws {
        do {
            let library = try RustNoteLibrary(folder: folder)
            let school = try await library.createFolder(name: "School", parentID: nil, colorHex: "#34C759")
            let maths = try await library.createFolder(name: "Maths", parentID: school.id, colorHex: "#FF9500")
            let first = try await library.createNote(title: "First", folderID: nil)
            let second = try await library.createNote(title: "Second", folderID: nil)
            let third = try await library.createNote(title: "Third", folderID: maths.id)
            try await library.renameNote(id: first.id, title: "Renamed")
            try await library.setFavorite(id: first.id, true)
            try await library.moveNotes(ids: [second.id], toFolder: school.id)
            _ = try await library.reorderNote(id: first.id, after: second.orderKey, before: nil)
            // Takes the notes in "Maths" along.
            try await library.trashFolder(id: maths.id)
            // Its folder is still in the trash, so it comes back at the top level.
            try await library.restoreNote(id: third.id)
        }

        let contents = try await RustNoteLibrary(folder: folder).contents()
        let folders = Dictionary(uniqueKeysWithValues: contents.folders.map { ($0.name, $0) })
        let notes = Dictionary(uniqueKeysWithValues: contents.notes.map { ($0.title, $0) })
        XCTAssertEqual(Set(folders.keys), ["School", "Maths"])
        XCTAssertEqual(Set(notes.keys), ["Renamed", "Second", "Third"])
        let school = try XCTUnwrap(folders["School"])
        XCTAssertEqual(school.colorHex, "#34C759")
        XCTAssertNil(school.trashedAtMs)
        XCTAssertEqual(folders["Maths"]?.parentID, school.id)
        XCTAssertNotNil(folders["Maths"]?.trashedAtMs)
        XCTAssertEqual(notes["Renamed"]?.isFavorite, true)
        XCTAssertEqual(notes["Second"]?.folderID, school.id)
        XCTAssertNil(try XCTUnwrap(notes["Third"]).folderID)
        XCTAssertNil(try XCTUnwrap(notes["Third"]).trashedAtMs)
    }

    func testRestoredFolderSurvivesReopening() async throws {
        let id: String
        do {
            let library = try RustNoteLibrary(folder: folder)
            let school = try await library.createFolder(name: "School", parentID: nil, colorHex: "#34C759")
            let maths = try await library.createFolder(name: "Maths", parentID: school.id, colorHex: "#FF9500")
            id = try await library.createNote(title: "Sums", folderID: maths.id).id
            try await library.trashFolder(id: school.id)
            try await library.restoreFolder(id: school.id)
        }

        let contents = try await RustNoteLibrary(folder: folder).contents()
        XCTAssertEqual(contents.folders.count, 2)
        XCTAssertTrue(contents.folders.allSatisfy { $0.trashedAtMs == nil })
        let note = try XCTUnwrap(contents.notes.first { $0.id == id })
        XCTAssertNil(note.trashedAtMs)
        XCTAssertEqual(note.folderID, contents.folders.first { $0.name == "Maths" }?.id)
    }

    // MARK: - Appearance

    @MainActor
    func testAppearanceIsSharedAndSurvivesReopening() async throws {
        let library = try RustNoteLibrary(folder: folder)
        let storage = try AppearanceStorage(folder: folder)
        let settings = AppearanceSettings(config: await storage.load(), storage: storage)
        let window = WorkspaceViewModel(library: library, appearance: settings)
        let otherWindow = WorkspaceViewModel(library: library, appearance: settings)
        XCTAssertNil(window.preferredColorScheme)

        window.appearanceConfig.smart_dark_paper_enabled = true
        window.appearanceConfig.paper_warmth = 0.673
        window.appearanceConfig.color_scheme = "light"
        XCTAssertTrue(otherWindow.appearanceConfig.smart_dark_paper_enabled)
        XCTAssertEqual(otherWindow.appearanceConfig.paper_warmth, 0.673)
        window.persistAppearanceConfig()
        window.appearanceConfig.color_scheme = "dark"
        window.persistAppearanceConfig()
        XCTAssertEqual(otherWindow.preferredColorScheme, .dark)
        otherWindow.appearanceConfig.accent_theme_id = InkAccentTheme.forestGreen.rawValue
        otherWindow.persistAppearanceConfig()
        await settings.waitForSaves()
        XCTAssertNil(window.alertMessage)

        let reopenedStorage = try AppearanceStorage(folder: folder)
        let reopened = await reopenedStorage.load()
        XCTAssertEqual(reopened.color_scheme, "dark")
        XCTAssertTrue(reopened.smart_dark_paper_enabled)
        XCTAssertEqual(reopened.paper_warmth, 0.673)
        XCTAssertEqual(reopened.accent_theme_id, InkAccentTheme.forestGreen.rawValue)
    }

    // MARK: - Helpers

    private func setPermissions(_ permissions: Int, of path: String) throws {
        try FileManager.default.setAttributes([.posixPermissions: permissions], ofItemAtPath: path)
    }

    private static let unusualBrush = BrushConfigC(
        brush_kind: 5, width_source: 1, nib_rule: 2, rotation_mode: 1, base_width: 12,
        min_width_mul: 0.5, max_width_mul: 1.5, nib_angle_rad: 0.25, nib_thin: 0.75,
        streamline: 0.125, opacity: 0.375, rgba_packed: 0x6022_3344, stamp_spacing: 0.156_25,
        flags: 2, reserved: 0
    )

    private func stroke(_ number: UInt64, brush: BrushConfigC) -> StoredStroke {
        StoredStroke(
            id: StrokeID(lo: number, hi: .max - number),
            layerID: 1,
            brush: brush,
            points: (0..<40).map { index in
                // Pens do not store the force: it is already part of the width.
                StrokePoint(
                    x: 20 + Float(index) * 2, y: 50 * Float(number), width: 2.5, force: 0,
                    tilt_packed: 0, dt_micros: UInt32(index) * 4_167
                )
            },
            createdAtMs: 1_700_000_000_000 + Int64(number),
            shapeFlags: 0
        )
    }

    /// Everything that is stored of a stroke.
    private func contents(_ stroke: StoredStroke) -> [String] {
        [
            "\(stroke.id.lo) \(stroke.id.hi) \(stroke.layerID) \(stroke.createdAtMs) \(stroke.shapeFlags)",
            stroke.brush.blob.base64EncodedString()
        ] + stroke.points.map {
            String(
                format: "%.2f %.2f %.2f %.2f %u %u",
                $0.x, $0.y, $0.width, $0.force, $0.tilt_packed, $0.dt_micros
            )
        }
    }

    private func assertThrows(
        _ expected: NoteLibraryError, line: UInt = #line, _ body: () async throws -> Void
    ) async {
        do {
            try await body()
            XCTFail("nothing was thrown", line: line)
        } catch {
            XCTAssertEqual(error as? NoteLibraryError, expected, line: line)
        }
    }
}
