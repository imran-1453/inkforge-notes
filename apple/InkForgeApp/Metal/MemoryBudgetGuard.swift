import CoreGraphics
import Darwin.Mach
import Foundation
import os
#if canImport(UIKit)
import UIKit
#endif

/// Point-in-time process memory reading based on Jetsam's `phys_footprint` metric.
public struct MemorySnapshot: Sendable, Equatable {
    public let physFootprintBytes: UInt64
    public let availableHeadroomBytes: UInt64
    public let estimatedLimitBytes: UInt64
    public let maxSingleBitmapBytes: UInt64
    public let isLowMemoryThresholdHit: Bool

    public init(
        physFootprintBytes: UInt64,
        availableHeadroomBytes: UInt64,
        estimatedLimitBytes: UInt64,
        maxSingleBitmapBytes: UInt64,
        isLowMemoryThresholdHit: Bool
    ) {
        self.physFootprintBytes = physFootprintBytes
        self.availableHeadroomBytes = availableHeadroomBytes
        self.estimatedLimitBytes = estimatedLimitBytes
        self.maxSingleBitmapBytes = maxSingleBitmapBytes
        self.isLowMemoryThresholdHit = isLowMemoryThresholdHit
    }
}

/// Cross-module contract for deterministic bitmap sizing and low-memory gating.
/// Consumed by Canvas (`T-017`), PDF image shrinking (`T-029`), and banded export (`T-032`).
public protocol MemoryBudgetProvider: BitmapBudget, Sendable {
    func currentSnapshot() -> MemorySnapshot
    func renderSafeSize(requestedPx: CGSize) -> (safePx: CGSize, wasClamped: Bool)
    func shouldShowUserLowMemoryBanner(openWindowCount: Int, alreadyShownForDocument: Bool) -> Bool
}

/// Ordered silent eviction tiers executed in response to memory pressure.
public enum MemoryEvictionTier: Int, CaseIterable, Comparable, Sendable {
    /// Tier 1: off-screen `LazyMetalCanvasView` surfaces, `VectorTemporaryLayer` bitmaps, page pools.
    case immediate = 1
    /// Tier 2: PDF image caches, `NSCache` entries, OCR buffers, volatile Metal textures.
    case caches = 2
    /// Tier 3: stale `tmp/` cleanup (> 10 min, never active recordings) and multi-window banner gate.
    case diskAndBanner = 3

    public static func < (lhs: MemoryEvictionTier, rhs: MemoryEvictionTier) -> Bool { lhs.rawValue < rhs.rawValue }
}

public struct EvictionHandlerToken: Hashable, Sendable {
    public let id: UUID
    public let tier: MemoryEvictionTier
    public init(id: UUID = UUID(), tier: MemoryEvictionTier) { self.id = id; self.tier = tier }
}

public struct MemoryEvictionReport: Sendable, Equatable {
    public let executedTiers: [MemoryEvictionTier]
    public let invokedHandlerCount: Int
    public let purgedTemporaryFileCount: Int
    public let snapshotAfter: MemorySnapshot
}

/// Deterministic Jetsam memory armor (`os_proc_available_memory() / 4`, `phys_footprint`,
/// `SIMULATED_AVAILABLE_MEMORY_MB` test hook, and 3-tier handler-based eviction).
///
/// Concurrency safety (`@unchecked Sendable`):
/// - `userDefaults` is thread-safe per Apple Foundation documentation.
/// - `readPhysFootprint` and `readAvailableMemory` are immutable `@Sendable` closures.
/// - Mutable handler registrations and observer tokens are guarded by `OSAllocatedUnfairLock`.
public final class MemoryBudgetGuard: MemoryBudgetProvider, @unchecked Sendable {
    public static let shared = MemoryBudgetGuard()
    public static let lowMemoryHardCapBytes: UInt64 = 400 * 1024 * 1024
    public static let lowMemoryRatio: Double = 0.20
    public static let simulatorFallbackSingleBitmapBytes: UInt64 = 256 * 1024 * 1024
    public static let defaultStaleTempFileAgeSec: TimeInterval = 600
    public static let simulatedAvailableMemoryKey = "SIMULATED_AVAILABLE_MEMORY_MB"

