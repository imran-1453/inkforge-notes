import CoreGraphics
import Foundation
import UIKit

/// Visual style rendered by `HoverPreviewView` while Apple Pencil hovers above the display.
public enum HoverCursorStyle: Int, CaseIterable, Codable, Sendable {
    case toolTipOutline = 0, dropletIcon = 1, laserDot = 2, rainbowRing = 3, stampPreview = 4
}

/// Pure, hardware-independent nib geometry computed for a hover event.
public struct HoverNibGeometry: Equatable, Sendable {
    public static let minimumDiameterPt: CGFloat = 4.0
    public static let maximumDiameterPt: CGFloat = 480.0
    public static let minimumOpacity: CGFloat = 0.35
    public static let maxShadowOffsetPt: CGFloat = 8.0

    public let majorAxisPt: CGFloat
    public let minorAxisPt: CGFloat
    public let rotationRad: CGFloat
    public let opacity: CGFloat
    public let shadowOffset: CGSize

    public static func compute(
        brushWidthPt: CGFloat, zoomScale: CGFloat, zOffset: CGFloat,
        altitudeRad: CGFloat, azimuthRad: CGFloat, nibAngleRad: CGFloat = 0,
        rollAngleRad: CGFloat? = nil, followBarrelRoll: Bool = true,
        nibAspectRatio: CGFloat = 1.0, tiltWidening: CGFloat = 0.0
    ) -> HoverNibGeometry {
        let safeWidth = brushWidthPt.isFinite && brushWidthPt > 0 ? brushWidthPt : minimumDiameterPt
        let safeZoom = zoomScale.isFinite && zoomScale > 0 ? zoomScale : 1.0
        let base = min(max(safeWidth * safeZoom, minimumDiameterPt), maximumDiameterPt)
        let clampedZ = zOffset.isFinite ? min(max(zOffset, 0), 1) : 0
        // Hardware without altitude sensing returns 0; treat <= 0.01 rad as vertical (pi/2).
        let effAlt: CGFloat = (altitudeRad.isFinite && altitudeRad > 0.01) ? min(altitudeRad, .pi / 2) : (.pi / 2)
        let az = azimuthRad.isFinite ? azimuthRad : 0
        let nib = nibAngleRad.isFinite ? nibAngleRad : 0
        let rawRoll = followBarrelRoll ? (rollAngleRad ?? 0) : 0
        let safeRoll = rawRoll.isFinite ? rawRoll : 0
        let aspect = nibAspectRatio.isFinite ? min(max(nibAspectRatio, 0.15), 1.0) : 1.0
        let tilt = tiltWidening.isFinite ? min(max(tiltWidening, 0), 1.5) : 0

        let major = min(max(base * (1.0 + (1.0 - sin(effAlt)) * tilt), minimumDiameterPt), maximumDiameterPt)
        let minor = max(2.0, min(major, base * aspect))
        let angle = aspect < 0.999 ? (nib + safeRoll) : (tilt > 0.001 && effAlt < (.pi / 2 - 0.01) ? az : safeRoll)
        let shadowDist = clampedZ * maxShadowOffsetPt
        return HoverNibGeometry(
            majorAxisPt: major, minorAxisPt: minor, rotationRad: normalizeAngle(angle),
            opacity: max(minimumOpacity, 1.0 - 0.55 * clampedZ),
            shadowOffset: CGSize(width: cos(az) * shadowDist, height: sin(az) * shadowDist)
        )
    }

    private static func normalizeAngle(_ radians: CGFloat) -> CGFloat {
        guard radians.isFinite else { return 0 }
        let twoPi = CGFloat.pi * 2
        var wrapped = radians.truncatingRemainder(dividingBy: twoPi)
        if wrapped > .pi { wrapped -= twoPi }
        if wrapped <= -.pi { wrapped += twoPi }
        return wrapped
    }
}

/// Low-overhead hover cursor rendering the real brush nib, tilt, and barrel roll angle.
/// Reuses pre-allocated layers and cached paths so steady hover motion performs zero path allocations.
@MainActor
public final class HoverPreviewView: UIView {
    private struct PathCacheKey: Equatable {
        let style: HoverCursorStyle, majorQuarterPt: Int, minorQuarterPt: Int, colorKey: Int, hasStamp: Bool
    }

    public var cursorStyle: HoverCursorStyle = .toolTipOutline
    public var nibAngleRad: CGFloat = 0
    public var followBarrelRoll = true
    public var nibAspectRatio: CGFloat = 1.0
    public var tiltWidening: CGFloat = 0.0
    public private(set) var currentGeometry: HoverNibGeometry?
    internal private(set) var pathRebuildCount = 0

