import CoreGraphics
import Foundation
import UIKit

/// One favorite pen slot shown in the radial arc menu (contract `slot_id: String`).
public struct ArcMenuSlot: Equatable, Sendable {
    public let slotId: String
    public let title: String
    public let symbolName: String
    public let tint: UIColor
    public let isSelected: Bool

    public init(slotId: String, title: String, symbolName: String, tint: UIColor, isSelected: Bool = false) {
        self.slotId = slotId; self.title = title; self.symbolName = symbolName
        self.tint = tint; self.isSelected = isSelected
    }
}

/// Complete snapshot of favorite slots, 3 quick thicknesses, 5 quick colors, eraser, and undo.
public struct ArcMenuConfiguration: Equatable, Sendable {
    public static let maxFavoriteSlots = 6
    public static let quickThicknessCount = 3
    public static let quickColorCount = 5

    public let slots: [ArcMenuSlot]
    public let quickThicknesses: [CGFloat]
    public let selectedThicknessIndex: Int?
    public let quickColors: [UIColor]
    public let selectedColorIndex: Int?
    public let isEraserSelected: Bool
    public let canUndo: Bool

    public init(
        slots: [ArcMenuSlot], quickThicknesses: [CGFloat] = [1.5, 3.0, 6.0],
        selectedThicknessIndex: Int? = 1, quickColors: [UIColor],
        selectedColorIndex: Int? = 0, isEraserSelected: Bool = false, canUndo: Bool = true
    ) {
        self.slots = Array(slots.prefix(Self.maxFavoriteSlots))
        self.quickThicknesses = Array(quickThicknesses.prefix(Self.quickThicknessCount))
        self.selectedThicknessIndex = selectedThicknessIndex
        self.quickColors = Array(quickColors.prefix(Self.quickColorCount))
        self.selectedColorIndex = selectedColorIndex
        self.isEraserSelected = isEraserSelected
        self.canUndo = canUndo
    }
}

/// Pure radial geometry and safe-area clamping math for `ArcMenuView`.
public enum ArcMenuLayout: Sendable {
    public static let menuRadiusPt: CGFloat = 140.0
    public static let innerRingRadiusPt: CGFloat = 60.0
    public static let outerRingRadiusPt: CGFloat = 108.0
    public static let itemHitTargetPt: CGFloat = InkTheme.HIG.minimumTapTarget
    public static let edgePaddingPt: CGFloat = 8.0

    public static func clampedCenter(
        requested: CGPoint, containerBounds: CGRect, safeAreaInsets: UIEdgeInsets,
        menuRadius: CGFloat = menuRadiusPt, edgePadding: CGFloat = edgePaddingPt
    ) -> CGPoint {
        let safe = containerBounds.inset(by: safeAreaInsets).insetBy(dx: edgePadding, dy: edgePadding)
        let rx = requested.x.isFinite ? requested.x : safe.midX
        let ry = requested.y.isFinite ? requested.y : safe.midY
        let minX = safe.minX + menuRadius, maxX = safe.maxX - menuRadius
        let minY = safe.minY + menuRadius, maxY = safe.maxY - menuRadius
        return CGPoint(
            x: minX <= maxX ? min(max(rx, minX), maxX) : safe.midX,
            y: minY <= maxY ? min(max(ry, minY), maxY) : safe.midY
        )
    }

    public static func wheelFrame(centeredAt center: CGPoint, menuRadius: CGFloat = menuRadiusPt) -> CGRect {
        CGRect(x: center.x - menuRadius, y: center.y - menuRadius, width: menuRadius * 2, height: menuRadius * 2)
    }

    public static func innerRingCenters(count: Int, around center: CGPoint) -> [CGPoint] {
        guard count > 0 else { return [] }
        let step = (CGFloat.pi * 2) / CGFloat(count)
        return (0..<count).map { idx in
            let a = -CGFloat.pi / 2 + CGFloat(idx) * step
            return CGPoint(x: center.x + cos(a) * innerRingRadiusPt, y: center.y + sin(a) * innerRingRadiusPt)
        }
    }

    public static func thicknessCenters(count: Int, around center: CGPoint) -> [CGPoint] {
        arcCenters(count: count, midAngle: -CGFloat.pi / 2, stepDegrees: 36, around: center)
    }

    public static func colorCenters(count: Int, around center: CGPoint) -> [CGPoint] {
        arcCenters(count: count, midAngle: CGFloat.pi / 2, stepDegrees: 36, around: center)
    }

