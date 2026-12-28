import SwiftUI
import UIKit
import XCTest
@testable import InkForgeApp

@MainActor
final class PenCaseTests: XCTestCase {
    func testPackedColorConversionAndHalfTransparentYellow() {
        XCTAssertEqual(InkPackedColor.pack(red: 0, green: 0, blue: 0, alpha: 1), 0xFF00_0000)
        XCTAssertEqual(InkPackedColor.pack(red: 1, green: 0, blue: 0, alpha: 1), 0xFF00_00FF)
        XCTAssertEqual(InkPackedColor.pack(red: 0, green: 1, blue: 0, alpha: 1), 0xFF00_FF00)
        XCTAssertEqual(InkPackedColor.pack(red: 0, green: 0, blue: 1, alpha: 1), 0xFFFF_0000)
        XCTAssertEqual(InkPackedColor.pack(red: 18.0 / 255, green: 22.0 / 255, blue: 31.0 / 255), 0xFF1F_1612)

        // Half-transparent yellow packs premultiplied (128, 128, 0, 128) and unpacks straight yellow.
        let halfYellow = InkPackedColor.pack(red: 1, green: 1, blue: 0, alpha: 0.5)
        XCTAssertEqual(halfYellow, 0x8000_8080)
        let u = InkPackedColor.unpack(halfYellow)
        XCTAssertEqual(u.red, 1, accuracy: 0.01); XCTAssertEqual(u.green, 1, accuracy: 0.01)
        XCTAssertEqual(u.blue, 0, accuracy: 0.01); XCTAssertEqual(u.alpha, 128.0 / 255, accuracy: 0.01)

        // Half-transparent pastel yellow round-trips through SwiftUI Color without turning dark or white.
        let pastel = InkPackedColor.pack(red: 254.0 / 255, green: 240.0 / 255, blue: 138.0 / 255, alpha: 128.0 / 255)
        let a8 = (pastel >> 24) & 0xFF
        XCTAssertEqual(a8, 128)
        XCTAssertLessThanOrEqual(pastel & 0xFF, a8)
        XCTAssertLessThanOrEqual((pastel >> 8) & 0xFF, a8)
        XCTAssertLessThanOrEqual((pastel >> 16) & 0xFF, a8)
        let back = InkPackedColor.unpack(InkPackedColor.pack(InkPackedColor.color(from: pastel)))
        XCTAssertEqual(back.red, 254.0 / 255, accuracy: 0.02); XCTAssertEqual(back.green, 240.0 / 255, accuracy: 0.02)
        XCTAssertEqual(back.blue, 138.0 / 255, accuracy: 0.02); XCTAssertEqual(back.alpha, 0.5, accuracy: 0.02)

        // Unpremultiplied Rust seed (254, 240, 138, 128) still unpacks as yellow.
        let legacy = InkPackedColor.unpack(0x808A_F0FE)
        XCTAssertEqual(legacy.red, 254.0 / 255, accuracy: 0.01); XCTAssertEqual(legacy.blue, 138.0 / 255, accuracy: 0.01)

        XCTAssertEqual(InkPackedColor.pack(red: 1, green: 0.5, blue: 0, alpha: 0), 0)
        XCTAssertEqual(InkPackedColor.unpack(0), InkPackedColor.Components(red: 0, green: 0, blue: 0, alpha: 0))
        XCTAssertEqual(InkPackedColor.hexString(from: 0xFF1F_1612), "#12161F")
        XCTAssertEqual(InkPackedColor.accessibleName(for: 0xFF1F_1612), "Black")
        XCTAssertTrue(InkPackedColor.accessibleName(for: halfYellow).contains("Yellow"))
    }

