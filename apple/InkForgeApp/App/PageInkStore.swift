import CoreGraphics
import Foundation
import InkCoreFFI
import Metal
import os
import simd

private let log = Logger(subsystem: "com.inkforge.notes", category: "PageInkStore")

/// Strokes that leave and enter the drawing order of a page.
struct InkChange: Sendable {
    struct Placed: Sendable {
        let index: Int
        let stroke: StoredStroke
    }

    /// Indices before the change.
    var removals: Set<Int> = []
    /// Indices after the change, ascending.
    var insertions: [Placed] = []

    var isEmpty: Bool { removals.isEmpty && insertions.isEmpty }
}

/// What a page looks like at one moment. Strokes that could not be drawn are missing.
struct PagePicture: Sendable {
    fileprivate(set) var strokes: [StrokeGeometry] = []
    /// Covers every difference to the picture made before this one. Null when there is none.
    fileprivate(set) var changedRect = CGRect.null

    func geometry(of id: StrokeID) -> StrokeGeometry? {
        strokes.last { $0.id == id }
    }
}

/// The finished ink of one page: the strokes that are saved, and the picture that is drawn.
///
/// The two change separately. `strokes` is up to date as soon as the pen lifts, so nothing is lost
/// when the app stops right then. The picture follows when the geometry is ready, in one step, so
/// tiles never see half of a change.
final class PageInkStore: PageInkSource {
    private struct State: Sendable {
        var strokes: [StoredStroke] = []
        var picture: [StrokeGeometry] = []
        var revision: UInt64 = 0
        var retired = false
    }

    private let state = OSAllocatedUnfairLock(initialState: State())
    private let mesher: StrokeMesher

    /// - Parameter scratchCapacity: vertices or stamps the first try has room for.
    init(device: any MTLDevice, scratchCapacity: Int = 4096) {
        mesher = StrokeMesher(device: device, scratchCapacity: scratchCapacity)
    }

    // MARK: - Strokes

    /// In drawing order.
    var strokes: [StoredStroke] {
        state.withLock { $0.strokes }
    }

    func load(_ strokes: [StoredStroke]) {
        state.withLock { $0.strokes = strokes }
    }

    /// - Returns: the change that takes the stroke back.
    func append(_ stroke: StoredStroke) -> InkChange {
        state.withLock {
            $0.strokes.append(stroke)
            return InkChange(removals: [$0.strokes.count - 1])
        }
    }

    /// Puts other strokes, or none, in the place of some strokes.
    ///
    /// - Returns: the change that takes this back.
    func replace(_ replacements: [StrokeID: [StoredStroke]]) -> InkChange {
        state.withLock { state in
            var change = InkChange()
            var newIndex = 0
            for (index, stroke) in state.strokes.enumerated() {
                guard let pieces = replacements[stroke.id] else {
                    newIndex += 1
                    continue
                }
                change.removals.insert(index)
                for piece in pieces {
                    change.insertions.append(.init(index: newIndex, stroke: piece))
                    newIndex += 1
                }
            }
            return Self.apply(change, to: &state.strokes)
        }
    }

    /// - Returns: the change that takes this back.
    func apply(_ change: InkChange) -> InkChange {
        state.withLock { Self.apply(change, to: &$0.strokes) }
    }

    private static func apply(_ change: InkChange, to strokes: inout [StoredStroke]) -> InkChange {
        guard !change.isEmpty else { return change }
        var inverse = InkChange()
        var kept: [StoredStroke] = []
        kept.reserveCapacity(strokes.count)
        for (index, stroke) in strokes.enumerated() {
            if change.removals.contains(index) {
                inverse.insertions.append(.init(index: index, stroke: stroke))
            } else {
                kept.append(stroke)
            }
        }
        var result: [StoredStroke] = []
        result.reserveCapacity(kept.count + change.insertions.count)
        var next = 0
        for placed in change.insertions {
            while result.count < placed.index, next < kept.count {
                result.append(kept[next])
                next += 1
            }
            inverse.removals.insert(result.count)
            result.append(placed.stroke)
        }
        result.append(contentsOf: kept[next...])
        strokes = result
        return inverse
    }

    // MARK: - Picture

    var revision: UInt64 {
        state.withLock { $0.revision }
    }

    /// A closed or parked page never needs a queued picture. Stop before making GPU buffers.
    func retire() {
        state.withLock { $0.retired = true }
    }

    /// Draws `strokes` off the main thread. Only strokes that the picture before did not have cost
    /// time. Wait for one picture before asking for the next.
    func makePicture(of strokes: [StoredStroke]) async -> PagePicture {
        let mesher = self.mesher
        let state = self.state
        return await withCheckedContinuation { continuation in
            MeshingWorker.shared.queue.async {
                let picture = mesher.makePicture(of: strokes) { state.withLock { $0.retired } }
                continuation.resume(returning: picture)
            }
        }
    }

