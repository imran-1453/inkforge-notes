import CoreGraphics
import Foundation
import InkCoreFFI
import Metal
import SwiftUI
import UIKit
import XCTest
@testable import InkForgeApp

@MainActor
final class EditorToolsTests: XCTestCase {
    // MARK: - Load & Save

    func testLoadAndSaveThroughSharedSQLiteStore() async throws {
        let folder = URL.temporaryDirectory.appending(
            path: "EditorTools \(UUID().uuidString)", directoryHint: .isDirectory
        )
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let storage = try AppearanceStorage(folder: folder)
        let appearance = AppearanceSettings(config: await storage.load(), storage: storage)
        let tools = EditorTools(loaded: await EditorTools.load(from: storage), storage: storage)
        tools.saveDebounce = .milliseconds(20)

        XCTAssertEqual(tools.toolbar.style, .floating)
        XCTAssertEqual(tools.penCase.activeSlot.slot_id, "slot-fountain-black")
        XCTAssertTrue(tools.penCase.slots.contains { $0.tool_kind == PenSlotKind.lasso.rawValue })
        XCTAssertFalse(EditorTools.supportedToolKinds.contains(.lasso))
        XCTAssertTrue(EditorTools.supportedToolKinds.contains(.laser))
        XCTAssertFalse(EditorTools.supportedToolKinds.contains(.maskingTape))
        XCTAssertFalse(EditorTools.supportedToolKinds.contains(.ruler))

        tools.toolbar.setStyle(.topSticky)
        tools.toolbar.setDockEdge(.bottom)
        XCTAssertTrue(tools.penCase.selectSlot(id: "slot-ballpoint-blue"))
        XCTAssertTrue(tools.penCase.setThickness(4.2, presetIndex: 2))
        let red = InkPackedColor.packBytes(220, 38, 38)
        XCTAssertTrue(tools.penCase.setColor(rgbaPacked: red))
        XCTAssertTrue(tools.penCase.setEraserMode(.precision))
        XCTAssertTrue(tools.penCase.setEraserRadius(32))
        let paletteID = try XCTUnwrap(tools.palettes.createPalette(name: "Exam"))
        XCTAssertTrue(tools.palettes.setActivePalette(id: paletteID, for: .ballpoint))
        XCTAssertTrue(tools.palettes.addColor(red, for: .ballpoint))
        XCTAssertEqual(tools.penCase.activeQuickColors, [red])

        appearance.config.color_scheme = "dark"
        appearance.save { XCTFail("Unexpected appearance save failure: \($0)") }
        await appearance.waitForSaves()
        await tools.flush()

        let reopenedStorage = try AppearanceStorage(folder: folder)
        let reopenedAppearance = await reopenedStorage.load()
        let reopenedTools = EditorTools(
            loaded: await EditorTools.load(from: reopenedStorage), storage: reopenedStorage
        )
        XCTAssertEqual(reopenedAppearance.color_scheme, "dark")
        XCTAssertEqual(reopenedTools.toolbar.style, .topSticky)
        XCTAssertEqual(reopenedTools.toolbar.dockEdge, .bottom)
        XCTAssertEqual(reopenedTools.penCase.activeSlot.slot_id, "slot-ballpoint-blue")
        XCTAssertEqual(reopenedTools.penCase.activeSlot.base_width_pt, 4.2, accuracy: 0.01)
        XCTAssertEqual(reopenedTools.penCase.activeSlot.rgba_packed, red)
        XCTAssertEqual(reopenedTools.penCase.activeEraserMode, .precision)
        XCTAssertEqual(reopenedTools.penCase.eraserPreferences.radius_pt, 32, accuracy: 0.01)
        XCTAssertEqual(reopenedTools.palettes.activePalette(for: .ballpoint)?.id, paletteID)
        XCTAssertEqual(reopenedTools.penCase.activeQuickColors, [red])
        XCTAssertTrue(
            reopenedTools.penCase.slots.contains { $0.tool_kind == PenSlotKind.lasso.rawValue },
            "Hidden tools must stay in the stored pen case"
        )
    }

