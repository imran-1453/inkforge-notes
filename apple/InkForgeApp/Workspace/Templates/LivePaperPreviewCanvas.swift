import SwiftUI

@MainActor @Observable
final class PaperPreviewModel {
    private(set) var shapes: [PaperShape] = []
    private(set) var failed = false
    private var request = 0

    func load(_ template: PaperTemplate, from source: any PaperTemplateSource) async {
        guard !Task.isCancelled else { return }
        request += 1
        let current = request
        do {
            try await Task.sleep(for: .milliseconds(24))
            let result = try await source.shapes(for: template)
            guard current == request, !Task.isCancelled else { return }
            shapes = result
            failed = false
        } catch {
            guard current == request, !Task.isCancelled else { return }
            failed = true
        }
    }
}

public struct LivePaperPreviewCanvas: View {
    let template: PaperTemplate
    let source: any PaperTemplateSource
    @State private var preview = PaperPreviewModel()

    public init(template: PaperTemplate, source: any PaperTemplateSource = RustPaperTemplateSource()) {
        self.template = template
        self.source = source
    }

    public var body: some View {
        let shapes = preview.shapes
        VStack(spacing: 8) {
            if let page = PaperDrawing.pageBounds(shapes), page.width > 0, page.height > 0 {
                Canvas { graphics, size in
                    graphics.withCGContext { context in
                        let scale = min(size.width / page.width, size.height / page.height)
                        context.translateBy(x: (size.width - page.width * scale) / 2,
                                            y: (size.height - page.height * scale) / 2)
                        context.scaleBy(x: scale, y: scale)
                        PaperDrawing.draw(shapes, in: context, clippedTo: page)
                    }
                }
                .aspectRatio(page.width / page.height, contentMode: .fit)
                .shadow(color: .black.opacity(0.18), radius: 8, y: 4)
                .accessibilityLabel("Paper preview")
            } else if !preview.failed {
                ProgressView("Loading paper preview")
            }
            if preview.failed {
                Text("This paper could not be previewed.").foregroundStyle(InkTheme.statusDestructive)
            }
        }
        .task(id: template) { await preview.load(template, from: source) }
    }
}
