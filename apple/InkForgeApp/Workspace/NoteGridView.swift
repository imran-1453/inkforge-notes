import CoreGraphics
import SwiftUI

/// Fluid adaptive note & folder grid (`LazyVGrid(.adaptive(minimum: 150, maximum: 220))`)
/// complying with Spec 09 §7.1 (zero fixed narrow cards, zero nested horizontal ScrollViews,
/// strict 1:1 pt scaling, >= 44x44pt tap targets, LexoRank reorder hooks, and lazy note pictures).
public struct NoteGridView: View {
    @Bindable private var viewModel: WorkspaceViewModel
    @Environment(\.dynamicTypeSize) private var textSize

    private static let adaptiveColumns: [GridItem] = [
        GridItem(
            .adaptive(
                minimum: InkTheme.HIG.gridCardMinWidth,
                maximum: InkTheme.HIG.gridCardMaxWidth
            ),
            spacing: InkTheme.HIG.gridSpacing
        )
    ]

    public init(viewModel: WorkspaceViewModel) {
        self.viewModel = viewModel
    }

    public var body: some View {
        let trashedFolders = viewModel.isInTrashSection ? viewModel.trashedFolders : []
        let visibleNotes = viewModel.visibleNotes
        ScrollView(.vertical) {
            VStack(alignment: .leading, spacing: 20) {
                headerControlsRow(noteCount: visibleNotes.count)

                if !trashedFolders.isEmpty {
                    trashedFolderList(trashedFolders)
                }

                if !viewModel.visibleSubfolders.isEmpty {
                    VStack(alignment: .leading, spacing: 12) {
                        Text("Folders")
                            .font(.headline)
                            .foregroundStyle(InkTheme.textPrimary)

                        LazyVGrid(columns: Self.adaptiveColumns, spacing: InkTheme.HIG.gridSpacing) {
                            preparedToolItems(viewModel.visibleSubfolders, id: \.id) { folder in
                                FolderGridCard(
                                    folder: folder,
                                    accentTheme: viewModel.activeAccentTheme
                                ) {
                                    viewModel.selectedSection = .folder(folder.id)
                                } onDelete: {
                                    viewModel.deleteFolder(id: folder.id)
                                }
                                .draggable(folder.id)
                                .dropDestination(for: String.self) { items, _ in
                                    guard let draggedID = items.first else { return false }
                                    viewModel.reorderFolder(draggedID: draggedID, targetID: folder.id)
                                    return true
                                }
                            }
                        }
                    }
                }

                if visibleNotes.isEmpty {
                    switch viewModel.loadState {
                    case .loading:
                        ProgressView("Loading notes…")
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 48)
                    case .failed(let reason):
                        loadFailureView(reason)
                    case .loaded where trashedFolders.isEmpty:
                        emptyStateView
                    case .loaded:
                        EmptyView()
                    }
                } else {
                    VStack(alignment: .leading, spacing: 12) {
                        if !viewModel.visibleSubfolders.isEmpty || !trashedFolders.isEmpty {
                            Text("Notes")
                                .font(.headline)
                                .foregroundStyle(InkTheme.textPrimary)
                        }

                        LazyVGrid(columns: Self.adaptiveColumns, spacing: InkTheme.HIG.gridSpacing) {
                            ForEach(visibleNotes, content: NoteGridItem.builder(for: viewModel))
                        }
                    }
                }
            }
            .padding(.horizontal, 16)
            .padding(.top, 12)
            .padding(.bottom, 96)
        }
        .searchable(
            text: $viewModel.searchText,
            placement: .navigationBarDrawer(displayMode: .automatic),
            prompt: "Search notes, tags, or OCR text"
        )
    }

    private func trashedFolderList(_ folders: [WorkspaceFolder]) -> some View {
        let layout = textSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4)) : AnyLayout(HStackLayout(spacing: 12))
        return VStack(alignment: .leading, spacing: 8) {
            Text("Deleted Folders")
                .font(.headline)
                .foregroundStyle(InkTheme.textPrimary)
                .accessibilityAddTraits(.isHeader)

            preparedToolItems(folders, id: \.id) { folder in
                layout {
                    Label(folder.name, systemImage: folder.iconName)
                        .font(.body)
                        .foregroundStyle(InkTheme.textPrimary)
                        .frame(maxWidth: .infinity, alignment: .leading)

                    Button {
                        viewModel.restoreFolder(id: folder.id)
                    } label: {
                        Label("Restore", systemImage: "arrow.uturn.backward")
                            .inkMinimumTapTarget()
                    }
                    .buttonStyle(.bordered)
                    .accessibilityLabel("Restore \(folder.name)")
                    .accessibilityHint("Restores this folder and its contents")
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 6)
                .background(InkTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: InkTheme.Radius.noteCard))
            }
        }
        .disabled(viewModel.isSelectionMode)
    }

    // MARK: - Top Control Row (Zero Nested Horizontal ScrollView)

    private func headerControlsRow(noteCount: Int) -> some View {
        HStack(spacing: 12) {
            Text("\(noteCount) note\(noteCount == 1 ? "" : "s")")
                .font(.subheadline)
                .foregroundStyle(InkTheme.textSecondary)
                .monospacedDigit()

            Spacer(minLength: 8)

            Menu {
                Picker("Sort By", selection: $viewModel.sortOption) {
                    preparedToolItems(WorkspaceSortOption.allCases, id: \.id) { option in
                        Label(option.title, systemImage: option.systemImage)
                            .tag(option)
                    }
                }

                Divider()

                Toggle(isOn: $viewModel.pinFoldersFirst) {
                    Label("Pin Folders First", systemImage: "pin")
                }
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: viewModel.sortOption.systemImage)
                    Text(viewModel.sortOption.title)
                        .font(.subheadline.weight(.medium))
                    Image(systemName: "chevron.up.chevron.down")
                        .font(.caption2)
                }
                .foregroundStyle(viewModel.activeAccentTheme.override.primaryColor)
                .padding(.horizontal, 12)
                .inkMinimumTapTarget()
                .background(
                    Capsule()
                        .fill(viewModel.activeAccentTheme.override.tintFillColor)
                )
            }
            .accessibilityLabel("Sort options and folder pinning")
        }
    }

    private func loadFailureView(_ reason: String) -> some View {
        VStack(spacing: 12) {
            Image(systemName: "exclamationmark.triangle")
                .font(.largeTitle)
                .foregroundStyle(InkTheme.textTertiary)

            Text("Could Not Load Your Notes")
                .font(.headline)
                .foregroundStyle(InkTheme.textPrimary)

            Text(reason)
                .font(.subheadline)
                .foregroundStyle(InkTheme.textSecondary)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 320)

            Button {
                viewModel.reload()
            } label: {
                Text("Try Again")
                    .font(.subheadline.weight(.semibold))
                    .inkMinimumTapTarget()
            }
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 48)
    }

    static func allowsEmptyStateCreation(
        in section: WorkspaceNavigationSection, vaultStatus: NoteVaultStatus?, canChooseTemplate: Bool
    ) -> Bool {
        switch section {
        case .vault: vaultStatus == .unlocked && canChooseTemplate
        case .trash: false
        case .allNotes, .favorites, .folder, .tag: true
        }
    }

    private var emptyStateView: some View {
        let canCreate = Self.allowsEmptyStateCreation(
            in: viewModel.selectedSection,
            vaultStatus: viewModel.vault?.status,
            canChooseTemplate: viewModel.canChooseTemplate
        )
        return VStack(spacing: 12) {
            Image(systemName: viewModel.isInTrashSection ? "trash" : "doc.text")
                .font(.largeTitle)
                .foregroundStyle(InkTheme.textTertiary)

            Text(viewModel.isInTrashSection ? "Trash is Empty" : "No Notes Yet")
                .font(.headline)
                .foregroundStyle(InkTheme.textPrimary)

            if viewModel.isInTrashSection || canCreate {
                Text(
                    viewModel.isInTrashSection
                        ? "Deleted notes and folders remain here for 30 days before permanent removal."
                        : "Create a new notebook to start writing with Apple Pencil."
                )
                .font(.subheadline)
                .foregroundStyle(InkTheme.textSecondary)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 320)
            }

            if canCreate {
                Button {
                    viewModel.isQuickCreatePresented = true
                } label: {
                    Label("New Note", systemImage: "plus")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(viewModel.activeAccentTheme.override.onPrimaryColor)
                        .padding(.horizontal, 20)
                        .inkMinimumTapTarget()
                        .background(
                            Capsule()
                                .fill(viewModel.activeAccentTheme.override.primaryColor)
                        )
                }
                .buttonStyle(.plain)
                .padding(.top, 4)
            }
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 48)
    }
}