    func testWorkspaceToolSettingsApplyImmediatelyAndKeepLaterEditorChanges() async {
        let store = MockPreferencesStore()
        let tools = EditorTools(storage: store)
        tools.saveDebounce = .seconds(60)
        let workspace = WorkspaceViewModel(library: InMemoryNoteLibrary(), tools: tools)
        let settings = PenCaseSettingsForm(tools: workspace.tools)

        settings.toolbarStyle.wrappedValue = .topSticky
        settings.eraserMode.wrappedValue = .lasso
        XCTAssertEqual(tools.toolbar.style, .topSticky)
        XCTAssertEqual(tools.activeTool.eraser.mode, .lasso)
        XCTAssertTrue(tools.activeTool.touchOptions.usesLassoEraser)

        await tools.flush()
        let firstWrites = await store.writes.map(\.key)
        XCTAssertEqual(firstWrites, [InkPreferenceKey.toolbarLayout, InkPreferenceKey.eraserPrefs])

        await store.clearWrites()
        tools.toolbar.setStyle(.floating)
        tools.penCase.setEraserMode(.precision)

        XCTAssertEqual(settings.toolbarStyle.wrappedValue, .floating)
        XCTAssertEqual(settings.eraserMode.wrappedValue, .precision)
        settings.showFloatingQuickStrip.wrappedValue = false
        settings.holdToErase.wrappedValue = false

        await tools.flush()
        let laterWrites = await store.writes.map(\.key)
        XCTAssertEqual(laterWrites, [InkPreferenceKey.toolbarLayout, InkPreferenceKey.eraserPrefs])
        let saved = await EditorTools.load(from: store)
        XCTAssertEqual(saved.toolbar?.style, ToolbarStyle.floating.rawValue)
        XCTAssertEqual(saved.toolbar?.floating_quick_extension_expanded, false)
        XCTAssertEqual(saved.eraser?.mode, EraserMode.precision.rawValue)
        XCTAssertEqual(saved.eraser?.hold_to_erase_enabled, false)
    }

    // MARK: - Damaged Values

