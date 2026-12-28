import Foundation
import Observation

public struct NamedColorPalette: Codable, Equatable, Identifiable, Sendable {
    public let palette_id: String
    public var name: String
    public let is_builtin: Bool
    public var swatches_rgba_packed: [UInt32]
    public var id: String { palette_id }

    public init(palette_id: String, name: String, is_builtin: Bool, swatches_rgba_packed: [UInt32]) {
        self.palette_id = palette_id
        self.name = name
        self.is_builtin = is_builtin
        self.swatches_rgba_packed = swatches_rgba_packed
    }

    fileprivate static func isBlank(_ text: String) -> Bool {
        text.unicodeScalars.allSatisfy { $0.properties.isWhitespace }
    }

    fileprivate var isValid: Bool {
        !Self.isBlank(id) && !Self.isBlank(name) && swatches_rgba_packed.count <= 50
    }
}

public struct ToolPaletteLibrary: Codable, Equatable, Sendable {
    public var schema_version: UInt16
    public var active_palette_by_tool: [String: String]
    public var recent_colors_rgba_packed: [UInt32]
    public var palettes: [NamedColorPalette]

    public init(schema_version: UInt16 = 1, active_palette_by_tool: [String: String],
                recent_colors_rgba_packed: [UInt32], palettes: [NamedColorPalette]) {
        self.schema_version = schema_version
        self.active_palette_by_tool = active_palette_by_tool
        self.recent_colors_rgba_packed = recent_colors_rgba_packed
        self.palettes = palettes
    }

    public static let factory: Self = {
        let classic = NamedColorPalette(
            palette_id: "builtin-classic-ink", name: "Klasik Mürekkep", is_builtin: true,
            swatches_rgba_packed: [0xFF1F1612, 0xFFD84E1D, 0xFF2626DC, 0xFF4AA316, 0xFFED3A7C, 0xFF0C58EA]
        )
        // Rust stores these legacy swatches as straight RGBA bytes.
        let pastel = NamedColorPalette(
            palette_id: "builtin-pastel-highlighter", name: "Pastel Fosforlu", is_builtin: true,
            swatches_rgba_packed: [0x808AF0FE, 0x80D0F7BB, 0x80FEDBBF, 0x80E8CFFB, 0x80FED6DD, 0x80AAD7FE]
        )
        let tape = NamedColorPalette(
            palette_id: "builtin-study-tape", name: "Çalışma Bandı", is_builtin: true,
            swatches_rgba_packed: [0xFFF6823B, 0xFF81B910, 0xFF0B9EF5, 0xFF9948EC]
        )
        let laser = NamedColorPalette(
            palette_id: "builtin-laser-glow", name: "Lazer İşaretçi", is_builtin: true,
            swatches_rgba_packed: [0xFF4444EF, 0xFFF6823B, 0xFF5EC522]
        )
        var active = Dictionary(uniqueKeysWithValues: [
            "fountain", "ballpoint", "pencil", "technical", "calligraphy", "watercolor", "dashed"
        ].map { ($0, classic.id) })
        active["highlighter"] = pastel.id
        active["maskingTape"] = tape.id
        active["laser"] = laser.id
        return Self(active_palette_by_tool: active, recent_colors_rgba_packed: Array(classic.swatches_rgba_packed.prefix(2)),
                    palettes: [classic, pastel, tape, laser])
    }()

    fileprivate var isValid: Bool {
        let ids = Set(palettes.map { Data($0.id.utf8) })
        return schema_version > 0 && recent_colors_rgba_packed.count <= 16 &&
            ids.count == palettes.count && Set(palettes.map(\.id)).count == palettes.count &&
            palettes.allSatisfy(\.isValid) &&
            active_palette_by_tool.allSatisfy { PenSlotKind(rawValue: $0.key) != nil && ids.contains(Data($0.value.utf8)) }
    }
}

@MainActor @Observable
public final class ToolPaletteModel {
    public static let maxSwatches = 50
    public static let maxImportBytes = 16_384

    public enum TransferError: LocalizedError {
        case tooLarge, invalidJSON, missingID, missingName, tooManyColors, missingPalette

        public var errorDescription: String? {
            switch self {
            case .tooLarge: "Palette JSON must be 16 KB or less."
            case .invalidJSON: "Invalid palette JSON. Use a palette export with unsigned RGBA values."
            case .missingID: "The palette ID is required."
            case .missingName: "Enter a palette name."
            case .tooManyColors: "A palette can contain up to 50 colors."
            case .missingPalette: "This palette is no longer available."
            }
        }
    }

