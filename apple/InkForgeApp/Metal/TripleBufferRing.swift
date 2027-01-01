import Foundation
import InkCoreFFI
import Metal
import os
import simd

/// Swift-native representation of Rust's `#[repr(i32)] InkFfiStatus`.
///
/// `cbindgen` emits `typedef int32_t InkFfiStatus;` in `ink_core.h`, which Swift imports as
/// `Int32`. Wrapping the raw C status code in a typed `Sendable` enum keeps all status checks
/// exhaustive and type-safe under Swift 6 strict concurrency.
public enum InkStatus: Int32, Sendable, Equatable, Error {
    case ok = 0
    case nullPointer = -1
    case bufferTooSmall = -2
    case invalidHandle = -3
    case invalidArgument = -4
    case outOfMemory = -5
    case strokeNotActive = -6
    case internalPanic = -99

    /// Converts a raw `InkFfiStatus` (`Int32`) returned by `InkCoreFFI` into a typed `InkStatus`.
    @inline(__always)
    public init(ffiRaw: Int32) {
        self = InkStatus(rawValue: ffiRaw) ?? .internalPanic
    }

    @inline(__always)
    public var isOk: Bool {
        self == .ok
    }
}

/// Per-frame GPU uniform buffer (16-byte SIMD aligned, exact 80 bytes).
///
/// Matches `docs/specs/03_rust_c_abi_and_metal3_renderer.md` (`T-014` §3):
/// - `+0x00` (64 B): `viewProjection` (`simd_float4x4`)
/// - `+0x40` (8 B): `viewportSizePx` (`SIMD2<Float>`)
/// - `+0x48` (4 B): `zoomScale` (`Float`)
/// - `+0x4C` (4 B): `timeSec` (`Float`)
public struct FrameUniforms: Sendable, Equatable {
    /// Required 256-byte constant buffer offset alignment on Apple Silicon Metal 3.
    public static let alignedBufferStride: Int = 256

    public var viewProjection: simd_float4x4
    public var viewportSizePx: SIMD2<Float>
    public var zoomScale: Float
    public var timeSec: Float

    public init(
        viewProjection: simd_float4x4 = matrix_identity_float4x4,
        viewportSizePx: SIMD2<Float> = .zero,
        zoomScale: Float = 1.0,
        timeSec: Float = 0.0
    ) {
        self.viewProjection = viewProjection
        self.viewportSizePx = viewportSizePx
        self.zoomScale = zoomScale
        self.timeSec = timeSec
    }
}

/// Errors emitted by `TripleBufferRing`, `InkEngineHandle`, and `ZeroCopyStrokeBridge`.
public enum MetalRingError: Error, Sendable, Equatable {
    case allocationFailed
    case invalidCapacity
    case capacityLimitExceeded
    case ffiError(InkStatus)
    case backgroundExecutionBlocked
}

/// Gesture classification emitted by `ink_stroke_end`.
public enum StrokeGestureKind: UInt8, Sendable, Equatable {
    case normalStroke = 0
    case autoShapeSnapped = 1
    case scribbleErased = 2

    public init(ffiRaw: UInt8) {
        self = StrokeGestureKind(rawValue: ffiRaw) ?? .normalStroke
    }
}

/// Result of a zero-copy tessellation pass directly into an active `TripleBufferRing` slot.
public struct TessellationResult: Sendable, Equatable {
    public let firstOffset: Int
    public let elementCount: Int
    public let patch: StrokePatchHeader
    public let didGrowBuffer: Bool

    public init(
        firstOffset: Int,
        elementCount: Int,
        patch: StrokePatchHeader,
        didGrowBuffer: Bool
    ) {
        self.firstOffset = firstOffset
        self.elementCount = elementCount
        self.patch = patch
        self.didGrowBuffer = didGrowBuffer
    }

    public static func == (lhs: TessellationResult, rhs: TessellationResult) -> Bool {
        lhs.firstOffset == rhs.firstOffset
            && lhs.elementCount == rhs.elementCount
            && lhs.didGrowBuffer == rhs.didGrowBuffer
            && strokePatchHeadersEqual(lhs.patch, rhs.patch)
    }
}