    private struct RegisteredHandler: Sendable {
        let token: EvictionHandlerToken
        let label: String
        let action: @Sendable () -> Void
    }

    private let userDefaults: UserDefaults
    private let readPhysFootprint: @Sendable () -> UInt64
    private let readAvailableMemory: @Sendable () -> UInt64
    private let handlersLock = OSAllocatedUnfairLock(initialState: [RegisteredHandler]())
    private let observerLock = OSAllocatedUnfairLock<(NotificationCenter?, (any NSObjectProtocol)?)>(uncheckedState: (nil, nil))
    private let diskCleanupQueue = DispatchQueue(
        label: "com.inkforge.memory.disk-cleanup", qos: .utility, autoreleaseFrequency: .workItem
    )

    public init(
        userDefaults: UserDefaults = .standard,
        readPhysFootprint: @escaping @Sendable () -> UInt64 = MemoryBudgetGuard.readSystemPhysFootprintBytes,
        readAvailableMemory: @escaping @Sendable () -> UInt64 = MemoryBudgetGuard.readSystemAvailableMemoryBytes
    ) {
        self.userDefaults = userDefaults
        self.readPhysFootprint = readPhysFootprint
        self.readAvailableMemory = readAvailableMemory
    }

    deinit { removeMemoryWarningObserver() }

