import Foundation
import InkColdBridge

public struct PaperTemplate: Codable, Sendable, Equatable {
    public enum Style: String, Codable, Sendable, CaseIterable {
        case blank, ruled, collegeRule, grid, dotGrid, cornellRuled, cornellGrid, mcKinsey
        case singleColumnMargin, twoColumnEqual, twoColumnLeft, threeColumn, musicStaff
        case isometricGrid, hexGrid, ebbinghausReview

        var name: String {
            switch self {
            case .blank: "Blank"
            case .ruled: "Ruled"
            case .collegeRule: "College Ruled"
            case .grid: "Grid"
            case .dotGrid: "Dot Grid"
            case .cornellRuled: "Cornell Ruled"
            case .cornellGrid: "Cornell Grid"
            case .mcKinsey: "McKinsey"
            case .singleColumnMargin: "Single Column with Margin"
            case .twoColumnEqual: "Two Equal Columns"
            case .twoColumnLeft: "Two Columns with Left Sidebar"
            case .threeColumn: "Three Columns"
            case .musicStaff: "Music Staff"
            case .isometricGrid: "Isometric Grid"
            case .hexGrid: "Hex Grid"
            case .ebbinghausReview: "Spaced Review"
            }
        }
    }

    public enum Orientation: String, Codable, Sendable, CaseIterable {
        case portrait, landscape
    }

    public struct Size: Codable, Sendable, Equatable {
        public enum Kind: String, Codable, Sendable, CaseIterable {
            case a3, a4, a5, a6, letter, legal, tabloid, custom
            var name: String { rawValue.first == "a" ? rawValue.uppercased() : rawValue.capitalized }
        }

        public let kind: Kind
        public let widthPt: Float?
        public let heightPt: Float?

        private enum CodingKeys: String, CodingKey {
            case kind, widthPt = "width_pt", heightPt = "height_pt"
        }

        init(_ kind: Kind, width: Float = 595, height: Float = 842) {
            self.kind = kind
            widthPt = kind == .custom ? width : nil
            heightPt = kind == .custom ? height : nil
        }

        public init(from decoder: any Decoder) throws {
            let fields = try decoder.container(keyedBy: CodingKeys.self)
            let kind = try fields.decode(Kind.self, forKey: .kind)
            if kind == .custom {
                self.init(kind, width: try fields.decode(Float.self, forKey: .widthPt),
                          height: try fields.decode(Float.self, forKey: .heightPt))
            } else {
                self.init(kind)
            }
        }
    }

    public enum SchemaVersion: UInt16, Codable, Sendable { case v1 = 1 }

    public struct Margins: Codable, Sendable, Equatable {
        public var left: Float, top: Float, right: Float, bottom: Float

        init(_ value: Float) { left = value; top = value; right = value; bottom = value }

        public init(from decoder: any Decoder) throws {
            var fields = try decoder.unkeyedContainer()
            left = try fields.decode(Float.self)
            top = try fields.decode(Float.self)
            right = try fields.decode(Float.self)
            bottom = try fields.decode(Float.self)
            guard fields.isAtEnd else {
                throw DecodingError.dataCorruptedError(in: fields, debugDescription: "Expected four margins")
            }
        }

        public func encode(to encoder: any Encoder) throws {
            var fields = encoder.unkeyedContainer()
            try fields.encode(left)
            try fields.encode(top)
            try fields.encode(right)
            try fields.encode(bottom)
        }
    }

    public var schemaVersion: SchemaVersion
    public var id: String
    public var style: Style
    public var paperSize: Size
    public var orientation: Orientation
    public var backgroundRgba: UInt32
    public var primaryLineRgba: UInt32
    public var accentLineRgba: UInt32
    public var spacingPt: Float
    public var lineWidthPt: Float
    public var marginsPt: Margins

    public static let blank = Self(
        schemaVersion: .v1, id: "blank", style: .blank, paperSize: Size(.a4), orientation: .portrait,
        backgroundRgba: .max, primaryLineRgba: 0x9FB4C9FF, accentLineRgba: 0xBC5360FF,
        spacingPt: 22.68, lineWidthPt: 0.5, marginsPt: Margins(28.35)
    )

}

extension PaperTemplate {
    public init(json: String) throws {
        self = try JSONDecoder().decode(Self.self, from: Data(json.utf8))
    }

    /// The same paper for a page whose size is already fixed.
    func fitted(to size: CGSize) -> PaperTemplate {
        var paper = self
        paper.paperSize = Size(.custom, width: Float(size.width), height: Float(size.height))
        paper.orientation = .portrait
        return paper
    }

    public func json() throws -> String {
        String(decoding: try JSONEncoder().encode(self), as: UTF8.self)
    }
}

public enum PaperTemplateScope: Sendable, Equatable { case currentPage, allPages }

public protocol PaperTemplateSource: Sendable {
    func presets() async throws -> [PaperTemplate]
    func shapes(for template: PaperTemplate) async throws -> [PaperShape]
}

public protocol TemplatedNoteCreating: Sendable {
    func createNote(title: String, folderID: String?, template: PaperTemplate, inVault: Bool) async throws -> WorkspaceNote
}

/// Bind this to the open document, active page and undo actor.
public protocol TemplateSwitching: Sendable {
    func applyTemplate(_ template: PaperTemplate, scope: PaperTemplateScope) async throws
}

public actor RustPaperTemplateSource: PaperTemplateSource {
    public init() {}

    public func presets() throws -> [PaperTemplate] {
        try templatePresets().map(PaperTemplate.init(json:))
    }

    public func shapes(for template: PaperTemplate) throws -> [PaperShape] {
        try templateShapes(templateSpecJson: template.json()).map { shape in
            switch shape {
            case let .fillRect(x, y, w, h, rgba): .fillRect(x, y, w, h, rgba)
            case let .line(x0, y0, x1, y1, width, rgba): .line(x0, y0, x1, y1, width, rgba)
            case let .dot(cx, cy, radius, rgba): .dot(cx, cy, radius, rgba)
            case let .strokeRect(x, y, w, h, width, rgba): .strokeRect(x, y, w, h, width, rgba)
            }
        }
    }
}
