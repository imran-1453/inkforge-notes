import XCTest
@testable import InkForgeApp

@MainActor
final class NoteGridCreationTests: XCTestCase {
    func testVaultCreationRequiresAnUnlockedVaultAndTemplateSupport() {
        let unavailableStatuses: [NoteVaultStatus?] = [nil, .notCreated, .locked]
        for status in unavailableStatuses {
            XCTAssertFalse(NoteGridView.allowsEmptyStateCreation(
                in: .vault, vaultStatus: status, canChooseTemplate: true
            ))
        }
        XCTAssertFalse(NoteGridView.allowsEmptyStateCreation(
            in: .vault, vaultStatus: .unlocked, canChooseTemplate: false
        ))
        XCTAssertTrue(NoteGridView.allowsEmptyStateCreation(
            in: .vault, vaultStatus: .unlocked, canChooseTemplate: true
        ))
    }

    func testTrashHidesCreationAndRegularSectionsAllowIt() {
        XCTAssertFalse(NoteGridView.allowsEmptyStateCreation(
            in: .trash, vaultStatus: .unlocked, canChooseTemplate: true
        ))
        let regularSections: [WorkspaceNavigationSection] = [.allNotes, .favorites, .folder("folder"), .tag("tag")]
        for section in regularSections {
            XCTAssertTrue(NoteGridView.allowsEmptyStateCreation(
                in: section, vaultStatus: nil, canChooseTemplate: false
            ))
        }
    }
}
