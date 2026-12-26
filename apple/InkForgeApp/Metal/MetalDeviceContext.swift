import Foundation
import Metal
import os

// MARK: - Error Contract

/// Errors surfaced while initializing or querying the shared Metal 3 rendering context.
public enum MetalContextError: Error, Sendable, Equatable {
    /// No Metal-capable GPU device is available on the current host (e.g., headless CI host).
    case metalDeviceUnavailable
    /// `MTLDevice.makeCommandQueue()` returned `nil`.
    case commandQueueCreationFailed
    /// No default compiled shader library (`default.metallib`) is loaded in the bundle.
    case defaultLibraryUnavailable
}

// MARK: - Zero-Allocation Inline Rolling Ring (Internal)

/// 8-lane inline `Double` block (64 bytes, pure value type, zero heap allocation).
private struct InlineDoubleBlock8: Sendable, Equatable {
    var v0: Double = 0
    var v1: Double = 0
    var v2: Double = 0
    var v3: Double = 0
    var v4: Double = 0
    var v5: Double = 0
    var v6: Double = 0
    var v7: Double = 0

    @inline(__always)
    subscript(index: Int) -> Double {
        get {
            switch index {
            case 0: return v0
            case 1: return v1
            case 2: return v2
            case 3: return v3
            case 4: return v4
            case 5: return v5
            case 6: return v6
            default: return v7
            }
        }
        set {
            switch index {
            case 0: v0 = newValue
            case 1: v1 = newValue
            case 2: v2 = newValue
            case 3: v3 = newValue
            case 4: v4 = newValue
            case 5: v5 = newValue
            case 6: v6 = newValue
            default: v7 = newValue
            }
        }
    }
}

/// Fixed-capacity 64-sample inline rolling ring buffer with zero heap allocations
/// on both recording (`append`) and percentile estimation (`percentiles`).
private struct InlineSampleRing64: Sendable, Equatable {
    static let capacity = 64

    private var b0 = InlineDoubleBlock8()
    private var b1 = InlineDoubleBlock8()
    private var b2 = InlineDoubleBlock8()
    private var b3 = InlineDoubleBlock8()
    private var b4 = InlineDoubleBlock8()
    private var b5 = InlineDoubleBlock8()
    private var b6 = InlineDoubleBlock8()
    private var b7 = InlineDoubleBlock8()

    private(set) var count: Int = 0
    private var writeIndex: Int = 0
    private(set) var totalRecorded: UInt64 = 0
    private(set) var lastValue: Double = 0

    @inline(__always)
    subscript(index: Int) -> Double {
        get {
            let block = index >> 3
            let lane = index & 7
            switch block {
            case 0: return b0[lane]
            case 1: return b1[lane]
            case 2: return b2[lane]
            case 3: return b3[lane]
            case 4: return b4[lane]
            case 5: return b5[lane]
            case 6: return b6[lane]
            default: return b7[lane]
            }
        }
        set {
            let block = index >> 3
            let lane = index & 7
            switch block {
            case 0: b0[lane] = newValue
            case 1: b1[lane] = newValue
            case 2: b2[lane] = newValue
            case 3: b3[lane] = newValue
            case 4: b4[lane] = newValue
            case 5: b5[lane] = newValue
            case 6: b6[lane] = newValue
            default: b7[lane] = newValue
            }
        }
    }

    @inline(__always)
    mutating func append(_ value: Double) {
        guard value.isFinite, value >= 0 else { return }
        self[writeIndex] = value
        writeIndex = (writeIndex + 1) & (Self.capacity - 1)
        if count < Self.capacity {
            count += 1
        }
        totalRecorded &+= 1
        lastValue = value
    }

    /// Computes `(p50, p99)` using nearest-rank percentiles over an inline insertion-sorted copy.
    func percentiles() -> (p50: Double, p99: Double) {
        let n = count
        guard n > 0 else { return (0, 0) }
        if n == 1 {
            let only = self[0]
            return (only, only)
        }

        // Insertion sort directly on a stack-local copy (zero heap allocations).
        var sorted = self
        for i in 1..<n {
            let key = sorted[i]
            var j = i - 1
            while j >= 0 && sorted[j] > key {
                sorted[j + 1] = sorted[j]
                j -= 1
            }
            sorted[j + 1] = key
        }

        let p50Index = min(n - 1, max(0, Int(ceil(0.50 * Double(n))) - 1))
        let p99Index = min(n - 1, max(0, Int(ceil(0.99 * Double(n))) - 1))
        return (sorted[p50Index], sorted[p99Index])
    }
}