    private struct ColorChange {
        let tool: PenSlotKind
        let previous: UInt32
        let current: UInt32
    }

    public private(set) var library: ToolPaletteLibrary
    @ObservationIgnored public var onChange: ((ToolPaletteLibrary) -> Void)?
    private var lastColorChange: ColorChange?

    public init(library: ToolPaletteLibrary = .factory, onChange: ((ToolPaletteLibrary) -> Void)? = nil) {
        var initial = library.isValid ? library : .factory
        var seen = Set<UInt32>()
        initial.recent_colors_rgba_packed = initial.recent_colors_rgba_packed.filter { seen.insert($0).inserted }
        self.library = initial
        self.onChange = onChange
    }

    public func activePalette(for tool: PenSlotKind) -> NamedColorPalette? {
        guard let id = library.active_palette_by_tool[tool.rawValue] ?? Self.factoryID(for: tool) else { return nil }
        return library.palettes.first { $0.id == id }
    }

    @discardableResult public func setActivePalette(id: String, for tool: PenSlotKind) -> Bool {
        guard let palette = library.palettes.first(where: { $0.id == id }), activePalette(for: tool)?.id != palette.id else { return false }
        library.active_palette_by_tool[tool.rawValue] = palette.id
        onChange?(library)
        return true
    }

    @discardableResult public func addColor(_ color: UInt32, for tool: PenSlotKind) -> Bool {
        editSwatches(for: tool) { colors in
            if colors.count < Self.maxSwatches { colors.append(Self.applying(color)) }
        }
    }

    @discardableResult public func replaceColor(at index: Int, with color: UInt32, for tool: PenSlotKind) -> Bool {
        editSwatches(for: tool) { colors in
            if colors.indices.contains(index) { colors[index] = Self.applying(color) }
        }
    }

    @discardableResult public func moveColor(from source: Int, to destination: Int, for tool: PenSlotKind) -> Bool {
        editSwatches(for: tool) { colors in
            guard colors.indices.contains(source), colors.indices.contains(destination), source != destination else { return }
            let color = colors.remove(at: source)
            colors.insert(color, at: destination)
        }
    }

    @discardableResult public func removeColor(at index: Int, for tool: PenSlotKind) -> Bool {
        editSwatches(for: tool) { colors in
            if colors.indices.contains(index) { colors.remove(at: index) }
        }
    }

    @discardableResult public func createPalette(name: String) -> String? {
        guard let name = Self.cleaned(name) else { return nil }
        return appendPalette(name: name, colors: [])
    }

    @discardableResult public func copyPalette(id: String) -> String? {
        guard let palette = library.palettes.first(where: { $0.id == id }) else { return nil }
        return appendPalette(name: "\(palette.name) Copy", colors: palette.swatches_rgba_packed)
    }

    @discardableResult public func renamePalette(id: String, name: String) -> Bool {
        guard let index = library.palettes.firstIndex(where: { $0.id == id && !$0.is_builtin }),
              let name = Self.cleaned(name), library.palettes[index].name != name else { return false }
        library.palettes[index].name = name
        onChange?(library)
        return true
    }

    @discardableResult public func movePalette(id: String, to destination: Int) -> Bool {
        guard let source = library.palettes.firstIndex(where: { $0.id == id }),
              library.palettes.indices.contains(destination), destination != source else { return false }
        var next = library
        let palette = next.palettes.remove(at: source)
        next.palettes.insert(palette, at: destination)
        publish(next)
        return true
    }

    @discardableResult public func deletePalette(id: String) -> Bool {
        guard let index = library.palettes.firstIndex(where: { $0.id == id && !$0.is_builtin }) else { return false }
        var next = library
        next.palettes.remove(at: index)
        next.active_palette_by_tool = next.active_palette_by_tool.filter { $0.value != id }
        publish(next)
        return true
    }

    @discardableResult public func selectColor(_ color: UInt32, replacing previous: UInt32, for tool: PenSlotKind) -> UInt32 {
        let current = Self.applying(color)
        if current != previous { lastColorChange = ColorChange(tool: tool, previous: previous, current: current) }
        remember(current)
        return current
    }

    public func canUndoColor(for tool: PenSlotKind, current: UInt32) -> Bool {
        lastColorChange?.tool == tool && lastColorChange?.current == current
    }

