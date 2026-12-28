import Darwin
import Foundation
import os
#if canImport(MetricKit)
import MetricKit
#endif
#if canImport(UIKit)
import UIKit
#endif

public struct MainThreadStallReport: Sendable, Equatable {
    public let thresholdSec: TimeInterval
    public let observedStallSec: TimeInterval
    public let timestamp: Date
    public let memorySnapshot: MemorySnapshot
    public let renderSnapshot: RenderCensusSnapshot
}

public struct MetricKitSummary: Sendable, Equatable {
    public var metricPayloadCount: Int = 0
    public var diagnosticPayloadCount: Int = 0
    public var hangDiagnosticCount: Int = 0
    public var lastPeakMemoryBytes: UInt64 = 0
    public init() {}
}

#if canImport(MetricKit)
/// Collects `MXMetricPayload` and `MXDiagnosticPayload` (hang & peak-memory diagnostics).
///
/// Concurrency safety (`@unchecked Sendable`): inherits `NSObject` for `MXMetricManagerSubscriber`;
/// all mutable state is exclusively guarded by `OSAllocatedUnfairLock`.
public final class MetricKitCollector: NSObject, MXMetricManagerSubscriber, @unchecked Sendable {
    private static let logger = Logger(subsystem: "com.inkforge.notes", category: "metrickit")
    private let stateLock = OSAllocatedUnfairLock(initialState: MetricKitSummary())
    private let subscribedLock = OSAllocatedUnfairLock(initialState: false)

    public override init() { super.init() }
    public var summary: MetricKitSummary { stateLock.withLock { $0 } }

    public func start() {
        let shouldAdd = subscribedLock.withLock { flag -> Bool in
            guard !flag else { return false }; flag = true; return true
        }
        if shouldAdd { MXMetricManager.shared.add(self) }
    }

    public func stop() {
        let shouldRemove = subscribedLock.withLock { flag -> Bool in
            guard flag else { return false }; flag = false; return true
        }
        if shouldRemove { MXMetricManager.shared.remove(self) }
    }

    public func didReceive(_ payloads: [MXMetricPayload]) {
        guard !payloads.isEmpty else { return }
        let count = payloads.count
        var peakBytes: UInt64 = 0
        for payload in payloads {
            if let bytes = payload.memoryMetrics?.peakMemoryUsage.converted(to: .bytes).value,
               bytes.isFinite, bytes > 0 { peakBytes = max(peakBytes, UInt64(bytes)) }
        }
        let peak = peakBytes
        stateLock.withLock {
            $0.metricPayloadCount += count
            if peak > 0 { $0.lastPeakMemoryBytes = peak }
        }
        Self.logger.info("MetricKit metrics: count=\(count) peakBytes=\(peak)")
    }

    public func didReceive(_ payloads: [MXDiagnosticPayload]) {
        guard !payloads.isEmpty else { return }
        let count = payloads.count
        let hangs = payloads.reduce(0) { $0 + ($1.hangDiagnostics?.count ?? 0) }
        stateLock.withLock {
            $0.diagnosticPayloadCount += count
            $0.hangDiagnosticCount += hangs
        }
        Self.logger.warning("MetricKit diagnostics: count=\(count) hangs=\(hangs)")
    }
}
#endif

/// Background ping watchdog detecting main-thread stalls exceeding `thresholdSec` (`0.4 s`).
///
/// Safety guarantees:
/// - Suppresses false alarms when a debugger is attached (`sysctl P_TRACED`) or app is backgrounded.
/// - Never crashes release builds (`fatalError` is compiled only under `#if DEBUG` with `strictMode`).
/// - Stops cleanly via `NSCondition` broadcast without leaking threads.
///
/// Concurrency safety (`@unchecked Sendable`):
/// - All mutable lifecycle/ping fields are guarded by `condition` (`NSCondition`) or `OSAllocatedUnfairLock`.
/// - All injected providers and callbacks are immutable `@Sendable` closures.
public final class MainThreadWatchdog: @unchecked Sendable {
    public static let defaultThresholdSec: TimeInterval = 0.4
    private static let logger = Logger(subsystem: "com.inkforge.notes", category: "watchdog")

