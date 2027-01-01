import InkCoreFFI
import Metal
import QuartzCore
import UIKit
import XCTest
@testable import InkForgeApp

/// Synthetic pen input through the real Rust engine, with the note in memory.
@MainActor
final class EditorSessionTests: XCTestCase {
    // MARK: - 1. Draw, save, open again

    func testReopenedPageHasTheSameInk() async throws {
        let bench = try await Bench()
        let note = TestNote()
        let session = await bench.open(note)
        for (index, brush) in TestBrush.all.enumerated() {
            session.brush = brush
            XCTAssertTrue(session.draw(wave(y: 40 + Float(index) * 60)))
        }
        XCTAssertEqual(session.store.strokes.map(\.brush.brush_kind), [0, 4, 6, 5])
        let isSaved = await session.flush()
        XCTAssertTrue(isSaved)
        let isDrawn = await eventually { session.picture.count == 4 }
        XCTAssertTrue(isDrawn, "\(session.picture.count) of 4 strokes have geometry")

        let reopened = await bench.open(note)
        XCTAssertEqual(reopened.store.strokes.map(contents), session.store.strokes.map(contents))
        XCTAssertTrue(reopened.store.strokes.allSatisfy { $0.points.count > 5 })
        let isDrawnAgain = await eventually { reopened.picture.count == 4 }
        XCTAssertTrue(isDrawnAgain)
        XCTAssertEqual(
            reopened.picture.map(geometryContents), session.picture.map(geometryContents)
        )

        let attempts = await note.saveAttempts
        let isSavedAgain = await reopened.flush()
        XCTAssertTrue(isSavedAgain)
        let attemptsAfterReopening = await note.saveAttempts
        XCTAssertEqual(attemptsAfterReopening, attempts, "nothing changed, so nothing to save")
    }

    func testPaperToneReachesAllPagesAndPickerUsesStoredInk() async throws {
        let bench = try await Bench()
        let note = TestNote(pageCount: 3)
        let pages = bench.makePages(of: note)
        defer { pages.close() }
        let first = pages.show(note.pages[0])
        let second = pages.show(note.pages[1])
        let ready = await eventually { first.session.isReady }
        XCTAssertTrue(ready)
        first.session.brush = TestBrush.pen
        XCTAssertTrue(first.session.draw(line(from: [40, 100], to: [260, 100])))
        first.session.brush = TestBrush.highlighter
        XCTAssertTrue(first.session.draw(line(from: [150, 30], to: [150, 230])))
        let drawn = await eventually { first.session.picture.count == 2 }
        XCTAssertTrue(drawn)
        let original = first.session.store.strokes.map(contents)
        pages.setTone(PaperTone(dark: true))
        let third = pages.show(note.pages[2])
        for page in [first, second, third] { XCTAssertTrue(page.canvas.tone.dark) }
        let pick = EyedropperPage(page: first, frame: first.canvas.bounds, scale: 2)
        let crossing = await pick.color(at: CGPoint(x: 150, y: 100))
        let yellow = await pick.color(at: CGPoint(x: 150, y: 150))
        let paper = await pick.color(at: CGPoint(x: 40, y: 40))
        XCTAssertEqual(crossing, TestBrush.pen.rgba_packed)
        XCTAssertEqual(yellow, TestBrush.highlighter.rgba_packed)
        XCTAssertEqual(paper, UInt32.max)
        pages.setTone(PaperTone(warmth: 1))
        for page in [first, second, third] { XCTAssertEqual(page.canvas.tone.paper, InkTheme.paperWarmCream) }
        XCTAssertEqual(first.session.store.strokes.map(contents), original)
    }

    func testBrushDecidesPlaneAndGeometry() async throws {
        let bench = try await Bench()
        let session = await bench.open(TestNote())
        for (index, brush) in TestBrush.all.enumerated() {
            session.brush = brush
            XCTAssertTrue(session.draw(wave(y: 40 + Float(index) * 60)))
        }
        let isDrawn = await eventually { session.picture.count == 4 }
        XCTAssertTrue(isDrawn)

        let ids = session.store.strokes.map(\.id)
        let page = CGRect(origin: .zero, size: TestNote.pageSize)
        let ink = session.store.strokes(in: page, plane: .ink)
        let highlighter = session.store.strokes(in: page, plane: .highlighter)
        XCTAssertEqual(ink.map(\.id), Array(ids[0..<3]))
        XCTAssertEqual(ink.map(\.role), [.ink, .ink, .isolated])
        XCTAssertEqual(highlighter.map(\.id), [ids[3]])
        XCTAssertEqual(highlighter.map(\.role), [.highlighter])

        for (stroke, tip) in [(ink[1], BrushTip.pencil), (ink[2], BrushTip.watercolor)] {
            guard case .stamps(let count, let radii, let atlasID) = stroke.content else {
                XCTFail("\(tip) must be drawn with stamps")
                continue
            }
            XCTAssertGreaterThan(count, 50)
            XCTAssertGreaterThan(radii.x, 0)
            XCTAssertEqual(atlasID, tip.rawValue)
            XCTAssertEqual(stroke.buffer.length, count * MemoryLayout<StampInstance>.stride)
        }
        guard case .ribbon(let vertexCount) = ink[0].content else {
            return XCTFail("the pen must be drawn as a ribbon")
        }
        XCTAssertEqual(ink[0].buffer.length, vertexCount * MemoryLayout<InkRibbonVertex>.stride)

        let far = CGRect(x: 0, y: 280, width: 10, height: 10)
        XCTAssertTrue(session.store.strokes(in: far, plane: .ink).isEmpty)
    }

    func testInkIsRefusedUntilThePageIsLoaded() async throws {
        let bench = try await Bench()
        let note = TestNote()
        await note.hold()
        let session = bench.makeSession(note)
        session.open()
        XCTAssertFalse(session.draw(wave(y: 100)))
        let hasNothingToSave = await session.flush()
        XCTAssertTrue(hasNothingToSave)

        session.close()
        await note.release()
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertFalse(session.draw(wave(y: 100)), "a closed page must stay closed")
        guard case .loading = session.loadState else {
            return XCTFail("\(session.loadState)")
        }
        let attempts = await note.saveAttempts
        XCTAssertEqual(attempts, 0)
    }

    func testPageThatCannotBeReadIsNeverOverwritten() async throws {
        let bench = try await Bench()
        let note = TestNote()
        await note.fail(with: .damaged)
        let session = bench.makeSession(note)
        session.open()
        let hasFailed = await eventually {
            if case .failed = session.loadState { true } else { false }
        }
        XCTAssertTrue(hasFailed)
        XCTAssertFalse(session.draw(wave(y: 100)))
        await session.flush()
        let attempts = await note.saveAttempts
        XCTAssertEqual(attempts, 0)

        await note.fail(with: nil)
        session.open()
        let isReady = await eventually { session.isReady }
        XCTAssertTrue(isReady, "opening must work again")
        XCTAssertTrue(session.draw(wave(y: 100)))
    }

    // MARK: - 2. Undo

    func testUndoAndRedo() async throws {
        let bench = try await Bench()
        let session = await bench.open(TestNote())
        XCTAssertFalse(session.canUndo)
        for y in [40, 100, 160] as [Float] {
            XCTAssertTrue(session.draw(wave(y: y)))
        }
        let ids = session.ids
        session.undo()
        session.undo()
        XCTAssertEqual(session.ids, [ids[0]])
        XCTAssertTrue(session.canRedo)
        session.redo()
        XCTAssertEqual(session.ids, Array(ids[0..<2]))
        let isShown = await eventually { session.picture.map(\.id) == Array(ids[0..<2]) }
        XCTAssertTrue(isShown, "a stroke that came back must be drawn again")

        XCTAssertTrue(session.draw(wave(y: 220)))
        XCTAssertFalse(session.canRedo, "new ink ends redo")
        session.undo()
        session.undo()
        session.undo()
        XCTAssertEqual(session.ids, [])
        XCTAssertFalse(session.canUndo)
        session.undo()
    }

