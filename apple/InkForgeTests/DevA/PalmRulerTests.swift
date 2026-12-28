import CoreGraphics
import InkCoreFFI
import UIKit
import XCTest
@testable import InkForgeApp

@MainActor
final class PalmRulerTests: XCTestCase {
    // MARK: - 1. PalmRejectionEngine (Spec 04 §5 Tests 1–3)

    func testPalmRejectionThresholds() {
        for (sensitivity, threshold) in [(PalmRejectionSensitivity.high, 62.0), (.medium, 72.0), (.low, 82.0)] {
            let engine = PalmRejectionEngine(sensitivity: sensitivity)
            XCTAssertEqual(engine.classify(source: .finger, contactRadius: threshold, activeTouchCount: 1, at: 1), .rejectAsPalm)
            XCTAssertEqual(engine.classify(source: .finger, contactRadius: threshold - 0.1, activeTouchCount: 1, at: 1), .drawStroke)
            XCTAssertEqual(engine.classify(source: .finger, contactRadius: .nan, activeTouchCount: 1, at: 1), .rejectAsPalm)
        }
    }

    func testPencilSeenLocksSingleFingerDrawing() {
        let engine = PalmRejectionEngine(sensitivity: .medium)
        XCTAssertEqual(engine.classify(source: .finger, contactRadius: 20, activeTouchCount: 1, at: 1), .drawStroke)
        XCTAssertEqual(engine.classify(source: .pencil, contactRadius: 1, activeTouchCount: 1, at: 2), .drawStroke)
        XCTAssertTrue(engine.isPencilSeenInSession)
        XCTAssertEqual(engine.classify(source: .finger, contactRadius: 20, activeTouchCount: 1, at: 3), .scrollOrPan)

        engine.allowDrawWithFinger = true
        XCTAssertEqual(engine.classify(source: .finger, contactRadius: 20, activeTouchCount: 1, at: 3.1), .drawStroke)

        engine.allowDrawWithFinger = false
        engine.resetPencilSeenForTesting()
        XCTAssertFalse(engine.isPencilSeenInSession)
        XCTAssertEqual(engine.classify(source: .finger, contactRadius: 20, activeTouchCount: 1, at: 3.2), .drawStroke)
    }

    func testPostPencilCooldownRejectsWristDrop() {
        let clock = FakeClock(now: 10.0)
        let engine = PalmRejectionEngine(sensitivity: .medium, clock: { clock.now })

        XCTAssertFalse(engine.isWritingHandNear(at: 0.1), "No pencil yet: a finger tap may undo")
        XCTAssertTrue(engine.mayDraw(source: .pencil, contactRadius: 1))
        XCTAssertTrue(engine.isWritingHandNear(at: 10.2), "Knuckles next to the pencil must not undo")
        XCTAssertFalse(engine.isWritingHandNear(at: 10.4))
        XCTAssertEqual(engine.classify(source: .finger, contactRadius: 20, activeTouchCount: 1, at: 10.200), .rejectAsPalm)
        XCTAssertEqual(engine.classify(source: .finger, contactRadius: 20, activeTouchCount: 1, at: 10.349), .rejectAsPalm)
        XCTAssertEqual(engine.classify(source: .finger, contactRadius: 20, activeTouchCount: 1, at: 10.351), .scrollOrPan)
        XCTAssertEqual(engine.classify(source: .finger, contactRadius: 20, activeTouchCount: 1, at: 10.400), .scrollOrPan)

        // External clock drives mayDraw(_:) and cooldown still protects when allowDrawWithFinger is on.
        clock.now = 10.2
        XCTAssertFalse(engine.mayDraw(source: .finger, contactRadius: 20))
        engine.allowDrawWithFinger = true
        XCTAssertEqual(engine.classify(source: .finger, contactRadius: 20, activeTouchCount: 1, at: 10.200), .rejectAsPalm)
        clock.now = 10.5
        XCTAssertTrue(engine.mayDraw(source: .finger, contactRadius: 20))
    }

    func testMultiTouchScrollsWhilePalmIsStillRejected() {
        let engine = PalmRejectionEngine(sensitivity: .medium)
        XCTAssertEqual(engine.classify(source: .finger, contactRadius: 14, activeTouchCount: 2, at: 1), .scrollOrPan)
        XCTAssertEqual(engine.classify(source: .finger, contactRadius: 72, activeTouchCount: 2, at: 1), .rejectAsPalm)
    }