    public let thresholdSec: TimeInterval
    /// Triggers `fatalError` in `DEBUG` builds only; release builds never crash.
    public let strictMode: Bool

    private let memoryProvider: any MemoryBudgetProvider
    private let renderCensus: RenderCensus
    private let isDebuggerAttachedProvider: @Sendable () -> Bool
    private let customForegroundProvider: (@Sendable () -> Bool)?
    private let onStall: (@Sendable (MainThreadStallReport) -> Void)?
    private let onThreadStateChanged: (@Sendable (Bool) -> Void)?

    private let condition = NSCondition()
    private var _isRunning = false
    private var _generation: UInt64 = 0
    private var _thread: Thread?
    private var _pingSequence: UInt64 = 0
    private var _ackedSequence: UInt64 = 0
    private var _stallCount: UInt64 = 0

    private let foregroundLock = OSAllocatedUnfairLock(initialState: true)
    private let observersLock = OSAllocatedUnfairLock<(NotificationCenter?, [any NSObjectProtocol])>(uncheckedState: (nil, []))

    #if canImport(MetricKit)
    public let metricKitCollector = MetricKitCollector()
    #endif

    public init(
        thresholdSec: TimeInterval = MainThreadWatchdog.defaultThresholdSec,
        strictMode: Bool = false,
        memoryProvider: any MemoryBudgetProvider = MemoryBudgetGuard.shared,
        renderCensus: RenderCensus = .shared,
        isDebuggerAttached: @escaping @Sendable () -> Bool = MainThreadWatchdog.isSystemDebuggerAttached,
        isAppForeground: (@Sendable () -> Bool)? = nil,
        onStall: (@Sendable (MainThreadStallReport) -> Void)? = nil,
        onThreadStateChanged: (@Sendable (Bool) -> Void)? = nil
    ) {
        self.thresholdSec = max(0.02, thresholdSec)
        self.strictMode = strictMode
        self.memoryProvider = memoryProvider
        self.renderCensus = renderCensus
        self.isDebuggerAttachedProvider = isDebuggerAttached
        self.customForegroundProvider = isAppForeground
        self.onStall = onStall
        self.onThreadStateChanged = onThreadStateChanged
    }

    deinit { stop() }

    public var isRunning: Bool { condition.lock(); defer { condition.unlock() }; return _isRunning }
    public var stallCount: UInt64 { condition.lock(); defer { condition.unlock() }; return _stallCount }