    func testUndoWorksOnThePageThatChangedLast() async throws {
        let bench = try await Bench()
        let note = TestNote(pageCount: 2)
        let pages = bench.makePages(of: note)
        weak var first = pages.show(note.pages[0]).session
        weak var second = pages.show(note.pages[1]).session
        let isReady = await eventually { first?.isReady == true && second?.isReady == true }
        XCTAssertTrue(isReady)
        XCTAssertFalse(pages.canUndo)

        XCTAssertEqual(first?.draw(wave(y: 60)), true)
        XCTAssertEqual(second?.draw(wave(y: 60)), true)
        pages.undo()
        XCTAssertEqual([first?.ids.count, second?.ids.count], [1, 0])
        XCTAssertTrue(pages.canUndo, "The first page is next in the note history")
        XCTAssertTrue(pages.canRedo)
        pages.redo()
        XCTAssertEqual([first?.ids.count, second?.ids.count], [1, 1])

        XCTAssertEqual(first?.draw(wave(y: 160)), true)
        pages.undo()
        XCTAssertEqual([first?.ids.count, second?.ids.count], [1, 1])

        // Both leave the screen. History reloads the saved ink on demand.
        pages.release(note.pages[0].id)
        pages.release(note.pages[1].id)
        let secondEvicted = await eventually { second == nil }
        XCTAssertTrue(secondEvicted)
        XCTAssertTrue(pages.canUndo)
        pages.undo()
        let isSaved = await pages.flush()
        XCTAssertTrue(isSaved)
        let stored = [await note.strokes["page 1"]?.count, await note.strokes["page 2"]?.count]
        XCTAssertEqual(stored, [1, 0])
        pages.undo()
        await pages.flush()
        let count = await note.strokes["page 1"]?.count
        XCTAssertEqual(count, 0)
        pages.close()
    }

    func testReleaseDoesNotInterruptLoadingUndoAndFailedOffscreenLoadClears() async throws {
        let bench = try await Bench()
        let note = TestNote(pageCount: 2)
        let pages = bench.makePages(of: note)
        defer { pages.close() }
        weak var first = pages.show(note.pages[0]).session
        let second = pages.show(note.pages[1]).session
        let ready = await eventually { first?.isReady == true && second.isReady }
        XCTAssertTrue(ready)

        XCTAssertEqual(first?.draw(wave(y: 60)), true)
        XCTAssertTrue(second.draw(wave(y: 80)))
        pages.release(note.pages[0].id)
        let evicted = await eventually { first == nil }
        XCTAssertTrue(evicted)

        // Undo page 2, then pause page 1's reload while release runs for it.
        pages.undo()
        await note.hold()
        pages.undo()
        _ = pages.show(note.pages[0])
        pages.release(note.pages[0].id)
        await note.release()
        let saved = await pages.flush()
        XCTAssertTrue(saved)
        XCTAssertFalse(pages.historyError)
        let page1Count = await note.strokes["page 1"]?.count
        XCTAssertEqual(page1Count, 0)

        // Re-apply via redo, switch back to page 2, evict page 1, and fail its reload.
        weak var reloadedFirst = pages.show(note.pages[0]).session
        pages.redo()
        // The offscreen target can have been released since undo finished.
        await pages.flush()
        pages.redo()
        await pages.flush()
        pages.release(note.pages[0].id)
        let evictedAgain = await eventually { reloadedFirst == nil }
        XCTAssertTrue(evictedAgain)
        pages.undo()
        await note.fail(with: .storage("offline"))
        pages.undo()
        await pages.flush()
        XCTAssertTrue(pages.historyError)
        XCTAssertNil(pages.loadError, "Failed offscreen undo reload must not cover visible pages")
    }

    func testRealLibraryInkUndoSurvivesVaultLockAndPaperLoss() async throws {
        let folder = URL.temporaryDirectory.appending(
            path: "EditorPagesVault-\(UUID().uuidString)", directoryHint: .isDirectory
        )
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }

        let library = try RustNoteLibrary(folder: folder)
        let vault = RustNoteVault(workspaceFolder: folder)
        let recovery = try await vault.create(passphrase: Data("Sample1234".utf8), deviceKey: nil)
        let created = try await library.createNote(
            title: "Vault", folderID: nil, template: .blank, inVault: true
        )
        let note = try await library.openNote(id: created.id)
        let bench = try await Bench()
        let pages = bench.makePages(of: note)
        defer { pages.close() }

        let session = pages.show(note.pages[0]).session
        let ready = await eventually { session.isReady }
        XCTAssertTrue(ready)

        XCTAssertTrue(session.draw(wave(y: 60)))
        let initialSaved = await pages.flush()
        XCTAssertTrue(initialSaved)

        var grid = PaperTemplate.blank
        grid.style = .grid
        try await pages.applyTemplate(grid, scope: .currentPage)

        // Lock and unlock the vault with no unsaved ink: Rust drops template history and closes the doc.
        try await vault.lock()
        try await vault.unlock(method: .recovery, secret: recovery)

        // Paper undo reports the lost history and drops dead paper steps so ink undo works next.
        pages.undo()
        await pages.flush()
        XCTAssertTrue(pages.historyError)
        XCTAssertTrue(pages.canUndo)

