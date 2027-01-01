import CoreGraphics
import Foundation
import InkCoreFFI
import Metal
import os
import PDFKit
import QuartzCore
import UIKit
import XCTest
@testable import InkForgeApp

final class PdfImportAndTileTests: PdfTestCase {
    func testWeakTileLayerProxyReleasesOwnerAndDisablesImplicitActions() throws {
        var drawer: CountingTileDrawer? = CountingTileDrawer()
        let proxy = WeakTileLayerProxy(owner: try XCTUnwrap(drawer))

        XCTAssertTrue(proxy.action(for: CALayer(), forKey: "contents") is NSNull)

        let ctx = try makeRgbaContext(width: 16, height: 16)
        proxy.draw(CALayer(), in: ctx)
        XCTAssertEqual(drawer?.drawCount, 1)

        weak var weakDrawer = drawer
        drawer = nil
        XCTAssertNil(weakDrawer, "WeakTileLayerProxy must not strongly retain its tile drawer")

        // Drawing after owner deallocation must safely no-op without crashing.
        proxy.draw(CALayer(), in: ctx)
    }

    @MainActor
    func testPdfTileLayerViewUsesZeroFadeLayerAndReleasesOffScreenMemory() async throws {
        XCTAssertEqual(ZeroFadeTiledLayer.fadeDuration(), 0.0)

        let pdfURL = try writeSamplePdf(named: "tiles.pdf", pageCount: 1)
        let adapter = try ApplePdfKitAdapter(url: pdfURL, budget: makeAmpleBudget())
        let size = CGSize(width: 300, height: 400)
        let view = PdfTileLayerView(
            adapter: adapter,
            pageIndex: 0,
            pageSize: size,
            frame: CGRect(origin: .zero, size: size)
        )

        let window = UIWindow(frame: CGRect(origin: .zero, size: size))
        window.addSubview(view)
        window.makeKeyAndVisible()
        view.layoutIfNeeded()
        XCTAssertTrue(view.hasActiveTiles, "Attaching to a window must activate PDF tiles")

        let deadline = ContinuousClock.now + .seconds(5)
        while !view.hasLowResPreview && ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(20))
        }
        XCTAssertTrue(view.hasLowResPreview, "A preview must actually render before teardown")
        XCTAssertLessThanOrEqual(PdfTileLayerView.previewScale(longEdge: 14_400) * 14_400, 1_024)

        // Moving off-screen must immediately tear down tiles and preview bitmap.
        view.removeFromSuperview()
        XCTAssertFalse(view.hasActiveTiles, "Removing from window must release tiled layer")
        XCTAssertFalse(view.hasLowResPreview, "Removing from window must clear low-res preview")
    }

    func testImportPipelineCopiesToTempReadsCropBoxRotationAndCleansUp() async throws {
        let pdfURL = try writeRotatedTwoPagePdf(named: "LectureNotes.pdf")
        let mockLibrary = MockPdfLibrary()

        let note = try await PdfImportPipeline.importPdf(
            from: pdfURL,
            folderID: "folder-1",
            library: mockLibrary,
            budget: makeAmpleBudget(),
            requestPassword: { _, _ in
                XCTFail("Unencrypted PDF must not prompt for a password")
                return nil
            }
        )

        XCTAssertEqual(note.title, "LectureNotes")
        XCTAssertEqual(note.folderID, "folder-1")
        XCTAssertEqual(note.pageCount, 2)

        let recorded = await mockLibrary.lastImport
        let importCall = try XCTUnwrap(recorded)
        XCTAssertNotEqual(
            importCall.pdfFileURL.resolvingSymlinksInPath(),
            pdfURL.resolvingSymlinksInPath(),
            "Rust bridge must receive the app's temporary copy, never the user's original URL"
        )
        XCTAssertFalse(
            FileManager.default.fileExists(atPath: importCall.pdfFileURL.path(percentEncoded: false)),
            "Temporary import directory must be deleted after import completes"
        )
        XCTAssertEqual(importCall.pages.count, 2)
        XCTAssertEqual(importCall.pages[0].widthPt, 400, accuracy: 0.5)
        XCTAssertEqual(importCall.pages[0].heightPt, 600, accuracy: 0.5)
        XCTAssertEqual(importCall.pages[0].rotationDeg, 0)
        // Page 2 has 400x600 CropBox rotated 90 deg -> display size 600x400.
        XCTAssertEqual(importCall.pages[1].widthPt, 600, accuracy: 0.5)
        XCTAssertEqual(importCall.pages[1].heightPt, 400, accuracy: 0.5)
        XCTAssertEqual(importCall.pages[1].rotationDeg, 90)
    }

    func testImportPipelineUnlocksProtectedPdfOnceAfterWrongPasswordRetry() async throws {
        let plainURL = try writeSamplePdf(named: "secret-src.pdf", pageCount: 2)
        let lockedURL = tempDir.appendingPathComponent("ProtectedDoc.pdf")
        let doc = try XCTUnwrap(PDFDocument(url: plainURL))
        let target = PDFDestination(page: try XCTUnwrap(doc.page(at: 1)), at: CGPoint(x: 0, y: 500))
        let link = PDFAnnotation(
            bounds: CGRect(x: 40, y: 40, width: 120, height: 30), forType: .link, withProperties: nil
        )
        link.destination = target
        doc.page(at: 0)?.addAnnotation(link)
        let chapter = PDFOutline()
        chapter.label = "Second"
        chapter.destination = target
        let root = PDFOutline()
        root.insertChild(chapter, at: 0)
        doc.outlineRoot = root
        XCTAssertTrue(doc.write(to: lockedURL, withOptions: [
            .userPasswordOption: "open-sesame",
            .ownerPasswordOption: "owner-secret"
        ]))

        let promptState = PromptCounter()
        let mockLibrary = MockPdfLibrary()
        let note = try await PdfImportPipeline.importPdf(
            from: lockedURL,
            folderID: nil,
            library: mockLibrary,
            budget: makeAmpleBudget(),
            requestPassword: { _, errorMessage in
                await promptState.next(errorMessage: errorMessage)
            }
        )

        XCTAssertEqual(note.title, "ProtectedDoc")
        XCTAssertEqual(note.pageCount, 2)
        let prompts = await promptState.receivedErrors
        XCTAssertEqual(prompts.count, 2)
        XCTAssertNil(prompts[0])
        XCTAssertNotNil(prompts[1], "Wrong password attempt must report an error message")
        let wasUnlocked = await mockLibrary.importedPdfWasUnlocked
        XCTAssertTrue(wasUnlocked, "Unlocked temporary copy passed to Rust must be readable without storing the password")
        let outline = await mockLibrary.importedOutline
        XCTAssertEqual(outline.map(\.title), ["Second"])
        XCTAssertEqual(outline.map(\.targetPageIndex), [1])
        let links = await mockLibrary.importedLinks
        guard case .internalPage(let index, _)? = links.first?.destination else {
            return XCTFail("The link of the protected PDF is lost")
        }
        XCTAssertEqual(index, 1)
    }

    func testImportPipelineUnreadableFileThrowsClearError() async throws {
        let badURL = tempDir.appendingPathComponent("not-a-pdf.pdf")
        try Data("definitely not a pdf".utf8).write(to: badURL)
        let mockLibrary = MockPdfLibrary()

        do {
            _ = try await PdfImportPipeline.importPdf(
                from: badURL,
                folderID: nil,
                library: mockLibrary,
                budget: makeAmpleBudget(),
                requestPassword: { _, _ in nil }
            )
            XCTFail("Unreadable PDF must throw")
        } catch let error as PdfImportError {
            XCTAssertEqual(error, .unreadableFile)
            XCTAssertNotNil(error.errorDescription)
        }
        let recorded = await mockLibrary.lastImport
        XCTAssertNil(recorded)
    }

    func testIncrementalOutputMustFitAndImproveAnImage() {
        func useful(_ size: Int, count: Int) -> Bool {
            PdfImportPipeline.shouldUsePatch(PdfShrinkReport(
                didPatch: true, shrunkImageCount: count, originalBytes: 100,
                outputBytes: size, refusalReason: nil
            ))
        }
        XCTAssertFalse(useful(Int(PdfImportPipeline.maxImportBytes) + 1, count: 1))
        XCTAssertFalse(useful(200, count: 0))
        XCTAssertTrue(useful(200, count: 1))
    }

    func testImportPipelineLateCancellationPreservesPublishedNote() async throws {
        let pdfURL = try writeSamplePdf(named: "cancel.pdf", pageCount: 1)
        let mockLibrary = MockPdfLibrary(pauseDuringCreate: true)

        let budget = makeAmpleBudget()
        let task = Task {
            try await PdfImportPipeline.importPdf(
                from: pdfURL,
                folderID: nil,
                library: mockLibrary,
                budget: budget,
                requestPassword: { _, _ in nil }
            )
        }
        await mockLibrary.waitUntilCreateEntered()
        task.cancel()
        await mockLibrary.resumeCreate()

        let published = try await task.value
        let remaining = try await mockLibrary.contents().notes
        XCTAssertEqual(remaining.map(\.id), [published.id])
    }

    func testRustLibraryPdfRoundtripAndFirstPageCardPicture() async throws {
        guard let device = MTLCreateSystemDefaultDevice() else {
            throw XCTSkip("No Metal GPU available")
        }
        let workspaceDir = tempDir.appendingPathComponent("ws", isDirectory: true)
        try FileManager.default.createDirectory(at: workspaceDir, withIntermediateDirectories: true)

        let pdfURL = try writeSamplePdf(named: "CardTest.pdf", pageCount: 2)
        let library = try RustNoteLibrary(folder: workspaceDir)
        let note = try await PdfImportPipeline.importPdf(
            from: pdfURL,
            folderID: nil,
            library: library,
            budget: makeAmpleBudget(),
            requestPassword: { _, _ in nil }
        )
        XCTAssertEqual(note.pageCount, 2)

        let document = try await library.openNote(id: note.id)
        XCTAssertEqual(document.pages.count, 2)
        let firstPage = try XCTUnwrap(document.pages.first)
        let pdfPointer = try XCTUnwrap(firstPage.pdf)
        XCTAssertEqual(pdfPointer.pageIndex, 0)

        var pen = BrushConfigC.defaultPen
        pen.rgba_packed = 0xFF20_20D0 // red ink
        let stroke = StoredStroke(
            id: StrokeID(lo: 42, hi: 7),
            layerID: 1,
            brush: pen,
            points: (0..<12).map {
                StrokePoint(
                    x: 40 + Float($0) * 14,
                    y: 220,
                    width: 10,
                    force: 0.5,
                    tilt_packed: 0,
                    dt_micros: UInt32($0) * 4_167
                )
            },
            createdAtMs: 1_700_000_000_000
        )
        try await document.save([stroke], onPage: firstPage.id)

        let picturePage = try await NotePicturePage.read(noteID: note.id, in: workspaceDir)
        XCTAssertNotNil(picturePage.pdfURL)

        let context = try MetalDeviceContext(
            device: device, shaderBundle: Bundle(for: MetalDeviceContext.self)
        )
        let tips = try BrushTipAtlas(device: device)
        let strokeRenderer = try StrokeRenderer(context: context, tips: tips)
        let cardRenderer = NotePictureRenderer(
            context: context, renderer: strokeRenderer, budget: SystemBitmapBudget()
        )
        let cardImage = try await cardRenderer.render(picturePage)
        XCTAssertGreaterThan(cardImage.width, 0)
        XCTAssertGreaterThan(cardImage.height, 0)

        // Verify card contains BOTH the blue PDF banner from page 1 and the red ink stroke.
        let data = try XCTUnwrap(cardImage.dataProvider?.data)
        let bytes = try XCTUnwrap(CFDataGetBytePtr(data))
        let offsets = stride(from: 0, to: cardImage.bytesPerRow * cardImage.height, by: 4)
        // BGRA little-endian: byte 0 = B, byte 1 = G, byte 2 = R.
        XCTAssertTrue(
            offsets.contains { bytes[$0] > 170 && bytes[$0 + 2] < 80 },
            "Card picture must contain the blue banner from PDF page 1"
        )
        XCTAssertTrue(
            offsets.contains { bytes[$0 + 2] > 170 && bytes[$0] < 80 },
            "Card picture must contain the red ink drawn on PDF page 1"
        )
    }

    // MARK: - Helpers

    private func writeSamplePdf(named name: String, pageCount: Int) throws -> URL {
        let url = tempDir.appendingPathComponent(name)
        let renderer = UIGraphicsPDFRenderer(bounds: CGRect(x: 0, y: 0, width: 400, height: 500))
        let data = renderer.pdfData { ctx in
            for idx in 0..<pageCount {
                ctx.beginPage()
                UIColor(red: 0.1, green: 0.35, blue: 0.85, alpha: 1).setFill()
                ctx.fill(CGRect(x: 0, y: 0, width: 400, height: 80))
                ("Page \(idx + 1)" as NSString).draw(
                    at: CGPoint(x: 24, y: 24),
                    withAttributes: [.font: UIFont.boldSystemFont(ofSize: 22), .foregroundColor: UIColor.white]
                )
            }
        }
        try data.write(to: url)
        return url
    }

    private func writeRotatedTwoPagePdf(named name: String) throws -> URL {
        let url = tempDir.appendingPathComponent(name)
        let renderer = UIGraphicsPDFRenderer(bounds: CGRect(x: 0, y: 0, width: 400, height: 600))
        let data = renderer.pdfData { ctx in
            ctx.beginPage()
            ("Page 1" as NSString).draw(at: CGPoint(x: 20, y: 20), withAttributes: [:])
            ctx.beginPage()
            ("Page 2" as NSString).draw(at: CGPoint(x: 20, y: 20), withAttributes: [:])
        }
        let doc = try XCTUnwrap(PDFDocument(data: data))
        doc.page(at: 1)?.rotation = 90
        XCTAssertTrue(doc.write(to: url))
        return url
    }

    private func makeRgbaContext(width: Int, height: Int) throws -> CGContext {
        let space = try XCTUnwrap(CGColorSpace(name: CGColorSpace.sRGB))
        return try XCTUnwrap(CGContext(
            data: nil,
            width: width,
            height: height,
            bitsPerComponent: 8,
            bytesPerRow: width * 4,
            space: space,
            bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
        ))
    }
}