    /// Checks whether a debugger (Xcode / LLDB) is attached via `sysctl(CTL_KERN, KERN_PROC_PID)` `P_TRACED`.
    public static func isSystemDebuggerAttached() -> Bool {
        var info = kinfo_proc()
        var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()]
        var size = MemoryLayout<kinfo_proc>.stride
        let status = mib.withUnsafeMutableBufferPointer { ptr in
            sysctl(ptr.baseAddress, UInt32(ptr.count), &info, &size, nil, 0)
        }
        return status == 0 && (info.kp_proc.p_flag & P_TRACED) != 0
    }

    public func setForeground(_ isForeground: Bool) { foregroundLock.withLock { $0 = isForeground } }

    public func start(enableMetricKit: Bool = false) {
        condition.lock()
        guard !_isRunning else { condition.unlock(); return }
        _isRunning = true
        _generation &+= 1
        let generation = _generation
        let worker = Thread { [weak self] in self?.runLoop(generation: generation) }
        worker.name = "com.inkforge.main-thread-watchdog"
        worker.qualityOfService = .utility
        _thread = worker
        condition.unlock()

        #if canImport(UIKit)
        if customForegroundProvider == nil { installLifecycleObservers() }
        #endif
        #if canImport(MetricKit)
        if enableMetricKit { metricKitCollector.start() }
        #endif
        worker.start()
    }

    public func stop() {
        condition.lock()
        let wasRunning = _isRunning
        _isRunning = false
        _thread = nil
        condition.broadcast()
        condition.unlock()

        if wasRunning {
            removeLifecycleObservers()
            #if canImport(MetricKit)
            metricKitCollector.stop()
            #endif
        }
    }

    private var isForegroundNow: Bool { customForegroundProvider?() ?? foregroundLock.withLock { $0 } }

    private func acknowledgePing(sequence: UInt64) {
        condition.lock()
        if sequence > _ackedSequence { _ackedSequence = sequence; condition.broadcast() }
        condition.unlock()
    }

    private func runLoop(generation: UInt64) {
        onThreadStateChanged?(true)
        defer { onThreadStateChanged?(false) }
        // Every ping wakes the main thread. More often than this would only cost battery.
        let idleInterval = thresholdSec

        while true {
            condition.lock()
            if !_isRunning || _generation != generation { condition.unlock(); return }
            if !isForegroundNow || isDebuggerAttachedProvider() {
                _ = condition.wait(until: Date(timeIntervalSinceNow: idleInterval))
                condition.unlock()
                continue
            }
            _pingSequence &+= 1
            let expected = _pingSequence
            condition.unlock()

            let pingStart = ProcessInfo.processInfo.systemUptime
            DispatchQueue.main.async { [weak self] in self?.acknowledgePing(sequence: expected) }

            let deadline = pingStart + thresholdSec
            condition.lock()
            while _isRunning && _generation == generation && _ackedSequence < expected {
                let remaining = deadline - ProcessInfo.processInfo.systemUptime
                if remaining <= 0 { break }
                _ = condition.wait(until: Date(timeIntervalSinceNow: remaining))
            }
            let stillActive = _isRunning && _generation == generation
            let didAck = _ackedSequence >= expected
            condition.unlock()
            if !stillActive { return }

            if !didAck {
                if isForegroundNow && !isDebuggerAttachedProvider() {
                    handleStall(observedStallSec: ProcessInfo.processInfo.systemUptime - pingStart)
                }
                // Wait until the stalled ping acknowledges (or stop()) so one stall reports once.
                condition.lock()
                while _isRunning && _generation == generation && _ackedSequence < expected {
                    _ = condition.wait(until: Date(timeIntervalSinceNow: idleInterval))
                }
                condition.unlock()
            } else {
                condition.lock()
                if _isRunning && _generation == generation {
                    _ = condition.wait(until: Date(timeIntervalSinceNow: idleInterval))
                }
                condition.unlock()
            }
        }
    }

    private func handleStall(observedStallSec: TimeInterval) {
        condition.lock()
        _stallCount &+= 1
        condition.unlock()

        let memory = memoryProvider.currentSnapshot()
        let render = renderCensus.snapshot
        let report = MainThreadStallReport(
            thresholdSec: thresholdSec, observedStallSec: observedStallSec,
            timestamp: Date(), memorySnapshot: memory, renderSnapshot: render
        )
        Self.logger.error(
            "Main thread stalled \(observedStallSec, format: .fixed(precision: 3))s (threshold \(self.thresholdSec, format: .fixed(precision: 3))s); phys=\(memory.physFootprintBytes) avail=\(memory.availableHeadroomBytes) lockWaits=\(render.rendererLockWaits)"
        )
        onStall?(report)
        #if DEBUG
        if strictMode { fatalError("Main thread stalled > \(Int(thresholdSec * 1000))ms") }
        #endif
    }

    #if canImport(UIKit)
    private func installLifecycleObservers(notificationCenter: NotificationCenter = .default) {
        removeLifecycleObservers()
        let resign = notificationCenter.addObserver(
            forName: UIApplication.willResignActiveNotification, object: nil, queue: nil
        ) { @Sendable [weak self] _ in self?.setForeground(false) }
        let background = notificationCenter.addObserver(
            forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: nil
        ) { @Sendable [weak self] _ in self?.setForeground(false) }
        let active = notificationCenter.addObserver(
            forName: UIApplication.didBecomeActiveNotification, object: nil, queue: nil
        ) { @Sendable [weak self] _ in self?.setForeground(true) }
        observersLock.withLockUnchecked { $0 = (notificationCenter, [resign, background, active]) }
    }
    #endif

    private func removeLifecycleObservers() {
        let (center, tokens) = observersLock.withLockUnchecked { state -> (NotificationCenter?, [any NSObjectProtocol]) in
            let current = state; state = (nil, []); return current
        }
        guard let center else { return }
        for token in tokens { center.removeObserver(token) }
    }
}
