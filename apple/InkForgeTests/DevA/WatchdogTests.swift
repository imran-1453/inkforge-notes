import Foundation
import os
import QuartzCore
import SwiftUI
import UIKit
import XCTest
@testable import InkForgeApp

final class WatchdogTests: XCTestCase {
    // Spec §5.4: Blocking the main thread >= 450 ms fires watchdog callback exactly once.
    @MainActor
    func testWatchdogDetects450msStall() {
        let started = ConditionGate(), stalled = ConditionGate(), stopped = ConditionGate()
        let reports = OSAllocatedUnfairLock(initialState: [MainThreadStallReport]())

        let watchdog = MainThreadWatchdog(
            thresholdSec: 0.4,
            strictMode: false,
            isDebuggerAttached: { false },
            isAppForeground: { true },
            onStall: { report in
                reports.withLock { $0.append(report) }
                stalled.signal()
            },
            onThreadStateChanged: { isAlive in
                if isAlive { started.signal() } else { stopped.signal() }
            }
        )

        watchdog.start()
        defer { watchdog.stop() }
        XCTAssertTrue(started.wait(timeout: 2.0), "Watchdog ping thread did not start")

        let stallStart = ProcessInfo.processInfo.systemUptime
        let didStall = stalled.wait(timeout: 2.5)
        let elapsed = ProcessInfo.processInfo.systemUptime - stallStart
        if elapsed < 0.45 { Thread.sleep(forTimeInterval: 0.45 - elapsed) }

        watchdog.stop()
        XCTAssertTrue(didStall, "Watchdog failed to detect >= 450 ms stall")
        XCTAssertTrue(stopped.wait(timeout: 2.0), "Watchdog ping thread leaked after stop()")

        let captured = reports.withLock { $0 }
        XCTAssertEqual(captured.count, 1)
        XCTAssertEqual(watchdog.stallCount, 1)
        if let first = captured.first { XCTAssertGreaterThanOrEqual(first.observedStallSec, 0.35) }
    }

    @MainActor
    func testWatchdogSuppressesFalseAlarmsWhenDebuggerOrBackground() {
        for (label, debuggerAttached, foreground) in [("debugger", true, true), ("background", false, false)] {
            let started = ConditionGate(), stopped = ConditionGate()
            let stalls = OSAllocatedUnfairLock(initialState: 0)
            let watchdog = MainThreadWatchdog(
                thresholdSec: 0.08,
                strictMode: false,
                isDebuggerAttached: { debuggerAttached },
                isAppForeground: { foreground },
                onStall: { _ in stalls.withLock { $0 += 1 } },
                onThreadStateChanged: { isAlive in if isAlive { started.signal() } else { stopped.signal() } }
            )
            watchdog.start()
            XCTAssertTrue(started.wait(timeout: 2.0), "\(label) start")
            Thread.sleep(forTimeInterval: 0.22)
            watchdog.stop()
            XCTAssertTrue(stopped.wait(timeout: 2.0), "\(label) stop")
            XCTAssertEqual(stalls.withLock { $0 }, 0, "\(label) false positive")
        }
    }

    func testWatchdogRepeatedStartStopExitsCleanly() {
        for cycle in 0..<5 {
            let started = ConditionGate(), stopped = ConditionGate()
            let watchdog = MainThreadWatchdog(
                thresholdSec: 0.4, strictMode: false, isDebuggerAttached: { false }, isAppForeground: { true },
                onThreadStateChanged: { isAlive in if isAlive { started.signal() } else { stopped.signal() } }
            )
            watchdog.start()
            watchdog.start()
            XCTAssertTrue(started.wait(timeout: 2.0), "cycle \(cycle) start")
            XCTAssertTrue(watchdog.isRunning)
            watchdog.stop()
            XCTAssertFalse(watchdog.isRunning)
            XCTAssertTrue(stopped.wait(timeout: 2.0), "cycle \(cycle) stop")
        }
    }

