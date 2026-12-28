import QuartzCore
import UIKit
import XCTest
@testable import InkForgeApp

@MainActor
final class FrameDriverTests: XCTestCase {
    // MARK: - 1. Latency

    func testEmptyTrackerReportsZeros() {
        let snapshot = LatencyTelemetryTracker().snapshot()
        XCTAssertEqual(snapshot.sampleCount, 0)
        XCTAssertEqual(snapshot.p50GlassMillis, 0)
        XCTAssertEqual(snapshot.p99GlassMillis, 0)
        XCTAssertEqual(snapshot.penDownFrames, 0)
        XCTAssertEqual(snapshot.lateFrames, 0)
        XCTAssertEqual(snapshot.longestFrameGapMillis, 0)
    }

    func testPercentilesUseTheNearestRank() {
        let tracker = LatencyTelemetryTracker()
        // 100 ms down to 1 ms, so that the order of recording does not matter.
        for index in 1...100 {
            addSample(tracker, sample: Double(index), glassMillis: Double(101 - index))
        }
        let snapshot = tracker.snapshot()
        XCTAssertEqual(snapshot.sampleCount, 100)
        XCTAssertEqual(snapshot.p50GlassMillis, 50, accuracy: 1e-6)
        XCTAssertEqual(snapshot.p90GlassMillis, 90, accuracy: 1e-6)
        XCTAssertEqual(snapshot.p99GlassMillis, 99, accuracy: 1e-6)
    }

    func testPercentilesCoverTheNewestSamplesOnly() {
        let tracker = LatencyTelemetryTracker()
        let capacity = LatencyTelemetryTracker.windowCapacity
        for index in 1...(2 * capacity) {
            addSample(tracker, sample: Double(index), glassMillis: index <= capacity ? 100 : 5)
        }
        let snapshot = tracker.snapshot()
        XCTAssertEqual(snapshot.sampleCount, UInt64(2 * capacity))
        XCTAssertEqual(snapshot.p99GlassMillis, 5, accuracy: 1e-6)
    }

    func testOnlyANewSampleAddsALatency() {
        let tracker = LatencyTelemetryTracker()
        let interval = 1.0 / 120
        tracker.recordFrame(newestSampleTime: 1, presentationTime: 1.01, frameInterval: interval)
        // The pencil is held still.
        tracker.recordFrame(
            newestSampleTime: 1, presentationTime: 1.01 + interval, frameInterval: interval
        )
        // A sample from after the presentation time cannot be on screen.
        tracker.recordFrame(
            newestSampleTime: 5, presentationTime: 1.01 + 2 * interval, frameInterval: interval
        )
        let snapshot = tracker.snapshot()
        XCTAssertEqual(snapshot.sampleCount, 1)
        XCTAssertEqual(snapshot.penDownFrames, 3)
        XCTAssertEqual(snapshot.p99GlassMillis, 10, accuracy: 1e-6)
    }

    // MARK: - 2. Frame gaps

    func testLateFramesAt120Hz() {
        assertLateFrames(interval: 1.0 / 120)
    }

    func testLateFramesAt60Hz() {
        assertLateFrames(interval: 1.0 / 60)
    }

    func testThePauseBetweenStrokesIsNotALateFrame() {
        let tracker = LatencyTelemetryTracker()
        let interval = 1.0 / 120
        for start in [1.0, 5.0] {
            tracker.beginStroke()
            for frame in 0..<2 {
                let time = start + Double(frame) * interval
                tracker.recordFrame(
                    newestSampleTime: time - 0.005, presentationTime: time, frameInterval: interval
                )
            }
        }
        let snapshot = tracker.snapshot()
        XCTAssertEqual(snapshot.penDownFrames, 4)
        XCTAssertEqual(snapshot.lateFrames, 0)
        XCTAssertEqual(snapshot.longestFrameGapMillis, 1000 * interval, accuracy: 1e-6)
    }

    func testLateForceUpdatesAreCounted() {
        let tracker = LatencyTelemetryTracker()
        tracker.recordLateForceUpdate()
        tracker.recordLateForceUpdate()
        XCTAssertEqual(tracker.snapshot().lateEstimatedForceUpdates, 2)
    }

    func testFrameIntervalIgnoresMissedFramesAndFollowsTheDisplay() {
        var estimator = FrameIntervalEstimator()
        XCTAssertNil(estimator.record(10))
        var time = 10.0
        func next(after gap: Double) -> Double {
            time += gap
            return estimator.record(time) ?? 0
        }
        let fast = 1.0 / 120
        let slow = 1.0 / 60
        XCTAssertEqual(next(after: fast), fast, accuracy: 1e-9)
        XCTAssertEqual(next(after: 3 * fast), fast, accuracy: 1e-9, "one missed frame")
        XCTAssertEqual(next(after: fast), fast, accuracy: 1e-9)
        XCTAssertEqual(next(after: 2), fast, accuracy: 1e-9, "a pause is not a frame")
        // Low Power Mode: the last four gaps decide.
        for _ in 0..<3 {
            _ = next(after: slow)
        }
        XCTAssertEqual(next(after: slow), slow, accuracy: 1e-9)
    }

    // MARK: - 3. Driver

