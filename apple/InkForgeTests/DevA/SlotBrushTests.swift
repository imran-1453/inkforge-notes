import Foundation
import InkCoreFFI
import XCTest
@testable import InkForgeApp

final class SlotBrushTests: XCTestCase {
    func testEveryToolKindMatchesRustDefaultDescriptor() throws {
        struct Expected {
            let slot: PenSlotPayload
            let kind, widthSource, nibRule, rotMode: UInt8
            let baseWidth, minMul, maxMul, angleRad, nibThin, streamline, opacity, spacing: Float
            let rgba, flags: UInt32
        }

        func rustSlot(
            _ kind: PenSlotKind, width: Float = 2.5, opacity: Float = 1.0, rgba: UInt32 = 0xFF00_0000,
            sharpness: Int8 = 0, angle: Float = 90.0, streamline: Float = 0.25, pattern: UInt8 = 0,
            horizLock: Bool = false, laserTail: Bool = false, tapeMode: UInt8 = 0
        ) -> PenSlotPayload {
            PenSlotPayload(
                slot_id: "t-\(kind.rawValue)", tool_kind: kind.rawValue, base_width_pt: width,
                opacity: opacity, rgba_packed: rgba, tip_sharpness: sharpness, streamline: streamline,
                nib_angle_deg: angle, line_pattern: pattern, horizontal_lock: horizLock,
                tape_mode: tapeMode, laser_tail_enabled: laserTail
            )
        }

        let cases: [Expected] = [
            Expected(slot: rustSlot(.fountain), kind: 0, widthSource: 3, nibRule: 1, rotMode: 0, baseWidth: 2.5, minMul: 0.40, maxMul: 2.02, angleRad: .pi / 2, nibThin: 0.60, streamline: 0.25, opacity: 1.0, spacing: 0.18, rgba: 0xFF00_0000, flags: 1 << 2),
            Expected(slot: rustSlot(.ballpoint, width: 2.0), kind: 1, widthSource: 0, nibRule: 0, rotMode: 0, baseWidth: 2.0, minMul: 1.0, maxMul: 1.0, angleRad: .pi / 2, nibThin: 0.60, streamline: 0.25, opacity: 1.0, spacing: 0.18, rgba: 0xFF00_0000, flags: 0),
            Expected(slot: rustSlot(.technical, width: 2.0, horizLock: true), kind: 2, widthSource: 0, nibRule: 0, rotMode: 0, baseWidth: 2.0, minMul: 1.0, maxMul: 1.0, angleRad: .pi / 2, nibThin: 0.60, streamline: 0.25, opacity: 1.0, spacing: 0.18, rgba: 0xFF00_0000, flags: 1 << 11),
            Expected(slot: rustSlot(.calligraphy, width: 4.0, sharpness: 70, angle: 45.0), kind: 3, widthSource: 4, nibRule: 2, rotMode: 0, baseWidth: 4.0, minMul: 0.26, maxMul: 2.286, angleRad: .pi / 4, nibThin: 0.355, streamline: 0.25, opacity: 1.0, spacing: 0.18, rgba: 0xFF00_0000, flags: 1 << 2),
            Expected(slot: rustSlot(.pencil, width: 3.0, rgba: InkPackedColor.packBytes(48, 48, 52)), kind: 4, widthSource: 1, nibRule: 0, rotMode: 1, baseWidth: 3.0, minMul: 0.40, maxMul: 2.02, angleRad: .pi / 2, nibThin: 0.60, streamline: 0.25, opacity: 1.0, spacing: 0.18, rgba: InkPackedColor.packBytes(48, 48, 52), flags: 1 << 2),
            Expected(slot: rustSlot(.highlighter, width: 14.0, opacity: 0.35, rgba: InkPackedColor.packBytes(255, 224, 0)), kind: 5, widthSource: 0, nibRule: 0, rotMode: 0, baseWidth: 14.0, minMul: 1.0, maxMul: 1.0, angleRad: .pi / 2, nibThin: 0.60, streamline: 0.25, opacity: 0.35, spacing: 0.18, rgba: InkPackedColor.packBytes(255, 224, 0), flags: 1 << 1),
            Expected(slot: rustSlot(.watercolor, width: 12.0, opacity: 0.65, rgba: InkPackedColor.packBytes(32, 104, 212)), kind: 6, widthSource: 1, nibRule: 0, rotMode: 4, baseWidth: 12.0, minMul: 0.40, maxMul: 2.02, angleRad: .pi / 2, nibThin: 0.60, streamline: 0.25, opacity: 0.65, spacing: 0.25, rgba: InkPackedColor.packBytes(32, 104, 212), flags: (1 << 1) | (1 << 2)),
            Expected(slot: rustSlot(.dashed, width: 2.0, pattern: 2), kind: 7, widthSource: 0, nibRule: 0, rotMode: 0, baseWidth: 2.0, minMul: 1.0, maxMul: 1.0, angleRad: .pi / 2, nibThin: 0.60, streamline: 0.25, opacity: 1.0, spacing: 0.18, rgba: 0xFF00_0000, flags: 2 << 5),
            Expected(slot: rustSlot(.laser, width: 5.0, rgba: InkPackedColor.packBytes(255, 48, 48), laserTail: true), kind: 8, widthSource: 0, nibRule: 0, rotMode: 0, baseWidth: 5.0, minMul: 1.0, maxMul: 1.0, angleRad: .pi / 2, nibThin: 0.60, streamline: 0.25, opacity: 1.0, spacing: 0.18, rgba: InkPackedColor.packBytes(255, 48, 48), flags: 1 << 10),
            Expected(slot: rustSlot(.maskingTape, width: 18.0, rgba: InkPackedColor.packBytes(245, 200, 76), tapeMode: 0), kind: 9, widthSource: 0, nibRule: 0, rotMode: 0, baseWidth: 18.0, minMul: 1.0, maxMul: 1.0, angleRad: .pi / 2, nibThin: 0.60, streamline: 0.25, opacity: 1.0, spacing: 0.18, rgba: InkPackedColor.packBytes(245, 200, 76), flags: 0),
        ]

        for exp in cases {
            let cfg = try XCTUnwrap(SlotBrush.brushConfig(for: exp.slot, globalStability: 0))
            XCTAssertEqual(cfg.brush_kind, exp.kind)
            XCTAssertEqual(cfg.width_source, exp.widthSource)
            XCTAssertEqual(cfg.nib_rule, exp.nibRule)
            XCTAssertEqual(cfg.rotation_mode, exp.rotMode)
            XCTAssertEqual(cfg.base_width, exp.baseWidth, accuracy: 1e-5)
            XCTAssertEqual(cfg.min_width_mul, exp.minMul, accuracy: 1e-4)
            XCTAssertEqual(cfg.max_width_mul, exp.maxMul, accuracy: 1e-4)
            XCTAssertEqual(cfg.nib_angle_rad, exp.angleRad, accuracy: 1e-5)
            XCTAssertEqual(cfg.nib_thin, exp.nibThin, accuracy: 1e-4)
            XCTAssertEqual(cfg.streamline, exp.streamline, accuracy: 1e-5)
            XCTAssertEqual(cfg.opacity, exp.opacity, accuracy: 1e-5)
            XCTAssertEqual(cfg.rgba_packed, exp.rgba)
            XCTAssertEqual(cfg.stamp_spacing, exp.spacing, accuracy: 1e-5)
            XCTAssertEqual(cfg.flags, exp.flags)
            XCTAssertEqual(cfg.reserved, 0)
        }

        for nonBrush in [PenSlotKind.eraser, .lasso, .ruler] {
            XCTAssertNil(SlotBrush.brushConfig(for: nonBrush.makeDefaultSlot(id: nonBrush.rawValue)))
        }
    }

