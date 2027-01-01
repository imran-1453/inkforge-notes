import SwiftUI

/// Canvas-wired `LINE_PATTERN` choices (`BrushConfigC.flags` bits 5...7).
enum ToolLinePatternOption: UInt8, CaseIterable, Identifiable {
    case solid = 0, dotted = 1, dashed = 2, wave = 3, zigZag = 4, double = 5
    var id: UInt8 { rawValue }
    var title: String {
        switch self {
        case .solid: "Solid"
        case .dotted: "Dotted"
        case .dashed: "Dashed"
        case .wave: "Wave"
        case .zigZag: "Zig-Zag"
        case .double: "Double"
        }
    }
    static let ballpointModes: [ToolLinePatternOption] = [.solid, .dotted, .dashed]
}

/// Settings page for the 8 writing pen kinds; only controls wired to the canvas appear.
struct PenToolSettingsContent: View {
    let model: PenCaseModel
    let slot: PenSlotPayload
    let kind: PenSlotKind
    let accentTheme: InkAccentTheme
    let previewEngine: BrushPreviewEngine
    let onRequestColorPicker: (() -> Void)?
    let onSlotRemoved: (() -> Void)?

    var body: some View {
        let widthStep: Double = (kind == .highlighter || kind == .watercolor) ? 0.5 : 0.1
        VStack(alignment: .leading, spacing: 14) {
            if kind == .laser {
                LaserPreview(slot: slot)
            } else {
                BrushPreviewCanvas(slot: slot, globalStability: model.payload.global_stability, engine: previewEngine)
            }
            ToolPrecisionSlider(
                title: "Thickness",
                value: Binding(get: { Double(slot.base_width_pt) }, set: { _ = model.setThickness(Float($0), forSlot: slot.slot_id) }),
                in: kind == .laser ? 2...14 : Double(PenCaseModel.widthRange.lowerBound)...Double(PenCaseModel.widthRange.upperBound),
                step: widthStep, formattedValue: String(format: "%.1f pt", slot.base_width_pt),
                accessibilityIdentifierPrefix: "toolPopup.thickness", accentTheme: accentTheme
            )
            if kind == .laser {
                laserControls
            } else {
                ToolPrecisionSlider(
                    title: "Opacity",
                    value: Binding(get: { Double(slot.opacity * 100) }, set: { _ = model.setOpacity(Float($0 / 100.0), forSlot: slot.slot_id) }),
                    in: 0...100, step: 1, formattedValue: "\(Int((slot.opacity * 100).rounded()))%",
                    accessibilityIdentifierPrefix: "toolPopup.opacity", accentTheme: accentTheme
                )
            }
            kindSpecificControls
            Divider().overlay(InkTheme.dividerSubtle)
            colorSection
            Divider().overlay(InkTheme.dividerSubtle)
            ToolRemoveButton(model: model, slot: slot, onSlotRemoved: onSlotRemoved)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("toolPopup.pen.\(kind.rawValue)")
    }

    @ViewBuilder
    private var kindSpecificControls: some View {
        switch kind {
        case .fountain, .calligraphy:
            let sharpSign = slot.tip_sharpness > 0 ? "+" : ""
            Divider().overlay(InkTheme.dividerSubtle)
            ToolPrecisionSlider(
                title: "Tip Sharpness",
                value: Binding(get: { Double(slot.tip_sharpness) }, set: { _ = model.setTipSharpness(Int8($0.rounded()), forSlot: slot.slot_id) }),
                in: -100...100, step: 5, formattedValue: "\(sharpSign)\(slot.tip_sharpness)",
                accessibilityIdentifierPrefix: "toolPopup.tipSharpness", accentTheme: accentTheme
            )
            ToolPrecisionSlider(
                title: "Nib Angle",
                value: Binding(get: { Double(slot.nib_angle_deg) }, set: { _ = model.setNibAngle(Float($0), forSlot: slot.slot_id) }),
                in: 0...180, step: 5, formattedValue: "\(Int(slot.nib_angle_deg.rounded()))°",
                accessibilityIdentifierPrefix: "toolPopup.nibAngle", accentTheme: accentTheme
            )
            ToolToggleRow(title: "Follow Barrel Roll", subtitle: "Apple Pencil Pro nib rotation", isOn: Binding(get: { slot.follow_barrel_roll }, set: { _ = model.setFollowBarrelRoll($0, forSlot: slot.slot_id) }), accentTheme: accentTheme, identifier: "toolPopup.barrelRoll")
        case .ballpoint:
            Divider().overlay(InkTheme.dividerSubtle)
            patternPicker(title: "Line Style", options: ToolLinePatternOption.ballpointModes)
        case .highlighter:
            Divider().overlay(InkTheme.dividerSubtle)
            straightSnapToggle
        case .technical:
            Divider().overlay(InkTheme.dividerSubtle)
            patternPicker(title: "Line Pattern", options: ToolLinePatternOption.allCases)
            ToolToggleRow(title: "Horizontal Lock", isOn: Binding(get: { slot.horizontal_lock }, set: { _ = model.setHorizontalLock($0, forSlot: slot.slot_id) }), accentTheme: accentTheme, identifier: "toolPopup.horizontalLock")
            straightSnapToggle
        case .dashed:
            Divider().overlay(InkTheme.dividerSubtle)
            patternPicker(title: "Line Pattern", options: ToolLinePatternOption.allCases)
            straightSnapToggle
        case .pencil, .watercolor, .laser, .maskingTape, .eraser, .lasso, .ruler:
            EmptyView()
        }
    }

    private var straightSnapToggle: some View {
        ToolToggleRow(title: "Draw in Straight Line", isOn: Binding(get: { slot.straight_line_snap }, set: { _ = model.setStraightLineSnap($0, forSlot: slot.slot_id) }), accentTheme: accentTheme, identifier: "toolPopup.straightSnap")
    }

    private func patternPicker(title: String, options: [ToolLinePatternOption]) -> some View {
        let accent = accentTheme.override.primaryColor
        return VStack(alignment: .leading, spacing: 8) {
            Text(title).font(.subheadline.weight(.medium)).foregroundStyle(InkTheme.textPrimary)
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 76), spacing: 6)], spacing: 6) {
                preparedToolItems(options, id: \.id) { option in
                    let selected = slot.line_pattern == option.rawValue
                    Button { _ = model.setLinePattern(option.rawValue, forSlot: slot.slot_id) } label: {
                        Text(option.title).font(.caption.weight(selected ? .bold : .medium))
                            .foregroundStyle(selected ? accent : InkTheme.textPrimary)
                            .frame(maxWidth: .infinity, minHeight: InkTheme.HIG.minimumTapTarget)
                            .toolChoiceSurface(selected: selected, accentTheme: accentTheme)
                    }
                    .buttonStyle(.plain).accessibilityLabel("\(option.title) line pattern")
                    .accessibilityAddTraits(selected ? [.isButton, .isSelected] : [.isButton])
                    .accessibilityIdentifier("toolPopup.pattern.\(option.rawValue)")
                }
            }
        }
    }

    @ViewBuilder
    private var laserControls: some View {
        let tail = slot.laser_tail_enabled
        HStack(spacing: 8) {
            preparedToolItems([false, true], id: \.self) { enabled in
                Button {
                    model.setLaserTail(enabled, forSlot: slot.slot_id)
                } label: {
                    Text(enabled ? "Tail" : "Dot").font(.body.weight(.medium))
                        .frame(maxWidth: .infinity, minHeight: InkTheme.HIG.minimumTapTarget)
                        .toolChoiceSurface(selected: enabled == tail, accentTheme: accentTheme)
                }
                .buttonStyle(.plain)
                .accessibilityLabel(enabled ? "Laser tail" : "Laser dot")
                .accessibilityAddTraits(enabled == tail ? [.isButton, .isSelected] : [.isButton])
                .accessibilityIdentifier(enabled ? "toolPopup.laser.tail" : "toolPopup.laser.dot")
            }
        }
        if tail {
            ToolPrecisionSlider(
                title: "Fade Duration",
                value: Binding(get: { Double(slot.laser_fade_duration_sec) },
                               set: { model.setLaserFade(Float($0), forSlot: slot.slot_id) }),
                in: 0.5...5, step: 0.1, formattedValue: String(format: "%.1f s", slot.laser_fade_duration_sec),
                accessibilityIdentifierPrefix: "toolPopup.laser.fade", accentTheme: accentTheme
            )
        }
    }

    private var colorSection: some View {
        let swatches = model.quickColorsByTool[slot.tool_kind] ?? PenCaseModel.defaultQuickColorsByTool()[slot.tool_kind] ?? []
        let accent = accentTheme.override.primaryColor
        return VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text("Color").font(.subheadline.weight(.medium)).foregroundStyle(InkTheme.textPrimary)
                Spacer(minLength: 8)
                if let onRequestColorPicker {
                    Button(action: onRequestColorPicker) {
                        Label("Custom", systemImage: "eyedropper").font(.caption.weight(.semibold))
                            .foregroundStyle(accent).inkMinimumTapTarget(alignment: .trailing)
                    }
                    .buttonStyle(.plain).accessibilityLabel("Open color picker").accessibilityIdentifier("toolPopup.color.picker")
                }
            }
            LazyVGrid(columns: [GridItem(.adaptive(minimum: InkTheme.HIG.minimumTapTarget), spacing: 2)], spacing: 4) {
                preparedToolItems(Array(swatches.prefix(12).enumerated()), id: \.offset) { idx, packed in
                    let selected = packed == slot.rgba_packed
                    Button { _ = model.setColor(rgbaPacked: packed, forSlot: slot.slot_id) } label: {
                        ZStack {
                            if selected { Circle().strokeBorder(accent, lineWidth: 2).frame(width: 34, height: 34) }
                            Circle().fill(InkTheme.paperPureWhite.color).frame(width: 26, height: 26)
                            Circle().fill(InkPackedColor.color(from: packed))
                                .overlay(Circle().strokeBorder(InkTheme.dividerStrong, lineWidth: 0.75)).frame(width: 26, height: 26)
                            if selected {
                                Image(systemName: "checkmark").font(.system(size: 11, weight: .bold))
                                    .foregroundStyle(InkPackedColor.isLightColor(packed) ? Color.black : Color.white)
                            }
                        }
                        .inkMinimumTapTarget()
                    }
                    .buttonStyle(.plain).accessibilityLabel(InkPackedColor.accessibleName(for: packed))
                    .accessibilityAddTraits(selected ? [.isButton, .isSelected] : [.isButton])
                    .accessibilityIdentifier("toolPopup.color.\(idx)")
                }
            }
        }
    }
}

private struct LaserPreview: View {
    let slot: PenSlotPayload

    var body: some View {
        let color = InkPackedColor.color(from: slot.rgba_packed)
        let width = CGFloat(slot.base_width_pt)
        let duration = Double(slot.laser_fade_duration_sec)
        let tail = slot.laser_tail_enabled
        TimelineView(.animation(minimumInterval: 1.0 / 30)) { tick in
            let phase = tick.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: duration) / duration
            ZStack {
                if tail {
                    Capsule().fill(LinearGradient(colors: [color.opacity(0), color], startPoint: .leading, endPoint: .trailing))
                        .frame(width: 144, height: width).offset(x: -72)
                }
                Circle().fill(InkTheme.paperPureWhite.color).frame(width: width, height: width)
                    .overlay(Circle().stroke(color, lineWidth: width / 2))
            }
            .offset(x: tail ? 72 : 0)
            .shadow(color: color, radius: width)
            .opacity(1 - phase)
        }
        .frame(maxWidth: .infinity, minHeight: 66)
        .background(InkTheme.surfaceGrouped, in: RoundedRectangle(cornerRadius: InkTheme.Radius.settingsGroup))
        .accessibilityHidden(true)
    }
}