        pages.undo()
        XCTAssertTrue(session.ids.isEmpty)
        let undoneSaved = await pages.flush()
        XCTAssertTrue(undoneSaved)
        let stored = try await note.strokes(onPage: note.pages[0].id)
        XCTAssertTrue(stored.isEmpty)
    }

    func testRapidScrollBoundsEnginesAndKeepsCurrentPageAcrossLayouts() async throws {
        let bench = try await Bench()
        let note = TestNote(pageCount: 1000)
        let pages = bench.makePages(of: note)
        defer { pages.close() }
        let scroll = PageStackScrollView(pages: pages)
        let delegate = PageScrollView.Coordinator()
        scroll.delegate = delegate
        scroll.frame = CGRect(x: 0, y: 0, width: 768, height: 1200)
        scroll.layoutIfNeeded()
        scroll.zoomScale = scroll.minimumZoomScale
        for index in note.pages.indices {
            scroll.jump(to: index)
            XCTAssertLessThanOrEqual(scroll.visibleCount, PageLayoutEngine.pageLimit)
            if index.isMultiple(of: 10) { await Task.yield() }
        }
        let ready = await eventually { pages.show(note.pages[999]).session.isReady }
        XCTAssertTrue(ready)
        let peak = await pages.engineBudget.peak
        XCTAssertGreaterThan(peak, 0)
        XCTAssertLessThanOrEqual(peak, PageLayoutEngine.pageLimit + 1)

        scroll.jump(to: 501)
        let page = pages.show(note.pages[501])
        for mode in [ViewportMode.horizontalContinuous, .singlePage, .verticalContinuous] {
            scroll.setMode(mode)
            scroll.layoutIfNeeded()
            XCTAssertEqual(scroll.currentIndex, 501)
            XCTAssertTrue(pages.show(note.pages[501]) === page)
        }
        scroll.frame.size = CGSize(width: 1200, height: 768)
        scroll.layoutIfNeeded()
        XCTAssertEqual(scroll.currentIndex, 501)
        scroll.setZoomLocked(true)
        XCTAssertEqual(scroll.pinchGestureRecognizer?.isEnabled, false)
        XCTAssertTrue(scroll.panGestureRecognizer.isEnabled)
        scroll.setZoomLocked(false)
        XCTAssertEqual(scroll.pinchGestureRecognizer?.isEnabled, true)
        scroll.setReading(true)
        XCTAssertEqual(scroll.panGestureRecognizer.minimumNumberOfTouches, 1)
        XCTAssertFalse(page.touchView.isUserInteractionEnabled)
    }

    func testUndoAndRedoRevealOnlyOffscreenChanges() async throws {
        let bench = try await Bench()
        let note = TestNote(pageCount: 3)
        let pages = bench.makePages(of: note)
        defer { pages.close() }
        let scroll = PageStackScrollView(pages: pages)
        scroll.frame = CGRect(x: 0, y: 0, width: 400, height: 200)
        scroll.layoutIfNeeded()
        let first = pages.show(note.pages[0]).session
        let ready = await eventually { first.isReady }
        XCTAssertTrue(ready)
        XCTAssertTrue(first.draw(wave(y: 100)))
        let zoom = scroll.zoomScale
        func scrollTo(_ y: CGFloat) {
            scroll.contentOffset = CGPoint(x: 0, y: y)
            scroll.layoutIfNeeded()
        }
        scrollTo(640)
        pages.undo()
        XCTAssertTrue(first.ids.isEmpty)
        XCTAssertEqual(scroll.contentOffset.y, 0, accuracy: 1)
        scrollTo(640)
        pages.redo()
        XCTAssertEqual(first.ids.count, 1)
        XCTAssertEqual(scroll.contentOffset.y, 0, accuracy: 1)
        scrollTo(40)
        pages.undo()
        XCTAssertEqual(scroll.contentOffset.y, 40, accuracy: 1)
        var paper = PaperTemplate.blank
        paper.style = .grid
        try await pages.applyTemplate(paper, scope: .currentPage)
        scrollTo(640)
        pages.undo()
        await pages.flush()
        XCTAssertEqual(scroll.contentOffset.y, 0, accuracy: 1)
        XCTAssertEqual(scroll.zoomScale, zoom)
    }

    func testPaperAndInkShareOneHistoryAcrossPages() async throws {
        let bench = try await Bench()
        let note = TestNote(pageCount: 2)
        let pages = bench.makePages(of: note)
        defer { pages.close() }
        let first = pages.show(note.pages[0]).session
        let second = pages.show(note.pages[1]).session
        let ready = await eventually { first.isReady && second.isReady }
        XCTAssertTrue(ready)
        var grid = PaperTemplate.blank
        grid.style = .grid
        var ruled = PaperTemplate.blank
        ruled.style = .ruled
        XCTAssertTrue(first.draw(wave(y: 60)))
        try await pages.applyTemplate(grid, scope: .currentPage)
        XCTAssertEqual(pages.notePages.map(\.paper), [grid, nil])
        XCTAssertTrue(second.draw(wave(y: 80)))
        try await pages.applyTemplate(ruled, scope: .allPages)
        XCTAssertEqual(pages.notePages.map(\.paper), [ruled, ruled])

        pages.undo()
        await pages.flush()
        XCTAssertEqual(pages.notePages.map(\.paper), [grid, nil])
        XCTAssertEqual(second.ids.count, 1)
        pages.undo()
        XCTAssertTrue(second.ids.isEmpty)
        pages.undo()
        await pages.flush()
        XCTAssertEqual(pages.notePages.map(\.paper), [nil, nil])
        pages.undo()
        XCTAssertTrue(first.ids.isEmpty)
        XCTAssertFalse(pages.canUndo)
        pages.redo()
        pages.redo()
        await pages.flush()
        XCTAssertEqual(first.ids.count, 1)
        XCTAssertEqual(pages.notePages.map(\.paper), [grid, nil])
        pages.redo()
        pages.redo()
        await pages.flush()
        XCTAssertEqual(second.ids.count, 1)
        XCTAssertEqual(pages.notePages.map(\.paper), [ruled, ruled])
        pages.undo()
        await pages.flush()
        XCTAssertTrue(first.draw(wave(y: 170)))
        XCTAssertFalse(pages.canRedo)
    }

    func testRevisitingAParkedPageUsesUnsavedInkEvenWhenDiskIsUnavailable() async throws {
        let bench = try await Bench()
        let note = TestNote(pageCount: 2)
        let pages = bench.makePages(of: note)
        defer { pages.close() }
        let session = pages.show(note.pages[0]).session
        let loaded = await eventually { session.isReady }
        XCTAssertTrue(loaded)
        await note.fail(with: .storage("full"))
        XCTAssertTrue(session.draw(wave(y: 70)))
        let ids = session.ids
        pages.release(session.page.id)
        let parked = await eventually { !session.isReady && pages.hasSaveFailed }
        XCTAssertTrue(parked)
        let restored = pages.show(note.pages[0]).session
        let shown = await eventually { restored.isReady && restored.picture.count == 1 }
        XCTAssertTrue(shown)
        XCTAssertEqual(restored.ids, ids)
        pages.undo()
        XCTAssertTrue(restored.ids.isEmpty)
        pages.redo()
        await note.fail(with: nil)
        let saved = await pages.flush()
        XCTAssertTrue(saved)
        let stored = await note.stored
        XCTAssertEqual(stored.map(\.id), ids)
    }

    func testMemoryWarningReleasesThePageThatIsAliveOnlyForUndo() async throws {
        let bench = try await Bench()
        let note = TestNote(pageCount: 2)
        let memory = MemoryBudgetGuard(
            readPhysFootprint: { 2 << 30 }, readAvailableMemory: { 64 << 20 }
        )
        let pages = bench.makePages(of: note, memory: memory)
        weak var first = pages.show(note.pages[0]).session
        weak var second = pages.show(note.pages[1]).session
        let isReady = await eventually { first?.isReady == true && second?.isReady == true }
        XCTAssertTrue(isReady)
        await note.fail(with: .storage("full"))
        XCTAssertEqual(first?.draw(wave(y: 60)), true)

        // A page on screen keeps its ink, its undo and its engines.
        await pages.relieveMemory(openWindowCount: 1)
        XCTAssertNotNil(first)
        XCTAssertTrue(pages.canUndo)
        XCTAssertFalse(pages.showsLowMemoryNotice, "There is no other window to close")

        pages.release(note.pages[0].id)
        await pages.relieveMemory(openWindowCount: 1)
        XCTAssertNotNil(first, "Ink that is not on disk must stay")
        XCTAssertTrue(pages.canUndo)

        await note.fail(with: nil)
        XCTAssertEqual(memory.performEviction().invokedHandlerCount, 1)
        let isGone = await eventually { first == nil }
        XCTAssertTrue(isGone, "The page off screen still holds its memory")
        XCTAssertTrue(pages.canUndo)
        pages.undo()
        await pages.flush()
        let undone = await note.strokes["page 1"]?.count
        XCTAssertEqual(undone, 0)
        pages.redo()
        await pages.flush()
        XCTAssertNotNil(second)
        let stored = await note.strokes["page 1"]?.count
        XCTAssertEqual(stored, 1)

        await pages.relieveMemory(openWindowCount: 2)
        XCTAssertTrue(pages.showsLowMemoryNotice)
        pages.showsLowMemoryNotice = false
        await pages.relieveMemory(openWindowCount: 2)
        XCTAssertFalse(pages.showsLowMemoryNotice, "One notice for each open note is enough")
        pages.close()
    }

    func testClosedNoteNoLongerListensForMemoryWarnings() async throws {
        let bench = try await Bench()
        let memory = MemoryBudgetGuard()
        var pages: EditorPages? = bench.makePages(of: TestNote(), memory: memory)
        XCTAssertNotNil(pages)
        XCTAssertEqual(memory.performEviction().invokedHandlerCount, 1)
        pages = nil
        let isGone = await eventually { memory.performEviction().invokedHandlerCount == 0 }
        XCTAssertTrue(isGone)
    }

    func testPerformancePanelSwitchIsInTheSettingsApp() throws {
        let bundle = try XCTUnwrap(Bundle.main.url(forResource: "Settings", withExtension: "bundle"))
        let root = try XCTUnwrap(NSDictionary(contentsOf: bundle.appending(path: "Root.plist")))
        let items = try XCTUnwrap(root["PreferenceSpecifiers"] as? [[String: Any]])
        XCTAssertTrue(items.contains { $0["Key"] as? String == AppHealth.showsPanelKey })
    }

    func testNotesSharePalmRejectionAndKeepFingerHoldFromErasing() async throws {
        let bench = try await Bench()
        let filter = PalmRejectionEngine()
        XCTAssertTrue(filter.mayDraw(source: .finger, contactRadius: 5))
        let notes = [TestNote(), TestNote()]
        let views = notes.map { note in
            bench.makePages(of: note, contactFilter: filter).show(note.pages[0]).touchView
        }
        XCTAssertTrue(views.allSatisfy { $0.contactFilter === filter })
        XCTAssertTrue(views.allSatisfy { $0.options.isHoldToEraseEnabled })
        XCTAssertTrue(views.allSatisfy { !$0.options.allowsFingerHoldToErase })
        XCTAssertFalse(views[0].contactFilter.mayDraw(source: .finger, contactRadius: 100))
        XCTAssertTrue(views[1].contactFilter.mayDraw(source: .finger, contactRadius: 5))
        XCTAssertTrue(views[0].contactFilter.mayDraw(source: .pencil, contactRadius: 1))
        XCTAssertFalse(views[1].contactFilter.mayDraw(source: .finger, contactRadius: 5))
    }

    func testCancelledStrokeLeavesNoTrace() async throws {
        let bench = try await Bench()
        let session = await bench.open(TestNote())
        XCTAssertTrue(session.begin(wave(y: 100)))
        session.inkCancelled()
        XCTAssertEqual(session.ids, [])
        XCTAssertFalse(session.canUndo)
        XCTAssertTrue(session.draw(wave(y: 100)), "the engine must be free again")
        XCTAssertEqual(session.ids.count, 1)
    }

    /// The numbers are those of the Rust test of both gestures.
    func testShapeIsSnappedAndScribbleErasesIt() async throws {
        let bench = try await Bench()
        let session = await bench.open(TestNote())
        let circle = (0...40).map { step -> RawTouchSample in
            let angle = 2 * Double.pi * Double(step) / 40
            return sample(
                x: Float(100 + 40 * cos(angle)), y: Float(100 + 40 * sin(angle)),
                time: Double(step) * 0.004
            )
        }
        XCTAssertTrue(session.draw(circle))
        XCTAssertEqual(session.store.strokes.map(\.shapeFlags), [0], "handwriting must stay as it is")
        session.undo()

        // The pen rests for half a second before it lifts.
        var lift = circle[40]
        lift.timestamp_sec += 0.5
        lift.phase = SamplePhase.ended.rawValue
        XCTAssertTrue(session.draw(circle + [lift]))
        XCTAssertEqual(session.store.strokes.map(\.shapeFlags), [1])

        var scribble: [RawTouchSample] = []
        for pass in 0..<8 {
            for step in 0..<8 {
                let along = 100 * Float(step) / 7
                scribble.append(sample(
                    x: pass % 2 == 0 ? 50 + along : 150 - along, y: 85 + Float(pass) * 4,
                    time: Double(scribble.count) * 0.006
                ))
            }
        }
        let ids = session.ids
        session.scribblesErase = false
        XCTAssertTrue(session.draw(scribble))
        XCTAssertEqual(session.ids.count, 2, "the user can turn scribble-to-erase off")
        session.undo()
        session.scribblesErase = true
        XCTAssertTrue(session.draw(scribble))
        XCTAssertEqual(session.ids, [], "the circle and the scribble must both be gone")
        session.undo()
        XCTAssertEqual(session.ids, ids)
        let isShown = await eventually { session.picture.map(\.id) == ids }
        XCTAssertTrue(isShown)
    }

    func testLateForceUpdateIsIgnored() async throws {
        let bench = try await Bench()
        let session = await bench.open(TestNote())
        XCTAssertTrue(session.draw(wave(y: 100)))
        let before = session.store.strokes.map(contents)
        session.inkForceUpdated(estimationUpdateIndex: 999, force: 1, altitude: 1, azimuth: 0)
        XCTAssertEqual(session.store.strokes.map(contents), before)
        XCTAssertEqual(session.telemetry.snapshot().lateEstimatedForceUpdates, 1)

        XCTAssertTrue(session.begin(wave(y: 160)))
        session.inkForceUpdated(estimationUpdateIndex: 999, force: 1, altitude: 1, azimuth: 0)
        session.end()
        XCTAssertEqual(session.ids.count, 2)
    }

    // MARK: - 3. Eraser

    func testLaserDotHasNoTailAndBothFadeInTheVertexBuffer() throws {
        let ring = try TripleBufferRing<InkRibbonVertex>.makeLiveRibbonRing(device: metalDevice())
        let laser = LaserTrail()
        let samples = line(from: [10, 10], to: [180, 10])
        var dotCount = 0
        for tail in [false, true] {
            var slot = PenSlotKind.laser.makeDefaultSlot(id: "laser")
            slot.laser_tail_enabled = tail
            let config = try XCTUnwrap(SlotBrush.brushConfig(for: slot))
            laser.begin(brush: config, fade: 2)
            samples.withUnsafeBufferPointer { laser.append($0) }
            laser.lift()
            let now = CACurrentMediaTime()
            let frame = try XCTUnwrap(laser.draw(at: now, into: ring))
            guard case .ribbon(let count) = frame.content else { return XCTFail("Missing ribbon") }
            XCTAssertTrue(frame.isLaser)
            if tail {
                XCTAssertGreaterThan(count, dotCount)
            } else {
                dotCount = count
                XCTAssertEqual(ring.activeRawPointer()[0].pos.0, 180, accuracy: 0.01)
            }
            let initial = ring.activeRawPointer()[0].rgba_packed >> 24
            _ = laser.draw(at: now + 1, into: ring)
            let faded = ring.activeRawPointer()[0].rgba_packed >> 24
            XCTAssertGreaterThan(faded, 0)
            XCTAssertLessThan(faded, initial)
        }
    }

    func testLaserFadesWithoutChangingUndoOrSaving() async throws {
        let bench = try await Bench()
        let note = TestNote()
        let session = await bench.open(note)
        session.laserFadeDuration = 0.5
        for tail in [false, true] {
            var slot = PenSlotKind.laser.makeDefaultSlot(id: "laser")
            slot.laser_tail_enabled = tail
            session.brush = try XCTUnwrap(SlotBrush.brushConfig(for: slot))
            XCTAssertTrue(session.draw(wave(y: 120)))
            XCTAssertTrue(session.hasLaser)
            XCTAssertFalse(session.canUndo)
            XCTAssertFalse(session.canRedo)
            XCTAssertTrue(session.ids.isEmpty)
            guard case .saved = session.saveState else { return XCTFail("Laser dirtied the page") }
            let later = CACurrentMediaTime() + 1
            session.frameDriverDidTick(modelTime: later, targetPresentationTime: later, frameInterval: 1 / 120)
            XCTAssertFalse(session.hasLaser)
        }
        await session.flush()
        let saves = await note.saveAttempts
        XCTAssertEqual(saves, 0)
    }

    func testLassoCommitsOnLiftAndUndoesBothCutsTogether() async throws {
        let bench = try await Bench()
        let session = await bench.open(TestNote())
        XCTAssertTrue(session.draw(wave(y: 100)))
        XCTAssertTrue(session.draw(wave(y: 200)))
        let original = session.ids
        let box = [
            sample(x: 150, y: 50, time: 0), sample(x: 250, y: 50, time: 0.1),
            sample(x: 250, y: 250, time: 0.2), sample(x: 150, y: 250, time: 0.3)
        ]
        session.eraser = InkEraser(mode: .lasso)
        XCTAssertTrue(session.begin(box, erasing: true))
        session.tick()
        XCTAssertEqual(session.ids, original)
        session.inkCancelled()
        XCTAssertEqual(session.ids, original)
        XCTAssertTrue(session.draw(box, erasing: true))
        let saved = await session.flush()
        XCTAssertTrue(saved)
        XCTAssertEqual(session.ids.count, 4)
        let split = session.ids
        session.undo()
        XCTAssertEqual(session.ids, original)
        session.redo()
        XCTAssertEqual(session.ids, split)
    }

    func testErasingThroughAStrokeSplitsIt() async throws {
        let bench = try await Bench()
        let note = TestNote()
        let session = await bench.open(note)
        for y in [60, 150, 240] as [Float] {
            XCTAssertTrue(session.draw(wave(y: y)))
        }
        let ids = session.ids
        let original = session.store.strokes[1]

        session.eraser = InkEraser(mode: .partsOfStrokes, radius: 8)
        XCTAssertTrue(session.draw(line(from: [200, 110], to: [200, 190]), erasing: true))
        let pieces = session.store.strokes.dropFirst().dropLast()
        XCTAssertGreaterThanOrEqual(pieces.count, 2)
        XCTAssertEqual(session.ids.first, ids[0], "other strokes keep their place")
        XCTAssertEqual(session.ids.last, ids[2])
        XCTAssertEqual(Set(session.ids).count, session.ids.count)
        for piece in pieces {
            XCTAssertNotEqual(piece.id, original.id)
            XCTAssertNotEqual(piece.id.hi, 0x5350_4C49_5400_0001, "IDs of the engine repeat")
            XCTAssertEqual(brushBytes(piece.brush), brushBytes(original.brush))
            XCTAssertEqual(piece.layerID, original.layerID)
            XCTAssertEqual(piece.createdAtMs, original.createdAtMs)
            XCTAssertTrue(piece.points.allSatisfy { abs($0.x - 200) > 7 }, "ink is left in the gap")
        }
        let afterErasing = session.ids
        let isShown = await eventually { session.picture.map(\.id) == afterErasing }
        XCTAssertTrue(isShown)

        session.undo()
        XCTAssertEqual(session.ids, ids)
        XCTAssertEqual(contents(session.store.strokes[1]), contents(original))
        session.redo()
        XCTAssertEqual(session.ids, afterErasing)

        // The pieces must be known to the engine under their new IDs.
        XCTAssertTrue(session.draw(line(from: [100, 110], to: [100, 190]), erasing: true))
        XCTAssertGreaterThan(session.ids.count, afterErasing.count)
        let isSaved = await session.flush()
        XCTAssertTrue(isSaved)
        let reopened = await bench.open(note)
        XCTAssertEqual(reopened.store.strokes.map(contents), session.store.strokes.map(contents))
    }

    func testWholeStrokesDisappearWhileErasing() async throws {
        let bench = try await Bench()
        let session = await bench.open(TestNote())
        for y in [60, 150, 240] as [Float] {
            XCTAssertTrue(session.draw(wave(y: y)))
        }
        let ids = session.ids
        session.eraser = InkEraser(mode: .wholeStrokes, radius: 8)
        XCTAssertTrue(session.begin(line(from: [200, 20], to: [200, 190]), erasing: true))
        XCTAssertEqual(session.ids, [ids[2]], "before the pen lifts")
        session.end()
        session.undo()
        XCTAssertEqual(session.ids, ids, "one step takes back the whole gesture")

        XCTAssertTrue(session.begin(line(from: [200, 20], to: [200, 280]), erasing: true))
        XCTAssertEqual(session.ids, [])
        session.inkCancelled()
        XCTAssertEqual(session.ids, ids)
        let isShown = await eventually { session.picture.map(\.id) == ids }
        XCTAssertTrue(isShown)
    }

    func testHighlighterEraserSparesTheInk() async throws {
        let bench = try await Bench()
        let session = await bench.open(TestNote())
        XCTAssertTrue(session.draw(wave(y: 150)))
        session.brush = TestBrush.highlighter
        XCTAssertTrue(session.draw(wave(y: 150)))
        let ids = session.ids
        session.eraser = InkEraser(mode: .wholeHighlighterStrokes, radius: 20)
        XCTAssertTrue(session.draw(line(from: [200, 100], to: [200, 200]), erasing: true))
        XCTAssertEqual(session.ids, [ids[0]])
    }

    func testCancelledEraserLeavesNoTrace() async throws {
        let bench = try await Bench()
        let session = await bench.open(TestNote())
        XCTAssertTrue(session.draw(wave(y: 150)))
        let before = session.store.strokes.map(contents)
        session.eraser = InkEraser(mode: .partsOfStrokes, radius: 8)
        XCTAssertTrue(session.begin(line(from: [200, 100], to: [200, 200]), erasing: true))
        session.inkCancelled()
        XCTAssertEqual(session.store.strokes.map(contents), before)

        // The engine must have the whole stroke again, not its pieces.
        session.eraser = InkEraser(mode: .wholeStrokes, radius: 8)
        XCTAssertTrue(session.draw(line(from: [200, 100], to: [200, 200]), erasing: true))
        XCTAssertEqual(session.ids, [])
        session.undo()
        XCTAssertEqual(session.store.strokes.map(contents), before)
    }

    // MARK: - 4. Saving

    func testQuickWritingIsSavedOnce() async throws {
        let bench = try await Bench()
        let note = TestNote()
        let session = await bench.open(note)
        session.saveTiming.pause = .milliseconds(400)
        for y in [40, 80, 120, 160, 200] as [Float] {
            XCTAssertTrue(session.draw(wave(y: y)))
            try await Task.sleep(for: .milliseconds(20))
        }
        let early = await note.saveAttempts
        XCTAssertEqual(early, 0)
        let isSaved = await eventually { session.isSaved }
        XCTAssertTrue(isSaved)
        let attempts = await note.saveAttempts
        XCTAssertEqual(attempts, 1)
        let saved = await note.stored
        XCTAssertEqual(saved.map(\.id), session.ids)

        XCTAssertTrue(session.draw(wave(y: 240)))
        session.undo()
        let isSettled = await eventually { session.isSaved }
        XCTAssertTrue(isSettled)
        let attemptsAfterUndo = await note.saveAttempts
        XCTAssertEqual(attemptsAfterUndo, 1, "the ink is the same as on disk")
    }

    func testLongWritingIsSavedInBetween() async throws {
        let bench = try await Bench()
        let note = TestNote()
        let session = await bench.open(note)
        session.saveTiming.pause = .seconds(60)
        session.saveTiming.longest = .milliseconds(100)
        XCTAssertTrue(session.draw(wave(y: 100)))
        let isSaved = await eventually { session.isSaved }
        XCTAssertTrue(isSaved)
    }

    func testFailedSaveKeepsTheInkAndRetries() async throws {
        let bench = try await Bench()
        let note = TestNote()
        let session = await bench.open(note)
        session.saveTiming.retry = .milliseconds(50)
        XCTAssertTrue(session.draw(wave(y: 100)))
        await note.fail(with: .storage("disk full"))
        let isSaved = await session.flush()
        XCTAssertFalse(isSaved)
        guard case .failed = session.saveState else {
            return XCTFail("the screen must learn about it: \(session.saveState)")
        }
        XCTAssertEqual(session.ids.count, 1)
        var stored = await note.stored
        XCTAssertEqual(stored.count, 0)

        await note.fail(with: nil)
        let isSavedLater = await eventually { session.isSaved }
        XCTAssertTrue(isSavedLater, "nobody tried again")
        stored = await note.stored
        XCTAssertEqual(stored.map(\.id), session.ids)
    }

    /// A save can fail after the ink has reached the disk.
    func testAfterAFailedSaveTheOldInkIsWrittenAgain() async throws {
        let bench = try await Bench()
        let note = TestNote()
        let session = await bench.open(note)
        session.saveTiming.retry = .seconds(60)
        XCTAssertTrue(session.draw(wave(y: 100)))
        await note.fail(with: .storage("disk full"), afterStoring: true)
        let isSaved = await session.flush()
        XCTAssertFalse(isSaved)
        var stored = await note.stored
        XCTAssertEqual(stored.count, 1)

        session.undo()
        XCTAssertEqual(session.ids, [], "the same ink as at the last good save")
        await note.fail(with: nil)
        let isSavedLater = await session.flush()
        XCTAssertTrue(isSavedLater)
        stored = await note.stored
        XCTAssertEqual(stored.count, 0, "the removed stroke is still on disk")

        let attempts = await note.saveAttempts
        await session.flush()
        let attemptsAfterwards = await note.saveAttempts
        XCTAssertEqual(attemptsAfterwards, attempts, "nothing changed, so nothing to save")
    }

    func testNeverTwoSavesAtOnce() async throws {
        let bench = try await Bench()
        let note = TestNote()
        let session = await bench.open(note)
        XCTAssertTrue(session.draw(wave(y: 60)))
        await note.hold()
        let first = Task { await session.flush() }
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertTrue(session.draw(wave(y: 120)))
        let second = Task { await session.flush() }
        let third = Task { await session.flush() }
        try await Task.sleep(for: .milliseconds(50))
        await note.release()
        let results = [await first.value, await second.value, await third.value]
        XCTAssertEqual(results, [true, true, true])
        let mostAtOnce = await note.mostSavesAtOnce
        XCTAssertEqual(mostAtOnce, 1)
        let stored = await note.stored
        XCTAssertEqual(stored.map(\.id), session.ids)
        let attempts = await note.saveAttempts
        XCTAssertEqual(attempts, 2)
    }

    func testLeavingInTheMiddleOfAStrokeKeepsIt() async throws {
        let bench = try await Bench()
        let note = TestNote()
        let session = await bench.open(note)
        XCTAssertTrue(session.begin(wave(y: 100)))
        let isSaved = await session.flush()
        XCTAssertTrue(isSaved)
        let stored = await note.stored
        XCTAssertEqual(stored.count, 1)
        // The touch may still go on for a moment.
        session.move(wave(y: 200))
        session.end()
        XCTAssertEqual(session.ids, stored.map(\.id))
    }

    // MARK: - 5. Buffers

    func testBufferGrowsOnlyWhenItIsTooSmall() throws {
        var scratch = [Int](repeating: 0, count: 4)
        var sizes: [Int] = []
        let count = try fillGrowing(&scratch, blank: 0, limit: 64) { buffer in
            sizes.append(buffer.count)
            guard buffer.count >= 20 else { throw MetalRingError.ffiError(.bufferTooSmall) }
            return 20
        }
        XCTAssertEqual(count, 20)
        XCTAssertEqual(sizes, [4, 8, 16, 32])

        sizes = []
        XCTAssertThrowsError(try fillGrowing(&scratch, blank: 0, limit: 64) { buffer in
            sizes.append(buffer.count)
            throw MetalRingError.ffiError(.outOfMemory)
        }) { XCTAssertEqual($0 as? MetalRingError, .ffiError(.outOfMemory)) }
        XCTAssertEqual(sizes, [32], "a larger buffer cannot help")

        sizes = []
        XCTAssertThrowsError(try fillGrowing(&scratch, blank: 0, limit: 64) { buffer in
            sizes.append(buffer.count)
            throw MetalRingError.ffiError(.bufferTooSmall)
        }) { XCTAssertEqual($0 as? MetalRingError, .ffiError(.bufferTooSmall)) }
        XCTAssertEqual(sizes, [32, 64], "it must end at the limit")
    }

    func testTinyScratchGivesTheSameGeometry() async throws {
        let device = try metalDevice()
        let strokes = TestBrush.all.enumerated().map { index, brush in
            storedStroke(id: UInt64(index + 1), brush: brush, pointCount: 60)
        }
        let normal = await PageInkStore(device: device).makePicture(of: strokes)
        let grown = await PageInkStore(device: device, scratchCapacity: 1).makePicture(of: strokes)
        XCTAssertEqual(normal.strokes.count, strokes.count)
        XCTAssertEqual(grown.strokes.map(geometryContents), normal.strokes.map(geometryContents))
        XCTAssertFalse(normal.changedRect.isNull)
    }

    /// The engine has no room for a stroke this long.
    func testStrokeThatIsTooLongIsKeptButNotDrawn() async throws {
        let device = try metalDevice()
        let short = storedStroke(id: 1, brush: TestBrush.pen, pointCount: 60)
        let long = storedStroke(id: 2, brush: TestBrush.pen, pointCount: 40_000)
        let store = PageInkStore(device: device)
        store.load([long, short])
        for _ in 0..<2 {
            let picture = await store.makePicture(of: store.strokes)
            XCTAssertEqual(picture.strokes.map(\.id), [short.id])
        }
        XCTAssertEqual(store.strokes.map(\.id), [long.id, short.id])
    }

    // MARK: - 6. Screen

    /// A pencil stroke soon has more stamps than the engine can hold.
    func testLongPencilStrokeGoesOn() async throws {
        let bench = try await Bench()
        let session = await bench.open(TestNote())
        _ = try await bench.show(session)
        session.brush = TestBrush.pencil
        // Long slow loops, about 7000 points of path.
        let path = (0..<3000).map { step -> RawTouchSample in
            let angle = Double(step) * 0.03
            return sample(
                x: Float(200 + 80 * cos(angle) + Double(step) * 0.02),
                y: Float(150 + 80 * sin(angle)), time: Double(step) / 240
            )
        }
        XCTAssertTrue(session.begin(Array(path[..<10])))
        for start in stride(from: 10, to: path.count, by: 30) {
            session.move(Array(path[start..<min(start + 30, path.count)]))
            session.tick()
            try await Task.sleep(for: .milliseconds(4))
        }
        session.end()
        XCTAssertGreaterThan(session.ids.count, 1)
        let isDrawn = await eventually { session.picture.map(\.id) == session.ids }
        XCTAssertTrue(isDrawn, "\(session.picture.count) of \(session.ids.count) parts are drawn")
        session.undo()
        XCTAssertEqual(session.ids, [], "it was one stroke for the user")
    }

    func testLiveFinishedAndReopenedLookTheSame() async throws {
        let bench = try await Bench()
        let note = TestNote()
        let session = await bench.open(note)
        let page = try await bench.show(session)
        for (index, brush) in TestBrush.all.dropFirst().enumerated() {
            session.brush = brush
            XCTAssertTrue(session.draw(wave(y: 110 + Float(index) * 60)))
        }
        session.brush = TestBrush.pen
        XCTAssertTrue(session.begin(wave(y: 50)))
        // Draws the only frame as soon as the canvas has collected the finished ink. The picture of
        // that ink must not reach the screen after the frame and wipe the live stroke off it.
        let end = ContinuousClock.now + .seconds(20)
        while session.telemetry.snapshot().penDownFrames == 0, ContinuousClock.now < end {
            session.tick()
            await Task.yield()
        }
        XCTAssertGreaterThan(session.telemetry.snapshot().penDownFrames, 0, "no live frame")
        await bench.settle(page)
        // A slow computer shows the frame late. Nothing draws another one, so a live stroke that
        // was wiped off the screen stays away and still fails the comparison below.
        var live = bench.snapshot(of: page)
        var waits = 0
        while try inkPixels(of: live, darkerThan: 60).count < 3_000, waits < 20 {
            waits += 1
            try await Task.sleep(for: .milliseconds(250))
            live = bench.snapshot(of: page)
        }
        if waits > 0 {
            let base = String(describing: page.canvas?.showsBase)
            print("LIVE-FRAME-LATE waits=\(waits) showsBase=\(base) settled=\(page.isSettled)")
        }

        session.end()
        let isDrawn = await eventually { session.picture.count == 4 }
        XCTAssertTrue(isDrawn)
        await bench.settle(page)
        let finished = bench.snapshot(of: page)

        let isSaved = await session.flush()
        XCTAssertTrue(isSaved)
        let reopened = await bench.open(note)
        let newPage = try await bench.show(reopened)
        let isDrawnAgain = await eventually { reopened.picture.count == 4 }
        XCTAssertTrue(isDrawnAgain)
        await bench.settle(newPage)
        let opened = bench.snapshot(of: newPage)

        attach([live, finished, opened], name: "editor-live-finished-reopened")
        let ink = try inkPixels(of: finished)
        XCTAssertGreaterThan(ink.count, 2_000, "there is hardly any ink")
        XCTAssertLessThan(
            try inkPixels(of: live).symmetricDifference(ink).count, ink.count / 20,
            "ink moved when the pen lifted"
        )
        XCTAssertLessThan(
            try inkPixels(of: opened).symmetricDifference(ink).count, ink.count / 100,
            "the reopened page looks different"
        )
    }

    /// Quick writing: every stroke starts while the canvas still collects the ink before it.
    func testLiveStrokeStaysOnScreenAfterQuickStrokes() async throws {
        for round in 1...5 {
            let bench = try await Bench()
            let session = await bench.open(TestNote())
            let page = try await bench.show(session)
            session.brush = TestBrush.pen
            XCTAssertTrue(session.draw(wave(y: 200)))
            XCTAssertTrue(session.begin(wave(y: 50)))
            let end = ContinuousClock.now + .seconds(20)
            while session.telemetry.snapshot().penDownFrames == 0, ContinuousClock.now < end {
                session.tick()
                await Task.yield()
            }
            await bench.settle(page)
            let live = try inkPixels(of: bench.snapshot(of: page), darkerThan: 60).count
            session.end()
            let isDrawn = await eventually { session.picture.count == 2 }
            XCTAssertTrue(isDrawn)
            await bench.settle(page)
            let finished = try inkPixels(of: bench.snapshot(of: page), darkerThan: 60).count
            XCTAssertGreaterThan(live, finished * 9 / 10, "round \(round): the live stroke is gone")
            session.close()
        }
    }

    func testPicturesOfTheEraser() async throws {
        let bench = try await Bench()
        let session = await bench.open(TestNote())
        let page = try await bench.show(session)
        for (index, brush) in TestBrush.all.enumerated() {
            session.brush = brush
            XCTAssertTrue(session.draw(wave(y: 50 + Float(index) * 60)))
        }
        await bench.settle(page)
        session.eraser = InkEraser(mode: .partsOfStrokes, radius: 14)
        XCTAssertTrue(session.begin(line(from: [200, 10], to: [200, 290]), erasing: true))
        // The preview needs a picture of the finished ink first.
        for _ in 0..<30 {
            session.tick()
            try await Task.sleep(for: .milliseconds(16))
        }
        let preview = bench.snapshot(of: page)
        session.end()
        let isDrawn = await eventually { session.picture.map(\.id) == session.ids }
        XCTAssertTrue(isDrawn)
        await bench.settle(page)
        let erased = bench.snapshot(of: page)
        session.undo()
        try await Task.sleep(for: .milliseconds(100))
        await bench.settle(page)
        let undone = bench.snapshot(of: page)
        attach([preview, erased, undone], name: "editor-eraser-preview-result-undo")
    }

    private func attach(_ images: [UIImage], name: String) {
        let size = images.first?.size ?? .zero
        let gap: CGFloat = 8
        let width = CGFloat(images.count) * (size.width + gap) - gap
        let sheet = UIGraphicsImageRenderer(size: CGSize(width: width, height: size.height)).image {
            UIColor.gray.setFill()
            $0.fill(CGRect(x: 0, y: 0, width: width, height: size.height))
            for (index, image) in images.enumerated() {
                image.draw(at: CGPoint(x: CGFloat(index) * (size.width + gap), y: 0))
            }
        }
        let attachment = XCTAttachment(image: sheet)
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }

    /// Indices of all pixels that are darker than the white paper.
    private func inkPixels(of image: UIImage, darkerThan limit: UInt8 = 230) throws -> Set<Int> {
        let picture = try XCTUnwrap(image.cgImage)
        let width = picture.width
        let height = picture.height
        var bytes = [UInt8](repeating: 0, count: width * height)
        bytes.withUnsafeMutableBytes { buffer in
            let context = CGContext(
                data: buffer.baseAddress, width: width, height: height, bitsPerComponent: 8,
                bytesPerRow: width, space: CGColorSpaceCreateDeviceGray(),
                bitmapInfo: CGImageAlphaInfo.none.rawValue
            )
            XCTAssertNotNil(context)
            context?.draw(picture, in: CGRect(x: 0, y: 0, width: width, height: height))
        }
        return Set(bytes.indices.filter { bytes[$0] < limit })
    }
}

