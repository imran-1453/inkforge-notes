import Foundation
import InkCoreFFI

// How pen and finger input reaches whoever owns the ink engine.

public enum InkInputSource: Sendable, Equatable {
    case pencil
    case finger
}

/// Receives one stroke at a time from `InkTouchView`, on the main actor and inside the touch
/// callbacks. The buffers are reused: copy or consume the samples before returning.
@MainActor
public protocol InkInputHandler: AnyObject {
    /// - Parameter erasing: `true` for the selected eraser and for the temporary one.
    /// - Returns: `false` to ignore this touch until it lifts.
    func inkBegan(
        _ samples: UnsafeBufferPointer<RawTouchSample>,
        source: InkInputSource,
        erasing: Bool
    ) -> Bool

    /// - Parameter predicted: a guess that replaces the previous one. Never store it.
    func inkMoved(
        _ samples: UnsafeBufferPointer<RawTouchSample>,
        predicted: UnsafeBufferPointer<RawTouchSample>
    )

    /// The real force of a sample that was sent with an estimate. May arrive after `inkEnded`, and
    /// for a stroke that was cancelled or refused: ignore an index you do not know. Indices match
    /// `RawTouchSample.estimation_update_index`, not UIKit's own number.
    func inkForceUpdated(
        estimationUpdateIndex: UInt64,
        force: Float,
        altitude: Float,
        azimuth: Float
    )

    /// `samples` holds the last points and can be empty.
    func inkEnded(_ samples: UnsafeBufferPointer<RawTouchSample>)

    /// The stroke must leave no trace.
    func inkCancelled()
}

/// Outcome of evaluating a touch contact against palm rejection and finger-drawing rules.
public enum TouchDecision: Equatable, Sendable {
    case drawStroke
    case scrollOrPan
    case rejectAsPalm
}

/// Decides what a contact may do on the canvas.
@MainActor
public protocol ContactFilter: AnyObject {
    func mayDraw(source: InkInputSource, contactRadius: Double) -> Bool

    /// Classifies a new contact into drawing, viewport scroll/zoom, or ignored palm contact.
    func classify(
        source: InkInputSource,
        contactRadius: Double,
        activeTouchCount: Int,
        at timestamp: TimeInterval
    ) -> TouchDecision

    /// Observes ongoing or ending contact timestamps (such as pencil lift time for cooldown).
    func noteContact(source: InkInputSource, at timestamp: TimeInterval)
}

public extension ContactFilter {
    func classify(
        source: InkInputSource,
        contactRadius: Double,
        activeTouchCount: Int,
        at timestamp: TimeInterval
    ) -> TouchDecision {
        mayDraw(source: source, contactRadius: contactRadius) ? .drawStroke : .rejectAsPalm
    }

    func noteContact(source: InkInputSource, at timestamp: TimeInterval) {}
}
