import InkCoreFFI
import UIKit
import XCTest
@testable import InkForgeApp

@MainActor
final class InkTouchViewTests: XCTestCase {
    // MARK: - 1. Samples

    func testReadingBecomesAPageSample() {
        var reading = TouchReading()
        reading.location = CGPoint(x: 130, y: 70)
        reading.time = 12.5
        reading.force = 1
        reading.maximumForce = 4
        reading.altitude = 1.1
        reading.azimuth = -0.4
        reading.roll = 0.7
        reading.updateIndex = 42
        reading.awaitsForce = true
        reading.awaitsAltitude = true

        let page = PagePlacement(origin: CGPoint(x: 30, y: -10), zoom: 2)
        let sample = reading.sample(on: page)

        XCTAssertEqual(sample.x, 50)
        XCTAssertEqual(sample.y, 40)
        XCTAssertEqual(sample.force, 0.25)
        XCTAssertEqual(sample.altitude, 1.1)
        XCTAssertEqual(sample.azimuth, -0.4)
        XCTAssertEqual(sample.roll_angle, 0.7)
        XCTAssertEqual(sample.timestamp_sec, 12.5)
        XCTAssertEqual(sample.estimation_update_index, 42)
        XCTAssertEqual(sample.input_kind, 0)
        XCTAssertEqual(sample.flags, 0b111)
        XCTAssertEqual(sample.zoom_scale, 2)
    }

    func testFingerHasMediumForceAndNoFlags() {
        var reading = TouchReading()
        reading.kind = .finger
        let sample = reading.sample(on: PagePlacement())
        XCTAssertEqual(sample.force, 0.5)
        XCTAssertEqual(sample.roll_angle, 0)
        XCTAssertEqual(sample.estimation_update_index, 0)
        XCTAssertEqual(sample.input_kind, 1)
        XCTAssertEqual(sample.flags, 0)
    }

    func testForceStaysNormalized() {
        var reading = TouchReading()
        reading.maximumForce = 4
        reading.force = 5
        XCTAssertEqual(reading.normalizedForce, 1)
        reading.force = -1
        XCTAssertEqual(reading.normalizedForce, 0)
    }

    func testPlacementNeverDividesByZero() {
        XCTAssertEqual(PagePlacement(zoom: 0).zoom, 1)
        XCTAssertEqual(PagePlacement(zoom: .nan).zoom, 1)
    }

    // MARK: - 2. Batches

    func testLongBatchesArriveCompleteAndInOrder() {
        let stage = Stage()
        let pen = stage.pencil()
        let capacity = TouchSamplePacker.capacity
        let line = (0..<(5 * capacity + 7)).map { sample(x: Float($0), time: Double($0) / 240) }
        let moveStart = capacity + 1
        let endStart = line.count - capacity - 2

        stage.send(Array(line[..<moveStart]), .began, pen)
        stage.send(Array(line[moveStart..<endStart]), .moved, pen)
        stage.send(Array(line[endStart...]), .ended, pen)

        let ink = stage.ink
        XCTAssertEqual(ink.real.map(\.x), line.map(\.x))
        XCTAssertEqual(ink.real.map(\.timestamp_sec), line.map(\.timestamp_sec))
        XCTAssertEqual(ink.real.first?.phase, 0)
        XCTAssertEqual(ink.real.last?.phase, 2)
        XCTAssertTrue(ink.real.dropFirst().dropLast().allSatisfy { $0.phase == 1 })
        XCTAssertTrue(ink.realCounts.allSatisfy { $0 <= capacity }, "\(ink.realCounts)")
        XCTAssertEqual(ink.events.first, .began(.pencil, erasing: false))
        XCTAssertEqual(ink.events.filter { $0 == .ended }.count, 1)
        XCTAssertEqual(ink.events.last, .ended)
    }

    func testPredictedSamplesNeverBecomeReal() {
        let stage = Stage()
        let pen = stage.pencil()
        stage.send([sample(x: 0, time: 0)], .began, pen)
        for step in 1...10 {
            let time = Double(step) / 120
            var guesses: [RawTouchSample] = []
            for guess in 1...5 {
                guesses.append(
                    sample(x: 1000 + Float(guess), time: time + Double(guess) / 240, updateIndex: 9)
                )
            }
            stage.send([sample(x: Float(step) * 5, time: time)], predicted: guesses, .moved, pen)
        }
        stage.send([sample(x: 60, time: 0.1)], .ended, pen)

        let ink = stage.ink
        XCTAssertEqual(ink.predicted.count, 50)
        XCTAssertTrue(ink.predicted.allSatisfy {
            $0.phase == 4 && $0.estimation_update_index == 0
        })
        XCTAssertEqual(ink.real.count, 12)
        XCTAssertTrue(ink.real.allSatisfy { $0.x < 1000 && $0.phase != 4 })
    }