// MARK: - Input

private func sample(x: Float, y: Float, time: Double) -> RawTouchSample {
    RawTouchSample(
        x: x, y: y, force: 0.5, altitude: 1.2, azimuth: 0.3, roll_angle: 0, timestamp_sec: 1 + time,
        estimation_update_index: 0, phase: 1, input_kind: 0, flags: 0, zoom_scale: 1
    )
}

/// Loops like handwriting, from x = 40 to 360: no shape and no scribble.
private func wave(y: Float) -> [RawTouchSample] {
    (0...160).map { step in
        let t = Float(step) / 160
        return sample(
            x: 40 + 320 * t + 8 * sin(t * 40), y: y + 14 * cos(t * 40), time: Double(step) / 240
        )
    }
}

private func line(from start: SIMD2<Float>, to end: SIMD2<Float>) -> [RawTouchSample] {
    (0...20).map { step in
        let point = start + (end - start) * (Float(step) / 20)
        return sample(x: point.x, y: point.y, time: Double(step) / 240)
    }
}

private func storedStroke(id: UInt64, brush: BrushConfigC, pointCount: Int) -> StoredStroke {
    let points = (0..<pointCount).map { index in
        StrokePoint(
            x: 20 + Float(index % 300), y: 100 + 20 * sin(Float(index) * 0.2),
            width: brush.base_width, force: 0.5, tilt_packed: 0, dt_micros: 4_000
        )
    }
    return StoredStroke(
        id: StrokeID(lo: id, hi: 7), layerID: 1, brush: brush, points: points, createdAtMs: 1
    )
}

