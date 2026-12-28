import CoreGraphics
import Foundation
import InkCoreFFI
import UIKit

/// Physical measurement unit displayed by `PhysicalRulerView`.
public enum RulerUnit: String, CaseIterable, Codable, Sendable {
    case centimeters, inches

    public var shortTitle: String { self == .centimeters ? "cm" : "in" }
    public var accessibilityTitle: String { self == .centimeters ? "Centimeters" : "Inches" }
}

/// Which drawing edge of the ruler a pencil stroke snapped onto.
public enum RulerEdge: Equatable, Sendable {
    case top, bottom
}

/// Result of testing and projecting a point against `RulerGeometry`.
public struct RulerSnapResult: Equatable, Sendable {
    public let isSnapped: Bool
    public let point: CGPoint
    public let edge: RulerEdge?
    public let distanceToEdgePt: CGFloat
    /// `BrushConfigC.flags` bit 0 (`STRAIGHT_SNAP`) when snapped, otherwise `0`.
    public let brushFlags: UInt32
}

/// Pure, zero-allocation value geometry of a physical ruler in a view's coordinate space.
public struct RulerGeometry: Equatable, Sendable {
    public static let defaultSnapMarginPt: CGFloat = 12.0
    /// `BrushConfigC.flags` bit 0 (`STRAIGHT_SNAP`, `docs/CONTRACTS.md` §2.5).
    public static let straightSnapFlag: UInt32 = 1 << 0

    public var center: CGPoint
    public var angleRadians: CGFloat
    public var lengthPt: CGFloat
    public var thicknessPt: CGFloat
    public var snapMarginPt: CGFloat

    public init(
        center: CGPoint,
        angleRadians: CGFloat = 0,
        lengthPt: CGFloat = 560,
        thicknessPt: CGFloat = 72,
        snapMarginPt: CGFloat = RulerGeometry.defaultSnapMarginPt
    ) {
        self.center = center
        self.angleRadians = angleRadians
        self.lengthPt = max(lengthPt, 0)
        self.thicknessPt = max(thicknessPt, 0)
        self.snapMarginPt = max(snapMarginPt, 0)
    }

    public static func applyingStraightSnap(to brushFlags: UInt32, snapped: Bool) -> UInt32 {
        snapped ? (brushFlags | straightSnapFlag) : (brushFlags & ~straightSnapFlag)
    }

    /// Perpendicularly projects `point` onto the infinite line of `edge`. Zero heap allocations.
    public func project(_ point: CGPoint, onto edge: RulerEdge) -> CGPoint {
        let cosA = cos(angleRadians), sinA = sin(angleRadians)
        let dx = point.x - center.x, dy = point.y - center.y
        let along = dx * cosA + dy * sinA
        let edgeAcross = (edge == .top ? -0.5 : 0.5) * thicknessPt
        return CGPoint(
            x: center.x + along * cosA - edgeAcross * sinA,
            y: center.y + along * sinA + edgeAcross * cosA
        )
    }

    /// Snaps `point` perpendicularly onto the nearest ruler edge when within `snapMarginPt`
    /// (`<= 12 pt` by default). Zero heap allocations.
    public func snap(_ point: CGPoint, lockedEdge: RulerEdge? = nil) -> RulerSnapResult {
        let cosA = cos(angleRadians), sinA = sin(angleRadians)
        let dx = point.x - center.x, dy = point.y - center.y
        let along = dx * cosA + dy * sinA
        let across = -dx * sinA + dy * cosA
        let chosenEdge: RulerEdge = lockedEdge ?? (across <= 0 ? .top : .bottom)
        let edgeAcross = (chosenEdge == .top ? -0.5 : 0.5) * thicknessPt
        let distance = abs(across - edgeAcross)
        let inZone = distance <= snapMarginPt && (lockedEdge != nil || abs(along) <= lengthPt * 0.5 + snapMarginPt)

        guard inZone else {
            return RulerSnapResult(isSnapped: false, point: point, edge: nil, distanceToEdgePt: distance, brushFlags: 0)
        }
        return RulerSnapResult(
            isSnapped: true,
            point: CGPoint(x: center.x + along * cosA - edgeAcross * sinA, y: center.y + along * sinA + edgeAcross * cosA),
            edge: chosenEdge,
            distanceToEdgePt: distance,
            brushFlags: Self.straightSnapFlag
        )
    }

