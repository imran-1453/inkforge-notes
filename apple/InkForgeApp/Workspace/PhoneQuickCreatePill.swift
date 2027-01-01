import SwiftUI

/// Compact iPhone bottom-center Liquid Glass thumb-zone pill (`+ New Note` + `Voice Record`)
/// complying with Spec 09 §7.1 and >= 44x44pt Apple HIG tap targets.
public struct PhoneQuickCreatePill: View {
    @Bindable private var viewModel: WorkspaceViewModel

    public init(viewModel: WorkspaceViewModel) {
        self.viewModel = viewModel
    }

    public var body: some View {
        HStack(spacing: 4) {
            Button {
                viewModel.isQuickCreatePresented = true
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "plus")
                        .font(.subheadline.weight(.semibold))
                    Text("New Note")
                        .font(.subheadline.weight(.semibold))
                }
                .foregroundStyle(viewModel.activeAccentTheme.override.onPrimaryColor)
                .padding(.horizontal, 18)
                .inkMinimumTapTarget()
                .background(
                    Capsule()
                        .fill(viewModel.activeAccentTheme.override.primaryColor)
                )
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Create a new note")

            if viewModel.canRecordVoice {
                Divider()
                    .frame(height: 24)
                    .overlay(InkTheme.dividerSubtle)

                Button {
                    viewModel.startVoiceNote()
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "mic.fill")
                            .font(.subheadline.weight(.semibold))
                        Text("Voice")
                            .font(.subheadline.weight(.medium))
                    }
                    .foregroundStyle(InkTheme.textPrimary)
                    .padding(.horizontal, 14)
                    .inkMinimumTapTarget()
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Start a voice-synced note")
            }
        }
        .padding(6)
        .inkGlassCapsuleSurface()
    }
}

/// Adaptive quick-create sheet opened from `PhoneQuickCreatePill` or iPad toolbar.
/// Uses a clean single-column Form on compact widths and side-by-side preview on regular widths
/// with zero nested horizontal ScrollViews and >= 44x44pt controls.
public struct QuickCreateNoteSheet: View {
    @Bindable private var viewModel: WorkspaceViewModel
    @Environment(\.dismiss) private var dismiss
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass

    @State private var noteTitle: String = ""
    @State private var selectedFolderID: String?
    @State private var selectedTemplate: PaperTemplate.Style

    public init(viewModel: WorkspaceViewModel) {
        self.viewModel = viewModel
        _selectedTemplate = State(initialValue: viewModel.canChooseTemplate ? viewModel.defaultPaperTemplate : .blank)
        if case .folder(let fid) = viewModel.selectedSection {
            _selectedFolderID = State(initialValue: fid)
        } else {
            _selectedFolderID = State(initialValue: nil)
        }
    }

    public var body: some View {
        NavigationStack {
            Group {
                if horizontalSizeClass == .regular {
                    HStack(spacing: 0) {
                        paperPreviewColumn
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                            .background(InkTheme.surfaceGrouped)

                        Divider()

                        creationFormColumn
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                    }
                } else {
                    creationFormColumn
                }
            }
            .navigationTitle("New Note")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") {
                        dismiss()
                    }
                    .disabled(viewModel.isCreatingNote)
                    .inkMinimumTapTarget()
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Create") {
                        Task {
                            // On failure the sheet stays open and shows why.
                            guard let note = await viewModel.createNote(
                                title: noteTitle,
                                folderID: selectedFolderID,
                                template: selectedTemplate
                            ) else { return }
                            dismiss()
                            viewModel.openNote(note)
                        }
                    }
                    .disabled(viewModel.isCreatingNote)
                    .font(.headline)
                    .inkMinimumTapTarget()
                }
            }
            .alert(
                "Workspace Notice",
                isPresented: Binding(
                    get: { viewModel.alertMessage != nil },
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
        .presentationDetents([.medium, .large])
        .interactiveDismissDisabled(viewModel.isCreatingNote)
    }

    private var paperPreviewColumn: some View {
        VStack(spacing: 16) {
            ZStack {
                RoundedRectangle(cornerRadius: InkTheme.Radius.noteCard, style: .continuous)
                    .fill(
                        InkTheme.paperPreviewColor(
                            warmth: viewModel.appearanceConfig.paper_warmth,
                            smartDarkEnabled: viewModel.appearanceConfig.smart_dark_paper_enabled
                        )
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: InkTheme.Radius.noteCard, style: .continuous)
                            .strokeBorder(InkTheme.dividerSubtle, lineWidth: 1)
                    )
                    .shadow(color: Color.black.opacity(0.08), radius: 12, x: 0, y: 4)

                VStack(spacing: 8) {
                    Image(systemName: templateSymbol(selectedTemplate))
                        .font(.largeTitle)
                        .foregroundStyle(viewModel.activeAccentTheme.override.primaryColor)
                    Text(selectedTemplate.name)
                        .font(.headline)
                        .foregroundStyle(
                            viewModel.appearanceConfig.smart_dark_paper_enabled
                                ? InkTheme.inkSmartLight.color
                                : InkTheme.paperSmartDark.color
                        )
                }
            }
            .aspectRatio(0.75, contentMode: .fit)
            .frame(maxWidth: 240)

            Text(noteTitle.isEmpty ? "Untitled Note" : noteTitle)
                .font(.headline)
                .foregroundStyle(InkTheme.textPrimary)
                .lineLimit(2)
                .multilineTextAlignment(.center)
        }
        .padding(24)
    }

    private var creationFormColumn: some View {
        Form {
            Section("Title") {
                TextField("Untitled Note", text: $noteTitle)
                    .font(.body)
                    .frame(minHeight: InkTheme.HIG.minimumTapTarget)
            }

            Section("Destination Folder") {
                Picker("Folder", selection: $selectedFolderID) {
                    Text("All Notes").tag(String?.none)
                    preparedToolItems(viewModel.activeFolders, id: \.id) { folder in
                        Text(folder.name).tag(String?.some(folder.id))
                    }
                }
                .frame(minHeight: InkTheme.HIG.minimumTapTarget)
            }

            if viewModel.canChooseTemplate {
                Section("Paper Template") {
                    Picker("Template", selection: $selectedTemplate) {
                        preparedToolItems(PaperTemplate.Style.allCases, id: \.self) { option in
                            Text(option.name).tag(option)
                        }
                    }
                    .pickerStyle(.inline)
                }
            }
        }
    }

    private func templateSymbol(_ option: PaperTemplate.Style) -> String {
        switch option {
        case .blank: "doc"
        case .ruled, .collegeRule: "text.alignleft"
        case .grid: "grid"
        case .dotGrid: "circle.grid.3x3"
        case .cornellRuled, .cornellGrid: "rectangle.split.2x1"
        default: "doc.text"
        }
    }
}