/// Result of finalizing an active stroke via `ink_stroke_end`.
public struct StrokeEndResult: Sendable, Equatable {
    public let vertexCount: Int
    public let gestureKind: StrokeGestureKind
    public let patch: StrokePatchHeader
    public let didGrowBuffer: Bool
    /// `true` when the stroke was too large for the engine to draw (`InkStatus.outOfMemory`).
    /// `vertexCount` is 0, but the stroke is finished and its points can be exported and saved.
    public let isTooLargeToDraw: Bool

    public init(
        vertexCount: Int,
        gestureKind: StrokeGestureKind,
        patch: StrokePatchHeader,
        didGrowBuffer: Bool,
        isTooLargeToDraw: Bool = false
    ) {
        self.vertexCount = vertexCount
        self.gestureKind = gestureKind
        self.patch = patch
        self.didGrowBuffer = didGrowBuffer
        self.isTooLargeToDraw = isTooLargeToDraw
    }

    public static func == (lhs: StrokeEndResult, rhs: StrokeEndResult) -> Bool {
        lhs.vertexCount == rhs.vertexCount
            && lhs.gestureKind == rhs.gestureKind
            && lhs.didGrowBuffer == rhs.didGrowBuffer
            && lhs.isTooLargeToDraw == rhs.isTooLargeToDraw
            && strokePatchHeadersEqual(lhs.patch, rhs.patch)
    }
}

@inline(__always)
private func strokePatchHeadersEqual(_ lhs: StrokePatchHeader, _ rhs: StrokePatchHeader) -> Bool {
    lhs.stroke_id_lo == rhs.stroke_id_lo
        && lhs.stroke_id_hi == rhs.stroke_id_hi
        && lhs.first_vertex_offset == rhs.first_vertex_offset
        && lhs.vertex_count == rhs.vertex_count
        && lhs.frozen_vertex_count == rhs.frozen_vertex_count
        && lhs.stamp_count == rhs.stamp_count
        && lhs.dirty_min.0 == rhs.dirty_min.0
        && lhs.dirty_min.1 == rhs.dirty_min.1
        && lhs.dirty_max.0 == rhs.dirty_max.0
        && lhs.dirty_max.1 == rhs.dirty_max.1
}

/// Triple-buffered zero-copy Apple Silicon Unified Memory (`storageModeShared`) ring.
///
/// Pre-allocates 3 `.storageModeShared` `MTLBuffer` slices at initialization so the 120 Hz render
/// loop performs zero `makeBuffer` calls, zero `memcpy`, and zero ARC traffic on the hot path.
///
/// Concurrency invariants (`@unchecked Sendable`):
/// - Slot advancement (`advanceSlot`), active buffer mutation (`growActiveSlot`), and CPU writes
///   through `activeRawPointer()` are serialized by the render loop and bounded by
///   `FrameSynchronizer`'s 3-frame semaphore so CPU and GPU never touch the same slot concurrently.
/// - Deferred buffer retirement (`retiredBuffers`) is synchronized across render and Metal GPU
///   completion threads via `OSAllocatedUnfairLock`.
public final class TripleBufferRing<Element>: @unchecked Sendable {
    /// Fixed number of in-flight ring slots matching `FrameSynchronizer.defaultMaxInFlightFrames`.
    public static var slotCount: Int { 3 }

    /// Maximum element capacity per slot (524,288 vertices = ~12 MiB for 24 B ribbon vertices).
    public static var defaultMaxCapacity: Int { 524_288 }

    /// Spec §4.1 budget: 16,384 lightweight `InkRibbonVertex` elements per slot (384 KiB × 3).
    public static var liveRibbonCapacity: Int { 16_384 }

    /// Spec §4.1 budget: 8,192 full `InkVertex` elements per slot (448 KiB × 3).
    public static var fullVertexCapacity: Int { 8_192 }

    /// Spec §4.1 budget: 8,192 `StampInstance` elements per slot (256 KiB × 3).
    public static var stampCapacity: Int { 8_192 }

    /// Spec §4.1 budget: 2,048 ephemeral predicted/laser `InkRibbonVertex` elements per slot.
    public static var ephemeralCapacity: Int { 2_048 }