    /// Hands `picture` to the tiles.
    ///
    /// - Returns: the new revision.
    @discardableResult
    func show(_ picture: PagePicture) -> UInt64 {
        state.withLock {
            $0.picture = picture.strokes
            $0.revision += 1
            return $0.revision
        }
    }

    /// Copy-on-write snapshot for an eyedropper gesture. No meshing or lookup under the lock.
    func eyedropperSnapshot() -> (strokes: [StoredStroke], geometry: [StrokeGeometry]) {
        state.withLock { ($0.strokes, $0.picture) }
    }

    func strokes(in pageRect: CGRect, plane: InkPlane) -> [StrokeGeometry] {
        let picture = state.withLock { $0.picture }
        return picture.filter { plane.contains($0.role) && $0.bounds.intersects(pageRect) }
    }
}

// MARK: - Geometry

/// Exactly one engine for finished strokes, including cancelled or queued page loads.
/// Only this serial queue accesses the handle. Geometry caches still belong to each store.
private final class MeshingWorker: @unchecked Sendable {
    static let shared = MeshingWorker()
    let queue = DispatchQueue(
        label: "com.inkforge.app.strokes", qos: .userInteractive, autoreleaseFrequency: .workItem
    )
    private var handle: InkEngineHandle?

    func withStroke<T>(_ stroke: StoredStroke, draw: (InkEngineHandle) throws -> T) throws -> T {
        dispatchPrecondition(condition: .onQueue(queue))
        let engine = try handle ?? InkEngineHandle()
        handle = engine
        defer {
            do { try engine.removeStroke(stroke.id) }
            catch { handle = nil }
        }
        try engine.upsertStroke(stroke)
        return try draw(engine)
    }
}

/// Turns stored strokes into geometry.
///
/// Concurrency safety (`@unchecked Sendable`): after `init` only the shared worker touches the state.
private final class StrokeMesher: @unchecked Sendable {
    /// More than the engine can make of one stroke.
    private static let scratchLimit = 1 << 20

    private let device: any MTLDevice
    /// The strokes of the last picture.
    private var known: [StrokeID: StrokeGeometry] = [:]
    /// Not tried again.
    private var failed: Set<StrokeID> = []
    private let scratchCapacity: Int
    private lazy var vertices = Array(repeating: InkRibbonVertex(), count: scratchCapacity)
    private lazy var stamps = Array(repeating: StampInstance(), count: scratchCapacity)

    init(device: any MTLDevice, scratchCapacity: Int) {
        self.device = device
        self.scratchCapacity = scratchCapacity
    }

    func makePicture(of strokes: [StoredStroke], retired: () -> Bool) -> PagePicture {
        guard !retired() else { return PagePicture() }
        var picture = PagePicture()
        picture.strokes.reserveCapacity(strokes.count)
        var drawn: [StrokeID: StrokeGeometry] = [:]
        drawn.reserveCapacity(strokes.count)
        for stroke in strokes {
            if picture.strokes.count.isMultiple(of: 32), retired() { return PagePicture() }
            let geometry: StrokeGeometry
            if let old = known.removeValue(forKey: stroke.id) {
                geometry = old
            } else if let new = mesh(stroke) {
                geometry = new
                picture.changedRect = picture.changedRect.union(new.bounds)
            } else {
                continue
            }
            picture.strokes.append(geometry)
            drawn[stroke.id] = geometry
        }
        for gone in known.values {
            picture.changedRect = picture.changedRect.union(gone.bounds)
        }
        known = drawn
        return picture
    }

    private func mesh(_ stroke: StoredStroke) -> StrokeGeometry? {
        guard !failed.contains(stroke.id) else { return nil }
        do {
            return try MeshingWorker.shared.withStroke(stroke) { engine in
                try stroke.brush.isStamped
                    ? meshStamps(of: stroke, with: engine) : meshRibbon(of: stroke, with: engine)
            }
        } catch {
            failed.insert(stroke.id)
            log.error("""
                No geometry for a stroke of \(stroke.points.count) points: \
                \(String(describing: error), privacy: .public)
                """)
            return nil
        }
    }

    private func meshRibbon(
        of stroke: StoredStroke, with engine: InkEngineHandle
    ) throws -> StrokeGeometry? {
        var patch = StrokePatchHeader()
        let count = try fillGrowing(&vertices, blank: InkRibbonVertex(), limit: Self.scratchLimit) {
            try engine.renderRibbon(of: stroke.id, into: $0, patch: &patch)
        }
        guard count > 0 else { return nil }
        return StrokeGeometry(
            id: stroke.id, role: stroke.brush.inkRole, content: .ribbon(vertexCount: count),
            buffer: try makeBuffer(vertices, count: count), bounds: patch.bounds
        )
    }