    func testDriverTicksOnlyWhileActive() async throws {
        let window = try await makeWindow()
        defer { window.isHidden = true }
        let owner = DriverOwner()
        let driver = owner.driver
        window.addSubview(owner.view)
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(owner.frames.count, 0, "a driver must start paused")

        driver.setDrawingActive(true)
        XCTAssertTrue(driver.isActive)
        let isTicking = await eventually { owner.frames.count >= 10 }
        XCTAssertTrue(isTicking)

        driver.setDrawingActive(false)
        XCTAssertFalse(driver.isActive)
        let countAtStop = owner.frames.count
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(owner.frames.count, countAtStop + 1, "one last frame, then nothing")

        for (previous, frame) in zip(owner.frames, owner.frames.dropFirst()) {
            XCTAssertGreaterThan(frame.modelTime, previous.modelTime, "one tick per frame")
        }
        for frame in owner.frames {
            XCTAssertGreaterThan(frame.interval, 1.0 / 130)
            XCTAssertLessThan(frame.interval, 0.1)
            XCTAssertGreaterThanOrEqual(frame.presentationTime, frame.modelTime)
        }

        driver.setDrawingActive(true)
        let isTickingAgain = await eventually { owner.frames.count >= countAtStop + 5 }
        XCTAssertTrue(isTickingAgain)
        driver.setDrawingActive(false)
    }

    func testDriverWaitsForAWindowAndFollowsTheView() async throws {
        let first = try await makeWindow()
        let second = try await makeWindow()
        defer {
            first.isHidden = true
            second.isHidden = true
        }
        let owner = DriverOwner()
        let driver = owner.driver
        driver.setDrawingActive(true)
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(owner.frames.count, 0, "nothing can reach the screen yet")

        for window in [first, second] {
            window.addSubview(owner.view)
            let count = owner.frames.count
            let isTicking = await eventually { owner.frames.count >= count + 5 }
            XCTAssertTrue(isTicking)
        }
        driver.setDrawingActive(false)
    }

    func testDriverOwnerAndViewAreReleasedWhileActive() async throws {
        let window = try await makeWindow()
        defer { window.isHidden = true }
        weak var weakOwner: DriverOwner?
        weak var weakView: UIView?
        weak var weakDriver: LowLatencyFrameDriver?
        do {
            let owner = DriverOwner()
            window.addSubview(owner.view)
            owner.driver.setDrawingActive(true)
            let isTicking = await eventually { !owner.frames.isEmpty }
            XCTAssertTrue(isTicking)
            weakOwner = owner
            weakView = owner.view
            weakDriver = owner.driver
            owner.view.removeFromSuperview()
        }
        let isGone = await eventually {
            weakOwner == nil && weakView == nil && weakDriver == nil
        }
        XCTAssertTrue(isGone, "a link keeps its owner or view alive")
    }

    // MARK: - Helpers

    private func addSample(
        _ tracker: LatencyTelemetryTracker, sample: Double, glassMillis: Double
    ) {
        tracker.recordFrame(
            newestSampleTime: sample, presentationTime: sample + glassMillis / 1000,
            frameInterval: 1.0 / 120
        )
    }

    /// Gaps of 1, 2, 1.3 and 1.4 intervals: the second and the last one are late.
    private func assertLateFrames(
        interval: Double, file: StaticString = #filePath, line: UInt = #line
    ) {
        let tracker = LatencyTelemetryTracker()
        tracker.beginStroke()
        for offset in [0, 1, 3, 4.3, 5.7] as [Double] {
            let time = 10 + offset * interval
            tracker.recordFrame(
                newestSampleTime: time - 0.005, presentationTime: time, frameInterval: interval
            )
        }
        let snapshot = tracker.snapshot()
        XCTAssertEqual(snapshot.penDownFrames, 5, file: file, line: line)
        XCTAssertEqual(snapshot.lateFrames, 2, file: file, line: line)
        XCTAssertEqual(
            snapshot.longestFrameGapMillis, 2000 * interval, accuracy: 1e-6,
            file: file, line: line
        )
    }

    private func makeWindow() async throws -> UIWindow {
        func firstScene() -> UIWindowScene? {
            UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        }
        _ = await eventually { firstScene() != nil }
        guard let scene = firstScene() else {
            throw XCTSkip("No window scene in the test host")
        }
        let window = UIWindow(windowScene: scene)
        window.rootViewController = UIViewController()
        window.isHidden = false
        return window
    }
}

/// Waits up to ten seconds.
@MainActor
private func eventually(_ condition: () -> Bool) async -> Bool {
    let end = ContinuousClock.now + .seconds(10)
    while ContinuousClock.now < end {
        if condition() { return true }
        try? await Task.sleep(for: .milliseconds(10))
    }
    return condition()
}

/// Owns a view and its driver, like the touch view does.
@MainActor
private final class DriverOwner: FrameDriverDelegate {
    struct Frame {
        let modelTime: CFTimeInterval
        let presentationTime: CFTimeInterval
        let interval: CFTimeInterval
    }

    let view = UIView(frame: CGRect(x: 0, y: 0, width: 100, height: 100))
    private(set) var frames: [Frame] = []
    private(set) lazy var driver: LowLatencyFrameDriver = {
        let driver = LowLatencyFrameDriver(hostView: view)
        driver.delegate = self
        return driver
    }()

    func frameDriverDidTick(
        modelTime: CFTimeInterval,
        targetPresentationTime: CFTimeInterval,
        frameInterval: CFTimeInterval
    ) {
        frames.append(Frame(
            modelTime: modelTime, presentationTime: targetPresentationTime, interval: frameInterval
        ))
    }
}
