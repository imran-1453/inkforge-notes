import SwiftUI

/// Active page inside `ToolPopoverShell`, switched in place without stacking a second modal.
public enum ToolPopoverPage: Equatable, Hashable, Sendable { case main, advanced }

/// Shared ~300 pt Liquid Glass tool popover shell with header and in-place page switching.
public struct ToolPopoverShell<MainContent: View, AdvancedContent: View>: View {
    public static var cardWidth: CGFloat { 300 }
    public let title: String
    public let showsAdvanced: Bool
    @Binding public var page: ToolPopoverPage
    public var accentTheme: InkAccentTheme
    public var onReset: (() -> Void)?
    private let mainContent: MainContent
    private let advancedContent: AdvancedContent
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    public init(
        title: String, showsAdvanced: Bool = false, page: Binding<ToolPopoverPage>,
        accentTheme: InkAccentTheme = InkTheme.defaultAccent, onReset: (() -> Void)? = nil,
        @ViewBuilder mainContent: () -> MainContent, @ViewBuilder advancedContent: () -> AdvancedContent
    ) {
        self.title = title
        self.showsAdvanced = showsAdvanced
        self._page = page
        self.accentTheme = accentTheme
        self.onReset = onReset
        self.mainContent = mainContent()
        self.advancedContent = advancedContent()
    }

    public var body: some View {
        VStack(spacing: 0) {
            headerBar
            Divider().overlay(InkTheme.dividerSubtle)
            ScrollView {
                Group {
                    if page == .advanced && showsAdvanced {
                        advancedContent.transition(.move(edge: .trailing).combined(with: .opacity))
                    } else {
                        mainContent.transition(.move(edge: .leading).combined(with: .opacity))
                    }
                }
                .padding(16)
            }
        }
        .frame(width: Self.cardWidth).inkGlassPanelSurface(cornerRadius: InkTheme.Radius.popover)
        .shadow(color: Color.black.opacity(0.12), radius: 16, x: 0, y: 6)
        .animation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion), value: page)
        .accessibilityElement(children: .contain).accessibilityIdentifier("toolPopover.shell")
    }

    private var headerBar: some View {
        let isA11y = dynamicTypeSize.isAccessibilitySize
        return Group {
            if isA11y {
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        leadingAction
                        Spacer(minLength: 8)
                        trailingAction
                    }
                    headerTitle.frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 8)
                }
                .padding(8)
            } else {
                HStack(spacing: 4) {
                    leadingAction
                    headerTitle.frame(maxWidth: .infinity)
                    trailingAction
                }
                .frame(minHeight: 48).padding(.horizontal, 8).padding(.vertical, 2)
            }
        }
    }

    private var headerTitle: some View {
        Text(page == .advanced && showsAdvanced ? "Advanced" : title)
            .font(.headline).foregroundStyle(InkTheme.textPrimary)
            .lineLimit(dynamicTypeSize.isAccessibilitySize ? 2 : 1).minimumScaleFactor(0.85)
            .accessibilityAddTraits(.isHeader).accessibilityIdentifier("toolPopover.title")
    }

    private var headerPlaceholder: some View {
        Color.clear.frame(width: InkTheme.HIG.minimumTapTarget, height: InkTheme.HIG.minimumTapTarget).accessibilityHidden(true)
    }

    @ViewBuilder
    private var leadingAction: some View {
        if page == .advanced && showsAdvanced {
            Button { withAnimation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion)) { page = .main } } label: {
                HStack(spacing: 3) {
                    Image(systemName: "chevron.backward").font(.subheadline.weight(.semibold))
                    Text("Back").font(.subheadline.weight(.medium))
                }
                .foregroundStyle(accentTheme.override.primaryColor).padding(.horizontal, 6).inkMinimumTapTarget(alignment: .leading)
            }
            .buttonStyle(.plain).accessibilityLabel("Back to \(title)").accessibilityIdentifier("toolPopover.back")
        } else if let onReset {
            Button(action: onReset) {
                Text("Reset").font(.subheadline.weight(.medium)).foregroundStyle(InkTheme.textSecondary)
                    .padding(.horizontal, 6).inkMinimumTapTarget(alignment: .leading)
            }
            .buttonStyle(.plain).accessibilityLabel("Reset \(title) to defaults").accessibilityIdentifier("toolPopover.reset")
        } else { headerPlaceholder }
    }

    @ViewBuilder
    private var trailingAction: some View {
        if page == .main && showsAdvanced {
            Button { withAnimation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion)) { page = .advanced } } label: {
                Text("Advanced").font(.subheadline.weight(.medium)).foregroundStyle(accentTheme.override.primaryColor)
                    .padding(.horizontal, 6).inkMinimumTapTarget(alignment: .trailing)
            }
            .buttonStyle(.plain).accessibilityLabel("Open Advanced settings").accessibilityIdentifier("toolPopover.advanced")
        } else { headerPlaceholder }
    }
}

