import CoreGraphics
import InkCoreFFI
import os
import SwiftUI
import UIKit
import XCTest
@testable import InkForgeApp

@MainActor
final class ToolPopupTests: XCTestCase {
    func testPenCaseSettersPresetsResetAndValidation() {
        let model = PenCaseModel()
        XCTAssertTrue(model.setOpacity(0.5))
        XCTAssertEqual(model.activeSlot.opacity, 0.5, accuracy: 1e-4)
        XCTAssertTrue(model.setOpacity(0.0))
        XCTAssertTrue(model.setOpacity(0.8))
        XCTAssertGreaterThan(InkPackedColor.unpack(model.activeSlot.rgba_packed).alpha, 0.75)
        XCTAssertFalse(model.setOpacity(.nan))

        XCTAssertTrue(model.setTipSharpness(120))
        XCTAssertEqual(model.activeSlot.tip_sharpness, 100)
        XCTAssertTrue(model.setStreamline(0.65))
        XCTAssertEqual(model.activeSlot.streamline, 0.65, accuracy: 1e-4)
        XCTAssertTrue(model.setNibAngle(220))
        XCTAssertEqual(model.activeSlot.nib_angle_deg, 180, accuracy: 1e-4)
        XCTAssertTrue(model.setFollowBarrelRoll(false))
        XCTAssertFalse(model.activeSlot.follow_barrel_roll)
        XCTAssertTrue(model.setStraightLineSnap(true))
        XCTAssertTrue(model.setHorizontalLock(true))
        XCTAssertTrue(model.setLinePattern(4))
        XCTAssertFalse(model.setLinePattern(6))
        XCTAssertTrue(model.setGlobalStability(99))
        XCTAssertEqual(model.payload.global_stability, 10)

        for preset in CalligraphyFeelPreset.allCases {
            XCTAssertTrue(model.applyFeelPreset(tipSharpness: preset.tipSharpness, streamline: preset.streamline, nibAngleDeg: preset.nibAngleDeg))
            XCTAssertTrue(preset.matches(model.activeSlot))
        }

        XCTAssertTrue(model.resetSlot())
        XCTAssertEqual(model.activeSlot.base_width_pt, 1.4, accuracy: 1e-4)
        XCTAssertTrue(model.setAutoDeselectAfterUse(true))
        XCTAssertTrue(model.setEraseHighlighterOnly(true))
        XCTAssertTrue(model.setHoldToEraseEnabled(false))
        XCTAssertTrue(model.setHoldToEraseSensitivity(120))
        XCTAssertEqual(model.eraserPreferences.hold_to_erase_sensitivity, 100)
        XCTAssertTrue(model.switchToEraser())
        XCTAssertTrue(model.resetSlot())
        XCTAssertFalse(model.eraserPreferences.auto_deselect_after_use)
        XCTAssertTrue(PenCaseModel.validate(model.payload).isEmpty)
        XCTAssertTrue(PenCaseModel.validateEraser(model.eraserPreferences).isEmpty)
    }

    func testPreviewControllerCoalescesOffMainThreadAndKeepsOldImage() async throws {
        let log = OSAllocatedUnfairLock(initialState: (widths: [Float](), offMain: true))
        let img1 = try makeSolidImage(red: 20, green: 20, blue: 20)
        let img2 = try makeSolidImage(red: 20, green: 90, blue: 220)
        let controller = BrushPreviewController { req in
            let offMain = !Self.isMainThreadNow()
            log.withLock { state in
                state.widths.append(req.brush.base_width)
                state.offMain = state.offMain && offMain
            }
            try? await Task.sleep(for: .milliseconds(35))
            return req.brush.base_width > 5 ? img2 : img1
        }

        var slot = PenSlotKind.fountain.makeDefaultSlot(id: "c")
        slot.base_width_pt = 2
        let firstReq = BrushPreviewRequest(brush: try XCTUnwrap(SlotBrush.brushConfig(for: slot)), size: BrushPreviewCanvas.defaultSize, scale: 2)
        controller.request(firstReq)
        try await Task.sleep(for: .milliseconds(80))
        XCTAssertNotNil(controller.image, "initial image should render")

        for w in 3...15 {
            slot.base_width_pt = Float(w)
            let req = BrushPreviewRequest(brush: try XCTUnwrap(SlotBrush.brushConfig(for: slot)), size: BrushPreviewCanvas.defaultSize, scale: 2)
            controller.request(req)
        }
        XCTAssertNotNil(controller.image, "old image stays visible while newest renders")
        try await Task.sleep(for: .milliseconds(250))

        let result = log.withLock { $0 }
        XCTAssertTrue(result.offMain, "preview rendering must run off the main thread")
        XCTAssertEqual(result.widths.first, 2)
        XCTAssertEqual(result.widths.last, 15)
        XCTAssertLessThanOrEqual(result.widths.count, 3, "rapid slider moves must coalesce instead of queuing")
    }

