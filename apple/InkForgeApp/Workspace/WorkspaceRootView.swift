import SwiftUI
import UniformTypeIdentifiers

/// Adaptive Workspace root supporting iPadOS (`NavigationSplitView` for full screen, Stage Manager,
/// and Split View) and compact iPhone width (`NavigationStack` + thumb-zone `PhoneQuickCreatePill`).
public struct WorkspaceRootView: View {
    @Bindable private var viewModel: WorkspaceViewModel
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    @State private var columnVisibility: NavigationSplitViewVisibility = .automatic

    public init(viewModel: WorkspaceViewModel) {
        self.viewModel = viewModel
    }

    public var body: some View {
        Group {
            if horizontalSizeClass == .regular {
                regularWorkspaceLayout
            } else {
                compactWorkspaceLayout
            }
        }
        .tint(viewModel.activeAccentTheme.override.primaryColor)
        .preferredColorScheme(viewModel.preferredColorScheme)
        // Also runs when the user comes back to a workspace that was taken off screen.
        .onAppear { viewModel.reload() }
        .sheet(isPresented: $viewModel.isSettingsPresented) {
            WorkspaceSettingsSplitView(viewModel: viewModel)
        }
        .sheet(isPresented: $viewModel.isQuickCreatePresented) {
            if viewModel.canChooseTemplate, let vault = viewModel.vault {
                CreateNoteDialogView(
                    initialTemplate: viewModel.newNotePaper,
                    creator: viewModel, folders: viewModel.activeFolders,
                    initialFolderID: viewModel.selectedFolderID,
                    allowsVault: vault.status == .unlocked,
                    startsInVault: viewModel.selectedSection == .vault
                ) { viewModel.openNote($0) }
                .inkPageSizedSheet()
            } else {
                QuickCreateNoteSheet(viewModel: viewModel)
            }
        }
        .sheet(item: $viewModel.vaultSheet, onDismiss: { viewModel.vaultSheetWasClosed() }) { sheet in
            if let vault = viewModel.vault {
                switch sheet {
                case .setUp: VaultSetupSheet(controller: vault)
                case .changePassphrase: VaultSetupSheet(controller: vault, mode: .changePassphrase)
                case .unlock: VaultUnlockSheet(controller: vault) { viewModel.vaultWasUnlocked() }
                }
            }
        }
        // Titles of vault notes are readable only while the vault is open.
        .onChange(of: viewModel.vault?.status) { viewModel.reload() }
        .sheet(isPresented: $viewModel.isMoveSheetPresented) {
            MoveSelectedNotesSheet(viewModel: viewModel)
        }
        .sheet(
            isPresented: Binding(
                get: { viewModel.pdfImporter.isImporting },
                set: { isPresented in
                    if !isPresented { viewModel.pdfImporter.cancel() }
                }
            ),
            onDismiss: { viewModel.presentPendingPdfErrorIfNeeded() }
        ) {
            if let prompt = viewModel.pdfImporter.passwordPrompt {
                PdfPasswordSheet(
                    fileName: prompt.fileName,
                    errorMessage: prompt.errorMessage,
                    isUnlocking: prompt.isUnlocking,
                    onSubmit: { viewModel.pdfImporter.submitPassword($0) },
                    onCancel: { viewModel.pdfImporter.cancel() }
                )
            } else {
                PdfImportProgressSheet(
                    fileName: viewModel.pdfImporter.fileName,
                    stage: viewModel.pdfImporter.stage,
                    onCancel: { viewModel.pdfImporter.cancel() }
                )
            }
        }
        .fileImporter(
            isPresented: $viewModel.isPdfImporterPresented,
            allowedContentTypes: [.pdf],
            allowsMultipleSelection: false
        ) { result in
            switch result {
            case .success(let urls):
                if let url = urls.first {
                    viewModel.importPdf(from: url)
                }
            case .failure(let error):
                viewModel.alertMessage = "Could not open the selected file. \(error.localizedDescription)"
            }
        }
        .alert(
            "Workspace Notice",
            isPresented: Binding(
                // The quick create sheet shows its own alert.
                get: { viewModel.alertMessage != nil && !viewModel.isQuickCreatePresented },
                set: { isPresented in
                    if !isPresented {
                        viewModel.alertMessage = nil
                    }
                }
            )
        ) {
            Button("OK", role: .cancel) {
                viewModel.alertMessage = nil
            }
        } message: {
            Text(viewModel.alertMessage ?? "")
        }
    }