    #if DEBUG
    // Spec §5.5: Debug tripwire catches off-main UIView/CALayer.setNeedsLayout and reports queue label.
    @MainActor
    func testMainThreadTripwireCatchesBackgroundLayout() {
        MainThreadTripwire.uninstall()
        MainThreadTripwire.resetViolations()
        defer { MainThreadTripwire.uninstall(); MainThreadTripwire.resetViolations() }

        let caughtView = ConditionGate(), caughtLayer = ConditionGate()
        let captured = OSAllocatedUnfairLock(initialState: [MainThreadViolation]())
        let handler: @Sendable (MainThreadViolation) -> Void = { violation in
            captured.withLock { $0.append(violation) }
            if violation.targetClass.contains("UIView") { caughtView.signal() }
            else if violation.targetClass.contains("CALayer") { caughtLayer.signal() }
        }
        MainThreadTripwire.install(assertOnViolation: false, onViolation: handler)
        MainThreadTripwire.install(assertOnViolation: false, onViolation: handler) // Idempotent single swizzle.
        XCTAssertTrue(MainThreadTripwire.isInstalled)

        let view = UIView(frame: CGRect(x: 0, y: 0, width: 100, height: 100))
        view.setNeedsLayout()
        XCTAssertEqual(MainThreadTripwire.violationCount, 0)

        let queueLabel = "com.inkforge.test.tripwire.bg"
        let bgQueue = DispatchQueue(label: queueLabel)
        let bgDone = ConditionGate()
        let viewBox = UncheckedBox(value: view)
        let layerBox = UncheckedBox(value: CALayer())
        bgQueue.async {
            _ = viewBox.value.perform(#selector(CALayer.setNeedsLayout))
            layerBox.value.setNeedsLayout()
            bgDone.signal()
        }

        XCTAssertTrue(caughtView.wait(timeout: 2.0), "Missed background UIView.setNeedsLayout")
        XCTAssertTrue(caughtLayer.wait(timeout: 2.0), "Missed background CALayer.setNeedsLayout")
        XCTAssertTrue(bgDone.wait(timeout: 2.0), "Background layout block did not finish")
        let violations = captured.withLock { $0 }
        XCTAssertEqual(violations.first { $0.targetClass.contains("UIView") }?.queueLabel, queueLabel)
        XCTAssertEqual(violations.first { $0.targetClass.contains("CALayer") }?.queueLabel, queueLabel)

        MainThreadTripwire.uninstall()
        XCTAssertFalse(MainThreadTripwire.isInstalled)
        let countAfterUninstall = MainThreadTripwire.violationCount
        let done = ConditionGate()
        bgQueue.async { layerBox.value.setNeedsLayout(); done.signal() }
        XCTAssertTrue(done.wait(timeout: 2.0))
        XCTAssertEqual(MainThreadTripwire.violationCount, countAfterUninstall)
    }

    @MainActor
    func testTelemetryHUDRendersAndAttachesScreenshot() async throws {
        let suiteName = "com.inkforge.tests.hud.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        defer { defaults.removePersistentDomain(forName: suiteName) }
        defaults.set(1_200.0, forKey: MemoryBudgetGuard.simulatedAvailableMemoryKey)

        let mib: UInt64 = 1024 * 1024
        let guardBudget = MemoryBudgetGuard(userDefaults: defaults, readPhysFootprint: { 142 * mib }, readAvailableMemory: { 0 })
        let canvasCensus = CanvasCensus()
        canvasCensus.update { $0.liveMetalCanvases = 1; $0.bitmapBytes = Int(24 * mib) }
        let renderCensus = RenderCensus()
        renderCensus.withTrackedLock { $0.tileRenders = 18; $0.rendererLockWaits = 1; $0.lastFrameCpuMicros = 148 }

        let model = TelemetryHUDModel(memoryProvider: guardBudget, canvasCensus: canvasCensus, renderCensus: renderCensus)
        let recordStart = ProcessInfo.processInfo.systemUptime
        var ts = 100.0
        for i in 0..<120 {
            ts += 1.0 / 120.0
            model.recordFrame(timestampSec: ts, cpuMicros: (i == 119) ? 184.0 : 142.0, gpuMicros: 1_950.0)
        }
        let avgRecordMicros = ((ProcessInfo.processInfo.systemUptime - recordStart) / 120.0) * 1_000_000.0
        XCTAssertLessThan(avgRecordMicros, 200.0)

        model.refresh()
        XCTAssertEqual(model.snapshot.fps, 120.0, accuracy: 1.0)
        XCTAssertEqual(model.snapshot.cpuP99Micros, 184.0, accuracy: 0.1)
        XCTAssertEqual(model.snapshot.physFootprintMB, 142.0, accuracy: 0.5)
        XCTAssertEqual(model.snapshot.availableMB, 1_200.0, accuracy: 0.5)
        XCTAssertEqual(model.snapshot.liveMetalCanvases, 1)
        XCTAssertEqual(model.snapshot.rendererLockWaits, 1)

        let windowSize = CGSize(width: 420, height: 360)
        let host = UIHostingController(rootView: ZStack {
            InkTheme.surfaceGrouped.ignoresSafeArea()
            TelemetryHUD(model: model, refreshIntervalSec: 60.0).padding(20)
        })
        host.view.frame = CGRect(origin: .zero, size: windowSize)

        let sceneDeadline = ContinuousClock.now + .seconds(5)
        while UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).first == nil,
              ContinuousClock.now < sceneDeadline
        {
            try await Task.sleep(for: .milliseconds(25))
        }
        guard let scene = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).first else {
            throw XCTSkip("No window scene in the test host")
        }
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(origin: .zero, size: windowSize)
        window.rootViewController = host
        window.isHidden = false
        defer { window.isHidden = true }
        host.view.setNeedsLayout()
        host.view.layoutIfNeeded()
        try await Task.sleep(for: .milliseconds(100))

        let image = UIGraphicsImageRenderer(size: windowSize).image { _ in
            _ = window.drawHierarchy(in: CGRect(origin: .zero, size: windowSize), afterScreenUpdates: true)
        }
        XCTAssertGreaterThan(image.size.width, 0)
        let attachment = XCTAttachment(image: image)
        attachment.name = "telemetry-hud"
        attachment.lifetime = .keepAlways
        XCTContext.runActivity(named: "telemetry-hud") { $0.add(attachment) }
    }
    #endif
}

/// Concurrency safety (`@unchecked Sendable`): `signaled` is exclusively guarded by `condition`.
private final class ConditionGate: @unchecked Sendable {
    private let condition = NSCondition()
    private var signaled = false

    func signal() { condition.lock(); signaled = true; condition.broadcast(); condition.unlock() }

    func wait(timeout: TimeInterval) -> Bool {
        let deadline = Date(timeIntervalSinceNow: timeout)
        condition.lock()
        while !signaled { if !condition.wait(until: deadline) { break } }
        let result = signaled
        condition.unlock()
        return result
    }
}

/// Concurrency safety (`@unchecked Sendable`): test-only carrier to intentionally trigger off-main tripwire.
private struct UncheckedBox<T>: @unchecked Sendable { let value: T }
