import SwiftUI

public struct TemplateSwitcherSheet: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.dynamicTypeSize) private var textSize
    @State private var template: PaperTemplate
    @State private var busy = false
    @State private var failed = false
    private let source: any PaperTemplateSource
    private let switcher: any TemplateSwitching

    public init(
        initialTemplate: PaperTemplate, source: any PaperTemplateSource = RustPaperTemplateSource(),
        switcher: any TemplateSwitching
    ) {
        _template = State(initialValue: initialTemplate)
        self.source = source
        self.switcher = switcher
    }

    public var body: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: 16) {
                    LivePaperPreviewCanvas(template: template, source: source).frame(maxHeight: 320)
                    Text("Changes apply to paper pages. PDF pages keep their original layout.")
                        .font(.footnote).foregroundStyle(InkTheme.textSecondary)
                    PaperSettings(template: $template, source: source, showsPageSize: false)
                    if failed {
                        Text("The template could not be applied.").foregroundStyle(InkTheme.statusDestructive)
                    }
                }.padding(16)
            }
            .safeAreaInset(edge: .bottom) {
                let layout = textSize.isAccessibilitySize ? AnyLayout(VStackLayout()) : AnyLayout(HStackLayout())
                layout {
                    action("Current Page", scope: .currentPage)
                    action("All Pages", scope: .allPages)
                }
                .padding(.horizontal, 16).padding(.vertical, 8)
                .background(InkTheme.surfaceGrouped)
            }
            .disabled(busy)
            .navigationTitle("Change Template")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }.inkMinimumTapTarget().disabled(busy)
                }
            }
            .background(InkTheme.surfaceGrouped)
            .interactiveDismissDisabled(busy)
        }
    }

    private func action(_ title: String, scope: PaperTemplateScope) -> some View {
        Button {
            Task {
                guard !busy else { return }
                busy = true
                defer { busy = false }
                do {
                    try await apply(scope, template: template)
                    dismiss()
                } catch { failed = true }
            }
        } label: {
            Text(title).frame(minHeight: InkTheme.HIG.minimumTapTarget).frame(maxWidth: .infinity)
        }
        .buttonStyle(.borderedProminent).tint(InkTheme.accentPrimary())
    }

    func apply(_ scope: PaperTemplateScope, template: PaperTemplate) async throws {
        try await switcher.applyTemplate(template, scope: scope)
    }
}
