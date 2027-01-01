import SwiftUI

/// Entry-point tool settings popover card (~300 pt) switching in place between main and advanced pages.
public struct ToolSettingsPopoverView: View {
    public let model: PenCaseModel
    public let slotID: String?
    public var accentTheme: InkAccentTheme
    public var previewEngine: BrushPreviewEngine
    public var onRequestColorPicker: (() -> Void)?
    public var onClearLayer: (() -> Void)?
    public var onSlotRemoved: (() -> Void)?
    @State private var page: ToolPopoverPage

    public init(
        model: PenCaseModel, slotID: String? = nil, accentTheme: InkAccentTheme = InkTheme.defaultAccent,
        previewEngine: BrushPreviewEngine = .shared, initialPage: ToolPopoverPage = .main,
        onRequestColorPicker: (() -> Void)? = nil, onClearLayer: (() -> Void)? = nil, onSlotRemoved: (() -> Void)? = nil
    ) {
        self.model = model
        self.slotID = slotID
        self.accentTheme = accentTheme
        self.previewEngine = previewEngine
        self._page = State(initialValue: initialPage)
        self.onRequestColorPicker = onRequestColorPicker
        self.onClearLayer = onClearLayer
        self.onSlotRemoved = onSlotRemoved
    }

    public var body: some View {
        let slot = slotID.flatMap { id in model.slots.first { $0.slot_id == id } } ?? model.activeSlot
        let kind = PenSlotKind(rawValue: slot.tool_kind) ?? .fountain
        let hasSettings = kind.isWritingPen || kind == .laser || kind == .eraser

        ToolPopoverShell(
            title: model.displayTitle(for: slot), showsAdvanced: kind.isWritingPen, page: $page,
            accentTheme: accentTheme, onReset: hasSettings ? { _ = model.resetSlot(id: slot.slot_id) } : nil
        ) {
            if kind.isWritingPen || kind == .laser {
                PenToolSettingsContent(
                    model: model, slot: slot, kind: kind, accentTheme: accentTheme,
                    previewEngine: previewEngine, onRequestColorPicker: onRequestColorPicker, onSlotRemoved: onSlotRemoved
                )
            } else if kind == .eraser {
                EraserToolSettingsContent(model: model, slot: slot, accentTheme: accentTheme, onClearLayer: onClearLayer, onSlotRemoved: onSlotRemoved)
            } else {
                ToolNoSettingsContent(model: model, slot: slot, onSlotRemoved: onSlotRemoved)
            }
        } advancedContent: {
            ToolAdvancedSettingsView(model: model, slotID: slot.slot_id, accentTheme: accentTheme, previewEngine: previewEngine)
        }
        .onChange(of: slot.slot_id) { _, _ in page = .main }
    }
}

/// Eraser popover page: Stroke/Precision/Lasso modes, size (4...120 pt), and canvas-wired toggles.
struct EraserToolSettingsContent: View {
    private static let supportedModes: [EraserMode] = EraserMode.allCases
    let model: PenCaseModel
    let slot: PenSlotPayload
    let accentTheme: InkAccentTheme
    let onClearLayer: (() -> Void)?
    let onSlotRemoved: (() -> Void)?
    @State private var confirmingClear = false

