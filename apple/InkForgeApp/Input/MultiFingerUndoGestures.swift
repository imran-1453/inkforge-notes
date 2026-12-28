import CoreGraphics
import UIKit
import UIKit.UIGestureRecognizerSubclass

/// Recognizes 2-finger tap (Undo) and 3-finger tap (Redo) on direct finger touches only,
/// rejecting palm-sized contacts and deferring to scroll/zoom gestures.
/// Decoupled from `EditorSession`: callers supply `onUndo` and `onRedo` closures.
@MainActor
public final class MultiFingerUndoGestures: NSObject {
    public nonisolated static let maxTapDurationSec: TimeInterval = 0.25
    public nonisolated static let maxMovementPt: CGFloat = 14.0

    public let palmRejection: PalmRejectionEngine
    public var onUndo: (() -> Void)?
    public var onRedo: (() -> Void)?

    public let twoFingerUndoRecognizer: UITapGestureRecognizer
    public let threeFingerRedoRecognizer: UITapGestureRecognizer

    public var isEnabled: Bool {
        get { twoFingerUndoRecognizer.isEnabled && threeFingerRedoRecognizer.isEnabled }
        set {
            twoFingerUndoRecognizer.isEnabled = newValue
            threeFingerRedoRecognizer.isEnabled = newValue
        }
    }

    private weak var attachedView: UIView?
    private let undoRecognizer: PalmGuardedTapRecognizer
    private let redoRecognizer: PalmGuardedTapRecognizer

    public init(
        palmRejection: PalmRejectionEngine,
        onUndo: (() -> Void)? = nil,
        onRedo: (() -> Void)? = nil
    ) {
        self.palmRejection = palmRejection
        self.onUndo = onUndo
        self.onRedo = onRedo

        let undo = PalmGuardedTapRecognizer(requiredTouches: 2, palmRejection: palmRejection)
        let redo = PalmGuardedTapRecognizer(requiredTouches: 3, palmRejection: palmRejection)
        undo.require(toFail: redo)

        self.undoRecognizer = undo
        self.redoRecognizer = redo
        self.twoFingerUndoRecognizer = undo
        self.threeFingerRedoRecognizer = redo
        super.init()

        undo.delegate = self
        redo.delegate = self
        undo.addTarget(self, action: #selector(handleTwoFingerTap(_:)))
        redo.addTarget(self, action: #selector(handleThreeFingerTap(_:)))
    }

    public func attach(to view: UIView) {
        guard attachedView !== view else { return }
        detach()
        view.addGestureRecognizer(undoRecognizer)
        view.addGestureRecognizer(redoRecognizer)
        attachedView = view
    }

    public func detach() {
        attachedView?.removeGestureRecognizer(undoRecognizer)
        attachedView?.removeGestureRecognizer(redoRecognizer)
        attachedView = nil
    }

    @objc private func handleTwoFingerTap(_ recognizer: UITapGestureRecognizer) {
        if recognizer.state == .recognized { onUndo?() }
    }

    @objc private func handleThreeFingerTap(_ recognizer: UITapGestureRecognizer) {
        if recognizer.state == .recognized { onRedo?() }
    }

    private func isScrollOrZoomActive(in view: UIView?) -> Bool {
        var cursor = view
        while let current = cursor {
            if let sv = current as? UIScrollView, sv.isDragging || sv.isZooming { return true }
            cursor = current.superview
        }
        return false
    }
}

// MARK: - UIGestureRecognizerDelegate

extension MultiFingerUndoGestures: UIGestureRecognizerDelegate {
    public func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        guard touch.type == .direct else { return false }
        if palmRejection.isPalmRadius(touch.majorRadius) {
            if let guarded = gestureRecognizer as? PalmGuardedTapRecognizer, guarded.hasStarted {
                guarded.reject()
            }
            return false
        }
        return true
    }

    public func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
        if isScrollOrZoomActive(in: gestureRecognizer.view) { return false }
        return (gestureRecognizer as? PalmGuardedTapRecognizer)?.isFailed != true
    }

    public func gestureRecognizer(
        _ gestureRecognizer: UIGestureRecognizer,
        shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer
    ) -> Bool {
        guard other is UIPanGestureRecognizer || other is UIPinchGestureRecognizer else { return false }
        if other.state == .began || other.state == .changed {
            if let guarded = gestureRecognizer as? PalmGuardedTapRecognizer, guarded.hasStarted {
                guarded.reject()
            }
            return false
        }
        return true
    }
}

// MARK: - Pure Tap Gate (Shared by UIKit Recognizer & Unit Tests)

enum MultiFingerTapOutcome: Equatable, Sendable {
    case pending, undo, redo, failed
}

struct MultiFingerTapContact<ID: Hashable & Sendable>: Sendable {
    let id: ID
    let isDirect: Bool
    let majorRadiusPt: CGFloat
    let location: CGPoint
    let timestamp: TimeInterval
}

/// Pure state machine enforcing direct-only touches, palm radius rejection, <= 250 ms tap
/// duration, <= 14 pt drift, and touch count limits.
struct MultiFingerTapGate<ID: Hashable & Sendable>: Sendable {
    let maxTouches: Int
    let maxDurationSec: TimeInterval
    let maxMovementPt: CGFloat

    private var startTime: TimeInterval?
    private var initialLocations: [ID: CGPoint] = [:]
    private var activeIds: Set<ID> = []
    private var peakTouchCount = 0
    private(set) var isFailed = false
    var hasStarted: Bool { startTime != nil }

