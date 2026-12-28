import SwiftUI

/// Contextual quick strip: 3 thickness circles + scrolling colors for pens; 3 sizes + 3 modes for eraser.
public struct QuickStripView: View {
    public let model: PenCaseModel
    public var accentTheme: InkAccentTheme
    public var showsGlassBackground: Bool
    public var allowedEraserModes: [EraserMode]
    public var onRequestThicknessPopover: ((Int, Float) -> Void)?
    public var onRequestAddColor: (() -> Void)?

    public init(
        model: PenCaseModel, accentTheme: InkAccentTheme = InkTheme.defaultAccent,
        showsGlassBackground: Bool = true, allowedEraserModes: [EraserMode] = EraserMode.allCases,
        onRequestThicknessPopover: ((Int, Float) -> Void)? = nil,
        onRequestAddColor: (() -> Void)? = nil
    ) {
        self.model = model; self.accentTheme = accentTheme; self.showsGlassBackground = showsGlassBackground
        self.allowedEraserModes = allowedEraserModes
        self.onRequestThicknessPopover = onRequestThicknessPopover; self.onRequestAddColor = onRequestAddColor
    }

    public var body: some View {
        let content = HStack(spacing: 6) {
            if model.isEraserActive {
                QuickThicknessStripView(model: model, accentTheme: accentTheme, onRequestThicknessPopover: onRequestThicknessPopover)
                Rectangle().fill(InkTheme.dividerSubtle).frame(width: 0.5, height: 26)
                QuickEraserModeStripView(model: model, accentTheme: accentTheme, allowedModes: allowedEraserModes)
            } else if model.activeKind.supportsColorStrip {
                QuickThicknessStripView(model: model, accentTheme: accentTheme, onRequestThicknessPopover: onRequestThicknessPopover)
                Rectangle().fill(InkTheme.dividerSubtle).frame(width: 0.5, height: 26)
                QuickColorStripView(model: model, accentTheme: accentTheme, onRequestAddColor: onRequestAddColor)
            } else {
                Text(model.displayTitle(for: model.activeSlot)).font(.subheadline.weight(.medium))
                    .foregroundStyle(InkTheme.textSecondary).padding(.horizontal, 12).frame(minHeight: InkTheme.HIG.minimumTapTarget)
            }
        }
        .padding(.horizontal, 8).padding(.vertical, 4)

        if showsGlassBackground {
            content.inkGlassPanelSurface(cornerRadius: InkTheme.Radius.floatingOverlay).shadow(color: Color.black.opacity(0.08), radius: 10, x: 0, y: 3)
        } else { content }
    }
}

/// 3 thickness preset circles for the active pen (or 3 size circles for the eraser).
public struct QuickThicknessStripView: View {
    public let model: PenCaseModel
    public var accentTheme: InkAccentTheme
    public var onRequestThicknessPopover: ((Int, Float) -> Void)?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    public init(model: PenCaseModel, accentTheme: InkAccentTheme = InkTheme.defaultAccent, onRequestThicknessPopover: ((Int, Float) -> Void)? = nil) {
        self.model = model; self.accentTheme = accentTheme; self.onRequestThicknessPopover = onRequestThicknessPopover
    }

    public var body: some View {
        let presets = Array(model.activeSlot.quick_thickness_presets_pt.prefix(3))
        let current = model.isEraserActive ? model.eraserPreferences.radius_pt : model.activeSlot.base_width_pt
        let dotSizes: [CGFloat] = [6, 10, 15], accent = accentTheme.override.primaryColor

        HStack(spacing: 2) {
            preparedToolItems(Array(presets.enumerated()), id: \.offset) { idx, widthPt in
                let selected = abs(current - widthPt) < 0.05
                let dot = idx < dotSizes.count ? dotSizes[idx] : 10
                Button {
                    if selected { onRequestThicknessPopover?(idx, widthPt) }
                    else if model.isEraserActive { model.setEraserRadius(widthPt) }
                    else { model.setThickness(widthPt) }
                } label: {
                    VStack(spacing: 2) {
                        ZStack {
                            Circle().fill(selected ? accentTheme.override.tintFillColor : InkTheme.surfaceElevated)
                                .overlay(Circle().strokeBorder(selected ? accent : InkTheme.dividerStrong, lineWidth: selected ? 2.0 : 0.8))
                                .frame(width: 30, height: 30)
                            Circle().fill(selected ? accent : InkTheme.textPrimary).frame(width: dot, height: dot)
                        }
                        Text(Self.formatPt(widthPt)).font(.caption2.monospacedDigit().weight(selected ? .bold : .regular))
                            .foregroundStyle(selected ? InkTheme.textPrimary : InkTheme.textSecondary).lineLimit(1)
                    }
                    .inkMinimumTapTarget()
                }
                .buttonStyle(.plain)
                .animation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion), value: selected)
                .accessibilityLabel("\(model.isEraserActive ? "Eraser size" : "Thickness") \(Self.formatPt(widthPt)) points, \(selected ? "Selected" : "Not selected")")
                .accessibilityAddTraits(selected ? [.isButton, .isSelected] : [.isButton])
                .accessibilityIdentifier("quickStrip.thickness.\(idx)")
            }
        }
    }
    private static func formatPt(_ v: Float) -> String { v.truncatingRemainder(dividingBy: 1) == 0 ? "\(Int(v))" : String(format: "%.1f", v) }
}