    func testTipSharpnessFormulaAllFlagBitsColorOpacityAndReservedZero() throws {
        let neg = SlotBrush.mapTipSharpness(-100)
        XCTAssertEqual(neg.nibThin, 0.95, accuracy: 1e-6)
        XCTAssertEqual(neg.minWidthMul, 0.60, accuracy: 1e-6)
        XCTAssertEqual(neg.maxWidthMul, 1.64, accuracy: 1e-6)

        let zero = SlotBrush.mapTipSharpness(0)
        XCTAssertEqual(zero.nibThin, 0.60, accuracy: 1e-6)
        XCTAssertEqual(zero.minWidthMul, 0.40, accuracy: 1e-6)
        XCTAssertEqual(zero.maxWidthMul, 2.02, accuracy: 1e-6)

        let pos = SlotBrush.mapTipSharpness(100)
        XCTAssertEqual(pos.nibThin, 0.25, accuracy: 1e-6)
        XCTAssertEqual(pos.minWidthMul, 0.20, accuracy: 1e-6)
        XCTAssertEqual(pos.maxWidthMul, 2.40, accuracy: 1e-6)

        var hl = PenSlotKind.highlighter.makeDefaultSlot(id: "hl")
        hl.straight_line_snap = true
        hl.highlighter_blend_mode = 3
        let hlCfg = try XCTUnwrap(SlotBrush.brushConfig(for: hl, globalStability: 0, autoDeselectHint: true))
        XCTAssertEqual(hlCfg.flags, (1 << 0) | (1 << 1) | (3 << 3) | (1 << 12))
        XCTAssertEqual(hlCfg.flags & ~SlotBrush.FlagBit.definedMask, 0)
        XCTAssertEqual(hlCfg.reserved, 0)
        XCTAssertEqual((hlCfg.rgba_packed >> 24) & 0xFF, 0xFF, "alpha stripped so opacity applies once")
        XCTAssertEqual(hlCfg.opacity, 0.5, accuracy: 1e-5)

        var tech = PenSlotKind.technical.makeDefaultSlot(id: "tech")
        tech.line_pattern = 5
        tech.horizontal_lock = true
        let techCfg = try XCTUnwrap(SlotBrush.brushConfig(for: tech))
        XCTAssertEqual(techCfg.flags, (5 << 5) | (1 << 11))

        var tape = PenSlotKind.maskingTape.makeDefaultSlot(id: "tape")
        tape.tape_mode = 2
        let tapeCfg = try XCTUnwrap(SlotBrush.brushConfig(for: tape))
        XCTAssertEqual(tapeCfg.flags, 2 << 8)

        var bad = PenSlotKind.dashed.makeDefaultSlot(id: "bad")
        bad.line_pattern = 9
        let badCfg = try XCTUnwrap(SlotBrush.brushConfig(for: bad, globalStability: 10))
        XCTAssertEqual(badCfg.flags & ~SlotBrush.FlagBit.definedMask, 0)
        XCTAssertEqual(badCfg.reserved, 0)
        XCTAssertEqual(badCfg.streamline, 1.0, accuracy: 1e-5)

        var eraserPrefs = PenCaseModel.defaultEraserPreferences()
        eraserPrefs.mode = "precision"
        eraserPrefs.radius_pt = 999
        XCTAssertEqual(SlotBrush.eraser(from: eraserPrefs), InkEraser(mode: .partsOfStrokes, radius: 120))
        eraserPrefs.erase_highlighter_only = true
        XCTAssertEqual(SlotBrush.eraser(from: eraserPrefs).mode, .wholeHighlighterStrokes)
    }