    /// Reads physical memory via `task_info(TASK_VM_INFO).phys_footprint` (never `virtual_size`).
    public static func readSystemPhysFootprintBytes() -> UInt64 {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<integer_t>.size)
        let status: kern_return_t = withUnsafeMutablePointer(to: &info) { infoPtr in
            infoPtr.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { intPtr in
                task_info(task_self_trap(), task_flavor_t(TASK_VM_INFO), intPtr, &count)
            }
        }
        return status == KERN_SUCCESS ? UInt64(info.phys_footprint) : 0
    }

    /// Reads remaining headroom via `os_proc_available_memory()` (returns `0` on iOS Simulator).
    public static func readSystemAvailableMemoryBytes() -> UInt64 {
        let available = os_proc_available_memory()
        return available > 0 ? UInt64(available) : 0
    }

    public var maxSingleBitmapBytes: Int {
        Int(min(currentSnapshot().maxSingleBitmapBytes, UInt64(Int.max)))
    }

    public func currentSnapshot() -> MemorySnapshot {
        let phys = readPhysFootprint()
        let simulatedMB = userDefaults.double(forKey: Self.simulatedAvailableMemoryKey)
        let isSimulated = simulatedMB.isFinite && simulatedMB > 0
        let available: UInt64
        if isSimulated {
            let clampedBytes = min(simulatedMB * 1024.0 * 1024.0, Double(UInt64.max / 2))
            available = UInt64(clampedBytes.rounded())
        } else {
            available = readAvailableMemory()
        }

        // Preserve existing simulator behavior when os_proc_available_memory() reports 0.
        if available == 0 && !isSimulated {
            return MemorySnapshot(
                physFootprintBytes: phys, availableHeadroomBytes: 0, estimatedLimitBytes: phys,
                maxSingleBitmapBytes: Self.simulatorFallbackSingleBitmapBytes, isLowMemoryThresholdHit: false
            )
        }

        let estimatedLimit = phys <= UInt64.max - available ? phys + available : UInt64.max
        let ratioCap = UInt64((Double(estimatedLimit) * Self.lowMemoryRatio).rounded(.down))
        let threshold = min(ratioCap, Self.lowMemoryHardCapBytes)
        return MemorySnapshot(
            physFootprintBytes: phys, availableHeadroomBytes: available, estimatedLimitBytes: estimatedLimit,
            maxSingleBitmapBytes: available / 4, isLowMemoryThresholdHit: available < threshold
        )
    }

    public func renderSafeSize(requestedPx: CGSize) -> (safePx: CGSize, wasClamped: Bool) {
        let w = Double(requestedPx.width), h = Double(requestedPx.height)
        guard w.isFinite, h.isFinite, w > 0, h > 0 else { return (.zero, requestedPx != .zero) }

        let maxAxis = Double(BitmapLimits.maxAxisPx)
        let maxPixels = min(Double(BitmapLimits.maxTotalPx), Double(currentSnapshot().maxSingleBitmapBytes / 4))
        guard maxPixels >= 1 else { return (.zero, true) }
        if w <= maxAxis && h <= maxAxis && (w * h) <= maxPixels { return (requestedPx, false) }

        var scale = min(min(maxAxis / w, maxAxis / h, 1.0), min((maxPixels / (w * h)).squareRoot(), 1.0))
        var safeW = max(1.0, floor(w * scale)), safeH = max(1.0, floor(h * scale))
        while (safeW > maxAxis || safeH > maxAxis || safeW * safeH > maxPixels) && (safeW > 1.0 || safeH > 1.0) {
            scale *= 0.999
            safeW = max(1.0, floor(w * scale))
            safeH = max(1.0, floor(h * scale))
        }
        return (CGSize(width: safeW, height: safeH), true)
    }

    public func shouldShowUserLowMemoryBanner(openWindowCount: Int, alreadyShownForDocument: Bool) -> Bool {
        guard openWindowCount > 1, !alreadyShownForDocument else { return false }
        return currentSnapshot().isLowMemoryThresholdHit
    }

    @discardableResult
    public func registerEvictionHandler(
        tier: MemoryEvictionTier, label: String, action: @escaping @Sendable () -> Void
    ) -> EvictionHandlerToken {
        let token = EvictionHandlerToken(tier: tier)
        handlersLock.withLock { $0.append(RegisteredHandler(token: token, label: label, action: action)) }
        return token
    }

    public func unregisterEvictionHandler(_ token: EvictionHandlerToken) {
        handlersLock.withLock { $0.removeAll { $0.token == token } }
    }

    /// Executes registered handlers sequentially from Tier 1 through `maxTier`.
    /// Never pass `temporaryDirectory` on the main thread; use `scheduleStaleTemporaryFileCleanup` instead.
    @discardableResult
    public func performEviction(
        upTo maxTier: MemoryEvictionTier = .diskAndBanner,
        temporaryDirectory: URL? = nil,
        staleFileMaxAgeSec: TimeInterval = MemoryBudgetGuard.defaultStaleTempFileAgeSec,
        excluding protectedURLs: Set<URL> = []
    ) -> MemoryEvictionReport {
        let handlers = handlersLock.withLock { $0 }
        var executedTiers: [MemoryEvictionTier] = []
        var invokedCount = 0
        for tier in MemoryEvictionTier.allCases where tier <= maxTier {
            executedTiers.append(tier)
            for handler in handlers where handler.token.tier == tier {
                handler.action()
                invokedCount += 1
            }
        }
        var purgedCount = 0
        if maxTier >= .diskAndBanner, let temporaryDirectory {
            purgedCount = purgeStaleTemporaryFiles(
                in: temporaryDirectory, olderThan: staleFileMaxAgeSec, excluding: protectedURLs
            )
        }
        return MemoryEvictionReport(
            executedTiers: executedTiers, invokedHandlerCount: invokedCount,
            purgedTemporaryFileCount: purgedCount, snapshotAfter: currentSnapshot()
        )
    }

    /// Runs Tier 3 stale temporary file cleanup on a background utility queue.
    public func scheduleStaleTemporaryFileCleanup(
        in directory: URL = FileManager.default.temporaryDirectory,
        olderThan maxAgeSec: TimeInterval = MemoryBudgetGuard.defaultStaleTempFileAgeSec,
        excluding protectedURLs: Set<URL> = [],
        completion: (@Sendable (Int) -> Void)? = nil
    ) {
        diskCleanupQueue.async { [weak self] in
            guard let self else { return }
            completion?(self.purgeStaleTemporaryFiles(in: directory, olderThan: maxAgeSec, excluding: protectedURLs))
        }
    }

    /// Removes regular files in `directory` older than `maxAgeSec`, skipping `excluding` (e.g. active recordings).
    @discardableResult
    public func purgeStaleTemporaryFiles(
        in directory: URL,
        olderThan maxAgeSec: TimeInterval = MemoryBudgetGuard.defaultStaleTempFileAgeSec,
        excluding protectedURLs: Set<URL> = [],
        now: Date = Date()
    ) -> Int {
        let fm = FileManager.default
        let protected = Set(protectedURLs.map { $0.standardizedFileURL })
        guard let entries = try? fm.contentsOfDirectory(
            at: directory, includingPropertiesForKeys: [.contentModificationDateKey, .isRegularFileKey], options: [.skipsHiddenFiles]
        ) else { return 0 }

        var removed = 0
        let cutoff = now.addingTimeInterval(-max(0, maxAgeSec))
        for url in entries where !protected.contains(url.standardizedFileURL) {
            guard let values = try? url.resourceValues(forKeys: [.contentModificationDateKey, .isRegularFileKey]),
                  values.isRegularFile == true, let modified = values.contentModificationDate,
                  modified < cutoff, (try? fm.removeItem(at: url)) != nil
            else { continue }
            removed += 1
        }
        return removed
    }

    #if canImport(UIKit)
    /// Subscribes to `UIApplication.didReceiveMemoryWarningNotification` and runs silent 3-tier eviction.
    public func installMemoryWarningObserver(
        notificationCenter: NotificationCenter = .default,
        protectedURLsProvider: @escaping @Sendable () -> Set<URL> = { [] }
    ) {
        removeMemoryWarningObserver()
        let token = notificationCenter.addObserver(
            forName: UIApplication.didReceiveMemoryWarningNotification, object: nil, queue: nil
        ) { @Sendable [weak self] _ in
            guard let self else { return }
            _ = self.performEviction(upTo: .diskAndBanner, temporaryDirectory: nil)
            self.scheduleStaleTemporaryFileCleanup(excluding: protectedURLsProvider())
        }
        observerLock.withLockUnchecked { $0 = (notificationCenter, token) }
    }
    #endif

    public func removeMemoryWarningObserver() {
        let (center, token) = observerLock.withLockUnchecked { state -> (NotificationCenter?, (any NSObjectProtocol)?) in
            let current = state; state = (nil, nil); return current
        }
        if let center, let token { center.removeObserver(token) }
    }
}

