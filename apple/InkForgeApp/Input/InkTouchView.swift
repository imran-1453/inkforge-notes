import InkCoreFFI
import UIKit

/// What the selected tool and the eraser preferences mean for touches.
public struct InkTouchOptions: Sendable, Equatable {
    public var isEraserSelected = false
    var usesLassoEraser = false
    /// `BrushConfigC.flags` of the selected tool.
    public var brushFlags: UInt32 = 0
    /// `EraserPreferences.hold_to_erase_enabled`
    public var isHoldToEraseEnabled = true
    var allowsFingerHoldToErase = true
    /// `EraserPreferences.hold_to_erase_sensitivity`, 0...100. Higher needs less pressure.
    public var holdToEraseSensitivity: UInt8 = 50

    public init() {}

    /// `AUTO_DESELECT_HINT`, bit 12 of `BrushConfigC.flags`
    var isOneShotEraser: Bool { isEraserSelected && brushFlags & (1 << 12) != 0 }

    /// Normalized force. At sensitivity 0 only holding still erases.
    var eraserForce: Float { 1 - Float(min(holdToEraseSensitivity, 100)) / 200 }
}

/// Catches pencil and finger strokes on the canvas and passes them to `handler`.
///
/// A scroll view must be able to pinch with the same touches, so put this view inside it, turn off
/// `delaysContentTouches`, let its pan recognizer need two touches and limit its recognizers to
/// direct touches. Toolbars belong next to or above this view.
public final class InkTouchView: UIView {
    /// Not retained.
    public var handler: (any InkInputHandler)? {
        get { machine.handler }
        set { machine.handler = newValue }
    }

    public var contactFilter: any ContactFilter {
        get { machine.filter }
        set { machine.filter = newValue }
    }

    /// A change of tool counts from the next stroke on.
    public var options: InkTouchOptions {
        get { machine.options }
        set { machine.options = newValue }
    }

    /// Keep it up to date while the page scrolls or zooms.
    public var page = PagePlacement()

    /// Called after a stroke with a one-shot eraser: select the previous tool again.
    public var onOneShotEraserUsed: (() -> Void)? {
        get { machine.onOneShotEraserUsed }
        set { machine.onOneShotEraserUsed = newValue }
    }

    var rulerGeometryAtStart: (() -> RulerGeometry?)?
    var onStrokeBegan: ((CGPoint, InkInputSource) -> Void)?
    var isDrawing: Bool { machine.hasStroke }

    private var rulerSnap: RulerStrokeSnap?
    private let machine = InkStrokeMachine()
    private let packer = TouchSamplePacker()

    public override init(frame: CGRect) {
        super.init(frame: frame)
        isMultipleTouchEnabled = true
    }

    public required init?(coder: NSCoder) {
        return nil
    }

    public override func willMove(toWindow newWindow: UIWindow?) {
        super.willMove(toWindow: newWindow)
        if newWindow == nil {
            // The running touches may never report their end.
            machine.reset(at: ProcessInfo.processInfo.systemUptime)
            rulerSnap = nil
        }
    }

    // MARK: - Touches

    public override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        // A subview that ignores its touch passes it up to here.
        let simultaneousCount = event?.allTouches?.reduce(into: 0) { count, contact in
            if contact.type == .direct && contact.phase != .ended && contact.phase != .cancelled {
                count += 1
            }
        } ?? touches.count
        for touch in touches where touch.view === self {
            send(touch, of: event, phase: .began, simultaneousCount: simultaneousCount)
        }
    }

    public override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
        for touch in touches where machine.isDrawing(InkContact.ID(touch)) {
            send(touch, of: event, phase: .moved)
        }
    }

    public override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        for touch in touches {
            send(touch, of: event, phase: .ended)
        }
        if !machine.hasStroke { rulerSnap = nil }
    }

    public override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) {
        for touch in touches {
            machine.cancelled(InkContact.ID(touch), at: touch.timestamp)
        }
        if !machine.hasStroke { rulerSnap = nil }
    }

    public override func touchesEstimatedPropertiesUpdated(_ touches: Set<UITouch>) {
        for touch in touches {
            machine.forceUpdated(TouchReading(touch, in: self))
        }
    }

    private func send(
        _ touch: UITouch, of event: UIEvent?, phase: SamplePhase, simultaneousCount: Int = 1
    ) {
        var touches = event?.coalescedTouches(for: touch) ?? []
        if touches.isEmpty { touches = [touch] }
        let predicted = phase == .moved ? event?.predictedTouches(for: touch) : nil
        let contact = InkContact(
            id: InkContact.ID(touch),
            source: touch.type == .pencil ? .pencil : .finger,
            radius: Double(touch.majorRadius),
            simultaneousCount: simultaneousCount
        )
        let snap: RulerStrokeSnap?
        if phase == .began {
            if !options.isEraserSelected, let geometry = rulerGeometryAtStart?(), let first = touches.first {
                snap = RulerStrokeSnap(geometry: geometry, page: page, start: TouchReading(first, in: self))
            } else {
                snap = nil
            }
        } else {
            snap = machine.isDrawing(contact.id) ? rulerSnap : nil
        }
        if let snap {
            if phase == .moved, snap.hasMoved(fromStart: touch.preciseLocation(in: self)) {
                machine.stopHolding()
            }
            packer.send(touches, predicted: predicted ?? [], phase: phase, of: contact, to: machine) {
                var sample = TouchReading($0, in: self).sample(on: page)
                snap.apply(to: &sample)
                return sample
            }
        } else {
            packer.send(touches, predicted: predicted ?? [], phase: phase, of: contact, to: machine) {
                TouchReading($0, in: self).sample(on: page)
            }
        }
        if phase == .began, machine.isDrawing(contact.id) {
            rulerSnap = snap
            onStrokeBegan?(touch.preciseLocation(in: self), contact.source)
        }
    }
}

