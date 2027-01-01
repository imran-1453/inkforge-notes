import Combine
import CoreGraphics
import Foundation
import InkCoreFFI
import Metal
import os
import QuartzCore
import simd
import SwiftUI
import UIKit

private let log = Logger(subsystem: "com.inkforge.notes", category: "EditorSession")

public struct InkEraser: Sendable, Equatable {
    /// Only the first three modes are passed to `ink_eraser_move_slice`.
    public enum Mode: UInt8, Sendable {
        case wholeStrokes = 0
        case partsOfStrokes = 1
        case wholeHighlighterStrokes = 2
        case lasso = 3
    }

    public var mode: Mode
    /// Page points.
    public var radius: Float
    public var highlighterOnly = false

    public init(mode: Mode = .wholeStrokes, radius: Float = 24) {
        self.mode = mode
        self.radius = radius
    }
}

/// The ink of one open page: loads it, draws and erases on it, and saves it.
///
/// Order of calls: `open()` and `attach(to:)` once, in any order. Give the session to the touch
/// view as its handler. Call `flush()` before leaving the page and when the app goes to the
/// background, and `close()` when the page goes away.
///
/// Live input needs exclusive use of a page engine. All finished ink shares one separate
/// background renderer, so loading another page never blocks a touch.
@MainActor
public final class EditorSession: ObservableObject {
    public enum LoadState {
        /// Input is refused, because a stroke could not be told apart from the saved ones yet.
        case loading
        case ready
        /// Input stays refused, so that nothing is saved over the ink that could not be read.
        /// `open()` tries again.
        case failed(any Error)
    }

    public enum SaveState {
        case saved
        case unsaved
        /// The ink is still here, and the session keeps trying.
        case failed(any Error)
    }

    struct SaveTiming {
        /// Without a new stroke for this long, the page is saved.
        var pause = Duration.seconds(1)
        /// While the user keeps writing, no change waits longer than this.
        var longest = Duration.seconds(10)
        var retry = Duration.seconds(5)
    }

    static let maxUndoSteps = 100

    @Published public private(set) var loadState = LoadState.loading
    @Published public private(set) var saveState = SaveState.saved
    @Published public private(set) var canUndo = false
    @Published public private(set) var canRedo = false

    /// Used from the next stroke on.
    public var brush = BrushConfigC.defaultPen
    var laserFadeDuration: CFTimeInterval = 1.5
    var scribblesErase = true
    private let laser = LaserTrail()
    var hasLaser: Bool { laser.isVisible }
    /// Used the next time the eraser touches the page.
    public var eraser = InkEraser()

    public let page: NotePage
    public let telemetry = LatencyTelemetryTracker()

    /// An editor owns one history for all pages. Standalone sessions keep their own.
    var onEdit: (([InkChange]) -> Void)?
    var canBeginGesture: (() -> Bool)?
    /// Called after each frame of a live stroke or the eraser: when it reaches the screen in
    /// seconds, and how long the main thread worked for it in microseconds. Must not allocate.
    var onFrame: ((_ presentationTime: Double, _ workMicros: Double) -> Void)?

    private(set) var store: PageInkStore
    var saveTiming = SaveTiming()

    private let document: any NoteDocument
    private let resources: CanvasResources
    private weak var canvas: PageCanvasView?
    private var driver: LowLatencyFrameDriver?
    private var loading: Task<Void, Never>?
    /// `nil` until the page is loaded.
    private var tools: LiveTools?
    var engineBudget: LiveEngineBudget?
    private var hasLoadedInk = false
    private var closed = false

    /// From the first to the last touch of a stroke or the eraser.
    private(set) var isDrawing = false
    // At most one of these. Both can be gone before the pen lifts.
    private var stroke: LiveStroke?
    private var erasure: Erasure?
    private var lasso: LassoOutline?
    private var cutting: Task<Void, Never>?
    var isCutting: Bool { cutting != nil }
    /// Takes back what the running stroke or eraser has already done to `store`.
    private var gestureChanges: [InkChange] = []
    private var canvasUse = CanvasUse.none
    /// Something new to draw since the last frame.
    private var needsFrame = false
    /// Main thread work on the touches since the last frame.
    private var touchWork: CFTimeInterval = 0

    /// Each step takes back, or repeats, one action. Its changes are in the order in which they
    /// were made, so they are applied from the last to the first.
    private var undoSteps: [[InkChange]] = []
    private var redoSteps: [[InkChange]] = []

    private var lastPictureUpdate: Task<Void, Never>?
    private var pictureUpdatesInFlight = 0

    private var saveTimer: Task<Void, Never>?
    private var runningSave: Task<Bool, Never>?
    private var firstUnsavedChange: ContinuousClock.Instant?
    /// Points never change under the same ID, so this tells whether there is anything to save.
    /// `nil` after a failed save: it may have reached the disk or not.
    private var savedIDs: [StrokeID]? = []

    public init(document: any NoteDocument, page: NotePage, resources: CanvasResources) {
        self.document = document
        self.page = page
        self.resources = resources
        store = PageInkStore(device: resources.context.device)
    }

    // MARK: - Page

    /// Loads the ink in the background.
    public func open() {
        guard !closed, tools == nil, loading == nil else { return }
        if case .failed = loadState { loadState = .loading }
        // An offscreen page may still have a pending or failed write. Never reread stale disk ink.
        let resident = hasLoadedInk ? store.strokes : nil
        loading = Task { [weak self, document, page, resources, engineBudget] in
            do {
                let (strokes, tools) = try await EditorSession.load(
                    document, pageID: page.id, resources: resources, resident: resident, budget: engineBudget
                )
                guard !Task.isCancelled else { return }
                self?.didLoad(strokes, tools)
            } catch {
                guard !Task.isCancelled else { return }
                log.error("Cannot load the page: \(String(describing: error), privacy: .public)")
                self?.loading = nil
                self?.loadState = .failed(error)
            }
        }
    }