// MARK: - RenderCensus & MemoryCensusState

public struct RenderCensusSnapshot: Sendable, Equatable {
    public var tileRenders: UInt64 = 0
    public var tilesInFlight: Int32 = 0
    public var livePageViews: Int32 = 0
    public var rendererLockWaits: UInt64 = 0
    public var clampedRenders: UInt64 = 0
    public var droppedFrames: UInt64 = 0
    public var lastFrameCpuMicros: Double = 0
    public var lastFrameGpuMicros: Double = 0
    public init() {}
}

/// Zero-overhead render census using `OSAllocatedUnfairLock.withLockIfAvailable` (`os_unfair_lock_trylock`).
public final class RenderCensus: Sendable {
    public static let shared = RenderCensus()
    private let state = OSAllocatedUnfairLock(initialState: RenderCensusSnapshot())
    public init() {}
    public var snapshot: RenderCensusSnapshot { state.withLock { $0 } }

    @inline(__always)
    public func withTrackedLock<T: Sendable>(_ body: @Sendable (inout RenderCensusSnapshot) throws -> T) rethrows -> T {
        if let result = try state.withLockIfAvailable(body) { return result }
        return try state.withLock { snapshot in
            snapshot.rendererLockWaits &+= 1
            return try body(&snapshot)
        }
    }

    @inline(__always)
    public func withTrackedLock<T: Sendable>(_ body: @Sendable () throws -> T) rethrows -> T {
        try withTrackedLock { _ in try body() }
    }
    public func reset() { state.withLock { $0 = RenderCensusSnapshot() } }
}

public struct MemoryCensusState: Sendable, Equatable {
    public var textureCount: Int = 0
    public var textureBytes: UInt64 = 0
    public var liveMetalCanvases: Int = 0
    public var drawableBytes: UInt64 = 0
    public init(textureCount: Int = 0, textureBytes: UInt64 = 0, liveMetalCanvases: Int = 0, drawableBytes: UInt64 = 0) {
        self.textureCount = textureCount; self.textureBytes = textureBytes
        self.liveMetalCanvases = liveMetalCanvases; self.drawableBytes = drawableBytes
    }
}