/// Scrolling color swatch strip for the active pen slot.
public struct QuickColorStripView: View {
    public let model: PenCaseModel
    public var accentTheme: InkAccentTheme
    public var onRequestAddColor: (() -> Void)?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    public init(model: PenCaseModel, accentTheme: InkAccentTheme = InkTheme.defaultAccent, onRequestAddColor: (() -> Void)? = nil) {
        self.model = model; self.accentTheme = accentTheme; self.onRequestAddColor = onRequestAddColor
    }

    public var body: some View {
        ViewThatFits(in: .horizontal) {
            swatchRow
            ScrollView(.horizontal, showsIndicators: false) { swatchRow }
        }
    }

    private var swatchRow: some View {
        let activePacked = model.activeSlot.rgba_packed, accent = accentTheme.override.primaryColor
        return HStack(spacing: 2) {
            preparedToolItems(Array(model.activeQuickColors.enumerated()), id: \.offset) { idx, packed in
                let selected = packed == activePacked
                Button { model.setColor(rgbaPacked: packed) } label: {
                    ZStack {
                        if selected { Circle().strokeBorder(accent, lineWidth: 2.2).frame(width: 34, height: 34) }
                        if InkPackedColor.unpack(packed).alpha < 0.96 { checkerboardDisc.frame(width: 26, height: 26) }
                        Circle().fill(InkPackedColor.color(from: packed))
                            .overlay(Circle().strokeBorder(InkTheme.dividerStrong, lineWidth: 0.75)).frame(width: 26, height: 26)
                        if selected {
                            Image(systemName: "checkmark").font(.system(size: 11, weight: .bold))
                                .foregroundStyle(InkPackedColor.isLightColor(packed) ? Color.black : Color.white)
                        }
                    }
                    .inkMinimumTapTarget()
                }
                .buttonStyle(.plain)
                .animation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion), value: selected)
                .accessibilityLabel("\(InkPackedColor.accessibleName(for: packed)), \(selected ? "Selected" : "Not selected")")
                .accessibilityAddTraits(selected ? [.isButton, .isSelected] : [.isButton])
                .accessibilityIdentifier("quickStrip.color.\(idx)")
            }
            if let onRequestAddColor {
                Button(action: onRequestAddColor) {
                    Image(systemName: "plus.circle").font(.system(size: 18, weight: .medium)).foregroundStyle(InkTheme.textSecondary).inkMinimumTapTarget()
                }
                .buttonStyle(.plain).accessibilityLabel("Add color").accessibilityIdentifier("quickStrip.color.add")
            }
        }
        .padding(.horizontal, 2)
    }

    private var checkerboardDisc: some View {
        Canvas(renderer: Self.drawCheckerboard)
            .background(InkTheme.surfaceElevated).clipShape(Circle())
    }

    private nonisolated static func drawCheckerboard(_ ctx: inout GraphicsContext, _ size: CGSize) {
        for r in 0..<6 {
            for c in 0..<6 where (r + c).isMultiple(of: 2) {
                ctx.fill(
                    Path(CGRect(x: CGFloat(c) * 5.2, y: CGFloat(r) * 5.2, width: 5.2, height: 5.2)),
                    with: .color(Color.gray.opacity(0.28))
                )
            }
        }
    }
}

/// Contract eraser modes shown when eraser is active.
public struct QuickEraserModeStripView: View {
    public let model: PenCaseModel
    public var accentTheme: InkAccentTheme
    public var allowedModes: [EraserMode]
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    public init(model: PenCaseModel, accentTheme: InkAccentTheme = InkTheme.defaultAccent, allowedModes: [EraserMode] = EraserMode.allCases) {
        self.model = model; self.accentTheme = accentTheme; self.allowedModes = allowedModes
    }

    public var body: some View {
        ViewThatFits(in: .horizontal) {
            modeRow
            ScrollView(.horizontal, showsIndicators: false) { modeRow }
        }
    }

    private var modeRow: some View {
        let active = model.activeEraserMode, accent = accentTheme.override.primaryColor
        return HStack(spacing: 6) {
            preparedToolItems(allowedModes, id: \.id) { mode in
                let selected = mode == active
                Button { model.setEraserMode(mode) } label: {
                    HStack(spacing: 5) {
                        Image(systemName: mode.symbolName).font(.caption.weight(.semibold))
                        Text(mode.title).font(.caption.weight(selected ? .bold : .medium)).lineLimit(1)
                        if selected { Image(systemName: "checkmark").font(.caption2.weight(.bold)) }
                    }
                    .foregroundStyle(selected ? accent : InkTheme.textPrimary).padding(.horizontal, 10)
                    .frame(minWidth: InkTheme.HIG.minimumTapTarget, minHeight: InkTheme.HIG.minimumTapTarget)
                    .background(Capsule().fill(selected ? accentTheme.override.tintFillColor : InkTheme.surfaceElevated))
                    .overlay(Capsule().strokeBorder(selected ? accent : InkTheme.dividerStrong, lineWidth: selected ? 1.8 : 0.8))
                    .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .animation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion), value: selected)
                .accessibilityLabel("\(mode.title) eraser mode, \(selected ? "Selected" : "Not selected")")
                .accessibilityAddTraits(selected ? [.isButton, .isSelected] : [.isButton])
                .accessibilityIdentifier("quickStrip.eraserMode.\(mode.rawValue)")
            }
        }
        .padding(.horizontal, 2)
    }
}