    /// Shows the page in `canvas`, also when it is still being loaded.
    public func attach(to canvas: PageCanvasView) {
        self.canvas = canvas
        let driver = LowLatencyFrameDriver(hostView: canvas)
        driver.delegate = self
        self.driver = driver
        canvas.setInk(store, revision: store.revision, pageSize: page.size)
    }

    /// Finishes the running stroke and writes everything to disk. In the background the caller
    /// must ask the system for the time this takes.
    ///
    /// - Returns: `false` when the last changes are not on disk. They are still in this session,
    ///   so keep it.
    @discardableResult
    public func flush() async -> Bool {
        if lasso != nil { dropGesture() }
        finishGesture()
        clearLaser()
        await cutting?.value
        return await save()
    }

    /// Stops loading, drawing and trying to save. Call `flush()` first.
    public func close() {
        closed = true
        dropGesture()
        clearLaser()
        cutting?.cancel()
        loading?.cancel()
        store.retire()
        saveTimer?.cancel()
        tools = nil
        driver = nil
        canvas = nil
    }

    /// Free the expensive input state before waiting for storage. Keep the authoritative ink.
    func park() {
        guard !closed, !isCutting else { return }
        finishGesture()
        guard !isCutting else { return }
        clearLaser()
        loading?.cancel()
        loading = nil
        guard tools != nil else { return }
        tools = nil
        canvas?.prepareForReuse()
        store.retire()
        let strokes = store.strokes
        store = PageInkStore(device: resources.context.device)
        store.load(strokes)
        loadState = .loading
    }

    private nonisolated static func load(
        _ document: any NoteDocument, pageID: String, resources: CanvasResources,
        resident: [StoredStroke]?, budget: LiveEngineBudget?
    ) async throws -> ([StoredStroke], LiveTools) {
        try Task.checkCancellation()
        let strokes: [StoredStroke]
        if let resident { strokes = resident }
        else { strokes = try await document.strokes(onPage: pageID) }
        try Task.checkCancellation()
        let permit = await budget?.acquire()
        try Task.checkCancellation()
        let tools = try LiveTools(device: resources.context.device, permit: permit)
        populate(tools.engine, with: strokes, cancellable: true)
        return (strokes, tools)
    }

    private nonisolated static func populate(
        _ engine: InkEngineHandle, with strokes: [StoredStroke], cancellable: Bool = false
    ) {
        for stroke in strokes {
            if cancellable && Task.isCancelled { return }
            do {
                try engine.upsertStroke(stroke)
            } catch {
                // It can still be shown and must still be saved.
                log.error("""
                    A stroke cannot be erased: \(String(describing: error), privacy: .public)
                    """)
            }
        }
    }

    private func rebuildEngine(_ engine: InkEngineHandle) {
        let strokes = store.strokes
        attempt("clear the page") { try engine.clearPage() }
        Self.populate(engine, with: strokes)
    }

    private func didLoad(_ strokes: [StoredStroke], _ tools: LiveTools) {
        loading = nil
        self.tools = tools
        if hasLoadedInk {
            canvas?.setInk(store, revision: store.revision, pageSize: page.size)
        } else {
            hasLoadedInk = true
            store.load(strokes)
            savedIDs = strokes.map(\.id)
        }
        loadState = .ready
        updatePicture { session, canvas, _, revision in
            let wholePage = CGRect(origin: .zero, size: session.page.size)
            canvas.inkChanged(in: wholePage, revision: revision)
        }
    }

    // MARK: - Undo

    /// Does nothing while the pen is down.
    public func undo() {
        guard !isDrawing, let step = undoSteps.popLast() else { return }
        clearLaser()
        redoSteps.append(apply(step))
        didStep()
    }

    /// Does nothing while the pen is down.
    public func redo() {
        guard !isDrawing, let step = redoSteps.popLast() else { return }
        clearLaser()
        undoSteps.append(apply(step))
        didStep()
    }

    private func didStep() {
        updateUndoState()
        updatePictureAfterEdit()
        inkDidChange()
        scheduleSave(after: saveTiming.pause)
    }

    func waitForLoad() async {
        await loading?.value
    }

    func applyHistory(_ changes: [InkChange]) -> [InkChange] {
        clearLaser()
        let inverse = apply(changes)
        didStep()
        return inverse
    }

    private func updateUndoState() {
        canUndo = !undoSteps.isEmpty
        canRedo = !redoSteps.isEmpty
    }

    /// Applies changes from the last to the first and tells the engine.
    ///
    /// - Returns: the changes that take this back.
    private func apply(_ changes: [InkChange]) -> [InkChange] {
        changes.reversed().map { change in
            let inverse = store.apply(change)
            for gone in inverse.insertions {
                attempt("remove a stroke") { try tools?.engine.removeStroke(gone.stroke.id) }
            }
            for new in change.insertions {
                attempt("add a stroke") { try tools?.engine.upsertStroke(new.stroke) }
            }
            return inverse
        }
    }

    // MARK: - Gestures