    func testDamagedValuesGiveDefaultsAndAreNotOverwrittenUntilChanged() async throws {
        let store = MockPreferencesStore(initial: [
            InkPreferenceKey.toolbarLayout: "{broken",
            InkPreferenceKey.penCase: #"{"schema_version":0,"slots":[]}"#,
            InkPreferenceKey.eraserPrefs: #"{"schema_version":1,"mode":"bogus","radius_pt":-5}"#,
            InkPreferenceKey.paletteLibrary: "not json at all",
        ])

        let tools = EditorTools(loaded: await EditorTools.load(from: store), storage: store)
        tools.saveDebounce = .milliseconds(20)
        await tools.flush()

        XCTAssertEqual(tools.toolbar.payload, ToolbarModel.defaultPayload())
        XCTAssertEqual(tools.penCase.payload, PenCaseModel.defaultPayload())
        XCTAssertEqual(tools.penCase.eraserPreferences, PenCaseModel.defaultEraserPreferences())
        XCTAssertEqual(tools.palettes.library, .factory)
        let initialWrites = await store.writes
        XCTAssertTrue(initialWrites.isEmpty, "Damaged values must not be overwritten on load")

        // Changing only the toolbar leaves the other damaged keys untouched.
        tools.toolbar.setStyle(.topSticky)
        await tools.flush()
        let writes = await store.writes
        XCTAssertEqual(writes.map(\.key), [InkPreferenceKey.toolbarLayout])
        let penCaseRaw = await store.rawValue(forKey: InkPreferenceKey.penCase)
        XCTAssertEqual(penCaseRaw, #"{"schema_version":0,"slots":[]}"#)
    }

    func testStoredUnsupportedActiveSlotFallsBackWithoutDeletingOrWriting() async throws {
        var payload = PenCaseModel.defaultPayload()
        payload.active_slot_id = "slot-lasso"
        let json = String(decoding: try JSONEncoder().encode(payload), as: UTF8.self)
        let store = MockPreferencesStore(initial: [InkPreferenceKey.penCase: json])

        let tools = EditorTools(loaded: await EditorTools.load(from: store), storage: store)
        await tools.flush()

        XCTAssertTrue(EditorTools.supportedToolKinds.contains(tools.penCase.activeKind))
        XCTAssertTrue(tools.penCase.slots.contains { $0.slot_id == "slot-lasso" })
        let writes = await store.writes
        XCTAssertTrue(writes.isEmpty, "Fallback selection must not overwrite storage")
    }

    // MARK: - Combined & Ordered Saves

    func testRapidSliderSavesAreCombinedOffMainThreadAndFlushedOnBackground() async throws {
        let store = MockPreferencesStore()
        let center = NotificationCenter()
        let tools = EditorTools(
            loaded: await EditorTools.load(from: store),
            storage: store,
            notificationCenter: center
        )
        tools.saveDebounce = .milliseconds(80)

        for step in 1...30 {
            _ = tools.penCase.setThickness(1.0 + Float(step) * 0.2)
        }
        try await Task.sleep(for: .milliseconds(220))
        await tools.flush()

        let sliderWrites = await store.writes
        XCTAssertEqual(sliderWrites.count, 1, "Rapid slider moves must combine into one write")
        XCTAssertEqual(sliderWrites.first?.key, InkPreferenceKey.penCase)
        XCTAssertTrue(sliderWrites.allSatisfy { !$0.wasMainThread }, "Saves must run off the main thread")
        let savedCase = try JSONDecoder().decode(
            CustomPenCasePayload.self, from: Data(try XCTUnwrap(sliderWrites.first?.json.utf8))
        )
        XCTAssertEqual(savedCase.slots[0].base_width_pt, 7.0, accuracy: 0.01)

        // Cross-key order is preserved.
        await store.clearWrites()
        tools.toolbar.setDockEdge(.leading)
        _ = tools.penCase.setEraserMode(.precision)
        _ = tools.palettes.createPalette(name: "Notes")
        await tools.flush()
        let orderedKeys = await store.writes.map(\.key)
        XCTAssertEqual(
            orderedKeys,
            [InkPreferenceKey.toolbarLayout, InkPreferenceKey.eraserPrefs, InkPreferenceKey.paletteLibrary]
        )

        // Leaving foreground flushes pending work without waiting for a long debounce timer.
        await store.clearWrites()
        tools.saveDebounce = .seconds(60)
        tools.toolbar.setPenCaseCollapsed(true)
        center.post(name: UIApplication.willResignActiveNotification, object: nil)
        let flushed = await eventually {
            await store.writes.contains { $0.key == InkPreferenceKey.toolbarLayout }
        }
        XCTAssertTrue(flushed, "Leaving foreground must flush pending changes")
    }

    // MARK: - Auto-Deselect & Page Sync

    func testAutoDeselectAndLatePagesReceiveCurrentToolWithoutDisturbingRunningStroke() async throws {
        let resources = try makeCanvasResources()
        let document = StubDocument(pageCount: 2)
        let tools = EditorTools()
        let pages = EditorPages(
            document: document, resources: resources, contactFilter: PalmRejectionEngine(), tools: tools
        )
        defer { pages.close() }

        let page1 = pages.show(document.pages[0])
        XCTAssertEqual(page1.session.brush.brush_kind, 0)
        XCTAssertFalse(page1.touchView.options.isEraserSelected)
        XCTAssertTrue(page1.touchView.options.isHoldToEraseEnabled)

        XCTAssertTrue(tools.penCase.selectSlot(id: "slot-ballpoint-blue"))
        XCTAssertTrue(tools.penCase.setAutoDeselectAfterUse(true))
        XCTAssertTrue(tools.penCase.setHoldToEraseSensitivity(75))
        XCTAssertTrue(tools.penCase.setHoldToEraseEnabled(false))
        XCTAssertTrue(tools.penCase.switchToEraser())
        XCTAssertTrue(tools.penCase.setEraserMode(.precision))
        XCTAssertTrue(tools.penCase.setEraserRadius(28))

        XCTAssertTrue(page1.touchView.options.isEraserSelected)
        XCTAssertTrue(page1.touchView.options.isOneShotEraser)
        XCTAssertFalse(page1.touchView.options.isHoldToEraseEnabled)
        XCTAssertEqual(page1.touchView.options.holdToEraseSensitivity, 75)
        XCTAssertEqual(page1.session.eraser, InkEraser(mode: .partsOfStrokes, radius: 28))

        // Finishing one eraser stroke returns to the previous writing pen.
        page1.touchView.onOneShotEraserUsed?()
        XCTAssertEqual(tools.penCase.activeSlot.slot_id, "slot-ballpoint-blue")
        XCTAssertFalse(page1.touchView.options.isEraserSelected)
        XCTAssertEqual(page1.session.brush.brush_kind, 1)

        // A page shown later starts with the current tool and options.
        XCTAssertTrue(tools.penCase.selectSlot(id: "slot-highlighter-yellow"))
        XCTAssertTrue(tools.penCase.setThickness(20))
        let page2 = pages.show(document.pages[1])
        XCTAssertEqual(page2.session.brush.brush_kind, 5)
        XCTAssertEqual(page2.session.brush.base_width, 20, accuracy: 0.01)
        XCTAssertEqual(page2.session.eraser, InkEraser(mode: .partsOfStrokes, radius: 28))
        XCTAssertFalse(page2.touchView.options.isHoldToEraseEnabled)
        XCTAssertEqual(page2.touchView.options.holdToEraseSensitivity, 75)
        XCTAssertNotNil(page2.touchView.onOneShotEraserUsed)
        XCTAssertTrue(tools.penCase.setHoldToEraseEnabled(true))
        XCTAssertTrue(page1.session.scribblesErase)
        tools.penCase.setScribbleToEraseEnabled(false)
        for page in [page1, page2] {
            XCTAssertFalse(page.session.scribblesErase)
            XCTAssertTrue(page.touchView.options.isHoldToEraseEnabled)
            XCTAssertFalse(page.touchView.options.allowsFingerHoldToErase)
        }

        // Switching tools during a running stroke keeps that stroke intact and applies to the next.
        let isReady = await eventually {
            if case .ready = page1.session.loadState { true } else { false }
        }
        XCTAssertTrue(isReady)
        let firstSamples = strokeSamples(y: 80)
        let began = firstSamples.prefix(10).withUnsafeBufferPointer {
            page1.session.inkBegan($0, source: .pencil, erasing: false)
        }
        XCTAssertTrue(began)
        XCTAssertTrue(tools.penCase.selectSlot(id: "slot-fountain-black"))
        Array(firstSamples.dropFirst(10)).withUnsafeBufferPointer { real in
            [RawTouchSample]().withUnsafeBufferPointer { predicted in
                page1.session.inkMoved(real, predicted: predicted)
            }
        }
        [RawTouchSample]().withUnsafeBufferPointer { page1.session.inkEnded($0) }
        XCTAssertEqual(page1.session.store.strokes.map(\.brush.brush_kind), [5])

        let nextSamples = strokeSamples(y: 140)
        let beganNext = nextSamples.withUnsafeBufferPointer {
            page1.session.inkBegan($0, source: .pencil, erasing: false)
        }
        XCTAssertTrue(beganNext)
        [RawTouchSample]().withUnsafeBufferPointer { page1.session.inkEnded($0) }
        XCTAssertEqual(page1.session.store.strokes.map(\.brush.brush_kind), [5, 0])
    }

    func testUndoAndRedoTapsReachTheEditedPageAndStopUnderCover() async throws {
        let tools = EditorTools()
        let filter = PalmRejectionEngine()
        let document = StubDocument(pageCount: 1)
        let pages = EditorPages(
            document: document, resources: try makeCanvasResources(), contactFilter: filter, tools: tools
        )
        defer { pages.close() }
        let surface = EditorInputSurface(pages: pages, tools: tools, palmRejection: filter)
        let scrollView = surface.scrollView
        let page = pages.show(document.pages[0])
        let ready = await eventually {
            if case .ready = page.session.loadState { true } else { false }
        }
        XCTAssertTrue(ready)
        XCTAssertTrue(strokeSamples(y: 80).withUnsafeBufferPointer {
            page.session.inkBegan($0, source: .pencil, erasing: false)
        })
        [RawTouchSample]().withUnsafeBufferPointer { page.session.inkEnded($0) }
        XCTAssertTrue(pages.canUndo)
        XCTAssertTrue(surface.undoGestures.twoFingerUndoRecognizer.view === scrollView)
        XCTAssertTrue(surface.undoGestures.threeFingerRedoRecognizer.view === scrollView)

        surface.setInputEnabled(false)
        XCTAssertFalse(surface.undoGestures.isEnabled)
        surface.undoGestures.onUndo?()
        XCTAssertEqual(page.session.store.strokes.count, 1)
        surface.setInputEnabled(true)
        surface.undoGestures.onUndo?()
        XCTAssertTrue(pages.canRedo)
        XCTAssertTrue(page.session.store.strokes.isEmpty)
        surface.setInputEnabled(false)
        surface.undoGestures.onRedo?()
        XCTAssertTrue(page.session.store.strokes.isEmpty)
        surface.setInputEnabled(true)
        surface.undoGestures.onRedo?()
        XCTAssertEqual(page.session.store.strokes.count, 1)
        XCTAssertTrue(surface.scrollView === scrollView)
    }

    func testPencilActionsAndArcUseTheEditorPenCase() throws {
        let tools = EditorTools()
        let filter = PalmRejectionEngine()
        let pages = EditorPages(
            document: StubDocument(pageCount: 1), resources: try makeCanvasResources(),
            contactFilter: filter, tools: tools
        )
        let surface = EditorInputSurface(pages: pages, tools: tools, palmRejection: filter)
        let original = tools.penCase.activeSlot.slot_id
        surface.pencil.preferredTapActionProvider = { .switchEraser }
        XCTAssertEqual(surface.pencil.triggerDoubleTap(), .switchEraser)
        XCTAssertTrue(tools.penCase.isEraserActive)
        XCTAssertEqual(surface.pencil.triggerDoubleTap(), .switchEraser)
        XCTAssertEqual(tools.penCase.activeSlot.slot_id, original)

        XCTAssertTrue(tools.penCase.selectSlot(id: "slot-ballpoint-blue"))
        surface.pencil.doubleTapAction = .switchLastTool
        XCTAssertEqual(surface.pencil.triggerDoubleTap(), .switchLastTool)
        XCTAssertEqual(tools.penCase.activeSlot.slot_id, original)
        var pickerSlot: String?
        surface.openColorPicker = { pickerSlot = $0 }
        surface.pencil.doubleTapAction = .showColorPalette
        XCTAssertEqual(surface.pencil.triggerDoubleTap(), .showColorPalette)
        XCTAssertEqual(pickerSlot, original)
        surface.pencil.preferredTapActionProvider = { .ignore }
        XCTAssertNil(surface.pencil.triggerDoubleTap())

        let menu = tools.arcConfiguration(canUndo: false)
        XCTAssertEqual(menu.slots.map(\.slotId), [original, "slot-ballpoint-blue", "slot-highlighter-yellow"])
        XCTAssertEqual(menu.slots.filter(\.isSelected).map(\.slotId), [original])
        XCTAssertEqual(menu.quickThicknesses, tools.penCase.activeSlot.quick_thickness_presets_pt.map { CGFloat($0) })
        XCTAssertEqual(menu.quickColors, tools.penCase.activeQuickColors.prefix(5).map {
            UIColor(InkPackedColor.color(from: $0))
        })
        XCTAssertFalse(menu.canUndo)
    }

    func testRulerLocksTheStartingEdgeInPageCoordinatesAtEveryZoom() throws {
        let geometry = RulerGeometry(center: CGPoint(x: 260, y: 250), lengthPt: 260, thicknessPt: 60)
        let zooms: [CGFloat] = [0.5, 1, 3]
        for zoom in zooms {
            let page = PagePlacement(origin: CGPoint(x: 20, y: 40), zoom: zoom)
            let start = TouchReading(location: CGPoint(x: 200, y: 225))
            let snap = try XCTUnwrap(RulerStrokeSnap(geometry: geometry, page: page, start: start))
            for location in [start.location, CGPoint(x: 314, y: 258), CGPoint(x: 415, y: 297)] {
                var sample = TouchReading(location: location).sample(on: page)
                snap.apply(to: &sample)
                XCTAssertEqual(sample.x, Float((location.x - 20) / zoom), accuracy: 0.001)
                XCTAssertEqual(sample.y, Float(180 / zoom), accuracy: 0.001)
            }
            XCTAssertNil(RulerStrokeSnap(geometry: geometry, page: page, start: TouchReading(location: geometry.center)))
        }
    }

    func testEyedropperCommitsThroughPaletteAndCancelLeavesItAlone() throws {
        let tools = EditorTools()
        let slot = tools.penCase.activeSlot
        let image = try XCTUnwrap(UIGraphicsImageRenderer(size: CGSize(width: 1, height: 1)).image { _ in }.cgImage)
        let eyedropper = EditorEyedropper(image: image, slotID: slot.slot_id, oldColor: slot.rgba_packed)
        let initialLibrary = tools.palettes.library
        eyedropper.finish(with: nil, tools: tools)
        XCTAssertEqual(tools.palettes.library, initialLibrary)
        XCTAssertEqual(tools.penCase.activeSlot, slot)

        let color = InkPackedColor.packBytes(13, 66, 145)
        eyedropper.finish(with: color, tools: tools)
        XCTAssertEqual(tools.penCase.activeSlot.rgba_packed, color)
        XCTAssertEqual(tools.palettes.library.recent_colors_rgba_packed.first, color)
        XCTAssertTrue(tools.palettes.canUndoColor(for: .fountain, current: color))
    }

    func testEditorScreenToolSwitchPersistsWithRealLibraryAndWindow() async throws {
        let folder = URL.temporaryDirectory.appending(
            path: "EditorScreenTools \(UUID().uuidString)", directoryHint: .isDirectory
        )
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }

        let resources = try makeCanvasResources()
        let library = try RustNoteLibrary(folder: folder)
        let storage = try AppearanceStorage(folder: folder)
        let appearance = AppearanceSettings(config: await storage.load(), storage: storage)
        let tools = EditorTools(loaded: await EditorTools.load(from: storage), storage: storage)
        let health = AppHealth(frames: resources.frames)
        let vault = VaultController(
            vault: RustNoteVault(workspaceFolder: folder),
            biometrics: KeychainEnclaveBridge(workspaceID: folder.lastPathComponent)
        )
        let services = AppServices(
            resources: resources, library: library, appearance: appearance, tools: tools,
            contactFilter: PalmRejectionEngine(), telemetry: health.telemetry,
            vault: vault, openEditors: OpenEditors()
        )

        let router = AppDocumentRouter(environment: AppEnvironment(), services: services)
        XCTAssertTrue(router.workspace.availableSettingsCategories.contains(.penCaseAndPencil))
        XCTAssertTrue(router.workspace.tools === services.tools)

        let created = try await library.createNote(title: "Live Tools", folderID: nil)
        let document = try await library.openNote(id: created.id)
        let opened = AppDocumentRouter.OpenedNote(
            id: created.id, title: created.title, isInVault: false, document: document
        )

        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        let size = CGSize(width: 1024, height: 768)
        let window = scene.map { UIWindow(windowScene: $0) } ?? UIWindow(frame: CGRect(origin: .zero, size: size))
        window.frame = CGRect(origin: .zero, size: size)
        let host = UIHostingController(rootView: EditorScreen(note: opened, services: services, onClose: {}))
        host.view.frame = window.bounds
        window.rootViewController = host
        window.isHidden = false
        defer {
            window.isHidden = true
            window.rootViewController = nil
        }

        host.view.layoutIfNeeded()
        try await Task.sleep(for: .milliseconds(250))

        XCTAssertTrue(tools.penCase.selectSlot(id: "slot-highlighter-yellow"))
        try await Task.sleep(for: .milliseconds(500))
        XCTAssertTrue(tools.penCase.selectSlot(id: "slot-ballpoint-blue"))
        try await Task.sleep(for: .milliseconds(500))
        await tools.flush()

        let reopenedStorage = try AppearanceStorage(folder: folder)
        let reloaded = EditorTools(loaded: await EditorTools.load(from: reopenedStorage), storage: reopenedStorage)
        XCTAssertEqual(reloaded.penCase.activeSlot.slot_id, "slot-ballpoint-blue")
    }

