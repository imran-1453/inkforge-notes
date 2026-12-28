import CoreGraphics
import Foundation
import UIKit

/// Contract strings for Apple Pencil double-tap (`docs/CONTRACTS.md` §8.3).
/// The radial arc menu belongs exclusively to Apple Pencil Pro squeeze.
public enum PencilDoubleTapAction: String, CaseIterable, Codable, Sendable {
    case switchEraser = "switchEraser"
    case switchLastTool = "switchLastTool"
    case showColorPalette = "showColorPalette"
    case none = "none"
}

/// Contract strings for Apple Pencil Pro squeeze (`docs/CONTRACTS.md` §8.3).
public enum PencilSqueezeAction: String, CaseIterable, Codable, Sendable {
    case arcMenu = "arcMenu"
    case switchEraser = "switchEraser"
    case switchLastTool = "switchLastTool"
    case undo = "undo"
}

/// Sanitized Apple Pencil hover reading in the attached view's coordinate space.
public struct PencilHoverState: Equatable, Sendable {
    public let location: CGPoint
    /// Normalized hover height: `0.0` at the glass, `1.0` at max range (~12 mm).
    public let zOffset: CGFloat
    /// Angle from screen plane in radians (`0` parallel, `pi/2` vertical). `0` when unsupported.
    public let altitudeAngle: CGFloat
    /// Horizontal direction in view coordinates (radians).
    public let azimuthAngle: CGFloat
    /// Barrel roll angle in radians (iPadOS 17.5+ Apple Pencil Pro), or `nil` when unavailable.
    public let rollAngle: CGFloat?

    public init(
        location: CGPoint, zOffset: CGFloat = 0, altitudeAngle: CGFloat = .pi / 2,
        azimuthAngle: CGFloat = 0, rollAngle: CGFloat? = nil
    ) {
        self.location = CGPoint(x: location.x.isFinite ? location.x : 0, y: location.y.isFinite ? location.y : 0)
        self.zOffset = zOffset.isFinite ? min(max(zOffset, 0), 1) : 0
        self.altitudeAngle = altitudeAngle.isFinite ? min(max(altitudeAngle, 0), .pi / 2) : 0
        self.azimuthAngle = azimuthAngle.isFinite ? azimuthAngle : 0
        self.rollAngle = (rollAngle?.isFinite == true) ? rollAngle : nil
    }
}

/// Pure gesture-action and anchor resolution rules testable without Apple Pencil hardware.
public enum PencilGestureResolver: Sendable {
    public static func resolveDoubleTap(
        configured: PencilDoubleTapAction, systemPreferred: UIPencilPreferredAction
    ) -> PencilDoubleTapAction? {
        guard systemPreferred != .ignore, configured != .none else { return nil }
        return configured
    }

    public static func resolveSqueeze(
        configured: PencilSqueezeAction, systemPreferred: UIPencilPreferredAction
    ) -> PencilSqueezeAction? {
        guard systemPreferred != .ignore else { return nil }
        return configured
    }

    public static func anchorPoint(
        hoverPoseLocation: CGPoint?, lastHoverLocation: CGPoint?,
        lastPencilLocation: CGPoint?, containerBounds: CGRect
    ) -> CGPoint {
        for pt in [hoverPoseLocation, lastHoverLocation, lastPencilLocation].compactMap({ $0 }) where pt.x.isFinite && pt.y.isFinite {
            return pt
        }
        return CGPoint(x: containerBounds.midX, y: containerBounds.midY)
    }
}

/// Coordinates Apple Pencil double-tap, Apple Pencil Pro squeeze, hover, and barrel roll.
/// Decoupled from `EditorSession`: callers attach to a view and observe closures.
@MainActor
public final class PencilProCoordinator: NSObject {
    public typealias PreferredActionProvider = @MainActor () -> UIPencilPreferredAction

    public var doubleTapAction: PencilDoubleTapAction
    public var squeezeAction: PencilSqueezeAction
    public var lastPencilLocation: CGPoint?
    public private(set) var lastHoverLocation: CGPoint?
    public private(set) var lastRollAngle: CGFloat?
    public private(set) var isHovering = false

    public var onDoubleTap: ((PencilDoubleTapAction, CGPoint?) -> Void)?
    public var onSqueeze: ((PencilSqueezeAction, CGPoint?) -> Void)?
    public var onHoverChanged: ((PencilHoverState) -> Void)?
    public var onHoverEnded: (() -> Void)?
    public var onRollAngleChanged: ((CGFloat) -> Void)?

    public let pencilInteraction = UIPencilInteraction()
    public let hoverRecognizer = UIHoverGestureRecognizer()
    public var preferredTapActionProvider: PreferredActionProvider
    public var preferredSqueezeActionProvider: PreferredActionProvider
    private weak var attachedView: UIView?

    public var isEnabled: Bool {
        get { pencilInteraction.isEnabled && hoverRecognizer.isEnabled }
        set {
            pencilInteraction.isEnabled = newValue
            hoverRecognizer.isEnabled = newValue
            if !newValue && isHovering { endHover() }
        }
    }