    /// Ends the running stroke or eraser as if the pen had been lifted.
    private func finishGesture() {
        guard isDrawing, cutting == nil else { return }
        if hasLaser {
            laser.lift()
            isDrawing = false
            return
        }
        if let lasso {
            self.lasso = nil
            lasso.layer.removeFromSuperlayer()
            driver?.setDrawingActive(false)
            guard lasso.xy.count >= 6, let engine = tools?.engine else {
                didEndGesture()
                return
            }
            // Keep the gesture open until the worker returns exclusive use of the engine.
            let initialCapacity = max(store.strokes.count, 64)
            cutting = Task { [xy = lasso.xy, filter = lasso.highlighterOnly, permit = tools?.permit] in
                defer {
                    withExtendedLifetime(permit) {}
                    cutting = nil
                }
                do {
                    try await engine.cutLasso(
                        xy, highlighterOnly: filter, initialCapacity: initialCapacity
                    )
                    guard !Task.isCancelled else { return }
                    let (splits, points) = try engine.drainEraserSplits()
                    if !splits.isEmpty {
                        let cut = Erasure(eraser: InkEraser(mode: .lasso), start: .zero, trail: nil)
                        cut.record(splits, points)
                        applyPieces(cut, engine: engine)
                        updatePictureAfterEdit()
                    }
                } catch {
                    log.error("Cannot cut lasso: \(String(describing: error), privacy: .public)")
                    if !Task.isCancelled {
                        rebuildEngine(engine)
                    }
                }
                finishStep()
            }
            return
        }
        commitStroke()
        commitErasure()
        finishStep()
    }

    private func finishStep() {
        if !gestureChanges.isEmpty {
            if let onEdit {
                onEdit(gestureChanges)
            } else {
                undoSteps.append(gestureChanges)
                if undoSteps.count > Self.maxUndoSteps {
                    undoSteps.removeFirst()
                }
                redoSteps = []
                updateUndoState()
            }
        }
        didEndGesture()
    }

    /// Ends the running stroke or eraser without a trace.
    private func dropGesture() {
        guard isDrawing, cutting == nil else { return }
        if hasLaser {
            clearLaser()
            isDrawing = false
            return
        }
        if let lasso {
            lasso.layer.removeFromSuperlayer()
            self.lasso = nil
            didEndGesture()
            return
        }
        if stroke != nil {
            attempt("cancel a stroke") { try tools?.engine.cancelStroke() }
        }
        if let erasure {
            putBack(erasure)
        }
        stroke = nil
        erasure = nil
        _ = apply(gestureChanges)
        updatePictureAfterEdit()
        didEndGesture()
    }

    private func clearLaser() {
        guard hasLaser else { return }
        laser.clear()
        if canvasUse == .live { canvas?.cancelLiveDrawing() }
        canvasUse = .none
        needsFrame = false
        driver?.setDrawingActive(false)
    }

    private func didEndGesture() {
        isDrawing = false
        gestureChanges = []
        canvasUse = .none
        needsFrame = false
        driver?.setDrawingActive(false)
        if firstUnsavedChange != nil {
            scheduleSave(after: saveTiming.pause)
        }
    }

    private func record(_ change: InkChange) {
        guard !change.isEmpty else { return }
        gestureChanges.append(change)
        inkDidChange()
    }

    // MARK: - Stroke

    private func beginStroke(with brush: BrushConfigC, at sample: RawTouchSample) -> Bool {
        guard let tools else { return false }
        let id = StrokeID.random()
        // The layer of the newest ink keeps the drawing order when the page is opened again. New
        // pages have only layer 1.
        let layerID = store.strokes.last?.layerID ?? 1
        do {
            try tools.engine.setScribbleToErase(scribblesErase)
            try tools.engine.beginStroke(
                strokeIdLo: id.lo, strokeIdHi: id.hi, layerId: layerID, brush: brush
            )
        } catch {
            log.error("Cannot begin a stroke: \(String(describing: error), privacy: .public)")
            return false
        }
        stroke = LiveStroke(
            id: id, layerID: layerID, brush: brush,
            createdAtMs: Int64(Date().timeIntervalSince1970 * 1000), newest: sample
        )
        canvasUse = .waiting
        needsFrame = true
        prepareCanvas()
        return true
    }

    private func push(_ samples: UnsafeBufferPointer<RawTouchSample>) {
        guard let newest = samples.last, let engine = tools?.engine, stroke != nil else { return }
        do {
            try engine.pushSamples(samples)
        } catch MetalRingError.ffiError(.bufferTooSmall) {
            continueInNewStroke()
            guard stroke != nil else { return }
            attempt("add samples") { try engine.pushSamples(samples) }
        } catch {
            log.error("Samples refused: \(String(describing: error), privacy: .public)")
            return
        }
        stroke?.newest = newest
        needsFrame = true
    }

    /// The memory of the engine limits the length of a stroke. Finishes this one early and goes on
    /// where it ends. Undo still takes back all of it at once.
    private func continueInNewStroke() {
        guard let full = stroke, commitStroke() else { return }
        var start = full.newest
        start.estimation_update_index = 0
        guard beginStroke(with: full.brush, at: start) else { return }
        attempt("continue a stroke") { try tools?.engine.pushSamples([start]) }
    }

    /// Ends the stroke in the engine and puts the result into the store.
    ///
    /// - Returns: `false` when there is no new ink, because it scribbled out something or failed.
    @discardableResult
    private func commitStroke() -> Bool {
        guard let stroke, let tools else { return false }
        self.stroke = nil
        do {
            // Its vertices are not needed: the store draws the exported points.
            let result = try tools.engine.endStrokeInto(ring: tools.finished, maxGrowthRetries: 7)
            if result.gestureKind == .scribbleErased {
                removeStrokes(listedIn: try tools.engine.drainEraserSplits().splits)
                return false
            }
            let points = try tools.engine.exportPoints()
            if !points.isEmpty {
                record(store.append(StoredStroke(
                    id: stroke.id, layerID: stroke.layerID, brush: stroke.brush, points: points,
                    createdAtMs: stroke.createdAtMs,
                    // `StrokeRecord.shape_flags`, bit 0: a recognized shape.
                    shapeFlags: result.gestureKind == .autoShapeSnapped ? 1 : 0
                )))
            }
            updatePicture { _, canvas, picture, revision in
                if let geometry = picture.geometry(of: stroke.id) {
                    canvas.finishStroke(geometry, revision: revision)
                } else {
                    canvas.cancelLiveDrawing()
                }
            }
            return !points.isEmpty
        } catch {
            log.error("Cannot finish a stroke: \(String(describing: error), privacy: .public)")
            attempt("cancel a stroke") { try tools.engine.cancelStroke() }
            updatePictureAfterEdit()
            return false
        }
    }