    private let device: any MTLDevice
    private let label: String
    private let elementStride: Int
    private let minimumByteLength: Int
    private var buffers: [any MTLBuffer]
    private var slotCapacities: [Int]
    private let retiredBuffersLock: OSAllocatedUnfairLock<[[any MTLBuffer]]>

    public let maxCapacity: Int
    public private(set) var activeSlotIndex: Int = 0

    /// Capacity (in `Element`s) currently allocated for the active slot.
    ///
    /// Returns the exact capacity of `activeSlotIndex` so deferred per-slot growth never
    /// over-reports capacity to Rust when switching to another slot that has not yet grown.
    @inline(__always)
    public var capacityPerSlot: Int {
        slotCapacities[activeSlotIndex]
    }

    /// Creates a pre-allocated 3-slot `.storageModeShared` `MTLBuffer` ring.
    public init(
        device: any MTLDevice,
        initialCapacity: Int,
        maxCapacity: Int = TripleBufferRing<Element>.defaultMaxCapacity,
        label: String = "InkForge.TripleBufferRing"
    ) throws {
        let stride = MemoryLayout<Element>.stride
        guard initialCapacity > 0, maxCapacity >= initialCapacity, stride > 0 else {
            throw MetalRingError.invalidCapacity
        }

        let minBytes = (Element.self == FrameUniforms.self) ? FrameUniforms.alignedBufferStride : stride
        let byteLength = try Self.checkedByteLength(
            capacity: initialCapacity,
            stride: stride,
            minimumByteLength: minBytes
        )

        var allocated: [any MTLBuffer] = []
        allocated.reserveCapacity(Self.slotCount)

        for slot in 0..<Self.slotCount {
            guard let buffer = device.makeBuffer(length: byteLength, options: .storageModeShared) else {
                throw MetalRingError.allocationFailed
            }
            buffer.label = "\(label).slot\(slot)"
            _ = buffer.contents().bindMemory(to: Element.self, capacity: initialCapacity)
            allocated.append(buffer)
        }

        self.device = device
        self.label = label
        self.elementStride = stride
        self.minimumByteLength = minBytes
        self.buffers = allocated
        self.slotCapacities = Array(repeating: initialCapacity, count: Self.slotCount)
        self.retiredBuffersLock = OSAllocatedUnfairLock(
            uncheckedState: Array(repeating: [], count: Self.slotCount)
        )
        self.maxCapacity = maxCapacity
    }

    /// Advances to the next ring slot (`0 -> 1 -> 2 -> 0`) after `FrameSynchronizer.acquireSlot()`.
    @discardableResult
    public func advanceSlot() -> Int {
        activeSlotIndex = (activeSlotIndex + 1) % Self.slotCount
        return activeSlotIndex
    }

    /// Returns the raw Unified Memory pointer of the active slot for direct zero-copy Rust writes.
    @inline(__always)
    public func activeRawPointer() -> UnsafeMutablePointer<Element> {
        buffers[activeSlotIndex].contents().assumingMemoryBound(to: Element.self)
    }

    /// Active slot's `.storageModeShared` `MTLBuffer` for `MTLRenderCommandEncoder.setVertexBuffer`.
    @inline(__always)
    public var activeBuffer: any MTLBuffer {
        buffers[activeSlotIndex]
    }

    /// Returns the `MTLBuffer` currently assigned to `slot` (`0..<3`).
    public func buffer(forSlot slot: Int) -> any MTLBuffer {
        buffers[Self.normalizeSlot(slot)]
    }

    /// Returns the allocated element capacity for `slot` (`0..<3`).
    public func capacity(forSlot slot: Int) -> Int {
        slotCapacities[Self.normalizeSlot(slot)]
    }