private struct TelemetryRingState: Sendable {
    var ffiCallNs = InlineSampleRing64()
    var cpuEncodeUs = InlineSampleRing64()
    var gpuDurationMs = InlineSampleRing64()
}

// MARK: - Telemetry Snapshot

/// Rolling frame-timing telemetry snapshot for the 120 Hz Metal 3 ink pipeline.
///
/// Tracks FFI call overhead (ns), CPU encode + tessellation latency (µs), and
/// GPU execution duration (ms) over a fixed-size 64-sample inline window.
public struct MetalFrameTelemetry: Sendable, Equatable {
    /// Maximum rolling window size for percentile estimation.
    public let windowCapacity: Int

    /// Total FFI latency samples recorded since creation or last reset.
    public let ffiSampleCount: UInt64
    /// Most recent recorded C-ABI FFI call duration in nanoseconds.
    public let lastFfiCallNs: Double
    /// Rolling 50th percentile FFI call duration in nanoseconds.
    public let ffiCallP50Ns: Double
    /// Rolling 99th percentile FFI call duration in nanoseconds.
    public let ffiCallP99Ns: Double

    /// Total CPU encode latency samples recorded since creation or last reset.
    public let cpuEncodeSampleCount: UInt64
    /// Most recent recorded CPU encode + tessellation duration in microseconds.
    public let lastCpuEncodeUs: Double
    /// Rolling 50th percentile CPU encode duration in microseconds (SLA: < 175 µs).
    public let cpuEncodeP50Us: Double
    /// Rolling 99th percentile CPU encode duration in microseconds (SLA: < 250 µs).
    public let cpuEncodeP99Us: Double

    /// Total GPU frame duration samples recorded since creation or last reset.
    public let gpuSampleCount: UInt64
    /// Most recent recorded GPU command buffer duration in milliseconds.
    public let lastGpuDurationMs: Double
    /// Rolling 50th percentile GPU duration in milliseconds (120 Hz budget: < 8.333 ms).
    public let gpuDurationP50Ms: Double
    /// Rolling 99th percentile GPU duration in milliseconds.
    public let gpuDurationP99Ms: Double

    /// Empty zeroed telemetry snapshot.
    public static let empty = MetalFrameTelemetry(
        windowCapacity: InlineSampleRing64.capacity,
        ffiSampleCount: 0,
        lastFfiCallNs: 0,
        ffiCallP50Ns: 0,
        ffiCallP99Ns: 0,
        cpuEncodeSampleCount: 0,
        lastCpuEncodeUs: 0,
        cpuEncodeP50Us: 0,
        cpuEncodeP99Us: 0,
        gpuSampleCount: 0,
        lastGpuDurationMs: 0,
        gpuDurationP50Ms: 0,
        gpuDurationP99Ms: 0
    )

    public init(
        windowCapacity: Int,
        ffiSampleCount: UInt64,
        lastFfiCallNs: Double,
        ffiCallP50Ns: Double,
        ffiCallP99Ns: Double,
        cpuEncodeSampleCount: UInt64,
        lastCpuEncodeUs: Double,
        cpuEncodeP50Us: Double,
        cpuEncodeP99Us: Double,
        gpuSampleCount: UInt64,
        lastGpuDurationMs: Double,
        gpuDurationP50Ms: Double,
        gpuDurationP99Ms: Double
    ) {
        self.windowCapacity = windowCapacity
        self.ffiSampleCount = ffiSampleCount
        self.lastFfiCallNs = lastFfiCallNs
        self.ffiCallP50Ns = ffiCallP50Ns
        self.ffiCallP99Ns = ffiCallP99Ns
        self.cpuEncodeSampleCount = cpuEncodeSampleCount
        self.lastCpuEncodeUs = lastCpuEncodeUs
        self.cpuEncodeP50Us = cpuEncodeP50Us
        self.cpuEncodeP99Us = cpuEncodeP99Us
        self.gpuSampleCount = gpuSampleCount
        self.lastGpuDurationMs = lastGpuDurationMs
        self.gpuDurationP50Ms = gpuDurationP50Ms
        self.gpuDurationP99Ms = gpuDurationP99Ms
    }
}