    func testEngineAcceptsAndDrawsInkForEveryWritingPenKind() throws {
        let engine = try InkEngineHandle()
        var vertices = Array(repeating: InkRibbonVertex(), count: 16_384)
        var stamps = Array(repeating: StampInstance(), count: 8_192)
        let samples: [RawTouchSample] = (0..<24).map { i in
            let t = Double(i) / 23.0
            let phase: UInt8 = i == 0 ? 0 : (i == 23 ? 2 : 1)
            return RawTouchSample(
                x: Float(20 + 220 * t), y: Float(36 - 18 * sin(2 * .pi * t)),
                force: Float(0.3 + 0.6 * sin(.pi * t)), altitude: Float(.pi / 3), azimuth: 0.3, roll_angle: 0,
                timestamp_sec: Double(i) / 120.0, estimation_update_index: 0, phase: phase,
                input_kind: 0, flags: 0, zoom_scale: 2.0
            )
        }

        for (idx, kind) in PenSlotKind.allCases.filter(\.isWritingPen).enumerated() {
            let slot = kind.makeDefaultSlot(id: "eng-\(kind.rawValue)")
            let brush = try XCTUnwrap(SlotBrush.brushConfig(for: slot, globalStability: 4))
            try engine.beginStroke(strokeIdLo: UInt64(idx + 1), strokeIdHi: 1, layerId: 1, brush: brush)
            defer { try? engine.cancelStroke() }
            try engine.pushSamples(samples)
            var patch = StrokePatchHeader()
            let written: Int = try engine.withRawHandle { ptr in
                let packed: UInt64
                if brush.isStamped {
                    packed = stamps.withUnsafeMutableBufferPointer { ink_tessellate_stamps_into(ptr, $0.baseAddress, UInt($0.count), &patch) }
                } else {
                    packed = vertices.withUnsafeMutableBufferPointer { ink_tessellate_ribbon_into(ptr, $0.baseAddress, UInt($0.count), &patch) }
                }
                XCTAssertNotEqual(packed, UInt64.max, "engine failed for \(kind.rawValue)")
                return Int(packed & 0xFFFF_FFFF)
            }
            XCTAssertGreaterThan(written, 0, "\(kind.rawValue) must emit visible ink geometry")
        }
    }
}