    init(
        maxTouches: Int = 3,
        maxDurationSec: TimeInterval = MultiFingerUndoGestures.maxTapDurationSec,
        maxMovementPt: CGFloat = MultiFingerUndoGestures.maxMovementPt
    ) {
        self.maxTouches = maxTouches
        self.maxDurationSec = maxDurationSec
        self.maxMovementPt = maxMovementPt
    }

    mutating func reset() {
        startTime = nil
        initialLocations.removeAll(keepingCapacity: true)
        activeIds.removeAll(keepingCapacity: true)
        peakTouchCount = 0
        isFailed = false
    }

    mutating func fail() { isFailed = true }

    mutating func began(_ contacts: [MultiFingerTapContact<ID>], palmThresholdPt: CGFloat) -> MultiFingerTapOutcome {
        guard !isFailed else { return .failed }
        for c in contacts {
            guard c.isDirect, c.majorRadiusPt.isFinite, c.majorRadiusPt < palmThresholdPt else {
                isFailed = true; return .failed
            }
            if let first = startTime {
                guard c.timestamp - first <= maxDurationSec else { isFailed = true; return .failed }
            } else {
                startTime = c.timestamp
            }
            initialLocations[c.id] = c.location
            activeIds.insert(c.id)
        }
        peakTouchCount = max(peakTouchCount, activeIds.count)
        if initialLocations.count > maxTouches || peakTouchCount > maxTouches {
            isFailed = true; return .failed
        }
        return .pending
    }

    mutating func moved(_ contacts: [MultiFingerTapContact<ID>], palmThresholdPt: CGFloat) -> MultiFingerTapOutcome {
        guard validate(contacts, palmThresholdPt: palmThresholdPt) else { isFailed = true; return .failed }
        return .pending
    }

    mutating func ended(_ contacts: [MultiFingerTapContact<ID>], palmThresholdPt: CGFloat) -> MultiFingerTapOutcome {
        guard validate(contacts, palmThresholdPt: palmThresholdPt) else { isFailed = true; return .failed }
        for c in contacts { activeIds.remove(c.id) }
        guard activeIds.isEmpty else { return .pending }
        guard initialLocations.count == peakTouchCount else { isFailed = true; return .failed }
        switch peakTouchCount {
        case 2: return .undo
        case 3: return .redo
        default: isFailed = true; return .failed
        }
    }

    private func validate(_ contacts: [MultiFingerTapContact<ID>], palmThresholdPt: CGFloat) -> Bool {
        guard !isFailed, let first = startTime else { return false }
        for c in contacts {
            guard c.isDirect, c.majorRadiusPt.isFinite, c.majorRadiusPt < palmThresholdPt,
                  c.timestamp - first <= maxDurationSec,
                  let origin = initialLocations[c.id],
                  hypot(c.location.x - origin.x, c.location.y - origin.y) <= maxMovementPt
            else { return false }
        }
        return true
    }
}

// MARK: - Palm-Guarded UITapGestureRecognizer

@MainActor
private final class PalmGuardedTapRecognizer: UITapGestureRecognizer {
    private let palmRejection: PalmRejectionEngine
    private var gate: MultiFingerTapGate<ObjectIdentifier>

    var isFailed: Bool { gate.isFailed }
    var hasStarted: Bool { gate.hasStarted }

    init(requiredTouches: Int, palmRejection: PalmRejectionEngine) {
        self.palmRejection = palmRejection
        self.gate = MultiFingerTapGate(maxTouches: requiredTouches)
        super.init(target: nil, action: nil)
        numberOfTouchesRequired = requiredTouches
        numberOfTapsRequired = 1
        allowedTouchTypes = [NSNumber(value: UITouch.TouchType.direct.rawValue)]
        cancelsTouchesInView = false
        delaysTouchesBegan = false
        delaysTouchesEnded = false
    }

    func reject() {
        gate.fail()
        if state == .possible { state = .failed }
    }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
        if isWritingHand(in: event) || gate.began(contacts(from: touches), palmThresholdPt: threshold) == .failed {
            reject(); return
        }
        super.touchesBegan(touches, with: event)
    }

    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent) {
        if isWritingHand(in: event) || gate.moved(contacts(from: touches), palmThresholdPt: threshold) == .failed {
            reject(); return
        }
        super.touchesMoved(touches, with: event)
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent) {
        let outcome = gate.ended(contacts(from: touches), palmThresholdPt: threshold)
        let expected: MultiFingerTapOutcome = (numberOfTouchesRequired == 2) ? .undo : .redo
        if isWritingHand(in: event) || outcome == .failed || (outcome != .pending && outcome != expected) {
            reject(); return
        }
        super.touchesEnded(touches, with: event)
    }

    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent) {
        gate.fail()
        super.touchesCancelled(touches, with: event)
    }

    override func reset() {
        gate.reset()
        super.reset()
    }

    private var threshold: CGFloat { palmRejection.sensitivity.radiusThresholdPt }

    private func contacts(from touches: Set<UITouch>) -> [MultiFingerTapContact<ObjectIdentifier>] {
        touches.map {
            MultiFingerTapContact(
                id: ObjectIdentifier($0),
                isDirect: $0.type == .direct,
                majorRadiusPt: $0.majorRadius,
                location: $0.location(in: view),
                timestamp: $0.timestamp
            )
        }
    }

    /// The knuckles of the writing hand are small enough to look like a tap, so an undo could
    /// take back what the pencil has just written.
    private func isWritingHand(in event: UIEvent) -> Bool {
        if palmRejection.isWritingHandNear(at: event.timestamp) { return true }
        return event.allTouches?.contains {
            $0.phase != .ended && $0.phase != .cancelled
                && ($0.type == .pencil
                    || ($0.type == .direct && palmRejection.isPalmRadius($0.majorRadius)))
        } ?? false
    }
}
