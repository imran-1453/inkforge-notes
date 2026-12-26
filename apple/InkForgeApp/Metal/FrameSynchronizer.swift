import Foundation
import Metal
import os
#if canImport(UIKit)
import UIKit
#endif

/// Immutable point-in-time snapshot of CPU/GPU frame synchronization telemetry.
public struct FrameTelemetrySnapshot: Sendable, Equatable {
    public let completedFrames: UInt64
    public let droppedFrames: UInt64
    public let lastGpuDurationSec: CFTimeInterval
    public let lastFfiEncodeDurationSec: CFTimeInterval
    public let inFlightCount: Int

    public init(
        completedFrames: UInt64 = 0,
        droppedFrames: UInt64 = 0,
        lastGpuDurationSec: CFTimeInterval = 0,
        lastFfiEncodeDurationSec: CFTimeInterval = 0,
        inFlightCount: Int = 0
    ) {
        self.completedFrames = completedFrames
        self.droppedFrames = droppedFrames
        self.lastGpuDurationSec = lastGpuDurationSec
        self.lastFfiEncodeDurationSec = lastFfiEncodeDurationSec
        self.inFlightCount = inFlightCount
    }
}

/// RAII lease for an acquired in-flight frame permit from `FrameSynchronizer`.
///
/// Guarantees an early `return` or thrown error before `MTLCommandBuffer.commit()` can never
/// leak a `DispatchSemaphore` permit and deadlock the 120 Hz render loop after 3 frames.
public final class FrameSlotLease: @unchecked Sendable {
    private let synchronizer: FrameSynchronizer
    private let finalizedLock: OSAllocatedUnfairLock<Bool>

    internal init(synchronizer: FrameSynchronizer) {
        self.synchronizer = synchronizer
        self.finalizedLock = OSAllocatedUnfairLock(initialState: false)
    }

    deinit {
        abandon()
    }

    /// Hands ownership of the semaphore permit to `commandBuffer`'s GPU completion handler.
    ///
    /// Subsequent calls to `commit` or `abandon` (including `deinit`) become safe no-ops.
    public func commit(
        to commandBuffer: any MTLCommandBuffer,
        slotIndex: Int,
        onComplete: @escaping @Sendable (Int, CFTimeInterval) -> Void = { _, _ in }
    ) {
        let shouldAttach = finalizedLock.withLock { finalized -> Bool in
            guard !finalized else { return false }
            finalized = true
            return true
        }
        guard shouldAttach else { return }
        synchronizer.attachCompletion(to: commandBuffer, slotIndex: slotIndex, onComplete: onComplete)
    }

    /// Releases the permit early without submitting GPU work (e.g. drawable unavailable or error).
    /// Safe to invoke multiple times; signals the underlying semaphore at most once.
    public func abandon() {
        let shouldAbandon = finalizedLock.withLock { finalized -> Bool in
            guard !finalized else { return false }
            finalized = true
            return true
        }
        if shouldAbandon {
            synchronizer.abandonSlot()
        }
    }
}

/// Deadlock-free CPU-GPU in-flight frame synchronizer (`DispatchSemaphore(value: 3)`).
///
/// Enforces:
/// 1. At most `maxInFlightFrames` (default `3`) GPU frames in flight, matching `TripleBufferRing`.
/// 2. Bounded acquisition timeout (`timeoutMs`, default `16 ms` = 2 ProMotion frames) so a stalled
///    GPU drops a frame instead of blocking the main thread and tripping the 400 ms Watchdog.
/// 3. Atomic `isBackgrounded` gate (`OSAllocatedUnfairLock<Bool>`) and command-buffer draining to
///    prevent `kIOGPUCommandBufferCallbackErrorBackgroundExecutionNotPermitted` crashes on iOS.
/// 4. Safe early-exit permit release (`abandonSlot()`, `FrameSlotLease`, `withAcquiredSlot`).
public final class FrameSynchronizer: @unchecked Sendable {
    public static let defaultMaxInFlightFrames: Int = 3
    public static let defaultTimeoutMs: Int = 16

    private struct TelemetryState: Sendable {
        var completedFrames: UInt64 = 0
        var droppedFrames: UInt64 = 0
        var lastGpuDurationSec: CFTimeInterval = 0
        var lastFfiEncodeDurationSec: CFTimeInterval = 0
        var inFlightCount: Int = 0
        var nextCommandToken: UInt64 = 1
    }

    public let maxInFlightFrames: Int
    public let timeoutMs: Int

    private let semaphore: DispatchSemaphore
    private let isBackgroundedLock: OSAllocatedUnfairLock<Bool>
    private let stateLock: OSAllocatedUnfairLock<TelemetryState>
    private let inFlightCommandBuffersLock: OSAllocatedUnfairLock<[UInt64: any MTLCommandBuffer]>
    private let lifecycleObserversLock: OSAllocatedUnfairLock<(NotificationCenter?, [any NSObjectProtocol])>

