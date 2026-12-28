import InkCoreFFI
import UIKit

/// Where the page lies inside the touch view.
public struct PagePlacement: Sendable, Equatable {
    /// Top left corner of the page in view points.
    public let origin: CGPoint
    /// View points per page point.
    public let zoom: CGFloat

    public init(origin: CGPoint = .zero, zoom: CGFloat = 1) {
        self.origin = origin
        self.zoom = zoom.isFinite && zoom > 0 ? zoom : 1
    }
}

/// `RawTouchSample.phase`
enum SamplePhase: UInt8 {
    case began = 0
    case moved = 1
    case ended = 2
    case predicted = 4
}

/// The values of one `UITouch` that matter for ink. Tests cannot create a `UITouch`.
struct TouchReading {
    /// `RawTouchSample.input_kind`
    enum Kind: UInt8 {
        case pencil = 0
        case finger = 1
        case pointer = 2
    }

    var kind = Kind.pencil
    /// In view points.
    var location = CGPoint.zero
    var time: TimeInterval = 0
    var force: CGFloat = 0
    /// 0 when the hardware does not measure force.
    var maximumForce: CGFloat = 0
    var altitude: CGFloat = .pi / 2
    var azimuth: CGFloat = 0
    /// `nil` when the system does not report it.
    var roll: CGFloat?
    /// Links the sample to its later force update. 0 means that none will come.
    var updateIndex: UInt64 = 0
    var awaitsForce = false
    var awaitsAltitude = false

    var normalizedForce: Float {
        maximumForce > 0 ? Float(min(max(force / maximumForce, 0), 1)) : 0.5
    }

    func sample(on page: PagePlacement) -> RawTouchSample {
        var flags: UInt16 = 0
        if awaitsForce { flags |= 1 << 0 }
        if awaitsAltitude { flags |= 1 << 1 }
        if roll != nil { flags |= 1 << 2 }
        return RawTouchSample(
            x: Float((location.x - page.origin.x) / page.zoom),
            y: Float((location.y - page.origin.y) / page.zoom),
            force: normalizedForce,
            altitude: Float(altitude),
            azimuth: Float(azimuth),
            roll_angle: Float(roll ?? 0),
            timestamp_sec: time,
            estimation_update_index: updateIndex,
            phase: SamplePhase.moved.rawValue,
            input_kind: kind.rawValue,
            flags: flags,
            zoom_scale: Float(page.zoom)
        )
    }
}

extension TouchReading {
    @MainActor
    init(_ touch: UITouch, in view: UIView) {
        self.init()
        switch touch.type {
        case .pencil: kind = .pencil
        case .indirectPointer: kind = .pointer
        default: kind = .finger
        }
        location = touch.preciseLocation(in: view)
        time = touch.timestamp
        force = touch.force
        maximumForce = touch.maximumPossibleForce
        altitude = touch.altitudeAngle
        azimuth = touch.azimuthAngle(in: view)
        if #available(iOS 17.5, *), kind == .pencil {
            roll = touch.rollAngle
        }
        if let index = touch.estimationUpdateIndex {
            // UIKit does not promise that its indices start above 0, which the engine reserves.
            updateIndex = index.uint64Value &+ 1
        }
        awaitsForce = touch.estimatedPropertiesExpectingUpdates.contains(.force)
        awaitsAltitude = touch.estimatedPropertiesExpectingUpdates.contains(.altitude)
    }
}

/// Turns the touches of one event into samples and hands them to the stroke machine. Its buffers
/// are allocated once.
@MainActor
final class TouchSamplePacker {
    static let capacity = 32
    /// More would only draw a longer guess.
    static let maxPredicted = 8

    private var batch: [RawTouchSample] = []
    private var predictions: [RawTouchSample] = []

    init() {
        batch.reserveCapacity(Self.capacity)
        predictions.reserveCapacity(Self.maxPredicted)
    }

    /// Sends every touch in order, at most `capacity` per call.
    ///
    /// - Parameter touches: the real touches of the event, oldest first. Must not be empty.
    func send<Touch>(
        _ touches: [Touch],
        predicted: [Touch] = [],
        phase: SamplePhase,
        of contact: InkContact,
        to machine: InkStrokeMachine,
        sample: (Touch) -> RawTouchSample
    ) {
        predictions.removeAll(keepingCapacity: true)
        for touch in predicted.prefix(Self.maxPredicted) {
            var guess = sample(touch)
            guess.phase = SamplePhase.predicted.rawValue
            guess.estimation_update_index = 0
            predictions.append(guess)
        }

        batch.removeAll(keepingCapacity: true)
        var isFirstBatch = true
        for (index, touch) in touches.enumerated() {
            let isLast = index == touches.count - 1
            var next = sample(touch)
            if (phase == .began && index == 0) || (phase == .ended && isLast) {
                next.phase = phase.rawValue
            }
            batch.append(next)
            guard isLast || batch.count == Self.capacity else { continue }

            if phase == .began, isFirstBatch {
                machine.began(contact, samples: batch)
            } else if phase == .ended, isLast {
                machine.ended(contact.id, samples: batch)
            } else {
                machine.moved(contact.id, samples: batch, predicted: isLast ? predictions : [])
            }
            isFirstBatch = false
            batch.removeAll(keepingCapacity: true)
        }
    }
}
