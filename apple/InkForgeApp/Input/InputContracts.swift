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

/// Decides which contacts may draw. T-020 adds real palm rejection; until then a finger draws
/// only while no pencil has been seen.
@MainActor
public protocol ContactFilter: AnyObject {
    func mayDraw(source: InkInputSource, contactRadius: Double) -> Bool
}