    public init(
        maxInFlightFrames: Int = FrameSynchronizer.defaultMaxInFlightFrames,
        timeoutMs: Int = FrameSynchronizer.defaultTimeoutMs
    ) {
        let clampedFrames = max(1, maxInFlightFrames)
        self.maxInFlightFrames = clampedFrames
        self.timeoutMs = max(0, timeoutMs)
        self.semaphore = DispatchSemaphore(value: clampedFrames)
        self.isBackgroundedLock = OSAllocatedUnfairLock(initialState: false)
        self.stateLock = OSAllocatedUnfairLock(initialState: TelemetryState())
        self.inFlightCommandBuffersLock = OSAllocatedUnfairLock(uncheckedState: [:])
        self.lifecycleObserversLock = OSAllocatedUnfairLock(uncheckedState: (nil, []))
    }

    deinit {
        removeLifecycleObservers()
        // Darwin's DispatchSemaphore traps on deallocation if its current count is below its
        // initial value. Restore any still-held permits cleanly during teardown.
        let unreleasedPermits = stateLock.withLock { state -> Int in
            let remaining = state.inFlightCount
            state.inFlightCount = 0
            return remaining
        }
        if unreleasedPermits > 0 {
            for _ in 0..<unreleasedPermits {
                semaphore.signal()
            }
        }
    }

    /// Atomic background state flag. When `true`, `acquireSlot()` immediately returns `false`.
    public var isBackgrounded: Bool {
        isBackgroundedLock.withLock { $0 }
    }

    /// Attempts to acquire an in-flight frame slot within `timeoutMs` milliseconds.
    ///
    /// - Returns: `true` if a permit was acquired (caller MUST either call `attachCompletion` or
    ///   `abandonSlot()`), or `false` if backgrounded or timed out (main thread never deadlocks).
    public func acquireSlot() -> Bool {
        if isBackgroundedLock.withLock({ $0 }) {
            return false
        }

        let deadline = DispatchTime.now() + .milliseconds(timeoutMs)
        guard semaphore.wait(timeout: deadline) == .success else {
            return false
        }

        // Re-check after acquiring to close the TOCTOU window with `enterBackground`.
        if isBackgroundedLock.withLock({ $0 }) {
            semaphore.signal()
            return false
        }

        stateLock.withLock { state in
            state.inFlightCount += 1
        }
        return true
    }

    /// Acquires a permit wrapped in a `FrameSlotLease` that automatically calls `abandonSlot()`
    /// on early return or thrown error unless `lease.commit(to:slotIndex:onComplete:)` is called.
    public func acquireSlotLease() -> FrameSlotLease? {
        guard acquireSlot() else {
            return nil
        }
        return FrameSlotLease(synchronizer: self)
    }

    /// Executes `body` with an acquired `FrameSlotLease`, guaranteeing automatic `abandonSlot()`
    /// if `body` exits early without committing a command buffer.
    ///
    /// - Returns: The result of `body`, or `nil` if no slot could be acquired.
    public func withAcquiredSlot<R>(_ body: (FrameSlotLease) throws -> R) rethrows -> R? {
        guard let lease = acquireSlotLease() else {
            return nil
        }
        defer {
            lease.abandon()
        }
        return try body(lease)
    }

    /// Releases a previously acquired slot when frame encoding exits early before GPU commit.
    ///
    /// Guards against over-signaling (`inFlightCount == 0`) so accidental extra calls never corrupt
    /// the semaphore count.
    public func abandonSlot() {
        let shouldSignal = stateLock.withLock { state -> Bool in
            guard state.inFlightCount > 0 else {
                return false
            }
            state.inFlightCount -= 1
            return true
        }
        if shouldSignal {
            semaphore.signal()
        }
    }

    /// Attaches a `@Sendable` GPU completion handler to `commandBuffer`.
    ///
    /// Upon completion, updates telemetry (`completedFrames`, `lastGpuDurationSec`, `inFlightCount`),
    /// signals the semaphore so the next frame may proceed, and invokes `onComplete(slotIndex, gpuSec)`.
    public func attachCompletion(
        to commandBuffer: any MTLCommandBuffer,
        slotIndex: Int,
        onComplete: @escaping @Sendable (Int, CFTimeInterval) -> Void
    ) {
        let token = stateLock.withLock { state -> UInt64 in
            let current = state.nextCommandToken
            state.nextCommandToken &+= 1
            return current
        }

        inFlightCommandBuffersLock.withLockUnchecked { table in
            table[token] = commandBuffer
        }

        commandBuffer.addCompletedHandler { @Sendable [self] completedBuffer in
            self.inFlightCommandBuffersLock.withLockUnchecked { table in
                _ = table.removeValue(forKey: token)
            }

            let rawDuration = completedBuffer.gpuEndTime - completedBuffer.gpuStartTime
            let gpuDuration: CFTimeInterval = (rawDuration.isFinite && rawDuration >= 0) ? rawDuration : 0

            let shouldSignal = self.stateLock.withLock { state -> Bool in
                state.completedFrames &+= 1
                state.lastGpuDurationSec = gpuDuration
                guard state.inFlightCount > 0 else {
                    return false
                }
                state.inFlightCount -= 1
                return true
            }

            if shouldSignal {
                self.semaphore.signal()
            }

            onComplete(slotIndex, gpuDuration)
        }
    }

