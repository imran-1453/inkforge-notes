import CoreGraphics
import Foundation
import UIKit

/// Major-radius palm rejection thresholds in UIKit points (Spec 04 `T-020`).
public enum PalmRejectionSensitivity: Int, CaseIterable, Codable, Sendable {
    case high = 0
    case medium = 1
    case low = 2

    public var radiusThresholdPt: CGFloat {
        switch self {
        case .high: 62.0
        case .medium: 72.0
        case .low: 82.0
        }
    }
}

/// Filters palm contacts, locks single-finger drawing after Apple Pencil use, and applies a
/// 350 ms post-pencil wrist cooldown window. Drop-in replacement for `ContactFilter`.
@MainActor
public final class PalmRejectionEngine: ContactFilter {
    public typealias Clock = @MainActor () -> CFTimeInterval

    public nonisolated static let defaultsKey = "inkforge.palmRejection.sensitivity"
    /// Post-pencil lift cooldown during which accidental wrist touches are rejected as palm.
    public nonisolated static let postPencilCooldownSec: CFTimeInterval = 0.35

    public var sensitivity: PalmRejectionSensitivity
    public var allowDrawWithFinger: Bool
    public private(set) var isPencilSeenInSession = false
    public private(set) var lastPencilContactTime: CFTimeInterval = 0

    private let clock: Clock

    public init(
        sensitivity: PalmRejectionSensitivity = .medium,
        allowDrawWithFinger: Bool = false,
        clock: @escaping Clock = { ProcessInfo.processInfo.systemUptime }
    ) {
        self.sensitivity = sensitivity
        self.allowDrawWithFinger = allowDrawWithFinger
        self.clock = clock
    }

    public func loadSensitivity(from defaults: UserDefaults = .standard) {
        guard defaults.object(forKey: Self.defaultsKey) != nil else { return }
        if let saved = PalmRejectionSensitivity(rawValue: defaults.integer(forKey: Self.defaultsKey)) {
            sensitivity = saved
        }
    }

    public func saveSensitivity(to defaults: UserDefaults = .standard) {
        defaults.set(sensitivity.rawValue, forKey: Self.defaultsKey)
    }

    public func isPalmRadius(_ radiusPt: CGFloat) -> Bool {
        !radiusPt.isFinite || radiusPt >= sensitivity.radiusThresholdPt
    }

    /// While the pencil writes and shortly after: fingers are then most likely the writing hand.
    public func isWritingHandNear(at timestamp: TimeInterval) -> Bool {
        isPencilSeenInSession && timestamp - lastPencilContactTime < Self.postPencilCooldownSec
    }

    public func classify(
        _ touch: UITouch,
        allTouchesCount: Int,
        now: CFTimeInterval? = nil
    ) -> TouchDecision {
        classify(
            source: touch.type == .pencil ? .pencil : .finger,
            contactRadius: Double(touch.majorRadius),
            activeTouchCount: max(allTouchesCount, 1),
            at: now ?? clock()
        )
    }

    // MARK: - ContactFilter

    public func mayDraw(source: InkInputSource, contactRadius: Double) -> Bool {
        classify(source: source, contactRadius: contactRadius, activeTouchCount: 1, at: clock()) == .drawStroke
    }

    public func classify(
        source: InkInputSource,
        contactRadius: Double,
        activeTouchCount: Int,
        at timestamp: TimeInterval
    ) -> TouchDecision {
        if source == .pencil {
            noteContact(source: .pencil, at: timestamp)
            return .drawStroke
        }
        if !contactRadius.isFinite || contactRadius >= Double(sensitivity.radiusThresholdPt) {
            return .rejectAsPalm
        }
        if activeTouchCount >= 2 { return .scrollOrPan }
        if isWritingHandNear(at: timestamp) {
            return .rejectAsPalm
        }
        if isPencilSeenInSession && !allowDrawWithFinger { return .scrollOrPan }
        return .drawStroke
    }

    public func noteContact(source: InkInputSource, at timestamp: TimeInterval) {
        guard source == .pencil else { return }
        if !isPencilSeenInSession || timestamp > lastPencilContactTime {
            lastPencilContactTime = timestamp
        }
        isPencilSeenInSession = true
    }

    public func resetPencilSeenForTesting() {
        isPencilSeenInSession = false
        lastPencilContactTime = 0
    }
}