    private static func arcCenters(count: Int, midAngle: CGFloat, stepDegrees: CGFloat, around center: CGPoint) -> [CGPoint] {
        guard count > 0 else { return [] }
        let step = stepDegrees * .pi / 180
        let first = midAngle - step * CGFloat(count - 1) * 0.5
        return (0..<count).map { idx in
            let a = first + CGFloat(idx) * step
            return CGPoint(x: center.x + cos(a) * outerRingRadiusPt, y: center.y + sin(a) * outerRingRadiusPt)
        }
    }
}

/// Apple Pencil Pro squeeze radial menu.
/// Leaves nothing in the view tree and steals zero touches when closed.
@MainActor
public final class ArcMenuView: UIView {
    public var onSelectSlot: ((String) -> Void)?
    public var onSelectThickness: ((Int, CGFloat) -> Void)?
    public var onSelectColor: ((Int, UIColor) -> Void)?
    public var onToggleEraser: (() -> Void)?
    public var onUndo: (() -> Void)?
    public var onDismiss: (() -> Void)?
    public var reduceMotionOverride: Bool?

    public private(set) var isPresented = false
    public private(set) var presentedCenter: CGPoint = .zero
    public var wheelFrame: CGRect { wheelView.frame }
    internal var interactiveControls: [UIButton] { controlButtons }

    private let wheelView = UIView()
    private let blurView = UIVisualEffectView(effect: UIBlurEffect(style: .systemUltraThinMaterial))
    private let ringSeparatorLayer = CAShapeLayer()
    private var controlButtons: [UIButton] = []
    private var currentConfig: ArcMenuConfiguration?
    private var presentationToken: UInt64 = 0
    private var prefersReducedMotion: Bool { reduceMotionOverride ?? InkTheme.isReduceMotionEnabled }