    func testSensitivityDefaultsPersistence() throws {
        let suite = "com.inkforge.tests.palm.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        PalmRejectionEngine(sensitivity: .high).saveSensitivity(to: defaults)
        let reader = PalmRejectionEngine(sensitivity: .low)
        reader.loadSensitivity(from: defaults)
        XCTAssertEqual(reader.sensitivity, .high)
    }

    func testInkStrokeMachineWithPalmRejectionEngine() {
        let machine = InkStrokeMachine()
        let engine = PalmRejectionEngine(sensitivity: .medium)
        let recorder = StrokeEventRecorder()
        let contacts = ContactPool()
        machine.filter = engine
        machine.handler = recorder

        // Palm landing during a finger stroke is ignored and does not cancel it.
        let f1 = contacts.make(.finger, radius: 10)
        machine.began(f1, samples: [makeSample(x: 0, time: 1.0)])
        machine.began(contacts.make(.finger, radius: 72), samples: [makeSample(x: 200, time: 1.02)])
        machine.ended(f1.id, samples: [makeSample(x: 20, time: 1.05)])
        XCTAssertEqual(recorder.events, [.began(.finger), .ended])

        // A second non-palm finger within 60 ms cancels the first finger stroke for pinch/pan.
        let f2 = contacts.make(.finger, radius: 10)
        let f3 = contacts.make(.finger, radius: 10)
        machine.began(f2, samples: [makeSample(x: 0, time: 2.0)])
        machine.began(f3, samples: [makeSample(x: 80, time: 2.03)])
        machine.ended(f2.id, samples: [makeSample(x: 2, time: 2.1)])
        machine.ended(f3.id, samples: [makeSample(x: 82, time: 2.1)])
        XCTAssertEqual(recorder.events.suffix(2), [.began(.finger), .cancelled])

        // Simultaneous 2-finger landing does not begin a stroke.
        var sim = contacts.make(.finger, radius: 10)
        sim.simultaneousCount = 2
        machine.began(sim, samples: [makeSample(x: 40, time: 3.0)])
        machine.ended(sim.id, samples: [makeSample(x: 40, time: 3.1)])
        XCTAssertEqual(recorder.events.count, 4)

        // Long pencil stroke updates cooldown from lift time, not only from began.
        let pen = contacts.make(.pencil, radius: 1)
        machine.began(pen, samples: [makeSample(x: 10, time: 5.0)])
        machine.moved(pen.id, samples: [makeSample(x: 50, time: 6.0)], predicted: [])
        machine.ended(pen.id, samples: [makeSample(x: 90, time: 7.0)])
        XCTAssertEqual(engine.lastPencilContactTime, 7.0)
        XCTAssertEqual(engine.classify(source: .finger, contactRadius: 18, activeTouchCount: 1, at: 7.2), .rejectAsPalm)
        XCTAssertEqual(engine.classify(source: .finger, contactRadius: 18, activeTouchCount: 1, at: 7.4), .scrollOrPan)
    }

    // MARK: - 2. MultiFingerUndoGestures

    func testUndoRedoRecognizerConfigurationAndLifecycle() {
        let gestures = MultiFingerUndoGestures(palmRejection: PalmRejectionEngine())
        let host = UIView(frame: CGRect(x: 0, y: 0, width: 300, height: 300))
        let direct = [NSNumber(value: UITouch.TouchType.direct.rawValue)]

        XCTAssertEqual(gestures.twoFingerUndoRecognizer.numberOfTouchesRequired, 2)
        XCTAssertEqual(gestures.threeFingerRedoRecognizer.numberOfTouchesRequired, 3)
        XCTAssertEqual(gestures.twoFingerUndoRecognizer.allowedTouchTypes, direct)
        XCTAssertEqual(gestures.threeFingerRedoRecognizer.allowedTouchTypes, direct)
        XCTAssertFalse(gestures.twoFingerUndoRecognizer.cancelsTouchesInView)
        XCTAssertFalse(gestures.twoFingerUndoRecognizer.delaysTouchesBegan)
        XCTAssertFalse(gestures.threeFingerRedoRecognizer.cancelsTouchesInView)
        XCTAssertTrue(gestures.gestureRecognizer(gestures.twoFingerUndoRecognizer, shouldRecognizeSimultaneouslyWith: UIPanGestureRecognizer()))
        XCTAssertTrue(gestures.gestureRecognizer(gestures.threeFingerRedoRecognizer, shouldRecognizeSimultaneouslyWith: UIPinchGestureRecognizer()))
        XCTAssertFalse(gestures.gestureRecognizer(gestures.twoFingerUndoRecognizer, shouldRecognizeSimultaneouslyWith: UITapGestureRecognizer()))

        gestures.attach(to: host)
        XCTAssertEqual(host.gestureRecognizers?.count, 2)
        gestures.isEnabled = false
        XCTAssertFalse(gestures.twoFingerUndoRecognizer.isEnabled)
        XCTAssertFalse(gestures.threeFingerRedoRecognizer.isEnabled)
        gestures.detach()
        XCTAssertTrue(host.gestureRecognizers?.isEmpty ?? true)
    }