    func testVisualScreenshotsAndAllPenPreviews() async throws {
        let engine = BrushPreviewEngine.shared
        let allPenKinds = PenSlotKind.allCases.filter(\.isWritingPen)
        var renderedPreviews: [(PenSlotKind, CGImage)] = []
        for kind in allPenKinds {
            let slot = kind.makeDefaultSlot(id: "prev-\(kind.rawValue)")
            let brush = try XCTUnwrap(SlotBrush.brushConfig(for: slot, globalStability: 4))
            let rendered = await engine.render(BrushPreviewRequest(brush: brush, size: BrushPreviewCanvas.defaultSize, scale: 2))
            let img = try XCTUnwrap(rendered, "preview failed for \(kind.rawValue)")
            XCTAssertTrue(try hasVisibleContent(UIImage(cgImage: img)), "\(kind.rawValue) preview must draw visible ink")
            renderedPreviews.append((kind, img))
        }

        let previews = renderedPreviews
        let sideBySide = VStack(spacing: 12) {
            ForEach(0..<4, id: \.self) { row in
                HStack(spacing: 12) {
                    ForEach(0..<2, id: \.self) { col in
                        let item = previews[row * 2 + col]
                        VStack(alignment: .leading, spacing: 4) {
                            Text(item.0.defaultDisplayName).font(.caption.weight(.semibold)).foregroundStyle(InkTheme.textPrimary)
                            ZStack {
                                RoundedRectangle(cornerRadius: InkTheme.Radius.noteCard, style: .continuous).fill(InkTheme.paperPureWhite.color)
                                Image(decorative: item.1, scale: 2).resizable().scaledToFit()
                            }
                            .frame(width: 268, height: 72)
                            .overlay(RoundedRectangle(cornerRadius: InkTheme.Radius.noteCard, style: .continuous).strokeBorder(InkTheme.dividerStrong, lineWidth: 0.75))
                        }
                        .padding(8)
                        .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(InkTheme.surfaceElevated))
                    }
                }
            }
        }
        .padding(16)
        try await capture(sideBySide, size: CGSize(width: 620, height: 500), style: .light, name: "popup-all-pen-previews")

        let model = PenCaseModel()
        for kind in [PenSlotKind.pencil, .technical, .calligraphy, .watercolor, .dashed] { _ = model.addSlot(kind: kind) }

        for kind in allPenKinds {
            let slot = try XCTUnwrap(model.slots.first { $0.tool_kind == kind.rawValue })
            let view = ToolSettingsPopoverView(model: model, slotID: slot.slot_id, previewEngine: engine, onRequestColorPicker: {}).padding(16)
            try await capture(view, size: CGSize(width: 340, height: 760), style: .light, name: "popup-pen-\(kind.rawValue)")
        }

        let eraserSlot = try XCTUnwrap(model.slots.first { $0.tool_kind == PenSlotKind.eraser.rawValue })
        try await capture(ToolSettingsPopoverView(model: model, slotID: eraserSlot.slot_id, onClearLayer: {}).padding(16), size: CGSize(width: 340, height: 680), style: .light, name: "popup-eraser")