// MARK: - MetalDeviceContext

/// Thread-safe Metal 3 device, command queue, optional default shader library,
/// render pipeline cache, and zero-allocation frame telemetry hub.
///
/// Concurrency safety (`@unchecked Sendable`):
/// - All Metal handles (`device`, `commandQueue`, `defaultLibrary`) and GPU capability
///   flags are immutable `let` constants initialized once in `init`.
/// - `pipelineCache` is exclusively protected by `OSAllocatedUnfairLock`.
///   `MTLRenderPipelineState` instances are immutable once compiled by Metal.
/// - `telemetryLock` protects pure-value `Sendable` inline ring buffers via `OSAllocatedUnfairLock`.
public final class MetalDeviceContext: @unchecked Sendable {
    /// Lazily initialized process-wide Metal context result.
    ///
    /// Never force-unwraps `MTLCreateSystemDefaultDevice()`; returns
    /// `.failure(.metalDeviceUnavailable)` cleanly on GPU-less hosts.
    public static let sharedResult: Result<MetalDeviceContext, MetalContextError> = {
        guard let device = MTLCreateSystemDefaultDevice() else {
            return .failure(.metalDeviceUnavailable)
        }
        do {
            return try .success(MetalDeviceContext(device: device))
        } catch let error as MetalContextError {
            return .failure(error)
        } catch {
            return .failure(.commandQueueCreationFailed)
        }
    }()

    /// Returns the lazily initialized process-wide Metal context or throws `MetalContextError`.
    public static func shared() throws -> MetalDeviceContext {
        try sharedResult.get()
    }

    /// Underlying Metal 3 GPU device.
    public let device: any MTLDevice

    /// Primary command queue for ink rendering and tile compositing.
    public let commandQueue: any MTLCommandQueue

    /// Optional compiled default shader library (`default.metallib`).
    ///
    /// Remains `nil` without failing initialization before `Shaders.metal` (`T-015`)
    /// is compiled into the bundle or on test targets without Metal shaders.
    public let defaultLibrary: (any MTLLibrary)?

    /// `true` on Apple Silicon / Apple TBDR GPUs (`.apple1` family and above).
    public let supportsAppleTBDR: Bool

    /// `true` when the GPU supports `.memoryless` tile-memory MSAA attachments.
    public let supportsMemorylessMSAA: Bool

    /// Preferred MSAA sample count (`4` when supported by the device, otherwise `1`).
    public let preferredMSAASampleCount: Int

    private let pipelineCache = OSAllocatedUnfairLock(
        uncheckedState: [String: any MTLRenderPipelineState]()
    )
    private let telemetryLock = OSAllocatedUnfairLock(initialState: TelemetryRingState())

    /// Creates an isolated `MetalDeviceContext` bound to `device` (useful for unit tests).
    ///
    /// - Parameters:
    ///   - device: The `MTLDevice` to wrap.
    ///   - shaderBundle: Optional `Bundle` to load `default.metallib` from; passes `nil` to
    ///     query `device.makeDefaultLibrary()`. Missing shader libraries leave `defaultLibrary`
    ///     as `nil` instead of throwing.
    public init(device: any MTLDevice, shaderBundle: Bundle? = nil) throws {
        guard let queue = device.makeCommandQueue() else {
            throw MetalContextError.commandQueueCreationFailed
        }
        queue.label = "com.inkforge.metal.commandQueue"

        self.device = device
        self.commandQueue = queue
        if let shaderBundle {
            self.defaultLibrary = try? device.makeDefaultLibrary(bundle: shaderBundle)
        } else {
            self.defaultLibrary = device.makeDefaultLibrary()
        }

        let isAppleTBDR = device.supportsFamily(.apple1)
        self.supportsAppleTBDR = isAppleTBDR
        self.supportsMemorylessMSAA = isAppleTBDR
        self.preferredMSAASampleCount = device.supportsTextureSampleCount(4) ? 4 : 1
    }

