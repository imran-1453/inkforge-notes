import SwiftUI
import UIKit

public struct CreateNoteDialogView: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.dynamicTypeSize) private var textSize
    @State private var template: PaperTemplate
    @State private var folderID: String?
    @State private var title = ""
    @State private var inVault = false
    @State private var showsCover = false
    @State private var busy = false
    @State private var failed = false
    private let source: any PaperTemplateSource
    private let creator: any TemplatedNoteCreating
    private let folders: [WorkspaceFolder]
    private let allowsVault: Bool
    private let onCreated: (WorkspaceNote) -> Void

    public init(
        initialTemplate: PaperTemplate = .blank, source: any PaperTemplateSource = RustPaperTemplateSource(),
        creator: any TemplatedNoteCreating, folders: [WorkspaceFolder] = [], initialFolderID: String? = nil,
        allowsVault: Bool = false, startsInVault: Bool = false, onCreated: @escaping (WorkspaceNote) -> Void
    ) {
        _template = State(initialValue: initialTemplate)
        _folderID = State(initialValue: initialFolderID)
        _inVault = State(initialValue: allowsVault && startsInVault)
        self.source = source
        self.creator = creator
        self.folders = folders
        self.allowsVault = allowsVault
        self.onCreated = onCreated
    }

    public var body: some View {
        NavigationStack {
            GeometryReader { geometry in
                // A sheet on an upright iPad is about 580 pt wide.
                if geometry.size.width >= (textSize.isAccessibilitySize ? 700 : 560) {
                    let half = (geometry.size.width - 1) / 2
                    HStack(spacing: 0) {
                        ScrollView { preview }.frame(width: half)
                        Divider()
                        ScrollView { settings }.frame(width: half)
                    }
                } else {
                    ScrollView {
                        preview
                        settings
                    }
                }
            }
            .navigationTitle("New Note")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }.inkMinimumTapTarget().disabled(busy)
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Create") { Task { await create() } }.inkMinimumTapTarget().disabled(busy)
                }
            }
            .background(InkTheme.surfaceGrouped)
            .interactiveDismissDisabled(busy)
        }
    }

    private var preview: some View {
        VStack(spacing: 12) {
            // Keep the paper and its title in the layout when showing the cover.
            LivePaperPreviewCanvas(template: template, source: source)
                .frame(maxHeight: 360)
                .opacity(showsCover ? 0 : 1)
                .accessibilityHidden(showsCover)
                .overlay {
                    if showsCover { coverPreview }
                }

            Text(displayTitle)
                .font(.headline)
                .multilineTextAlignment(.center)
                .opacity(showsCover ? 0 : 1)
                .accessibilityHidden(showsCover)
            Button(showsCover ? "Show Paper" : "Show Cover") { showsCover.toggle() }.inkMinimumTapTarget()
        }
        .foregroundStyle(InkTheme.textPrimary)
        .padding(16).frame(maxWidth: .infinity)
    }

    private var coverPreview: some View {
        RoundedRectangle(cornerRadius: InkTheme.Radius.noteCard)
            .fill(InkTheme.accentTintFill())
            .overlay {
                Text(displayTitle)
                    .font(.title2)
                    .multilineTextAlignment(.center)
                    .lineLimit(3)
                    .padding(12)
            }
            .clipped()
    }

    private var settings: some View {
        VStack(alignment: .leading, spacing: 12) {
            TextField("Note title", text: $title, prompt: Text("Untitled Note"))
                .textFieldStyle(.roundedBorder).inkMinimumTapTarget(alignment: .leading)
            if !folders.isEmpty {
                ChoiceRow("Folder", selection: $folderID, options: [(value: String?.none, name: "All Notes")]
                    + folders.map { (value: Optional($0.id), name: $0.name) })
            }
            if allowsVault { Toggle("Save in Vault", isOn: $inVault).inkMinimumTapTarget() }
            PaperSettings(template: $template, source: source)
            if failed { Text("The note could not be created.").foregroundStyle(InkTheme.statusDestructive) }
        }
        .padding(16).disabled(busy)
    }

    private var displayTitle: String {
        let trimmed = title.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? "Untitled Note" : trimmed
    }

    private func create() async {
        guard !busy else { return }
        busy = true
        defer { busy = false }
        do {
            let note = try await creator.createNote(title: displayTitle, folderID: folderID, template: template,
                                                    inVault: allowsVault && inVault)
            dismiss()
            onCreated(note)
        } catch { failed = true }
    }
}