    private func removeStrokes(listedIn splits: [EraserSplitDescriptorC]) {
        var removed: [StrokeID: [StoredStroke]] = [:]
        for split in splits {
            removed[split.removedID] = []
        }
        record(store.replace(removed))
        updatePictureAfterEdit()
    }

    // MARK: - Eraser

    private func erase(along samples: UnsafeBufferPointer<RawTouchSample>) {
        guard let erasure, let engine = tools?.engine else { return }
        let hasHit = erasure.move(along: samples, with: engine)
        needsFrame = true
        guard hasHit else { return }
        do {
            let (splits, points) = try engine.drainEraserSplits()
            if erasure.showsPreview {
                erasure.record(splits, points)
            } else {
                removeStrokes(listedIn: splits)
            }
        } catch {
            log.error("Cannot read erased strokes: \(String(describing: error), privacy: .public)")
        }
    }

    private func commitErasure() {
        guard let erasure, let engine = tools?.engine else { return }
        self.erasure = nil
        // Whole strokes went away while the eraser moved.
        guard erasure.showsPreview else { return }

        applyPieces(erasure, engine: engine)
        updatePicture { _, canvas, picture, revision in
            if picture.changedRect.isNull {
                canvas.cancelLiveDrawing()
            } else {
                canvas.finishErasing(changed: picture.changedRect, revision: revision)
            }
        }
    }

    private func applyPieces(_ erasure: Erasure, engine: InkEngineHandle) {
        var replacements: [StrokeID: [StoredStroke]] = [:]
        for original in store.strokes {
            guard let rest = erasure.remains[original.id] else { continue }
            replacements[original.id] = rest.map { piece in
                // The engine counts its IDs from 1 again after every start, so two of them could
                // meet in one file.
                let stroke = StoredStroke(
                    id: .random(), layerID: original.layerID, brush: original.brush,
                    points: piece.points, createdAtMs: original.createdAtMs
                )
                attempt("rename a piece") {
                    try engine.removeStroke(piece.id)
                    try engine.upsertStroke(stroke)
                }
                return stroke
            }
        }
        record(store.replace(replacements))
    }

    /// Restores the engine's page after a cancelled preview. The store has not changed yet.
    private func putBack(_ erasure: Erasure) {
        guard erasure.showsPreview, let engine = tools?.engine else { return }
        for piece in erasure.remains.values.joined() {
            attempt("remove a piece") { try engine.removeStroke(piece.id) }
        }
        for original in store.strokes where erasure.remains[original.id] != nil {
            attempt("put back a stroke") { try engine.upsertStroke(original) }
        }
    }

    // MARK: - Picture

    /// Draws the strokes as they are now off the main thread, then shows them. Updates arrive in
    /// the order of the calls.
    private func updatePicture(
        _ present: @escaping @MainActor (EditorSession, PageCanvasView, PagePicture, UInt64) -> Void
    ) {
        let source = store
        let strokes = source.strokes
        let previous = lastPictureUpdate
        pictureUpdatesInFlight += 1
        lastPictureUpdate = Task {
            if let previous {
                await previous.value
            }
            guard !closed, source === store else {
                pictureUpdatesInFlight -= 1
                return
            }
            let picture = await source.makePicture(of: strokes)
            pictureUpdatesInFlight -= 1
            guard !closed, source === store else { return }
            let revision = source.show(picture)
            if let canvas {
                present(self, canvas, picture, revision)
            }
            prepareCanvas()
        }
    }

    /// For changes that the live canvas has not drawn. Also removes what is left of a live stroke.
    private func updatePictureAfterEdit() {
        updatePicture { _, canvas, picture, revision in
            canvas.cancelLiveDrawing()
            if !picture.changedRect.isNull {
                canvas.inkChanged(in: picture.changedRect, revision: revision)
            }
        }
    }

    /// Starts the running stroke or eraser on the canvas, but not before the canvas knows the end
    /// of the last one. With quick writing the pen can be down again a moment earlier.
    private func prepareCanvas() {
        guard canvasUse == .waiting, pictureUpdatesInFlight == 0, let canvas else { return }
        let isLive: Bool
        if hasLaser {
            isLive = canvas.beginStroke(role: .ink)
        } else if let stroke {
            isLive = canvas.beginStroke(role: stroke.brush.inkRole)
        } else if let erasure, erasure.showsPreview {
            isLive = canvas.beginErasing()
        } else {
            isLive = false
        }
        canvasUse = isLive ? .live : .none
    }

