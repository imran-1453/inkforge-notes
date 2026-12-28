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
        let drawn = try pixels(of: page)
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

    func testDarkAppearanceReachesTheEditorAndIsKept() throws {
        let app = launchApp()
        XCTAssertTrue(app.buttons["Create new note"].firstMatch.waitForExistence(timeout: 30))
        XCTAssertGreaterThan(try brightnessOfTheBackground(), 200)

        let settings = app.buttons["Open workspace settings"].firstMatch
        if !settings.exists || !settings.isHittable {
            // In portrait the sidebar is hidden.
            app.buttons.matching(
                NSPredicate(format: "identifier == 'ToggleSidebar' OR label CONTAINS[c] 'sidebar'")
            ).firstMatch.tap()
        }
        XCTAssertTrue(settings.waitForExistence(timeout: 10))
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

    // MARK: - Helpers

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
        XCTAssertTrue(create.waitForExistence(timeout: 10))
        create.tap()
        let page = app.descendants(matching: .any)["editor.page.1"]
        XCTAssertTrue(page.waitForExistence(timeout: 20), "The editor did not open")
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

    /// 0...255. Both coordinates are 0...1.
    func brightness(atX x: Double, y: Double) -> Int {
        let index = 4 * (Int(y * Double(height)) * width + Int(x * Double(width)))
        return bytes[index..<index + 3].reduce(0) { $0 + Int($1) } / 3
    }

    /// Pixels that differ clearly, so that anti-aliasing does not count. `nil` for another size.
    func differingPixels(from other: Pixels) -> Int? {
        guard width == other.width, height == other.height else { return nil }
        var count = 0
        for index in stride(from: 0, to: bytes.count, by: 4) {
            let differs = (0..<3).contains { abs(Int(bytes[index + $0]) - Int(other.bytes[index + $0])) > 48 }
            if differs { count += 1 }
        }
        return count
    }
}