struct PaperSettings: View {
    @Binding var template: PaperTemplate
    let source: any PaperTemplateSource
    /// Pages that exist keep their size.
    var showsPageSize = true
    @State private var presets: [PaperTemplate] = []
    @State private var failed = false

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ChoiceRow("Template", selection: Binding(get: { template.id }, set: { select($0) }), options: papers)
            if failed { Text("Templates could not be loaded.").foregroundStyle(InkTheme.statusDestructive) }
            if showsPageSize { pageSize }
            ColorPicker("Paper color", selection: color($template.backgroundRgba), supportsOpacity: false)
                .inkMinimumTapTarget()
            Button("Use Warm Cream") { template.backgroundRgba = 0xFFFEEAFF }.inkMinimumTapTarget()
            ColorPicker("Line color", selection: color($template.primaryLineRgba), supportsOpacity: false)
                .inkMinimumTapTarget()
            Text("Spacing \(template.spacingPt, specifier: "%.1f") pt")
            HStack {
                step("minus", label: "Decrease spacing", delta: -0.5)
                Slider(value: $template.spacingPt, in: 12...48).accessibilityLabel("Line spacing")
                    .accessibilityValue("\(template.spacingPt, specifier: "%.1f") points").inkMinimumTapTarget()
                step("plus", label: "Increase spacing", delta: 0.5)
            }.tint(InkTheme.accentPrimary())
        }
        .task {
            do { presets = try await source.presets() }
            catch { if !Task.isCancelled { failed = true } }
        }
    }

    @ViewBuilder private var pageSize: some View {
        ChoiceRow("Page size", selection: Binding(get: { template.paperSize.kind }, set: {
            template.paperSize = .init($0)
        }), options: PaperTemplate.Size.Kind.allCases.map { (value: $0, name: $0.name) })
        if template.paperSize.kind == .custom {
            dimension("Width (pt)", width: true)
            dimension("Height (pt)", width: false)
        }
        ChoiceRow("Orientation", selection: $template.orientation,
                  options: PaperTemplate.Orientation.allCases.map { (value: $0, name: $0.rawValue.capitalized) })
    }

    /// A paper that is not in the catalog, such as an older one, stays selectable.
    private var papers: [(value: String, name: String)] {
        let known = presets.contains { $0.id == template.id } ? presets : [template] + presets
        return known.map { (value: $0.id, name: $0.style.name) }
    }

    private func select(_ id: String) {
        guard var preset = presets.first(where: { $0.id == id }) else { return }
        preset.paperSize = template.paperSize
        preset.orientation = template.orientation
        preset.backgroundRgba = template.backgroundRgba
        preset.primaryLineRgba = template.primaryLineRgba
        template = preset
    }

    private func step(_ icon: String, label: String, delta: Float) -> some View {
        Button {
            template.spacingPt = min(48, max(12, template.spacingPt + delta))
        } label: {
            Image(systemName: icon).inkMinimumTapTarget().contentShape(Rectangle())
        }.buttonStyle(.plain).accessibilityLabel(label)
    }

    private func dimension(_ label: String, width: Bool) -> some View {
        TextField(label, value: Binding(get: {
            width ? template.paperSize.widthPt ?? 595 : template.paperSize.heightPt ?? 842
        }, set: {
            let value = min(14_400, max(72, $0))
            template.paperSize = .init(.custom, width: width ? value : template.paperSize.widthPt ?? 595,
                                       height: width ? template.paperSize.heightPt ?? 842 : value)
        }), format: .number)
        .keyboardType(.decimalPad).accessibilityLabel(label).inkMinimumTapTarget(alignment: .leading)
    }

    private func color(_ rgba: Binding<UInt32>) -> Binding<Color> {
        Binding(get: { InkRGBA(hex: rgba.wrappedValue >> 8).color }, set: {
            var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
            guard UIColor($0).getRed(&r, green: &g, blue: &b, alpha: &a) else { return }
            let channel = { (value: CGFloat) in UInt32((min(1, max(0, value)) * 255).rounded()) }
            rgba.wrappedValue = (channel(r) << 24) | (channel(g) << 16) | (channel(b) << 8) | 255
        })
    }
}