    // MARK: - Helpers

    private func makeCanvasResources() throws -> CanvasResources {
        guard let device = MTLCreateSystemDefaultDevice() else {
            throw XCTSkip("No Metal device on this simulator")
        }
        let context = try MetalDeviceContext(
            device: device, shaderBundle: Bundle(for: MetalDeviceContext.self)
        )
        let tips = try BrushTipAtlas(device: device)
        return try CanvasResources(
            context: context, renderer: StrokeRenderer(context: context, tips: tips), tips: tips,
            frames: FrameSynchronizer(), census: CanvasCensus()
        )
    }

    private func strokeSamples(y: Float) -> [RawTouchSample] {
        (0...40).map { step in
            let t = Float(step) / 40
            return RawTouchSample(
                x: 40 + 200 * t, y: y + 10 * sin(t * 10), force: 0.5, altitude: 1.2, azimuth: 0.3,
                roll_angle: 0, timestamp_sec: 1 + Double(step) / 240, estimation_update_index: 0,
                phase: step == 0 ? 0 : 1, input_kind: 0, flags: 0, zoom_scale: 1
            )
        }
    }

    private func eventually(_ condition: @escaping () async -> Bool) async -> Bool {
        let deadline = ContinuousClock.now + .seconds(5)
        while ContinuousClock.now < deadline {
            if await condition() { return true }
            try? await Task.sleep(for: .milliseconds(20))
        }
        return await condition()
    }
}