    /// Grows the active slot using 2x doubling up to `maxCapacity` to accommodate at least
    /// `minimumCapacity` elements.
    ///
    /// The previous `MTLBuffer` is stashed in `retiredBuffers[activeSlotIndex]` under lock and
    /// stays alive until the GPU completion handler calls `releaseRetiredBuffers(forSlot:)`.
    public func growActiveSlot(minimumCapacity: Int) throws {
        guard minimumCapacity > 0 else {
            throw MetalRingError.invalidCapacity
        }
        guard minimumCapacity <= maxCapacity else {
            throw MetalRingError.capacityLimitExceeded
        }

        let slot = activeSlotIndex
        let currentCapacity = slotCapacities[slot]
        if minimumCapacity <= currentCapacity {
            return
        }

        var targetCapacity = currentCapacity
        while targetCapacity < minimumCapacity {
            let (doubled, overflow) = targetCapacity.multipliedReportingOverflow(by: 2)
            if overflow || doubled >= maxCapacity {
                targetCapacity = maxCapacity
                break
            }
            targetCapacity = doubled
        }

        let byteLength = try Self.checkedByteLength(
            capacity: targetCapacity,
            stride: elementStride,
            minimumByteLength: minimumByteLength
        )

        guard let replacement = device.makeBuffer(length: byteLength, options: .storageModeShared) else {
            throw MetalRingError.allocationFailed
        }
        replacement.label = "\(label).slot\(slot).cap\(targetCapacity)"
        _ = replacement.contents().bindMemory(to: Element.self, capacity: targetCapacity)

        let previousBuffer = buffers[slot]
        buffers[slot] = replacement
        slotCapacities[slot] = targetCapacity

        retiredBuffersLock.withLockUnchecked { retired in
            retired[slot].append(previousBuffer)
        }
    }

    /// Releases all retired buffers for `slot` once the GPU command buffer for that slot completes.
    ///
    /// Safe to call from `@Sendable` `MTLCommandBuffer.addCompletedHandler` closures.
    /// Buffer deallocation executes outside the unfair lock to keep lock hold time minimal.
    public func releaseRetiredBuffers(forSlot slot: Int) {
        let normalized = Self.normalizeSlot(slot)
        let drained: [any MTLBuffer] = retiredBuffersLock.withLockUnchecked { retired in
            guard !retired[normalized].isEmpty else {
                return []
            }
            let buffersToRelease = retired[normalized]
            retired[normalized].removeAll(keepingCapacity: true)
            return buffersToRelease
        }
        _ = drained
    }

    /// Returns the number of retired buffers still retained for `slot` (for unit test verification).
    public func retiredBufferCount(forSlot slot: Int) -> Int {
        let normalized = Self.normalizeSlot(slot)
        return retiredBuffersLock.withLockUnchecked { retired in
            retired[normalized].count
        }
    }

    @inline(__always)
    private static func normalizeSlot(_ slot: Int) -> Int {
        let rem = slot % slotCount
        return rem >= 0 ? rem : rem + slotCount
    }

    private static func checkedByteLength(
        capacity: Int,
        stride: Int,
        minimumByteLength: Int
    ) throws -> Int {
        let (bytes, overflow) = capacity.multipliedReportingOverflow(by: stride)
        guard !overflow, bytes > 0 else {
            throw MetalRingError.invalidCapacity
        }
        return max(bytes, minimumByteLength)
    }
}

public extension TripleBufferRing where Element == InkRibbonVertex {
    /// Factory matching Spec §4.1 live vector ribbon budget (`16,384 × 24 B × 3 = 1.125 MiB`).
    static func makeLiveRibbonRing(
        device: any MTLDevice,
        label: String = "InkForge.LiveRibbonRing"
    ) throws -> TripleBufferRing<InkRibbonVertex> {
        try TripleBufferRing<InkRibbonVertex>(
            device: device,
            initialCapacity: liveRibbonCapacity,
            maxCapacity: defaultMaxCapacity,
            label: label
        )
    }

    /// Factory matching Spec §4.1 ephemeral predicted/laser overlay budget (`2,048 × 24 B × 3`).
    static func makeEphemeralRing(
        device: any MTLDevice,
        label: String = "InkForge.EphemeralRing"
    ) throws -> TripleBufferRing<InkRibbonVertex> {
        try TripleBufferRing<InkRibbonVertex>(
            device: device,
            initialCapacity: ephemeralCapacity,
            maxCapacity: defaultMaxCapacity,
            label: label
        )
    }
}

