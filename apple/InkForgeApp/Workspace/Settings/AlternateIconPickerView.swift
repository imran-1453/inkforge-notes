import SwiftUI

/// Zero-restart alternate app icon picker presenting Default + 9 curated alternate app icons
/// (Spec 09 §7.5), applied via `UIApplication.shared.setAlternateIconName(_:)` with >= 44x44pt tiles.
public struct AlternateIconPickerView: View {
    @Bindable private var viewModel: WorkspaceViewModel

    @Environment(\.dynamicTypeSize) private var textSize

    private var iconColumns: [GridItem] {
        let isLarge = textSize.isAccessibilitySize
        return [GridItem(.adaptive(minimum: isLarge ? 150 : 84, maximum: isLarge ? 220 : 120), spacing: 12)]
    }

    public init(viewModel: WorkspaceViewModel) {
        self.viewModel = viewModel
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            LazyVGrid(columns: iconColumns, spacing: 12) {
                preparedToolItems(AlternateAppIconOption.allOptions, id: \.id) { option in
                    let isSelected = viewModel.appearanceConfig.alternate_app_icon_name == option.alternateIconName

                    Button {
                        Task {
                            await viewModel.selectAlternateAppIcon(option)
                        }
                    } label: {
                        VStack(spacing: 8) {
                            ZStack(alignment: .bottomTrailing) {
                                Image("\(option.alternateIconName ?? "AppIcon")Preview")
                                    .resizable()
                                    .frame(width: 58, height: 58)
                                    .clipShape(RoundedRectangle(
                                        cornerRadius: InkTheme.Radius.noteCard, style: .continuous
                                    ))
                                    .overlay(
                                        RoundedRectangle(cornerRadius: InkTheme.Radius.noteCard, style: .continuous)
                                            .strokeBorder(
                                                isSelected
                                                    ? viewModel.activeAccentTheme.override.primaryColor
                                                    : InkTheme.dividerSubtle,
                                                lineWidth: isSelected ? 2.5 : 0.75
                                            )
                                    )

                                if isSelected {
                                    Image(systemName: "checkmark.circle.fill")
                                        .font(.caption)
                                        .foregroundStyle(viewModel.activeAccentTheme.override.primaryColor)
                                        .background(Circle().fill(InkTheme.surfaceElevated))
                                        .offset(x: 4, y: 4)
                                }
                            }

                            Text(option.displayName)
                                .font(.caption.weight(isSelected ? .semibold : .regular))
                                .foregroundStyle(isSelected ? InkTheme.textPrimary : InkTheme.textSecondary)
                                .multilineTextAlignment(.center)
                        }
                        .padding(.vertical, 6)
                        .frame(maxWidth: .infinity)
                        .inkMinimumTapTarget()
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("\(option.displayName) app icon")
                    .accessibilityAddTraits(isSelected ? .isSelected : [])
                    .accessibilityIdentifier("app-icon-\(option.id)")
                }
            }
            .disabled(!viewModel.canChangeAppIcon || viewModel.isChangingAppIcon)

            if !viewModel.canChangeAppIcon {
                Text("App icon changes are unavailable on this device.")
                    .font(.footnote)
                    .foregroundStyle(InkTheme.textSecondary)
            }
        }
        .padding(.vertical, 6)
        .alert("App Icon", isPresented: Binding(
            get: { viewModel.iconStatusMessage != nil },
            set: { if !$0 { viewModel.iconStatusMessage = nil } }
        )) {
            Button("OK", role: .cancel) { viewModel.iconStatusMessage = nil }
        } message: {
            Text(viewModel.iconStatusMessage ?? "")
        }
    }
}