private enum TestBrush {
    static let pen = BrushConfigC.defaultPen
    static let pencil = make(kind: 4, rotation: 1, width: 4, rgba: 0xFF34_3030, spacing: 0.18)
    static let watercolour = make(kind: 6, rotation: 4, width: 14, rgba: 0xFFD4_6820, spacing: 0.25)
    static let highlighter = make(kind: 5, rotation: 0, width: 16, rgba: 0xFF00_80FF, spacing: 0.18)
    static let all = [pen, pencil, watercolour, highlighter]

    private static func make(
        kind: UInt8, rotation: UInt8, width: Float, rgba: UInt32, spacing: Float
    ) -> BrushConfigC {
        BrushConfigC(
            brush_kind: kind, width_source: kind == 5 ? 0 : 1, nib_rule: 0, rotation_mode: rotation,
            base_width: width, min_width_mul: 1, max_width_mul: 1, nib_angle_rad: .pi / 2,
            nib_thin: 0.6, streamline: 0.25, opacity: kind == 5 ? 0.5 : 1, rgba_packed: rgba,
            stamp_spacing: spacing, flags: 0, reserved: 0
        )
    }
}

@MainActor
private extension EditorSession {
    var ids: [StrokeID] { store.strokes.map(\.id) }

    /// Everything the tiles would draw, in the order of `ids`.
    var picture: [StrokeGeometry] {
        let drawn = InkPlane.allCases.flatMap { store.strokes(in: .infinite, plane: $0) }
        let order = ids
        return drawn.sorted {
            (order.firstIndex(of: $0.id) ?? 0) < (order.firstIndex(of: $1.id) ?? 0)
        }
    }