public extension TripleBufferRing where Element == InkVertex {
    /// Factory matching Spec §4.1 full 56-byte vertex budget (`8,192 × 56 B × 3 = 1.31 MiB`).
    static func makeFullVertexRing(
        device: any MTLDevice,
        label: String = "InkForge.FullVertexRing"
    ) throws -> TripleBufferRing<InkVertex> {
        try TripleBufferRing<InkVertex>(
            device: device,
            initialCapacity: fullVertexCapacity,
            maxCapacity: defaultMaxCapacity,
            label: label
        )
    }
}

public extension TripleBufferRing where Element == StampInstance {
    /// Factory matching Spec §4.1 stamp instance budget (`8,192 × 32 B × 3 = 768 KiB`).
    static func makeStampRing(
        device: any MTLDevice,
        label: String = "InkForge.StampRing"
    ) throws -> TripleBufferRing<StampInstance> {
        try TripleBufferRing<StampInstance>(
            device: device,
            initialCapacity: stampCapacity,
            maxCapacity: defaultMaxCapacity,
            label: label
        )
    }
}

public extension TripleBufferRing where Element == FrameUniforms {
    /// Factory matching Spec §4.1 aligned uniform ring (`3 × 256 B = 768 B`).
    static func makeUniformRing(
        device: any MTLDevice,
        label: String = "InkForge.FrameUniformsRing"
    ) throws -> TripleBufferRing<FrameUniforms> {
        try TripleBufferRing<FrameUniforms>(
            device: device,
            initialCapacity: 1,
            maxCapacity: 1,
            label: label
        )
    }
}

/// Single-owner RAII wrapper around the opaque Rust `InkEngine` handle (`InkCoreFFI`).
///
/// Guarantees `ink_engine_destroy` is invoked at most once (either via explicit `close()` or
/// `deinit`) and nulls out the stored pointer atomically under `OSAllocatedUnfairLock`, eliminating
/// double-free and use-after-free bugs.
public final class InkEngineHandle: @unchecked Sendable {
    private let handleLock: OSAllocatedUnfairLock<OpaquePointer?>

    /// Compiled Rust hot-path C-ABI version (`ink_core_abi_version()`).
    public static var abiVersion: UInt32 {
        ink_core_abi_version()
    }

    /// Allocates a new Rust `InkEngine` with pre-reserved hot-path vertex and stamp capacities.
    public init(
        maxVertexCapacity: Int = TripleBufferRing<InkRibbonVertex>.liveRibbonCapacity,
        maxStampCapacity: Int = TripleBufferRing<StampInstance>.stampCapacity
    ) throws {
        guard maxVertexCapacity > 0, maxStampCapacity > 0 else {
            throw MetalRingError.invalidCapacity
        }
        guard let created = ink_engine_create(UInt(maxVertexCapacity), UInt(maxStampCapacity)) else {
            throw MetalRingError.allocationFailed
        }
        self.handleLock = OSAllocatedUnfairLock(uncheckedState: created)
    }

    deinit {
        close()
    }

    /// Deterministically destroys the underlying `InkEngine` once and clears the pointer.
    /// Subsequent calls are safe no-ops.
    public func close() {
        let pointerToDestroy: OpaquePointer? = handleLock.withLockUnchecked { ptr in
            let current = ptr
            ptr = nil
            return current
        }
        if let pointerToDestroy {
            ink_engine_destroy(pointerToDestroy)
        }
    }

    /// Returns `true` if the underlying `InkEngine` has already been destroyed via `close()`.
    public var isClosed: Bool {
        handleLock.withLockUnchecked { $0 == nil }
    }

    /// Reads `ink_get_last_error` without mutating engine state.
    public var lastError: InkStatus {
        handleLock.withLockUnchecked { ptr in
            guard let ptr else {
                return .invalidHandle
            }
            return InkStatus(ffiRaw: ink_get_last_error(ptr))
        }
    }

    /// Executes `body` with exclusive locked access to the live `OpaquePointer`.
    /// Throws `MetalRingError.ffiError(.invalidHandle)` if the engine has been closed.
    public func withRawHandle<R>(_ body: (OpaquePointer) throws -> R) throws -> R {
        try handleLock.withLockUnchecked { ptr in
            guard let ptr else {
                throw MetalRingError.ffiError(.invalidHandle)
            }
            return try body(ptr)
        }
    }

