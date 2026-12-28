import CoreGraphics
import Foundation
import InkCoreFFI
import Metal
import XCTest
@testable import InkForgeApp

final class NotePicturesTests: XCTestCase {
    func testPictureContainsPaperPatternAndInk() async throws {
        guard let device = MTLCreateSystemDefaultDevice() else {
            throw XCTSkip("No Metal GPU available")
        }
        let context = try MetalDeviceContext(
            device: device, shaderBundle: Bundle(for: MetalDeviceContext.self)
        )
        let tips = try BrushTipAtlas(device: device)
        let renderer = try StrokeRenderer(context: context, tips: tips)
        let draw = NotePictureRenderer(context: context, renderer: renderer, budget: SystemBitmapBudget())
        var paper = PaperTemplate.blank
        paper.style = .ruled
        paper.backgroundRgba = 0xF0D090FF
        paper.primaryLineRgba = 0x2060C0FF
        paper.lineWidthPt = 4
        var pen = BrushConfigC.defaultPen
        pen.rgba_packed = 0xFF30_20B0
        let stroke = StoredStroke(
            id: StrokeID(lo: 1, hi: 0), layerID: 1, brush: pen,
            points: (0..<20).map {
                StrokePoint(x: 60 + Float($0) * 8, y: 180, width: 12, force: 0,
                            tilt_packed: 0, dt_micros: UInt32($0) * 4_167)
            },
            createdAtMs: 10
        )
        paper.paperSize = .init(.custom, width: 300, height: 600)
        let folder = testFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let library = try RustNoteLibrary(folder: folder)
        let note = try await library.createNote(title: "Note", folderID: nil, template: paper, inVault: false)
        let document = try await library.openNote(id: note.id)
        let page = try XCTUnwrap(document.pages.first)
        try await document.save([stroke], onPage: page.id)
        let firstPage = try await NotePicturePage.read(noteID: note.id, in: folder)
        let image = try await draw.render(firstPage)
        XCTAssertEqual(image.height, 512)
        let data = try XCTUnwrap(image.dataProvider?.data)
        let bytes = try XCTUnwrap(CFDataGetBytePtr(data))
        let pixels = stride(from: 0, to: image.bytesPerRow * image.height, by: 4)
        XCTAssertTrue(pixels.contains { bytes[$0] == 0x90 && bytes[$0 + 1] == 0xD0 && bytes[$0 + 2] == 0xF0 })
        XCTAssertTrue(pixels.contains { bytes[$0] > 160 && bytes[$0 + 2] < 70 })
        XCTAssertTrue(pixels.contains { bytes[$0 + 2] > 145 && bytes[$0 + 1] < 65 })
    }

    func testKeyChangesWhenNoteIsUpdated() throws {
        let first = try XCTUnwrap(NotePictureKey(note(1)))
        let second = try XCTUnwrap(NotePictureKey(note(2)))
        XCTAssertNotEqual(first, second)
        XCTAssertEqual(first.noteID, second.noteID)
        XCTAssertFalse(first.filename.contains("/"))
    }

    func testConcurrentRequestsShareRenderAndLaterRequestUsesDisk() async throws {
        let folder = testFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let renderer = CountingPictureRenderer()
        let pictures = NotePictures(directory: folder, render: { try await renderer.render($0) })
        await pictures.reconcile([note(1)], revision: 1)
        let key = NotePictureKey(note(1))
        async let first = pictures.image(for: key, load: Self.page)
        async let second = pictures.image(for: key, load: Self.page)
        let results = await (first, second)
        XCTAssertNotNil(results.0)
        XCTAssertNotNil(results.1)

        let restarted = NotePictures(directory: folder, render: { try await renderer.render($0) })
        await restarted.reconcile([note(1)], revision: 1)
        let cached = await restarted.image(for: key, load: Self.page)
        XCTAssertNotNil(cached)
        let renders = await renderer.count
        XCTAssertEqual(renders, 1)
    }

    func testVaultAndDeletedNotesLoseTheirOldPictures() async throws {
        let folder = testFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let renderer = CountingPictureRenderer()
        let pictures = NotePictures(directory: folder, render: { try await renderer.render($0) })
        await pictures.reconcile([note(1)], revision: 1)
        let old = await pictures.image(for: NotePictureKey(note(1)), load: Self.page)
        XCTAssertNotNil(old)
        await pictures.reconcile([note(2)], revision: 2)
        let updated = await pictures.image(for: NotePictureKey(note(2)), load: Self.page)
        XCTAssertNotNil(updated)
        let key = try XCTUnwrap(NotePictureKey(note(2)))
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: folder.path), [key.filename])

        var locked = note(3)
        locked.isLocked = true
        await pictures.reconcile([locked], revision: 3)
        let vaultPicture = await pictures.image(for: NotePictureKey(locked), load: Self.page)
        let stalePicture = await pictures.image(for: key, load: Self.page)
        XCTAssertNil(vaultPicture)
        XCTAssertNil(stalePicture)
        XCTAssertTrue(try FileManager.default.contentsOfDirectory(atPath: folder.path).isEmpty)

        await pictures.reconcile([note(4)], revision: 4)
        let restored = await pictures.image(for: NotePictureKey(note(4)), load: Self.page)
        XCTAssertNotNil(restored)
        await pictures.reconcile([], revision: 5)
        XCTAssertTrue(try FileManager.default.contentsOfDirectory(atPath: folder.path).isEmpty)
    }

    private func note(_ version: Int64) -> WorkspaceNote {
        WorkspaceNote(id: "../test/note", title: "Note", orderKey: "a", createdAtMs: 0, updatedAtMs: version)
    }

    private func testFolder() -> URL {
        URL.temporaryDirectory.appending(path: UUID().uuidString, directoryHint: .isDirectory)
    }

    private static let page: @Sendable () async throws -> NotePicturePage? = {
        .init(page: NotePage(id: "page", size: CGSize(width: 10, height: 10)), strokes: [])
    }
}

private actor CountingPictureRenderer {
    private(set) var count = 0

    func render(_ page: NotePicturePage) async throws -> CGImage {
        count += 1
        await Task.yield()
        return try StrokeRenderer.makeImage(from: Data([0, 0, 0, 255]), width: 1, height: 1)
    }
}
