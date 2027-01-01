import Foundation
import InkColdBridge
import UIKit
import XCTest
@testable import InkForgeApp

@MainActor
private final class MockAlternateIconApplicator: AlternateIconApplying {
    var supportsAlternateIcons: Bool = true
    var currentAlternateIconName: String?
    var rejectsChanges = false
    private(set) var appliedIconNames: [String?] = []

    func setAlternateIconName(_ name: String?) async throws {
        if rejectsChanges { throw CocoaError(.featureUnsupported) }
        appliedIconNames.append(name)
        currentAlternateIconName = name
    }
}

@MainActor
private final class MockDocumentRouter: WorkspaceDocumentRouter {
    private(set) var openedNoteIDs: [String] = []
    private(set) var voiceFolderIDs: [String?] = []
    private(set) var exportedNoteBatches: [[String]] = []
    private(set) var mergedNoteBatches: [[String]] = []

    func openDocument(note: WorkspaceNote) {
        openedNoteIDs.append(note.id)
    }

    func startVoiceRecording(inFolderID folderID: String?) {
        voiceFolderIDs.append(folderID)
    }

    func exportDocuments(notes: [WorkspaceNote]) {
        exportedNoteBatches.append(notes.map(\.id))
    }

    func mergeDocuments(notes: [WorkspaceNote]) {
        mergedNoteBatches.append(notes.map(\.id))
    }
}

@MainActor
final class WorkspaceQuickLookTests: XCTestCase {
    func testSettingsHasExactlyFiveCleanCategories() {
        let categories = WorkspaceSettingsCategory.allCases
        XCTAssertEqual(categories.count, 5)
        XCTAssertEqual(
            categories.map(\.title),
            [
                "Appearance & Icons",
                "Pen Case & Apple Pencil Pro",
                "Paper & Defaults",
                "Cloud & Sync",
                "Privacy & Vault"
            ]
        )

        let forbiddenTerms = ["promo", "upgrade", "debug", "developer", "diagnostics", "pro banner"]
        for category in categories {
            let lower = category.title.lowercased()
            for term in forbiddenTerms {
                XCTAssertFalse(lower.contains(term), "Unexpected bloat/debug term '\(term)' in '\(category.title)'")
            }
        }
    }

    func testCuratedAlternateIconsCountAndZeroRestartApplication() async {
        let alternates = AlternateAppIconOption.curatedAlternates
        XCTAssertGreaterThanOrEqual(alternates.count, 8)
        XCTAssertLessThanOrEqual(alternates.count, 10)
        XCTAssertEqual(alternates.count, 9)
        XCTAssertEqual(AlternateAppIconOption.allOptions.count, 10)
        XCTAssertNil(AlternateAppIconOption.defaultOption.alternateIconName)

        let mockIcons = MockAlternateIconApplicator()
        let viewModel = WorkspaceViewModel(preferencesClient: nil, iconApplicator: mockIcons)

        let chosen = alternates[2]
        await viewModel.selectAlternateAppIcon(chosen)

        XCTAssertEqual(mockIcons.appliedIconNames.count, 1)
        XCTAssertEqual(mockIcons.currentAlternateIconName, chosen.alternateIconName)
        XCTAssertEqual(viewModel.appearanceConfig.alternate_app_icon_name, chosen.alternateIconName)

        await viewModel.selectAlternateAppIcon(AlternateAppIconOption.defaultOption)
        XCTAssertEqual(mockIcons.appliedIconNames.count, 2)
        XCTAssertNil(mockIcons.currentAlternateIconName)
        XCTAssertNil(viewModel.appearanceConfig.alternate_app_icon_name)
    }