    /// Returns `defaultLibrary` or throws `MetalContextError.defaultLibraryUnavailable`.
    public func requireDefaultLibrary() throws -> any MTLLibrary {
        guard let library = defaultLibrary else {
            throw MetalContextError.defaultLibraryUnavailable
        }
        return library
    }

    // MARK: - Pipeline State Cache (Ready for T-015)

    /// Looks up a previously cached render pipeline state by key.
    public func pipelineState(forKey key: String) -> (any MTLRenderPipelineState)? {
        pipelineCache.withLockUnchecked { cache in
            cache[key]
        }
    }

    /// Stores (or replaces) a compiled render pipeline state under `key`.
    public func storePipelineState(_ state: any MTLRenderPipelineState, forKey key: String) {
        pipelineCache.withLockUnchecked { cache in
            cache[key] = state
        }
    }

    /// Returns a cached pipeline state for `key`, or invokes `builder` outside the lock
    /// and caches the resulting pipeline state atomically.
    public func pipelineState(
        forKey key: String,
        builder: () throws -> any MTLRenderPipelineState
    ) throws -> any MTLRenderPipelineState {
        if let existing = pipelineState(forKey: key) {
            return existing
        }
        let built = try builder()
        return pipelineCache.withLockUnchecked { cache in
            if let raced = cache[key] {
                return raced
            }
            cache[key] = built
            return built
        }
    }

    /// Removes a single cached pipeline state entry.
    public func removePipelineState(forKey key: String) {
        pipelineCache.withLockUnchecked { cache in
            cache.removeValue(forKey: key)
        }
    }

    /// Evicts all cached render pipeline states.
    public func clearPipelineCache() {
        pipelineCache.withLockUnchecked { cache in
            cache.removeAll(keepingCapacity: false)
        }
    }

    /// Number of currently cached render pipeline states.
    public var cachedPipelineCount: Int {
        pipelineCache.withLockUnchecked { cache in
            cache.count
        }
    }

    // MARK: - Zero-Allocation Frame Telemetry

    /// Records a single C-ABI FFI call duration in nanoseconds (zero heap allocations).
    public func recordFfiCallNanoseconds(_ nanoseconds: Double) {
        telemetryLock.withLock { state in
            state.ffiCallNs.append(nanoseconds)
        }
    }

    /// Records a single CPU encode + tessellation frame duration in microseconds (zero heap allocations).
    public func recordCpuEncodeMicroseconds(_ microseconds: Double) {
        telemetryLock.withLock { state in
            state.cpuEncodeUs.append(microseconds)
        }
    }

    /// Records a single GPU command buffer execution duration in milliseconds (zero heap allocations).
    public func recordGpuDurationMilliseconds(_ milliseconds: Double) {
        telemetryLock.withLock { state in
            state.gpuDurationMs.append(milliseconds)
        }
    }

    /// Captures an immutable snapshot of rolling p50/p99 frame telemetry metrics.
    public func telemetrySnapshot() -> MetalFrameTelemetry {
        telemetryLock.withLock { state in
            let ffi = state.ffiCallNs.percentiles()
            let cpu = state.cpuEncodeUs.percentiles()
            let gpu = state.gpuDurationMs.percentiles()
            return MetalFrameTelemetry(
                windowCapacity: InlineSampleRing64.capacity,
                ffiSampleCount: state.ffiCallNs.totalRecorded,
                lastFfiCallNs: state.ffiCallNs.lastValue,
                ffiCallP50Ns: ffi.p50,
                ffiCallP99Ns: ffi.p99,
                cpuEncodeSampleCount: state.cpuEncodeUs.totalRecorded,
                lastCpuEncodeUs: state.cpuEncodeUs.lastValue,
                cpuEncodeP50Us: cpu.p50,
                cpuEncodeP99Us: cpu.p99,
                gpuSampleCount: state.gpuDurationMs.totalRecorded,
                lastGpuDurationMs: state.gpuDurationMs.lastValue,
                gpuDurationP50Ms: gpu.p50,
                gpuDurationP99Ms: gpu.p99
            )
        }
    }

    /// Clears all rolling telemetry ring buffers.
    public func resetTelemetry() {
        telemetryLock.withLock { state in
            state = TelemetryRingState()
        }
    }
}