        let lassoSlot = try XCTUnwrap(model.slots.first { $0.tool_kind == PenSlotKind.lasso.rawValue })
        try await capture(ToolSettingsPopoverView(model: model, slotID: lassoSlot.slot_id).padding(16), size: CGSize(width: 340, height: 320), style: .light, name: "popup-no-settings-lasso")

        let fountainSlot = try XCTUnwrap(model.slots.first { $0.tool_kind == PenSlotKind.fountain.rawValue })
        try await capture(ToolSettingsPopoverView(model: model, slotID: fountainSlot.slot_id, previewEngine: engine, initialPage: .advanced).padding(16), size: CGSize(width: 340, height: 760), style: .light, name: "popup-advanced-fountain")
        try await capture(ToolSettingsPopoverView(model: model, slotID: fountainSlot.slot_id, previewEngine: engine, onRequestColorPicker: {}).padding(16), size: CGSize(width: 340, height: 760), style: .dark, name: "popup-fountain-dark")
        try await capture(ToolSettingsPopoverView(model: model, slotID: fountainSlot.slot_id, previewEngine: engine, onRequestColorPicker: {}).environment(\.dynamicTypeSize, .accessibility2).padding(16), size: CGSize(width: 340, height: 960), style: .light, name: "popup-fountain-accessibility-xl")
    }

    private func capture<V: View>(_ view: V, size: CGSize, style: UIUserInterfaceStyle, name: String) async throws {
        let bg = style == .dark ? InkTheme.paperSmartDark.uiColor : InkTheme.paperPureWhite.uiColor
        let wrapped = view.frame(maxWidth: .infinity, maxHeight: .infinity).background(Color(uiColor: bg)).environment(\.colorScheme, style == .dark ? .dark : .light)
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        let window = scene.map { UIWindow(windowScene: $0) } ?? UIWindow(frame: CGRect(origin: .zero, size: size))
        window.frame = CGRect(origin: .zero, size: size)
        window.overrideUserInterfaceStyle = style
        window.backgroundColor = bg
        let host = UIHostingController(rootView: wrapped)
        host.view.frame = window.bounds
        host.view.backgroundColor = bg
        window.rootViewController = host
        window.isHidden = false
        host.view.setNeedsLayout()
        host.view.layoutIfNeeded()
        try await Task.sleep(for: .milliseconds(150))
        host.view.layoutIfNeeded()
        let img = UIGraphicsImageRenderer(bounds: host.view.bounds).image { ctx in
            if !host.view.drawHierarchy(in: host.view.bounds, afterScreenUpdates: true) { host.view.layer.render(in: ctx.cgContext) }
        }
        window.isHidden = true
        window.rootViewController = nil
        XCTAssertTrue(try hasVisibleContent(img), "\(name) snapshot must not be blank")
        let att = XCTAttachment(image: img)
        att.name = name
        att.lifetime = .keepAlways
        XCTContext.runActivity(named: name) { $0.add(att) }
    }

    private func hasVisibleContent(_ image: UIImage) throws -> Bool {
        let cg = try XCTUnwrap(image.cgImage)
        var bytes = [UInt8](repeating: 0, count: cg.width * cg.height * 4)
        guard let ctx = CGContext(data: &bytes, width: cg.width, height: cg.height, bitsPerComponent: 8, bytesPerRow: cg.width * 4, space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return false }
        ctx.draw(cg, in: CGRect(x: 0, y: 0, width: cg.width, height: cg.height))
        let r0 = bytes[0], g0 = bytes[1], b0 = bytes[2], a0 = bytes[3]
        for i in stride(from: 4, to: bytes.count, by: 16) where bytes[i] != r0 || bytes[i + 1] != g0 || bytes[i + 2] != b0 || bytes[i + 3] != a0 { return true }
        return false
    }

    nonisolated private static func isMainThreadNow() -> Bool {
        Thread.isMainThread
    }

    private func makeSolidImage(red: UInt8, green: UInt8, blue: UInt8) throws -> CGImage {
        var bytes: [UInt8] = [red, green, blue, 255]
        let ctx = try XCTUnwrap(CGContext(data: &bytes, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 4, space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        return try XCTUnwrap(ctx.makeImage())
    }
}