private final class CountingTileDrawer: PdfTileLayerDrawing, Sendable {
    private let count = OSAllocatedUnfairLock(initialState: 0)

    var drawCount: Int {
        count.withLock { $0 }
    }

    func drawTile(of layer: CALayer, in ctx: CGContext) {
        count.withLock { $0 += 1 }
    }
}

private actor PromptCounter {
    var receivedErrors: [String?] = []

    func next(errorMessage: String?) -> String? {
        receivedErrors.append(errorMessage)
        return receivedErrors.count == 1 ? "wrong-pass" : "open-sesame"
    }
}

private actor MockPdfLibrary: PdfNoteImporting {
    struct ImportCall: Sendable {
        let title: String
        let folderID: String?
        let pdfFileURL: URL
        let pages: [ImportedPdfPage]
    }

    private var notes: [WorkspaceNote] = []
    private(set) var lastImport: ImportCall?
    private(set) var importedPdfWasUnlocked = false
    private(set) var importedOutline: [PdfOutlineNode] = []
    private(set) var importedLinks: [PdfLinkRegion] = []
    private let pauseDuringCreate: Bool
    private var createEntered = false
    private var enteredWaiter: CheckedContinuation<Void, Never>?
    private var createResumed = false
    private var resumeWaiter: CheckedContinuation<Void, Never>?

    init(pauseDuringCreate: Bool = false) {
        self.pauseDuringCreate = pauseDuringCreate
    }

    func waitUntilCreateEntered() async {
        if createEntered { return }
        await withCheckedContinuation { enteredWaiter = $0 }
    }

    func resumeCreate() {
        createResumed = true
        resumeWaiter?.resume()
        resumeWaiter = nil
    }

    func contents() async throws -> WorkspaceContents {
        WorkspaceContents(folders: [], notes: notes)
    }

    func createPdfNote(
        title: String,
        folderID: String?,
        pdfFileURL: URL,
        pages: [ImportedPdfPage]
    ) async throws -> WorkspaceNote {
        lastImport = ImportCall(title: title, folderID: folderID, pdfFileURL: pdfFileURL, pages: pages)
        if let adapter = try? ApplePdfKitAdapter(url: pdfFileURL) {
            importedPdfWasUnlocked = !adapter.isLocked && adapter.pageCount == pages.count
            importedOutline = adapter.extractOutlines()
            importedLinks = adapter.extractLinks(at: 0)
        }
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        let note = WorkspaceNote(
            id: UUID().uuidString,
            folderID: folderID,
            title: title,
            orderKey: "0|hzzzzz:",
            pageCount: pages.count,
            strokeCount: 0,
            createdAtMs: now,
            updatedAtMs: now
        )
        notes.append(note)
        if pauseDuringCreate {
            createEntered = true
            enteredWaiter?.resume()
            enteredWaiter = nil
            if !createResumed {
                await withCheckedContinuation { resumeWaiter = $0 }
            }
        }
        return note
    }

    func createNote(title: String, folderID: String?) async throws -> WorkspaceNote {
        throw NoteLibraryError.storage("unused")
    }
    func renameNote(id: String, title: String) async throws {}
    func moveNotes(ids: [String], toFolder folderID: String?) async throws {}
    func reorderNote(id: String, after previousKey: String?, before nextKey: String?) async throws -> String { "0|hzzzzz:" }
    func setFavorite(id: String, _ isFavorite: Bool) async throws {}
    func trashNote(id: String) async throws {
        if let idx = notes.firstIndex(where: { $0.id == id }) {
            notes[idx].trashedAtMs = 1
        }
    }
    func restoreNote(id: String) async throws {}
    func deletePermanently(ids: [String]) async throws {
        let removeSet = Set(ids)
        notes.removeAll { removeSet.contains($0.id) }
    }
    func createFolder(name: String, parentID: String?, colorHex: String) async throws -> WorkspaceFolder {
        throw NoteLibraryError.storage("unused")
    }
    func reorderFolder(id: String, after previousKey: String?, before nextKey: String?) async throws -> String { "0|hzzzzz:" }
    func trashFolder(id: String) async throws {}
    func restoreFolder(id: String) async throws {}
    func openNote(id: String) async throws -> any NoteDocument {
        throw NoteLibraryError.notFound
    }
}