    func testEveryIconIsInTheApp() throws {
        let icons = try XCTUnwrap(Bundle.main.infoDictionary?["CFBundleIcons~ipad"] as? [String: Any]
            ?? Bundle.main.infoDictionary?["CFBundleIcons"] as? [String: Any])
        XCTAssertNotNil(icons["CFBundlePrimaryIcon"])
        let alternates = try XCTUnwrap(icons["CFBundleAlternateIcons"] as? [String: Any])
        for option in AlternateAppIconOption.allOptions {
            XCTAssertNotNil(UIImage(named: "\(option.alternateIconName ?? "AppIcon")Preview"), option.displayName)
            if let name = option.alternateIconName { XCTAssertNotNil(alternates[name], name) }
        }
    }

    func testFailedIconChangeKeepsTheAppliedIconAndShowsAnError() async {
        let applicator = MockAlternateIconApplicator()
        let old = AlternateAppIconOption.curatedAlternates[0]
        let new = AlternateAppIconOption.curatedAlternates[1]
        let model = WorkspaceViewModel(iconApplicator: applicator)

        await model.selectAlternateAppIcon(old)
        applicator.rejectsChanges = true
        await model.selectAlternateAppIcon(new)

        XCTAssertEqual(model.appearanceConfig.alternate_app_icon_name, old.alternateIconName)
        XCTAssertTrue(model.iconStatusMessage?.contains("Could not change the app icon") == true)
    }

    func testThemeTokensAccentOverrideIsolationAndHIGConstants() {
        let themes = InkAccentTheme.allCases
        XCTAssertEqual(themes.count, 6)
        XCTAssertEqual(InkAccentOverride.overriddenTokenCount, 5)

        // All 6 accent themes must have unique primary accent tokens.
        let uniquePrimaries = Set(themes.map { $0.override.primary })
        XCTAssertEqual(uniquePrimaries.count, 6)

        // Single-source neutral surfaces & HIG layout constants are invariant.
        XCTAssertEqual(InkTheme.surfaceCanvasChromeToken.light, InkRGBA(hex: 0xFFFFFF))
        XCTAssertEqual(InkTheme.surfaceCanvasChromeToken.dark, InkRGBA(hex: 0x0E0F10))
        XCTAssertEqual(InkTheme.HIG.minimumTapTarget, 44)
        XCTAssertEqual(InkTheme.HIG.gridCardMinWidth, 150)
        XCTAssertEqual(InkTheme.HIG.gridCardMaxWidth, 220)
        XCTAssertEqual(InkTheme.Radius.capsule, 999)
        XCTAssertEqual(InkTheme.Radius.noteCard, 14)
    }

    func testLockedFolderRecursiveDeleteProtection() {
        let root = WorkspaceFolder(id: "root", parentID: nil, name: "Root", orderKey: "0|h00000:")
        let child = WorkspaceFolder(id: "child", parentID: "root", name: "Child", orderKey: "0|h00000:")
        let lockedNote = WorkspaceNote(
            id: "locked-1",
            folderID: "child",
            title: "Secret Vault Note",
            orderKey: "0|h00000:",
            isLocked: true,
            createdAtMs: 1_000,
            updatedAtMs: 2_000
        )

        let viewModel = WorkspaceViewModel(
            preferencesClient: nil,
            folders: [root, child],
            notes: [lockedNote]
        )

        let deleted = viewModel.deleteFolder(id: "root")
        XCTAssertFalse(deleted)
        XCTAssertNotNil(viewModel.alertMessage)
        XCTAssertEqual(viewModel.activeFolders.count, 2)
        XCTAssertNil(viewModel.notes[0].trashedAtMs)
    }