    // MARK: - Regular Width (iPad Full Screen, Stage Manager & Split View)

    private var regularWorkspaceLayout: some View {
        NavigationSplitView(columnVisibility: $columnVisibility) {
            FolderSidebarView(viewModel: viewModel)
                .navigationTitle("InkForge")
        } detail: {
            workspaceDetailContent(isCompact: false)
        }
        .navigationSplitViewStyle(.balanced)
    }

    // MARK: - Compact Width (iPhone / Narrow Split View)

    private var compactWorkspaceLayout: some View {
        NavigationStack {
            workspaceDetailContent(isCompact: true)
                .toolbar {
                    ToolbarItem(placement: .topBarLeading) {
                        compactSectionMenu
                    }
                }
        }
    }

    // MARK: - Shared Detail Content + Adaptive Overlays

    private func workspaceDetailContent(isCompact: Bool) -> some View {
        ZStack(alignment: .bottom) {
            NoteGridView(viewModel: viewModel)
                .background(InkTheme.surfaceGrouped.ignoresSafeArea())
                .safeAreaInset(edge: .top, spacing: 0) {
                    if viewModel.selectedSection == .vault, let vault = viewModel.vault {
                        VaultBar(vault: vault) { viewModel.vaultSheet = $0 }
                    }
                }

            if viewModel.isSelectionMode {
                BatchActionBar(viewModel: viewModel)
                    .padding(.horizontal, 16)
                    .padding(.bottom, 12)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            } else if isCompact && !viewModel.isInTrashSection {
                PhoneQuickCreatePill(viewModel: viewModel)
                    .padding(.bottom, 14)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            }
        }
        .animation(
            InkTheme.interactiveAnimation(reduceMotion: reduceMotion),
            value: viewModel.isSelectionMode
        )
        .alert(
            deletionTitle, isPresented: deletionPresented, presenting: viewModel.pendingDeletion
        ) { ids in
            Button("Delete", role: .destructive) { viewModel.confirmDeletion(ids) }
            Button("Cancel", role: .cancel) { viewModel.pendingDeletion = nil }
        } message: { _ in
            Text("This cannot be undone.")
        }
        .navigationTitle(viewModel.currentSectionTitle)
        .navigationBarTitleDisplayMode(.large)
        .toolbar {
            ToolbarItemGroup(placement: .topBarTrailing) {
                primaryToolbarAction(isCompact: isCompact)

                Button {
                    if viewModel.isSelectionMode {
                        viewModel.exitSelectionMode()
                    } else {
                        viewModel.enterSelectionMode()
                    }
                } label: {
                    Text(viewModel.isSelectionMode ? "Done" : "Select")
                        .font(.subheadline.weight(.medium))
                        .inkMinimumTapTarget()
                }
                .accessibilityLabel(viewModel.isSelectionMode ? "Exit selection mode" : "Select notes")

                if isCompact {
                    Button {
                        viewModel.isSettingsPresented = true
                    } label: {
                        Image(systemName: "gearshape")
                            .inkMinimumTapTarget()
                    }
                    .accessibilityLabel("Workspace settings")
                }
            }
        }
    }

    @ViewBuilder
    private func primaryToolbarAction(isCompact: Bool) -> some View {
        if viewModel.isInTrashSection {
            if viewModel.hasTrashedNotes {
                Button(role: .destructive) {
                    viewModel.requestEmptyTrash()
                } label: {
                    Text("Delete All Trashed Notes").inkMinimumTapTarget()
                }
            }
        } else if !isCompact && !viewModel.isSelectionMode {
            if viewModel.canImportPdf && viewModel.selectedSection != .vault {
                importPdfToolbarButton
            }
            Button {
                viewModel.isQuickCreatePresented = true
            } label: {
                Label("New Note", systemImage: "square.and.pencil")
                    .inkMinimumTapTarget()
            }
            .accessibilityLabel("Create new note")
        } else if isCompact && !viewModel.isSelectionMode && viewModel.canImportPdf && viewModel.selectedSection != .vault {
            importPdfToolbarButton
        }
    }