    /// Marks the renderer as backgrounded so new frames are blocked immediately.
    ///
    /// When `waitForCommandBuffers` is `true`, drains all currently tracked committed/scheduled
    /// command buffers via `waitUntilCompleted()` to prevent iOS background GPU termination
    /// (`kIOGPUCommandBufferCallbackErrorBackgroundExecutionNotPermitted`).
    public func enterBackground(waitForCommandBuffers: Bool = true) {
        isBackgroundedLock.withLock { $0 = true }
        guard waitForCommandBuffers else {
            return
        }

        let trackedBuffers: [any MTLCommandBuffer] = inFlightCommandBuffersLock.withLockUnchecked { table in
            Array(table.values)
        }
        for buffer in trackedBuffers where buffer.status == .committed || buffer.status == .scheduled {
            buffer.waitUntilCompleted()
        }
    }

    /// Marks the renderer as backgrounded and drains both tracked and caller-supplied command buffers.
    public func enterBackground(waitForCommandBuffers commandBuffers: [any MTLCommandBuffer]) {
        enterBackground(waitForCommandBuffers: true)
        for buffer in commandBuffers where buffer.status == .committed || buffer.status == .scheduled {
            buffer.waitUntilCompleted()
        }
    }

    /// Clears the background flag so `acquireSlot()` resumes normal operation on foreground return.
    public func enterForeground() {
        isBackgroundedLock.withLock { $0 = false }
    }

    /// Records a frame dropped due to semaphore timeout, backgrounding, or unavailable drawable.
    public func recordDroppedFrame() {
        stateLock.withLock { state in
            state.droppedFrames &+= 1
        }
    }

    /// Records the CPU-side Rust FFI + Metal command encoding duration in seconds.
    public func recordFfiEncodeDuration(_ durationSec: CFTimeInterval) {
        guard durationSec.isFinite, durationSec >= 0 else {
            return
        }
        stateLock.withLock { state in
            state.lastFfiEncodeDurationSec = durationSec
        }
    }

    /// Returns a consistent atomic snapshot of synchronization and GPU/CPU timing telemetry.
    public func telemetrySnapshot() -> FrameTelemetrySnapshot {
        stateLock.withLock { state in
            FrameTelemetrySnapshot(
                completedFrames: state.completedFrames,
                droppedFrames: state.droppedFrames,
                lastGpuDurationSec: state.lastGpuDurationSec,
                lastFfiEncodeDurationSec: state.lastFfiEncodeDurationSec,
                inFlightCount: state.inFlightCount
            )
        }
    }

    #if canImport(UIKit)
    /// Installs `UIApplication` background/foreground observers on the main actor to automatically
    /// pause GPU submission before iOS suspends the process.
    @MainActor
    public func installLifecycleObservers(notificationCenter: NotificationCenter = .default) {
        removeLifecycleObservers()

        let resignObserver = notificationCenter.addObserver(
            forName: UIApplication.willResignActiveNotification,
            object: nil,
            queue: nil
        ) { @Sendable [weak self] _ in
            self?.enterBackground(waitForCommandBuffers: true)
        }

        let backgroundObserver = notificationCenter.addObserver(
            forName: UIApplication.didEnterBackgroundNotification,
            object: nil,
            queue: nil
        ) { @Sendable [weak self] _ in
            self?.enterBackground(waitForCommandBuffers: true)
        }

        let activeObserver = notificationCenter.addObserver(
            forName: UIApplication.didBecomeActiveNotification,
            object: nil,
            queue: nil
        ) { @Sendable [weak self] _ in
            self?.enterForeground()
        }

        lifecycleObserversLock.withLockUnchecked { state in
            state = (notificationCenter, [resignObserver, backgroundObserver, activeObserver])
        }
    }
    #endif

    /// Unregisters any previously installed lifecycle notification observers.
    public func removeLifecycleObservers() {
        let (center, tokens) = lifecycleObserversLock.withLockUnchecked { state -> (NotificationCenter?, [any NSObjectProtocol]) in
            let current = state
            state = (nil, [])
            return current
        }
        guard let center else { return }
        for token in tokens {
            center.removeObserver(token)
        }
    }
}
