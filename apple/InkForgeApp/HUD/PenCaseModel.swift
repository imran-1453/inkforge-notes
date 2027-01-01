import CoreGraphics
import Foundation
import Observation
import SwiftUI
import UIKit

/// Valid `PenSlotPayload.tool_kind` values matching Rust `ui_prefs_repo.rs` (`CONTRACTS.md` §8.2).
public enum PenSlotKind: String, CaseIterable, Codable, Hashable, Identifiable, Sendable {
    case fountain, ballpoint, pencil, highlighter, technical, calligraphy, watercolor, dashed
    case laser, maskingTape, eraser, lasso, ruler

    public enum Section: String, Sendable { case brushTypes, otherTools }
    public var id: String { rawValue }
    public var section: Section {
        (self == .eraser || self == .lasso || self == .ruler) ? .otherTools : .brushTypes
    }
    public static let brushTypes: [PenSlotKind] = allCases.filter { $0.section == .brushTypes }
    public static let otherTools: [PenSlotKind] = allCases.filter { $0.section == .otherTools }

    /// Exact 8 writing pen kinds protected by Rust's minimum-1-writing-pen guard.
    public var isWritingPen: Bool {
        switch self {
        case .fountain, .ballpoint, .pencil, .highlighter, .technical, .calligraphy, .watercolor, .dashed:
            return true
        case .laser, .maskingTape, .eraser, .lasso, .ruler:
            return false
        }
    }
    public var supportsColorStrip: Bool { isWritingPen || self == .laser || self == .maskingTape }

    private static let names: [PenSlotKind: String] = [
        .fountain: "Fountain Pen", .ballpoint: "Ballpoint Pen", .pencil: "Pencil",
        .highlighter: "Highlighter", .technical: "Technical Pen", .calligraphy: "Calligraphy",
        .watercolor: "Watercolor", .dashed: "Dashed Line", .laser: "Laser Pointer",
        .maskingTape: "Masking Tape", .eraser: "Eraser", .lasso: "Lasso", .ruler: "Ruler",
    ]
    public var defaultDisplayName: String { Self.names[self] ?? rawValue }

    public func makeDefaultSlot(id: String, displayName: String? = nil) -> PenSlotPayload {
        func p(_ r: Int, _ g: Int, _ b: Int, _ a: Int = 255) -> UInt32 { InkPackedColor.packBytes(r, g, b, a) }
        var s = PenSlotPayload(
            slot_id: id, tool_kind: rawValue, display_name: displayName ?? defaultDisplayName,
            base_width_pt: 1.8, quick_thickness_presets_pt: [1.0, 1.8, 3.0], opacity: 1.0, rgba_packed: p(18, 22, 31),
            pressure_sensitivity: 0.35, tip_sharpness: 0, streamline: 0.35, nib_angle_deg: 90.0,
            follow_barrel_roll: false, prediction_enabled: true, straight_line_snap: false,
            highlighter_blend_mode: 0, line_pattern: 0, pattern_spacing: 0.25, pattern_amplitude: 0.2,
            horizontal_lock: false, tape_mode: 0, tape_texture_id: nil,
            laser_tail_enabled: false, laser_fade_duration_sec: 1.5, active_palette_id: nil
        )
        switch self {
        case .fountain:
            s.base_width_pt = 1.4; s.quick_thickness_presets_pt = [0.8, 1.4, 2.4]; s.pressure_sensitivity = 0.75
            s.tip_sharpness = 15; s.streamline = 0.4; s.nib_angle_deg = 45.0; s.follow_barrel_roll = true
        case .ballpoint: s.rgba_packed = p(29, 78, 216)
        case .pencil: s.base_width_pt = 2.0; s.quick_thickness_presets_pt = [1.0, 2.0, 4.0]; s.rgba_packed = p(100, 116, 139); s.pressure_sensitivity = 0.65
        case .highlighter:
            s.base_width_pt = 14.0; s.quick_thickness_presets_pt = [8.0, 14.0, 22.0]; s.opacity = 0.5
            s.rgba_packed = p(254, 240, 138, 128); s.pressure_sensitivity = 0.1; s.streamline = 0.5; s.straight_line_snap = true
        case .technical: s.base_width_pt = 1.2; s.quick_thickness_presets_pt = [0.6, 1.2, 2.4]; s.pressure_sensitivity = 0.15
        case .calligraphy: s.base_width_pt = 3.2; s.quick_thickness_presets_pt = [1.8, 3.2, 5.4]; s.nib_angle_deg = 35.0; s.follow_barrel_roll = true; s.pressure_sensitivity = 0.7
        case .watercolor: s.base_width_pt = 10.0; s.quick_thickness_presets_pt = [6.0, 10.0, 18.0]; s.opacity = 0.7; s.rgba_packed = p(29, 78, 216, 179)
        case .dashed: s.base_width_pt = 1.6; s.quick_thickness_presets_pt = [0.8, 1.6, 3.0]; s.line_pattern = 2
        case .laser: s.base_width_pt = 4.0; s.quick_thickness_presets_pt = [2.0, 4.0, 8.0]; s.rgba_packed = p(239, 68, 68); s.laser_tail_enabled = true
        case .maskingTape: s.base_width_pt = 18.0; s.quick_thickness_presets_pt = [12.0, 18.0, 28.0]; s.rgba_packed = p(59, 130, 246); s.tape_mode = 1
        case .eraser:
            s.base_width_pt = 18.0; s.quick_thickness_presets_pt = [8.0, 18.0, 36.0]; s.rgba_packed = p(100, 116, 139)
            s.pressure_sensitivity = 0; s.streamline = 0; s.prediction_enabled = false; s.pattern_spacing = 0; s.pattern_amplitude = 0
        case .lasso, .ruler:
            s.base_width_pt = 2.0; s.quick_thickness_presets_pt = [1.0, 2.0, 3.0]; s.rgba_packed = p(100, 116, 139)
            s.pressure_sensitivity = 0; s.streamline = 0; s.prediction_enabled = false; s.pattern_spacing = 0; s.pattern_amplitude = 0
        }
        return s
    }
}