    public override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = .clear; isOpaque = false; isHidden = true
        isUserInteractionEnabled = false; accessibilityElementsHidden = true
        accessibilityIdentifier = "arcMenu.overlay"
        configureWheel()
        registerForTraitChanges([UITraitUserInterfaceStyle.self, UITraitPreferredContentSizeCategory.self]) {
            (menu: ArcMenuView, _) in
            menu.applyThemeColors()
            if menu.isPresented, let cfg = menu.currentConfig { menu.rebuildControls(with: cfg) }
        }
    }

    public required init?(coder: NSCoder) { return nil }

    public func present(
        at pointInContainer: CGPoint, in container: UIView,
        configuration: ArcMenuConfiguration, animated: Bool = true
    ) {
        presentationToken &+= 1
        currentConfig = configuration
        isPresented = true; isHidden = false; isUserInteractionEnabled = true; accessibilityElementsHidden = false
        frame = container.bounds
        autoresizingMask = [.flexibleWidth, .flexibleHeight]
        if superview !== container { removeFromSuperview(); container.addSubview(self) }
        else { container.bringSubviewToFront(self) }

        let center = ArcMenuLayout.clampedCenter(
            requested: pointInContainer, containerBounds: container.bounds, safeAreaInsets: container.safeAreaInsets
        )
        presentedCenter = center
        wheelView.transform = .identity
        wheelView.frame = ArcMenuLayout.wheelFrame(centeredAt: center)
        applyThemeColors()
        rebuildControls(with: configuration)

        if animated {
            wheelView.alpha = 0
            if !prefersReducedMotion { wheelView.transform = CGAffineTransform(scaleX: 0.86, y: 0.86) }
            UIView.animate(
                withDuration: prefersReducedMotion ? 0.15 : 0.22, delay: 0,
                usingSpringWithDamping: prefersReducedMotion ? 1.0 : 0.82,
                initialSpringVelocity: 0.4, options: [.allowUserInteraction, .beginFromCurrentState]
            ) { [weak self] in self?.wheelView.alpha = 1; self?.wheelView.transform = .identity }
        } else { wheelView.alpha = 1; wheelView.transform = .identity }
        UIAccessibility.post(notification: .layoutChanged, argument: wheelView)
    }

    public func toggle(at pointInContainer: CGPoint, in container: UIView, configuration: ArcMenuConfiguration, animated: Bool = true) {
        if isPresented { dismiss(animated: animated) }
        else { present(at: pointInContainer, in: container, configuration: configuration, animated: animated) }
    }

    public func dismiss(animated: Bool = true) {
        guard isPresented || superview != nil else { return }
        let token = presentationToken &+ 1
        presentationToken = token
        isPresented = false; isUserInteractionEnabled = false; accessibilityElementsHidden = true
        guard animated else { finishDismiss(token: token); return }
        UIView.animate(
            withDuration: prefersReducedMotion ? 0.12 : 0.16, delay: 0, options: [.curveEaseIn, .beginFromCurrentState],
            animations: { [weak self] in
                self?.wheelView.alpha = 0
                if self?.prefersReducedMotion == false { self?.wheelView.transform = CGAffineTransform(scaleX: 0.90, y: 0.90) }
            },
            completion: { [weak self] _ in self?.finishDismiss(token: token) }
        )
    }

    /// Dismisses when the tap falls outside the circular wheel.
    public func handleTap(at pointInOverlay: CGPoint, animated: Bool = true) {
        guard isPresented else { return }
        if hypot(pointInOverlay.x - wheelView.center.x, pointInOverlay.y - wheelView.center.y) > ArcMenuLayout.menuRadiusPt {
            dismiss(animated: animated)
        }
    }

    /// Turning the iPad or resizing the window must not leave the open menu off the screen.
    public override func layoutSubviews() {
        super.layoutSubviews()
        guard isPresented, let container = superview else { return }
        let center = ArcMenuLayout.clampedCenter(
            requested: presentedCenter, containerBounds: bounds, safeAreaInsets: container.safeAreaInsets
        )
        guard center != presentedCenter else { return }
        presentedCenter = center
        wheelView.center = center
    }

    public override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        guard isPresented, !isHidden, isUserInteractionEnabled else { return nil }
        return super.hitTest(point, with: event)
    }

    public override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        if let touch = touches.first { handleTap(at: touch.location(in: self), animated: true) }
    }

    // MARK: - Wheel Setup & Controls

    private func finishDismiss(token: UInt64) {
        guard presentationToken == token else { return }
        clearControls()
        isHidden = true; wheelView.transform = .identity; wheelView.alpha = 1
        removeFromSuperview()
        UIAccessibility.post(notification: .layoutChanged, argument: nil)
        onDismiss?()
    }

    private func configureWheel() {
        let d = ArcMenuLayout.menuRadiusPt * 2
        wheelView.frame = CGRect(x: 0, y: 0, width: d, height: d)
        wheelView.layer.cornerRadius = ArcMenuLayout.menuRadiusPt
        wheelView.layer.borderWidth = 0.75
        wheelView.layer.shadowColor = UIColor.black.cgColor
        wheelView.layer.shadowOpacity = 0.16; wheelView.layer.shadowRadius = 16
        wheelView.layer.shadowOffset = CGSize(width: 0, height: 6)
        wheelView.accessibilityViewIsModal = true
        wheelView.accessibilityIdentifier = "arcMenu.wheel"

        blurView.frame = wheelView.bounds
        blurView.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        blurView.layer.cornerRadius = ArcMenuLayout.menuRadiusPt
        blurView.clipsToBounds = true; blurView.isUserInteractionEnabled = false
        wheelView.addSubview(blurView)

        let sep: CGFloat = 84.0
        ringSeparatorLayer.path = CGPath(
            ellipseIn: CGRect(x: wheelView.bounds.midX - sep, y: wheelView.bounds.midY - sep, width: sep * 2, height: sep * 2),
            transform: nil
        )
        ringSeparatorLayer.fillColor = nil; ringSeparatorLayer.lineWidth = 0.75
        wheelView.layer.addSublayer(ringSeparatorLayer)
        addSubview(wheelView)
    }

    private func applyThemeColors() {
        wheelView.backgroundColor = InkTheme.glassPanelTintToken.resolvedUIColor(for: traitCollection)
        wheelView.layer.borderColor = InkTheme.glassBorderHighlightToken.resolvedUIColor(for: traitCollection).cgColor
        ringSeparatorLayer.strokeColor = InkTheme.dividerSubtleToken.resolvedUIColor(for: traitCollection).cgColor
    }

    private func clearControls() {
        controlButtons.forEach { $0.removeFromSuperview() }
        controlButtons.removeAll(keepingCapacity: true)
    }

    private func rebuildControls(with config: ArcMenuConfiguration) {
        clearControls()
        let hub = CGPoint(x: wheelView.bounds.midX, y: wheelView.bounds.midY)
        let accent = InkTheme.defaultAccent.override.primary.resolvedUIColor(for: traitCollection)
        let elevated = InkTheme.surfaceElevatedToken.resolvedUIColor(for: traitCollection)
        let divider = InkTheme.dividerStrongToken.resolvedUIColor(for: traitCollection)
        let primaryText = InkTheme.textPrimaryToken.resolvedUIColor(for: traitCollection)
        let secondaryText = InkTheme.textSecondaryToken.resolvedUIColor(for: traitCollection)

        addIconButton(center: hub, diameter: 34, symbol: "xmark", pointSize: 13, tint: secondaryText, fill: elevated,
                      border: divider, selected: false, label: "Close Radial Menu", id: "arcMenu.close") { [weak self] in
            self?.dismiss(animated: true)
        }

        let innerCenters = ArcMenuLayout.innerRingCenters(count: config.slots.count + 2, around: hub)
        for (idx, slot) in config.slots.enumerated() {
            addIconButton(
                center: innerCenters[idx], diameter: 38, symbol: slot.symbolName, pointSize: 16, tint: slot.tint,
                fill: slot.isSelected ? accent.withAlphaComponent(0.18) : elevated,
                border: slot.isSelected ? accent : divider, selected: slot.isSelected,
                label: slot.title, id: "arcMenu.slot.\(slot.slotId)"
            ) { [weak self] in self?.choose { self?.onSelectSlot?(slot.slotId) } }
        }

        addIconButton(
            center: innerCenters[config.slots.count], diameter: 38, symbol: "eraser.fill", pointSize: 16,
            tint: config.isEraserSelected ? accent : primaryText,
            fill: config.isEraserSelected ? accent.withAlphaComponent(0.18) : elevated,
            border: config.isEraserSelected ? accent : divider, selected: config.isEraserSelected,
            label: "Eraser", id: "arcMenu.eraser"
        ) { [weak self] in self?.choose { self?.onToggleEraser?() } }

        let undoTint = config.canUndo ? primaryText : InkTheme.textTertiaryToken.resolvedUIColor(for: traitCollection)
        let undoBtn = addIconButton(
            center: innerCenters[config.slots.count + 1], diameter: 38, symbol: "arrow.uturn.backward", pointSize: 15,
            tint: undoTint, fill: elevated, border: divider, selected: false, label: "Undo", id: "arcMenu.undo"
        ) { [weak self] in self?.choose { self?.onUndo?() } }
        undoBtn.isEnabled = config.canUndo

        let dotSizes: [CGFloat] = [5, 8, 12]
        let thickCenters = ArcMenuLayout.thicknessCenters(count: config.quickThicknesses.count, around: hub)
        for (idx, widthPt) in config.quickThicknesses.enumerated() {
            let selected = config.selectedThicknessIndex == idx
            let btn = makeThicknessButton(
                center: thickCenters[idx], widthPt: widthPt, dotDiameter: idx < dotSizes.count ? dotSizes[idx] : 10,
                selected: selected, accent: accent, elevated: elevated, divider: divider, primaryText: primaryText
            )
            btn.accessibilityLabel = "Thickness \(formatPt(widthPt)) points"
            btn.accessibilityIdentifier = "arcMenu.thickness.\(idx)"
            if selected { btn.accessibilityTraits.insert(.selected) }
            btn.addAction(UIAction { [weak self] _ in self?.choose { self?.onSelectThickness?(idx, widthPt) } }, for: .touchUpInside)
            addControl(btn)
        }

        let colorCenters = ArcMenuLayout.colorCenters(count: config.quickColors.count, around: hub)
        for (idx, color) in config.quickColors.enumerated() {
            let selected = config.selectedColorIndex == idx
            let btn = makeRoundButton(center: colorCenters[idx], diameter: 26, fill: color, border: divider, selected: false)
            if selected {
                let ring = UIView(frame: CGRect(x: 5, y: 5, width: 34, height: 34))
                ring.isUserInteractionEnabled = false; ring.layer.cornerRadius = 17
                ring.layer.borderColor = accent.cgColor; ring.layer.borderWidth = 2.0
                btn.addSubview(ring)
            }
            btn.accessibilityLabel = "Color \(idx + 1)"
            btn.accessibilityIdentifier = "arcMenu.color.\(idx)"
            if selected { btn.accessibilityTraits.insert(.selected) }
            btn.addAction(UIAction { [weak self] _ in self?.choose { self?.onSelectColor?(idx, color) } }, for: .touchUpInside)
            addControl(btn)
        }
    }

    @discardableResult
    private func addIconButton(
        center: CGPoint, diameter: CGFloat, symbol: String, pointSize: CGFloat, tint: UIColor,
        fill: UIColor, border: UIColor, selected: Bool, label: String, id: String, action: @escaping @MainActor () -> Void
    ) -> UIButton {
        let btn = makeRoundButton(center: center, diameter: diameter, fill: fill, border: border, selected: selected)
        let icon = UIImageView(image: UIImage(systemName: symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: pointSize, weight: .semibold)))
        icon.tintColor = tint; icon.contentMode = .scaleAspectFit; icon.isUserInteractionEnabled = false
        icon.frame = CGRect(x: 11, y: 11, width: btn.bounds.width - 22, height: btn.bounds.height - 22)
        btn.addSubview(icon)
        btn.accessibilityLabel = label; btn.accessibilityIdentifier = id
        if selected { btn.accessibilityTraits.insert(.selected) }
        btn.addAction(UIAction { _ in action() }, for: .touchUpInside)
        addControl(btn)
        return btn
    }

    private func addControl(_ button: UIButton) { wheelView.addSubview(button); controlButtons.append(button) }

    private func choose(_ action: () -> Void) {
        if #available(iOS 17.5, *) { UISelectionFeedbackGenerator(view: wheelView).selectionChanged() }
        action()
        dismiss(animated: true)
    }

    private func makeRoundButton(center: CGPoint, diameter: CGFloat, fill: UIColor, border: UIColor, selected: Bool) -> UIButton {
        let hit = ArcMenuLayout.itemHitTargetPt
        let button = UIButton(type: .custom)
        button.frame = CGRect(x: center.x - hit * 0.5, y: center.y - hit * 0.5, width: hit, height: hit)
        button.accessibilityTraits = .button
        let disc = UIView(frame: CGRect(x: (hit - diameter) * 0.5, y: (hit - diameter) * 0.5, width: diameter, height: diameter))
        disc.isUserInteractionEnabled = false; disc.backgroundColor = fill
        disc.layer.cornerRadius = diameter * 0.5; disc.layer.borderColor = border.cgColor
        disc.layer.borderWidth = selected ? 2.5 : 1.0
        button.addSubview(disc)
        return button
    }

    private func makeThicknessButton(
        center: CGPoint, widthPt: CGFloat, dotDiameter: CGFloat, selected: Bool,
        accent: UIColor, elevated: UIColor, divider: UIColor, primaryText: UIColor
    ) -> UIButton {
        let button = makeRoundButton(
            center: center, diameter: 36, fill: selected ? accent.withAlphaComponent(0.18) : elevated,
            border: selected ? accent : divider, selected: selected
        )
        let dot = UIView(frame: CGRect(x: (button.bounds.width - dotDiameter) * 0.5, y: 16 - dotDiameter * 0.5, width: dotDiameter, height: dotDiameter))
        dot.isUserInteractionEnabled = false; dot.backgroundColor = selected ? accent : primaryText
        dot.layer.cornerRadius = dotDiameter * 0.5
        button.addSubview(dot)

        let label = UILabel(frame: CGRect(x: 4, y: 24, width: button.bounds.width - 8, height: 13))
        label.isUserInteractionEnabled = false; label.textAlignment = .center
        label.font = UIFontMetrics(forTextStyle: .caption2).scaledFont(
            for: .monospacedDigitSystemFont(ofSize: 9, weight: .semibold),
            maximumPointSize: 12, compatibleWith: traitCollection
        )
        label.adjustsFontForContentSizeCategory = true
        label.textColor = selected ? accent : InkTheme.textSecondaryToken.resolvedUIColor(for: traitCollection)
        label.text = formatPt(widthPt)
        button.addSubview(label)
        return button
    }

    private func formatPt(_ value: CGFloat) -> String {
        value.truncatingRemainder(dividingBy: 1) == 0 ? "\(Int(value))" : String(format: "%.1f", value)
    }
}

private extension InkAdaptiveToken {
    func resolvedUIColor(for traits: UITraitCollection) -> UIColor {
        let lightColor = light, darkColor = dark
        return UIColor { $0.userInterfaceStyle == .dark ? darkColor.uiColor : lightColor.uiColor }.resolvedColor(with: traits)
    }
}