// MARK: - Decisions

struct InkContact {
    typealias ID = ObjectIdentifier

    let id: ID
    let source: InkInputSource
    /// In view points.
    var radius: Double = 0
    /// Number of touches landing on the view in the same `.began` event.
    var simultaneousCount: Int = 1
}

/// Picks the contact that draws and decides what becomes of its stroke. Knows no UIKit types.
@MainActor
final class InkStrokeMachine {
    /// A second finger this soon after the first means a pinch, not a stroke.
    static let pinchWindow: TimeInterval = 0.060
    /// A pencil stroke longer than this survives a cancel by the system.
    static let keepAfter: TimeInterval = 0.120
    static let holdTime: TimeInterval = 0.380
    /// Screen points a contact may wander and still count as held.
    static let stillRadius: Float = 4

    private struct Stroke {
        let contact: InkContact
        let start: RawTouchSample
        var newest: RawTouchSample
        let isOneShotEraser: Bool
        var isLasso: Bool
        let eraserForce: Float
        /// Only until the contact leaves its first point: later the writer would lose a real line.
        var mayTurnIntoEraser: Bool
    }

    weak var handler: (any InkInputHandler)?
    var filter: any ContactFilter = PalmRejectionEngine()
    var options = InkTouchOptions()
    var onOneShotEraserUsed: (() -> Void)?

    private var stroke: Stroke?
    /// Fingers on the view that the filter let through, drawing or not.
    private var fingers: Set<InkContact.ID> = []
    /// A contact that rests perfectly still sends no events.
    private var holdTimer: Task<Void, Never>?

    var hasStroke: Bool { stroke != nil }

    func isDrawing(_ id: InkContact.ID) -> Bool {
        stroke?.contact.id == id
    }

    // MARK: Contacts

    func began(_ contact: InkContact, samples: [RawTouchSample]) {
        guard let start = samples.first, let newest = samples.last else { return }

        let otherActive = fingers.count + (stroke?.contact.source == .pencil ? 1 : 0)
        let activeTouchCount = max(contact.simultaneousCount, otherActive + 1)
        let decision = filter.classify(
            source: contact.source,
            contactRadius: contact.radius,
            activeTouchCount: activeTouchCount,
            at: start.timestamp_sec
        )

        switch decision {
        case .rejectAsPalm:
            return
        case .scrollOrPan:
            if contact.source == .finger {
                trackFingerAndCancelShortPinch(contact, at: start.timestamp_sec)
            }
            return
        case .drawStroke:
            break
        }

        switch contact.source {
        case .finger:
            let isAlone = fingers.isEmpty
            trackFingerAndCancelShortPinch(contact, at: start.timestamp_sec)
            guard isAlone, stroke == nil else { return }
        case .pencil:
            if newest.timestamp_sec > start.timestamp_sec {
                filter.noteContact(source: .pencil, at: newest.timestamp_sec)
            }
            if let stroke {
                guard stroke.contact.source == .finger else { return }
                // The hand usually lands before the tip.
                cancelStroke()
            }
        }

        let isEraser = options.isEraserSelected
        guard beginInk(samples, source: contact.source, erasing: isEraser) else { return }
        let mayTurnIntoEraser = options.isHoldToEraseEnabled && !isEraser
            && (contact.source == .pencil || options.allowsFingerHoldToErase)
        stroke = Stroke(
            contact: contact,
            start: start,
            newest: newest,
            isOneShotEraser: options.isOneShotEraser,
            isLasso: isEraser && options.usesLassoEraser,
            eraserForce: options.eraserForce,
            mayTurnIntoEraser: mayTurnIntoEraser
        )
        if mayTurnIntoEraser { startHoldTimer() }
    }