// MARK: - Folder Card

private struct FolderGridCard: View {
    let folder: WorkspaceFolder
    let accentTheme: InkAccentTheme
    let onOpen: () -> Void
    let onDelete: () -> Void

    var body: some View {
        Button(action: onOpen) {
            HStack(spacing: 12) {
                Image(systemName: folder.iconName)
                    .font(.title3)
                    .foregroundStyle(InkTheme.color(fromHex: folder.colorHex))
                    .frame(width: 28, height: 28)

                VStack(alignment: .leading, spacing: 2) {
                    Text(folder.name)
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(InkTheme.textPrimary)
                        .lineLimit(1)

                    if folder.isLocked {
                        Label("Locked", systemImage: "lock.fill")
                            .font(.caption2)
                            .foregroundStyle(InkTheme.textSecondary)
                    }
                }

                Spacer(minLength: 4)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)
            .inkMinimumTapTarget(alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: InkTheme.Radius.noteCard, style: .continuous)
                    .fill(InkTheme.surfaceElevated)
            )
            .overlay(
                RoundedRectangle(cornerRadius: InkTheme.Radius.noteCard, style: .continuous)
                    .strokeBorder(InkTheme.dividerSubtle, lineWidth: 0.75)
            )
        }
        .buttonStyle(.plain)
        .contextMenu {
            Button(role: .destructive, action: onDelete) {
                Label("Delete Folder", systemImage: "trash")
            }
        }
    }
}