    /// Starts a new active stroke (`ink_stroke_begin`).
    public func beginStroke(
        strokeIdLo: UInt64,
        strokeIdHi: UInt64,
        layerId: UInt32 = 0,
        brush: BrushConfigC
    ) throws {
        try withRawHandle { ptr in
            var brushConfig = brush
            let status = InkStatus(
                ffiRaw: ink_stroke_begin(ptr, strokeIdLo, strokeIdHi, layerId, &brushConfig)
            )
            guard status.isOk else {
                throw MetalRingError.ffiError(status)
            }
        }
    }

    /// Pushes a zero-copy buffer of 240 Hz `RawTouchSample`s (`ink_push_samples`).
    public func pushSamples(_ samples: UnsafeBufferPointer<RawTouchSample>) throws {
        try withRawHandle { ptr in
            let status = InkStatus(
                ffiRaw: ink_push_samples(ptr, samples.baseAddress, UInt(samples.count))
            )
            guard status.isOk else {
                throw MetalRingError.ffiError(status)
            }
        }
    }

    /// Convenience overload forwarding a contiguous Swift array directly via `withUnsafeBufferPointer`.
    public func pushSamples(_ samples: [RawTouchSample]) throws {
        try samples.withUnsafeBufferPointer { buffer in
            try pushSamples(buffer)
        }
    }

    /// Reconciles a delayed Apple Pencil `estimationUpdateIndex` force/tilt update (`ink_update_force`).
    public func updateForce(
        estimationUpdateIndex: UInt64,
        realForce: Float,
        realAltitude: Float,
        realAzimuth: Float
    ) throws {
        try withRawHandle { ptr in
            let status = InkStatus(
                ffiRaw: ink_update_force(
                    ptr,
                    estimationUpdateIndex,
                    realForce,
                    realAltitude,
                    realAzimuth
                )
            )
            guard status.isOk else {
                throw MetalRingError.ffiError(status)
            }
        }
    }

    /// Replaces transient `predictedTouches` samples (`ink_set_predicted_samples`).
    public func setPredictedSamples(_ predicted: UnsafeBufferPointer<RawTouchSample>) throws {
        try withRawHandle { ptr in
            let status = InkStatus(
                ffiRaw: ink_set_predicted_samples(ptr, predicted.baseAddress, UInt(predicted.count))
            )
            guard status.isOk else {
                throw MetalRingError.ffiError(status)
            }
        }
    }

    /// Clears transient `predictedTouches` samples (`ink_clear_predicted`).
    public func clearPredicted() throws {
        try withRawHandle { ptr in
            let status = InkStatus(ffiRaw: ink_clear_predicted(ptr))
            guard status.isOk else {
                throw MetalRingError.ffiError(status)
            }
        }
    }

    /// Counts from the next stroke end on (`ink_engine_set_scribble_to_erase`).
    func setScribbleToErase(_ enabled: Bool) throws {
        try withRawHandle { ptr in
            let status = InkStatus(ffiRaw: ink_engine_set_scribble_to_erase(ptr, enabled ? 1 : 0))
            guard status.isOk else {
                throw MetalRingError.ffiError(status)
            }
        }
    }

    /// Cancels the active stroke without modifying the previously committed export stroke (`ink_stroke_cancel`).
    public func cancelStroke() throws {
        try withRawHandle { ptr in
            let status = InkStatus(ffiRaw: ink_stroke_cancel(ptr))
            guard status.isOk else {
                throw MetalRingError.ffiError(status)
            }
        }
    }

    /// Tessellates the active stroke directly into `ring.activeRawPointer()` (`InkVertex`, 56 B).
    ///
    /// - Zero `memcpy`, zero intermediate Swift arrays, zero ARC on the hot path.
    /// - On `UInt64.max`: reads `ink_get_last_error`. **ONLY** when the error is
    ///   `InkStatus.bufferTooSmall` (`-2`), grows the active slot via `growActiveSlot` and retries.
    ///   All other error codes (`StrokeNotActive`, `NullPointer`, `InvalidArgument`,
    ///   `InvalidHandle`, `InternalPanic`) throw immediately without growing or retrying.
    public func tessellateFullInto(
        ring: TripleBufferRing<InkVertex>,
        maxGrowthRetries: Int = 1
    ) throws -> TessellationResult {
        try tessellatePackedInto(ring: ring, maxGrowthRetries: maxGrowthRetries) { ptr, dst, cap, patch in
            ink_tessellate_into(ptr, dst, cap, patch)
        }
    }