    func testLongPredictionIsCutAndComesWithTheLastBatch() {
        let stage = Stage()
        let pen = stage.pencil()
        stage.send([sample(x: 0, time: 0)], .began, pen)
        let line = (1...40).map { sample(x: Float($0), time: Double($0) / 240) }
        let guesses = (0..<50).map { sample(x: 1000 + Float($0), time: 1) }
        stage.send(line, predicted: guesses, .moved, pen)

        XCTAssertEqual(stage.ink.realCounts, [1, 32, 8])
        XCTAssertEqual(stage.ink.predictedCounts, [0, TouchSamplePacker.maxPredicted])
        XCTAssertEqual(stage.ink.predicted.first?.x, 1000)
    }

    // MARK: - 3. Who draws

    func testPalmNeverInterruptsThePencil() {
        let stage = Stage()
        let pen = stage.pencil()
        let palm = stage.finger(radius: 60)
        stage.send([sample(x: 0, time: 0)], .began, pen)
        stage.send([sample(x: 500, time: 0.01)], .began, palm)
        stage.send([sample(x: 10, time: 0.02)], .moved, pen)
        stage.send([sample(x: 510, time: 0.03)], .moved, palm)
        stage.send([sample(x: 510, time: 0.04)], .ended, palm)
        stage.send([sample(x: 20, time: 0.05)], .ended, pen)

        XCTAssertEqual(stage.ink.events, [.began(.pencil, erasing: false), .moved, .ended])
        XCTAssertEqual(stage.ink.real.map(\.x), [0, 10, 20])
    }

    func testFingersNeverInterruptThePencilEvenIfTheyMayDraw() {
        let stage = Stage()
        stage.machine.filter = OpenFilter()
        let pen = stage.pencil()
        stage.send([sample(x: 0, time: 0)], .began, pen)
        stage.send([sample(x: 500, time: 0.01)], .began, stage.finger())
        stage.send([sample(x: 600, time: 0.02)], .began, stage.finger())
        stage.send([sample(x: 20, time: 0.05)], .ended, pen)
        XCTAssertEqual(stage.ink.events, [.began(.pencil, erasing: false), .ended])
    }

    func testPencilTakesOverFromAPalmThatLandedFirst() {
        let stage = Stage()
        let palm = stage.finger()
        let pen = stage.pencil()
        stage.send([sample(x: 500, time: 0)], .began, palm)
        stage.send([sample(x: 0, time: 0.5)], .began, pen)
        stage.send([sample(x: 510, time: 0.51)], .moved, palm)
        stage.send([sample(x: 9, time: 0.52)], .ended, pen)
        XCTAssertEqual(stage.ink.events, [
            .began(.finger, erasing: false), .cancelled, .began(.pencil, erasing: false), .ended,
        ])
    }

    func testFingerDrawsOnlyUntilAPencilWasSeen() {
        let stage = Stage()
        stage.tap(stage.finger(), at: 0)
        stage.tap(stage.pencil(), at: 1)
        stage.tap(stage.finger(), at: 2)
        XCTAssertEqual(stage.ink.events, [
            .began(.finger, erasing: false), .ended, .began(.pencil, erasing: false), .ended,
        ])
    }

    func testSecondFingerJustBeforeTheLimitMeansPinch() {
        let stage = Stage()
        let first = stage.finger()
        let second = stage.finger()
        stage.send([sample(x: 0, time: 1)], .began, first)
        stage.send([sample(x: 90, time: 1.059)], .began, second)
        stage.send([sample(x: 5, time: 1.07)], .moved, first)
        stage.send([sample(x: 95, time: 1.07)], .moved, second)
        XCTAssertEqual(stage.ink.events, [.began(.finger, erasing: false), .cancelled])

        // One finger stays: a third contact still belongs to the pinch.
        stage.send([sample(x: 5, time: 1.2)], .ended, first)
        stage.send([sample(x: 0, time: 1.3)], .began, stage.finger())
        XCTAssertEqual(stage.ink.events.count, 2)
    }

    func testSecondFingerJustAfterTheLimitIsIgnored() {
        let stage = Stage()
        let first = stage.finger()
        stage.send([sample(x: 0, time: 1)], .began, first)
        stage.send([sample(x: 90, time: 1.061)], .began, stage.finger())
        stage.send([sample(x: 9, time: 1.07)], .ended, first)
        XCTAssertEqual(stage.ink.events, [.began(.finger, erasing: false), .ended])
    }