    func testTapGateUndoRedoAndRejectionRules() {
        var gate = MultiFingerTapGate<Int>()
        XCTAssertEqual(gate.began([tap(1, 100, 100, 1.0), tap(2, 160, 100, 1.02)], palmThresholdPt: 72), .pending)
        XCTAssertEqual(gate.moved([tap(1, 105, 104, 1.08), tap(2, 164, 103, 1.08)], palmThresholdPt: 72), .pending)
        XCTAssertEqual(gate.ended([tap(1, 105, 104, 1.15), tap(2, 164, 103, 1.16)], palmThresholdPt: 72), .undo)

        gate.reset()
        XCTAssertEqual(gate.began([tap(1, 100, 100, 2.0), tap(2, 150, 100, 2.01), tap(3, 200, 100, 2.02)], palmThresholdPt: 72), .pending)
        XCTAssertEqual(gate.ended([tap(1, 101, 101, 2.12), tap(2, 151, 101, 2.13), tap(3, 201, 101, 2.14)], palmThresholdPt: 72), .redo)

        // Palm-sized contact rejected.
        gate.reset()
        XCTAssertEqual(gate.began([tap(1, 100, 100, 0), tap(2, 180, 100, 0.01, radius: 72)], palmThresholdPt: 72), .failed)

        // Non-direct (pencil) rejected.
        gate.reset()
        XCTAssertEqual(gate.began([tap(1, 100, 100, 0, direct: false), tap(2, 150, 100, 0.01)], palmThresholdPt: 72), .failed)

        // Drift > 14 pt fails (pinch/pan protection).
        gate.reset()
        _ = gate.began([tap(1, 100, 100, 0), tap(2, 150, 100, 0.01)], palmThresholdPt: 72)
        XCTAssertEqual(gate.moved([tap(1, 115, 100, 0.05)], palmThresholdPt: 72), .failed)

        // Duration > 250 ms fails.
        gate.reset()
        _ = gate.began([tap(1, 100, 100, 0), tap(2, 150, 100, 0.01)], palmThresholdPt: 72)
        XCTAssertEqual(gate.ended([tap(1, 100, 100, 0.26), tap(2, 150, 100, 0.26)], palmThresholdPt: 72), .failed)

        // 4 fingers fail.
        gate.reset()
        XCTAssertEqual(
            gate.began([tap(1, 10, 10, 0), tap(2, 30, 10, 0), tap(3, 50, 10, 0), tap(4, 70, 10, 0)], palmThresholdPt: 72),
            .failed
        )

        // Staggered overlap (f1+f2 down -> f1 up -> f3 down -> f2+f3 up) must not yield redo or undo.
        gate.reset()
        XCTAssertEqual(gate.began([tap(1, 100, 100, 0), tap(2, 150, 100, 0.01)], palmThresholdPt: 72), .pending)
        XCTAssertEqual(gate.ended([tap(1, 100, 100, 0.05)], palmThresholdPt: 72), .pending)
        XCTAssertEqual(gate.began([tap(3, 200, 100, 0.06)], palmThresholdPt: 72), .pending)
        XCTAssertEqual(gate.ended([tap(2, 150, 100, 0.10), tap(3, 200, 100, 0.11)], palmThresholdPt: 72), .failed)
    }

    // MARK: - 3. DevicePpi (Spec 04 §5 Test 4)