private actor MockPreferencesStore: PreferencesStore {
    struct Write: Sendable {
        let key: String
        let schemaVersion: UInt16
        let json: String
        let wasMainThread: Bool
    }

    private var values: [String: String]
    private(set) var writes: [Write] = []

    init(initial: [String: String] = [:]) {
        values = initial
    }

    func preferenceJSON(forKey key: String) throws -> String? {
        values[key]
    }

    func setPreference<T: Encodable & Sendable>(
        _ value: T, schemaVersion: UInt16, forKey key: String
    ) throws {
        let json = String(decoding: try JSONEncoder().encode(value), as: UTF8.self)
        values[key] = json
        writes.append(Write(
            key: key, schemaVersion: schemaVersion, json: json, wasMainThread: Self.isMainThreadNow()
        ))
    }

    func rawValue(forKey key: String) -> String? {
        values[key]
    }

    func clearWrites() {
        writes.removeAll()
    }

    nonisolated private static func isMainThreadNow() -> Bool {
        Thread.isMainThread
    }
}

private actor StubDocument: NoteDocument {
    nonisolated let id = "stub-note"
    nonisolated let pages: [NotePage]
    private var stored: [String: [StoredStroke]] = [:]

    init(pageCount: Int) {
        pages = (1...pageCount).map {
            NotePage(id: "page-\($0)", size: CGSize(width: 595, height: 842))
        }
    }

    func strokes(onPage pageID: String) async throws -> [StoredStroke] {
        stored[pageID] ?? []
    }

    func save(_ strokes: [StoredStroke], onPage pageID: String) async throws {
        stored[pageID] = strokes
    }
}