    var isReady: Bool {
        if case .ready = loadState { true } else { false }
    }

    var isSaved: Bool {
        if case .saved = saveState { true } else { false }
    }

    func draw(_ samples: [RawTouchSample], erasing: Bool = false) -> Bool {
        guard begin(samples, erasing: erasing) else { return false }
        end()
        return true
    }

    /// Sends all samples but leaves the pen down.
    func begin(_ samples: [RawTouchSample], erasing: Bool = false) -> Bool {
        var first = Array(samples.prefix(1))
        first[0].phase = 0
        let isAccepted = first.withUnsafeBufferPointer {
            inkBegan($0, source: .pencil, erasing: erasing)
        }
        guard isAccepted else { return false }
        move(Array(samples.dropFirst()))
        return true
    }

    func move(_ samples: [RawTouchSample]) {
        for start in stride(from: 0, to: samples.count, by: 4) {
            Array(samples[start..<min(start + 4, samples.count)]).withUnsafeBufferPointer {
                inkMoved($0, predicted: UnsafeBufferPointer(start: nil, count: 0))
            }
        }
    }

    func end() {
        inkEnded(UnsafeBufferPointer(start: nil, count: 0))
    }

    func tick() {
        let now = CACurrentMediaTime()
        frameDriverDidTick(
            modelTime: now, targetPresentationTime: now + 1.0 / 120, frameInterval: 1.0 / 120
        )
    }
}