    var body: some View {
        let prefs = model.eraserPreferences
        let radiusText = prefs.radius_pt.truncatingRemainder(dividingBy: 1) == 0 ? "\(Int(prefs.radius_pt))" : String(format: "%.1f", prefs.radius_pt)
        VStack(alignment: .leading, spacing: 14) {
            modeSelector
            Divider().overlay(InkTheme.dividerSubtle)
            if model.activeEraserMode != .lasso {
                ToolPrecisionSlider(
                    title: "Eraser Size",
                    value: Binding(get: { Double(model.eraserPreferences.radius_pt) }, set: { _ = model.setEraserRadius(Float($0)) }),
                    in: Double(PenCaseModel.eraserRadiusRange.lowerBound)...Double(PenCaseModel.eraserRadiusRange.upperBound),
                    step: 1.0, formattedValue: "\(radiusText) pt",
                    accessibilityIdentifierPrefix: "toolPopup.eraserSize", accentTheme: accentTheme
                )
                Divider().overlay(InkTheme.dividerSubtle)
            }
            VStack(spacing: 4) {
                ToolToggleRow(title: "Auto-deselect", subtitle: "Return to last pen after one stroke", isOn: Binding(get: { model.eraserPreferences.auto_deselect_after_use }, set: { _ = model.setAutoDeselectAfterUse($0) }), accentTheme: accentTheme, identifier: "toolPopup.eraser.autoDeselect")
                ToolToggleRow(title: "Erase Highlighter Only", isOn: Binding(get: { model.eraserPreferences.erase_highlighter_only }, set: { _ = model.setEraseHighlighterOnly($0) }), accentTheme: accentTheme, identifier: "toolPopup.eraser.highlighterOnly")
                ToolToggleRow(title: "Hold-to-Erase", isOn: Binding(get: { model.eraserPreferences.hold_to_erase_enabled }, set: { _ = model.setHoldToEraseEnabled($0) }), accentTheme: accentTheme, identifier: "toolPopup.eraser.holdToErase")
                if prefs.hold_to_erase_enabled {
                    ToolPrecisionSlider(
                        title: "Hold Sensitivity",
                        value: Binding(get: { Double(model.eraserPreferences.hold_to_erase_sensitivity) }, set: { _ = model.setHoldToEraseSensitivity(UInt8($0.rounded())) }),
                        in: 0...100, step: 5, formattedValue: "\(prefs.hold_to_erase_sensitivity)%",
                        accessibilityIdentifierPrefix: "toolPopup.eraser.holdSensitivity", accentTheme: accentTheme
                    )
                }
            }
            if let onClearLayer {
                Divider().overlay(InkTheme.dividerSubtle)
                clearLayerControl(action: onClearLayer)
            }
            Divider().overlay(InkTheme.dividerSubtle)
            ToolRemoveButton(model: model, slot: slot, onSlotRemoved: onSlotRemoved)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("toolPopup.eraser")
    }

    private var modeSelector: some View {
        let active = model.activeEraserMode
        let accent = accentTheme.override.primaryColor
        return HStack(spacing: 8) {
            preparedToolItems(Self.supportedModes, id: \.id) { mode in
                let selected = mode == active
                Button { _ = model.setEraserMode(mode) } label: {
                    VStack(spacing: 4) {
                        Image(systemName: mode.symbolName).font(.body.weight(.semibold))
                        Text(mode.title).font(.caption.weight(selected ? .bold : .medium))
                    }
                    .foregroundStyle(selected ? accent : InkTheme.textPrimary)
                    .frame(maxWidth: .infinity, minHeight: 52).toolChoiceSurface(selected: selected, accentTheme: accentTheme)
                }
                .buttonStyle(.plain).accessibilityLabel("\(mode.title) eraser mode")
                .accessibilityAddTraits(selected ? [.isButton, .isSelected] : [.isButton])
                .accessibilityIdentifier("toolPopup.eraser.mode.\(mode.rawValue)")
            }
        }
    }

    @ViewBuilder
    private func clearLayerControl(action: @escaping () -> Void) -> some View {
        let shape = RoundedRectangle(cornerRadius: InkTheme.Radius.settingsGroup, style: .continuous)
        if confirmingClear {
            HStack(spacing: 8) {
                Button { confirmingClear = false } label: {
                    Text("Cancel").font(.subheadline.weight(.medium)).foregroundStyle(InkTheme.textPrimary)
                        .frame(maxWidth: .infinity, minHeight: InkTheme.HIG.minimumTapTarget).background(shape.fill(InkTheme.surfaceElevated))
                }
                .buttonStyle(.plain)
                Button(role: .destructive) {
                    confirmingClear = false
                    action()
                } label: {
                    Text("Clear Layer").font(.subheadline.weight(.semibold)).foregroundStyle(InkTheme.statusDestructive)
                        .frame(maxWidth: .infinity, minHeight: InkTheme.HIG.minimumTapTarget).background(shape.fill(InkTheme.surfaceElevated))
                }
                .buttonStyle(.plain).accessibilityIdentifier("toolPopup.eraser.clearLayer.confirm")
            }
        } else {
            Button { confirmingClear = true } label: {
                Label("Clear Current Layer", systemImage: "trash.slash").font(.subheadline.weight(.medium)).foregroundStyle(InkTheme.statusDestructive)
                    .frame(maxWidth: .infinity, minHeight: InkTheme.HIG.minimumTapTarget).background(shape.fill(InkTheme.surfaceElevated))
            }
            .buttonStyle(.plain).accessibilityIdentifier("toolPopup.eraser.clearLayer")
        }
    }
}

/// Short placeholder shown for tools without a settings page yet (`maskingTape`, `lasso`, `ruler`).
struct ToolNoSettingsContent: View {
    let model: PenCaseModel
    let slot: PenSlotPayload
    let onSlotRemoved: (() -> Void)?
    var body: some View {
        VStack(spacing: 14) {
            Label("No settings yet", systemImage: "slider.horizontal.3").font(.subheadline).foregroundStyle(InkTheme.textSecondary)
                .frame(maxWidth: .infinity).padding(.vertical, 22)
            Divider().overlay(InkTheme.dividerSubtle)
            ToolRemoveButton(model: model, slot: slot, onSlotRemoved: onSlotRemoved)
        }
        .accessibilityIdentifier("toolPopup.noSettings")
    }
}

/// Destructive slot removal button enforcing the minimum-1-writing-pen guard.
struct ToolRemoveButton: View {
    let model: PenCaseModel
    let slot: PenSlotPayload
    let onSlotRemoved: (() -> Void)?
    var body: some View {
        let canRemove = model.canRemoveSlot(id: slot.slot_id)
        Button(role: .destructive) { if model.removeSlot(id: slot.slot_id) { onSlotRemoved?() } } label: {
            Label("Remove Tool", systemImage: "trash").font(.subheadline.weight(.medium))
                .foregroundStyle(canRemove ? InkTheme.statusDestructive : InkTheme.textTertiary)
                .frame(maxWidth: .infinity, minHeight: InkTheme.HIG.minimumTapTarget)
                .background(RoundedRectangle(cornerRadius: InkTheme.Radius.settingsGroup, style: .continuous).fill(InkTheme.surfaceElevated))
        }
        .buttonStyle(.plain).disabled(!canRemove).accessibilityLabel("Remove \(model.displayTitle(for: slot))")
        .accessibilityHint(canRemove ? "Removes this slot from the pen case" : "Cannot remove the last writing pen")
        .accessibilityIdentifier("toolPopup.remove")
    }
}