    func testWorkspaceSortingLexoRankAndAllEightBatchActions() {
        let router = MockDocumentRouter()
        let folderA = WorkspaceFolder(id: "f-a", name: "Physics", orderKey: "0|h00000:")
        let note1 = WorkspaceNote(
            id: "n-1",
            folderID: nil,
            title: "Beta Notes",
            orderKey: "0|h00000:",
            pageCount: 2,
            createdAtMs: 1_000,
            updatedAtMs: 5_000,
            tags: ["physics"]
        )
        let note2 = WorkspaceNote(
            id: "n-2",
            folderID: nil,
            title: "Alpha Notes",
            orderKey: "0|i00000:",
            pageCount: 4,
            createdAtMs: 3_000,
            updatedAtMs: 4_000,
            tags: ["math"]
        )

        let viewModel = WorkspaceViewModel(
            preferencesClient: nil,
            folders: [folderA],
            notes: [note1, note2]
        )
        viewModel.documentRouter = router

        XCTAssertEqual(WorkspaceBatchAction.allCases.count, 8)
        XCTAssertEqual(WorkspaceSortOption.allCases.count, 4)

        // Title sort puts Alpha before Beta
        viewModel.sortOption = .titleAscending
        XCTAssertEqual(viewModel.visibleNotes.map(\.id), ["n-2", "n-1"])

        // LexoRank reorder switches to customOrder and orders n-2 before n-1
        viewModel.reorderNote(draggedID: "n-2", targetID: "n-1")
        XCTAssertEqual(viewModel.sortOption, .customOrder)
        XCTAssertEqual(viewModel.visibleNotes.map(\.id), ["n-2", "n-1"])

        // Select All + Export
        viewModel.enterSelectionMode()
        viewModel.performBatchAction(.selectAll)
        XCTAssertEqual(viewModel.selectedNoteIDs, ["n-1", "n-2"])
        viewModel.performBatchAction(.export)
        XCTAssertEqual(router.exportedNoteBatches.count, 1)
        XCTAssertFalse(viewModel.isSelectionMode)

        // Duplicate
        viewModel.enterSelectionMode(selecting: "n-1")
        viewModel.performBatchAction(.duplicate)
        XCTAssertEqual(viewModel.notes.count, 3)

        // Merge
        viewModel.enterSelectionMode()
        viewModel.selectedNoteIDs = ["n-1", "n-2"]
        viewModel.performBatchAction(.merge)
        XCTAssertEqual(router.mergedNoteBatches.count, 1)
        XCTAssertEqual(viewModel.notes.count, 4)

        // Move
        viewModel.enterSelectionMode(selecting: "n-1")
        viewModel.performBatchAction(.move)
        XCTAssertTrue(viewModel.isMoveSheetPresented)
        viewModel.moveSelectedNotes(toFolderID: "f-a")
        XCTAssertEqual(viewModel.notes.first(where: { $0.id == "n-1" })?.folderID, "f-a")

        // Delete (soft-delete to Trash) & Recover from Trash
        viewModel.enterSelectionMode(selecting: "n-2")
        viewModel.performBatchAction(.delete)
        viewModel.selectedSection = .trash
        XCTAssertEqual(viewModel.visibleNotes.map(\.id), ["n-2"])
        viewModel.enterSelectionMode(selecting: "n-2")
        viewModel.performBatchAction(.recover)
        XCTAssertTrue(viewModel.visibleNotes.isEmpty)

        // Close
        viewModel.enterSelectionMode(selecting: "n-1")
        viewModel.performBatchAction(.close)
        XCTAssertFalse(viewModel.isSelectionMode)
        XCTAssertTrue(viewModel.selectedNoteIDs.isEmpty)
    }