/// Eraser modes matching Rust `VALID_ERASER_MODES` (`CONTRACTS.md` §8.3).
public enum EraserMode: String, CaseIterable, Codable, Hashable, Identifiable, Sendable {
    case stroke, precision, lasso
    public var id: String { rawValue }
    public var title: String { self == .stroke ? "Stroke" : (self == .precision ? "Precision" : "Lasso") }
    public var symbolName: String { self == .stroke ? "eraser.fill" : (self == .precision ? "scissors" : "lasso") }
}

/// Single conversion place between canonical LE premultiplied RGBA8 (`0xAA_BB_GG_RR`) and SwiftUI `Color`.
public enum InkPackedColor: Sendable {
    public struct Components: Equatable, Sendable { public let red, green, blue, alpha: Double }

    private static let namedHex: [String: String] = [
        "#12161F": "Black", "#000000": "Black", "#1D4ED8": "Blue", "#3B82F6": "Blue",
        "#DC2626": "Red", "#EF4444": "Red", "#16A34A": "Green", "#22C55E": "Green", "#10B981": "Green",
        "#7C3AED": "Purple", "#EA580C": "Orange", "#F59E0B": "Orange", "#FEF08A": "Yellow", "#FFFF00": "Yellow",
        "#BBF7D0": "Mint", "#BFDBFE": "Sky Blue", "#FBCFE8": "Pink", "#EC4899": "Pink",
        "#DDD6FE": "Lavender", "#FED7AA": "Peach", "#64748B": "Slate",
    ]

    public static func packBytes(_ r: Int, _ g: Int, _ b: Int, _ a: Int = 255) -> UInt32 {
        pack(red: Double(r) / 255.0, green: Double(g) / 255.0, blue: Double(b) / 255.0, alpha: Double(a) / 255.0)
    }

    public static func pack(red: Double, green: Double, blue: Double, alpha: Double = 1.0) -> UInt32 {
        let a = clampUnit(alpha), r = clampUnit(red), g = clampUnit(green), b = clampUnit(blue)
        let a8 = UInt32((a * 255.0).rounded())
        return min(UInt32((r * a * 255.0).rounded()), a8)
            | (min(UInt32((g * a * 255.0).rounded()), a8) << 8)
            | (min(UInt32((b * a * 255.0).rounded()), a8) << 16)
            | (a8 << 24)
    }

    public static func pack(_ color: Color, alphaOverride: Double? = nil) -> UInt32 {
        let ui = UIColor(color)
        var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 1
        if !ui.getRed(&r, green: &g, blue: &b, alpha: &a),
           let srgb = CGColorSpace(name: CGColorSpace.sRGB),
           let conv = ui.cgColor.converted(to: srgb, intent: .defaultIntent, options: nil),
           let c = conv.components, c.count >= 3 {
            r = c[0]; g = c[1]; b = c[2]; a = c.count >= 4 ? c[3] : 1
        }
        return pack(red: Double(r), green: Double(g), blue: Double(b), alpha: alphaOverride ?? Double(a))
    }

    /// Unpacks premultiplied LE RGBA8 into straight sRGB `0...1`; safely handles unpremultiplied Rust seeds.
    public static func unpack(_ packed: UInt32) -> Components {
        let r8 = packed & 0xFF, g8 = (packed >> 8) & 0xFF, b8 = (packed >> 16) & 0xFF, a8 = (packed >> 24) & 0xFF
        guard a8 > 0 else { return Components(red: 0, green: 0, blue: 0, alpha: 0) }
        let denom = max(r8, max(g8, b8)) <= a8 ? Double(a8) : 255.0
        return Components(red: Double(r8) / denom, green: Double(g8) / denom, blue: Double(b8) / denom, alpha: Double(a8) / 255.0)
    }

