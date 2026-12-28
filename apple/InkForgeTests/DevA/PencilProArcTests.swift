import CoreGraphics
import UIKit
import XCTest
@testable import InkForgeApp

@MainActor
final class PencilProArcTests: XCTestCase {
    func testContractStringsActionResolutionAndCoordinatorLifecycle() {
        XCTAssertEqual(PencilDoubleTapAction.allCases.map(\.rawValue), ["switchEraser", "switchLastTool", "showColorPalette", "none"])
        XCTAssertEqual(PencilSqueezeAction.allCases.map(\.rawValue), ["arcMenu", "switchEraser", "switchLastTool", "undo"])
        XCTAssertNil(PencilGestureResolver.resolveDoubleTap(configured: .switchEraser, systemPreferred: .ignore))
        XCTAssertNil(PencilGestureResolver.resolveSqueeze(configured: .arcMenu, systemPreferred: .ignore))
        XCTAssertNil(PencilGestureResolver.resolveDoubleTap(configured: .none, systemPreferred: .switchEraser))
        XCTAssertEqual(PencilGestureResolver.resolveDoubleTap(configured: .showColorPalette, systemPreferred: .switchEraser), .showColorPalette)
        XCTAssertEqual(PencilGestureResolver.resolveSqueeze(configured: .arcMenu, systemPreferred: .switchPrevious), .arcMenu)
        if #available(iOS 17.5, *) {
            XCTAssertEqual(PencilGestureResolver.resolveSqueeze(configured: .arcMenu, systemPreferred: .showContextualPalette), .arcMenu)
        }

        let host = UIView(frame: CGRect(x: 0, y: 0, width: 600, height: 400))
        let coordinator = PencilProCoordinator(
            doubleTapAction: .switchLastTool, squeezeAction: .arcMenu,
            preferredTapActionProvider: { .switchEraser }, preferredSqueezeActionProvider: { .switchPrevious }
        )
        coordinator.attach(to: host)
        XCTAssertTrue(host.interactions.contains { $0 === coordinator.pencilInteraction })
        XCTAssertTrue(host.gestureRecognizers?.contains { $0 === coordinator.hoverRecognizer } == true)

        var taps: [(PencilDoubleTapAction, CGPoint?)] = []
        var squeezes: [(PencilSqueezeAction, CGPoint?)] = []
        var rolls: [CGFloat] = []
        var hoverEnded = 0
        coordinator.onDoubleTap = { taps.append(($0, $1)) }
        coordinator.onSqueeze = { squeezes.append(($0, $1)) }
        coordinator.onRollAngleChanged = { rolls.append($0) }
        coordinator.onHoverEnded = { hoverEnded += 1 }

        XCTAssertEqual(coordinator.triggerSqueeze(), .arcMenu)
        XCTAssertEqual(squeezes.last?.1, CGPoint(x: 300, y: 200))

        coordinator.processHover(PencilHoverState(location: CGPoint(x: 120, y: 180), zOffset: 1.8, altitudeAngle: .nan, azimuthAngle: .infinity, rollAngle: 0.75))
        coordinator.processHover(PencilHoverState(location: CGPoint(x: 125, y: 185), zOffset: -0.2, altitudeAngle: 1.0, azimuthAngle: 0.5, rollAngle: 0.75))
        XCTAssertEqual(rolls.count, 1)
        XCTAssertEqual(rolls[0], 0.75, accuracy: 1e-4)
        XCTAssertEqual(coordinator.triggerDoubleTap(), .switchLastTool)
        XCTAssertEqual(taps.last?.1, CGPoint(x: 125, y: 185))

        coordinator.preferredTapActionProvider = { .ignore }
        coordinator.preferredSqueezeActionProvider = { .ignore }
        XCTAssertNil(coordinator.triggerDoubleTap())
        XCTAssertNil(coordinator.triggerSqueeze())
        XCTAssertEqual(taps.count, 1); XCTAssertEqual(squeezes.count, 1)