    private func meshStamps(
        of stroke: StoredStroke, with engine: InkEngineHandle
    ) throws -> StrokeGeometry? {
        var patch = StrokePatchHeader()
        let count = try fillGrowing(&stamps, blank: StampInstance(), limit: Self.scratchLimit) {
            try engine.renderStamps(of: stroke.id, into: $0, patch: &patch)
        }
        guard count > 0 else { return nil }
        let content = stamps.withUnsafeBufferPointer {
            StrokeGeometry.Content(stamps: UnsafeBufferPointer(rebasing: $0[..<count]))
        }
        return StrokeGeometry(
            id: stroke.id, role: stroke.brush.inkRole, content: content,
            buffer: try makeBuffer(stamps, count: count), bounds: patch.bounds
        )
    }

    /// Exactly as large as its contents.
    private func makeBuffer<Element>(_ elements: [Element], count: Int) throws -> any MTLBuffer {
        let buffer = elements.withUnsafeBytes { bytes in
            bytes.baseAddress.flatMap {
                device.makeBuffer(
                    bytes: $0, length: count * MemoryLayout<Element>.stride,
                    options: .storageModeShared
                )
            }
        }
        guard let buffer else { throw MetalRingError.allocationFailed }
        return buffer
    }
}

/// Calls `fill` again with a larger buffer while the size of the buffer is all that is wrong.
/// Any other error, `outOfMemory` above all, would only repeat itself.
func fillGrowing<Element>(
    _ scratch: inout [Element],
    blank: Element,
    limit: Int,
    _ fill: (UnsafeMutableBufferPointer<Element>) throws -> Int
) throws -> Int {
    while true {
        do {
            return try scratch.withUnsafeMutableBufferPointer { try fill($0) }
        } catch MetalRingError.ffiError(.bufferTooSmall) where scratch.count < limit {
            scratch = Array(repeating: blank, count: min(max(2 * scratch.count, 1), limit))
        }
    }
}

// MARK: - Brushes

extension BrushConfigC {
    /// Pencil and watercolour. The ribbon functions give nothing for them.
    var isStamped: Bool { brush_kind == 4 || brush_kind == 6 }

    var inkRole: InkStrokeRole {
        switch brush_kind {
        case 5: .highlighter
        case 6: .isolated
        default: .ink
        }
    }
}

extension StrokeGeometry.Content {
    init(stamps: UnsafeBufferPointer<StampInstance>) {
        var largest = SIMD2<Float>.zero
        for stamp in stamps {
            largest = simd_max(largest, SIMD2(stamp.size.0, stamp.size.1))
        }
        // All stamps of a stroke have the same tip.
        let tip = (stamps.first?.texture_slot_and_seed ?? 0) & 0x7FFF
        self = .stamps(count: stamps.count, largestRadii: largest, atlasID: UInt16(tip))
    }
}

private extension StrokePatchHeader {
    var bounds: CGRect {
        CGRect(
            x: CGFloat(dirty_min.0), y: CGFloat(dirty_min.1),
            width: CGFloat(dirty_max.0 - dirty_min.0), height: CGFloat(dirty_max.1 - dirty_min.1)
        )
    }
}

// MARK: - Engine

func checkInk(_ rawStatus: Int32) throws {
    let status = InkStatus(ffiRaw: rawStatus)
    guard status.isOk else { throw MetalRingError.ffiError(status) }
}

extension InkEngineHandle {
    /// Adds a stroke to the engine's page or replaces it.
    func upsertStroke(_ stroke: StoredStroke) throws {
        try withRawHandle { engine in
            var brush = stroke.brush
            try stroke.points.withUnsafeBufferPointer { points in
                try checkInk(ink_page_upsert_stroke(
                    engine, stroke.id.lo, stroke.id.hi, stroke.layerID, &brush,
                    points.baseAddress, UInt(points.count)
                ))
            }
        }
    }

    /// Does nothing when the engine's page has no such stroke.
    func removeStroke(_ id: StrokeID) throws {
        try withRawHandle { engine in
            try checkInk(ink_page_remove_stroke(engine, id.lo, id.hi))
        }
    }
}

/// The only calls of the functions that draw stored strokes (docs/CONTRACTS.md section 3.2).
private extension InkEngineHandle {
    func renderRibbon(
        of id: StrokeID,
        into output: UnsafeMutableBufferPointer<InkRibbonVertex>,
        patch: inout StrokePatchHeader
    ) throws -> Int {
        try withRawHandle { engine in
            try Self.count(in: ink_page_render_ribbon_into(
                engine, id.lo, id.hi, output.baseAddress, UInt(output.count), &patch
            ), from: engine)
        }
    }

    func renderStamps(
        of id: StrokeID,
        into output: UnsafeMutableBufferPointer<StampInstance>,
        patch: inout StrokePatchHeader
    ) throws -> Int {
        try withRawHandle { engine in
            try Self.count(in: ink_page_render_stamps_into(
                engine, id.lo, id.hi, output.baseAddress, UInt(output.count), &patch
            ), from: engine)
        }
    }

    static func count(in packed: UInt64, from engine: OpaquePointer) throws -> Int {
        guard packed != .max else {
            throw MetalRingError.ffiError(InkStatus(ffiRaw: ink_get_last_error(engine)))
        }
        return Int(packed & 0xFFFF_FFFF)
    }
}