    private let cursorRootLayer = CALayer()
    private let contrastLayer = CAShapeLayer()
    private let fillLayer = CAShapeLayer()
    private let outlineLayer = CAShapeLayer()
    private let rainbowLayer = CAGradientLayer()
    private let rainbowMaskLayer = CAShapeLayer()
    private let stampLayer = CALayer()
    private var lastCacheKey: PathCacheKey?

    public override init(frame: CGRect) {
        super.init(frame: frame)
        isOpaque = false; backgroundColor = .clear; isUserInteractionEnabled = false
        isAccessibilityElement = false; accessibilityElementsHidden = true; isHidden = true
        configureLayers()
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (view: HoverPreviewView, _) in
            view.lastCacheKey = nil
        }
    }

    public required init?(coder: NSCoder) { return nil }

    public func updateHover(
        state: PencilHoverState, brushWidthPt: CGFloat, zoomScale: CGFloat,
        brushColor: UIColor, stampImage: UIImage? = nil
    ) {
        updateHover(
            location: state.location, zOffset: state.zOffset, altitudeRad: state.altitudeAngle,
            azimuthRad: state.azimuthAngle, rollAngleRad: state.rollAngle ?? 0,
            brushWidthPt: brushWidthPt, zoomScale: zoomScale, brushColor: brushColor, stampImage: stampImage
        )
    }

    public func updateHover(
        location: CGPoint, zOffset: CGFloat, altitudeRad: CGFloat, azimuthRad: CGFloat,
        rollAngleRad: CGFloat, brushWidthPt: CGFloat, zoomScale: CGFloat,
        brushColor: UIColor, stampImage: UIImage? = nil
    ) {
        guard location.x.isFinite, location.y.isFinite else { return }
        let geometry = HoverNibGeometry.compute(
            brushWidthPt: brushWidthPt, zoomScale: zoomScale, zOffset: zOffset,
            altitudeRad: altitudeRad, azimuthRad: azimuthRad, nibAngleRad: nibAngleRad,
            rollAngleRad: rollAngleRad, followBarrelRoll: followBarrelRoll,
            nibAspectRatio: nibAspectRatio, tiltWidening: tiltWidening
        )
        currentGeometry = geometry

        let resolved = brushColor.resolvedColor(with: traitCollection)
        let key = PathCacheKey(
            style: cursorStyle,
            majorQuarterPt: Int((geometry.majorAxisPt * 4).rounded()),
            minorQuarterPt: Int((geometry.minorAxisPt * 4).rounded()),
            colorKey: quantizedColorKey(resolved),
            hasStamp: stampImage != nil
        )

        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }

        if isHidden { isHidden = false }
        if key != lastCacheKey {
            rebuildVisuals(for: geometry, color: resolved, stampImage: stampImage)
            lastCacheKey = key
            pathRebuildCount += 1
        }
        cursorRootLayer.position = location
        cursorRootLayer.transform = CATransform3DMakeRotation(geometry.rotationRad, 0, 0, 1)
        cursorRootLayer.opacity = Float(geometry.opacity)
        cursorRootLayer.shadowOffset = geometry.shadowOffset
    }

    public func hide() {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        isHidden = true
        CATransaction.commit()
    }

    private func configureLayers() {
        cursorRootLayer.shadowColor = UIColor.black.cgColor
        cursorRootLayer.shadowOpacity = 0.22; cursorRootLayer.shadowRadius = 4
        contrastLayer.fillColor = nil; contrastLayer.lineWidth = 2.5
        fillLayer.strokeColor = nil
        outlineLayer.fillColor = nil; outlineLayer.lineWidth = 1.5

        rainbowLayer.type = .conic
        rainbowLayer.startPoint = CGPoint(x: 0.5, y: 0.5)
        rainbowLayer.endPoint = CGPoint(x: 1.0, y: 0.5)
        rainbowLayer.colors = [
            UIColor.systemRed, .systemOrange, .systemYellow, .systemGreen, .systemBlue, .systemPurple, .systemRed,
        ].map(\.cgColor)
        rainbowMaskLayer.fillColor = nil; rainbowMaskLayer.strokeColor = UIColor.white.cgColor
        rainbowMaskLayer.lineWidth = 2.5
        rainbowLayer.mask = rainbowMaskLayer
        stampLayer.contentsGravity = .resizeAspect

        [fillLayer, contrastLayer, outlineLayer, rainbowLayer, stampLayer].forEach(cursorRootLayer.addSublayer)
        layer.addSublayer(cursorRootLayer)
    }

    private func rebuildVisuals(for geometry: HoverNibGeometry, color: UIColor, stampImage: UIImage?) {
        let w = geometry.majorAxisPt, h = geometry.minorAxisPt
        let nibRect = CGRect(x: -w * 0.5, y: -h * 0.5, width: w, height: h)
        let contrast = contrastStrokeColor(for: color)
        [contrastLayer, fillLayer, outlineLayer, rainbowLayer, stampLayer].forEach { $0.isHidden = true }
        outlineLayer.fillColor = nil

        switch cursorStyle {
        case .toolTipOutline:
            applyVector(path: CGPath(ellipseIn: nibRect, transform: nil), fill: color.withAlphaComponent(0.16), stroke: color, contrast: contrast)
        case .dropletIcon:
            applyVector(path: makeDropletPath(size: max(w, 16)), fill: color.withAlphaComponent(0.30), stroke: color, contrast: contrast)
        case .laserDot:
            let outer = max(w, 10), core = max(outer * 0.45, 4)
            let red = InkTheme.statusDestructiveToken.resolvedUIColor(for: traitCollection)
            fillLayer.path = CGPath(ellipseIn: CGRect(x: -outer * 0.5, y: -outer * 0.5, width: outer, height: outer), transform: nil)
            fillLayer.fillColor = red.withAlphaComponent(0.35).cgColor; fillLayer.isHidden = false
            outlineLayer.path = CGPath(ellipseIn: CGRect(x: -core * 0.5, y: -core * 0.5, width: core, height: core), transform: nil)
            outlineLayer.fillColor = UIColor.white.cgColor; outlineLayer.strokeColor = red.cgColor; outlineLayer.isHidden = false
        case .rainbowRing:
            let pad: CGFloat = 4
            rainbowLayer.bounds = CGRect(x: 0, y: 0, width: w + pad * 2, height: h + pad * 2)
            rainbowLayer.position = .zero
            rainbowMaskLayer.path = CGPath(ellipseIn: CGRect(x: pad, y: pad, width: w, height: h), transform: nil)
            rainbowLayer.isHidden = false
        case .stampPreview:
            if let cg = stampImage?.cgImage {
                let side = max(w, 12)
                stampLayer.contents = cg; stampLayer.bounds = CGRect(x: 0, y: 0, width: side, height: side)
                stampLayer.position = .zero; stampLayer.isHidden = false
            } else {
                outlineLayer.path = CGPath(ellipseIn: nibRect, transform: nil)
                outlineLayer.strokeColor = color.cgColor; outlineLayer.isHidden = false
            }
        }
    }

    private func applyVector(path: CGPath, fill: UIColor, stroke: UIColor, contrast: UIColor) {
        contrastLayer.path = path; contrastLayer.strokeColor = contrast.cgColor; contrastLayer.isHidden = false
        fillLayer.path = path; fillLayer.fillColor = fill.cgColor; fillLayer.isHidden = false
        outlineLayer.path = path; outlineLayer.strokeColor = stroke.cgColor; outlineLayer.isHidden = false
    }

    private func makeDropletPath(size: CGFloat) -> CGPath {
        let r = size * 0.36, path = CGMutablePath()
        path.move(to: CGPoint(x: 0, y: -size * 0.5))
        path.addCurve(to: CGPoint(x: r, y: r * 0.35), control1: CGPoint(x: r * 0.75, y: -size * 0.15), control2: CGPoint(x: r, y: 0))
        path.addArc(center: CGPoint(x: 0, y: r * 0.35), radius: r, startAngle: 0, endAngle: .pi, clockwise: false)
        path.addCurve(to: CGPoint(x: 0, y: -size * 0.5), control1: CGPoint(x: -r, y: 0), control2: CGPoint(x: -r * 0.75, y: -size * 0.15))
        path.closeSubpath()
        return path
    }

    private func contrastStrokeColor(for color: UIColor) -> UIColor {
        var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
        guard color.getRed(&r, green: &g, blue: &b, alpha: &a) else { return UIColor.white.withAlphaComponent(0.85) }
        return (0.2126 * r + 0.7152 * g + 0.0722 * b) > 0.65
            ? UIColor.black.withAlphaComponent(0.55) : UIColor.white.withAlphaComponent(0.85)
    }

    private func quantizedColorKey(_ color: UIColor) -> Int {
        var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
        guard color.getRed(&r, green: &g, blue: &b, alpha: &a) else { return 0 }
        let q: (CGFloat) -> Int = { Int((min(max($0, 0), 1) * 255).rounded()) }
        return (q(r) << 24) | (q(g) << 16) | (q(b) << 8) | q(a)
    }
}

private extension InkAdaptiveToken {
    func resolvedUIColor(for traits: UITraitCollection) -> UIColor {
        let lightColor = light, darkColor = dark
        return UIColor { $0.userInterfaceStyle == .dark ? darkColor.uiColor : lightColor.uiColor }.resolvedColor(with: traits)
    }
}