// MARK: - Comparing

private struct StrokeContents: Equatable {
    let id: StrokeID
    let layerID: UInt32
    let createdAtMs: Int64
    let shapeFlags: UInt8
    let brush: [UInt8]
    let points: [UInt8]
}

private func contents(_ stroke: StoredStroke) -> StrokeContents {
    StrokeContents(
        id: stroke.id, layerID: stroke.layerID, createdAtMs: stroke.createdAtMs,
        shapeFlags: stroke.shapeFlags, brush: brushBytes(stroke.brush),
        points: stroke.points.withUnsafeBytes { Array($0) }
    )
}

private func brushBytes(_ brush: BrushConfigC) -> [UInt8] {
    withUnsafeBytes(of: brush) { Array($0) }
}

private struct GeometryContents: Equatable {
    let id: StrokeID
    let role: InkStrokeRole
    let content: StrokeGeometry.Content
    let bounds: CGRect
    let bytes: Data
}

private func geometryContents(_ geometry: StrokeGeometry) -> GeometryContents {
    GeometryContents(
        id: geometry.id, role: geometry.role, content: geometry.content, bounds: geometry.bounds,
        bytes: Data(bytes: geometry.buffer.contents(), count: geometry.buffer.length)
    )
}

// MARK: - Surroundings

