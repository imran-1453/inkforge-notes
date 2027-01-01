import SwiftUI

/// Hierarchical folder tree, smart collections (All Notes, Favorites, Vault, Trash),
/// and `#tags` sidebar with >= 44x44pt Apple HIG targets and locked-folder indicators.
public struct FolderSidebarView: View {
    @Bindable private var viewModel: WorkspaceViewModel
    @State private var expandedFolderIDs: Set<String> = []
    @State private var isNewFolderPromptPresented: Bool = false
    @State private var newFolderName: String = ""

    public init(viewModel: WorkspaceViewModel) {
        self.viewModel = viewModel
    }

    public var body: some View {
        List {
            Section("Library") {
                sidebarRow(
                    title: "All Notes",
                    systemImage: "doc.on.doc",
                    tint: viewModel.activeAccentTheme.override.primaryColor,
                    isSelected: viewModel.selectedSection == .allNotes
                ) {
                    viewModel.selectedSection = .allNotes
                }

                sidebarRow(
                    title: "Favorites",
                    systemImage: "star.fill",
                    tint: InkTheme.statusWarning,
                    isSelected: viewModel.selectedSection == .favorites
                ) {
                    viewModel.selectedSection = .favorites
                }

                if viewModel.canUseVault {
                    sidebarRow(
                        title: "Vault",
                        systemImage: "lock.shield.fill",
                        tint: viewModel.activeAccentTheme.override.primaryColor,
                        isSelected: viewModel.selectedSection == .vault
                    ) {
                        viewModel.selectedSection = .vault
                    }
                }

                sidebarRow(
                    title: "Trash",
                    systemImage: "trash",
                    tint: InkTheme.statusDestructive,
                    isSelected: viewModel.selectedSection == .trash
                ) {
                    viewModel.selectedSection = .trash
                }
            }

            Section {
                preparedToolItems(viewModel.rootFolders, id: \.id) { folder in
                    FolderTreeRow(
                        folder: folder,
                        depth: 0,
                        viewModel: viewModel,
                        expandedFolderIDs: $expandedFolderIDs
                    )
                }

                Button {
                    newFolderName = ""
                    isNewFolderPromptPresented = true
                } label: {
                    Label("New Folder", systemImage: "folder.badge.plus")
                        .font(.subheadline.weight(.medium))
                        .foregroundStyle(viewModel.activeAccentTheme.override.primaryColor)
                        .inkMinimumTapTarget(alignment: .leading)
                }
                .buttonStyle(.plain)
            } header: {
                Text("Folders")
                    .font(.caption.weight(.semibold))
            }

            if !viewModel.allTags.isEmpty {
                Section("Tags") {
                    preparedToolItems(viewModel.allTags, id: \.self) { tag in
                        sidebarRow(
                            title: "#\(tag)",
                            systemImage: "number",
                            tint: InkTheme.textSecondary,
                            isSelected: viewModel.selectedSection == .tag(tag)
                        ) {
                            viewModel.selectedSection = .tag(tag)
                        }
                    }
                }
            }
        }
        .listStyle(.sidebar)
        .safeAreaInset(edge: .bottom) {
            HStack {
                Button {
                    viewModel.isSettingsPresented = true
                } label: {
                    Label("Settings", systemImage: "gearshape")
                        .font(.subheadline.weight(.medium))
                        .foregroundStyle(InkTheme.textPrimary)
                        .padding(.horizontal, 12)
                        .inkMinimumTapTarget(alignment: .leading)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Open workspace settings")

                Spacer()
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 6)
            .background(InkTheme.glassPanelMaterial)
            .overlay(alignment: .top) {
                Divider()
            }
        }
        .ignoresSafeArea(.keyboard, edges: .bottom)
        .alert("New Folder", isPresented: $isNewFolderPromptPresented) {
            TextField("Folder name", text: $newFolderName)
            Button("Cancel", role: .cancel) {}
            Button("Create") {
                viewModel.createFolder(name: newFolderName)
            }
        } message: {
            Text("Organize your notebooks into a new folder.")
        }
    }

    private func sidebarRow(
        title: String,
        systemImage: String,
        tint: Color,
        isSelected: Bool,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            HStack(spacing: 12) {
                Image(systemName: systemImage)
                    .foregroundStyle(tint)
                    .frame(width: 22, height: 22)

                Text(title)
                    .font(.body)
                    .foregroundStyle(InkTheme.textPrimary)
                    .lineLimit(1)

                Spacer(minLength: 4)
            }
            .padding(.horizontal, 8)
            .inkMinimumTapTarget(alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: InkTheme.Radius.settingsGroup, style: .continuous)
                    .fill(isSelected ? viewModel.activeAccentTheme.override.tintFillColor : Color.clear)
            )
        }
        .buttonStyle(.plain)
        .listRowInsets(EdgeInsets(top: 2, leading: 8, bottom: 2, trailing: 8))
    }
}