    public static func color(from packed: UInt32, ignoreAlpha: Bool = false) -> Color {
        let c = unpack(packed)
        return Color(red: c.red, green: c.green, blue: c.blue, opacity: ignoreAlpha ? 1.0 : c.alpha)
    }

    public static func hexString(from packed: UInt32) -> String {
        let c = unpack(packed)
        return String(format: "#%02X%02X%02X", Int((c.red * 255).rounded()), Int((c.green * 255).rounded()), Int((c.blue * 255).rounded()))
    }

    public static func accessibleName(for packed: UInt32) -> String {
        let c = unpack(packed), hex = hexString(from: packed), name = namedHex[hex] ?? hex
        let pct = Int((c.alpha * 100.0).rounded())
        return pct < 99 ? "\(name), \(pct)% opacity" : name
    }

    public static func isLightColor(_ packed: UInt32) -> Bool {
        let c = unpack(packed)
        return (0.299 * c.red + 0.587 * c.green + 0.114 * c.blue) > 0.62 || c.alpha < 0.45
    }
    private static func clampUnit(_ v: Double) -> Double { v.isFinite ? min(max(v, 0), 1) : 0 }
}

/// Snapshot emitted by `PenCaseModel.onChange` on every accepted mutation.
public struct PenCaseChange: Equatable, Sendable {
    public let payload: CustomPenCasePayload
    public let activeSlot: PenSlotPayload
    public let eraserPreferences: EraserPreferencesPayload
    public init(payload: CustomPenCasePayload, activeSlot: PenSlotPayload, eraserPreferences: EraserPreferencesPayload) {
        self.payload = payload; self.activeSlot = activeSlot; self.eraserPreferences = eraserPreferences
    }
}
/// `@Observable`, `@MainActor` controller around `CustomPenCasePayload`.
/// Never emits a payload rejected by Rust `validate_pen_case` or `validate_eraser_prefs`.
@Observable @MainActor
public final class PenCaseModel {
    public static let hardMaxSlots = 16
    public static let widthRange: ClosedRange<Float> = 0.1...64.0
    public static let eraserRadiusRange: ClosedRange<Float> = 4.0...120.0
    public static let maxQuickColors = 50
    private static let validDoubleTap = Set(["switchEraser", "switchLastTool", "showColorPalette", "none"])
    private static let validSqueeze = Set(["arcMenu", "switchEraser", "switchLastTool", "undo"])
    public private(set) var payload: CustomPenCasePayload
    public private(set) var eraserPreferences: EraserPreferencesPayload
    public private(set) var quickColorsByTool: [String: [UInt32]]
    public private(set) var noticeMessage: String?
    public var onChange: ((PenCaseChange) -> Void)?
    public init(
        payload: CustomPenCasePayload = PenCaseModel.defaultPayload(),
        eraserPreferences: EraserPreferencesPayload = PenCaseModel.defaultEraserPreferences(),
        quickColorsByTool: [String: [UInt32]] = PenCaseModel.defaultQuickColorsByTool(),
        onChange: ((PenCaseChange) -> Void)? = nil
    ) {
        self.payload = Self.sanitized(payload); self.eraserPreferences = Self.sanitized(eraserPreferences)
        self.quickColorsByTool = quickColorsByTool; self.onChange = onChange
    }

    public var slots: [PenSlotPayload] { payload.slots }
    public var effectiveMaxSlots: Int { min(max(Int(payload.max_slots), 1), Self.hardMaxSlots) }
    public var canAddSlot: Bool { payload.slots.count < effectiveMaxSlots }
    public var writingPenCount: Int { payload.slots.filter { Self.isWritingPen($0) }.count }
    public var isEraserActive: Bool { activeSlot.tool_kind == PenSlotKind.eraser.rawValue }
    public var activeEraserMode: EraserMode { EraserMode(rawValue: eraserPreferences.mode) ?? .stroke }
    public var activeSlot: PenSlotPayload { payload.slots.first { $0.slot_id == payload.active_slot_id } ?? payload.slots[0] }
    public var activeKind: PenSlotKind { PenSlotKind(rawValue: activeSlot.tool_kind) ?? .fountain }
    public var activeQuickColors: [UInt32] { quickColorsByTool[activeSlot.tool_kind] ?? Self.defaultQuickColorsByTool()[activeSlot.tool_kind] ?? [] }
    public func clearNotice() { noticeMessage = nil }

    public func canRemoveSlot(id: String) -> Bool {
        guard let slot = payload.slots.first(where: { $0.slot_id == id }) else { return false }
        return !Self.isWritingPen(slot) || writingPenCount > 1
    }

