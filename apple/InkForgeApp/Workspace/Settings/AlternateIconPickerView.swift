import SwiftUI

/// Zero-restart alternate app icon picker presenting Default + 9 curated alternate app icons
/// (Spec 09 §7.5), applied via `UIApplication.shared.setAlternateIconName(_:)` with >= 44x44pt tiles.
public struct AlternateIconPickerView: View {
    @Bindable private var viewModel: WorkspaceViewModel

    private static let iconColumns: [GridItem] = [
        GridItem(.adaptive(minimum: 84, maximum: 120), spacing: 12)
    ]

    public init(viewModel: WorkspaceViewModel) {
        self.viewModel = viewModel
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            LazyVGrid(columns: Self.iconColumns, spacing: 12) {
                ForEach(AlternateAppIconOption.allOptions) { option in
                    let isSelected = viewModel.appearanceConfig.alternate_app_icon_name == option.alternateIconName

                    Button {
                        Task {
                            await viewModel.selectAlternateAppIcon(option)
                        }
                    } label: {
                        VStack(spacing: 8) {
                            ZStack(alignment: .bottomTrailing) {
                                RoundedRectangle(cornerRadius: InkTheme.Radius.noteCard, style: .continuous)
                                    .fill(InkTheme.color(fromHex: option.backgroundHex))
                                    .frame(width: 58, height: 58)
                                    .overlay {
                                        Image(systemName: option.symbolName)
                                            .font(.title2.weight(.semibold))
                                            .foregroundStyle(InkTheme.color(fromHex: option.nibAccentHex))
                                    }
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
                                .lineLimit(1)
                        }
                        .padding(.vertical, 6)
                        .frame(maxWidth: .infinity)
                        .inkMinimumTapTarget()
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("\(option.displayName) app icon\(isSelected ? ", selected" : "")")
                }
            }

            if let statusMessage = viewModel.iconStatusMessage {
                Text(statusMessage)
                    .font(.footnote)
                    .foregroundStyle(InkTheme.textSecondary)
            }
        }
        .padding(.vertical, 6)
    }
}