    /// Hot-path helper: projects a page-space `RawTouchSample` in place when within `snapMarginPt`.
    /// Zero heap allocations per sample.
    @discardableResult
    public func snapSample(
        _ sample: inout RawTouchSample,
        page: PagePlacement,
        lockedEdge: RulerEdge? = nil
    ) -> RulerEdge? {
        let viewPoint = CGPoint(
            x: page.origin.x + CGFloat(sample.x) * page.zoom,
            y: page.origin.y + CGFloat(sample.y) * page.zoom
        )
        let result = snap(viewPoint, lockedEdge: lockedEdge)
        guard result.isSnapped, let edge = result.edge else { return nil }
        sample.x = Float((result.point.x - page.origin.x) / page.zoom)
        sample.y = Float((result.point.y - page.origin.y) / page.zoom)
        return edge
    }
}

/// Keeps the chosen edge in page coordinates for the life of a stroke.
struct RulerStrokeSnap {
    private let geometry: RulerGeometry
    private let page: PagePlacement
    private let edge: RulerEdge
    private let start: CGPoint

    init?(geometry: RulerGeometry, page: PagePlacement, start: TouchReading) {
        var sample = start.sample(on: page)
        guard let edge = geometry.snapSample(&sample, page: page) else { return nil }
        var projection = geometry
        projection.snapMarginPt = .infinity
        self.geometry = projection
        self.page = page
        self.edge = edge
        self.start = start.location
    }

    func apply(to sample: inout RawTouchSample) {
        geometry.snapSample(&sample, page: page, lockedEdge: edge)
    }

    @MainActor
    func hasMoved(fromStart point: CGPoint) -> Bool {
        hypot(point.x - start.x, point.y - start.y) > CGFloat(InkStrokeMachine.stillRadius)
    }
}

/// Interactive 1:1 physical cm/inch ruler overlay.
/// Direct finger touches drag and two-finger rotate; pencil strokes near edges snap via `geometry(in:)`.
@MainActor
public final class PhysicalRulerView: UIView {
    public nonisolated static let defaultLengthPt: CGFloat = 560
    public nonisolated static let defaultThicknessPt: CGFloat = 72

    public let ppiLookup: DevicePpi.LookupResult
    public weak var palmRejection: PalmRejectionEngine?

    public var unit: RulerUnit = .centimeters {
        didSet {
            guard unit != oldValue else { return }
            updateControls(); setNeedsDisplay(); onUnitChanged?(unit)
        }
    }

    public var angleRadians: CGFloat = 0 {
        didSet {
            if !angleRadians.isFinite {
                angleRadians = 0
                return
            }
            transform = CGAffineTransform(rotationAngle: angleRadians)
            updateAngleLabel(); onGeometryChanged?(geometry)
        }
    }

    public var highlightedEdge: RulerEdge? {
        didSet { if highlightedEdge != oldValue { setNeedsDisplay() } }
    }

    public var screenScaleOverride: CGFloat? {
        didSet { setNeedsDisplay() }
    }

    public var onGeometryChanged: ((RulerGeometry) -> Void)?
    public var onUnitChanged: ((RulerUnit) -> Void)?

    public let panGestureRecognizer = UIPanGestureRecognizer()
    public let rotationGestureRecognizer = UIRotationGestureRecognizer()
    public let unitToggleButton = UIButton(type: .system)
    public let angleLabel = UILabel()
    public let estimatedBadgeLabel = UILabel()

    private var effectiveScreenScale: CGFloat {
        if let override = screenScaleOverride, override.isFinite, override > 0 { return override }
        return traitCollection.displayScale > 0 ? traitCollection.displayScale : 2.0
    }

    public var geometry: RulerGeometry {
        RulerGeometry(
            center: superview != nil ? center : CGPoint(x: bounds.midX, y: bounds.midY),
            angleRadians: angleRadians,
            lengthPt: bounds.width,
            thicknessPt: bounds.height
        )
    }

    public init(
        lengthPt: CGFloat = PhysicalRulerView.defaultLengthPt,
        thicknessPt: CGFloat = PhysicalRulerView.defaultThicknessPt,
        ppiLookup: DevicePpi.LookupResult = DevicePpi.current()
    ) {
        self.ppiLookup = ppiLookup
        super.init(frame: CGRect(x: 0, y: 0, width: max(lengthPt, 200), height: max(thicknessPt, InkTheme.HIG.minimumTapTarget)))
        isOpaque = false
        backgroundColor = .clear
        contentMode = .redraw
        isMultipleTouchEnabled = true
        accessibilityIdentifier = "ruler.view"
        configureControls()
        configureGestures()
        updateControls()
        updateAngleLabel()
        registerForTraitChanges(
            [UITraitPreferredContentSizeCategory.self, UITraitUserInterfaceStyle.self]
        ) { (ruler: PhysicalRulerView, _) in
            ruler.setNeedsLayout()
            ruler.setNeedsDisplay()
        }
    }