    func testDefaultsAndCorruptedPayloadSanitization() {
        let model = PenCaseModel()
        XCTAssertTrue(PenCaseModel.validate(model.payload).isEmpty)
        XCTAssertTrue(PenCaseModel.validateEraser(model.eraserPreferences).isEmpty)
        XCTAssertEqual(model.slots.count, 5); XCTAssertEqual(model.payload.max_slots, 16)
        XCTAssertEqual(model.payload.global_stability, 4)
        XCTAssertEqual(model.activeSlot.slot_id, "slot-fountain-black")
        XCTAssertEqual(model.eraserPreferences.radius_pt, 18.0, accuracy: 1e-4)
        XCTAssertEqual(model.eraserPreferences.mode, "stroke")
        XCTAssertEqual(model.displayTitle(for: model.activeSlot), "0.4mm Siyah Dolma Kalem")

        let brokenSlots = (0..<20).map { i in
            PenSlotPayload(
                slot_id: i < 2 ? "dup" : "", tool_kind: i == 0 ? "badKind" : "eraser",
                base_width_pt: .nan, quick_thickness_presets_pt: [0, 999], opacity: 4,
                pressure_sensitivity: -2, tip_sharpness: 120, streamline: .infinity, nib_angle_deg: 400,
                highlighter_blend_mode: 9, line_pattern: 9, pattern_spacing: -1, pattern_amplitude: 3,
                tape_mode: 8, laser_fade_duration_sec: 0.01
            )
        }
        let repaired = PenCaseModel(
            payload: CustomPenCasePayload(schema_version: 0, max_slots: 99, active_slot_id: "x", previous_writing_slot_id: "y", global_stability: 50, slots: brokenSlots),
            eraserPreferences: EraserPreferencesPayload(schema_version: 0, mode: "bad", radius_pt: 500, hold_to_erase_sensitivity: 200, pencil_double_tap_action: "x", pencil_squeeze_action: "y")
        )
        XCTAssertTrue(PenCaseModel.validate(repaired.payload).isEmpty)
        XCTAssertTrue(PenCaseModel.validateEraser(repaired.eraserPreferences).isEmpty)
        XCTAssertLessThanOrEqual(repaired.slots.count, 16)
        XCTAssertGreaterThanOrEqual(repaired.writingPenCount, 1)
    }

    func testMutationsAndSingleOnChangeClosure() {
        var changes: [PenCaseChange] = []
        let model = PenCaseModel { changes.append($0) }

        XCTAssertTrue(model.selectSlot(id: "slot-ballpoint-blue"))
        XCTAssertEqual(changes.count, 1)
        XCTAssertTrue(model.selectSlot(id: "slot-ballpoint-blue"))
        XCTAssertEqual(changes.count, 1)

        XCTAssertTrue(model.renameSlot(id: "slot-ballpoint-blue", name: "Math Blue 0.5"))
        XCTAssertEqual(model.displayTitle(for: model.activeSlot), "Math Blue 0.5")
        XCTAssertTrue(model.renameSlot(id: "slot-ballpoint-blue", name: "  "))
        XCTAssertNil(model.activeSlot.display_name)
        XCTAssertEqual(model.displayTitle(for: model.activeSlot), "Ballpoint Pen")

        XCTAssertFalse(model.setThickness(.nan))
        XCTAssertTrue(model.setThickness(99, presetIndex: 2))
        XCTAssertEqual(model.activeSlot.base_width_pt, 64, accuracy: 1e-4)
        XCTAssertEqual(model.activeSlot.quick_thickness_presets_pt[2], 64, accuracy: 1e-4)
        XCTAssertFalse(model.setThicknessPresets([1, 2]))
        XCTAssertTrue(model.setThicknessPresets([0.05, 2, 120]))
        XCTAssertEqual(model.activeSlot.quick_thickness_presets_pt, [0.1, 2, 64])

        XCTAssertTrue(model.setColor(rgbaPacked: 0xFF00_00FF))
        XCTAssertEqual(model.activeSlot.rgba_packed, 0xFF00_00FF)
        XCTAssertTrue(model.setColor(Color(red: 0, green: 1, blue: 0, opacity: 1)))
        XCTAssertEqual(model.activeSlot.rgba_packed, 0xFF00_FF00)

        let copy = model.duplicateSlot(id: "slot-ballpoint-blue")
        XCTAssertNotNil(copy)
        XCTAssertEqual(model.slots[2].slot_id, copy?.slot_id)

        XCTAssertTrue(model.switchToEraser())
        XCTAssertTrue(model.setEraserRadius(100))
        XCTAssertEqual(model.eraserPreferences.radius_pt, 100, accuracy: 1e-4)
        XCTAssertLessThanOrEqual(model.activeSlot.base_width_pt, 64)
        XCTAssertTrue(model.setEraserRadius(1))
        XCTAssertEqual(model.eraserPreferences.radius_pt, 4, accuracy: 1e-4)
        for mode in EraserMode.allCases {
            XCTAssertTrue(model.setEraserMode(mode))
            XCTAssertEqual(model.activeEraserMode, mode)
        }
        for c in changes {
            XCTAssertTrue(PenCaseModel.validate(c.payload).isEmpty)
            XCTAssertTrue(PenCaseModel.validateEraser(c.eraserPreferences).isEmpty)
        }
    }