        coordinator.detach()
        XCTAssertEqual(hoverEnded, 1)
        XCTAssertTrue(host.interactions.isEmpty)
        XCTAssertFalse(host.gestureRecognizers?.contains { $0 === coordinator.hoverRecognizer } == true)
    }

    func testHoverNibGeometryAndZeroPathRebuilds() {
        let broad = HoverNibGeometry.compute(
            brushWidthPt: 20, zoomScale: 2.0, zOffset: 0.5, altitudeRad: .pi / 2,
            azimuthRad: 0, nibAngleRad: .pi / 6, rollAngleRad: .pi / 4, followBarrelRoll: true, nibAspectRatio: 0.35
        )
        XCTAssertEqual(broad.majorAxisPt, 40.0, accuracy: 1e-3)
        XCTAssertEqual(broad.minorAxisPt, 14.0, accuracy: 1e-3)
        XCTAssertEqual(broad.rotationRad, .pi / 6 + .pi / 4, accuracy: 1e-4)
        XCTAssertEqual(broad.opacity, 0.725, accuracy: 1e-3)
        XCTAssertEqual(broad.shadowOffset.width, 4.0, accuracy: 1e-3)

        let fixed = HoverNibGeometry.compute(
            brushWidthPt: 20, zoomScale: 1.0, zOffset: 0, altitudeRad: 0,
            azimuthRad: 0, nibAngleRad: .pi / 6, rollAngleRad: 1.2, followBarrelRoll: false, nibAspectRatio: 0.4
        )
        XCTAssertEqual(fixed.rotationRad, .pi / 6, accuracy: 1e-4)

        let fallback = HoverNibGeometry.compute(
            brushWidthPt: .nan, zoomScale: 0, zOffset: .nan, altitudeRad: 0, azimuthRad: .nan, rollAngleRad: .nan, tiltWidening: 0.65
        )
        XCTAssertEqual(fallback.majorAxisPt, HoverNibGeometry.minimumDiameterPt, accuracy: 1e-3)
        XCTAssertTrue(fallback.minorAxisPt.isFinite && fallback.rotationRad.isFinite)

        let preview = HoverPreviewView(frame: CGRect(x: 0, y: 0, width: 400, height: 400))
        preview.nibAspectRatio = 0.4
        XCTAssertTrue(preview.isHidden); XCTAssertFalse(preview.isUserInteractionEnabled)

        preview.updateHover(location: CGPoint(x: 100, y: 100), zOffset: 0.2, altitudeRad: 1.2, azimuthRad: 0.3, rollAngleRad: 0.1, brushWidthPt: 16, zoomScale: 1.5, brushColor: .systemBlue)
        XCTAssertEqual(preview.pathRebuildCount, 1)
        let sublayerCount = preview.layer.sublayers?.first?.sublayers?.count ?? 0

        for step in 1...50 {
            preview.updateHover(
                location: CGPoint(x: 100 + CGFloat(step), y: 100 + CGFloat(step) * 0.5),
                zOffset: CGFloat(step % 10) / 10.0, altitudeRad: 1.2, azimuthRad: CGFloat(step) * 0.05,
                rollAngleRad: CGFloat(step) * 0.08, brushWidthPt: 16, zoomScale: 1.5, brushColor: .systemBlue
            )
        }
        XCTAssertEqual(preview.pathRebuildCount, 1, "Steady hover moves must not rebuild paths")
        XCTAssertEqual(preview.layer.sublayers?.first?.sublayers?.count, sublayerCount)

        for style in HoverCursorStyle.allCases {
            preview.cursorStyle = style
            preview.updateHover(location: CGPoint(x: 160, y: 130), zOffset: 0.2, altitudeRad: 1.2, azimuthRad: 0.3, rollAngleRad: 0.1, brushWidthPt: 20, zoomScale: 1.0, brushColor: .systemBlue)
            XCTAssertFalse(preview.isHidden)
        }
        preview.hide()
        XCTAssertTrue(preview.isHidden)
    }

    func testArcMenuClampingHIGSelectionAndClosedState() {
        let bounds = CGRect(x: 0, y: 0, width: 820, height: 600)
        let insets = UIEdgeInsets(top: 32, left: 20, bottom: 28, right: 20)
        let safeRect = bounds.inset(by: insets)

        for pt in [CGPoint.zero, CGPoint(x: bounds.width, y: 0), CGPoint(x: 0, y: bounds.height), CGPoint(x: bounds.width, y: bounds.height), CGPoint(x: CGFloat(-40), y: CGFloat.nan)] {
            let center = ArcMenuLayout.clampedCenter(requested: pt, containerBounds: bounds, safeAreaInsets: insets)
            XCTAssertTrue(safeRect.contains(ArcMenuLayout.wheelFrame(centeredAt: center)))
        }

        let host = SafeAreaHostView(frame: bounds, customInsets: insets)
        let menu = ArcMenuView()
        menu.reduceMotionOverride = true
        XCTAssertFalse(menu.isPresented); XCTAssertNil(menu.superview)
        XCTAssertNil(menu.hitTest(CGPoint(x: 100, y: 100), with: nil))
        XCTAssertTrue(menu.accessibilityElementsHidden)

        let config = makeSampleConfig()
        menu.present(at: CGPoint(x: 5, y: 5), in: host, configuration: config, animated: false)
        XCTAssertTrue(safeRect.contains(menu.wheelFrame))

        let controls = menu.interactiveControls
        XCTAssertEqual(controls.count, 15)
        for (i, ctrl) in controls.enumerated() {
            XCTAssertGreaterThanOrEqual(ctrl.frame.width, InkTheme.HIG.minimumTapTarget)
            XCTAssertGreaterThanOrEqual(ctrl.frame.height, InkTheme.HIG.minimumTapTarget)
            XCTAssertFalse((ctrl.accessibilityLabel ?? "").isEmpty)
            for j in (i + 1)..<controls.count {
                XCTAssertFalse(ctrl.frame.intersects(controls[j].frame), "Controls \(i) & \(j) overlap")
            }
            for sub in ctrl.subviews where sub is UILabel {
                XCTAssertTrue((sub as? UILabel)?.adjustsFontForContentSizeCategory == true)
            }
        }

        menu.handleTap(at: menu.presentedCenter, animated: false)
        XCTAssertTrue(menu.isPresented)
        menu.handleTap(at: CGPoint(x: bounds.width - 5, y: bounds.height - 5), animated: false)
        XCTAssertFalse(menu.isPresented); XCTAssertNil(menu.superview)
        XCTAssertTrue(host.subviews.isEmpty); XCTAssertTrue(menu.accessibilityElementsHidden)

        var pickedSlot: String?, pickedThickness: (Int, CGFloat)?, pickedColor: Int?, eraserHits = 0, undoHits = 0
        menu.onSelectSlot = { pickedSlot = $0 }
        menu.onSelectThickness = { pickedThickness = ($0, $1) }
        menu.onSelectColor = { idx, _ in pickedColor = idx }
        menu.onToggleEraser = { eraserHits += 1 }
        menu.onUndo = { undoHits += 1 }

        for id in ["arcMenu.slot.slot-fountain", "arcMenu.thickness.2", "arcMenu.color.3", "arcMenu.eraser", "arcMenu.undo"] {
            menu.toggle(at: CGPoint(x: 400, y: 300), in: host, configuration: config, animated: false)
            menu.interactiveControls.first { $0.accessibilityIdentifier == id }?.sendActions(for: .touchUpInside)
            XCTAssertFalse(menu.isPresented)
            menu.dismiss(animated: false)
        }
        XCTAssertEqual(pickedSlot, "slot-fountain")
        XCTAssertEqual(pickedThickness?.0, 2); XCTAssertEqual(pickedThickness?.1 ?? 0, 6.0, accuracy: 1e-3)
        XCTAssertEqual(pickedColor, 3); XCTAssertEqual(eraserHits, 1); XCTAssertEqual(undoHits, 1)

        menu.toggle(at: CGPoint(x: 400, y: 300), in: host, configuration: config, animated: false)
        XCTAssertTrue(menu.isPresented)
        menu.toggle(at: CGPoint(x: 400, y: 300), in: host, configuration: config, animated: false)
        XCTAssertFalse(menu.isPresented); XCTAssertNil(menu.superview); XCTAssertTrue(host.subviews.isEmpty)

        // The iPad is turned while the menu is open near the right edge.
        menu.present(at: CGPoint(x: 790, y: 300), in: host, configuration: config, animated: false)
        host.frame = CGRect(x: 0, y: 0, width: 600, height: 820)
        host.layoutIfNeeded()
        menu.layoutIfNeeded()
        XCTAssertTrue(host.bounds.inset(by: insets).contains(menu.wheelFrame))
        menu.dismiss(animated: false)
    }

    func testArcMenuAndHoverVisualSnapshots() throws {
        for (name, style) in [("arc-hover-light", UIUserInterfaceStyle.light), ("arc-hover-dark", .dark)] {
            let img = renderScene(anchor: CGPoint(x: 340, y: 240), style: style, showHover: true)
            XCTAssertTrue(try hasVisibleContent(img))
            attach(img, name: name)
        }
        let corners: [(String, CGPoint)] = [
            ("arc-corner-top-left", .zero), ("arc-corner-top-right", CGPoint(x: 720, y: 0)),
            ("arc-corner-bottom-left", CGPoint(x: 0, y: 480)), ("arc-corner-bottom-right", CGPoint(x: 720, y: 480)),
        ]
        for (name, pt) in corners {
            let img = renderScene(anchor: pt, style: .light, showHover: false)
            XCTAssertTrue(try hasVisibleContent(img))
            attach(img, name: name)
        }

        let bounds = CGRect(x: 0, y: 0, width: 720, height: 480)
        let closedHost = SafeAreaHostView(frame: bounds, customInsets: UIEdgeInsets(top: 28, left: 24, bottom: 24, right: 24))
        closedHost.overrideUserInterfaceStyle = .light
        closedHost.backgroundColor = InkTheme.paperPureWhite.uiColor
        let menu = ArcMenuView()
        menu.present(at: CGPoint(x: 360, y: 240), in: closedHost, configuration: makeSampleConfig(), animated: false)
        menu.dismiss(animated: false)
        XCTAssertTrue(closedHost.subviews.isEmpty); XCTAssertTrue(menu.accessibilityElementsHidden)
        attach(snapshot(closedHost), name: "arc-closed-clean")
    }

    private func renderScene(anchor: CGPoint, style: UIUserInterfaceStyle, showHover: Bool) -> UIImage {
        let bounds = CGRect(x: 0, y: 0, width: 720, height: 480)
        let insets = UIEdgeInsets(top: 28, left: 24, bottom: 24, right: 24)
        let host = SafeAreaHostView(frame: bounds, customInsets: insets)
        host.overrideUserInterfaceStyle = style
        host.backgroundColor = style == .dark ? InkTheme.paperSmartDark.uiColor : InkTheme.paperPureWhite.uiColor
        host.addSubview(SafeAreaGuideOverlay(frame: bounds, safeRect: bounds.inset(by: insets), requestedPoint: anchor))

        if showHover {
            let hover = HoverPreviewView(frame: bounds)
            hover.nibAspectRatio = 0.38; hover.nibAngleRad = .pi / 6
            host.addSubview(hover)
            let accent = style == .dark ? InkTheme.defaultAccent.override.primary.dark.uiColor : InkTheme.defaultAccent.override.primary.light.uiColor
            hover.updateHover(
                location: CGPoint(x: 575, y: 170), zOffset: 0.25, altitudeRad: 1.0, azimuthRad: 0.6,
                rollAngleRad: 0.35, brushWidthPt: 26, zoomScale: 1.5, brushColor: accent
            )
        }
        let menu = ArcMenuView()
        menu.present(at: anchor, in: host, configuration: makeSampleConfig(), animated: false)
        host.layoutIfNeeded()
        return snapshot(host)
    }

    private func makeSampleConfig() -> ArcMenuConfiguration {
        ArcMenuConfiguration(
            slots: [
                ArcMenuSlot(slotId: "slot-fountain", title: "Fountain Pen", symbolName: "pencil.tip", tint: .systemBlue, isSelected: true),
                ArcMenuSlot(slotId: "slot-ballpoint", title: "Ballpoint Pen", symbolName: "pencil", tint: .label),
                ArcMenuSlot(slotId: "slot-pencil", title: "Graphite Pencil", symbolName: "pencil.and.outline", tint: .systemGray),
                ArcMenuSlot(slotId: "slot-highlighter", title: "Highlighter", symbolName: "highlighter", tint: .systemYellow),
            ],
            quickThicknesses: [1.5, 3.0, 6.0], selectedThicknessIndex: 1,
            quickColors: [.black, .systemBlue, .systemRed, .systemGreen, .systemOrange], selectedColorIndex: 1,
            isEraserSelected: false, canUndo: true
        )
    }

    private func snapshot(_ view: UIView) -> UIImage {
        UIGraphicsImageRenderer(bounds: view.bounds).image { ctx in
            if !view.drawHierarchy(in: view.bounds, afterScreenUpdates: true) { view.layer.render(in: ctx.cgContext) }
        }
    }

    private func hasVisibleContent(_ image: UIImage) throws -> Bool {
        let cg = try XCTUnwrap(image.cgImage)
        var bytes = [UInt8](repeating: 0, count: cg.width * cg.height * 4)
        guard let ctx = CGContext(
            data: &bytes, width: cg.width, height: cg.height, bitsPerComponent: 8,
            bytesPerRow: cg.width * 4, space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ) else { return false }
        ctx.draw(cg, in: CGRect(x: 0, y: 0, width: cg.width, height: cg.height))
        let r0 = bytes[0], g0 = bytes[1], b0 = bytes[2]
        for i in stride(from: 4, to: bytes.count, by: 64) where bytes[i] != r0 || bytes[i + 1] != g0 || bytes[i + 2] != b0 {
            return true
        }
        return false
    }

    private func attach(_ image: UIImage, name: String) {
        let attachment = XCTAttachment(image: image)
        attachment.name = name; attachment.lifetime = .keepAlways
        XCTContext.runActivity(named: name) { $0.add(attachment) }
    }
}