/// Waits up to ten seconds.
@MainActor
private func eventually(_ condition: () -> Bool) async -> Bool {
    let end = ContinuousClock.now + .seconds(10)
    while ContinuousClock.now < end {
        if condition() { return true }
        try? await Task.sleep(for: .milliseconds(10))
    }
    return condition()
}

private func metalDevice() throws -> any MTLDevice {
    guard let device = MTLCreateSystemDefaultDevice() else {
        throw XCTSkip("No Metal GPU device available on host")
    }
    return device
}

/// Pages in memory. Failures and waiting apply to loading and saving alike.
private actor TestNote: PaperNoteDocument {
    private var templates: [[NotePage]] = []
    private var future: [[NotePage]] = []

    func setPaper(_ paper: PaperTemplate, scope: PaperTemplateScope, onPage id: String) throws -> [NotePage] {
        let next = (templates.last ?? pages).map { page in
            page.id == id || scope == .allPages ? NotePage(id: page.id, size: page.size, paper: paper) : page
        }
        templates.append(next)
        future.removeAll()
        return next
    }

    func stepPaper(redo: Bool) throws -> [NotePage] {
        if redo {
            guard let next = future.popLast() else { throw NoteLibraryError.notFound }
            templates.append(next)
        } else {
            guard let previous = templates.popLast() else { throw NoteLibraryError.notFound }
            future.append(previous)
        }
        return templates.last ?? pages
    }

    static let pageSize = CGSize(width: 400, height: 300)

    nonisolated let id = "note"
    nonisolated let pages: [NotePage]

    /// By page ID.
    private(set) var strokes: [String: [StoredStroke]] = [:]
    /// The ink of the first page.
    var stored: [StoredStroke] { strokes[pages[0].id] ?? [] }
    private(set) var saveAttempts = 0
    private(set) var mostSavesAtOnce = 0
    private var savesRunning = 0
    private var failure: NoteLibraryError?
    private var failsAfterStoring = false
    private var isHeld = false
    private var waiting: [CheckedContinuation<Void, Never>] = []

    init(pageCount: Int = 1) {
        pages = (1...pageCount).map { NotePage(id: "page \($0)", size: TestNote.pageSize) }
    }

    func fail(with error: NoteLibraryError?, afterStoring: Bool = false) {
        failure = error
        failsAfterStoring = afterStoring
    }

    func hold() {
        isHeld = true
    }

    func release() {
        isHeld = false
        let resumed = waiting
        waiting = []
        for continuation in resumed {
            continuation.resume()
        }
    }

    func strokes(onPage pageID: String) async throws -> [StoredStroke] {
        await waitUntilReleased()
        if let failure { throw failure }
        return strokes[pageID] ?? []
    }

    func save(_ strokes: [StoredStroke], onPage pageID: String) async throws {
        saveAttempts += 1
        savesRunning += 1
        mostSavesAtOnce = max(mostSavesAtOnce, savesRunning)
        defer { savesRunning -= 1 }
        await waitUntilReleased()
        if let failure, !failsAfterStoring { throw failure }
        self.strokes[pageID] = strokes
        if let failure { throw failure }
    }

    private func waitUntilReleased() async {
        guard isHeld else { return }
        await withCheckedContinuation { waiting.append($0) }
    }
}

/// The shared Metal objects and a window for pages.
@MainActor
private final class Bench {
    /// Lives longer than the bench, which a test may let go before its last picture.
    private static var window: UIWindow?

    private let resources: CanvasResources

    init() async throws {
        let device = try metalDevice()
        let context = try MetalDeviceContext(
            device: device, shaderBundle: Bundle(for: MetalDeviceContext.self)
        )
        let tips = try BrushTipAtlas(device: device)
        resources = try CanvasResources(
            context: context, renderer: StrokeRenderer(context: context, tips: tips), tips: tips,
            frames: FrameSynchronizer(), census: CanvasCensus()
        )
    }

    func makeSession(_ note: TestNote) -> EditorSession {
        EditorSession(document: note, page: note.pages[0], resources: resources)
    }

    func makePages(
        of note: any NoteDocument, contactFilter: PalmRejectionEngine = PalmRejectionEngine(),
        memory: MemoryBudgetGuard = MemoryBudgetGuard()
    ) -> EditorPages {
        EditorPages(
            document: note, resources: resources, contactFilter: contactFilter, memory: memory
        )
    }

    func open(_ note: TestNote) async -> EditorSession {
        let session = makeSession(note)
        session.open()
        let isReady = await eventually { session.isReady }
        XCTAssertTrue(isReady, "\(session.loadState)")
        return session
    }

    // MARK: Pages on screen

    /// Takes the page shown before off the screen.
    func show(_ session: EditorSession) async throws -> PageCanvasView {
        let window = try await makeWindow()
        let page = PageCanvasView(resources: resources)
        window.rootViewController?.view.subviews.forEach { $0.removeFromSuperview() }
        window.rootViewController?.view.addSubview(page)
        session.attach(to: page)
        page.center = CGPoint(x: window.bounds.midX, y: window.bounds.midY)
        page.isVisible = true
        page.setViewport(visibleRect: page.bounds, zoom: 1)
        return page
    }

    /// Waits until the tiles are ready and on screen.
    func settle(_ page: PageCanvasView) async {
        try? await Task.sleep(for: .milliseconds(100))
        _ = await eventually { page.isSettled }
        try? await Task.sleep(for: .milliseconds(200))
    }

    func snapshot(of page: PageCanvasView) -> UIImage {
        guard let window = page.window else { return UIImage() }
        let frame = page.convert(page.bounds, to: window)
        return UIGraphicsImageRenderer(bounds: frame).image { _ in
            _ = window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
        }
    }

    private func makeWindow() async throws -> UIWindow {
        if let window = Self.window { return window }
        func findScene() -> UIWindowScene? {
            UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        }
        _ = await eventually { findScene() != nil }
        guard let scene = findScene() else {
            throw XCTSkip("No window scene in the test host")
        }
        let window = UIWindow(windowScene: scene)
        window.rootViewController = UIViewController()
        window.isHidden = false
        Self.window = window
        return window
    }
}
