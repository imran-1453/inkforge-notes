import CoreGraphics
import UIKit
import XCTest

@MainActor
final class AppFlowUITests: XCTestCase {
    private let storageFolder = "UITests-\(UUID().uuidString)"

    func testCreateDrawUndoCloseReopenKeepsInk() throws {
        let app = launchApp()

        let newNote = app.buttons["Create new note"].firstMatch
        XCTAssertTrue(newNote.waitForExistence(timeout: 30), "The workspace did not appear")
        attach(XCUIScreen.main.screenshot(), named: "01-workspace")

        let page = createNote(in: app)
        settle()
        let undo = app.buttons["editor.undo"]
        let redo = app.buttons["editor.redo"]
        for button in [undo, redo] {
            XCTAssertFalse(button.isEnabled, "There is nothing to undo or redo yet")
            XCTAssertGreaterThan(min(button.frame.width, button.frame.height), 43.5)
        }
        let blank = try pixels(of: page)

        drag(on: page, from: CGVector(dx: 0.2, dy: 0.2), to: CGVector(dx: 0.8, dy: 0.45))
        drag(on: page, from: CGVector(dx: 0.8, dy: 0.2), to: CGVector(dx: 0.2, dy: 0.45))
        settle()
        let drawn = try changedPixels(of: page, from: blank)
        attach(XCUIScreen.main.screenshot(), named: "02-drawing")
        let inkPixels = try XCTUnwrap(drawn.differingPixels(from: blank))
        XCTAssertGreaterThan(inkPixels, 300, "Drawing changed nothing on the page")

        undo.tap()
        undo.tap()
        try assertPage(page, looksLike: blank, within: inkPixels / 10, "Undo left ink on the page")
        attach(XCUIScreen.main.screenshot(), named: "03-undone")
        XCTAssertFalse(undo.isEnabled)
        redo.tap()
        redo.tap()
        try assertPage(page, looksLike: drawn, within: inkPixels / 10, "Redo did not bring back the ink")
        attach(XCUIScreen.main.screenshot(), named: "04-redone")
        XCTAssertFalse(redo.isEnabled)

        for _ in 0..<2 { app.typeKey("z", modifierFlags: .command) }
        try assertPage(page, looksLike: blank, within: inkPixels / 10, "Command-Z does not undo")
        for _ in 0..<2 { app.typeKey("z", modifierFlags: [.command, .shift]) }
        try assertPage(page, looksLike: drawn, within: inkPixels / 10, "Shift-Command-Z does not redo")

        // A finger or pencil that rests on the ink must not erase it.
        page.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.325)).press(forDuration: 1.5)
        settle()
        let held = try pixels(of: page)
        attach(XCUIScreen.main.screenshot(), named: "05-held-still")
        XCTAssertLessThanOrEqual(
            try XCTUnwrap(held.differingPixels(from: drawn)), inkPixels / 10, "Holding still erased ink"
        )

        app.buttons["editor.back"].tap()
        XCTAssertTrue(newNote.waitForExistence(timeout: 20), "The editor did not close")
        app.terminate()
        app.launch()

        let note = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "Untitled Note")).firstMatch
        XCTAssertTrue(note.waitForExistence(timeout: 30), "The note is not in the list any more")
        note.tap()
        XCTAssertTrue(page.waitForExistence(timeout: 20))

        try assertPage(page, looksLike: held, within: inkPixels / 10, "The reopened page is different")
        attach(XCUIScreen.main.screenshot(), named: "06-reopened")
    }

    func testViewportModesZoomReadingAndEyeCare() {
        let app = launchApp(with: ["-InkUITestThreePages"])
        XCTAssertTrue(app.buttons["Create new note"].firstMatch.waitForExistence(timeout: 30))
        _ = createNote(in: app)
        func element(_ id: String) -> XCUIElement {
            app.descendants(matching: .any)[id].firstMatch
        }
        func wait(_ message: String, _ condition: () -> Bool) {
            let deadline = Date().addingTimeInterval(20)
            repeat {
                if condition() { return }
                Thread.sleep(forTimeInterval: 0.2)
            } while Date() < deadline
            XCTFail(message)
        }
        func tap(_ id: String) {
            let item = element(id)
            wait("Cannot tap \(id)") { item.exists && item.isHittable }
            item.tap()
        }
        func choose(_ title: String) {
            tap("editor.view")
            let item = app.descendants(matching: .any).matching(NSPredicate(format: "label == %@", title)).firstMatch
            wait("Missing \(title)") { item.exists && item.isHittable }
            item.tap()
        }
        func capture(_ title: String, when condition: () -> Bool) {
            wait(title, condition)
            attach(XCUIScreen.main.screenshot(), named: title)
        }
        let second = element("editor.page.2")
        let third = element("editor.page.3")
        choose("Vertical Continuous")
        tap("editor.next")
        capture("viewport-vertical") {
            second.exists && second.isEnabled && element("editor.number").label == "Page 2 of 3"
        }
        choose("Horizontal Continuous")
        capture("viewport-horizontal") {
            second.exists && third.exists && third.frame.minX > second.frame.midX
        }
        choose("Single Page")
        capture("viewport-single") {
            second.exists && !third.exists && !element("editor.page.1").exists
        }
        choose("Lock Zoom")
        capture("viewport-locked") { element("editor.lock").label == "Unlock Zoom" }
        tap("editor.appearance")
        capture("viewport-appearance") {
            element("editor.smartPaper").exists && element("editor.warmth").exists
        }
        tap("editor.appearanceDone")
        choose("Reading Mode")
        capture("viewport-reading") {
            element("toolbar.exitReadingMode").exists && !element("editor.back").exists
                && !element("editor.lock").exists && !element("editor.undo").exists
        }
        app.swipeLeft()
        wait("A single finger did not turn the page in reading mode") { third.exists && !second.exists }
        tap("toolbar.exitReadingMode")
        wait("Editing controls did not return") { element("editor.back").exists && element("editor.lock").exists }
        choose("Vertical Continuous")
    }

    func testDarkAppearanceReachesTheEditorAndIsKept() throws {
        let app = launchApp()
        XCTAssertTrue(app.buttons["Create new note"].firstMatch.waitForExistence(timeout: 30))
        XCTAssertGreaterThan(try brightnessOfTheBackground(), 200)

        let settings = app.buttons["Open workspace settings"].firstMatch
        showSidebar(in: app, with: settings)
        settings.tap()
        let dark = app.buttons["Dark"].firstMatch
        if !dark.waitForExistence(timeout: 5) {
            app.staticTexts["Appearance & Icons"].firstMatch.tap()
            XCTAssertTrue(dark.waitForExistence(timeout: 5))
        }
        dark.tap()
        settle()
        attach(XCUIScreen.main.screenshot(), named: "07-settings-dark")

        app.terminate()
        app.launch()
        XCTAssertTrue(app.buttons["Create new note"].firstMatch.waitForExistence(timeout: 30))
        settle()
        XCTAssertLessThan(try brightnessOfTheBackground(), 80, "The workspace is light again")
        _ = createNote(in: app)
        settle()
        attach(XCUIScreen.main.screenshot(), named: "08-editor-dark")
        XCTAssertLessThan(try brightnessOfTheBackground(), 80, "The editor is light")
    }

    func testSmartPaperKeepsTheThreeInksAcrossReopening() throws {
        let app = launchApp()
        let newNote = app.buttons["Create new note"].firstMatch
        XCTAssertTrue(newNote.waitForExistence(timeout: 45))
        let page = createNote(in: app)
        let red = app.buttons["quickStrip.color.2"]
        let marker = app.buttons["penCase.slot.slot-highlighter-yellow"]
        XCTAssertTrue(red.waitForExistence(timeout: 30))
        XCTAssertTrue(page.wait(for: \.isEnabled, toEqual: true, timeout: 30))
        func draw(_ y: CGFloat) {
            drag(on: page, from: CGVector(dx: 0.2, dy: y), to: CGVector(dx: 0.72, dy: y + 0.02))
        }
        draw(0.18)
        XCTAssertTrue(app.buttons["editor.undo"].wait(for: \.isEnabled, toEqual: true, timeout: 30))
        red.tap()
        XCTAssertTrue(red.wait(for: \.isSelected, toEqual: true, timeout: 15))
        draw(0.28)
        marker.tap()
        XCTAssertTrue(marker.wait(for: \.isSelected, toEqual: true, timeout: 15))
        draw(0.38)

        for tone in ["light", "dark", "warm"] {
            if tone != "light" {
                app.buttons["editor.back"].tap()
                XCTAssertTrue(newNote.waitForExistence(timeout: 30))
                let settings = app.buttons["Open workspace settings"].firstMatch
                showSidebar(in: app, with: settings)
                settings.tap()
                let toggle = app.switches["settings.smartPaper"].firstMatch
                if !toggle.waitForExistence(timeout: 10) {
                    app.staticTexts["Appearance & Icons"].firstMatch.tap()
                    XCTAssertTrue(toggle.waitForExistence(timeout: 20))
                }
                let slider = app.sliders["settings.warmth"].firstMatch
                if !toggle.isHittable { app.buttons["Dark"].firstMatch.swipeUp() }
                XCTAssertTrue(toggle.wait(for: \.isHittable, toEqual: true, timeout: 20))
                // The row reports as a switch too, but only the switch inside it reacts.
                toggle.switches.firstMatch.tap()
                XCTAssertTrue(slider.waitForExistence(timeout: 20))
                XCTAssertTrue(slider.wait(for: \.isEnabled, toEqual: tone == "warm", timeout: 20))
                if tone == "warm" {
                    if !slider.isHittable { toggle.swipeUp() }
                    XCTAssertTrue(slider.wait(for: \.isHittable, toEqual: true, timeout: 20))
                    slider.adjust(toNormalizedSliderPosition: 1)
                }
                app.buttons["Done"].firstMatch.tap()
                XCTAssertTrue(toggle.waitForNonExistence(timeout: 20))
                if !newNote.isHittable { closeSidebar(in: app) }
                let note = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "Untitled Note")).firstMatch
                XCTAssertTrue(note.wait(for: \.isHittable, toEqual: true, timeout: 30))
                note.tap()
                XCTAssertTrue(page.waitForExistence(timeout: 30))
            }
            let deadline = Date().addingTimeInterval(40)
            var ready = false
            repeat {
                ready = try autoreleasepool {
                    try pixels(of: page).showsInks(dark: tone == "dark", warm: tone == "warm")
                }
            } while !ready && Date() < deadline
            attach(XCUIScreen.main.screenshot(), named: "paper-\(tone)")
            XCTAssertTrue(ready, "Missing paper or ink in \(tone)")
        }
    }

    func testPerformancePanelMeasuresTheDrawing() throws {
        let app = launchApp(with: ["-ShowPerformancePanel", "YES"])
        XCTAssertTrue(app.buttons["Create new note"].firstMatch.waitForExistence(timeout: 30))
        let page = createNote(in: app)
        XCTAssertTrue(app.staticTexts["phys_footprint"].waitForExistence(timeout: 10))
        let noFrameYet = app.staticTexts["0 FPS"]
        XCTAssertTrue(noFrameYet.exists)

        drag(on: page, from: CGVector(dx: 0.2, dy: 0.1), to: CGVector(dx: 0.8, dy: 0.2))
        XCTAssertTrue(noFrameYet.waitForNonExistence(timeout: 10), "The panel saw no frames")
        settle()
        attach(XCUIScreen.main.screenshot(), named: "09-performance-panel")
    }

    func testPaperIsChosenAndChanged() throws {
        let app = launchApp()
        XCTAssertTrue(app.buttons["Create new note"].firstMatch.waitForExistence(timeout: 30))
        app.buttons["Create new note"].firstMatch.tap()
        choose("Grid", for: "Template", in: app)
        settle()
        attach(XCUIScreen.main.screenshot(), named: "10-create-note")
        app.buttons["Create"].firstMatch.tap()
        let page = app.descendants(matching: .any)["editor.page.1"]
        XCTAssertTrue(page.waitForExistence(timeout: 20), "The editor did not open")
        drag(on: page, from: CGVector(dx: 0.2, dy: 0.2), to: CGVector(dx: 0.8, dy: 0.3))
        settle()
        let grid = try pixels(of: page)
        attach(XCUIScreen.main.screenshot(), named: "11-grid-paper")

        app.buttons["editor.paper"].tap()
        choose("Blank", for: "Template", in: app)
        app.buttons["Current Page"].firstMatch.tap()
        XCTAssertTrue(app.buttons["Current Page"].firstMatch.waitForNonExistence(timeout: 10))
        settle()
        attach(XCUIScreen.main.screenshot(), named: "12-blank-paper")
        let lines = try XCTUnwrap(pixels(of: page).differingPixels(from: grid, by: 12))
        XCTAssertGreaterThan(lines, 2_000, "The lines of the paper were not drawn")
        let blank = try pixels(of: page)
        app.buttons["editor.undo"].tap()
        try assertPage(page, looksLike: grid, within: 150, "Undo did not restore grid paper")
        app.buttons["editor.redo"].tap()
        try assertPage(page, looksLike: blank, within: 150, "Redo did not restore blank paper")
    }

    func testNewNoteStartsWithThePaperChosenInSettings() {
        let app = launchApp()
        let newNote = app.buttons["Create new note"].firstMatch
        XCTAssertTrue(newNote.waitForExistence(timeout: 30))
        let settings = app.buttons["Open workspace settings"].firstMatch
        showSidebar(in: app, with: settings)
        settings.tap()
        let paper = app.staticTexts["Paper & Defaults"].firstMatch
        XCTAssertTrue(paper.waitForExistence(timeout: 10))
        paper.tap()
        choose("A5", for: "Default Paper Size", in: app)
        choose("Grid", for: "Default Paper Template", in: app)
        app.buttons["Done"].firstMatch.tap()
        XCTAssertTrue(app.buttons["Default Paper Size"].firstMatch.waitForNonExistence(timeout: 10))

        if !newNote.isHittable { closeSidebar(in: app) }
        newNote.tap()
        let template = app.buttons["Template"].firstMatch
        let pageSize = app.buttons["Page size"].firstMatch
        XCTAssertTrue(template.waitForExistence(timeout: 10))
        XCTAssertEqual(template.value as? String, "Grid")
        XCTAssertEqual(pageSize.value as? String, "A5")
    }

    func testPenSettingsReachTheNoteToolbar() {
        let app = launchApp()
        let newNote = app.buttons["Create new note"].firstMatch
        XCTAssertTrue(newNote.waitForExistence(timeout: 30))
        let settings = app.buttons["Open workspace settings"].firstMatch
        showSidebar(in: app, with: settings)
        settings.tap()

        let penSettings = app.staticTexts["Pen Case & Apple Pencil Pro"].firstMatch
        XCTAssertTrue(penSettings.waitForExistence(timeout: 10))
        penSettings.tap()
        choose("Top Sticky", for: "Toolbar Style", in: app)
        let mode = app.buttons["Default Eraser Mode"].firstMatch
        if !mode.isHittable { app.swipeUp() }
        choose("Lasso", for: "Default Eraser Mode", in: app)
        settle()
        attach(XCUIScreen.main.screenshot(), named: "26-pen-case-and-pencil-settings")
        app.buttons["Done"].firstMatch.tap()
        XCTAssertTrue(mode.waitForNonExistence(timeout: 10))

        if !newNote.isHittable { closeSidebar(in: app) }
        _ = createNote(in: app)
        let stickyToolbar = app.descendants(matching: .any)["toolbar.sticky.container"]
        XCTAssertTrue(stickyToolbar.waitForExistence(timeout: 10))

        let eraser = app.buttons["penCase.slot.slot-eraser"]
        XCTAssertTrue(eraser.waitForExistence(timeout: 5))
        eraser.tap()
        let lasso = stickyToolbar.buttons.matching(
            NSPredicate(format: "label BEGINSWITH 'Lasso eraser mode'")
        ).firstMatch
        XCTAssertTrue(lasso.waitForExistence(timeout: 5))
        XCTAssertTrue(lasso.isSelected)
    }

    func testAppIconPickerShowsCuratedIcons() {
        let app = launchApp()
        XCTAssertTrue(app.buttons["Create new note"].firstMatch.waitForExistence(timeout: 30))
        let settings = app.buttons["Open workspace settings"].firstMatch
        showSidebar(in: app, with: settings)
        settings.tap()
        let dark = app.buttons["Dark"].firstMatch
        if !dark.waitForExistence(timeout: 5) {
            app.staticTexts["Appearance & Icons"].firstMatch.tap()
            XCTAssertTrue(dark.waitForExistence(timeout: 5))
        }

        let amber = app.buttons["app-icon-amber-ink"].firstMatch
        for _ in 0..<3 where !amber.isHittable { app.swipeUp() }
        XCTAssertTrue(amber.isHittable)
        attach(XCUIScreen.main.screenshot(), named: "24-app-icon-picker")
    }

    func testTrashRestoresAFolderAndItsNote() {
        let app = launchApp(with: ["-InkUITestNoAnimations"])
        let newNote = app.buttons["Create new note"].firstMatch
        XCTAssertTrue(newNote.waitForExistence(timeout: 30))

        let newFolder = app.buttons["New Folder"].firstMatch
        showSidebar(in: app, with: newFolder)
        newFolder.tap()
        let folderField = app.textFields["Folder name"].firstMatch
        XCTAssertTrue(folderField.waitForExistence(timeout: 10))
        folderField.tap()
        folderField.typeText("Fieldwork")
        app.alerts.buttons["Create"].tap()

        let folder = app.buttons["Fieldwork"].firstMatch
        XCTAssertTrue(folder.waitForExistence(timeout: 10))
        if !newNote.isHittable { closeSidebar(in: app) }
        newNote.tap()
        choose("Fieldwork", for: "Folder", in: app)
        app.buttons["Create"].firstMatch.tap()
        let editorBack = app.buttons["editor.back"]
        XCTAssertTrue(editorBack.waitForExistence(timeout: 20))
        editorBack.tap()
        XCTAssertTrue(newNote.waitForExistence(timeout: 20))

        XCTAssertTrue(folder.waitForExistence(timeout: 10))
        folder.press(forDuration: 1.1)
        let delete = app.buttons["Delete Folder"].firstMatch
        XCTAssertTrue(delete.waitForExistence(timeout: 5))
        for _ in 0..<3 where delete.exists {
            delete.tap()
            _ = delete.waitForNonExistence(timeout: 5)
        }

        let trash = app.buttons["Trash"].firstMatch
        showSidebar(in: app, with: trash)
        trash.tap()
        let restore = app.buttons["Restore Fieldwork"].firstMatch
        XCTAssertTrue(restore.waitForExistence(timeout: 10))
        if !restore.isHittable { closeSidebar(in: app) }
        let note = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "Untitled Note")).firstMatch
        XCTAssertTrue(note.waitForExistence(timeout: 10))
        attach(XCUIScreen.main.screenshot(), named: "25-trash-deleted-folder")

        restore.tap()
        XCTAssertTrue(restore.waitForNonExistence(timeout: 10))
        XCTAssertTrue(note.waitForNonExistence(timeout: 10))
        showSidebar(in: app, with: folder)
        folder.tap()
        XCTAssertTrue(note.waitForExistence(timeout: 10))
    }

    func testVaultHidesItsNoteWhenItIsLocked() throws {
        let app = launchApp()
        let newNote = app.buttons["Create new note"].firstMatch
        XCTAssertTrue(newNote.waitForExistence(timeout: 30))
        showSidebar(in: app, with: app.buttons["Vault"].firstMatch)
        app.buttons["Vault"].firstMatch.tap()
        closeSidebar(in: app)
        XCTAssertTrue(app.buttons["Set Up Vault"].firstMatch.waitForExistence(timeout: 10))
        app.buttons["Set Up Vault"].firstMatch.tap()
        for name in ["New passphrase", "Confirm passphrase"] {
            let field = app.secureTextFields[name]
            XCTAssertTrue(field.waitForExistence(timeout: 10))
            field.tap()
            field.typeText("Sample1234")
        }
        app.buttons["Create Vault"].firstMatch.tap()
        let recorded = app.switches.firstMatch
        XCTAssertTrue(app.staticTexts["Write down your recovery key"].waitForExistence(timeout: 30))
        attach(XCUIScreen.main.screenshot(), named: "13-recovery-key")
        // The switch itself is at the end of the row.
        recorded.coordinate(withNormalizedOffset: CGVector(dx: 0.95, dy: 0.5)).tap()
        app.buttons["Done"].firstMatch.tap()

        XCTAssertTrue(app.buttons["Lock Vault"].firstMatch.waitForExistence(timeout: 10))
        let page = createNote(in: app)
        drag(on: page, from: CGVector(dx: 0.2, dy: 0.2), to: CGVector(dx: 0.8, dy: 0.3))
        settle()
        XCUIDevice.shared.press(.home)
        Thread.sleep(forTimeInterval: 3)
        app.activate()
        let unlock = app.buttons["Unlock Vault"].firstMatch
        XCTAssertTrue(unlock.waitForExistence(timeout: 20), "The vault is still open after a trip home")
        XCTAssertFalse(page.exists, "The note is still on screen")
        attach(XCUIScreen.main.screenshot(), named: "14-vault-locked")
    }

    func testLaserLeavesTheReopenedPageBlank() throws {
        // Use a 5 s fade so slow CI simulators still capture the live trail before expiry.
        let app = launchApp(with: ["-InkUITestLongLaserFade"])
        XCTAssertTrue(app.buttons["Create new note"].firstMatch.waitForExistence(timeout: 30))
        let page = createNote(in: app)
        settle()
        app.buttons["penCase.add"].tap()
        let laser = app.buttons["addToolSheet.item.laser"]
        XCTAssertTrue(laser.waitForExistence(timeout: 10))
        if !laser.isHittable { app.scrollViews.containing(.button, identifier: "addToolSheet.item.laser").firstMatch.swipeUp() }
        laser.tap()
        XCTAssertTrue(laser.waitForNonExistence(timeout: 5))
        settle()
        let blank = try pixels(of: page)
        drag(on: page, from: CGVector(dx: 0.2, dy: 0.23), to: CGVector(dx: 0.78, dy: 0.4))
        let live = try pixels(of: page)
        XCTAssertGreaterThan(try XCTUnwrap(live.differingPixels(from: blank)), 100)
        attach(XCUIScreen.main.screenshot(), named: "laser-trail")
        XCTAssertFalse(app.buttons["editor.undo"].isEnabled)
        try assertPage(page, looksLike: blank, within: 100, "Laser did not fade")
        app.buttons["editor.back"].tap()
        let note = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "Untitled Note")).firstMatch
        XCTAssertTrue(note.waitForExistence(timeout: 20))
        note.tap()
        XCTAssertTrue(page.waitForExistence(timeout: 20))
        try assertPage(page, looksLike: blank, within: 100, "Laser persisted on the page")
    }

    func testLassoErasesOnLiftAndUndoRestoresInk() throws {
        // XCUICoordinate sends straight drags. Supply the third corner of the triangle.
        let app = launchApp(with: ["-InkUITestLassoCorner"])
        XCTAssertTrue(app.buttons["Create new note"].firstMatch.waitForExistence(timeout: 30))
        let page = createNote(in: app)
        let strip = app.buttons["toolbar.floating.quickExtensionToggle"]
        strip.tap()
        settle()
        let blank = try pixels(of: page)
        drag(on: page, from: CGVector(dx: 0.32, dy: 0.33), to: CGVector(dx: 0.64, dy: 0.33))
        settle()
        app.buttons["penCase.slot.slot-eraser"].tap()
        strip.tap()
        let lasso = app.buttons["quickStrip.eraserMode.lasso"]
        XCTAssertTrue(lasso.waitForExistence(timeout: 5))
        lasso.tap()
        XCTAssertTrue(lasso.isSelected)
        strip.tap()
        settle()
        let drawn = try changedPixels(of: page, from: blank)
        let drawnInk = try XCTUnwrap(drawn.differingPixels(from: blank))
        XCTAssertGreaterThan(drawnInk, 250)
        drag(on: page, from: CGVector(dx: 0.15, dy: 0.22), to: CGVector(dx: 0.85, dy: 0.22))
        settle()
        let erased = try changedPixels(of: page, from: drawn)
        XCTAssertGreaterThan(try XCTUnwrap(erased.differingPixels(from: drawn)), 250)
        XCTAssertLessThan(
            try XCTUnwrap(erased.differingPixels(from: blank)), drawnInk / 2,
            "Lasso must remove the stroke rather than add ink"
        )
        attach(XCUIScreen.main.screenshot(), named: "lasso-erased")
        app.buttons["editor.undo"].tap()
        try assertPage(page, looksLike: drawn, within: 100, "One undo must restore the stroke")
        attach(XCUIScreen.main.screenshot(), named: "lasso-restored")
    }

    func testEditorToolsDrawEraseAndPersistAcrossRestart() throws {
        let app = launchApp()
        let newNote = app.buttons["Create new note"].firstMatch
        XCTAssertTrue(newNote.waitForExistence(timeout: 30))
        let page = createNote(in: app)
        settle()

        // Tools not yet wired to the canvas are hidden in the pen case.
        XCTAssertFalse(app.buttons["penCase.slot.slot-lasso"].exists)

        let fountain = app.buttons["penCase.slot.slot-fountain-black"]
        let highlighter = app.buttons["penCase.slot.slot-highlighter-yellow"]
        let ballpoint = app.buttons["penCase.slot.slot-ballpoint-blue"]
        let eraser = app.buttons["penCase.slot.slot-eraser"]
        let undo = app.buttons["editor.undo"]
        XCTAssertTrue(fountain.waitForExistence(timeout: 10))
        XCTAssertTrue(fountain.isSelected)

        // Element screenshots include the floating strip over the page. Keep the controls
        // outside all three full-page pixel comparisons, including eraser and undo.
        let strip = app.buttons["toolbar.floating.quickExtensionToggle"]
        strip.tap()

        // (a) Draw with default pen, switch to highlighter, draw again and verify visible change + undo.
        drag(on: page, from: CGVector(dx: 0.2, dy: 0.18), to: CGVector(dx: 0.72, dy: 0.22))
        settle()
        XCTAssertFalse(app.buttons["quickStrip.thickness.0"].exists)
        let afterFountain = try pixels(of: page)

        highlighter.tap()
        XCTAssertTrue(highlighter.isSelected)
        drag(on: page, from: CGVector(dx: 0.2, dy: 0.34), to: CGVector(dx: 0.72, dy: 0.38))
        settle()
        let afterHighlighter = try pixels(of: page)
        XCTAssertTrue(undo.isEnabled, "Undo must become available after drawing")
        let highlightPixels = try XCTUnwrap(afterHighlighter.differingPixels(from: afterFountain, by: 30))
        XCTAssertGreaterThan(highlightPixels, 400, "Second pen stroke must change the page")
        attach(XCUIScreen.main.screenshot(), named: "15-tool-highlighter")

        // (c) Choose eraser, erase the highlighter stroke, then undo.
        eraser.tap()
        XCTAssertTrue(eraser.isSelected)
        strip.tap()
        XCTAssertTrue(app.buttons["quickStrip.eraserMode.stroke"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["quickStrip.eraserMode.lasso"].exists)
        strip.tap()
        drag(on: page, from: CGVector(dx: 0.45, dy: 0.28), to: CGVector(dx: 0.45, dy: 0.44))
        try assertPage(
            page, looksLike: afterFountain, within: max(highlightPixels / 8, 120),
            "Eraser did not remove the highlighter stroke"
        )
        attach(XCUIScreen.main.screenshot(), named: "16-tool-erased")
        undo.tap()
        try assertPage(
            page, looksLike: afterHighlighter, within: max(highlightPixels / 8, 120),
            "Undo did not restore the erased stroke"
        )

        strip.tap()
        // Exercise repeated changes to both the animated pen case and the contextual strip.
        for tool in [ballpoint, fountain, highlighter, eraser, ballpoint] {
            tool.tap()
            XCTAssertTrue(tool.isSelected)
        }

        // Change width and color, leave the note, then restart with the same storage folder.
        let widePreset = app.buttons["quickStrip.thickness.2"]
        let redColor = app.buttons["quickStrip.color.2"]
        XCTAssertTrue(widePreset.waitForExistence(timeout: 5))
        XCTAssertTrue(redColor.waitForExistence(timeout: 5))
        widePreset.tap()
        redColor.tap()
        XCTAssertTrue(widePreset.isSelected)
        XCTAssertTrue(redColor.isSelected)

        app.buttons["editor.back"].tap()
        XCTAssertTrue(newNote.waitForExistence(timeout: 20))
        app.terminate()
        app.launch()

        let note = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "Untitled Note")).firstMatch
        XCTAssertTrue(note.waitForExistence(timeout: 30))
        note.tap()
        XCTAssertTrue(page.waitForExistence(timeout: 20))
        XCTAssertTrue(ballpoint.waitForExistence(timeout: 10))
        XCTAssertTrue(ballpoint.isSelected, "Selected pen did not survive restart")
        XCTAssertTrue(widePreset.isSelected, "Selected thickness did not survive restart")
        XCTAssertTrue(redColor.isSelected, "Selected color did not survive restart")
    }

    func testToolSettingsPopoverAndColorPickerInDarkAndLandscape() throws {
        defer { XCUIDevice.shared.orientation = .portrait }
        XCUIDevice.shared.orientation = .portrait
        let app = launchApp()
        let newNote = app.buttons["Create new note"].firstMatch
        XCTAssertTrue(newNote.waitForExistence(timeout: 30))

        // Switch to dark mode so the first pair of popover screenshots is captured in dark mode.
        let settings = app.buttons["Open workspace settings"].firstMatch
        showSidebar(in: app, with: settings)
        settings.tap()
        let dark = app.buttons["Dark"].firstMatch
        if !dark.waitForExistence(timeout: 5) {
            app.staticTexts["Appearance & Icons"].firstMatch.tap()
            XCTAssertTrue(dark.waitForExistence(timeout: 5))
        }
        dark.tap()
        app.buttons["Done"].firstMatch.tap()
        XCTAssertTrue(dark.waitForNonExistence(timeout: 10))
        if !newNote.isHittable { closeSidebar(in: app) }

        _ = createNote(in: app)
        settle()

        let ballpoint = app.buttons["penCase.slot.slot-ballpoint-blue"]
        XCTAssertTrue(ballpoint.waitForExistence(timeout: 10))
        ballpoint.tap()
        XCTAssertTrue(ballpoint.isSelected)

        // Tap active tool again -> ToolSettingsPopoverView (dark mode).
        ballpoint.tap()
        let customColorButton = app.buttons["toolPopup.color.picker"]
        XCTAssertTrue(customColorButton.waitForExistence(timeout: 10), "Tool settings popover did not open")
        attach(XCUIScreen.main.screenshot(), named: "17-tool-settings-dark")

        // Color request -> ColorPickerSheet in dark mode.
        if !customColorButton.isHittable { app.otherElements["toolPopover.shell"].scrollViews.firstMatch.swipeUp() }
        customColorButton.tap()
        let addToPalette = app.buttons["Add to Palette"]
        XCTAssertTrue(addToPalette.waitForExistence(timeout: 10), "Color picker did not open")
        XCTAssertTrue(app.buttons["Eyedropper"].isHittable, "The color picker must offer the eyedropper")
        attach(XCUIScreen.main.screenshot(), named: "18-color-picker-dark")
        app.buttons["colorPicker.done"].tap()
        XCTAssertTrue(addToPalette.waitForNonExistence(timeout: 5))

        // Rotate to landscape and open settings + color picker again.
        XCUIDevice.shared.orientation = .landscapeLeft
        Thread.sleep(forTimeInterval: 1)

        ballpoint.tap()
        XCTAssertTrue(customColorButton.waitForExistence(timeout: 10), "Settings popover did not open in landscape")
        attach(XCUIScreen.main.screenshot(), named: "19-tool-settings-landscape")

        if !customColorButton.isHittable { app.otherElements["toolPopover.shell"].scrollViews.firstMatch.swipeUp() }
        customColorButton.tap()
        XCTAssertTrue(addToPalette.waitForExistence(timeout: 10), "Color picker did not open in landscape")
        app.buttons["Custom"].firstMatch.tap()
        attach(XCUIScreen.main.screenshot(), named: "20-color-picker-landscape")
        app.buttons["colorPicker.done"].tap()
        XCTAssertTrue(addToPalette.waitForNonExistence(timeout: 5))

        // Add-tool sheet hides unsupported tools.
        app.buttons["penCase.add"].tap()
        XCTAssertTrue(app.buttons["addToolSheet.item.pencil"].waitForExistence(timeout: 10))
        for hidden in ["maskingTape", "lasso", "ruler"] {
            XCTAssertFalse(app.buttons["addToolSheet.item.\(hidden)"].exists, "\(hidden) must be hidden")
        }
        app.buttons["addToolSheet.close"].tap()
    }

    func testRulerSnapsAndTwoFingerTapUndoesTheStroke() throws {
        defer { XCUIDevice.shared.orientation = .portrait }
        XCUIDevice.shared.orientation = .portrait
        let app = launchApp()
        XCTAssertTrue(app.buttons["Create new note"].firstMatch.waitForExistence(timeout: 30))
        let page = createNote(in: app)
        let rulerUnit = app.buttons["ruler.unitToggle"]
        let undo = app.buttons["editor.undo"]
        let redo = app.buttons["editor.redo"]
        settle()
        let blank = try pixels(of: page)

        toggleRuler(in: app)
        XCTAssertTrue(rulerUnit.waitForExistence(timeout: 5))
        let unit = rulerUnit.frame
        let edge = unit.midY - 36
        let start = CGPoint(x: unit.midX - 96, y: edge - 6)
        let end = CGPoint(x: unit.midX + 116, y: edge - 42)
        let origin = app.coordinate(withNormalizedOffset: .zero)
        func coordinate(_ point: CGPoint) -> XCUICoordinate {
            origin.withOffset(CGVector(dx: point.x - app.frame.minX, dy: point.y - app.frame.minY))
        }
        coordinate(start).press(forDuration: 0.05, thenDragTo: coordinate(end))
        settle()
        attach(XCUIScreen.main.screenshot(), named: "21-ruler-portrait")
        XCTAssertTrue(undo.isEnabled)
        toggleRuler(in: app)
        XCTAssertTrue(rulerUnit.waitForNonExistence(timeout: 5))

        // The drag ends well above the ruler. The ink must still run along its starting edge.
        let screenshot = try XCTUnwrap(XCUIScreen.main.screenshot().image.cgImage)
        let screen = try XCTUnwrap(Pixels(screenshot))
        for fraction in [0.2, 0.4, 0.6, 0.8] {
            let x = (start.x + (end.x - start.x) * fraction - app.frame.minX) / app.frame.width
            let darkest = (-4...4).map {
                screen.brightness(atX: x, y: (edge + CGFloat($0) - app.frame.minY) / app.frame.height)
            }.min()
            XCTAssertLessThan(try XCTUnwrap(darkest), 155, "The stroke left the ruler edge")
        }
        page.twoFingerTap()
        try assertPage(page, looksLike: blank, within: 100, "Two-finger tap left the stroke on the page")
        XCTAssertTrue(redo.isEnabled)
        XCTAssertFalse(undo.isEnabled)

        toggleRuler(in: app)
        XCTAssertTrue(rulerUnit.waitForExistence(timeout: 5))
        XCUIDevice.shared.orientation = .landscapeLeft
        settle()
        XCTAssertTrue(rulerUnit.isHittable)
        attach(XCUIScreen.main.screenshot(), named: "22-ruler-landscape")
        toggleRuler(in: app)
        XCTAssertTrue(rulerUnit.waitForNonExistence(timeout: 5))
    }

    func testEyedropperCanOpenAndCancel() {
        let app = launchApp()
        XCTAssertTrue(app.buttons["Create new note"].firstMatch.waitForExistence(timeout: 30))
        _ = createNote(in: app)
        let fountain = app.buttons["penCase.slot.slot-fountain-black"]
        XCTAssertTrue(fountain.waitForExistence(timeout: 10))
        XCTAssertTrue(fountain.isSelected)
        let addColor = app.buttons["quickStrip.color.add"]
        let swatches = app.scrollViews.containing(.button, identifier: "quickStrip.color.0").firstMatch
        for _ in 0..<3 where !addColor.isHittable && swatches.exists { swatches.swipeLeft() }
        XCTAssertTrue(addColor.isHittable, "The quick strip did not reveal Add color")
        addColor.tap()
        let eyedropper = app.buttons["Eyedropper"]
        XCTAssertTrue(eyedropper.waitForExistence(timeout: 10))
        XCTAssertTrue(eyedropper.isHittable, "The color popover must fit on screen")
        eyedropper.tap()
        let useColor = app.buttons["Use sampled color"]
        XCTAssertTrue(useColor.waitForExistence(timeout: 10))
        XCTAssertTrue(app.buttons["Add to Palette"].waitForNonExistence(timeout: 5))
        attach(XCUIScreen.main.screenshot(), named: "23-eyedropper")
        app.buttons["Cancel"].tap()
        XCTAssertTrue(useColor.waitForNonExistence(timeout: 5))
        XCTAssertTrue(fountain.isSelected)
    }

    func testImportPdfDrawOnPageTwoCloseReopenAndCompare() throws {
        // Use a compact slide size (595x360 pt) so both pages appear on iPad without requiring
        // a two-finger scroll gesture on a slow CI simulator.
        let pdfURL = FileManager.default.temporaryDirectory
            .appendingPathComponent("SamplePdf-\(UUID().uuidString).pdf")
        defer { try? FileManager.default.removeItem(at: pdfURL) }

        let renderer = UIGraphicsPDFRenderer(bounds: CGRect(x: 0, y: 0, width: 595, height: 360))
        let pdfData = renderer.pdfData { ctx in
            ctx.beginPage()
            UIColor(red: 0.12, green: 0.32, blue: 0.82, alpha: 1).setFill()
            ctx.fill(CGRect(x: 0, y: 0, width: 595, height: 76))
            ("PDF Page 1" as NSString).draw(
                at: CGPoint(x: 24, y: 22),
                withAttributes: [.font: UIFont.boldSystemFont(ofSize: 28), .foregroundColor: UIColor.white]
            )

            ctx.beginPage()
            UIColor(red: 0.10, green: 0.54, blue: 0.28, alpha: 1).setFill()
            ctx.fill(CGRect(x: 0, y: 0, width: 595, height: 76))
            ("PDF Page 2" as NSString).draw(
                at: CGPoint(x: 24, y: 22),
                withAttributes: [.font: UIFont.boldSystemFont(ofSize: 28), .foregroundColor: UIColor.white]
            )
        }
        try pdfData.write(to: pdfURL, options: .atomic)

        let app = launchApp(with: ["-InkUITestImportPdf", pdfURL.path])
        let importButton = app.buttons["workspace.importPdf"].firstMatch
        XCTAssertTrue(importButton.waitForExistence(timeout: 30), "Import PDF button did not appear")
        XCTAssertGreaterThan(min(importButton.frame.width, importButton.frame.height), 43.5)
        importButton.tap()

        let page1 = app.descendants(matching: .any)["editor.page.1"]
        let page2 = app.descendants(matching: .any)["editor.page.2"]
        XCTAssertTrue(page1.waitForExistence(timeout: 30), "PDF page 1 did not open")
        XCTAssertTrue(page2.waitForExistence(timeout: 30), "PDF page 2 did not appear")
        XCTAssertFalse(app.buttons["editor.paper"].exists, "PDF notes must not offer Change Paper")

        // Collapse quick strip so toolbar controls never overlap page 2 during pixel comparison.
        let strip = app.buttons["toolbar.floating.quickExtensionToggle"]
        if strip.waitForExistence(timeout: 5) {
            strip.tap()
        }

        // Wait (by polling, no fixed sleep) until PDF page 2's green header banner renders.
        try waitUntil(timeout: 20, message: "PDF page 2 banner did not render") {
            let snap = try pixels(of: page2)
            return snap.isGreenHeader(atX: 0.5, y: 0.1)
        }
        let page2Before = try pixels(of: page2)
        attach(XCUIScreen.main.screenshot(), named: "27-pdf-imported")

        // Draw a bold stroke on page 2 below its green header.
        drag(on: page2, from: CGVector(dx: 0.2, dy: 0.45), to: CGVector(dx: 0.8, dy: 0.72))
        let undo = app.buttons["editor.undo"]
        XCTAssertTrue(undo.waitForExistence(timeout: 10))
        try waitUntil(timeout: 15, message: "Undo did not enable after drawing on PDF page 2") {
            undo.isEnabled
        }
        try waitUntil(timeout: 15, message: "Drawing on PDF page 2 did not appear") {
            (try pixels(of: page2).differingPixels(from: page2Before) ?? 0) > 300
        }
        var stableSnapshot = try pixels(of: page2)
        try waitUntil(timeout: 15, message: "PDF page 2 did not settle after drawing") {
            RunLoop.current.run(until: Date().addingTimeInterval(0.75))
            let next = try pixels(of: page2)
            let diff = next.differingPixels(from: stableSnapshot) ?? Int.max
            stableSnapshot = next
            return diff <= 50
        }
        let page2Drawn = stableSnapshot
        let inkPixels = try XCTUnwrap(page2Drawn.differingPixels(from: page2Before))
        attach(XCUIScreen.main.screenshot(), named: "28-pdf-page2-drawn")

        // Close editor back to workspace and verify note card appears.
        app.buttons["editor.back"].tap()
        XCTAssertTrue(importButton.waitForExistence(timeout: 20), "Editor did not close back to workspace")
        let card = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "SamplePdf")).firstMatch
        XCTAssertTrue(card.waitForExistence(timeout: 20), "Imported PDF note card did not appear")
        attach(XCUIScreen.main.screenshot(), named: "29-pdf-library-card")

        // Cold restart without the import argument, reopen the note, and verify page 2 matches.
        app.terminate()
        let relaunched = launchApp()
        let reopenedCard = relaunched.buttons.matching(
            NSPredicate(format: "label CONTAINS %@", "SamplePdf")
        ).firstMatch
        XCTAssertTrue(reopenedCard.waitForExistence(timeout: 30), "PDF note missing after relaunch")
        reopenedCard.tap()

        let reopenedPage2 = relaunched.descendants(matching: .any)["editor.page.2"]
        XCTAssertTrue(reopenedPage2.waitForExistence(timeout: 30), "PDF page 2 did not reopen")
        // The app remembers that the quick strip is closed.
        try assertPage(
            reopenedPage2,
            looksLike: page2Drawn,
            within: max(inkPixels / 8, 200),
            "Reopened PDF page 2 does not match saved PDF + ink"
        )
        attach(XCUIScreen.main.screenshot(), named: "30-pdf-page2-reopened")
    }

    private func waitUntil(
        timeout: TimeInterval,
        message: String,
        line: UInt = #line,
        condition: () throws -> Bool
    ) throws {
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            if try condition() { return }
            RunLoop.current.run(until: Date().addingTimeInterval(0.25))
        }
        XCTAssertTrue(try condition(), message, line: line)
    }

    private func toggleRuler(in app: XCUIApplication) {
        let visible = app.buttons["editor.ruler"]
        if visible.isHittable {
            visible.tap()
        } else {
            app.buttons["toolbar.overflowMenu"].tap()
            app.buttons.matching(NSPredicate(format: "identifier == %@ OR label == %@", "editor.ruler", "Ruler"))
                .firstMatch.tap()
        }
    }

    // MARK: - Helpers

    private func choose(_ value: String, for title: String, in app: XCUIApplication) {
        let menu = app.buttons[title].firstMatch
        XCTAssertTrue(menu.waitForExistence(timeout: 10), "There is no choice \(title)")
        menu.tap()
        let option = app.buttons[value].firstMatch
        XCTAssertTrue(option.waitForExistence(timeout: 5), "There is no \(value)")
        option.tap()
    }

    /// In portrait the sidebar is hidden.
    private func showSidebar(in app: XCUIApplication, with row: XCUIElement) {
        guard !row.exists || !row.isHittable else { return }
        sidebarButton(in: app).tap()
        XCTAssertTrue(row.waitForExistence(timeout: 10))
    }

    private func closeSidebar(in app: XCUIApplication) {
        // Beside the sidebar, which lies above the notes in portrait.
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.95, dy: 0.6)).tap()
    }

    private func sidebarButton(in app: XCUIApplication) -> XCUIElement {
        app.buttons.matching(
            NSPredicate(format: "identifier == 'ToggleSidebar' OR label CONTAINS[c] 'sidebar'")
        ).firstMatch
    }

    private func launchApp(with arguments: [String] = []) -> XCUIApplication {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-InkStorageFolder", storageFolder] + arguments
        app.launch()
        return app
    }

    /// - Returns: the first page of the new note.
    private func createNote(in app: XCUIApplication) -> XCUIElement {
        app.buttons["Create new note"].firstMatch.tap()
        let create = app.buttons["Create"].firstMatch
        XCTAssertTrue(create.waitForExistence(timeout: 30))
        create.tap()
        let page = app.descendants(matching: .any)["editor.page.1"]
        XCTAssertTrue(page.waitForExistence(timeout: 30), "The editor did not open")
        return page
    }

    /// Tiles are drawn in the background, so this waits some time for them.
    private func assertPage(
        _ page: XCUIElement, looksLike expected: Pixels, within limit: Int, _ message: String,
        line: UInt = #line
    ) throws {
        var differing = Int.max
        for _ in 0..<15 where differing > limit {
            Thread.sleep(forTimeInterval: 1)
            differing = try XCTUnwrap(pixels(of: page).differingPixels(from: expected))
        }
        XCTAssertLessThanOrEqual(differing, limit, message, line: line)
    }

    /// 0...255, at the left edge of the screen, where neither the page nor a control lies.
    private func brightnessOfTheBackground() throws -> Int {
        let screen = try XCTUnwrap(XCUIScreen.main.screenshot().image.cgImage)
        return try XCTUnwrap(Pixels(screen)).brightness(atX: 0.01, y: 0.6)
    }

    private func drag(on element: XCUIElement, from start: CGVector, to end: CGVector) {
        element.coordinate(withNormalizedOffset: start).press(
            forDuration: 0.05, thenDragTo: element.coordinate(withNormalizedOffset: end)
        )
    }

    /// Waits until the live canvas has handed its picture over to the tiles.
    private func settle() {
        Thread.sleep(forTimeInterval: 3)
    }

    private func attach(_ screenshot: XCUIScreenshot, named name: String) {
        let attachment = XCTAttachment(screenshot: screenshot)
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }

    /// Tiles arrive late, and a picture of the simulator can miss them although they are on screen.
    private func changedPixels(of element: XCUIElement, from old: Pixels) throws -> Pixels {
        var new = try pixels(of: element)
        for _ in 0..<10 where (new.differingPixels(from: old) ?? 0) <= 300 {
            Thread.sleep(forTimeInterval: 1)
            new = try pixels(of: element)
        }
        return new
    }

    private func pixels(of element: XCUIElement) throws -> Pixels {
        let image = try XCTUnwrap(element.screenshot().image.cgImage)
        return try XCTUnwrap(Pixels(image))
    }
}