    private func trackFingerAndCancelShortPinch(_ contact: InkContact, at timestamp: TimeInterval) {
        fingers.insert(contact.id)
        if let stroke, stroke.contact.source == .finger,
           timestamp - stroke.start.timestamp_sec < Self.pinchWindow {
            cancelStroke()
        }
    }

    func moved(_ id: InkContact.ID, samples: [RawTouchSample], predicted: [RawTouchSample]) {
        guard isDrawing(id), let newest = samples.last else { return }
        if stroke?.contact.source == .pencil {
            filter.noteContact(source: .pencil, at: newest.timestamp_sec)
        }
        if asksForEraser(samples) { turnIntoEraser() }
        // The handler may have refused the eraser.
        guard isDrawing(id), let handler else { return }
        stroke?.newest = newest
        samples.withUnsafeBufferPointer { real in
            predicted.withUnsafeBufferPointer { guess in
                handler.inkMoved(real, predicted: guess)
            }
        }
    }

    func ended(_ id: InkContact.ID, samples: [RawTouchSample]) {
        fingers.remove(id)
        if let stroke, stroke.contact.id == id {
            if stroke.contact.source == .pencil {
                let endTime = samples.last?.timestamp_sec ?? stroke.newest.timestamp_sec
                filter.noteContact(source: .pencil, at: endTime)
            }
            finishStroke(samples)
        }
    }

    func cancelled(_ id: InkContact.ID, at time: TimeInterval) {
        fingers.remove(id)
        if let stroke, stroke.contact.id == id {
            if stroke.contact.source == .pencil {
                filter.noteContact(source: .pencil, at: time)
            }
            interruptStroke(at: time)
        }
    }

    /// Forgets all contacts, as if the system had cancelled them.
    func reset(at time: TimeInterval) {
        fingers.removeAll()
        interruptStroke(at: time)
    }

    /// Passes on every update, because it can belong to a stroke that ended.
    func forceUpdated(_ reading: TouchReading) {
        guard reading.updateIndex != 0 else { return }
        handler?.inkForceUpdated(
            estimationUpdateIndex: reading.updateIndex,
            force: reading.normalizedForce,
            altitude: Float(reading.altitude),
            azimuth: Float(reading.azimuth)
        )
    }

    // MARK: Stroke

    private func beginInk(
        _ samples: [RawTouchSample], source: InkInputSource, erasing: Bool
    ) -> Bool {
        guard let handler else { return false }
        return samples.withUnsafeBufferPointer {
            handler.inkBegan($0, source: source, erasing: erasing)
        }
    }

    private func interruptStroke(at time: TimeInterval) {
        guard let stroke else { return }
        let age = time - stroke.start.timestamp_sec
        if !stroke.isLasso, stroke.contact.source == .pencil, age > Self.keepAfter {
            finishStroke([])
        } else {
            cancelStroke()
        }
    }

    private func finishStroke(_ samples: [RawTouchSample]) {
        let wasOneShotEraser = stroke?.isOneShotEraser == true
        forgetStroke()
        if let handler {
            samples.withUnsafeBufferPointer { handler.inkEnded($0) }
        }
        if wasOneShotEraser { onOneShotEraserUsed?() }
    }

    private func cancelStroke() {
        forgetStroke()
        handler?.inkCancelled()
    }

    private func forgetStroke() {
        stroke = nil
        holdTimer?.cancel()
        holdTimer = nil
    }

    // MARK: Temporary eraser

    private func startHoldTimer() {
        holdTimer = Task { [weak self] in
            try? await Task.sleep(for: .seconds(InkStrokeMachine.holdTime))
            guard !Task.isCancelled, let self else { return }
            self.turnIntoEraser()
        }
    }

    func stopHolding() {
        stroke?.mayTurnIntoEraser = false
        holdTimer?.cancel()
    }

    private func asksForEraser(_ samples: [RawTouchSample]) -> Bool {
        guard let stroke, stroke.mayTurnIntoEraser else { return false }
        for sample in samples {
            let distance = hypot(sample.x - stroke.start.x, sample.y - stroke.start.y)
            guard distance * sample.zoom_scale <= Self.stillRadius else {
                stopHolding()
                return false
            }
            let isHeld = sample.timestamp_sec - stroke.start.timestamp_sec >= Self.holdTime
            let isPressed = stroke.contact.source == .pencil && sample.force > stroke.eraserForce
            if isHeld || isPressed { return true }
        }
        return false
    }

    private func turnIntoEraser() {
        guard var eraser = stroke, eraser.mayTurnIntoEraser else { return }
        eraser.mayTurnIntoEraser = false
        eraser.isLasso = options.usesLassoEraser
        cancelStroke()
        var start = eraser.newest
        start.phase = SamplePhase.began.rawValue
        if beginInk([start], source: eraser.contact.source, erasing: true) {
            stroke = eraser
        }
    }
}