/// Precision slider row with >= 44x44 pt minus/plus stepper buttons and unit-formatted readout.
public struct ToolPrecisionSlider: View {
    public let title: String
    @Binding public var value: Double
    public let range: ClosedRange<Double>
    public let step: Double
    public let formattedValue: String
    public let accessibilityIdentifierPrefix: String
    public var accentTheme: InkAccentTheme
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    public init(
        title: String, value: Binding<Double>, in range: ClosedRange<Double>, step: Double,
        formattedValue: String, accessibilityIdentifierPrefix: String, accentTheme: InkAccentTheme = InkTheme.defaultAccent
    ) {
        self.title = title
        self._value = value
        self.range = range
        self.step = step
        self.formattedValue = formattedValue
        self.accessibilityIdentifierPrefix = accessibilityIdentifierPrefix
        self.accentTheme = accentTheme
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            let layout = dynamicTypeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 2)) : AnyLayout(HStackLayout())
            layout {
                Text(title).font(.subheadline.weight(.medium)).foregroundStyle(InkTheme.textPrimary)
                if !dynamicTypeSize.isAccessibilitySize { Spacer(minLength: 8) }
                Text(formattedValue).font(.subheadline.monospacedDigit()).foregroundStyle(InkTheme.textSecondary)
            }
            HStack(spacing: 4) {
                stepperButton("minus", disabled: value <= range.lowerBound + 1e-6, label: "Decrease \(title)", suffix: "minus") {
                    value = max(range.lowerBound, value - step)
                }
                Slider(value: $value, in: range).tint(accentTheme.override.primaryColor)
                    .accessibilityLabel(title).accessibilityValue(formattedValue).accessibilityIdentifier("\(accessibilityIdentifierPrefix).slider")
                stepperButton("plus", disabled: value >= range.upperBound - 1e-6, label: "Increase \(title)", suffix: "plus") {
                    value = min(range.upperBound, value + step)
                }
            }
        }
    }

    private func stepperButton(_ icon: String, disabled: Bool, label: String, suffix: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: icon).font(.system(size: 14, weight: .semibold))
                .foregroundStyle(disabled ? InkTheme.textTertiary : InkTheme.textPrimary)
                .frame(width: 30, height: 30).background(Circle().fill(InkTheme.surfaceElevated))
                .overlay(Circle().strokeBorder(InkTheme.dividerStrong, lineWidth: 0.75)).inkMinimumTapTarget()
        }
        .buttonStyle(.plain).disabled(disabled).accessibilityLabel(label).accessibilityValue(formattedValue)
        .accessibilityIdentifier("\(accessibilityIdentifierPrefix).\(suffix)")
    }
}

/// Accessible toggle row enforcing >= 44 pt tap height and Dynamic Type wrapping.
public struct ToolToggleRow: View {
    public let title: String
    public var subtitle: String?
    @Binding public var isOn: Bool
    public var accentTheme: InkAccentTheme
    public var identifier: String

    public init(title: String, subtitle: String? = nil, isOn: Binding<Bool>, accentTheme: InkAccentTheme = InkTheme.defaultAccent, identifier: String) {
        self.title = title
        self.subtitle = subtitle
        self._isOn = isOn
        self.accentTheme = accentTheme
        self.identifier = identifier
    }

    public var body: some View {
        Toggle(isOn: $isOn) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.subheadline.weight(.medium)).foregroundStyle(InkTheme.textPrimary)
                if let subtitle { Text(subtitle).font(.caption).foregroundStyle(InkTheme.textSecondary) }
            }
        }
        .tint(accentTheme.override.primaryColor).frame(minHeight: InkTheme.HIG.minimumTapTarget).accessibilityIdentifier(identifier)
    }
}

extension View {
    func toolChoiceSurface(selected: Bool, accentTheme: InkAccentTheme, strongBorder: Bool = true) -> some View {
        let shape = RoundedRectangle(cornerRadius: InkTheme.Radius.settingsGroup, style: .continuous)
        return background(shape.fill(selected ? accentTheme.override.tintFillColor : InkTheme.surfaceElevated))
            .overlay(shape.strokeBorder(selected ? accentTheme.override.primaryColor : (strongBorder ? InkTheme.dividerStrong : InkTheme.dividerSubtle), lineWidth: selected ? 1.5 : 0.75))
            .contentShape(Rectangle())
    }
}
