import SwiftUI

struct PickerColor {
    var hue: Double
    var saturation: Double
    var brightness: Double
    var opacity: Double

    init(packed: UInt32) {
        let rgba = InkPackedColor.unpack(packed)
        self.init(red: rgba.red, green: rgba.green, blue: rgba.blue, opacity: rgba.alpha)
    }

    init?(hex: String) {
        let text = hex.trimmingCharacters(in: .whitespacesAndNewlines)
        let digits = text.hasPrefix("#") ? text.dropFirst() : text[...]
        guard digits.utf8.count == 6 || digits.utf8.count == 8,
              digits.utf8.allSatisfy({ (48...57).contains($0) || (65...70).contains($0) || (97...102).contains($0) }),
              let value = UInt32(digits, radix: 16) else { return nil }
        let rgba = digits.utf8.count == 8 ? value : (value << 8) | 255
        self.init(red: Double(rgba >> 24) / 255, green: Double((rgba >> 16) & 255) / 255,
                  blue: Double((rgba >> 8) & 255) / 255, opacity: Double(rgba & 255) / 255)
    }

    private init(red: Double, green: Double, blue: Double, opacity: Double) {
        let peak = max(red, green, blue)
        let spread = peak - min(red, green, blue)
        self.brightness = peak
        self.opacity = opacity
        saturation = peak > 0 ? spread / peak : 0
        if spread == 0 { hue = 0 }
        else if peak == red { hue = ((green - blue) / spread + (green < blue ? 6 : 0)) / 6 }
        else if peak == green { hue = ((blue - red) / spread + 2) / 6 }
        else { hue = ((red - green) / spread + 4) / 6 }
    }

    private var rgb: (Double, Double, Double) {
        func channel(_ offset: Double) -> Double {
            let sector = (offset + hue * 6).truncatingRemainder(dividingBy: 6)
            return brightness * (1 - saturation * max(0, min(sector, 4 - sector, 1)))
        }
        return (channel(5), channel(3), channel(1))
    }

    var packed: UInt32 {
        let (r, g, b) = rgb
        return InkPackedColor.pack(red: r, green: g, blue: b, alpha: opacity)
    }

    var hex: String {
        let (r, g, b) = rgb
        func byte(_ component: Double) -> Int { Int((component * 255).rounded()) }
        let alpha = byte(opacity)
        let base = String(format: "#%02X%02X%02X", byte(r), byte(g), byte(b))
        return alpha == 255 ? base : base + String(format: "%02X", alpha)
    }
}

public struct ColorPickerSheet: View {
    public enum Mode: String, CaseIterable { case swatches = "Swatches", custom = "Custom" }

    private let model: ToolPaletteModel
    private let tool: PenSlotKind
    @Binding private var color: UInt32
    private let onManagePalettes: (() -> Void)?
    private let onRequestEyedropper: (() -> Void)?
    @State private var mode: Mode
    @State private var draft: PickerColor
    @State private var hex: String
    @State private var invalidHex = false
    @State private var page = 0
    private let pageSize = 12