    private func liveInk(at time: CFTimeInterval) -> LiveInk? {
        if hasLaser, let tools { return laser.draw(at: time, into: tools.ribbons) }
        if let trail = erasure?.trail {
            return trail.ink
        }
        guard let stroke, let tools else { return nil }
        do {
            // The limits below stop short of what the engines can hold (8192 stamps, for example).
            // The rest is for ink that still arrives before the next frame: a stroke that is
            // really full can no longer be drawn when it is finished.
            let ink: LiveInk
            let isFull: Bool
            if stroke.brush.isStamped {
                let result = try tools.engine.tessellateStampsInto(
                    ring: tools.stamps, maxGrowthRetries: 4
                )
                let stamps = UnsafeBufferPointer(
                    start: tools.stamps.activeRawPointer() + result.firstOffset,
                    count: result.elementCount
                )
                ink = LiveInk(
                    content: StrokeGeometry.Content(stamps: stamps),
                    buffer: tools.stamps.activeBuffer, first: result.firstOffset
                )
                isFull = result.elementCount > 6_000
            } else {
                let result = try tools.engine.tessellateRibbonInto(
                    ring: tools.ribbons, maxGrowthRetries: 4
                )
                ink = LiveInk(
                    content: .ribbon(vertexCount: result.elementCount),
                    buffer: tools.ribbons.activeBuffer, first: result.firstOffset
                )
                isFull = result.elementCount > 36_000
            }
            guard isFull else { return ink }
            continueInNewStroke()
        } catch MetalRingError.ffiError(let status)
            where status == .outOfMemory || status == .bufferTooSmall {
            continueInNewStroke()
        } catch {
            log.error("No live geometry: \(String(describing: error), privacy: .public)")
            // The next samples may work.
            needsFrame = false
        }
        return nil
    }

    // MARK: - Saving

    private func inkDidChange() {
        firstUnsavedChange = firstUnsavedChange ?? ContinuousClock.now
        if case .saved = saveState {
            saveState = .unsaved
        }
    }

    private func scheduleSave(after pause: Duration) {
        var delay = pause
        if let firstUnsavedChange {
            let deadline = firstUnsavedChange + saveTiming.longest
            delay = min(delay, ContinuousClock.now.duration(to: deadline))
        }
        saveTimer?.cancel()
        saveTimer = Task { [weak self, delay] in
            try? await Task.sleep(for: max(delay, .zero))
            guard !Task.isCancelled else { return }
            await self?.save()
        }
    }

    /// Waits for a running save, then writes what that one did not have.
    @discardableResult
    private func save() async -> Bool {
        saveTimer?.cancel()
        while let runningSave {
            _ = await runningSave.value
        }
        let task = Task {
            let isSaved = await write()
            runningSave = nil
            return isSaved
        }
        runningSave = task
        return await task.value
    }

    private func write() async -> Bool {
        let strokes = store.strokes
        let ids = strokes.map(\.id)
        firstUnsavedChange = nil
        guard ids != savedIDs else {
            saveState = .saved
            return true
        }
        do {
            try await document.save(strokes, onPage: page.id)
            savedIDs = ids
            saveState = firstUnsavedChange == nil ? .saved : .unsaved
            return true
        } catch {
            log.error("Cannot save the page: \(String(describing: error), privacy: .public)")
            savedIDs = nil
            firstUnsavedChange = ContinuousClock.now
            saveState = .failed(error)
            // Otherwise the end of the stroke does it.
            if !isDrawing, !closed {
                scheduleSave(after: saveTiming.retry)
            }
            return false
        }
    }

    /// For calls that fail only when Rust and this class disagree. Ink is not lost by them.
    private func attempt(_ action: StaticString, _ body: () throws -> Void) {
        do {
            try body()
        } catch {
            log.error("""
                Failed to \(String(describing: action), privacy: .public): \
                \(String(describing: error), privacy: .public)
                """)
        }
    }
}

// MARK: - Input

extension EditorSession: InkInputHandler {
    public func inkBegan(
        _ samples: UnsafeBufferPointer<RawTouchSample>, source: InkInputSource, erasing: Bool
    ) -> Bool {
        guard let first = samples.first, first.x.isFinite, first.y.isFinite, tools != nil else {
            return false
        }
        guard cutting == nil, canBeginGesture?() != false else { return false }
        finishGesture()
        guard cutting == nil else { return false }
        clearLaser()
        if !erasing && brush.brush_kind == 8 {
            var fade = laserFadeDuration
            #if DEBUG && targetEnvironment(simulator)
            if ProcessInfo.processInfo.arguments.contains("-InkUITestLongLaserFade") {
                fade = 5
            }
            #endif
            laser.begin(brush: brush, fade: fade)
            laser.append(samples)
            isDrawing = true
            canvasUse = .waiting
            prepareCanvas()
            needsFrame = true
            driver?.setDrawingActive(true)
            return true
        }
        if erasing && eraser.mode == .lasso {
            let outline = LassoOutline(highlighterOnly: eraser.highlighterOnly)
            canvas?.layer.addSublayer(outline.layer)
            outline.append(samples)
            lasso = outline
            needsFrame = true
        } else if erasing {
            let trail = eraser.mode == .partsOfStrokes
                ? EraserTrail(device: resources.context.device, radius: eraser.radius) : nil
            erasure = Erasure(eraser: eraser, start: SIMD2(first.x, first.y), trail: trail)
            canvasUse = .waiting
            prepareCanvas()
            erase(along: samples)
        } else {
            guard beginStroke(with: brush, at: first) else { return false }
            push(samples)
        }
        isDrawing = true
        saveTimer?.cancel()
        telemetry.beginStroke()
        touchWork = 0
        driver?.setDrawingActive(true)
        return true
    }

    public func inkMoved(
        _ samples: UnsafeBufferPointer<RawTouchSample>,
        predicted: UnsafeBufferPointer<RawTouchSample>
    ) {
        let start = CACurrentMediaTime()
        defer { touchWork += CACurrentMediaTime() - start }
        if hasLaser {
            laser.append(samples)
        } else if let lasso {
            lasso.append(samples)
            needsFrame = true
        } else if erasure != nil {
            erase(along: samples)
        } else if stroke != nil {
            push(samples)
            guard stroke != nil else { return }
            attempt("predict") { try tools?.engine.setPredictedSamples(predicted) }
        }
    }

