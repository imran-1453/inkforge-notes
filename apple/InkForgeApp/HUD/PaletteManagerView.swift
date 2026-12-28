import SwiftUI
import UIKit

public struct PaletteManagerView: View {
    private enum Editor: Equatable {
        case create, rename(String), importJSON, exportJSON

        var title: String {
            switch self {
            case .create: "New Palette"
            case .rename: "Rename Palette"
            case .importJSON: "Import Palette JSON"
            case .exportJSON: "Export Palette JSON"
            }
        }
    }

    private let model: ToolPaletteModel
    private let tool: PenSlotKind
    @State private var editor: Editor?
    @State private var entry = ""
    @State private var error: String?
    @State private var deleting: NamedColorPalette?

    public init(model: ToolPaletteModel, tool: PenSlotKind) {
        self.model = model
        self.tool = tool
    }

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 8) {
                Text("Palettes").font(.headline).accessibilityAddTraits(.isHeader)
                if let editor { editorView(editor) }
                else {
                    ViewThatFits(in: .horizontal) {
                        HStack { libraryActions }.fixedSize(horizontal: true, vertical: false)
                        VStack(alignment: .leading, spacing: 0) { libraryActions }
                    }
                    preparedToolItems(Array(model.library.palettes.enumerated()), id: \.element.id) { index, palette in
                        row(palette, index: index)
                    }
                }
                if let error { Text(error).font(.footnote).foregroundStyle(InkTheme.statusDestructive) }
            }
            .padding(12)
        }
        .scrollBounceBehavior(.basedOnSize)
        .frame(idealWidth: 300, maxWidth: 360)
        .confirmationDialog("Delete \(deleting?.name ?? "palette")?", isPresented: Binding(
            get: { deleting != nil }, set: { if !$0 { deleting = nil } }
        ), titleVisibility: .visible, presenting: deleting) { palette in
            Button("Delete Palette", role: .destructive) { model.deletePalette(id: palette.id) }
        }
    }

    private var libraryActions: some View {
        Group {
            Button { begin(.create) } label: { Label("New Palette", systemImage: "plus").inkMinimumTapTarget() }
            Button { begin(.importJSON) } label: { Label("Import JSON", systemImage: "square.and.arrow.down").inkMinimumTapTarget() }
        }
    }

    private func row(_ palette: NamedColorPalette, index: Int) -> some View {
        let active = model.activePalette(for: tool)?.id == palette.id
        return HStack(spacing: 8) {
            Button { model.setActivePalette(id: palette.id, for: tool) } label: {
                Label(palette.name, systemImage: active ? "checkmark.circle.fill" : "circle")
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .inkMinimumTapTarget(alignment: .leading)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(active ? .isSelected : [])
            Menu {
                Button("Duplicate") { model.copyPalette(id: palette.id) }
                if !palette.is_builtin {
                    Button("Rename") { begin(.rename(palette.id), text: palette.name) }
                }
                Button("Move Up") { model.movePalette(id: palette.id, to: index - 1) }.disabled(index == 0)
                Button("Move Down") { model.movePalette(id: palette.id, to: index + 1) }
                    .disabled(index == model.library.palettes.count - 1)
                Button("Export JSON") {
                    do { begin(.exportJSON, text: try model.exportPaletteJSON(id: palette.id)) }
                    catch { self.error = error.localizedDescription }
                }
                if !palette.is_builtin { Button("Delete", role: .destructive) { deleting = palette } }
            } label: {
                Image(systemName: "ellipsis").inkMinimumTapTarget()
            }
            .accessibilityLabel("Options for \(palette.name)")
        }
        .padding(.leading, 10)
        .background(InkTheme.surfaceGrouped, in: RoundedRectangle(cornerRadius: 10))
    }

    private func editorView(_ editor: Editor) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(editor.title).font(.subheadline).accessibilityAddTraits(.isHeader)
            switch editor {
            case .create, .rename:
                TextField("Palette Name", text: $entry).textFieldStyle(.roundedBorder)
                    .inkMinimumTapTarget(alignment: .leading).onSubmit { save(editor) }
            case .importJSON:
                TextEditor(text: $entry)
                    .font(.body.monospaced()).frame(minHeight: 130)
                    .textInputAutocapitalization(.never).autocorrectionDisabled()
                    .accessibilityLabel("Palette JSON")
            case .exportJSON:
                Text(entry).font(.caption.monospaced()).textSelection(.enabled)
                    .accessibilityLabel("Palette JSON").accessibilityValue(entry)
            }
            HStack {
                Button(action: closeEditor) { Text(editor == .exportJSON ? "Done" : "Cancel").inkMinimumTapTarget() }
                Spacer(minLength: 0)
                Button { save(editor) } label: { Text(actionTitle(editor)).inkMinimumTapTarget() }
            }
        }
    }

    private func actionTitle(_ editor: Editor) -> String {
        switch editor {
        case .importJSON: "Import"
        case .exportJSON: "Copy JSON"
        default: "Save"
        }
    }

    private func begin(_ editor: Editor, text: String = "") { self.editor = editor; entry = text; error = nil }
    private func closeEditor() { editor = nil; entry = ""; error = nil }

    private func save(_ editor: Editor) {
        switch editor {
        case .create:
            guard let id = model.createPalette(name: entry) else { error = "Enter a palette name."; return }
            model.setActivePalette(id: id, for: tool)
        case .rename(let id):
            guard !entry.unicodeScalars.allSatisfy({ $0.properties.isWhitespace }) else {
                error = "Enter a palette name."
                return
            }
            model.renamePalette(id: id, name: entry)
        case .importJSON:
            do { try model.importPaletteJSON(entry) }
            catch { self.error = error.localizedDescription; return }
        case .exportJSON:
            UIPasteboard.general.string = entry
        }
        closeEditor()
    }
}