    func testDevicePpiPhysicalCentimeterMathAndFallback() {
        let proM4 = DevicePpi.lookup(machineId: "iPad16,5")
        XCTAssertEqual(proM4, .known(ppi: 264.0))
        XCTAssertFalse(proM4.isEstimated)
        XCTAssertEqual(DevicePpi.pointsPerCentimeter(screenScale: 2.0, lookup: proM4) * 10.0, 519.685, accuracy: 0.05)
        XCTAssertEqual(DevicePpi.pointsPerInch(screenScale: 2.0, lookup: proM4), 132.0, accuracy: 0.01)

        let mini7 = DevicePpi.lookup(machineId: "iPad16,1")
        XCTAssertEqual(mini7, .known(ppi: 326.0))
        XCTAssertFalse(mini7.isEstimated)
        XCTAssertEqual(DevicePpi.pointsPerCentimeter(screenScale: 2.0, lookup: mini7) * 10.0, 641.732, accuracy: 0.05)

        let unknown = DevicePpi.lookup(machineId: "iPad99,9")
        XCTAssertEqual(unknown, .unknownFallback(ppi: 264.0, machineId: "iPad99,9"))
        XCTAssertTrue(unknown.isEstimated)
        XCTAssertEqual(DevicePpi.pointsPerInch(screenScale: 0, lookup: unknown), 132.0, accuracy: 0.01)
        XCTAssertTrue(DevicePpi.pointsPerCentimeter(screenScale: .nan, lookup: unknown).isFinite)
    }

    // MARK: - 4. RulerGeometry & PhysicalRulerView

    func testRulerEdgeSnapHorizontalRotatedAndPageSample() {
        let horizontal = RulerGeometry(center: CGPoint(x: 300, y: 200), lengthPt: 400, thicknessPt: 72)
        let nearTop = horizontal.snap(CGPoint(x: 240, y: 152.0)) // 12.0 pt from y=164
        XCTAssertTrue(nearTop.isSnapped)
        XCTAssertEqual(nearTop.edge, .top)
        XCTAssertEqual(nearTop.point.y, 164, accuracy: 1e-4)
        XCTAssertEqual(nearTop.brushFlags, RulerGeometry.straightSnapFlag)

        XCTAssertFalse(horizontal.snap(CGPoint(x: 240, y: 151.9)).isSnapped)
        XCTAssertEqual(horizontal.snap(CGPoint(x: 350, y: 244)).edge, .bottom)
        XCTAssertFalse(horizontal.snap(CGPoint(x: 600, y: 164)).isSnapped)

        // Rotated ruler perpendicular projection.
        let angle = CGFloat.pi / 5
        let rotated = RulerGeometry(center: CGPoint(x: 400, y: 300), angleRadians: angle, lengthPt: 500, thicknessPt: 72)
        let onEdge = rotated.project(CGPoint(x: 450, y: 280), onto: .top)
        let normal = CGPoint(x: -sin(angle), y: cos(angle))
        let input = CGPoint(x: onEdge.x - normal.x * 9.5, y: onEdge.y - normal.y * 9.5)
        let snapped = rotated.snap(input)
        XCTAssertTrue(snapped.isSnapped)
        XCTAssertEqual(snapped.point.x, onEdge.x, accuracy: 1e-4)
        XCTAssertEqual(snapped.point.y, onEdge.y, accuracy: 1e-4)
        let dot = (snapped.point.x - input.x) * cos(angle) + (snapped.point.y - input.y) * sin(angle)
        XCTAssertEqual(dot, 0, accuracy: 1e-4)

        // Page-space sample snapping & STRAIGHT_SNAP flag preservation.
        let page = PagePlacement(origin: CGPoint(x: 50, y: 40), zoom: 2.0)
        var sample = makeSample(x: 100, y: 58, time: 1.0, zoom: 2.0) // view (250, 156) -> 8 pt from top
        XCTAssertEqual(horizontal.snapSample(&sample, page: page), .top)
        XCTAssertEqual(sample.y, 62, accuracy: 1e-3)
        let baseFlags: UInt32 = (1 << 1) | (1 << 12)
        let withSnap = RulerGeometry.applyingStraightSnap(to: baseFlags, snapped: true)
        XCTAssertEqual(withSnap, baseFlags | 1)
        XCTAssertEqual(RulerGeometry.applyingStraightSnap(to: withSnap, snapped: false), baseFlags)
    }

