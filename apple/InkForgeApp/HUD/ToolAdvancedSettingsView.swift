import SwiftUI

/// Five writing-feel presets aligned with Rust `BrushFeelPreset` (`crates/ink-brushes/src/descriptor.rs`).
public enum CalligraphyFeelPreset: String, CaseIterable, Identifiable, Sendable {
    case classic, expressive, softRounded, creamyFlow, fineNib

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .classic: "Classic Balanced"
        case .expressive: "Expressive Nib"
        case .softRounded: "Soft Rounded"
        case .creamyFlow: "Creamy Flow"
        case .fineNib: "Fine Nib"
        }
    }

    public var tipSharpness: Int8 {
        switch self {
        case .classic: 35
        case .expressive: 70
        case .softRounded: -40
        case .creamyFlow: 0
        case .fineNib: 55
        }
    }

    public var streamline: Float {
        switch self {
        case .classic: 0.25
        case .expressive: 0.15
        case .softRounded: 0.35
        case .creamyFlow: 0.50
        case .fineNib: 0.20
        }
    }

    public var nibAngleDeg: Float {
        switch self {
        case .classic: 45
        case .expressive: 40
        case .softRounded: 90
        case .creamyFlow: 90
        case .fineNib: 60
        }
    }

    public var summary: String {
        let sign = tipSharpness > 0 ? "+" : ""
        return "Tip \(sign)\(tipSharpness) · Stream \(Int((streamline * 100).rounded()))% · \(Int(nibAngleDeg))°"
    }

    public func matches(_ slot: PenSlotPayload) -> Bool {
        slot.tip_sharpness == tipSharpness && abs(slot.streamline - streamline) < 0.01 && abs(slot.nib_angle_deg - nibAngleDeg) < 0.5
    }
}

/// In-place Advanced page: global stability (0...10), per-slot streamline (0...1), and calligraphy presets.
public struct ToolAdvancedSettingsView: View {
    public static let recommendedStability: UInt8 = 4

    public let model: PenCaseModel
    public let slotID: String?
    public var accentTheme: InkAccentTheme
    public var previewEngine: BrushPreviewEngine

    public init(model: PenCaseModel, slotID: String? = nil, accentTheme: InkAccentTheme = InkTheme.defaultAccent, previewEngine: BrushPreviewEngine = .shared) {
        self.model = model
        self.slotID = slotID
        self.accentTheme = accentTheme
        self.previewEngine = previewEngine
    }

    public var body: some View {
        let slot = slotID.flatMap { id in model.slots.first { $0.slot_id == id } } ?? model.activeSlot
        let kind = PenSlotKind(rawValue: slot.tool_kind) ?? .fountain
        let stability = model.payload.global_stability

        VStack(alignment: .leading, spacing: 14) {
            BrushPreviewCanvas(slot: slot, globalStability: stability, engine: previewEngine)
            VStack(alignment: .leading, spacing: 4) {
                ToolPrecisionSlider(
                    title: "Global Stability",
                    value: Binding(get: { Double(model.payload.global_stability) }, set: { _ = model.setGlobalStability(UInt8($0.rounded())) }),
                    in: 0...10, step: 1, formattedValue: "\(stability) / 10",
                    accessibilityIdentifierPrefix: "toolAdvanced.stability", accentTheme: accentTheme
                )
                HStack(spacing: 8) {
                    Text("Applies to all pens").font(.caption).foregroundStyle(InkTheme.textSecondary)
                    Spacer(minLength: 4)
                    Button { _ = model.setGlobalStability(Self.recommendedStability) } label: {
                        Text("Recommended (\(Self.recommendedStability))").font(.caption.weight(.semibold))
                            .foregroundStyle(accentTheme.override.primaryColor).inkMinimumTapTarget(alignment: .trailing)
                    }
                    .buttonStyle(.plain).disabled(stability == Self.recommendedStability)
                    .accessibilityLabel("Set stability to recommended value \(Self.recommendedStability)")
                    .accessibilityIdentifier("toolAdvanced.stability.recommended")
                }
            }
            Divider().overlay(InkTheme.dividerSubtle)
            ToolPrecisionSlider(
                title: "Streamline",
                value: Binding(get: { Double(slot.streamline * 100) }, set: { _ = model.setStreamline(Float($0 / 100.0), forSlot: slot.slot_id) }),
                in: 0...100, step: 1, formattedValue: "\(Int((slot.streamline * 100).rounded()))%",
                accessibilityIdentifierPrefix: "toolAdvanced.streamline", accentTheme: accentTheme
            )
            if kind == .fountain || kind == .calligraphy {
                Divider().overlay(InkTheme.dividerSubtle)
                presetsSection(for: slot)
            }
        }
        .accessibilityIdentifier("toolAdvanced.content")
    }

    private func presetsSection(for slot: PenSlotPayload) -> some View {
        let accent = accentTheme.override.primaryColor
        return VStack(alignment: .leading, spacing: 8) {
            Text("Calligraphy Presets").font(.subheadline.weight(.semibold)).foregroundStyle(InkTheme.textSecondary).accessibilityAddTraits(.isHeader)
            ForEach(CalligraphyFeelPreset.allCases) { preset in
                let selected = preset.matches(slot)
                Button {
                    _ = model.applyFeelPreset(tipSharpness: preset.tipSharpness, streamline: preset.streamline, nibAngleDeg: preset.nibAngleDeg, forSlot: slot.slot_id)
                } label: {
                    HStack(spacing: 8) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(preset.title).font(.subheadline.weight(selected ? .semibold : .medium)).foregroundStyle(selected ? accent : InkTheme.textPrimary)
                            Text(preset.summary).font(.caption.monospacedDigit()).foregroundStyle(InkTheme.textSecondary)
                        }
                        Spacer(minLength: 4)
                        if selected { Image(systemName: "checkmark").font(.caption.weight(.bold)).foregroundStyle(accent) }
                    }
                    .padding(.horizontal, 12).padding(.vertical, 8)
                    .frame(maxWidth: .infinity, minHeight: InkTheme.HIG.minimumTapTarget, alignment: .leading)
                    .toolChoiceSurface(selected: selected, accentTheme: accentTheme, strongBorder: false)
                }
                .buttonStyle(.plain).accessibilityLabel("\(preset.title), \(preset.summary)")
                .accessibilityAddTraits(selected ? [.isButton, .isSelected] : [.isButton])
                .accessibilityIdentifier("toolAdvanced.preset.\(preset.rawValue)")
            }
        }
    }
}