@MainActor
private final class SafeAreaHostView: UIView {
    private let customInsets: UIEdgeInsets
    init(frame: CGRect, customInsets: UIEdgeInsets) { self.customInsets = customInsets; super.init(frame: frame) }
    required init?(coder: NSCoder) { return nil }
    override var safeAreaInsets: UIEdgeInsets { customInsets }
}

@MainActor
private final class SafeAreaGuideOverlay: UIView {
    private let safeRect: CGRect, requestedPoint: CGPoint
    init(frame: CGRect, safeRect: CGRect, requestedPoint: CGPoint) {
        self.safeRect = safeRect; self.requestedPoint = requestedPoint; super.init(frame: frame)
        isOpaque = false; backgroundColor = .clear; isUserInteractionEnabled = false
    }
    required init?(coder: NSCoder) { return nil }
    override func draw(_ rect: CGRect) {
        let border = UIBezierPath(rect: safeRect)
        border.setLineDash([6, 4], count: 2, phase: 0); border.lineWidth = 1.5
        UIColor.systemTeal.withAlphaComponent(0.55).setStroke(); border.stroke()
        UIColor.systemRed.withAlphaComponent(0.75).setFill()
        UIBezierPath(ovalIn: CGRect(x: requestedPoint.x - 5, y: requestedPoint.y - 5, width: 10, height: 10)).fill()
    }
}