    func testRulerControlsGesturesHIGAndGeometryConversion() {
        let host = UIView(frame: CGRect(x: 0, y: 0, width: 800, height: 600))
        let ruler = PhysicalRulerView(lengthPt: 520, thicknessPt: 72, ppiLookup: .unknownFallback(ppi: 264, machineId: "iPad99,9"))
        ruler.center = CGPoint(x: 400, y: 300)
        host.addSubview(ruler)
        host.layoutIfNeeded()

        XCTAssertGreaterThanOrEqual(ruler.bounds.height, InkTheme.HIG.minimumTapTarget)
        XCTAssertGreaterThanOrEqual(ruler.unitToggleButton.frame.width, InkTheme.HIG.minimumTapTarget)
        XCTAssertGreaterThanOrEqual(ruler.unitToggleButton.frame.height, InkTheme.HIG.minimumTapTarget)
        XCTAssertTrue(ruler.angleLabel.adjustsFontForContentSizeCategory)
        XCTAssertTrue(ruler.estimatedBadgeLabel.adjustsFontForContentSizeCategory)
        XCTAssertFalse(ruler.estimatedBadgeLabel.isHidden)

        let direct = [NSNumber(value: UITouch.TouchType.direct.rawValue)]
        XCTAssertEqual(ruler.panGestureRecognizer.allowedTouchTypes, direct)
        XCTAssertEqual(ruler.rotationGestureRecognizer.allowedTouchTypes, direct)
        XCTAssertTrue(ruler.gestureRecognizer(ruler.panGestureRecognizer, shouldRecognizeSimultaneouslyWith: ruler.rotationGestureRecognizer))

        var lastUnit: RulerUnit?
        ruler.onUnitChanged = { lastUnit = $0 }
        ruler.toggleUnit()
        XCTAssertEqual(lastUnit, .inches)

        ruler.applyTranslationDelta(CGPoint(x: 25, y: -15))
        ruler.applyRotationDelta(.pi / 6)
        let converted = ruler.geometry(in: host)
        XCTAssertEqual(converted.center.x, 425, accuracy: 0.5)
        XCTAssertEqual(converted.center.y, 285, accuracy: 0.5)
        XCTAssertEqual(converted.angleRadians, .pi / 6, accuracy: 1e-3)
        XCTAssertEqual(ruler.angleLabel.text, "30°")
    }

    // MARK: - 5. Visual Verification Snapshots (XCTAttachment)

    func testRulerVisualSnapshots() throws {
        let light = renderRulerScene(unit: .centimeters, angleDeg: -15, ppi: .known(ppi: 264), style: .light)
        XCTAssertTrue(try hasVisibleContent(light), "light ruler snapshot must not be blank")
        attach(light, name: "ruler-cm-light")

        let dark = renderRulerScene(unit: .inches, angleDeg: 12, ppi: .unknownFallback(ppi: 264, machineId: "iPad99,9"), style: .dark)
        XCTAssertTrue(try hasVisibleContent(dark), "dark ruler snapshot must not be blank")
        attach(dark, name: "ruler-in-dark-estimated")
    }

    private func renderRulerScene(
        unit: RulerUnit, angleDeg: CGFloat, ppi: DevicePpi.LookupResult, style: UIUserInterfaceStyle
    ) -> UIImage {
        let bounds = CGRect(x: 0, y: 0, width: 700, height: 380)
        let host = UIView(frame: bounds)
        host.overrideUserInterfaceStyle = style
        host.backgroundColor = style == .dark ? InkTheme.paperSmartDark.uiColor : InkTheme.paperPureWhite.uiColor

        let ruler = PhysicalRulerView(lengthPt: 540, thicknessPt: 72, ppiLookup: ppi)
        ruler.screenScaleOverride = 2.0
        ruler.unit = unit
        ruler.highlightedEdge = .top
        ruler.center = CGPoint(x: bounds.midX, y: bounds.midY)
        ruler.angleRadians = angleDeg * .pi / 180
        host.addSubview(ruler)
        ruler.unitToggleButton.updateConfiguration()
        ruler.layoutIfNeeded()
        host.addSubview(RulerStrokeOverlayView(frame: bounds, geometry: ruler.geometry(in: host)))
        host.layoutIfNeeded()

        return UIGraphicsImageRenderer(bounds: bounds).image { ctx in
            if !host.drawHierarchy(in: bounds, afterScreenUpdates: true) {
                host.layer.render(in: ctx.cgContext)
            }
        }
    }

    private func hasVisibleContent(_ image: UIImage) throws -> Bool {
        let cg = try XCTUnwrap(image.cgImage)
        guard cg.width > 0, cg.height > 0 else { return false }
        var bytes = [UInt8](repeating: 0, count: cg.width * cg.height * 4)
        guard let ctx = CGContext(
            data: &bytes, width: cg.width, height: cg.height, bitsPerComponent: 8,
            bytesPerRow: cg.width * 4, space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ) else { return false }
        ctx.draw(cg, in: CGRect(x: 0, y: 0, width: cg.width, height: cg.height))
        let r0 = bytes[0], g0 = bytes[1], b0 = bytes[2]
        for i in stride(from: 4, to: bytes.count, by: 64) {
            if bytes[i] != r0 || bytes[i + 1] != g0 || bytes[i + 2] != b0 { return true }
        }
        return false
    }