    /// Tessellates the active stroke directly into `ring.activeRawPointer()` (`InkRibbonVertex`, 24 B).
    ///
    /// Grows and retries **only** when `ink_get_last_error` returns `InkStatus.bufferTooSmall` (`-2`).
    public func tessellateRibbonInto(
        ring: TripleBufferRing<InkRibbonVertex>,
        maxGrowthRetries: Int = 1
    ) throws -> TessellationResult {
        try tessellatePackedInto(ring: ring, maxGrowthRetries: maxGrowthRetries) { ptr, dst, cap, patch in
            ink_tessellate_ribbon_into(ptr, dst, cap, patch)
        }
    }

    /// Tessellates stamp-family brushes directly into `ring.activeRawPointer()` (`StampInstance`, 32 B).
    ///
    /// Grows and retries **only** when `ink_get_last_error` returns `InkStatus.bufferTooSmall` (`-2`).
    public func tessellateStampsInto(
        ring: TripleBufferRing<StampInstance>,
        maxGrowthRetries: Int = 1
    ) throws -> TessellationResult {
        try tessellatePackedInto(ring: ring, maxGrowthRetries: maxGrowthRetries) { ptr, dst, cap, patch in
            ink_tessellate_stamps_into(ptr, dst, cap, patch)
        }
    }

    /// Finalizes the active stroke directly into `ring.activeRawPointer()` (`ink_stroke_end`).
    ///
    /// On `InkStatus.bufferTooSmall` (`-2`), Rust preserves the prepared finalization state so the
    /// active slot can grow and retry cleanly. `InkStatus.outOfMemory` (`-5`) is not an error here:
    /// Rust has finished the stroke and only its picture is missing, so the result is returned with
    /// `isTooLargeToDraw`. All other errors throw immediately without growing.
    public func endStrokeInto(
        ring: TripleBufferRing<InkVertex>,
        maxGrowthRetries: Int = 1
    ) throws -> StrokeEndResult {
        try withRawHandle { ptr in
            let retries = max(0, maxGrowthRetries)
            var didGrow = false
            var patch = StrokePatchHeader()
            var gestureRaw: UInt8 = 0

            var status = InkStatus(
                ffiRaw: ink_stroke_end(
                    ptr,
                    ring.activeRawPointer(),
                    UInt(ring.capacityPerSlot),
                    &patch,
                    &gestureRaw
                )
            )

            var attempt = 0
            while status == .bufferTooSmall && attempt < retries {
                let currentCap = ring.capacityPerSlot
                guard currentCap < ring.maxCapacity else {
                    throw MetalRingError.capacityLimitExceeded
                }
                let (doubled, overflow) = currentCap.multipliedReportingOverflow(by: 2)
                let targetCap = overflow ? ring.maxCapacity : min(doubled, ring.maxCapacity)
                try ring.growActiveSlot(minimumCapacity: targetCap)
                didGrow = true
                attempt += 1

                patch = StrokePatchHeader()
                gestureRaw = 0
                status = InkStatus(
                    ffiRaw: ink_stroke_end(
                        ptr,
                        ring.activeRawPointer(),
                        UInt(ring.capacityPerSlot),
                        &patch,
                        &gestureRaw
                    )
                )
            }

            guard status.isOk || status == .outOfMemory else {
                throw MetalRingError.ffiError(status)
            }

            return StrokeEndResult(
                vertexCount: Int(patch.vertex_count),
                gestureKind: StrokeGestureKind(ffiRaw: gestureRaw),
                patch: patch,
                didGrowBuffer: didGrow,
                isTooLargeToDraw: status == .outOfMemory
            )
        }
    }

