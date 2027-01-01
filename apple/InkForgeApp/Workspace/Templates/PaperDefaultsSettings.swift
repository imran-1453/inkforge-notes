import Foundation
import Observation

/// Shared by the windows of one workspace.
@MainActor
@Observable
final class PaperDefaultsSettings {
    static let sizes = PaperTemplate.Size.Kind.allCases.filter { $0 != .custom }

    struct Selection {
        var size: PaperTemplate.Size.Kind = .a4
        var style: PaperTemplate.Style = .blank
    }

    var selection: Selection {
        didSet {
            guard let key else { return }
            UserDefaults.standard.set(
                ["size": selection.size.rawValue, "style": selection.style.rawValue], forKey: key
            )
        }
    }

    private let key: String?
    private let presets: [PaperTemplate]

    init(workspaceID: String? = nil, presets: [PaperTemplate] = []) {
        let key = workspaceID.map { "InkPaperDefaults.\($0)" }
        self.key = key
        self.presets = presets
        let saved = key.flatMap { UserDefaults.standard.dictionary(forKey: $0) }
        var selection = Selection()
        if let rawSize = saved?["size"] as? String,
           let size = PaperTemplate.Size.Kind(rawValue: rawSize), Self.sizes.contains(size) {
            selection.size = size
        }
        if let rawStyle = saved?["style"] as? String, let style = PaperTemplate.Style(rawValue: rawStyle) {
            selection.style = style
        }
        self.selection = selection
    }

    func paper(style: PaperTemplate.Style? = nil) -> PaperTemplate {
        let style = style ?? selection.style
        var paper = presets.first { $0.style == style } ?? .blank
        paper.id = style.rawValue
        paper.style = style
        paper.paperSize = .init(selection.size)
        return paper
    }
}