    private func attach(_ image: UIImage, name: String) {
        let attachment = XCTAttachment(image: image)
        attachment.name = name
        attachment.lifetime = .keepAlways
        XCTContext.runActivity(named: name) { $0.add(attachment) }
    }
}

// MARK: - Helpers

@MainActor
private final class FakeClock {
    var now: CFTimeInterval
    init(now: CFTimeInterval) { self.now = now }
}

@MainActor
private final class ContactPool {
    private var tokens: [NSObject] = []
    func make(_ source: InkInputSource, radius: Double) -> InkContact {
        let token = NSObject()
        tokens.append(token)
        return InkContact(id: ObjectIdentifier(token), source: source, radius: radius)
    }
}

private func makeSample(x: Float, y: Float = 0, time: Double, zoom: Float = 1) -> RawTouchSample {
    RawTouchSample(
        x: x, y: y, force: 0.5, altitude: 1, azimuth: 0, roll_angle: 0,
        timestamp_sec: time, estimation_update_index: 0, phase: 1, input_kind: 0, flags: 0, zoom_scale: zoom
    )
}

private func tap(
    _ id: Int, _ x: CGFloat, _ y: CGFloat, _ t: TimeInterval, direct: Bool = true, radius: CGFloat = 12
) -> MultiFingerTapContact<Int> {
    MultiFingerTapContact(id: id, isDirect: direct, majorRadiusPt: radius, location: CGPoint(x: x, y: y), timestamp: t)
}

@MainActor
private final class StrokeEventRecorder: InkInputHandler {
    enum Event: Equatable { case began(InkInputSource), ended, cancelled }
    private(set) var events: [Event] = []
    func inkBegan(_ samples: UnsafeBufferPointer<RawTouchSample>, source: InkInputSource, erasing: Bool) -> Bool {
        events.append(.began(source)); return true
    }
    func inkMoved(_ samples: UnsafeBufferPointer<RawTouchSample>, predicted: UnsafeBufferPointer<RawTouchSample>) {}
    func inkForceUpdated(estimationUpdateIndex: UInt64, force: Float, altitude: Float, azimuth: Float) {}
    func inkEnded(_ samples: UnsafeBufferPointer<RawTouchSample>) { events.append(.ended) }
    func inkCancelled() { events.append(.cancelled) }
}

@MainActor
private final class RulerStrokeOverlayView: UIView {
    private let geometry: RulerGeometry
    init(frame: CGRect, geometry: RulerGeometry) {
        self.geometry = geometry
        super.init(frame: frame)
        isOpaque = false; backgroundColor = .clear; isUserInteractionEnabled = false
    }
    required init?(coder: NSCoder) { return nil }

    override func draw(_ rect: CGRect) {
        let cosA = cos(geometry.angleRadians), sinA = sin(geometry.angleRadians)
        let normal = CGPoint(x: -sinA, y: cosA)
        let halfThick = geometry.thicknessPt * 0.5
        let rawPath = UIBezierPath(), snappedPath = UIBezierPath()
        for i in 0...40 {
            let t = CGFloat(i) / 40
            let along = -200 + t * 400
            let wobble = 6.5 + 4.0 * sin(t * .pi * 6)
            let raw = CGPoint(
                x: geometry.center.x + along * cosA - (halfThick + wobble) * normal.x,
                y: geometry.center.y + along * sinA - (halfThick + wobble) * normal.y
            )
            let snapped = geometry.snap(raw).point
            if i == 0 { rawPath.move(to: raw); snappedPath.move(to: snapped) }
            else { rawPath.addLine(to: raw); snappedPath.addLine(to: snapped) }
        }
        InkTheme.statusDestructiveToken.light.uiColor.withAlphaComponent(0.55).setStroke()
        rawPath.lineWidth = 1.5; rawPath.setLineDash([5, 4], count: 2, phase: 0); rawPath.stroke()
        InkTheme.defaultAccent.override.primary.light.uiColor.setStroke()
        snappedPath.lineWidth = 3.0; snappedPath.lineCapStyle = .round; snappedPath.stroke()
    }
}