    public func inkForceUpdated(
        estimationUpdateIndex: UInt64, force: Float, altitude: Float, azimuth: Float
    ) {
        guard stroke != nil, let engine = tools?.engine else {
            telemetry.recordLateForceUpdate()
            return
        }
        // The engine ignores an index of an earlier stroke.
        attempt("update a force") {
            try engine.updateForce(
                estimationUpdateIndex: estimationUpdateIndex, realForce: force,
                realAltitude: altitude, realAzimuth: azimuth
            )
        }
        needsFrame = true
    }

    public func inkEnded(_ samples: UnsafeBufferPointer<RawTouchSample>) {
        if hasLaser {
            laser.append(samples)
        } else if let lasso {
            lasso.append(samples)
            #if DEBUG && targetEnvironment(simulator)
            if ProcessInfo.processInfo.arguments.contains("-InkUITestLassoCorner") {
                var corner = RawTouchSample()
                corner.x = Float(page.size.width / 2)
                corner.y = Float(page.size.height * 0.65)
                [corner].withUnsafeBufferPointer { lasso.append($0) }
            }
            #endif
        } else if erasure != nil {
            erase(along: samples)
        } else {
            push(samples)
        }
        finishGesture()
    }

    public func inkCancelled() {
        dropGesture()
    }
}

// MARK: - Frames

extension EditorSession: FrameDriverDelegate {
    public func frameDriverDidTick(
        modelTime: CFTimeInterval,
        targetPresentationTime: CFTimeInterval,
        frameInterval: CFTimeInterval
    ) {
        if hasLaser, laser.expired(at: targetPresentationTime) {
            clearLaser()
            return
        }
        if needsFrame, let lasso {
            lasso.display()
            needsFrame = false
            return
        }
        guard needsFrame, canvasUse == .live, let canvas, let tools else { return }
        let start = CACurrentMediaTime()
        guard resources.frames.acquireSlot() else {
            resources.frames.recordDroppedFrame()
            return
        }
        guard let ink = liveInk(at: targetPresentationTime) else {
            resources.frames.abandonSlot()
            return
        }
        let slot = tools.slot(of: ink)
        // Refused while the canvas collects the finished ink. The next tick tries again.
        guard canvas.drawFrame(ink, slot: slot, onComplete: tools.onFrameDone) else { return }
        needsFrame = hasLaser
        tools.advance(after: ink)
        if let stroke {
            telemetry.recordFrame(
                newestSampleTime: stroke.newest.timestamp_sec,
                presentationTime: targetPresentationTime, frameInterval: frameInterval
            )
        }
        onFrame?(targetPresentationTime, (touchWork + CACurrentMediaTime() - start) * 1_000_000)
        touchWork = 0
    }
}

// MARK: - Parts

private struct LiveStroke {
    let id: StrokeID
    let layerID: UInt32
    let brush: BrushConfigC
    let createdAtMs: Int64
    var newest: RawTouchSample
}

private enum CanvasUse {
    /// No gesture, or one without a live picture.
    case none
    case waiting
    case live
}

/// Per editor. One extra slot allows an offscreen history reload or an unfinished
/// lasso cut. Cancelled loads count until they actually release their tools.
actor LiveEngineBudget {
    final class Permit: Sendable {
        let budget: LiveEngineBudget
        init(_ budget: LiveEngineBudget) { self.budget = budget }
        deinit { Task { [budget] in await budget.release() } }
    }

    private var count = 0
    private(set) var peak = 0
    private var waiting: [CheckedContinuation<Void, Never>] = []

    func acquire() async -> Permit {
        if count == PageLayoutEngine.pageLimit + 1 {
            await withCheckedContinuation { waiting.append($0) }
        } else {
            count += 1
            peak = max(peak, count)
        }
        return Permit(self)
    }

    private func release() {
        if waiting.isEmpty { count -= 1 }
        else { waiting.removeFirst().resume() }
    }
}

/// The engine of the live stroke and the buffers it writes to. All made before the first stroke.
private struct LiveTools: Sendable {
    let permit: LiveEngineBudget.Permit?
    let engine: InkEngineHandle
    let ribbons: TripleBufferRing<InkRibbonVertex>
    let stamps: TripleBufferRing<StampInstance>
    /// `ink_stroke_end` cannot do without a buffer. The GPU never reads it.
    let finished: TripleBufferRing<InkVertex>
    let onFrameDone: @Sendable (Int, CFTimeInterval) -> Void

    init(device: any MTLDevice, permit: LiveEngineBudget.Permit?) throws {
        self.permit = permit
        let ribbons = try TripleBufferRing<InkRibbonVertex>.makeLiveRibbonRing(device: device)
        let stamps = try TripleBufferRing<StampInstance>.makeStampRing(device: device)
        engine = try InkEngineHandle()
        self.ribbons = ribbons
        self.stamps = stamps
        finished = try TripleBufferRing<InkVertex>(
            device: device, initialCapacity: TripleBufferRing<InkVertex>.fullVertexCapacity,
            maxCapacity: 1 << 20, label: "InkForge.FinishedStroke"
        )
        // A command buffer in flight keeps its own reference, so both rings may let go.
        onFrameDone = { slot, _ in
            ribbons.releaseRetiredBuffers(forSlot: slot)
            stamps.releaseRetiredBuffers(forSlot: slot)
        }
    }

