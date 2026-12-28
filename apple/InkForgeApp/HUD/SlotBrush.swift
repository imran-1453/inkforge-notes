import Foundation
import InkCoreFFI

/// Deterministic bipolar `tip_sharpness` projection (`docs/CONTRACTS.md` section 2.5).
public struct TipSharpnessMapping: Equatable, Sendable {
    public let nibThin: Float
    public let minWidthMul: Float
    public let maxWidthMul: Float
}

/// Converts a pen slot plus pen-case `global_stability` into hot-path `BrushConfigC`.
/// Shared by the live editor and `BrushPreviewCanvas` so both draw the exact same ink.
public enum SlotBrush: Sendable {
    public static let minEngineWidthPt: Float = 0.2
    public static let maxEngineWidthPt: Float = 60.0

    public enum FlagBit {
        public static let straightSnap: UInt32 = 1 << 0
        public static let nonBuildup: UInt32 = 1 << 1
        public static let pressureCone8575: UInt32 = 1 << 2
        public static let highlighterBlendShift: UInt32 = 3
        public static let linePatternShift: UInt32 = 5
        public static let tapeModeShift: UInt32 = 8
        public static let laserTail: UInt32 = 1 << 10
        public static let horizontalLock: UInt32 = 1 << 11
        public static let autoDeselectHint: UInt32 = 1 << 12
        public static let definedMask: UInt32 = 0x1FFF
    }

    /// Maps bipolar `tip_sharpness` (`-100...100`) using the `docs/CONTRACTS.md` section 2.5 formulas.
    public static func mapTipSharpness(_ sharpness: Int8) -> TipSharpnessMapping {
        let s = clamp(Float(sharpness) / 100.0, -1.0...1.0)
        return TipSharpnessMapping(
            nibThin: clamp(0.60 - 0.35 * s, 0.25...0.95),
            minWidthMul: clamp(0.40 - 0.20 * s, 0.20...0.60),
            maxWidthMul: clamp(2.02 + 0.38 * s, 1.64...2.40)
        )
    }

    /// Combines slot `streamline` (`0...1`) with `globalStability` (`0...10`); stability 0 keeps `streamline`.
    public static func effectiveStreamline(slotStreamline: Float, globalStability: UInt8) -> Float {
        let base = sanitize(slotStreamline, fallback: 0.25, range: 0.0...1.0)
        let stability = Float(min(globalStability, 10)) / 10.0
        return clamp(base + (1.0 - base) * stability, 0.0...1.0)
    }

    /// Strips alpha from `rgbaPacked` so `BrushConfigC.opacity` applies transparency once in Rust and Metal.
    public static func opaqueColorPacked(from rgbaPacked: UInt32) -> UInt32 {
        let alphaByte = (rgbaPacked >> 24) & 0xFF
        if alphaByte == 0 { return 0 }
        if alphaByte == 0xFF { return rgbaPacked }
        let c = InkPackedColor.unpack(rgbaPacked)
        return InkPackedColor.pack(red: c.red, green: c.green, blue: c.blue, alpha: 1.0)
    }

    /// Returns `BrushConfigC` for a brush slot, or `nil` for non-brush tools (`eraser`, `lasso`, `ruler`).
    public static func brushConfig(
        for slot: PenSlotPayload,
        globalStability: UInt8 = 0,
        autoDeselectHint: Bool = false
    ) -> BrushConfigC? {
        guard let kind = PenSlotKind(rawValue: slot.tool_kind), let p = profile(for: kind) else { return nil }
        let mapped = mapTipSharpness(slot.tip_sharpness)
        let nibAngleRad = sanitize(slot.nib_angle_deg, fallback: 90.0, range: 0.0...180.0) * (.pi / 180.0)
        let flags = encodeFlags(for: slot, kind: kind, profile: p, autoDeselectHint: autoDeselectHint)
        return BrushConfigC(
            brush_kind: p.brushKind,
            width_source: p.widthSource,
            nib_rule: p.nibRule,
            rotation_mode: p.rotationMode,
            base_width: sanitize(slot.base_width_pt, fallback: 2.5, range: minEngineWidthPt...maxEngineWidthPt),
            min_width_mul: p.isDynamic ? mapped.minWidthMul : 1.0,
            max_width_mul: p.isDynamic ? mapped.maxWidthMul : 1.0,
            nib_angle_rad: nibAngleRad,
            nib_thin: mapped.nibThin,
            streamline: effectiveStreamline(slotStreamline: slot.streamline, globalStability: globalStability),
            opacity: sanitize(slot.opacity, fallback: 1.0, range: 0.0...1.0),
            rgba_packed: opaqueColorPacked(from: slot.rgba_packed),
            stamp_spacing: p.stampSpacing,
            flags: flags & FlagBit.definedMask,
            reserved: 0
        )
    }