    func testWorkspaceLexoRankStrictOrderingAcrossSplits() {
        XCTAssertEqual(WorkspaceLexoRank.between(nil, nil), "0|hzzzzz:")

        // Repeated head inserts preserve strict `<`
        var head = WorkspaceLexoRank.between(nil, nil)
        for _ in 0..<50 {
            let nextHead = WorkspaceLexoRank.between(nil, head)
            XCTAssertLessThan(nextHead, head)
            head = nextHead
        }

        // Repeated tail inserts preserve strict `<`
        var tail = WorkspaceLexoRank.between(nil, nil)
        for _ in 0..<50 {
            let nextTail = WorkspaceLexoRank.between(tail, nil)
            XCTAssertLessThan(tail, nextTail)
            tail = nextTail
        }

        // Adjacent middle splits exercise fractional suffix after `:` with fixed-6 prefix
        var left = "0|000008:"
        let right = "0|000009:"
        for _ in 0..<50 {
            let mid = WorkspaceLexoRank.between(left, right)
            XCTAssertTrue(left < mid && mid < right, "Expected \(left) < \(mid) < \(right)")
            left = mid
        }

        // Folder reorder excludes draggedID from siblings and moves folderB ahead of folderA
        let folderA = WorkspaceFolder(id: "f-a", name: "A", orderKey: "0|h00000:")
        let folderB = WorkspaceFolder(id: "f-b", name: "B", orderKey: "0|i00000:")
        let vm = WorkspaceViewModel(preferencesClient: nil, folders: [folderA, folderB], notes: [])
        vm.reorderFolder(draggedID: "f-b", targetID: "f-a")
        XCTAssertEqual(vm.activeFolders.map(\.id), ["f-b", "f-a"])
    }

    func testColdPathUniFFIUiPreferencesStoreRoundTripAndMinOnePenGuard() throws {
        let client = try UniFFIWorkspacePreferencesClient.openInMemory()
        let viewModel = WorkspaceViewModel(preferencesClient: client)

        // 1. Seeded appearance defaults hydrated cleanly from SQLite via UniFFI
        XCTAssertEqual(viewModel.appearanceConfig.schema_version, 1)

        // 2. Persist updated appearance & eye-care preferences and reload into a fresh ViewModel
        viewModel.appearanceConfig.color_scheme = "dark"
        viewModel.appearanceConfig.accent_theme_id = InkAccentTheme.forestGreen.rawValue
        viewModel.appearanceConfig.smart_dark_paper_enabled = true
        viewModel.appearanceConfig.paper_warmth = 0.65
        viewModel.appearanceConfig.export_with_original_light_paper = true
        viewModel.persistAppearanceConfig()

        let reloaded = WorkspaceViewModel(preferencesClient: client)
        XCTAssertEqual(reloaded.appearanceConfig.color_scheme, "dark")
        XCTAssertEqual(reloaded.appearanceConfig.accent_theme_id, InkAccentTheme.forestGreen.rawValue)
        XCTAssertTrue(reloaded.appearanceConfig.smart_dark_paper_enabled)
        XCTAssertEqual(reloaded.appearanceConfig.paper_warmth, 0.65, accuracy: 0.001)
        XCTAssertTrue(reloaded.appearanceConfig.export_with_original_light_paper)

        // 3. Minimum-1-writing-pen guard rejects saving a pen case with zero writing pens
        let invalidPenCase = CustomPenCasePayload(
            active_slot_id: "only-eraser",
            slots: [PenSlotPayload(slot_id: "only-eraser", tool_kind: "eraser", display_name: "Eraser")]
        )
        let invalidJSON = String(decoding: try JSONEncoder().encode(invalidPenCase), as: UTF8.self)
        XCTAssertThrowsError(try client.setUiPreferenceJson(
            key: InkPreferenceKey.penCase,
            schemaVersion: invalidPenCase.schema_version,
            payloadJson: invalidJSON
        )) { error in
            guard case ColdCoreError.InvalidArgument = error else {
                XCTFail("Expected ColdCoreError.InvalidArgument when saving 0 writing pens, got \(error)")
                return
            }
        }

        // 4. Palette JSON import/export round-trip through live UniFFI store
        let customPaletteJson = """
        {
          "palette_id": "swift-test-palette",
          "name": "Swift Test Palette",
          "is_builtin": false,
          "swatches_rgba_packed": [4278190080, 4294901760]
        }
        """
        let importedID = try client.importPaletteJson(rawJson: customPaletteJson)
        XCTAssertEqual(importedID, "swift-test-palette")
        let exportedJson = try client.exportPaletteJson(paletteId: "swift-test-palette")
        XCTAssertTrue(exportedJson.contains("Swift Test Palette"))
    }
}