// MARK: - Note Card

private struct NoteGridItem: View {
    let note: WorkspaceNote
    let viewModel: WorkspaceViewModel

    nonisolated init(note: WorkspaceNote, viewModel: WorkspaceViewModel) {
        self.note = note
        self.viewModel = viewModel
    }

    // AsyncRenderer can create a row without reading the model or building its card.
    nonisolated static func builder(for viewModel: WorkspaceViewModel) -> @Sendable (WorkspaceNote) -> Self {
        { note in Self(note: note, viewModel: viewModel) }
    }

    var body: some View {
        NoteGridCard(
            note: note,
            pictureRevision: viewModel.pictureRevision,
            accentTheme: viewModel.activeAccentTheme,
            isSelectionMode: viewModel.isSelectionMode,
            isSelected: viewModel.selectedNoteIDs.contains(note.id)
        ) {
            viewModel.openNote(note)
        } onToggleFavorite: {
            viewModel.toggleFavorite(noteID: note.id)
        } onEnterSelection: {
            viewModel.enterSelectionMode(selecting: note.id)
        } onRecover: {
            viewModel.recoverNotes([note.id])
        } onDeletePermanently: {
            viewModel.requestDeletion(of: [note.id])
        }
        .draggable(note.id)
        .dropDestination(for: String.self) { items, _ in
            guard let draggedID = items.first else { return false }
            viewModel.reorderNote(draggedID: draggedID, targetID: note.id)
            return true
        }
    }
}

private struct NoteGridCard: View {
    let note: WorkspaceNote
    let pictureRevision: UInt64
    let accentTheme: InkAccentTheme
    let isSelectionMode: Bool
    let isSelected: Bool
    let onTap: () -> Void
    let onToggleFavorite: () -> Void
    let onEnterSelection: () -> Void
    let onRecover: () -> Void
    let onDeletePermanently: () -> Void

    @Environment(\.notePictureEnvironment) private var pictureEnvironment
    @State private var picture: (key: NotePictureKey, image: CGImage)?

    private struct PictureRequest: Equatable {
        let key: NotePictureKey?
        let revision: UInt64
    }

    var body: some View {
        let request = PictureRequest(key: NotePictureKey(note), revision: pictureRevision)
        VStack(alignment: .leading, spacing: 10) {
            Button(action: onTap) {
                ZStack(alignment: .topTrailing) {
                    thumbnailCover

                    if isSelectionMode {
                        Image(systemName: isSelected ? "checkmark.circle.fill" : "circle")
                            .font(.title3)
                            .foregroundStyle(
                                isSelected
                                    ? accentTheme.override.primaryColor
                                    : InkTheme.textSecondary
                            )
                            .padding(8)
                    } else if note.isLocked {
                        Image(systemName: "lock.fill")
                            .font(.caption)
                            .foregroundStyle(InkTheme.textSecondary)
                            .padding(8)
                            .background(.ultraThinMaterial, in: Circle())
                            .padding(6)
                    }
                }
            }
            .buttonStyle(.plain)

            ZStack(alignment: .topTrailing) {
                detailsButton
                if showsFavoriteButton {
                    favoriteButton
                }
            }
            .padding(.horizontal, 10)
            .padding(.bottom, 8)
        }
        .background(
            RoundedRectangle(cornerRadius: InkTheme.Radius.noteCard, style: .continuous)
                .fill(InkTheme.surfaceElevated)
        )
        .overlay(
            RoundedRectangle(cornerRadius: InkTheme.Radius.noteCard, style: .continuous)
                .strokeBorder(
                    isSelected ? accentTheme.override.primaryColor : InkTheme.dividerSubtle,
                    lineWidth: isSelected ? 2 : 0.75
                )
        )
        .contextMenu {
            if note.trashedAtMs != nil {
                Button(action: onRecover) {
                    Label("Recover", systemImage: "arrow.uturn.backward")
                }
                Button(role: .destructive, action: onDeletePermanently) {
                    Label("Delete Permanently", systemImage: "trash")
                }
            } else {
                Button(action: onToggleFavorite) {
                    Label(note.isFavorite ? "Unfavorite" : "Favorite", systemImage: note.isFavorite ? "star.slash" : "star")
                }
            }
            Button(action: onEnterSelection) {
                Label("Select", systemImage: "checkmark.circle")
            }
        }
        .task(id: request) {
            await loadPicture(request.key)
        }
        .onDisappear { picture = nil }
    }