    public required init?(coder: NSCoder) { return nil }

    public override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        if let touches = event?.allTouches, touches.contains(where: {
            guard $0.type == .pencil, $0.phase == .began else { return false }
            let location = $0.location(in: self)
            return hypot(location.x - point.x, location.y - point.y) < 1
        }) { return nil }
        return super.hitTest(point, with: event)
    }

    public func geometry(in targetView: UIView) -> RulerGeometry {
        let c = convert(CGPoint(x: bounds.midX, y: bounds.midY), to: targetView)
        let u = convert(CGPoint(x: bounds.midX + 100, y: bounds.midY), to: targetView)
        let scale = hypot(u.x - c.x, u.y - c.y) / 100
        let safeScale = scale.isFinite && scale > 0 ? scale : 1
        return RulerGeometry(
            center: c,
            angleRadians: atan2(u.y - c.y, u.x - c.x),
            lengthPt: bounds.width * safeScale,
            thicknessPt: bounds.height * safeScale
        )
    }

    public func snapPoint(_ pointInSuperview: CGPoint, lockedEdge: RulerEdge? = nil) -> RulerSnapResult {
        geometry.snap(pointInSuperview, lockedEdge: lockedEdge)
    }

    public func applyTranslationDelta(_ delta: CGPoint) {
        center = CGPoint(x: center.x + delta.x, y: center.y + delta.y)
        onGeometryChanged?(geometry)
    }

    public func applyRotationDelta(_ deltaRadians: CGFloat) { angleRadians += deltaRadians }
    public func toggleUnit() { unit = (unit == .centimeters) ? .inches : .centimeters }

    // MARK: - Layout & Drawing

    public override func layoutSubviews() {
        super.layoutSubviews()
        let minTarget = InkTheme.HIG.minimumTapTarget
        let unitSize = CGSize(
            width: max(minTarget, unitToggleButton.intrinsicContentSize.width + 16),
            height: max(minTarget, min(bounds.height, minTarget))
        )
        let angleSize = angleLabel.intrinsicContentSize
        let badgeSize = ppiLookup.isEstimated ? estimatedBadgeLabel.intrinsicContentSize : .zero
        let badgeGap: CGFloat = ppiLookup.isEstimated ? 8 : 0
        let totalW = unitSize.width + 10 + angleSize.width + badgeGap + badgeSize.width
        var x = bounds.midX - totalW * 0.5

        unitToggleButton.frame = CGRect(x: x, y: bounds.midY - unitSize.height * 0.5, width: unitSize.width, height: unitSize.height)
        x += unitSize.width + 10
        angleLabel.frame = CGRect(x: x, y: bounds.midY - angleSize.height * 0.5, width: angleSize.width, height: angleSize.height)
        x += angleSize.width + badgeGap
        estimatedBadgeLabel.isHidden = !ppiLookup.isEstimated
        if ppiLookup.isEstimated {
            estimatedBadgeLabel.frame = CGRect(x: x, y: bounds.midY - badgeSize.height * 0.5, width: badgeSize.width, height: badgeSize.height)
        }
    }

    public override func draw(_ rect: CGRect) {
        guard let ctx = UIGraphicsGetCurrentContext() else { return }
        let radius = InkTheme.Radius.selectionFrame
        let body = UIBezierPath(roundedRect: bounds.insetBy(dx: 0.5, dy: 0.5), cornerRadius: radius)
        InkTheme.glassPanelTintToken.resolvedUIColor(for: traitCollection).setFill()
        body.fill()
        InkTheme.dividerStrongToken.resolvedUIColor(for: traitCollection).setStroke()
        body.lineWidth = 1.0
        body.stroke()

        ctx.saveGState()
        InkTheme.glassBorderHighlightToken.resolvedUIColor(for: traitCollection).setStroke()
        ctx.setLineWidth(1.0)
        ctx.move(to: CGPoint(x: radius, y: 1.5))
        ctx.addLine(to: CGPoint(x: bounds.width - radius, y: 1.5))
        ctx.strokePath()
        if let edge = highlightedEdge {
            InkTheme.defaultAccent.override.primary.resolvedUIColor(for: traitCollection).setStroke()
            ctx.setLineWidth(2.0)
            let y: CGFloat = (edge == .top) ? 1.0 : bounds.height - 1.0
            ctx.move(to: CGPoint(x: radius, y: y))
            ctx.addLine(to: CGPoint(x: bounds.width - radius, y: y))
            ctx.strokePath()
        }
        ctx.restoreGState()
        drawTicks(in: ctx)
    }

    private func drawTicks(in ctx: CGContext) {
        let scale = effectiveScreenScale
        let (unitPt, subs): (CGFloat, Int) = unit == .centimeters
            ? (DevicePpi.pointsPerCentimeter(screenScale: scale, lookup: ppiLookup), 10)
            : (DevicePpi.pointsPerInch(screenScale: scale, lookup: ppiLookup), 16)
        guard unitPt > 1 else { return }

        let stepPt = unitPt / CGFloat(subs)
        let leftInset: CGFloat = 14
        let totalSteps = Int(floor((bounds.width - leftInset * 2) / stepPt))
        let majorColor = InkTheme.textPrimaryToken.resolvedUIColor(for: traitCollection)
        let minorColor = InkTheme.textSecondaryToken.resolvedUIColor(for: traitCollection)
        let labelFont = UIFontMetrics(forTextStyle: .caption2).scaledFont(
            for: .monospacedDigitSystemFont(ofSize: 10, weight: .medium),
            maximumPointSize: 13,
            compatibleWith: traitCollection
        )
        let attrs: [NSAttributedString.Key: Any] = [.font: labelFont, .foregroundColor: minorColor]
        var controls = unitToggleButton.frame.union(angleLabel.frame)
        if !estimatedBadgeLabel.isHidden { controls = controls.union(estimatedBadgeLabel.frame) }
        controls = controls.insetBy(dx: -6, dy: -4)

        ctx.saveGState()
        for step in 0...max(totalSteps, 0) {
            let x = leftInset + CGFloat(step) * stepPt
            let (len, width, isMajor) = tickStyle(step: step, subdivisions: subs)
            ctx.setLineWidth(width)
            ctx.setStrokeColor((isMajor ? majorColor : minorColor).cgColor)
            ctx.move(to: CGPoint(x: x, y: 0.5))
            ctx.addLine(to: CGPoint(x: x, y: 0.5 + len))
            ctx.move(to: CGPoint(x: x, y: bounds.height - 0.5))
            ctx.addLine(to: CGPoint(x: x, y: bounds.height - 0.5 - len))
            ctx.strokePath()

            if isMajor {
                let text = NSString(string: "\(step / subs)")
                let size = text.size(withAttributes: attrs)
                let rect = CGRect(x: x - size.width * 0.5, y: len + 2, width: size.width, height: size.height)
                if !rect.intersects(controls) { text.draw(in: rect, withAttributes: attrs) }
            }
        }
        ctx.restoreGState()
    }

    private func tickStyle(step: Int, subdivisions: Int) -> (CGFloat, CGFloat, Bool) {
        if step % subdivisions == 0 { return (15.0, 1.25, true) }
        if subdivisions == 10 { return step % 5 == 0 ? (10.5, 1.0, false) : (6.0, 0.75, false) }
        if step % 8 == 0 { return (12.0, 1.0, false) }
        if step % 4 == 0 { return (9.0, 0.9, false) }
        if step % 2 == 0 { return (7.0, 0.75, false) }
        return (5.0, 0.6, false)
    }

    // MARK: - Setup & Actions

    private func configureControls() {
        var config = UIButton.Configuration.tinted()
        config.cornerStyle = .capsule
        config.baseForegroundColor = InkTheme.defaultAccent.override.primary.resolvedUIColor
        config.baseBackgroundColor = InkTheme.defaultAccent.override.tintFill.resolvedUIColor
        config.contentInsets = NSDirectionalEdgeInsets(top: 6, leading: 10, bottom: 6, trailing: 10)
        unitToggleButton.configuration = config
        unitToggleButton.titleLabel?.adjustsFontForContentSizeCategory = true
        unitToggleButton.accessibilityLabel = "Ruler Unit"
        unitToggleButton.accessibilityHint = "Switches between centimeters and inches"
        unitToggleButton.accessibilityIdentifier = "ruler.unitToggle"
        unitToggleButton.addTarget(self, action: #selector(handleUnitToggleTap), for: .touchUpInside)
        addSubview(unitToggleButton)

        angleLabel.font = UIFontMetrics(forTextStyle: .caption1).scaledFont(
            for: .monospacedDigitSystemFont(ofSize: 12, weight: .semibold)
        )
        angleLabel.adjustsFontForContentSizeCategory = true
        angleLabel.textColor = InkTheme.textPrimaryToken.resolvedUIColor
        angleLabel.accessibilityIdentifier = "ruler.angleLabel"
        addSubview(angleLabel)

        estimatedBadgeLabel.font = UIFont.preferredFont(forTextStyle: .caption2)
        estimatedBadgeLabel.adjustsFontForContentSizeCategory = true
        estimatedBadgeLabel.textColor = InkTheme.statusWarningToken.resolvedUIColor
        estimatedBadgeLabel.text = "Est."
        estimatedBadgeLabel.accessibilityLabel = "Estimated ruler scale"
        estimatedBadgeLabel.accessibilityIdentifier = "ruler.estimatedBadge"
        addSubview(estimatedBadgeLabel)
    }

    private func configureGestures() {
        let directOnly = [NSNumber(value: UITouch.TouchType.direct.rawValue)]
        panGestureRecognizer.minimumNumberOfTouches = 1
        panGestureRecognizer.maximumNumberOfTouches = 2
        panGestureRecognizer.allowedTouchTypes = directOnly
        panGestureRecognizer.delegate = self
        panGestureRecognizer.addTarget(self, action: #selector(handlePan(_:)))
        addGestureRecognizer(panGestureRecognizer)

        rotationGestureRecognizer.allowedTouchTypes = directOnly
        rotationGestureRecognizer.delegate = self
        rotationGestureRecognizer.addTarget(self, action: #selector(handleRotation(_:)))
        addGestureRecognizer(rotationGestureRecognizer)
    }

    private func updateControls() {
        var config = unitToggleButton.configuration ?? .tinted()
        config.title = unit.shortTitle
        config.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { incoming in
            var out = incoming
            out.font = UIFont.preferredFont(forTextStyle: .footnote)
            return out
        }
        unitToggleButton.configuration = config
        unitToggleButton.accessibilityValue = unit.accessibilityTitle
        setNeedsLayout()
    }

    private func updateAngleLabel() {
        let safeAngle = angleRadians.isFinite ? angleRadians : 0
        var deg = Int((safeAngle * 180 / .pi).rounded()) % 360
        if deg > 180 { deg -= 360 }
        if deg <= -180 { deg += 360 }
        angleLabel.text = "\(deg)°"
        angleLabel.accessibilityValue = "\(deg) degrees"
        setNeedsLayout()
    }

    @objc private func handleUnitToggleTap() { toggleUnit() }

    @objc private func handlePan(_ recognizer: UIPanGestureRecognizer) {
        guard recognizer.state == .began || recognizer.state == .changed, let superview else { return }
        applyTranslationDelta(recognizer.translation(in: superview))
        recognizer.setTranslation(.zero, in: superview)
    }

    @objc private func handleRotation(_ recognizer: UIRotationGestureRecognizer) {
        guard recognizer.state == .began || recognizer.state == .changed else { return }
        applyRotationDelta(recognizer.rotation)
        recognizer.rotation = 0
    }
}

extension PhysicalRulerView: UIGestureRecognizerDelegate {
    public func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        guard touch.type == .direct else { return false }
        return !(palmRejection?.isPalmRadius(touch.majorRadius) ?? false)
    }

    public func gestureRecognizer(
        _ gestureRecognizer: UIGestureRecognizer,
        shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer
    ) -> Bool {
        (gestureRecognizer === panGestureRecognizer && other === rotationGestureRecognizer)
            || (gestureRecognizer === rotationGestureRecognizer && other === panGestureRecognizer)
    }
}

private extension InkAdaptiveToken {
    var resolvedUIColor: UIColor {
        let lightColor = light, darkColor = dark
        return UIColor { $0.userInterfaceStyle == .dark ? darkColor.uiColor : lightColor.uiColor }
    }

    func resolvedUIColor(for traits: UITraitCollection) -> UIColor {
        resolvedUIColor.resolvedColor(with: traits)
    }
}