    public init(
        doubleTapAction: PencilDoubleTapAction = .switchEraser,
        squeezeAction: PencilSqueezeAction = .arcMenu,
        preferredTapActionProvider: @escaping PreferredActionProvider = { UIPencilInteraction.preferredTapAction },
        preferredSqueezeActionProvider: @escaping PreferredActionProvider = { PencilProCoordinator.defaultSystemSqueezeAction() }
    ) {
        self.doubleTapAction = doubleTapAction
        self.squeezeAction = squeezeAction
        self.preferredTapActionProvider = preferredTapActionProvider
        self.preferredSqueezeActionProvider = preferredSqueezeActionProvider
        super.init()
        pencilInteraction.delegate = self
        hoverRecognizer.allowedTouchTypes = [NSNumber(value: UITouch.TouchType.pencil.rawValue)]
        hoverRecognizer.addTarget(self, action: #selector(handleHover(_:)))
    }

    public static func defaultSystemSqueezeAction() -> UIPencilPreferredAction {
        if #available(iOS 17.5, *) { return UIPencilInteraction.preferredSqueezeAction }
        return .ignore
    }

    public func attach(to view: UIView) {
        guard attachedView !== view else { return }
        detach()
        view.addInteraction(pencilInteraction)
        view.addGestureRecognizer(hoverRecognizer)
        attachedView = view
    }

    public func detach() {
        if isHovering { endHover() }
        attachedView?.removeInteraction(pencilInteraction)
        attachedView?.removeGestureRecognizer(hoverRecognizer)
        attachedView = nil
    }

    @discardableResult
    public func triggerDoubleTap(at location: CGPoint? = nil) -> PencilDoubleTapAction? {
        guard isEnabled,
              let action = PencilGestureResolver.resolveDoubleTap(
                configured: doubleTapAction, systemPreferred: preferredTapActionProvider()
              )
        else { return nil }
        onDoubleTap?(action, resolvedAnchor(for: location))
        return action
    }

    @discardableResult
    public func triggerSqueeze(at location: CGPoint? = nil) -> PencilSqueezeAction? {
        guard isEnabled,
              let action = PencilGestureResolver.resolveSqueeze(
                configured: squeezeAction, systemPreferred: preferredSqueezeActionProvider()
              )
        else { return nil }
        onSqueeze?(action, resolvedAnchor(for: location))
        return action
    }

    public func processHover(_ state: PencilHoverState) {
        guard isEnabled else { return }
        isHovering = true
        lastHoverLocation = state.location
        if let roll = state.rollAngle { noteRollAngle(roll) }
        onHoverChanged?(state)
    }

    public func endHover() {
        guard isHovering else { return }
        isHovering = false
        onHoverEnded?()
    }

    private func noteRollAngle(_ roll: CGFloat) {
        guard roll.isFinite else { return }
        if lastRollAngle.map({ abs($0 - roll) > 1e-4 }) ?? true {
            lastRollAngle = roll
            onRollAngleChanged?(roll)
        }
    }

    private func resolvedAnchor(for poseLocation: CGPoint?) -> CGPoint? {
        if let bounds = attachedView?.bounds {
            return PencilGestureResolver.anchorPoint(
                hoverPoseLocation: poseLocation, lastHoverLocation: lastHoverLocation,
                lastPencilLocation: lastPencilLocation, containerBounds: bounds
            )
        }
        return [poseLocation, lastHoverLocation, lastPencilLocation].compactMap { $0 }.first { $0.x.isFinite && $0.y.isFinite }
    }

    @objc private func handleHover(_ recognizer: UIHoverGestureRecognizer) {
        switch recognizer.state {
        case .began, .changed:
            guard let view = attachedView ?? recognizer.view else { return }
            let loc = recognizer.location(in: view)
            guard loc.x.isFinite, loc.y.isFinite else { return }
            var roll: CGFloat?
            if #available(iOS 17.5, *) { roll = recognizer.rollAngle }
            processHover(PencilHoverState(
                location: loc, zOffset: recognizer.zOffset,
                altitudeAngle: recognizer.altitudeAngle, azimuthAngle: recognizer.azimuthAngle(in: view), rollAngle: roll
            ))
        case .ended, .cancelled, .failed:
            endHover()
        default:
            break
        }
    }
}

extension PencilProCoordinator: UIPencilInteractionDelegate {
    @available(iOS 17.5, *)
    public func pencilInteraction(_ interaction: UIPencilInteraction, didReceiveTap tap: UIPencilInteraction.Tap) {
        triggerDoubleTap(at: tap.hoverPose?.location)
    }

    @available(iOS 17.5, *)
    public func pencilInteraction(_ interaction: UIPencilInteraction, didReceiveSqueeze squeeze: UIPencilInteraction.Squeeze) {
        guard squeeze.phase == .ended else { return }
        if let pose = squeeze.hoverPose {
            noteRollAngle(pose.rollAngle)
            triggerSqueeze(at: pose.location)
        } else {
            triggerSqueeze(at: nil)
        }
    }

    @available(iOS, introduced: 12.1, deprecated: 17.5)
    public func pencilInteractionDidTap(_ interaction: UIPencilInteraction) {
        triggerDoubleTap(at: nil)
    }
}