    func slot(of ink: LiveInk) -> Int {
        if ink.buffer === stamps.activeBuffer { return stamps.activeSlotIndex }
        return ribbons.activeSlotIndex
    }

    /// Only after a frame that was submitted. Skipping a slot for a refused frame would bring back
    /// a buffer that the GPU still reads.
    func advance(after ink: LiveInk) {
        if ink.buffer === stamps.activeBuffer {
            stamps.advanceSlot()
        } else if ink.buffer === ribbons.activeBuffer {
            ribbons.advanceSlot()
        }
    }
}

/// Only the display tick builds a Core Animation path. Input appends to a bounded buffer.
@MainActor
private final class LassoOutline {
    let layer = CAShapeLayer()
    let highlighterOnly: Bool
    private(set) var xy: [Float] = []

    init(highlighterOnly: Bool) {
        self.highlighterOnly = highlighterOnly
        xy.reserveCapacity(8192)
        layer.fillColor = nil
        layer.strokeColor = UIColor(InkTheme.defaultAccent.override.primaryColor).cgColor
        layer.lineDashPattern = [6, 4]
        layer.lineWidth = 2
        layer.zPosition = 1
    }

    func append(_ samples: UnsafeBufferPointer<RawTouchSample>) {
        for sample in samples where sample.x.isFinite && sample.y.isFinite {
            if xy.count == 8192 {
                // Keep the full loop even for very long gestures.
                for i in 1..<2048 {
                    xy[2 * i] = xy[4 * i]
                    xy[2 * i + 1] = xy[4 * i + 1]
                }
                xy.removeLast(4096)
            }
            xy.append(sample.x)
            xy.append(sample.y)
        }
    }

    func display() {
        let path = CGMutablePath()
        for i in stride(from: 0, to: xy.count, by: 2) {
            let point = CGPoint(x: CGFloat(xy[i]), y: CGFloat(xy[i + 1]))
            if i == 0 { path.move(to: point) } else { path.addLine(to: point) }
        }
        path.closeSubpath()
        layer.path = path
    }
}

/// One eraser gesture.
@MainActor
private final class Erasure {
    struct Piece {
        /// Given by the engine and valid only during the gesture.
        let id: StrokeID
        let points: [StrokePoint]
    }

    let trail: EraserTrail?
    /// What is left of every stroke that was touched, by its original ID.
    private(set) var remains: [StrokeID: [Piece]] = [:]

    private let eraser: InkEraser
    private var position: SIMD2<Float>
    /// From pieces to the strokes they were cut from.
    private var origins: [StrokeID: StrokeID] = [:]

    init(eraser: InkEraser, start: SIMD2<Float>, trail: EraserTrail?) {
        self.eraser = eraser
        self.trail = trail
        position = start
    }

    /// Parts of strokes stay in the picture until the pen lifts and are covered by a preview.
    var showsPreview: Bool { eraser.mode == .partsOfStrokes }

    /// - Returns: whether the engine has erased something.
    func move(
        along samples: UnsafeBufferPointer<RawTouchSample>, with engine: InkEngineHandle
    ) -> Bool {
        var hasHit = false
        // Close enough that the circles leave no visible notches.
        let step = max(eraser.radius / 2, 0.5)
        for sample in samples where sample.x.isFinite && sample.y.isFinite {
            let start = position
            let path = SIMD2(sample.x, sample.y) - start
            let count = max(Int(min(simd_length(path) / step, 4096).rounded(.up)), 1)
            for index in 1...count {
                position = start + path * (Float(index) / Float(count))
                trail?.append(position)
                do {
                    if try engine.erase(at: position, radius: eraser.radius, mode: eraser.mode) {
                        hasHit = true
                    }
                } catch {
                    log.error("Cannot erase: \(String(describing: error), privacy: .public)")
                }
            }
        }
        return hasHit
    }

    func record(_ splits: [EraserSplitDescriptorC], _ points: [StrokePoint]) {
        var pieces: [Piece] = []
        for (index, split) in splits.enumerated() {
            let first = Int(split.first_point_offset)
            let end = first + Int(split.point_count)
            if split.point_count > 0, end <= points.count {
                pieces.append(Piece(id: split.replacementID, points: Array(points[first..<end])))
            }
            // The pieces of one stroke follow each other.
            if index + 1 == splits.count || splits[index + 1].removedID != split.removedID {
                replace(split.removedID, with: pieces)
                pieces = []
            }
        }
    }

    private func replace(_ removed: StrokeID, with pieces: [Piece]) {
        let origin = origins[removed] ?? removed
        for piece in pieces {
            origins[piece.id] = origin
        }
        guard var rest = remains[origin] else {
            remains[origin] = pieces
            return
        }
        if let index = rest.firstIndex(where: { $0.id == removed }) {
            rest.replaceSubrange(index...index, with: pieces)
        }
        remains[origin] = rest
    }
}

/// The erased area as overlapping discs.
///
/// One buffer is enough: discs are only added behind those that a frame in flight reads.
@MainActor
private final class EraserTrail {
    private let device: any MTLDevice
    private let radius: Float
    private var buffer: any MTLBuffer
    private var count = 0

    /// `nil` without memory. Erasing works without the preview.
    init?(device: any MTLDevice, radius: Float) {
        guard let buffer = Self.makeBuffer(capacity: 2048, device: device) else { return nil }
        self.device = device
        self.radius = radius
        self.buffer = buffer
    }

    var ink: LiveInk {
        LiveInk(
            content: .stamps(count: count, largestRadii: SIMD2(radius, radius), atlasID: 0),
            buffer: buffer
        )
    }