    func testARejectedPalmDoesNotEndAFingerStroke() {
        let stage = Stage()
        let filter = OpenFilter()
        filter.largestRadius = 30
        stage.machine.filter = filter
        let finger = stage.finger(radius: 8)
        stage.send([sample(x: 0, time: 0)], .began, finger)
        stage.send([sample(x: 90, time: 0.01)], .began, stage.finger(radius: 60))
        stage.send([sample(x: 9, time: 0.02)], .ended, finger)
        XCTAssertEqual(stage.ink.events, [.began(.finger, erasing: false), .ended])
    }

    func testRefusedTouchIsIgnoredUntilItLifts() {
        let stage = Stage()
        stage.ink.accepts = false
        let pen = stage.pencil()
        stage.send([sample(x: 0, time: 0)], .began, pen)
        stage.ink.accepts = true
        stage.send([sample(x: 9, time: 0.1)], .moved, pen)
        stage.send([sample(x: 9, time: 0.2)], .ended, pen)
        XCTAssertEqual(stage.ink.events, [.began(.pencil, erasing: false)])

        stage.tap(pen, at: 1)
        XCTAssertEqual(stage.ink.events.count, 3)
    }

    // MARK: - 4. Cancelled by the system

    func testCancelKeepsOnlyALongPencilStroke() {
        let cases: [(Bool, Double, Bool)] = [
            (true, 0.119, false), (true, 0.121, true), (false, 0.121, false), (false, 5, false),
        ]
        for (isPencil, age, isKept) in cases {
            let stage = Stage()
            let contact = isPencil ? stage.pencil() : stage.finger()
            let expected: InkRecorder.Event = isKept ? .ended : .cancelled
            stage.send([sample(x: 0, time: 1)], .began, contact)
            stage.machine.cancelled(contact.id, at: 1 + age)
            XCTAssertEqual(stage.ink.events.last, expected, "pencil \(isPencil), \(age) s")
            XCTAssertEqual(stage.ink.events.count, 2)
        }
    }

    func testResetForgetsRestingFingers() {
        let stage = Stage()
        stage.send([sample(x: 0, time: 0)], .began, stage.finger())
        stage.machine.reset(at: 1)
        XCTAssertEqual(stage.ink.events, [.began(.finger, erasing: false), .cancelled])
        stage.tap(stage.finger(), at: 2)
        XCTAssertEqual(stage.ink.events.count, 4)
    }

    // MARK: - 5. Late force

    func testForceUpdateArrivesAfterTheEnd() {
        let stage = Stage()
        let pen = stage.pencil()
        stage.send([sample(x: 0, time: 0, updateIndex: 42)], .began, pen)
        stage.send([sample(x: 9, time: 0.01, updateIndex: 43)], .ended, pen)

        var late = TouchReading()
        late.updateIndex = 43
        late.force = 3
        late.maximumForce = 4
        late.altitude = 0.5
        late.azimuth = 0.25
        stage.machine.forceUpdated(late)
        XCTAssertEqual(stage.ink.events.last, .force(43, 0.75, altitude: 0.5, azimuth: 0.25))

        late.updateIndex = 0
        stage.machine.forceUpdated(late)
        XCTAssertEqual(stage.ink.events.count, 3)
    }

    // MARK: - 6. Temporary eraser

    func testHoldingStillErasesFromTheLimitOn() {
        let stage = Stage()
        let pen = stage.pencil()
        stage.send([sample(x: 100, time: 1)], .began, pen)
        stage.send([sample(x: 101, time: 1.379)], .moved, pen)
        XCTAssertEqual(stage.ink.events, [.began(.pencil, erasing: false), .moved])

        stage.send([sample(x: 102, time: 1.381)], .moved, pen)
        stage.send([sample(x: 150, time: 1.4)], .moved, pen)
        stage.send([sample(x: 160, time: 1.5)], .ended, pen)
        XCTAssertEqual(stage.ink.events, [
            .began(.pencil, erasing: false), .moved,
            .cancelled, .began(.pencil, erasing: true), .moved, .moved, .ended,
        ])
        // The eraser starts at the last point that was sent before.
        XCTAssertEqual(stage.ink.real.map(\.x), [100, 101, 101, 102, 150, 160])
        XCTAssertEqual(stage.ink.real.map(\.phase), [0, 1, 0, 1, 1, 2])

        stage.tap(pen, at: 3)
        XCTAssertEqual(stage.ink.events.suffix(2), [.began(.pencil, erasing: false), .ended])
    }

