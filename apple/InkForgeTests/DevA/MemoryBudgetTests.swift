import CoreGraphics
import Foundation
import os
import UIKit
import XCTest
@testable import InkForgeApp

final class MemoryBudgetTests: XCTestCase {
    private static let mib: UInt64 = 1024 * 1024

    private func makeIsolatedDefaults() throws -> (defaults: UserDefaults, suiteName: String) {
        let suiteName = "com.inkforge.tests.memory.\(UUID().uuidString)"
        return (try XCTUnwrap(UserDefaults(suiteName: suiteName)), suiteName)
    }

    // Spec §5.2: SIMULATED_AVAILABLE_MEMORY_MB = 64 -> 16 MiB cap -> 4096x4096 clamps to 2048x2048.
    func testSimulatedLowMemoryClampsBitmap() throws {
        let (defaults, suiteName) = try makeIsolatedDefaults()
        defer { defaults.removePersistentDomain(forName: suiteName) }

        defaults.set(64.0, forKey: MemoryBudgetGuard.simulatedAvailableMemoryKey)
        let guardBudget = MemoryBudgetGuard(
            userDefaults: defaults, readPhysFootprint: { 128 * Self.mib }, readAvailableMemory: { 0 }
        )

        let snapshot = guardBudget.currentSnapshot()
        XCTAssertEqual(snapshot.availableHeadroomBytes, 64 * Self.mib)
        XCTAssertEqual(snapshot.maxSingleBitmapBytes, 16 * Self.mib)

        let clamped = guardBudget.renderSafeSize(requestedPx: CGSize(width: 4096, height: 4096))
        XCTAssertTrue(clamped.wasClamped)
        XCTAssertEqual(clamped.safePx, CGSize(width: 2048, height: 2048))

        let systemBudget = SystemBitmapBudget(provider: guardBudget)
        XCTAssertEqual(systemBudget.maxSingleBitmapBytes, Int(16 * Self.mib))
        let scale = try XCTUnwrap(BitmapLimits.clampedScale(1.0, for: CGSize(width: 4096, height: 4096), budget: systemBudget))
        XCTAssertLessThanOrEqual(scale, 0.5001)
        XCTAssertGreaterThan(scale, 0.45)

        // Confirm UserDefaults.standard hook works end-to-end.
        let key = MemoryBudgetGuard.simulatedAvailableMemoryKey
        let previous = UserDefaults.standard.object(forKey: key)
        defer {
            if let previous { UserDefaults.standard.set(previous, forKey: key) }
            else { UserDefaults.standard.removeObject(forKey: key) }
        }
        UserDefaults.standard.set(64.0, forKey: key)
        XCTAssertEqual(MemoryBudgetGuard.shared.currentSnapshot().maxSingleBitmapBytes, 16 * Self.mib)
        XCTAssertEqual(SystemBitmapBudget().maxSingleBitmapBytes, Int(16 * Self.mib))
    }

    // Spec §5.3: Banner fires only for multi-window when low-memory threshold is hit, at most once per doc.
    func testLowMemoryBannerOnlyMultiWindowOnce() throws {
        let (defaults, suiteName) = try makeIsolatedDefaults()
        defer { defaults.removePersistentDomain(forName: suiteName) }

        defaults.set(100.0, forKey: MemoryBudgetGuard.simulatedAvailableMemoryKey)
        let guardBudget = MemoryBudgetGuard(
            userDefaults: defaults, readPhysFootprint: { 1_900 * Self.mib }, readAvailableMemory: { 0 }
        )

        XCTAssertEqual(guardBudget.currentSnapshot().availableHeadroomBytes, 100 * Self.mib)
        XCTAssertTrue(guardBudget.currentSnapshot().isLowMemoryThresholdHit)
        XCTAssertFalse(guardBudget.shouldShowUserLowMemoryBanner(openWindowCount: 1, alreadyShownForDocument: false))
        XCTAssertTrue(guardBudget.shouldShowUserLowMemoryBanner(openWindowCount: 2, alreadyShownForDocument: false))
        XCTAssertFalse(guardBudget.shouldShowUserLowMemoryBanner(openWindowCount: 2, alreadyShownForDocument: true))

        defaults.set(800.0, forKey: MemoryBudgetGuard.simulatedAvailableMemoryKey)
        XCTAssertFalse(guardBudget.currentSnapshot().isLowMemoryThresholdHit)
        XCTAssertFalse(guardBudget.shouldShowUserLowMemoryBanner(openWindowCount: 2, alreadyShownForDocument: false))
    }