    func testSequencesAddTo16ReorderEraserAndRemoveDownToOne() throws {
        let model = PenCaseModel()
        let extras: [PenSlotKind] = [.pencil, .technical, .calligraphy, .watercolor, .dashed, .laser, .maskingTape, .ruler, .fountain, .ballpoint, .highlighter]
        for k in extras {
            XCTAssertNotNil(model.addSlot(kind: k))
            XCTAssertTrue(PenCaseModel.validate(model.payload).isEmpty)
        }
        XCTAssertEqual(model.slots.count, 16)
        XCTAssertNil(model.addSlot(kind: .pencil))
        XCTAssertNotNil(model.noticeMessage)
        XCTAssertNil(model.duplicateSlot(id: model.slots[0].slot_id))

        let firstID = model.slots[0].slot_id
        XCTAssertTrue(model.moveSlot(from: 0, to: 15))
        XCTAssertEqual(model.slots[15].slot_id, firstID)
        XCTAssertTrue(model.moveSlot(id: firstID, offset: -1))
        XCTAssertEqual(model.slots[14].slot_id, firstID)

        XCTAssertTrue(model.selectSlot(id: "slot-ballpoint-blue"))
        XCTAssertTrue(model.switchToEraser()); XCTAssertTrue(model.isEraserActive)
        XCTAssertTrue(model.switchBackToLastWritingPen()); XCTAssertEqual(model.activeSlot.slot_id, "slot-ballpoint-blue")
        XCTAssertTrue(model.toggleEraser()); XCTAssertTrue(model.isEraserActive)
        XCTAssertTrue(model.toggleEraser()); XCTAssertEqual(model.activeSlot.slot_id, "slot-ballpoint-blue")

        for s in model.slots where !(PenSlotKind(rawValue: s.tool_kind)?.isWritingPen ?? false) {
            XCTAssertTrue(model.removeSlot(id: s.slot_id))
            XCTAssertTrue(PenCaseModel.validate(model.payload).isEmpty)
        }
        XCTAssertFalse(model.switchToEraser())
        XCTAssertEqual(model.noticeMessage, "No eraser in pen case. Use '+' to add one.")

        while model.slots.count > 1 {
            let last = try XCTUnwrap(model.slots.last)
            XCTAssertTrue(model.removeSlot(id: last.slot_id))
            XCTAssertTrue(PenCaseModel.validate(model.payload).isEmpty)
        }
        XCTAssertFalse(model.canRemoveSlot(id: model.slots[0].slot_id))
        XCTAssertFalse(model.removeSlot(id: model.slots[0].slot_id))
        XCTAssertEqual(model.noticeMessage, "Cannot remove the last writing pen.")
        XCTAssertTrue(PenCaseModel.validate(model.payload).isEmpty)
    }

    func testPenBarrelSpecEquatableAndSections() {
        XCTAssertEqual(PenSlotKind.brushTypes.count, 10)
        XCTAssertEqual(PenSlotKind.otherTools.count, 3)
        let slot = PenSlotKind.fountain.makeDefaultSlot(id: "s1")
        XCTAssertEqual(PenBarrelSpec(slot: slot, isSelected: false), PenBarrelSpec(slot: slot, isSelected: false))
        XCTAssertNotEqual(PenBarrelSpec(slot: slot, isSelected: false), PenBarrelSpec(slot: slot, isSelected: true))
    }

