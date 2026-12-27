import CoreGraphics
import UIKit
import XCTest

@MainActor
final class AppFlowUITests: XCTestCase {
    private let storageFolder = "UITests-\(UUID().uuidString)"

    func testCreateDrawCloseReopenKeepsInk() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-InkStorageFolder", storageFolder]
        app.launch()

        let newNote = app.buttons["Create new note"].firstMatch
        XCTAssertTrue(newNote.waitForExistence(timeout: 30), "The workspace did not appear")
        attach(XCUIScreen.main.screenshot(), named: "01-workspace")

        newNote.tap()
        let create = app.buttons["Create"].firstMatch
        XCTAssertTrue(create.waitForExistence(timeout: 10))
        create.tap()

        let page = app.descendants(matching: .any)["editor.page.1"]
        XCTAssertTrue(page.waitForExistence(timeout: 20), "The editor did not open")
        settle()
        let blank = try pixels(of: page)

        drag(on: page, from: CGVector(dx: 0.2, dy: 0.2), to: CGVector(dx: 0.8, dy: 0.45))
        drag(on: page, from: CGVector(dx: 0.8, dy: 0.2), to: CGVector(dx: 0.2, dy: 0.45))
        settle()
        let drawn = try pixels(of: page)
        attach(XCUIScreen.main.screenshot(), named: "02-drawing")
        let inkPixels = try XCTUnwrap(drawn.differingPixels(from: blank))
        XCTAssertGreaterThan(inkPixels, 300, "Drawing changed nothing on the page")

        app.buttons["editor.back"].tap()
        XCTAssertTrue(newNote.waitForExistence(timeout: 20), "The editor did not close")
        app.terminate()
        app.launch()

        let note = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "Untitled Note")).firstMatch
        XCTAssertTrue(note.waitForExistence(timeout: 30), "The note is not in the list any more")
        note.tap()
        XCTAssertTrue(page.waitForExistence(timeout: 20))

        // Tiles are drawn in the background, so give them some time.
        var differing = Int.max
        for _ in 0..<5 where differing > inkPixels / 10 {
            settle()
            let reopened = try pixels(of: page)
            differing = try XCTUnwrap(reopened.differingPixels(from: drawn))
        }
        attach(XCUIScreen.main.screenshot(), named: "03-reopened")
        XCTAssertLessThanOrEqual(
            differing, inkPixels / 10,
            "The reopened page differs in \(differing) pixels; the ink covers \(inkPixels)"
        )
    }

    // MARK: - Helpers

    private func drag(on element: XCUIElement, from start: CGVector, to end: CGVector) {
        // A longer press would turn the pen into the temporary eraser.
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