private struct Pixels {
    let width: Int
    let height: Int
    private var bytes: [UInt8]

    init?(_ image: CGImage) {
        width = image.width
        height = image.height
        bytes = [UInt8](repeating: 0, count: width * height * 4)
        let width = width
        let height = height
        let isDrawn = bytes.withUnsafeMutableBytes { buffer -> Bool in
            guard let context = CGContext(
                data: buffer.baseAddress, width: width, height: height, bitsPerComponent: 8,
                bytesPerRow: width * 4, space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
            ) else { return false }
            context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
            return true
        }
        if !isDrawn { return nil }
    }

    func isGreenHeader(atX x: Double, y: Double) -> Bool {
        let index = 4 * (Int(y * Double(height)) * width + Int(x * Double(width)))
        let rgb = bytes[index..<(index + 3)].map { Int($0) }
        return abs(rgb[0] - 26) < 32 && abs(rgb[1] - 138) < 32 && abs(rgb[2] - 71) < 32
    }

    /// 0...255. Both coordinates are 0...1.
    func brightness(atX x: Double, y: Double) -> Int {
        let index = 4 * (Int(y * Double(height)) * width + Int(x * Double(width)))
        return bytes[index..<index + 3].reduce(0) { $0 + Int($1) } / 3
    }

    /// Sample the centre of the page, clear of the floating tools. The bottom may be clipped.
    func showsInks(dark: Bool, warm: Bool) -> Bool {
        var paper = 0, pen = 0, red = 0, yellow = 0
        for y in 0..<(height * 2 / 3) {
            for x in stride(from: width / 3, to: width * 3 / 5, by: 5) {
                let index = 4 * (y * width + x)
                let r = Int(bytes[index]), g = Int(bytes[index + 1]), b = Int(bytes[index + 2])
                if dark ? max(r, g, b) < 45 : (r > 245 && g > 245 && (warm ? b < 244 : b > 248)) {
                    paper += 1
                }
                if dark ? min(r, g, b) > 145 : max(r, g, b) < 95 { pen += 1 }
                if r > g + 55 && r > b + 55 { red += 1 }
                if r > b + 35 && g > b + 28 { yellow += 1 }
            }
        }
        return paper > width * height / 80 && min(pen, red, yellow) > 25
    }

    /// Pixels that differ clearly, so that anti-aliasing does not count. `nil` for another size.
    func differingPixels(from other: Pixels, by limit: Int = 48) -> Int? {
        guard width == other.width, height == other.height else { return nil }
        var count = 0
        for index in stride(from: 0, to: bytes.count, by: 4) {
            let differs = (0..<3).contains { abs(Int(bytes[index + $0]) - Int(other.bytes[index + $0])) > limit }
            if differs { count += 1 }
        }
        return count
    }
}