    func append(_ center: SIMD2<Float>) {
        let stride = MemoryLayout<StampInstance>.stride
        let capacity = buffer.length / stride
        if count == capacity {
            guard let larger = Self.makeBuffer(capacity: 2 * capacity, device: device) else {
                return
            }
            larger.contents().copyMemory(from: buffer.contents(), byteCount: count * stride)
            buffer = larger
        }
        buffer.contents().storeBytes(
            of: StampInstance(
                center: (center.x, center.y), size: (radius, radius), rotation_rad: 0, opacity: 1,
                rgba_packed: 0xFFFF_FFFF, texture_slot_and_seed: 0
            ),
            toByteOffset: count * stride, as: StampInstance.self
        )
        count += 1
    }

    private static func makeBuffer(capacity: Int, device: any MTLDevice) -> (any MTLBuffer)? {
        device.makeBuffer(
            length: capacity * MemoryLayout<StampInstance>.stride, options: .storageModeShared
        )
    }
}

private extension StrokeID {
    static func random() -> StrokeID {
        StrokeID(lo: .random(in: 1 ... .max), hi: .random(in: 1 ... .max))
    }
}

private extension EraserSplitDescriptorC {
    var removedID: StrokeID { StrokeID(lo: removed_id_lo, hi: removed_id_hi) }
    var replacementID: StrokeID { StrokeID(lo: replacement_id_lo, hi: replacement_id_hi) }
}

extension BrushConfigC {
    /// A black fountain pen with the values of the Rust preset.
    static let defaultPen = BrushConfigC(
        brush_kind: 0, width_source: 3, nib_rule: 1, rotation_mode: 0, base_width: 2.5,
        min_width_mul: 0.4, max_width_mul: 2.02, nib_angle_rad: .pi / 2, nib_thin: 0.6,
        streamline: 0.25, opacity: 1, rgba_packed: 0xFF00_0000, stamp_spacing: 0.18,
        // PRESSURE_CONE_85_75
        flags: 1 << 2, reserved: 0
    )
}

// MARK: - Engine

private extension InkEngineHandle {
    /// The points of the last finished stroke.
    func exportPoints() throws -> [StrokePoint] {
        try withRawHandle { engine in
            var count: UInt = 0
            try checkInk(ink_stroke_export_points(engine, nil, 0, &count))
            guard count > 0 else { return [] }
            let capacity = count
            return try Array(unsafeUninitializedCapacity: Int(capacity)) { buffer, written in
                var exported: UInt = 0
                try checkInk(
                    ink_stroke_export_points(engine, buffer.baseAddress, capacity, &exported)
                )
                written = Int(exported)
            }
        }
    }

    func clearPage() throws {
        try withRawHandle { engine in
            try checkInk(ink_page_clear(engine))
        }
    }

    func cutLasso(_ xy: [Float], highlighterOnly: Bool, initialCapacity: Int) async throws {
        try await Task.detached(priority: .userInitiated) { [self] in
            try withRawHandle { engine in
                try xy.withUnsafeBufferPointer { path in
                    var touched: UInt = 0
                    func attempt(_ capacity: Int) -> InkStatus {
                        withUnsafeTemporaryAllocation(of: UInt64.self, capacity: capacity * 2) { ids in
                            InkStatus(ffiRaw: ink_eraser_lasso_slice(
                                engine, path.baseAddress, UInt(path.count / 2), highlighterOnly ? 1 : 0,
                                ids.baseAddress, ids.baseAddress?.advanced(by: capacity),
                                UInt(capacity), &touched
                            ))
                        }
                    }
                    var status = attempt(max(initialCapacity, 64))
                    if status == .bufferTooSmall { status = attempt(max(Int(touched), 64)) }
                    guard status.isOk else { throw MetalRingError.ffiError(status) }
                }
            }
        }.value
    }

    /// - Returns: whether any stroke was touched.
    func erase(at point: SIMD2<Float>, radius: Float, mode: InkEraser.Mode) throws -> Bool {
        try withRawHandle { engine in
            var touched: UInt = 0
            func attempt(capacity: Int) -> InkStatus {
                withUnsafeTemporaryAllocation(of: UInt64.self, capacity: 2 * capacity) { ids in
                    InkStatus(ffiRaw: ink_eraser_move_slice(
                        engine, point.x, point.y, radius, mode.rawValue, ids.baseAddress,
                        ids.baseAddress?.advanced(by: capacity), UInt(capacity), &touched
                    ))
                }
            }
            var status = attempt(capacity: 64)
            if status == .bufferTooSmall {
                // Nothing is erased yet, and `touched` says how many there are.
                status = attempt(capacity: max(Int(touched), 64))
            }
            guard status.isOk else { throw MetalRingError.ffiError(status) }
            return touched > 0
        }
    }

    /// What the eraser or a scribble has removed since the last call, and what replaces it.
    func drainEraserSplits() throws -> (splits: [EraserSplitDescriptorC], points: [StrokePoint]) {
        try withRawHandle { engine in
            var splitCount: UInt = 0
            var pointCount: UInt = 0
            try checkInk(
                ink_eraser_drain_splits(engine, nil, 0, &splitCount, nil, 0, &pointCount)
            )
            guard splitCount > 0 else { return ([], []) }
            // Null would ask for the counts again, so even no points need an address.
            let pointCapacity = max(pointCount, 1)
            let splitCapacity = splitCount
            var splits = Array(repeating: EraserSplitDescriptorC(), count: Int(splitCapacity))
            var points = Array(repeating: StrokePoint(), count: Int(pointCapacity))
            try checkInk(ink_eraser_drain_splits(
                engine, &splits, splitCapacity, &splitCount, &points, pointCapacity, &pointCount
            ))
            return (splits, points)
        }
    }
}