    func testMovingAwayKeepsThePen() {
        // 3 page points at zoom 2 are 6 screen points.
        let cases: [(Float, Float, Bool)] = [(3, 1, true), (3, 2, false)]
        for (distance, zoom, erases) in cases {
            let stage = Stage()
            let pen = stage.pencil()
            stage.send([sample(x: 0, time: 0, zoom: zoom)], .began, pen)
            stage.send([sample(x: distance, time: 0.2, zoom: zoom)], .moved, pen)
            stage.send([sample(x: 0, time: 0.5, force: 1, zoom: zoom)], .moved, pen)
            XCTAssertEqual(stage.ink.isErasing, erases, "zoom \(zoom)")
        }
    }

    func testPressingBeyondTheThresholdErases() {
        let cases: [(UInt8, Float, Bool)] = [
            (50, 0.74, false), (50, 0.76, true), (100, 0.49, false), (100, 0.51, true),
            (0, 1, false),
        ]
        for (sensitivity, force, erases) in cases {
            let stage = Stage()
            stage.machine.options.holdToEraseSensitivity = sensitivity
            let pen = stage.pencil()
            stage.send([sample(x: 0, time: 0)], .began, pen)
            stage.send([sample(x: 1, time: 0.05, force: force)], .moved, pen)
            XCTAssertEqual(stage.ink.isErasing, erases, "\(sensitivity), \(force)")
        }
    }

    func testAContactThatSendsNothingStillErases() async throws {
        let stage = Stage()
        stage.send([sample(x: 7, time: 0)], .began, stage.finger())
        for _ in 0..<200 where !stage.ink.isErasing {
            try await Task.sleep(for: .milliseconds(20))
        }
        XCTAssertEqual(stage.ink.events, [
            .began(.finger, erasing: false), .cancelled, .began(.finger, erasing: true),
        ])
        XCTAssertEqual(stage.ink.real.map(\.x), [7, 7])
    }

    func testHoldTimerStopsWithTheStroke() async throws {
        let stage = Stage()
        stage.tap(stage.pencil(), at: 0)
        let moving = stage.pencil()
        stage.send([sample(x: 0, time: 1)], .began, moving)
        stage.send([sample(x: 50, time: 1.1)], .moved, moving)
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertEqual(stage.ink.events.count, 4)
        XCTAssertFalse(stage.ink.isErasing)
    }

    func testNoTemporaryEraserWhenSwitchedOffOrAlreadyErasing() {
        for eraserSelected in [false, true] {
            let stage = Stage()
            stage.machine.options.isHoldToEraseEnabled = eraserSelected
            stage.machine.options.isEraserSelected = eraserSelected
            let pen = stage.pencil()
            stage.send([sample(x: 0, time: 0)], .began, pen)
            stage.send([sample(x: 0, time: 1, force: 1)], .moved, pen)
            XCTAssertEqual(
                stage.ink.events, [.began(.pencil, erasing: eraserSelected), .moved]
            )
        }
    }

    func testRefusedEraserEndsTheStroke() {
        let stage = Stage()
        let pen = stage.pencil()
        stage.send([sample(x: 0, time: 0)], .began, pen)
        stage.ink.accepts = false
        stage.send([sample(x: 0, time: 1)], .moved, pen)
        stage.send([sample(x: 0, time: 1.1)], .ended, pen)
        XCTAssertEqual(stage.ink.events, [
            .began(.pencil, erasing: false), .cancelled, .began(.pencil, erasing: true),
        ])
    }

    // MARK: - 7. One-shot eraser

    func testOneShotEraserReportsOncePerFinishedStroke() {
        let stage = Stage()
        var returns = 0
        stage.machine.onOneShotEraserUsed = { returns += 1 }
        stage.machine.options.brushFlags = 1 << 12

        stage.tap(stage.pencil(), at: 0)
        XCTAssertEqual(returns, 0, "a pen with the flag is no eraser")

        stage.machine.options.isEraserSelected = true
        stage.tap(stage.pencil(), at: 1)
        XCTAssertEqual(returns, 1)

        let pen = stage.pencil()
        stage.send([sample(x: 0, time: 2)], .began, pen)
        stage.machine.cancelled(pen.id, at: 2.05)
        XCTAssertEqual(returns, 1, "nothing was erased")

        stage.machine.options.brushFlags = 0
        stage.tap(stage.pencil(), at: 3)
        XCTAssertEqual(returns, 1)
    }