    private func loadPicture(_ key: NotePictureKey?) async {
        if picture?.key != key { picture = nil }
        guard let key else { return }
        let image = await pictureEnvironment?.notePicture(key)
        guard !Task.isCancelled else { return }
        picture = image.map { (key, $0) }
    }

    @ViewBuilder
    private var thumbnailCover: some View {
        ZStack {
            RoundedRectangle(cornerRadius: InkTheme.Radius.noteCard - 2, style: .continuous)
                .fill(InkTheme.surfaceGrouped)

            if let picture, picture.key == NotePictureKey(note) {
                Image(decorative: picture.image, scale: 1)
                    .resizable()
                    .scaledToFit()
                    .clipShape(RoundedRectangle(cornerRadius: InkTheme.Radius.noteCard - 2, style: .continuous))
            } else {
                proceduralCoverPlaceholder
            }
        }
        .aspectRatio(0.75, contentMode: .fit)
        .padding(.top, 6)
        .padding(.horizontal, 6)
    }

    private var proceduralCoverPlaceholder: some View {
        let accent = InkTheme.color(fromHex: note.coverAccentHex, fallback: accentTheme.override.primaryColor)
        return VStack(alignment: .leading, spacing: 8) {
            RoundedRectangle(cornerRadius: 4, style: .continuous)
                .fill(accent.opacity(0.85))
                .frame(height: 8)

            VStack(alignment: .leading, spacing: 6) {
                RoundedRectangle(cornerRadius: 2).fill(InkTheme.dividerStrongToken.light.color).frame(height: 3)
                RoundedRectangle(cornerRadius: 2).fill(InkTheme.dividerSubtleToken.light.color).frame(height: 3)
                RoundedRectangle(cornerRadius: 2).fill(InkTheme.dividerSubtleToken.light.color).frame(width: 90, height: 3)
            }
            .padding(.top, 8)

            Spacer()

            if let firstTag = note.tags.first {
                Text("#\(firstTag)")
                    .font(.caption2.weight(.medium))
                    .foregroundStyle(accent)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 3)
                    .background(accent.opacity(0.12), in: Capsule())
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(InkTheme.paperPureWhite.color.opacity(0.92))
        .clipShape(RoundedRectangle(cornerRadius: InkTheme.Radius.noteCard - 2, style: .continuous))
    }

    private var showsFavoriteButton: Bool {
        !isSelectionMode && note.trashedAtMs == nil
    }

    private var detailsButton: some View {
        let favoriteSpace = InkTheme.HIG.minimumTapTarget
        return Button(action: onTap) {
            VStack(alignment: .leading, spacing: 2) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(note.title)
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(InkTheme.textPrimary)
                        .lineLimit(2)

                    Text("\(note.pageCount) \(note.pageCount == 1 ? "page" : "pages")")
                        .monospacedDigit()
                        .fixedSize(horizontal: false, vertical: true)
                }
                .frame(minHeight: showsFavoriteButton ? favoriteSpace : nil, alignment: .topLeading)
                .padding(.trailing, showsFavoriteButton ? favoriteSpace + 6 : 0)

                Text(formattedDate)
                    .monospacedDigit()
                    .fixedSize(horizontal: false, vertical: true)
            }
            .font(.caption)
            .foregroundStyle(InkTheme.textSecondary)
            .multilineTextAlignment(.leading)
            .frame(maxWidth: .infinity, minHeight: InkTheme.HIG.minimumTapTarget, alignment: .topLeading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private var favoriteButton: some View {
        Button(action: onToggleFavorite) {
            Image(systemName: note.isFavorite ? "star.fill" : "star")
                .font(.subheadline)
                .foregroundStyle(note.isFavorite ? InkTheme.statusWarning : InkTheme.textTertiary)
                .inkMinimumTapTarget()
        }
        .buttonStyle(.plain)
        .accessibilityLabel(note.isFavorite ? "Remove from favorites" : "Add to favorites")
    }

    private var formattedDate: String {
        let date = Date(timeIntervalSince1970: Double(note.updatedAtMs) / 1000.0)
        return date.formatted(date: .abbreviated, time: .omitted)
    }
}
