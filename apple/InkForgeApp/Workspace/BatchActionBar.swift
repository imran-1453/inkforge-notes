import SwiftUI

/// Liquid Glass floating batch-action bar exposing all 8 Workspace selection actions
/// (`Select All`, `Merge`, `Export`, `Duplicate`, `Move`, `Recover`, `Delete`, `Close`)
/// with >= 44x44pt Apple HIG tap targets and zero nested horizontal ScrollViews.
public struct BatchActionBar: View {
    @Bindable private var viewModel: WorkspaceViewModel
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass

    private static let compactColumns: [GridItem] = Array(
        repeating: GridItem(.flexible(minimum: 64), spacing: 6),
        count: 4
    )

    public init(viewModel: WorkspaceViewModel) {
        self.viewModel = viewModel
    }

    public var body: some View {
        VStack(spacing: 8) {
            HStack {
                Text("\(viewModel.selectedNoteIDs.count) selected")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(InkTheme.textSecondary)
                    .monospacedDigit()
                Spacer()
            }
            .padding(.horizontal, 8)

            if horizontalSizeClass == .regular {
                HStack(spacing: 6) {
                    preparedToolItems(viewModel.availableBatchActions, id: \.id) { action in
                        actionButton(for: action)
                            .frame(maxWidth: .infinity)
                    }
                }
            } else {
                LazyVGrid(columns: Self.compactColumns, spacing: 6) {
                    preparedToolItems(viewModel.availableBatchActions, id: \.id) { action in
                        actionButton(for: action)
                    }
                }
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .inkGlassPanelSurface(cornerRadius: InkTheme.Radius.floatingOverlay)
        .shadow(color: Color.black.opacity(0.12), radius: 14, x: 0, y: 6)
    }

    private func actionButton(for action: WorkspaceBatchAction) -> some View {
        let enabled = isActionEnabled(action)
        let tintColor: Color = if !enabled {
            InkTheme.textTertiary
        } else if action.isDestructive {
            InkTheme.statusDestructive
        } else if action == .selectAll || action == .recover {
            viewModel.activeAccentTheme.override.primaryColor
        } else {
            InkTheme.textPrimary
        }

        return Button {
            viewModel.performBatchAction(action)
        } label: {
            VStack(spacing: 4) {
                Image(systemName: action.systemImage)
                    .font(.body)
                Text(action.title)
                    .font(.caption2.weight(.medium))
                    .lineLimit(1)
                    .minimumScaleFactor(0.85)
            }
            .foregroundStyle(tintColor)
            .frame(maxWidth: .infinity)
            .inkMinimumTapTarget()
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
        .accessibilityLabel(action.title)
    }

    private func isActionEnabled(_ action: WorkspaceBatchAction) -> Bool {
        let count = viewModel.selectedNoteIDs.count
        switch action {
        case .selectAll, .close:
            return true
        case .merge:
            return count >= 2 && !viewModel.isInTrashSection
        case .export, .duplicate, .move:
            return count >= 1 && !viewModel.isInTrashSection
        case .recover:
            return count >= 1 && viewModel.isInTrashSection
        case .delete:
            return count >= 1 && (!viewModel.isInTrashSection || viewModel.canDeletePermanently)
        }
    }
}