    /// Maps `EraserPreferencesPayload` to the live editor's `InkEraser` config.
    public static func eraser(from prefs: EraserPreferencesPayload) -> InkEraser {
        let mode: InkEraser.Mode
        if prefs.erase_highlighter_only {
            mode = .wholeHighlighterStrokes
        } else if prefs.mode == EraserMode.precision.rawValue {
            mode = .partsOfStrokes
        } else {
            mode = .wholeStrokes
        }
        return InkEraser(mode: mode, radius: sanitize(prefs.radius_pt, fallback: 18.0, range: PenCaseModel.eraserRadiusRange))
    }

    private struct KindProfile {
        let brushKind: UInt8
        let widthSource: UInt8
        let nibRule: UInt8
        let rotationMode: UInt8
        let isDynamic: Bool
        let nonBuildup: Bool
        let pressureCone: Bool
        let stampSpacing: Float
    }

    private static func profile(for kind: PenSlotKind) -> KindProfile? {
        switch kind {
        case .fountain: KindProfile(brushKind: 0, widthSource: 3, nibRule: 1, rotationMode: 0, isDynamic: true, nonBuildup: false, pressureCone: true, stampSpacing: 0.18)
        case .ballpoint: KindProfile(brushKind: 1, widthSource: 0, nibRule: 0, rotationMode: 0, isDynamic: false, nonBuildup: false, pressureCone: false, stampSpacing: 0.18)
        case .technical: KindProfile(brushKind: 2, widthSource: 0, nibRule: 0, rotationMode: 0, isDynamic: false, nonBuildup: false, pressureCone: false, stampSpacing: 0.18)
        case .calligraphy: KindProfile(brushKind: 3, widthSource: 4, nibRule: 2, rotationMode: 0, isDynamic: true, nonBuildup: false, pressureCone: true, stampSpacing: 0.18)
        case .pencil: KindProfile(brushKind: 4, widthSource: 1, nibRule: 0, rotationMode: 1, isDynamic: true, nonBuildup: false, pressureCone: true, stampSpacing: 0.18)
        case .highlighter: KindProfile(brushKind: 5, widthSource: 0, nibRule: 0, rotationMode: 0, isDynamic: false, nonBuildup: true, pressureCone: false, stampSpacing: 0.18)
        case .watercolor: KindProfile(brushKind: 6, widthSource: 1, nibRule: 0, rotationMode: 4, isDynamic: true, nonBuildup: true, pressureCone: true, stampSpacing: 0.25)
        case .dashed: KindProfile(brushKind: 7, widthSource: 0, nibRule: 0, rotationMode: 0, isDynamic: false, nonBuildup: false, pressureCone: false, stampSpacing: 0.18)
        case .laser: KindProfile(brushKind: 8, widthSource: 0, nibRule: 0, rotationMode: 0, isDynamic: false, nonBuildup: false, pressureCone: false, stampSpacing: 0.18)
        case .maskingTape: KindProfile(brushKind: 9, widthSource: 0, nibRule: 0, rotationMode: 0, isDynamic: false, nonBuildup: false, pressureCone: false, stampSpacing: 0.18)
        case .eraser, .lasso, .ruler: nil
        }
    }

    private static func encodeFlags(for slot: PenSlotPayload, kind: PenSlotKind, profile: KindProfile, autoDeselectHint: Bool) -> UInt32 {
        var bits: UInt32 = 0
        if slot.straight_line_snap { bits |= FlagBit.straightSnap }
        if profile.nonBuildup { bits |= FlagBit.nonBuildup }
        if profile.pressureCone { bits |= FlagBit.pressureCone8575 }
        if kind == .highlighter { bits |= UInt32(min(slot.highlighter_blend_mode, 3)) << FlagBit.highlighterBlendShift }
        if kind == .ballpoint || kind == .technical || kind == .dashed {
            bits |= UInt32(min(slot.line_pattern, 5)) << FlagBit.linePatternShift
        }
        if kind == .maskingTape { bits |= UInt32(min(slot.tape_mode, 2)) << FlagBit.tapeModeShift }
        if kind == .laser && slot.laser_tail_enabled { bits |= FlagBit.laserTail }
        if kind == .technical && slot.horizontal_lock { bits |= FlagBit.horizontalLock }
        if autoDeselectHint { bits |= FlagBit.autoDeselectHint }
        return bits & FlagBit.definedMask
    }

    private static func clamp(_ value: Float, _ range: ClosedRange<Float>) -> Float {
        min(max(value, range.lowerBound), range.upperBound)
    }

    private static func sanitize(_ value: Float, fallback: Float, range: ClosedRange<Float>) -> Float {
        value.isFinite ? clamp(value, range) : clamp(fallback, range)
    }
}