    private var importPdfToolbarButton: some View {
        Button {
            #if DEBUG && targetEnvironment(simulator)
            if let testPath = UserDefaults.standard.string(forKey: "InkUITestImportPdf"),
               !testPath.isEmpty {
                viewModel.importPdf(from: URL(fileURLWithPath: testPath))
                return
            }
            #endif
            viewModel.isPdfImporterPresented = true
        } label: {
            Label("Import PDF", systemImage: "doc.badge.plus")
                .inkMinimumTapTarget()
        }
        .disabled(viewModel.pdfImporter.isImporting)
        .accessibilityLabel("Import PDF")
        .accessibilityIdentifier("workspace.importPdf")
    }

    private var deletionTitle: String {
        let count = viewModel.pendingDeletion?.count ?? 0
        return count == 1 ? "Delete 1 note permanently?" : "Delete \(count) notes permanently?"
    }

    private var deletionPresented: Binding<Bool> {
        Binding(
            get: { viewModel.pendingDeletion != nil },
            set: { if !$0 { viewModel.pendingDeletion = nil } }
        )
    }

    private var compactSectionMenu: some View {
        Menu {
            Button {
                viewModel.selectedSection = .allNotes
            } label: {
                Label("All Notes", systemImage: "doc.on.doc")
            }

            Button {
                viewModel.selectedSection = .favorites
            } label: {
                Label("Favorites", systemImage: "star")
            }

            if viewModel.canUseVault {
                Button {
                    viewModel.selectedSection = .vault
                } label: {
                    Label("Vault", systemImage: "lock.shield")
                }
            }

            Button {
                viewModel.selectedSection = .trash
            } label: {
                Label("Trash", systemImage: "trash")
            }

            if !viewModel.activeFolders.isEmpty {
                Section("Folders") {
                    preparedToolItems(viewModel.activeFolders, id: \.id) { folder in
                        Button {
                            viewModel.selectedSection = .folder(folder.id)
                        } label: {
                            Label(
                                folder.name,
                                systemImage: folder.isLocked ? "lock.fill" : folder.iconName
                            )
                        }
                    }
                }
            }

            if !viewModel.allTags.isEmpty {
                Section("Tags") {
                    preparedToolItems(viewModel.allTags, id: \.self) { tag in
                        Button {
                            viewModel.selectedSection = .tag(tag)
                        } label: {
                            Label("#\(tag)", systemImage: "number")
                        }
                    }
                }
            }
        } label: {
            Label("Library", systemImage: "sidebar.left")
                .inkMinimumTapTarget()
        }
        .accessibilityLabel("Browse library sections and folders")
    }
}

// MARK: - Move Destination Sheet

private struct MoveSelectedNotesSheet: View {
    @Bindable var viewModel: WorkspaceViewModel
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            List {
                Button {
                    viewModel.moveSelectedNotes(toFolderID: nil)
                    dismiss()
                } label: {
                    Label("All Notes (No Folder)", systemImage: "tray")
                        .font(.body)
                        .inkMinimumTapTarget(alignment: .leading)
                }

                Section("Folders") {
                    preparedToolItems(viewModel.activeFolders, id: \.id) { folder in
                        Button {
                            viewModel.moveSelectedNotes(toFolderID: folder.id)
                            dismiss()
                        } label: {
                            HStack(spacing: 12) {
                                Image(systemName: folder.iconName)
                                    .foregroundStyle(InkTheme.color(fromHex: folder.colorHex))
                                Text(folder.name)
                                    .font(.body)
                                    .foregroundStyle(InkTheme.textPrimary)
                                Spacer()
                                if folder.isLocked {
                                    Image(systemName: "lock.fill")
                                        .font(.caption)
                                        .foregroundStyle(InkTheme.textSecondary)
                                }
                            }
                            .inkMinimumTapTarget(alignment: .leading)
                        }
                    }
                }
            }
            .navigationTitle("Move \(viewModel.selectedNoteIDs.count) Note(s)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") {
                        dismiss()
                    }
                    .inkMinimumTapTarget()
                }
            }
        }
    }
}

private extension View {
    /// More room than the small form sheet, where the system offers it.
    @ViewBuilder func inkPageSizedSheet() -> some View {
        if #available(iOS 18.0, *) {
            presentationSizing(.page)
        } else {
            self
        }
    }
}