    public func displayTitle(for slot: PenSlotPayload) -> String {
        if let name = slot.display_name, !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return name }
        return PenSlotKind(rawValue: slot.tool_kind)?.defaultDisplayName ?? slot.tool_kind
    }

    @discardableResult public func selectSlot(id: String) -> Bool {
        guard let target = payload.slots.first(where: { $0.slot_id == id }) else { return false }
        clearNotice()
        guard payload.active_slot_id != id else { return true }
        let current = activeSlot
        if Self.isWritingPen(target) { payload.previous_writing_slot_id = target.slot_id }
        else if Self.isWritingPen(current) { payload.previous_writing_slot_id = current.slot_id }
        payload.active_slot_id = target.slot_id
        emitChange(); return true
    }

    @discardableResult public func addSlot(kind: PenSlotKind, displayName: String? = nil) -> PenSlotPayload? {
        guard canAddSlot else { noticeMessage = "Pen case is full (\(effectiveMaxSlots) slots max)."; return nil }
        clearNotice()
        let trimmed = displayName?.trimmingCharacters(in: .whitespacesAndNewlines)
        let slot = kind.makeDefaultSlot(id: makeUniqueID(kind.rawValue), displayName: trimmed?.isEmpty == true ? nil : trimmed)
        payload.slots.append(slot)
        if kind.isWritingPen { payload.previous_writing_slot_id = slot.slot_id }
        payload.active_slot_id = slot.slot_id
        emitChange(); return slot
    }

    @discardableResult public func duplicateSlot(id: String) -> PenSlotPayload? {
        guard canAddSlot else { noticeMessage = "Pen case is full (\(effectiveMaxSlots) slots max)."; return nil }
        guard let idx = payload.slots.firstIndex(where: { $0.slot_id == id }) else { return nil }
        clearNotice()
        var copy = payload.slots[idx]
        copy.slot_id = makeUniqueID(copy.tool_kind)
        copy.display_name = "\(displayTitle(for: copy)) Copy"
        payload.slots.insert(copy, at: idx + 1)
        if Self.isWritingPen(copy) { payload.previous_writing_slot_id = copy.slot_id }
        payload.active_slot_id = copy.slot_id
        emitChange(); return copy
    }

    @discardableResult public func moveSlot(from src: Int, to dst: Int) -> Bool {
        guard payload.slots.indices.contains(src), payload.slots.indices.contains(dst), src != dst else { return false }
        clearNotice(); payload.slots.insert(payload.slots.remove(at: src), at: dst); emitChange(); return true
    }
    @discardableResult public func moveSlot(id: String, to dst: Int) -> Bool {
        guard let src = payload.slots.firstIndex(where: { $0.slot_id == id }) else { return false }
        return moveSlot(from: src, to: dst)
    }
    @discardableResult public func moveSlot(id: String, offset: Int) -> Bool {
        guard let src = payload.slots.firstIndex(where: { $0.slot_id == id }) else { return false }
        return moveSlot(from: src, to: src + offset)
    }

    @discardableResult public func removeSlot(id: String) -> Bool {
        guard let idx = payload.slots.firstIndex(where: { $0.slot_id == id }) else { return false }
        if Self.isWritingPen(payload.slots[idx]) && writingPenCount <= 1 {
            noticeMessage = "Cannot remove the last writing pen."; return false
        }
        clearNotice(); payload.slots.remove(at: idx)
        if payload.active_slot_id == id {
            if let prev = payload.previous_writing_slot_id, prev != id, payload.slots.contains(where: { $0.slot_id == prev }) { payload.active_slot_id = prev }
            else { payload.active_slot_id = payload.slots[min(idx, payload.slots.count - 1)].slot_id }
        }
        if payload.previous_writing_slot_id == id {
            payload.previous_writing_slot_id = Self.isWritingPen(activeSlot) ? activeSlot.slot_id : payload.slots.first(where: { Self.isWritingPen($0) })?.slot_id
        }
        emitChange(); return true
    }

    @discardableResult public func renameSlot(id: String, name: String?) -> Bool {
        guard let idx = payload.slots.firstIndex(where: { $0.slot_id == id }) else { return false }
        clearNotice()
        let trimmed = name?.trimmingCharacters(in: .whitespacesAndNewlines)
        let next: String? = trimmed?.isEmpty == true ? nil : trimmed
        guard payload.slots[idx].display_name != next else { return true }
        payload.slots[idx].display_name = next; emitChange(); return true
    }

    @discardableResult public func setThickness(_ widthPt: Float, forSlot id: String? = nil, presetIndex: Int? = nil) -> Bool {
        guard widthPt.isFinite, let idx = payload.slots.firstIndex(where: { $0.slot_id == (id ?? payload.active_slot_id) }) else { return false }
        clearNotice()
        let clamped: Float
        if payload.slots[idx].tool_kind == PenSlotKind.eraser.rawValue {
            let radius = Self.clamp(widthPt, Self.eraserRadiusRange)
            eraserPreferences.radius_pt = radius; clamped = Self.clamp(radius, Self.widthRange)
        } else if payload.slots[idx].tool_kind == PenSlotKind.laser.rawValue {
            clamped = Self.clamp(widthPt, 2...14)
        } else { clamped = Self.clamp(widthPt, Self.widthRange) }
        payload.slots[idx].base_width_pt = clamped
        if let p = presetIndex, (0..<3).contains(p) { payload.slots[idx].quick_thickness_presets_pt[p] = clamped }
        emitChange(); return true
    }

    @discardableResult public func setThicknessPresets(_ presets: [Float], forSlot id: String? = nil) -> Bool {
        guard presets.count == 3, presets.allSatisfy(\.isFinite),
              let idx = payload.slots.firstIndex(where: { $0.slot_id == (id ?? payload.active_slot_id) }) else { return false }
        clearNotice(); payload.slots[idx].quick_thickness_presets_pt = presets.map { Self.clamp($0, Self.widthRange) }
        emitChange(); return true
    }

    @discardableResult public func setColor(rgbaPacked: UInt32, forSlot id: String? = nil) -> Bool {
        guard let idx = payload.slots.firstIndex(where: { $0.slot_id == (id ?? payload.active_slot_id) }) else { return false }
        clearNotice(); payload.slots[idx].rgba_packed = rgbaPacked
        payload.slots[idx].opacity = Self.clamp(Float(InkPackedColor.unpack(rgbaPacked).alpha), 0...1)
        emitChange(); return true
    }
    @discardableResult public func setColor(_ color: Color, forSlot id: String? = nil) -> Bool { setColor(rgbaPacked: InkPackedColor.pack(color), forSlot: id) }

    @discardableResult public func setOpacity(_ opacity: Float, forSlot id: String? = nil) -> Bool {
        guard opacity.isFinite else { return false }
        return mutateSlot(id: id) { slot in
            let clamped = Self.clamp(opacity, 0...1)
            slot.opacity = clamped
            let c = InkPackedColor.unpack(slot.rgba_packed)
            if clamped > 0, c.alpha > 0 {
                slot.rgba_packed = InkPackedColor.pack(red: c.red, green: c.green, blue: c.blue, alpha: Double(clamped))
            }
        }
    }
    @discardableResult public func setTipSharpness(_ sharpness: Int8, forSlot id: String? = nil) -> Bool {
        mutateSlot(id: id) { $0.tip_sharpness = min(max(sharpness, -100), 100) }
    }
    @discardableResult public func setStreamline(_ streamline: Float, forSlot id: String? = nil) -> Bool {
        guard streamline.isFinite else { return false }
        return mutateSlot(id: id) { $0.streamline = Self.clamp(streamline, 0...1) }
    }
    @discardableResult public func setNibAngle(_ angleDeg: Float, forSlot id: String? = nil) -> Bool {
        guard angleDeg.isFinite else { return false }
        return mutateSlot(id: id) { $0.nib_angle_deg = Self.clamp(angleDeg, 0...180) }
    }
    @discardableResult public func setFollowBarrelRoll(_ enabled: Bool, forSlot id: String? = nil) -> Bool {
        mutateSlot(id: id) { $0.follow_barrel_roll = enabled }
    }
    @discardableResult public func setStraightLineSnap(_ enabled: Bool, forSlot id: String? = nil) -> Bool {
        mutateSlot(id: id) { $0.straight_line_snap = enabled }
    }
    @discardableResult public func setLinePattern(_ pattern: UInt8, forSlot id: String? = nil) -> Bool {
        guard pattern <= 5 else { return false }
        return mutateSlot(id: id) { $0.line_pattern = pattern }
    }
    @discardableResult public func setHorizontalLock(_ enabled: Bool, forSlot id: String? = nil) -> Bool {
        mutateSlot(id: id) { $0.horizontal_lock = enabled }
    }
    @discardableResult public func setGlobalStability(_ stability: UInt8) -> Bool {
        clearNotice()
        payload.global_stability = min(stability, 10)
        emitChange()
        return true
    }
    @discardableResult public func applyFeelPreset(tipSharpness: Int8, streamline: Float, nibAngleDeg: Float, forSlot id: String? = nil) -> Bool {
        guard streamline.isFinite, nibAngleDeg.isFinite else { return false }
        return mutateSlot(id: id) { slot in
            slot.tip_sharpness = min(max(tipSharpness, -100), 100)
            slot.streamline = Self.clamp(streamline, 0...1)
            slot.nib_angle_deg = Self.clamp(nibAngleDeg, 0...180)
        }
    }
    @discardableResult public func resetSlot(id: String? = nil) -> Bool {
        guard let idx = payload.slots.firstIndex(where: { $0.slot_id == (id ?? payload.active_slot_id) }),
              let kind = PenSlotKind(rawValue: payload.slots[idx].tool_kind) else { return false }
        let current = payload.slots[idx]
        clearNotice()
        payload.slots[idx] = kind.makeDefaultSlot(id: current.slot_id, displayName: current.display_name)
        if kind == .eraser {
            let d = Self.defaultEraserPreferences()
            eraserPreferences.mode = d.mode
            eraserPreferences.radius_pt = d.radius_pt
            eraserPreferences.auto_deselect_after_use = d.auto_deselect_after_use
            eraserPreferences.erase_highlighter_only = d.erase_highlighter_only
            eraserPreferences.hold_to_erase_enabled = d.hold_to_erase_enabled
            eraserPreferences.hold_to_erase_sensitivity = d.hold_to_erase_sensitivity
        }
        emitChange()
        return true
    }
    @discardableResult public func setAutoDeselectAfterUse(_ enabled: Bool) -> Bool { mutateEraser { $0.auto_deselect_after_use = enabled } }
    @discardableResult public func setEraseHighlighterOnly(_ enabled: Bool) -> Bool { mutateEraser { $0.erase_highlighter_only = enabled } }
    @discardableResult public func setHoldToEraseEnabled(_ enabled: Bool) -> Bool { mutateEraser { $0.hold_to_erase_enabled = enabled } }
    @discardableResult public func setHoldToEraseSensitivity(_ sensitivity: UInt8) -> Bool { mutateEraser { $0.hold_to_erase_sensitivity = min(sensitivity, 100) } }
    func setScribbleToEraseEnabled(_ enabled: Bool) {
        _ = mutateEraser { $0.scribble_to_erase_enabled = enabled }
    }

    func setPencilSqueezeAction(_ action: PencilSqueezeAction) {
        _ = mutateEraser { $0.pencil_squeeze_action = action.rawValue }
    }

    func setPencilDoubleTapAction(_ action: PencilDoubleTapAction) {
        _ = mutateEraser { $0.pencil_double_tap_action = action.rawValue }
    }

    func setLaserTail(_ enabled: Bool, forSlot id: String) {
        _ = mutateSlot(id: id) { $0.laser_tail_enabled = enabled }
    }

    func setLaserFade(_ seconds: Float, forSlot id: String) {
        guard seconds.isFinite else { return }
        _ = mutateSlot(id: id) { $0.laser_fade_duration_sec = Self.clamp(seconds, 0.5...5) }
    }

    private func mutateSlot(id: String?, _ body: (inout PenSlotPayload) -> Void) -> Bool {
        guard let idx = payload.slots.firstIndex(where: { $0.slot_id == (id ?? payload.active_slot_id) }) else { return false }
        clearNotice()
        body(&payload.slots[idx])
        emitChange()
        return true
    }
    private func mutateEraser(_ body: (inout EraserPreferencesPayload) -> Void) -> Bool {
        clearNotice()
        body(&eraserPreferences)
        emitChange()
        return true
    }

    @discardableResult public func setEraserMode(_ mode: EraserMode) -> Bool {
        clearNotice(); guard eraserPreferences.mode != mode.rawValue else { return true }
        eraserPreferences.mode = mode.rawValue; emitChange(); return true
    }

    @discardableResult public func setEraserRadius(_ radiusPt: Float) -> Bool {
        guard radiusPt.isFinite else { return false }
        clearNotice()
        let clamped = Self.clamp(radiusPt, Self.eraserRadiusRange)
        eraserPreferences.radius_pt = clamped
        if let idx = payload.slots.firstIndex(where: { $0.slot_id == payload.active_slot_id && $0.tool_kind == PenSlotKind.eraser.rawValue }) {
            payload.slots[idx].base_width_pt = Self.clamp(clamped, Self.widthRange)
        }
        emitChange(); return true
    }

    @discardableResult public func switchToEraser() -> Bool {
        if isEraserActive { clearNotice(); return true }
        guard let eraser = payload.slots.first(where: { $0.tool_kind == PenSlotKind.eraser.rawValue }) else {
            noticeMessage = "No eraser in pen case. Use '+' to add one."; return false
        }
        return selectSlot(id: eraser.slot_id)
    }

    @discardableResult public func switchBackToLastWritingPen() -> Bool {
        clearNotice()
        if let prev = payload.previous_writing_slot_id,
           let slot = payload.slots.first(where: { $0.slot_id == prev && Self.isWritingPen($0) }) { return selectSlot(id: slot.slot_id) }
        guard let firstPen = payload.slots.first(where: { Self.isWritingPen($0) }) else { return false }
        return selectSlot(id: firstPen.slot_id)
    }

    @discardableResult public func toggleEraser() -> Bool { isEraserActive ? switchBackToLastWritingPen() : switchToEraser() }
    public func setQuickColors(_ colors: [UInt32], for kind: PenSlotKind) { quickColorsByTool[kind.rawValue] = Array(colors.prefix(Self.maxQuickColors)) }

    // MARK: - Rust Defaults & Validation

    public static func defaultPayload() -> CustomPenCasePayload {
        CustomPenCasePayload(
            schema_version: 1, max_slots: 16, active_slot_id: "slot-fountain-black",
            previous_writing_slot_id: "slot-fountain-black", global_stability: 4,
            slots: [
                PenSlotKind.fountain.makeDefaultSlot(id: "slot-fountain-black", displayName: "Black Fountain Pen"),
                PenSlotKind.ballpoint.makeDefaultSlot(id: "slot-ballpoint-blue", displayName: "Blue Ballpoint Pen"),
                PenSlotKind.highlighter.makeDefaultSlot(id: "slot-highlighter-yellow", displayName: "Yellow Highlighter"),
                PenSlotKind.eraser.makeDefaultSlot(id: "slot-eraser", displayName: "Eraser"),
                PenSlotKind.lasso.makeDefaultSlot(id: "slot-lasso", displayName: "Lasso"),
            ]
        )
    }

    public static func defaultEraserPreferences() -> EraserPreferencesPayload {
        EraserPreferencesPayload(
            schema_version: 1, mode: "stroke", radius_pt: 18.0, auto_deselect_after_use: false,
            erase_highlighter_only: false, erase_masking_tapes: false, hold_to_erase_enabled: true,
            hold_to_erase_sensitivity: 50, scribble_to_erase_enabled: true,
            pencil_double_tap_action: "switchEraser", pencil_squeeze_action: "arcMenu"
        )
    }

    public static func defaultQuickColorsByTool() -> [String: [UInt32]] {
        func p(_ r: Int, _ g: Int, _ b: Int, _ a: Int = 255) -> UInt32 { InkPackedColor.packBytes(r, g, b, a) }
        let classic = [p(18, 22, 31), p(29, 78, 216), p(220, 38, 38), p(22, 163, 74), p(124, 58, 237), p(234, 88, 12)]
        let pastel = [p(254, 240, 138, 128), p(187, 247, 208, 128), p(191, 219, 254, 128), p(251, 207, 232, 128), p(221, 214, 254, 128), p(254, 215, 170, 128)]
        let tape = [p(59, 130, 246), p(16, 185, 129), p(245, 158, 11), p(236, 72, 153)]
        let laser = [p(239, 68, 68), p(59, 130, 246), p(34, 197, 94)]
        var map: [String: [UInt32]] = [:]
        for k in [PenSlotKind.fountain, .ballpoint, .pencil, .technical, .calligraphy, .watercolor, .dashed] { map[k.rawValue] = classic }
        map[PenSlotKind.highlighter.rawValue] = pastel; map[PenSlotKind.maskingTape.rawValue] = tape; map[PenSlotKind.laser.rawValue] = laser
        return map
    }

    public static func validate(_ cfg: CustomPenCasePayload) -> [String] {
        var err: [String] = []
        if cfg.schema_version == 0 { err.append("schema_version") }
        if cfg.max_slots == 0 || Int(cfg.max_slots) > hardMaxSlots { err.append("max_slots") }
        if cfg.global_stability > 10 { err.append("global_stability") }
        if cfg.slots.count > min(Int(cfg.max_slots), hardMaxSlots) { err.append("slots.count") }
        var seen = Set<String>(), writing = 0
        for s in cfg.slots {
            if s.slot_id.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { err.append("empty slot_id") }
            if !seen.insert(s.slot_id).inserted { err.append("duplicate slot_id") }
            guard let k = PenSlotKind(rawValue: s.tool_kind) else { err.append("tool_kind"); continue }
            if k.isWritingPen { writing += 1 }
            if !ok(s.base_width_pt, widthRange) || s.quick_thickness_presets_pt.count != 3 || !s.quick_thickness_presets_pt.allSatisfy({ ok($0, widthRange) }) { err.append("width") }
            if !ok(s.opacity, 0...1) || !ok(s.pressure_sensitivity, 0...1) || !ok(s.streamline, 0...1) { err.append("unit") }
            if !(-100...100).contains(s.tip_sharpness) || !ok(s.nib_angle_deg, 0...180) { err.append("nib") }
            if s.highlighter_blend_mode > 3 || s.line_pattern > 5 || s.tape_mode > 2 { err.append("enum") }
            if !ok(s.pattern_spacing, 0...1) || !ok(s.pattern_amplitude, 0...1) || !ok(s.laser_fade_duration_sec, 0.5...5.0) { err.append("pattern") }
        }
        if writing == 0 { err.append("min_writing_pen") }
        if !seen.contains(cfg.active_slot_id) { err.append("active_slot_id") }
        if let prev = cfg.previous_writing_slot_id, !seen.contains(prev) { err.append("previous_writing_slot_id") }
        return err
    }

    public static func validateEraser(_ cfg: EraserPreferencesPayload) -> [String] {
        var err: [String] = []
        if cfg.schema_version == 0 { err.append("schema_version") }
        if EraserMode(rawValue: cfg.mode) == nil { err.append("mode") }
        if !ok(cfg.radius_pt, eraserRadiusRange) { err.append("radius_pt") }
        if cfg.hold_to_erase_sensitivity > 100 { err.append("sensitivity") }
        if !validDoubleTap.contains(cfg.pencil_double_tap_action) || !validSqueeze.contains(cfg.pencil_squeeze_action) { err.append("pencil_action") }
        return err
    }

    private static func sanitized(_ input: CustomPenCasePayload) -> CustomPenCasePayload {
        var out = input
        out.schema_version = max(out.schema_version, 1)
        out.max_slots = UInt8(min(max(Int(out.max_slots), 1), hardMaxSlots))
        out.global_stability = min(out.global_stability, 10)
        var seen = Set<String>()
        var clean = out.slots.prefix(Int(out.max_slots)).map { sanitizeSlot($0, seen: &seen) }
        if !clean.contains(where: { isWritingPen($0) }) {
            let fallback = PenSlotKind.fountain.makeDefaultSlot(id: "slot-fountain-black")
            if clean.count >= Int(out.max_slots), !clean.isEmpty { clean.removeLast() }
            clean.insert(sanitizeSlot(fallback, seen: &seen), at: 0)
        }
        out.slots = clean
        if !clean.contains(where: { $0.slot_id == out.active_slot_id }) { out.active_slot_id = clean[0].slot_id }
        if !(out.previous_writing_slot_id.map { id in clean.contains { $0.slot_id == id } } ?? false) { out.previous_writing_slot_id = clean.first(where: { isWritingPen($0) })?.slot_id }
        return out
    }

    private static func sanitizeSlot(_ raw: PenSlotPayload, seen: inout Set<String>) -> PenSlotPayload {
        let kind = PenSlotKind(rawValue: raw.tool_kind) ?? .fountain
        var s = raw; s.tool_kind = kind.rawValue
        var id = s.slot_id.trimmingCharacters(in: .whitespacesAndNewlines)
        if id.isEmpty || seen.contains(id) { id = "slot-\(kind.rawValue)-\(UUID().uuidString.lowercased())" }
        seen.insert(id); s.slot_id = id
        let d = kind.makeDefaultSlot(id: id)
        s.base_width_pt = fix(s.base_width_pt, d.base_width_pt, widthRange)
        s.quick_thickness_presets_pt = s.quick_thickness_presets_pt.count == 3 ? s.quick_thickness_presets_pt.enumerated().map { fix($1, d.quick_thickness_presets_pt[$0], widthRange) } : d.quick_thickness_presets_pt
        s.opacity = fix(s.opacity, d.opacity, 0...1); s.pressure_sensitivity = fix(s.pressure_sensitivity, d.pressure_sensitivity, 0...1)
        s.tip_sharpness = min(max(s.tip_sharpness, -100), 100); s.streamline = fix(s.streamline, d.streamline, 0...1)
        s.nib_angle_deg = fix(s.nib_angle_deg, d.nib_angle_deg, 0...180); s.highlighter_blend_mode = min(s.highlighter_blend_mode, 3)
        s.line_pattern = min(s.line_pattern, 5); s.pattern_spacing = fix(s.pattern_spacing, d.pattern_spacing, 0...1)
        s.pattern_amplitude = fix(s.pattern_amplitude, d.pattern_amplitude, 0...1); s.tape_mode = min(s.tape_mode, 2)
        s.laser_fade_duration_sec = fix(s.laser_fade_duration_sec, d.laser_fade_duration_sec, 0.5...5.0)
        return s
    }

    private static func sanitized(_ input: EraserPreferencesPayload) -> EraserPreferencesPayload {
        var out = input; out.schema_version = max(out.schema_version, 1)
        if EraserMode(rawValue: out.mode) == nil { out.mode = EraserMode.stroke.rawValue }
        out.radius_pt = fix(out.radius_pt, 18.0, eraserRadiusRange); out.hold_to_erase_sensitivity = min(out.hold_to_erase_sensitivity, 100)
        if !validDoubleTap.contains(out.pencil_double_tap_action) { out.pencil_double_tap_action = "switchEraser" }
        if !validSqueeze.contains(out.pencil_squeeze_action) { out.pencil_squeeze_action = "arcMenu" }
        return out
    }

    private func emitChange() {
        payload = Self.sanitized(payload); eraserPreferences = Self.sanitized(eraserPreferences)
        onChange?(PenCaseChange(payload: payload, activeSlot: activeSlot, eraserPreferences: eraserPreferences))
    }

    private func makeUniqueID(_ prefix: String) -> String {
        let existing = Set(payload.slots.map(\.slot_id))
        var id = "slot-\(prefix)-\(UUID().uuidString.lowercased().prefix(8))"
        while existing.contains(id) { id = "slot-\(prefix)-\(UUID().uuidString.lowercased())" }
        return id
    }

    private static func isWritingPen(_ s: PenSlotPayload) -> Bool { PenSlotKind(rawValue: s.tool_kind)?.isWritingPen ?? false }
    private static func ok(_ v: Float, _ r: ClosedRange<Float>) -> Bool { v.isFinite && r.contains(v) }
    private static func clamp(_ v: Float, _ r: ClosedRange<Float>) -> Float { min(max(v, r.lowerBound), r.upperBound) }
    private static func fix(_ v: Float, _ fb: Float, _ r: ClosedRange<Float>) -> Float { v.isFinite ? clamp(v, r) : fb }
}