    func testHardAxisAndMegapixelLimitsAndSimulatorFallback() throws {
        let (defaults, suiteName) = try makeIsolatedDefaults()
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let simulatorGuard = MemoryBudgetGuard(
            userDefaults: defaults,
            readPhysFootprint: MemoryBudgetGuard.readSystemPhysFootprintBytes,
            readAvailableMemory: { 0 }
        )
        let simSnapshot = simulatorGuard.currentSnapshot()
        XCTAssertGreaterThan(simSnapshot.physFootprintBytes, 0)
        XCTAssertEqual(simSnapshot.availableHeadroomBytes, 0)
        XCTAssertEqual(simSnapshot.maxSingleBitmapBytes, 256 * Self.mib)
        XCTAssertFalse(simSnapshot.isLowMemoryThresholdHit)

        defaults.set(8_192.0, forKey: MemoryBudgetGuard.simulatedAvailableMemoryKey)
        let wide = simulatorGuard.renderSafeSize(requestedPx: CGSize(width: 20_000, height: 1_000))
        XCTAssertTrue(wide.wasClamped)
        XCTAssertLessThanOrEqual(wide.safePx.width, CGFloat(BitmapLimits.maxAxisPx))

        let hugeSquare = simulatorGuard.renderSafeSize(requestedPx: CGSize(width: 12_000, height: 12_000))
        XCTAssertTrue(hugeSquare.wasClamped)
        XCTAssertEqual(hugeSquare.safePx, CGSize(width: 10_000, height: 10_000))

        let safe = simulatorGuard.renderSafeSize(requestedPx: CGSize(width: 1_024, height: 1_024))
        XCTAssertFalse(safe.wasClamped)
        XCTAssertEqual(safe.safePx, CGSize(width: 1_024, height: 1_024))
    }

    func testThreeTierEvictionOrderAndProtectedRecordingRetention() throws {
        let (defaults, suiteName) = try makeIsolatedDefaults()
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let guardBudget = MemoryBudgetGuard(
            userDefaults: defaults, readPhysFootprint: { 100 * Self.mib }, readAvailableMemory: { 512 * Self.mib }
        )
        let order = OSAllocatedUnfairLock(initialState: [Int]())
        let removedToken = guardBudget.registerEvictionHandler(tier: .caches, label: "removed") { order.withLock { $0.append(99) } }
        guardBudget.registerEvictionHandler(tier: .diskAndBanner, label: "tier3") { order.withLock { $0.append(3) } }
        guardBudget.registerEvictionHandler(tier: .immediate, label: "tier1") { order.withLock { $0.append(1) } }
        guardBudget.registerEvictionHandler(tier: .caches, label: "tier2") { order.withLock { $0.append(2) } }
        guardBudget.unregisterEvictionHandler(removedToken)

        let tempDir = FileManager.default.temporaryDirectory.appendingPathComponent("inkforge-eviction-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let now = Date()
        let oldDate = now.addingTimeInterval(-1_200), freshDate = now.addingTimeInterval(-60)
        let staleFile = tempDir.appendingPathComponent("stale-export.tmp")
        let freshFile = tempDir.appendingPathComponent("fresh-tile.tmp")
        let activeAudio = tempDir.appendingPathComponent("active-recording.m4a")
        for url in [staleFile, freshFile, activeAudio] { try Data("test".utf8).write(to: url) }
        try FileManager.default.setAttributes([.modificationDate: oldDate], ofItemAtPath: staleFile.path)
        try FileManager.default.setAttributes([.modificationDate: freshDate], ofItemAtPath: freshFile.path)
        try FileManager.default.setAttributes([.modificationDate: oldDate], ofItemAtPath: activeAudio.path)

        let report = guardBudget.performEviction(
            upTo: .diskAndBanner, temporaryDirectory: tempDir,
            staleFileMaxAgeSec: MemoryBudgetGuard.defaultStaleTempFileAgeSec, excluding: [activeAudio]
        )
        XCTAssertEqual(order.withLock { $0 }, [1, 2, 3])
        XCTAssertEqual(report.executedTiers, [.immediate, .caches, .diskAndBanner])
        XCTAssertEqual(report.invokedHandlerCount, 3)
        XCTAssertEqual(report.purgedTemporaryFileCount, 1)
        XCTAssertFalse(FileManager.default.fileExists(atPath: staleFile.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: freshFile.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: activeAudio.path))
    }

    func testRenderCensusCountsContendedLockWaits() {
        let census = RenderCensus()
        census.withTrackedLock { $0.tileRenders += 1 }
        XCTAssertEqual(census.snapshot.tileRenders, 1)
        XCTAssertEqual(census.snapshot.rendererLockWaits, 0)

        let holderEntered = DispatchSemaphore(value: 0)
        let contenderStarted = DispatchSemaphore(value: 0)
        let releaseHolder = DispatchSemaphore(value: 0)
        let contenderDone = DispatchSemaphore(value: 0)
        DispatchQueue.global(qos: .userInitiated).async {
            census.withTrackedLock {
                holderEntered.signal()
                _ = releaseHolder.wait(timeout: .now() + .seconds(30))
            }
        }
        XCTAssertEqual(holderEntered.wait(timeout: .now() + .seconds(30)), .success)

        DispatchQueue.global(qos: .userInitiated).async {
            contenderStarted.signal()
            census.withTrackedLock { $0.tileRenders += 1 }
            contenderDone.signal()
        }
        XCTAssertEqual(contenderStarted.wait(timeout: .now() + .seconds(30)), .success)
        let deadline = ContinuousClock.now + .milliseconds(50)
        while ContinuousClock.now < deadline { Thread.sleep(forTimeInterval: 0.005) }
        releaseHolder.signal()

        XCTAssertEqual(contenderDone.wait(timeout: .now() + .seconds(30)), .success)
        XCTAssertEqual(census.snapshot.tileRenders, 2)
        XCTAssertGreaterThanOrEqual(census.snapshot.rendererLockWaits, 1)
    }
}