    // MARK: - 8. View

    func testViewTakesSeveralTouchesAndLeavesToolbarsAlone() {
        let host = UIView(frame: CGRect(x: 0, y: 0, width: 400, height: 300))
        let canvas = InkTouchView(frame: host.bounds)
        let toolbar = UIView(frame: CGRect(x: 100, y: 0, width: 200, height: 50))
        host.addSubview(canvas)
        host.addSubview(toolbar)

        XCTAssertTrue(canvas.isMultipleTouchEnabled)
        XCTAssertTrue(canvas.gestureRecognizers?.isEmpty ?? true)
        XCTAssertTrue(host.hitTest(CGPoint(x: 150, y: 20), with: nil) === toolbar)
        XCTAssertTrue(host.hitTest(CGPoint(x: 150, y: 200), with: nil) === canvas)
    }
}

// MARK: - Helpers

private func sample(
    x: Float, time: Double, force: Float = 0.2, updateIndex: UInt64 = 0, zoom: Float = 1
) -> RawTouchSample {
    RawTouchSample(
        x: x, y: 0, force: force, altitude: 1, azimuth: 0, roll_angle: 0,
        timestamp_sec: time, estimation_update_index: updateIndex,
        phase: 1, input_kind: 0, flags: 0, zoom_scale: zoom
    )
}

/// The path of a touch from the packer through the machine to the handler, without UIKit.
@MainActor
private final class Stage {
    let ink = InkRecorder()
    let machine = InkStrokeMachine()
    private let packer = TouchSamplePacker()
    /// Keeps the identity of every contact unique.
    private var touches: [NSObject] = []

    init() {
        machine.handler = ink
    }

    func pencil() -> InkContact {
        contact(.pencil, radius: 1)
    }

    func finger(radius: Double = 10) -> InkContact {
        contact(.finger, radius: radius)
    }

    func send(
        _ samples: [RawTouchSample], predicted: [RawTouchSample] = [],
        _ phase: SamplePhase, _ contact: InkContact
    ) {
        packer.send(samples, predicted: predicted, phase: phase, of: contact, to: machine) { $0 }
    }

    func tap(_ contact: InkContact, at time: Double) {
        send([sample(x: 0, time: time)], .began, contact)
        send([sample(x: 1, time: time + 0.05)], .ended, contact)
    }

    private func contact(_ source: InkInputSource, radius: Double) -> InkContact {
        let touch = NSObject()
        touches.append(touch)
        return InkContact(id: ObjectIdentifier(touch), source: source, radius: radius)
    }
}

@MainActor
private final class InkRecorder: InkInputHandler {
    enum Event: Equatable {
        case began(InkInputSource, erasing: Bool)
        case moved
        case force(UInt64, Float, altitude: Float, azimuth: Float)
        case ended
        case cancelled
    }

    var accepts = true
    private(set) var events: [Event] = []
    private(set) var isErasing = false
    /// Every sample that came as a real one.
    private(set) var real: [RawTouchSample] = []
    private(set) var realCounts: [Int] = []
    private(set) var predicted: [RawTouchSample] = []
    private(set) var predictedCounts: [Int] = []

    func inkBegan(
        _ samples: UnsafeBufferPointer<RawTouchSample>, source: InkInputSource, erasing: Bool
    ) -> Bool {
        events.append(.began(source, erasing: erasing))
        isErasing = erasing
        record(samples)
        return accepts
    }

    func inkMoved(
        _ samples: UnsafeBufferPointer<RawTouchSample>,
        predicted guess: UnsafeBufferPointer<RawTouchSample>
    ) {
        events.append(.moved)
        record(samples)
        predicted.append(contentsOf: guess)
        predictedCounts.append(guess.count)
    }

    func inkForceUpdated(
        estimationUpdateIndex: UInt64, force: Float, altitude: Float, azimuth: Float
    ) {
        events.append(.force(estimationUpdateIndex, force, altitude: altitude, azimuth: azimuth))
    }

    func inkEnded(_ samples: UnsafeBufferPointer<RawTouchSample>) {
        events.append(.ended)
        record(samples)
    }

    func inkCancelled() {
        events.append(.cancelled)
    }

    private func record(_ samples: UnsafeBufferPointer<RawTouchSample>) {
        real.append(contentsOf: samples)
        realCounts.append(samples.count)
    }
}

@MainActor
private final class OpenFilter: ContactFilter {
    var largestRadius = Double.infinity

    func mayDraw(source: InkInputSource, contactRadius: Double) -> Bool {
        contactRadius <= largestRadius
    }
}