    private func tessellatePackedInto<Element>(
        ring: TripleBufferRing<Element>,
        maxGrowthRetries: Int,
        invoke: (
            OpaquePointer,
            UnsafeMutablePointer<Element>,
            UInt,
            UnsafeMutablePointer<StrokePatchHeader>
        ) -> UInt64
    ) throws -> TessellationResult {
        try withRawHandle { ptr in
            let retries = max(0, maxGrowthRetries)
            var didGrow = false
            var patch = StrokePatchHeader()

            var packed = invoke(ptr, ring.activeRawPointer(), UInt(ring.capacityPerSlot), &patch)
            var attempt = 0

            while packed == UInt64.max {
                let status = InkStatus(ffiRaw: ink_get_last_error(ptr))
                guard status == .bufferTooSmall else {
                    // NEVER grow or retry on StrokeNotActive, NullPointer, InvalidArgument,
                    // InvalidHandle, OutOfMemory, or InternalPanic.
                    throw MetalRingError.ffiError(status)
                }
                guard attempt < retries else {
                    throw MetalRingError.ffiError(.bufferTooSmall)
                }

                let currentCap = ring.capacityPerSlot
                guard currentCap < ring.maxCapacity else {
                    throw MetalRingError.capacityLimitExceeded
                }
                let (doubled, overflow) = currentCap.multipliedReportingOverflow(by: 2)
                let targetCap = overflow ? ring.maxCapacity : min(doubled, ring.maxCapacity)
                try ring.growActiveSlot(minimumCapacity: targetCap)
                didGrow = true
                attempt += 1

                patch = StrokePatchHeader()
                packed = invoke(ptr, ring.activeRawPointer(), UInt(ring.capacityPerSlot), &patch)
            }

            let firstOffset = Int(packed >> 32)
            let elementCount = Int(packed & 0xFFFF_FFFF)
            return TessellationResult(
                firstOffset: firstOffset,
                elementCount: elementCount,
                patch: patch,
                didGrowBuffer: didGrow
            )
        }
    }
}

/// High-level zero-copy bridge pairing an `InkEngineHandle` with `TripleBufferRing` targets.
///
/// Wires `ink_stroke_begin`, `ink_push_samples`, `ink_tessellate_into`,
/// `ink_tessellate_ribbon_into`, `ink_tessellate_stamps_into`, `ink_stroke_end`, and
/// `ink_stroke_cancel` directly to `.storageModeShared` `MTLBuffer` pointers with zero `memcpy`.
public struct ZeroCopyStrokeBridge: Sendable {
    public let engine: InkEngineHandle

    public init(engine: InkEngineHandle) {
        self.engine = engine
    }

    public func beginStroke(
        strokeIdLo: UInt64,
        strokeIdHi: UInt64,
        layerId: UInt32 = 0,
        brush: BrushConfigC
    ) throws {
        try engine.beginStroke(
            strokeIdLo: strokeIdLo,
            strokeIdHi: strokeIdHi,
            layerId: layerId,
            brush: brush
        )
    }

    public func pushSamples(_ samples: UnsafeBufferPointer<RawTouchSample>) throws {
        try engine.pushSamples(samples)
    }

    public func pushSamples(_ samples: [RawTouchSample]) throws {
        try engine.pushSamples(samples)
    }

    public func tessellateFull(
        into ring: TripleBufferRing<InkVertex>,
        maxGrowthRetries: Int = 1
    ) throws -> TessellationResult {
        try engine.tessellateFullInto(ring: ring, maxGrowthRetries: maxGrowthRetries)
    }

    public func tessellateRibbon(
        into ring: TripleBufferRing<InkRibbonVertex>,
        maxGrowthRetries: Int = 1
    ) throws -> TessellationResult {
        try engine.tessellateRibbonInto(ring: ring, maxGrowthRetries: maxGrowthRetries)
    }

    public func tessellateStamps(
        into ring: TripleBufferRing<StampInstance>,
        maxGrowthRetries: Int = 1
    ) throws -> TessellationResult {
        try engine.tessellateStampsInto(ring: ring, maxGrowthRetries: maxGrowthRetries)
    }

    public func endStroke(
        into ring: TripleBufferRing<InkVertex>,
        maxGrowthRetries: Int = 1
    ) throws -> StrokeEndResult {
        try engine.endStrokeInto(ring: ring, maxGrowthRetries: maxGrowthRetries)
    }

    public func cancelStroke() throws {
        try engine.cancelStroke()
    }
}