    func testVisualScreenshotsAndAccessibility() throws {
        let horizModel = PenCaseModel()
        try capture(CustomPenCaseView(model: horizModel, orientation: .horizontal, isCollapsed: .constant(false)).padding(20), size: CGSize(width: 480, height: 140), style: .light, name: "pencase-horizontal-light")

        let vertModel = PenCaseModel()
        vertModel.selectSlot(id: "slot-highlighter-yellow")
        try capture(CustomPenCaseView(model: vertModel, orientation: .vertical, isCollapsed: .constant(false)).padding(20), size: CGSize(width: 150, height: 420), style: .dark, name: "pencase-vertical-dark")

        try capture(CustomPenCaseView(model: horizModel, orientation: .horizontal, isCollapsed: .constant(true)).padding(20), size: CGSize(width: 140, height: 140), style: .light, name: "pencase-collapsed-light")

        let fullModel = PenCaseModel()
        for k in [PenSlotKind.pencil, .technical, .calligraphy, .watercolor, .dashed, .laser, .maskingTape, .ruler, .fountain, .ballpoint, .highlighter] { _ = fullModel.addSlot(kind: k) }
        try capture(CustomPenCaseView(model: fullModel, orientation: .horizontal, isCollapsed: .constant(false)).padding(20), size: CGSize(width: 720, height: 140), style: .light, name: "pencase-16-slots-light")

        try capture(AddToolSheet(model: horizModel, onDismiss: {}).environment(\.dynamicTypeSize, .accessibility2).padding(16), size: CGSize(width: 420, height: 1120), style: .light, name: "pencase-add-sheet-accessibility-xl")

        let hlModel = PenCaseModel(); hlModel.selectSlot(id: "slot-highlighter-yellow")
        try capture(
            VStack(spacing: 14) {
                QuickStripView(model: horizModel, onRequestAddColor: {})
                QuickStripView(model: hlModel, onRequestAddColor: {})
            }.padding(20),
            size: CGSize(width: 600, height: 210), style: .light, name: "pencase-quick-strip-pen-light"
        )

        let eraserModel = PenCaseModel(); eraserModel.switchToEraser(); eraserModel.setEraserMode(.precision)
        try capture(QuickStripView(model: eraserModel).padding(20), size: CGSize(width: 560, height: 140), style: .dark, name: "pencase-quick-strip-eraser-dark")

        let guardModel = PenCaseModel(payload: CustomPenCasePayload(active_slot_id: "only", previous_writing_slot_id: "only", slots: [PenSlotKind.fountain.makeDefaultSlot(id: "only")]))
        XCTAssertFalse(guardModel.removeSlot(id: "only"))
        try capture(CustomPenCaseView(model: guardModel, orientation: .horizontal, isCollapsed: .constant(false)).padding(20), size: CGSize(width: 440, height: 180), style: .light, name: "pencase-last-pen-notice-light")
    }

    private func capture<V: View>(_ view: V, size: CGSize, style: UIUserInterfaceStyle, name: String) throws {
        let bg = style == .dark ? InkTheme.paperSmartDark.uiColor : InkTheme.paperPureWhite.uiColor
        let wrapped = view.frame(maxWidth: .infinity, maxHeight: .infinity).background(Color(uiColor: bg)).environment(\.colorScheme, style == .dark ? .dark : .light)
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        let window = scene.map { UIWindow(windowScene: $0) } ?? UIWindow(frame: CGRect(origin: .zero, size: size))
        window.frame = CGRect(origin: .zero, size: size); window.overrideUserInterfaceStyle = style; window.backgroundColor = bg
        let host = UIHostingController(rootView: wrapped)
        host.view.frame = window.bounds; host.view.backgroundColor = bg
        window.rootViewController = host; window.isHidden = false
        host.view.setNeedsLayout(); host.view.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.06))
        let img = UIGraphicsImageRenderer(bounds: host.view.bounds).image { ctx in
            if !host.view.drawHierarchy(in: host.view.bounds, afterScreenUpdates: true) { host.view.layer.render(in: ctx.cgContext) }
        }
        window.isHidden = true; window.rootViewController = nil
        XCTAssertTrue(try hasVisibleContent(img), "\(name) snapshot must not be blank")
        let att = XCTAttachment(image: img); att.name = name; att.lifetime = .keepAlways
        XCTContext.runActivity(named: name) { $0.add(att) }
    }

    private func hasVisibleContent(_ image: UIImage) throws -> Bool {
        let cg = try XCTUnwrap(image.cgImage)
        var bytes = [UInt8](repeating: 0, count: cg.width * cg.height * 4)
        guard let ctx = CGContext(data: &bytes, width: cg.width, height: cg.height, bitsPerComponent: 8, bytesPerRow: cg.width * 4, space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return false }
        ctx.draw(cg, in: CGRect(x: 0, y: 0, width: cg.width, height: cg.height))
        let r0 = bytes[0], g0 = bytes[1], b0 = bytes[2]
        for i in stride(from: 4, to: bytes.count, by: 64) where bytes[i] != r0 || bytes[i + 1] != g0 || bytes[i + 2] != b0 { return true }
        return false
    }
}