    public init(model: ToolPaletteModel, tool: PenSlotKind, color: Binding<UInt32>, initialMode: Mode = .swatches,
                onManagePalettes: (() -> Void)? = nil, onRequestEyedropper: (() -> Void)? = nil) {
        self.model = model
        self.tool = tool
        self._color = color
        self.onManagePalettes = onManagePalettes
        self.onRequestEyedropper = onRequestEyedropper
        let initial = PickerColor(packed: color.wrappedValue)
        _mode = State(initialValue: initialMode)
        _draft = State(initialValue: initial)
        _hex = State(initialValue: initial.hex)
    }

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 6) { modeActions }.fixedSize(horizontal: true, vertical: false)
                    VStack(alignment: .leading, spacing: 0) { modeActions }
                }
                if mode == .swatches { swatches } else { custom }
                Button { model.addColor(color, for: tool) } label: {
                    Label("Add to Palette", systemImage: "plus").inkMinimumTapTarget(alignment: .leading)
                }
                .disabled(model.activePalette(for: tool).map { $0.swatches_rgba_packed.count >= ToolPaletteModel.maxSwatches } ?? true)
                if !model.library.recent_colors_rgba_packed.isEmpty {
                    Text("Recent Colors").font(.subheadline).foregroundStyle(InkTheme.textSecondary)
                    LazyVGrid(columns: columns, spacing: 0) {
                        preparedToolItems(model.library.recent_colors_rgba_packed, id: \.self) { swatch($0) }
                    }
                }
                Button {
                    if let previous = model.undoColor(for: tool, current: color) { show(previous); color = previous }
                } label: {
                    Label("Undo Color", systemImage: "arrow.uturn.backward").inkMinimumTapTarget(alignment: .leading)
                }
                .disabled(!model.canUndoColor(for: tool, current: color))
            }
            .padding(12)
        }
        .scrollBounceBehavior(.basedOnSize)
        .frame(idealWidth: 300, maxWidth: 300)
        .onChange(of: color) { _, newValue in
            if draft.packed != newValue { show(newValue) }
        }
    }

    private var modeActions: some View {
        Group {
            preparedToolItems(Mode.allCases, id: \.self) { option in
                Button { mode = option } label: {
                    Text(option.rawValue).padding(.horizontal, 8).inkMinimumTapTarget()
                        .background(mode == option ? InkTheme.accentTintFill() : Color.clear, in: Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(mode == option ? .isSelected : [])
            }
            if let onRequestEyedropper {
                Button(action: onRequestEyedropper) { Image(systemName: "eyedropper").inkMinimumTapTarget() }
                    .accessibilityLabel("Eyedropper")
            }
        }
    }

    private var columns: [GridItem] { [GridItem(.adaptive(minimum: 44), spacing: 0)] }

    private var swatches: some View {
        let palette = model.activePalette(for: tool)
        let colors = palette?.swatches_rgba_packed ?? []
        let lastPage = max(0, (colors.count - 1) / pageSize)
        let currentPage = min(lastPage, page)
        let start = currentPage * pageSize
        return VStack(alignment: .leading, spacing: 4) {
            Menu {
                preparedToolItems(model.library.palettes, id: \.id) { option in
                    Button {
                        model.setActivePalette(id: option.id, for: tool)
                        page = 0
                    } label: {
                        if option.id == palette?.id { Label(option.name, systemImage: "checkmark") }
                        else { Text(option.name) }
                    }
                }
                if let onManagePalettes { Button("Manage Palettes", action: onManagePalettes) }
            } label: {
                Label(palette?.name ?? "Choose Palette", systemImage: "square.grid.2x2")
                    .inkMinimumTapTarget(alignment: .leading)
            }
            .accessibilityLabel("Active palette")
            .accessibilityValue(palette?.name ?? "None")
            if let palette {
                LazyVGrid(columns: columns, spacing: 0) {
                    preparedToolItems(start..<min(start + pageSize, colors.count), id: \.self) { index in
                        swatch(colors[index])
                            .contextMenu {
                                Button("Replace with Current Color") { model.replaceColor(at: index, with: color, for: tool) }
                                Button("Move Earlier") { model.moveColor(from: index, to: index - 1, for: tool) }.disabled(index == 0)
                                Button("Move Later") { model.moveColor(from: index, to: index + 1, for: tool) }.disabled(index == colors.count - 1)
                                Button("Remove", role: .destructive) { model.removeColor(at: index, for: tool) }
                            }
                            .draggable("\(palette.id)/\(index)")
                            .dropDestination(for: String.self) { items, _ in
                                guard let item = items.first, let separator = item.lastIndex(of: "/"),
                                      item[..<separator] == palette.id,
                                      model.activePalette(for: tool)?.id == palette.id,
                                      let source = Int(item[item.index(after: separator)...]) else { return false }
                                return model.moveColor(from: source, to: index, for: tool)
                            }
                    }
                }
            }
            if lastPage > 0 {
                HStack {
                    Button { page = currentPage - 1 } label: { Image(systemName: "chevron.left").inkMinimumTapTarget() }
                        .accessibilityLabel("Previous swatch page").disabled(currentPage == 0)
                    Text("\(currentPage + 1) / \(lastPage + 1)").font(.caption)
                        .accessibilityLabel("Page \(currentPage + 1) of \(lastPage + 1)")
                    Button { page = currentPage + 1 } label: { Image(systemName: "chevron.right").inkMinimumTapTarget() }
                        .accessibilityLabel("Next swatch page").disabled(currentPage == lastPage)
                }
            }
        }
    }

    private func swatch(_ packed: UInt32) -> some View {
        let selected = PickerColor(packed: packed).packed == draft.packed
        return Button {
            show(packed)
            applyDraft()
        } label: {
            PaletteColorChip(color: packed)
                .overlay {
                    if selected {
                        Image(systemName: "checkmark").font(.caption.bold())
                            .foregroundStyle(InkPackedColor.isLightColor(packed) ? Color.black : .white)
                    }
                }
                .inkMinimumTapTarget()
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(InkPackedColor.accessibleName(for: packed))
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private var custom: some View {
        VStack(alignment: .leading, spacing: 4) {
            square.frame(maxWidth: .infinity)
            slider("Hue", key: \.hue, value: "\(Int((draft.hue * 360).rounded()))°")
            slider("Opacity", key: \.opacity, value: percent(draft.opacity))
            HStack {
                PaletteColorChip(color: draft.packed).accessibilityHidden(true)
                TextField("#HEX", text: $hex)
                    .font(.body.monospaced()).textInputAutocapitalization(.characters).autocorrectionDisabled()
                    .accessibilityLabel("Hex color").onSubmit(applyHex)
                    .inkMinimumTapTarget(alignment: .leading)
                Button(action: applyHex) { Text("Apply").inkMinimumTapTarget() }
            }
            if invalidHex { Text("Enter #RRGGBB or #RRGGBBAA.").font(.footnote).foregroundStyle(InkTheme.statusDestructive) }
        }
    }

    private var square: some View {
        let side: CGFloat = 160
        return Color(hue: draft.hue, saturation: 1, brightness: 1)
            .overlay { LinearGradient(colors: [.white, .clear], startPoint: .leading, endPoint: .trailing) }
            .overlay { LinearGradient(colors: [.clear, .black], startPoint: .top, endPoint: .bottom) }
            .frame(width: side, height: side)
            .overlay(alignment: .topLeading) {
                Circle().strokeBorder(.white, lineWidth: 2).shadow(color: .black, radius: 2)
                    .frame(width: 14, height: 14)
                    .offset(x: draft.saturation * Double(side - 14), y: (1 - draft.brightness) * Double(side - 14))
            }
            .contentShape(Rectangle())
            .gesture(DragGesture(minimumDistance: 0).onChanged { updateSquare($0.location, side: side) }
                .onEnded { updateSquare($0.location, side: side); applyDraft() })
            .accessibilityElement()
            .accessibilityLabel("Saturation and brightness")
            .accessibilityValue("\(percent(draft.saturation)) saturation, \(percent(draft.brightness)) brightness")
            .accessibilityAdjustableAction { adjust(\.saturation, $0) }
            .accessibilityAction(named: Text("Increase brightness")) { adjust(\.brightness, .increment) }
            .accessibilityAction(named: Text("Decrease brightness")) { adjust(\.brightness, .decrement) }
    }

    private func slider(_ label: String, key: WritableKeyPath<PickerColor, Double>, value: String) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(label).font(.subheadline).accessibilityHidden(true)
            Slider(value: $draft[dynamicMember: key], onEditingChanged: { if !$0 { applyDraft() } })
                .accessibilityLabel(label).accessibilityValue(value)
                .accessibilityAdjustableAction { adjust(key, $0) }
                .inkMinimumTapTarget()
        }
    }

    private func updateSquare(_ point: CGPoint, side: CGFloat) {
        draft.saturation = min(1, max(0, Double(point.x / side)))
        draft.brightness = min(1, max(0, Double(1 - point.y / side)))
        hex = draft.hex
    }

    private func adjust(_ key: WritableKeyPath<PickerColor, Double>, _ direction: AccessibilityAdjustmentDirection) {
        switch direction {
        case .increment: draft[keyPath: key] = min(1, draft[keyPath: key] + 0.05)
        case .decrement: draft[keyPath: key] = max(0, draft[keyPath: key] - 0.05)
        @unknown default: return
        }
        applyDraft()
    }

    private func percent(_ value: Double) -> String { "\(Int((value * 100).rounded()))%" }

    private func show(_ packed: UInt32) { draft = PickerColor(packed: packed); hex = draft.hex; invalidHex = false }

    private func applyHex() {
        guard let parsed = PickerColor(hex: hex) else { invalidHex = true; return }
        draft = parsed
        applyDraft()
    }

    private func applyDraft() {
        hex = draft.hex
        invalidHex = false
        color = model.selectColor(draft.packed, replacing: color, for: tool)
    }
}

struct PaletteColorChip: View {
    let color: UInt32

    var body: some View {
        Circle().fill(.white)
            .overlay(alignment: .leading) { Rectangle().fill(.black.opacity(0.22)).frame(width: 14) }
            .overlay { Circle().fill(InkPackedColor.color(from: color)) }
            .clipShape(Circle())
            .overlay { Circle().strokeBorder(InkTheme.textSecondary.opacity(0.35)) }
            .frame(width: 28, height: 28)
    }
}