    public func undoColor(for tool: PenSlotKind, current: UInt32) -> UInt32? {
        guard canUndoColor(for: tool, current: current), let change = lastColorChange else { return nil }
        lastColorChange = nil
        remember(change.previous)
        return change.previous
    }

    @discardableResult public func importPaletteJSON(_ raw: String) throws -> String {
        guard raw.utf8.count <= Self.maxImportBytes else { throw TransferError.tooLarge }
        guard let palette = try? JSONDecoder().decode(NamedColorPalette.self, from: Data(raw.utf8)) else {
            throw TransferError.invalidJSON
        }
        guard !NamedColorPalette.isBlank(palette.id) else { throw TransferError.missingID }
        guard !NamedColorPalette.isBlank(palette.name) else { throw TransferError.missingName }
        guard palette.swatches_rgba_packed.count <= Self.maxSwatches else { throw TransferError.tooManyColors }
        return appendPalette(name: palette.name, colors: palette.swatches_rgba_packed,
                             id: isAvailable(palette.id) ? palette.id : newID())
    }

    public func exportPaletteJSON(id: String) throws -> String {
        guard let palette = library.palettes.first(where: { $0.id == id }) else { throw TransferError.missingPalette }
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        return String(decoding: try encoder.encode(palette), as: UTF8.self)
    }

    private func editSwatches(for tool: PenSlotKind, _ edit: (inout [UInt32]) -> Void) -> Bool {
        guard let palette = activePalette(for: tool),
              let index = library.palettes.firstIndex(where: { $0.id == palette.id }) else { return false }
        var colors = palette.swatches_rgba_packed
        edit(&colors)
        guard colors != palette.swatches_rgba_packed else { return false }
        var next = library
        let shared = next.active_palette_by_tool.contains { $0.key != tool.rawValue && $0.value == palette.id }
        if palette.is_builtin || shared {
            let id = newID()
            next.palettes.append(NamedColorPalette(palette_id: id, name: "\(palette.name) Copy",
                                                   is_builtin: false, swatches_rgba_packed: colors))
            next.active_palette_by_tool[tool.rawValue] = id
        } else {
            next.palettes[index].swatches_rgba_packed = colors
        }
        publish(next)
        return true
    }

    private func appendPalette(name: String, colors: [UInt32], id: String? = nil) -> String {
        let id = id ?? newID()
        library.palettes.append(NamedColorPalette(palette_id: id, name: name, is_builtin: false, swatches_rgba_packed: colors))
        onChange?(library)
        return id
    }

    private func remember(_ color: UInt32) {
        var next = library
        let remaining = next.recent_colors_rgba_packed.filter { $0 != color }
        next.recent_colors_rgba_packed = [color] + Array(remaining.prefix(15))
        if next.recent_colors_rgba_packed != library.recent_colors_rgba_packed { publish(next) }
    }

    private func publish(_ next: ToolPaletteLibrary) {
        library = next
        onChange?(next)
    }

    private func isAvailable(_ id: String) -> Bool {
        !library.palettes.contains { $0.id == id } && !ToolPaletteLibrary.factory.palettes.contains { $0.id == id }
    }

    private func newID() -> String {
        let alphabet = Array("0123456789ABCDEFGHJKMNPQRSTVWXYZ")
        let milliseconds = UInt64(Date().timeIntervalSince1970 * 1000)
        while true {
            var high = (milliseconds << 16) | UInt64(UInt16.random(in: .min ... .max))
            var low = UInt64.random(in: .min ... .max)
            var characters: [Character] = []
            for _ in 0..<26 {
                characters.append(alphabet[Int(low & 31)])
                low = (low >> 5) | (high << 59)
                high >>= 5
            }
            let id = String(characters.reversed())
            if isAvailable(id) { return id }
        }
    }

    private static func applying(_ color: UInt32) -> UInt32 {
        let rgba = InkPackedColor.unpack(color)
        return InkPackedColor.pack(red: rgba.red, green: rgba.green, blue: rgba.blue, alpha: rgba.alpha)
    }

    private static func cleaned(_ name: String) -> String? {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        return NamedColorPalette.isBlank(trimmed) ? nil : trimmed
    }

    private static func factoryID(for tool: PenSlotKind) -> String? {
        ToolPaletteLibrary.factory.active_palette_by_tool[tool.rawValue]
    }
}