// MARK: - Recursive Hierarchical Folder Row

private struct FolderTreeRow: View {
    let folder: WorkspaceFolder
    let depth: Int
    @Bindable var viewModel: WorkspaceViewModel
    @Binding var expandedFolderIDs: Set<String>

    private var children: [WorkspaceFolder] {
        viewModel.childFolders(of: folder.id)
    }

    private var isExpanded: Bool {
        expandedFolderIDs.contains(folder.id)
    }

    private var isSelected: Bool {
        viewModel.selectedSection == .folder(folder.id)
    }

    var body: some View {
        VStack(spacing: 2) {
            HStack(spacing: 6) {
                if !children.isEmpty {
                    Button {
                        if isExpanded {
                            expandedFolderIDs.remove(folder.id)
                        } else {
                            expandedFolderIDs.insert(folder.id)
                        }
                    } label: {
                        Image(systemName: isExpanded ? "chevron.down" : "chevron.right")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(InkTheme.textSecondary)
                            .inkMinimumTapTarget()
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(isExpanded ? "Collapse \(folder.name)" : "Expand \(folder.name)")
                } else {
                    Color.clear
                        .frame(width: 14, height: 44)
                }

                Button {
                    viewModel.selectedSection = .folder(folder.id)
                } label: {
                    HStack(spacing: 10) {
                        Image(systemName: folder.iconName)
                            .foregroundStyle(InkTheme.color(fromHex: folder.colorHex))
                            .frame(width: 22, height: 22)

                        Text(folder.name)
                            .font(.body)
                            .foregroundStyle(InkTheme.textPrimary)
                            .lineLimit(1)

                        Spacer(minLength: 4)

                        if folder.isLocked {
                            Image(systemName: "lock.fill")
                                .font(.caption)
                                .foregroundStyle(InkTheme.textSecondary)
                                .accessibilityLabel("Locked folder")
                        }
                    }
                    .padding(.trailing, 8)
                    .inkMinimumTapTarget(alignment: .leading)
                }
                .buttonStyle(.plain)
            }
            .padding(.leading, CGFloat(depth) * 16)
            .background(
                RoundedRectangle(cornerRadius: InkTheme.Radius.settingsGroup, style: .continuous)
                    .fill(isSelected ? viewModel.activeAccentTheme.override.tintFillColor : Color.clear)
            )
            .draggable(folder.id)
            .dropDestination(for: String.self) { items, _ in
                guard let draggedID = items.first else { return false }
                viewModel.reorderFolder(draggedID: draggedID, targetID: folder.id)
                return true
            }
            .contextMenu {
                Button(role: .destructive) {
                    viewModel.deleteFolder(id: folder.id)
                } label: {
                    Label("Delete Folder", systemImage: "trash")
                }
            }

            if isExpanded {
                preparedToolItems(children, id: \.id) { child in
                    FolderTreeRow(
                        folder: child,
                        depth: depth + 1,
                        viewModel: viewModel,
                        expandedFolderIDs: $expandedFolderIDs
                    )
                }
            }
        }
        .listRowInsets(EdgeInsets(top: 2, leading: 8, bottom: 2, trailing: 8))
    }
}
