import Foundation
import InkColdBridge
import Observation
import SwiftUI
import UIKit

// MARK: - Cold-Path Preference Keys (`CONTRACTS.md` §8.6)

public enum InkPreferenceKey: Sendable {
    public static let toolbarLayout = "toolbar_layout"
    public static let penCase = "pen_case"
    public static let eraserPrefs = "eraser_prefs"
    public static let paletteLibrary = "palette_library"
    public static let appearanceEyeCare = "appearance_eye_care"
    public static let lassoFilter = "lasso_filter"
}

// MARK: - Cold-Path Codable Schemas (`CONTRACTS.md` §8.1–8.5)

public struct AppearanceEyeCarePayload: Codable, Equatable, Hashable, Sendable {
    public var schema_version: UInt16
    public var color_scheme: String
    public var accent_theme_id: String
    public var alternate_app_icon_name: String?
    public var smart_dark_paper_enabled: Bool
    public var paper_warmth: Float
    public var export_with_original_light_paper: Bool
    public var all_masking_tapes_hidden: Bool

    public init(
        schema_version: UInt16 = 1,
        color_scheme: String = "system",
        accent_theme_id: String = InkAccentTheme.inkBlue.rawValue,
        alternate_app_icon_name: String? = nil,
        smart_dark_paper_enabled: Bool = false,
        paper_warmth: Float = 0.0,
        export_with_original_light_paper: Bool = true,
        all_masking_tapes_hidden: Bool = false
    ) {
        self.schema_version = schema_version
        self.color_scheme = color_scheme
        self.accent_theme_id = accent_theme_id
        self.alternate_app_icon_name = alternate_app_icon_name
        self.smart_dark_paper_enabled = smart_dark_paper_enabled
        self.paper_warmth = paper_warmth
        self.export_with_original_light_paper = export_with_original_light_paper
        self.all_masking_tapes_hidden = all_masking_tapes_hidden
    }
}

public struct EraserPreferencesPayload: Codable, Equatable, Hashable, Sendable {
    public var schema_version: UInt16
    public var mode: String
    public var radius_pt: Float
    public var auto_deselect_after_use: Bool
    public var erase_highlighter_only: Bool
    public var erase_masking_tapes: Bool
    public var hold_to_erase_enabled: Bool
    public var hold_to_erase_sensitivity: UInt8
    public var scribble_to_erase_enabled: Bool
    public var pencil_double_tap_action: String
    public var pencil_squeeze_action: String

    public init(
        schema_version: UInt16 = 1,
        mode: String = "stroke",
        radius_pt: Float = 24.0,
        auto_deselect_after_use: Bool = false,
        erase_highlighter_only: Bool = false,
        erase_masking_tapes: Bool = false,
        hold_to_erase_enabled: Bool = true,
        hold_to_erase_sensitivity: UInt8 = 50,
        scribble_to_erase_enabled: Bool = true,
        pencil_double_tap_action: String = "switchEraser",
        pencil_squeeze_action: String = "arcMenu"
    ) {
        self.schema_version = schema_version
        self.mode = mode
        self.radius_pt = radius_pt
        self.auto_deselect_after_use = auto_deselect_after_use
        self.erase_highlighter_only = erase_highlighter_only
        self.erase_masking_tapes = erase_masking_tapes
        self.hold_to_erase_enabled = hold_to_erase_enabled
        self.hold_to_erase_sensitivity = hold_to_erase_sensitivity
        self.scribble_to_erase_enabled = scribble_to_erase_enabled
        self.pencil_double_tap_action = pencil_double_tap_action
        self.pencil_squeeze_action = pencil_squeeze_action
    }
}

public struct ToolbarLayoutPayload: Codable, Equatable, Hashable, Sendable {
    public var schema_version: UInt16
    public var style: String
    public var pen_case_dock_edge: String
    public var pen_case_collapsed: Bool
    public var floating_quick_extension_expanded: Bool
    public var leading_tool_ids: [String]
    public var trailing_tool_ids: [String]
    public var hidden_tool_ids: [String]
    public var sidebar_edge: String
    public var sidebar_width_pt: Float
    public var sidebar_presentation: String
    public var reading_focus_mode: Bool

    public init(
        schema_version: UInt16 = 1,
        style: String = "floating",
        pen_case_dock_edge: String = "top",
        pen_case_collapsed: Bool = false,
        floating_quick_extension_expanded: Bool = true,
        leading_tool_ids: [String] = ["back", "sidebar", "undo", "redo", "addPage", "search"],
        trailing_tool_ids: [String] = ["appearance", "audio", "share"],
        hidden_tool_ids: [String] = ["readingMode"],
        sidebar_edge: String = "leading",
        sidebar_width_pt: Float = 300.0,
        sidebar_presentation: String = "sidebar",
        reading_focus_mode: Bool = false
    ) {
        self.schema_version = schema_version
        self.style = style
        self.pen_case_dock_edge = pen_case_dock_edge
        self.pen_case_collapsed = pen_case_collapsed
        self.floating_quick_extension_expanded = floating_quick_extension_expanded
        self.leading_tool_ids = leading_tool_ids
        self.trailing_tool_ids = trailing_tool_ids
        self.hidden_tool_ids = hidden_tool_ids
        self.sidebar_edge = sidebar_edge
        self.sidebar_width_pt = sidebar_width_pt
        self.sidebar_presentation = sidebar_presentation
        self.reading_focus_mode = reading_focus_mode
    }
}

public struct PenSlotPayload: Codable, Equatable, Hashable, Sendable {
    public var slot_id: String
    public var tool_kind: String
    public var display_name: String?
    public var base_width_pt: Float
    public var quick_thickness_presets_pt: [Float]
    public var opacity: Float
    public var rgba_packed: UInt32
    public var pressure_sensitivity: Float
    public var tip_sharpness: Int8
    public var streamline: Float
    public var nib_angle_deg: Float
    public var follow_barrel_roll: Bool
    public var prediction_enabled: Bool
    public var straight_line_snap: Bool
    public var highlighter_blend_mode: UInt8
    public var line_pattern: UInt8
    public var pattern_spacing: Float
    public var pattern_amplitude: Float
    public var horizontal_lock: Bool
    public var tape_mode: UInt8
    public var tape_texture_id: String?
    public var laser_tail_enabled: Bool
    public var laser_fade_duration_sec: Float
    public var active_palette_id: String?

    public init(
        slot_id: String,
        tool_kind: String,
        display_name: String? = nil,
        base_width_pt: Float = 1.2,
        quick_thickness_presets_pt: [Float] = [0.6, 1.2, 2.4],
        opacity: Float = 1.0,
        rgba_packed: UInt32 = 0xFF00_0000,
        pressure_sensitivity: Float = 0.75,
        tip_sharpness: Int8 = 0,
        streamline: Float = 0.35,
        nib_angle_deg: Float = 90.0,
        follow_barrel_roll: Bool = true,
        prediction_enabled: Bool = true,
        straight_line_snap: Bool = false,
        highlighter_blend_mode: UInt8 = 0,
        line_pattern: UInt8 = 0,
        pattern_spacing: Float = 0.5,
        pattern_amplitude: Float = 0.5,
        horizontal_lock: Bool = false,
        tape_mode: UInt8 = 0,
        tape_texture_id: String? = nil,
        laser_tail_enabled: Bool = true,
        laser_fade_duration_sec: Float = 1.5,
        active_palette_id: String? = nil
    ) {
        self.slot_id = slot_id
        self.tool_kind = tool_kind
        self.display_name = display_name
        self.base_width_pt = base_width_pt
        self.quick_thickness_presets_pt = quick_thickness_presets_pt
        self.opacity = opacity
        self.rgba_packed = rgba_packed
        self.pressure_sensitivity = pressure_sensitivity
        self.tip_sharpness = tip_sharpness
        self.streamline = streamline
        self.nib_angle_deg = nib_angle_deg
        self.follow_barrel_roll = follow_barrel_roll
        self.prediction_enabled = prediction_enabled
        self.straight_line_snap = straight_line_snap
        self.highlighter_blend_mode = highlighter_blend_mode
        self.line_pattern = line_pattern
        self.pattern_spacing = pattern_spacing
        self.pattern_amplitude = pattern_amplitude
        self.horizontal_lock = horizontal_lock
        self.tape_mode = tape_mode
        self.tape_texture_id = tape_texture_id
        self.laser_tail_enabled = laser_tail_enabled
        self.laser_fade_duration_sec = laser_fade_duration_sec
        self.active_palette_id = active_palette_id
    }
}

public struct CustomPenCasePayload: Codable, Equatable, Hashable, Sendable {
    public var schema_version: UInt16
    public var max_slots: UInt8
    public var active_slot_id: String
    public var previous_writing_slot_id: String?
    public var global_stability: UInt8
    public var slots: [PenSlotPayload]

    public init(
        schema_version: UInt16 = 1,
        max_slots: UInt8 = 16,
        active_slot_id: String = "slot-fountain-default",
        previous_writing_slot_id: String? = nil,
        global_stability: UInt8 = 4,
        slots: [PenSlotPayload] = [
            PenSlotPayload(slot_id: "slot-fountain-default", tool_kind: "fountain", display_name: "0.4mm Ink Pen"),
            PenSlotPayload(slot_id: "slot-eraser-default", tool_kind: "eraser", display_name: "Eraser")
        ]
    ) {
        self.schema_version = schema_version
        self.max_slots = max_slots
        self.active_slot_id = active_slot_id
        self.previous_writing_slot_id = previous_writing_slot_id
        self.global_stability = global_stability
        self.slots = slots
    }
}

// MARK: - Workspace Domain Models (`Sendable`, `Hashable`, `Identifiable`)

public struct WorkspaceFolder: Identifiable, Hashable, Codable, Sendable {
    public let id: String
    public var parentID: String?
    public var name: String
    public var orderKey: String
    public var colorHex: String
    public var iconName: String
    public var isLocked: Bool
    public var trashedAtMs: Int64?

    public init(
        id: String,
        parentID: String? = nil,
        name: String,
        orderKey: String,
        colorHex: String = "#007AFF",
        iconName: String = "folder.fill",
        isLocked: Bool = false,
        trashedAtMs: Int64? = nil
    ) {
        self.id = id
        self.parentID = parentID
        self.name = name
        self.orderKey = orderKey
        self.colorHex = colorHex
        self.iconName = iconName
        self.isLocked = isLocked
        self.trashedAtMs = trashedAtMs
    }
}

public struct WorkspaceNote: Identifiable, Hashable, Codable, Sendable {
    public let id: String
    public var folderID: String?
    public var title: String
    public var orderKey: String
    public var pageCount: Int
    public var strokeCount: Int
    public var isFavorite: Bool
    public var isLocked: Bool
    public var trashedAtMs: Int64?
    public var createdAtMs: Int64
    public var updatedAtMs: Int64
    public var tags: [String]
    public var packageURL: URL?
    public var coverAccentHex: String

    public init(
        id: String,
        folderID: String? = nil,
        title: String,
        orderKey: String,
        pageCount: Int = 1,
        strokeCount: Int = 0,
        isFavorite: Bool = false,
        isLocked: Bool = false,
        trashedAtMs: Int64? = nil,
        createdAtMs: Int64,
        updatedAtMs: Int64,
        tags: [String] = [],
        packageURL: URL? = nil,
        coverAccentHex: String = "#007AFF"
    ) {
        self.id = id
        self.folderID = folderID
        self.title = title
        self.orderKey = orderKey
        self.pageCount = pageCount
        self.strokeCount = strokeCount
        self.isFavorite = isFavorite
        self.isLocked = isLocked
        self.trashedAtMs = trashedAtMs
        self.createdAtMs = createdAtMs
        self.updatedAtMs = updatedAtMs
        self.tags = tags
        self.packageURL = packageURL
        self.coverAccentHex = coverAccentHex
    }
}

public enum WorkspaceSortOption: String, CaseIterable, Identifiable, Hashable, Codable, Sendable {
    case modifiedDescending
    case createdDescending
    case titleAscending
    case customOrder

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .modifiedDescending: "Date Modified"
        case .createdDescending: "Date Created"
        case .titleAscending: "Title (A–Z)"
        case .customOrder: "Manual Order"
        }
    }

    public var systemImage: String {
        switch self {
        case .modifiedDescending: "clock"
        case .createdDescending: "calendar"
        case .titleAscending: "textformat.abc"
        case .customOrder: "arrow.up.arrow.down"
        }
    }
}

public enum WorkspaceNavigationSection: Hashable, Sendable {
    case allNotes
    case favorites
    case vault
    case trash
    case folder(String)
    case tag(String)
}

public enum WorkspaceLoadState: Equatable, Sendable {
    case loading
    case loaded
    /// The first load failed; the text says why.
    case failed(String)
}

/// One change to the workspace lists. It must give the same result when it is applied again.
private typealias WorkspaceEdit = @Sendable (inout WorkspaceContents) -> Void

private extension WorkspaceContents {
    mutating func updateNote(_ id: String, _ change: (inout WorkspaceNote) -> Void) {
        guard let index = notes.firstIndex(where: { $0.id == id }) else { return }
        change(&notes[index])
    }

    func folderSubtree(_ rootID: String) -> Set<String> {
        var result: Set<String> = [rootID]
        var queue: [String] = [rootID]
        while let current = queue.first {
            queue.removeFirst()
            for folder in folders where folder.parentID == current && !result.contains(folder.id) {
                result.insert(folder.id)
                queue.append(folder.id)
            }
        }
        return result
    }
}

/// All 8 Workspace batch actions required by Spec 05 §2 (`T-027`).
public enum WorkspaceBatchAction: String, CaseIterable, Identifiable, Hashable, Sendable {
    case selectAll
    case merge
    case export
    case duplicate
    case move
    case recover
    case delete
    case close

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .selectAll: "Select All"
        case .merge: "Merge"
        case .export: "Export"
        case .duplicate: "Duplicate"
        case .move: "Move"
        case .recover: "Recover"
        case .delete: "Delete"
        case .close: "Close"
        }
    }

    public var systemImage: String {
        switch self {
        case .selectAll: "checkmark.circle"
        case .merge: "rectangle.stack.badge.plus"
        case .export: "square.and.arrow.up"
        case .duplicate: "plus.square.on.square"
        case .move: "folder"
        case .recover: "arrow.uturn.backward"
        case .delete: "trash"
        case .close: "xmark"
        }
    }

    public var isDestructive: Bool {
        self == .delete
    }
}

/// Clean 5-category iPadOS Settings taxonomy (Spec 09 §7.5 — ZERO promo banners, ZERO debug strings).
public enum WorkspaceSettingsCategory: String, CaseIterable, Identifiable, Hashable, Sendable {
    case appearanceAndIcons
    case penCaseAndPencil
    case paperAndDefaults
    case cloudAndSync
    case privacyAndVault

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .appearanceAndIcons: "Appearance & Icons"
        case .penCaseAndPencil: "Pen Case & Apple Pencil Pro"
        case .paperAndDefaults: "Paper & Defaults"
        case .cloudAndSync: "Cloud & Sync"
        case .privacyAndVault: "Privacy & Vault"
        }
    }

    public var systemImage: String {
        switch self {
        case .appearanceAndIcons: "paintbrush.pointed"
        case .penCaseAndPencil: "pencil.and.outline"
        case .paperAndDefaults: "doc.plaintext"
        case .cloudAndSync: "icloud"
        case .privacyAndVault: "lock.shield"
        }
    }
}

/// Curated alternate app icons applied without restart via `UIApplication.shared.setAlternateIconName(_:)`.
public struct AlternateAppIconOption: Identifiable, Hashable, Sendable {
    public let id: String
    /// `nil` represents the primary/default app icon; non-nil passes directly to `setAlternateIconName(_:)`.
    public let alternateIconName: String?
    public let displayName: String
    public let backgroundHex: String
    public let nibAccentHex: String
    public let symbolName: String

    public init(
        id: String,
        alternateIconName: String?,
        displayName: String,
        backgroundHex: String,
        nibAccentHex: String,
        symbolName: String
    ) {
        self.id = id
        self.alternateIconName = alternateIconName
        self.displayName = displayName
        self.backgroundHex = backgroundHex
        self.nibAccentHex = nibAccentHex
        self.symbolName = symbolName
    }

    public static let defaultOption = AlternateAppIconOption(
        id: "default",
        alternateIconName: nil,
        displayName: "Classic",
        backgroundHex: "#007AFF",
        nibAccentHex: "#FFFFFF",
        symbolName: "pencil.tip"
    )

    /// 9 curated alternate app icons (Spec 09 §7.5 requires 8–10 alternate icons).
    public static let curatedAlternates: [AlternateAppIconOption] = [
        AlternateAppIconOption(
            id: "midnight-glass",
            alternateIconName: "AppIconMidnightGlass",
            displayName: "Midnight",
            backgroundHex: "#111318",
            nibAccentHex: "#60A5FA",
            symbolName: "pencil.tip"
        ),
        AlternateAppIconOption(
            id: "forest-studio",
            alternateIconName: "AppIconForestStudio",
            displayName: "Forest",
            backgroundHex: "#1E7F4F",
            nibAccentHex: "#E6FFF2",
            symbolName: "leaf.fill"
        ),
        AlternateAppIconOption(
            id: "deep-indigo",
            alternateIconName: "AppIconDeepIndigo",
            displayName: "Indigo",
            backgroundHex: "#3730A3",
            nibAccentHex: "#E0E7FF",
            symbolName: "sparkles"
        ),
        AlternateAppIconOption(
            id: "plum-calligraphy",
            alternateIconName: "AppIconPlumCalligraphy",
            displayName: "Plum",
            backgroundHex: "#8B3A8F",
            nibAccentHex: "#FDF2F8",
            symbolName: "scribble.variable"
        ),
        AlternateAppIconOption(
            id: "coral-draft",
            alternateIconName: "AppIconCoralDraft",
            displayName: "Coral",
            backgroundHex: "#D9485F",
            nibAccentHex: "#FFF1F2",
            symbolName: "paintbrush.pointed.fill"
        ),
        AlternateAppIconOption(
            id: "graphite-mono",
            alternateIconName: "AppIconGraphiteMono",
            displayName: "Graphite",
            backgroundHex: "#3A3D42",
            nibAccentHex: "#F3F4F6",
            symbolName: "pencil.and.ruler.fill"
        ),
        AlternateAppIconOption(
            id: "warm-paper",
            alternateIconName: "AppIconWarmPaper",
            displayName: "Cream",
            backgroundHex: "#FFF4CC",
            nibAccentHex: "#5C4716",
            symbolName: "book.pages.fill"
        ),
        AlternateAppIconOption(
            id: "blueprint-grid",
            alternateIconName: "AppIconBlueprint",
            displayName: "Blueprint",
            backgroundHex: "#1D4ED8",
            nibAccentHex: "#DBEAFE",
            symbolName: "square.grid.3x3.fill"
        ),
        AlternateAppIconOption(
            id: "amber-ink",
            alternateIconName: "AppIconAmberInk",
            displayName: "Amber",
            backgroundHex: "#B45309",
            nibAccentHex: "#FEF3C7",
            symbolName: "highlighter"
        )
    ]

    public static var allOptions: [AlternateAppIconOption] {
        [defaultOption] + curatedAlternates
    }
}

// MARK: - Protocols for Cold-Path UniFFI, App Icon Application & Dev A Editor Routing

@MainActor
public protocol WorkspacePreferencesClient: AnyObject {
    func getUiPreferenceJson(key: String) throws -> String?
    func setUiPreferenceJson(key: String, schemaVersion: UInt16, payloadJson: String) throws
    func resetUiPreferences() throws
    func exportPaletteJson(paletteId: String) throws -> String
    func importPaletteJson(rawJson: String) throws -> String
}

/// Live cold-path `UniFFI` client backed by `InkColdBridge.UiPreferencesStore` (`meta.sqlite`).
@MainActor
public final class UniFFIWorkspacePreferencesClient: WorkspacePreferencesClient {
    private let store: UiPreferencesStore

    public init(store: UiPreferencesStore) {
        self.store = store
    }

    public static func open(dbPath: String) throws -> UniFFIWorkspacePreferencesClient {
        let store = try UiPreferencesStore.open(dbPath: dbPath)
        return UniFFIWorkspacePreferencesClient(store: store)
    }

    public static func openInMemory() throws -> UniFFIWorkspacePreferencesClient {
        let store = try UiPreferencesStore.openInMemory()
        return UniFFIWorkspacePreferencesClient(store: store)
    }

    public func getUiPreferenceJson(key: String) throws -> String? {
        try store.getUiPreferenceJson(key: key)
    }

    public func setUiPreferenceJson(key: String, schemaVersion: UInt16, payloadJson: String) throws {
        try store.setUiPreferenceJson(key: key, schemaVersion: schemaVersion, payloadJson: payloadJson)
    }

    public func resetUiPreferences() throws {
        try store.resetUiPreferences()
    }

    public func exportPaletteJson(paletteId: String) throws -> String {
        try store.exportPaletteJson(paletteId: paletteId)
    }

    public func importPaletteJson(rawJson: String) throws -> String {
        try store.importPaletteJson(rawJson: rawJson)
    }
}

@MainActor
public protocol AlternateIconApplying: AnyObject {
    var supportsAlternateIcons: Bool { get }
    var currentAlternateIconName: String? { get }
    func setAlternateIconName(_ name: String?) async throws
}

@MainActor
public final class UIApplicationAlternateIconApplicator: AlternateIconApplying {
    public init() {}

    public var supportsAlternateIcons: Bool {
        UIApplication.shared.supportsAlternateIcons
    }

    public var currentAlternateIconName: String? {
        UIApplication.shared.alternateIconName
    }

    public func setAlternateIconName(_ name: String?) async throws {
        try await UIApplication.shared.setAlternateIconName(name)
    }
}

/// Clean callback boundary for Dev A's editor canvas to open documents or launch audio capture
/// without introducing cross-directory build coupling.
@MainActor
public protocol WorkspaceDocumentRouter: AnyObject {
    func openDocument(note: WorkspaceNote)
    func startVoiceRecording(inFolderID: String?)
    func exportDocuments(notes: [WorkspaceNote])
    func mergeDocuments(notes: [WorkspaceNote])
}

// MARK: - Canonical Base-36 LexoRank Helper (`0|<6-digits>:<optional-fraction>`)

public enum WorkspaceLexoRank: Sendable {
    private static let digits = Array("0123456789abcdefghijklmnopqrstuvwxyz")
    private static let fixedIntLength = 6
    private static let radix: UInt64 = 36
    private static let maxFixedInt: UInt64 = 2_176_782_335 // 36^6 - 1
    private static let headTailStep: UInt64 = 8
    private static let midDigit = 18 // 'i'
    public static let initial = "0|hzzzzz:"

    /// Generates a canonical LexoRank strictly satisfying `prev < result < next` under ASCII/UTF-8 `<`,
    /// preserving the fixed-6-char base-36 prefix before `:` (`crates/ink-storage/src/lexorank.rs` parity).
    public static func between(_ prev: String?, _ next: String?) -> String {
        switch (prev, next) {
        case (nil, nil):
            return initial
        case (nil, let right?):
            return beforeRank(right)
        case (let left?, nil):
            return afterRank(left)
        case (let left?, let right?):
            return betweenTwo(left, right)
        }
    }

    private static func beforeRank(_ raw: String) -> String {
        let (intDigits, fracDigits) = parseParts(raw)
        let val = decodeFixedUInt64(intDigits)
        if val > headTailStep {
            return formatFixed(val - headTailStep)
        }
        if val > 1 {
            return formatFixed(val - 1)
        }
        if val == 1 {
            return fracDigits.isEmpty ? "0|000000:i" : formatFixed(1)
        }
        if !fracDigits.isEmpty {
            return betweenTwo("0|000000:", raw)
        }
        return "0|000000:"
    }

    private static func afterRank(_ raw: String) -> String {
        let (intDigits, fracDigits) = parseParts(raw)
        let val = decodeFixedUInt64(intDigits)
        if val <= maxFixedInt - headTailStep {
            return formatFixed(val + headTailStep)
        }
        if val < maxFixedInt {
            return formatFixed(maxFixedInt)
        }
        var nextFrac = fracDigits
        if nextFrac.isEmpty {
            nextFrac = [1]
        } else if let last = nextFrac.last, last < 35 {
            nextFrac[nextFrac.count - 1] = last + 1
        } else {
            nextFrac.append(1)
        }
        return formatFromDigits(intDigits + nextFrac)
    }

    private static func betweenTwo(_ leftRaw: String, _ rightRaw: String) -> String {
        let (aInt, aFrac) = parseParts(leftRaw)
        let (bInt, bFrac) = parseParts(rightRaw)
        let maxFrac = max(aFrac.count, bFrac.count)
        let totalLen = fixedIntLength + maxFrac

        var aDigits = aInt + aFrac
        if aDigits.count < totalLen {
            aDigits.append(contentsOf: repeatElement(0, count: totalLen - aDigits.count))
        }
        var bDigits = bInt + bFrac
        if bDigits.count < totalLen {
            bDigits.append(contentsOf: repeatElement(0, count: totalLen - bDigits.count))
        }

        if aDigits.lexicographicallyPrecedes(bDigits) == false {
            return afterRank(leftRaw)
        }

        var mid = midpointDigits(aDigits, bDigits)
        if mid == aDigits {
            mid.append(midDigit)
        } else {
            while mid.count > fixedIntLength, mid.last == 0 {
                let trimmed = Array(mid.dropLast())
                let candidate = formatFromDigits(trimmed)
                if leftRaw < candidate && candidate < rightRaw {
                    mid = trimmed
                } else {
                    break
                }
            }
        }
        return formatFromDigits(mid)
    }

    private static func midpointDigits(_ a: [Int], _ b: [Int]) -> [Int] {
        let n = a.count
        var sum = [Int](repeating: 0, count: n)
        var carry = 0
        for idx in stride(from: n - 1, through: 0, by: -1) {
            let total = a[idx] + b[idx] + carry
            sum[idx] = total % 36
            carry = total / 36
        }

        var mid = [Int](repeating: 0, count: n)
        var rem = carry
        for idx in 0..<n {
            let current = rem * 36 + sum[idx]
            mid[idx] = current / 2
            rem = current % 2
        }
        return mid
    }

    private static func parseParts(_ raw: String) -> (intDigits: [Int], fracDigits: [Int]) {
        let body: Substring
        if let pipeIndex = raw.firstIndex(of: "|") {
            body = raw[raw.index(after: pipeIndex)...]
        } else {
            body = raw[...]
        }

        let intStr: Substring
        let fracStr: Substring
        if let colonIndex = body.firstIndex(of: ":") {
            intStr = body[..<colonIndex]
            fracStr = body[body.index(after: colonIndex)...]
        } else {
            intStr = body
            fracStr = ""
        }

        var intDigits = intStr.lowercased().map(digitValue)
        if intDigits.count < fixedIntLength {
            intDigits.insert(contentsOf: repeatElement(0, count: fixedIntLength - intDigits.count), at: 0)
        } else if intDigits.count > fixedIntLength {
            intDigits = Array(intDigits.prefix(fixedIntLength))
        }
        let fracDigits = fracStr.lowercased().map(digitValue)
        return (intDigits, fracDigits)
    }

    private static func decodeFixedUInt64(_ intDigits: [Int]) -> UInt64 {
        var acc: UInt64 = 0
        for digit in intDigits {
            acc = acc * radix + UInt64(max(0, min(digit, 35)))
        }
        return acc
    }

    private static func formatFixed(_ value: UInt64) -> String {
        var remaining = value
        var buf = [Int](repeating: 0, count: fixedIntLength)
        for idx in stride(from: fixedIntLength - 1, through: 0, by: -1) {
            buf[idx] = Int(remaining % radix)
            remaining /= radix
        }
        return formatFromDigits(buf)
    }

    private static func formatFromDigits(_ allDigits: [Int]) -> String {
        var out = "0|"
        out.reserveCapacity(allDigits.count + 3)
        for (idx, digit) in allDigits.enumerated() {
            if idx == fixedIntLength {
                out.append(":")
            }
            out.append(digits[max(0, min(digit, 35))])
        }
        if allDigits.count <= fixedIntLength {
            out.append(":")
        }
        return out
    }

    private static func digitValue(_ ch: Character) -> Int {
        digits.firstIndex(of: ch) ?? 0
    }
}

// MARK: - WorkspaceViewModel

@MainActor
@Observable
public final class WorkspaceViewModel {
    // MARK: - Navigation & Filtering

    public var selectedSection: WorkspaceNavigationSection = .allNotes
    public var searchText: String = ""
    public var sortOption: WorkspaceSortOption = .modifiedDescending
    public var pinFoldersFirst: Bool = true

    // MARK: - Data Collections

    public var folders: [WorkspaceFolder]
    public var notes: [WorkspaceNote]
    public private(set) var loadState: WorkspaceLoadState = .loaded
    private(set) var pictureRevision: UInt64 = 0
    public private(set) var isCreatingNote: Bool = false

    // MARK: - Selection & Sheets

    public var isSelectionMode: Bool = false
    public var selectedNoteIDs: Set<String> = []
    public var isSettingsPresented: Bool = false
    public var isQuickCreatePresented: Bool = false
    public var isMoveSheetPresented: Bool = false
    public var selectedSettingsCategory: WorkspaceSettingsCategory = .appearanceAndIcons
    var pendingDeletion: [String]?
    public var alertMessage: String?
    public var iconStatusMessage: String?
    public private(set) var isChangingAppIcon = false

    // MARK: - Cold-Path Synced Preferences (`CONTRACTS.md` §8)

    public var appearanceConfig: AppearanceEyeCarePayload {
        get { appearance.config }
        set { appearance.config = newValue }
    }
    public var eraserPrefs: EraserPreferencesPayload
    public var toolbarLayout: ToolbarLayoutPayload
    public var penCase: CustomPenCasePayload

    // MARK: - Workspace Local Settings (Paper, Cloud & Privacy)

    public var defaultPaperSize: PaperTemplate.Size.Kind {
        get { appearance.paperDefaults.selection.size }
        set {
            guard PaperDefaultsSettings.sizes.contains(newValue) else { return }
            appearance.paperDefaults.selection.size = newValue
        }
    }

    public var defaultPaperTemplate: PaperTemplate.Style {
        get { appearance.paperDefaults.selection.style }
        set { appearance.paperDefaults.selection.style = newValue }
    }

    var newNotePaper: PaperTemplate { appearance.paperDefaults.paper() }
    public var iCloudSyncEnabled: Bool = true
    public var cellularSyncEnabled: Bool = false
    public var biometricVaultEnabled: Bool = true
    public var excludeLockedFromSearch: Bool = true
    public var localWiFiTransferEnabled: Bool = false
    public var offlineOnlyModeEnabled: Bool = false

    // MARK: - Dependencies

    private let appearance: AppearanceSettings
    private let preferencesClient: (any WorkspacePreferencesClient)?
    private let iconApplicator: any AlternateIconApplying
    @ObservationIgnored var isNoteOpen: @MainActor (String) -> Bool = { _ in false }
    public weak var documentRouter: (any WorkspaceDocumentRouter)?

    private let encoder = JSONEncoder()
    private let decoder = JSONDecoder()

    // MARK: - Write-Through State

    private struct PendingChange {
        let id: Int
        let edit: WorkspaceEdit
    }

    private let library: (any NoteLibrary)?
    /// The vault of the library, shared by all windows. `nil` without one.
    public var vault: VaultController?
    public var vaultSheet: VaultSheet?
    @ObservationIgnored private var noteWaitingForVault: WorkspaceNote?
    /// What the library holds, as far as the finished calls tell.
    @ObservationIgnored private var stored = WorkspaceContents()
    /// Changes that are on screen but not yet stored, oldest first.
    @ObservationIgnored private var pending: [PendingChange] = []
    @ObservationIgnored private var lastChangeID = 0
    /// The newest library call; every call waits for the one before it.
    @ObservationIgnored private var queueTail: Task<Void, Never>?
    @ObservationIgnored private var isReloadQueued = false

    /// With a `library` the workspace shows what is stored there and `folders` and `notes` are
    /// ignored. Without one it keeps them in memory only (previews and tests). `appearance` is
    /// shared by all windows and stores itself.
    public init(
        preferencesClient: (any WorkspacePreferencesClient)? = nil,
        iconApplicator: (any AlternateIconApplying)? = nil,
        library: (any NoteLibrary)? = nil,
        appearance: AppearanceSettings? = nil,
        folders: [WorkspaceFolder] = WorkspaceViewModel.defaultFolders(),
        notes: [WorkspaceNote] = WorkspaceViewModel.defaultNotes()
    ) {
        self.preferencesClient = preferencesClient
        self.iconApplicator = iconApplicator ?? UIApplicationAlternateIconApplicator()
        self.library = library
        self.folders = library == nil ? folders : []
        self.notes = library == nil ? notes : []
        self.appearance = appearance ?? AppearanceSettings()
        self.eraserPrefs = EraserPreferencesPayload()
        self.toolbarLayout = ToolbarLayoutPayload()
        self.penCase = CustomPenCasePayload()
        self.loadState = library == nil ? .loaded : .loading

        loadPreferencesFromStore()
        appearanceConfig.alternate_app_icon_name = self.iconApplicator.currentAlternateIconName
        reload()
    }

    // MARK: - Features Without an Implementation Behind the Library

    /// Voice notes arrive with T-037.
    public var canRecordVoice: Bool { library == nil }
    public var canUseVault: Bool { library == nil || vault != nil }
    /// The switches in the settings are not connected to the vault.
    public var canAdjustVaultPreferences: Bool { library == nil }
    public var canChooseTemplate: Bool { library == nil || library is any TemplatedNoteCreating }
    public var canChooseNoteDefaults: Bool { canChooseTemplate }
    /// The editor has one pen until the pen case and the eraser settings arrive with T-020.
    public var canCustomizeTools: Bool { library == nil }
    /// Paper tones and Smart Dark Paper arrive with T-016.
    public var canAdjustPaperTone: Bool { library == nil }
    public var canChangeAppIcon: Bool { iconApplicator.supportsAlternateIcons }
    /// Cloud sync (T-034, T-035) and Wi-Fi transfer (T-036).
    public var canSync: Bool { library == nil }
    var hasTrashedNotes: Bool { notes.contains { $0.trashedAtMs != nil } }
    public var canDeletePermanently: Bool {
        isInTrashSection && notes.contains { $0.trashedAtMs != nil && selectedNoteIDs.contains($0.id) }
    }

    /// Export arrives with T-032; `NoteLibrary` cannot merge or copy notes yet.
    public var availableBatchActions: [WorkspaceBatchAction] {
        guard library != nil else { return WorkspaceBatchAction.allCases }
        let missing: Set<WorkspaceBatchAction> = [.merge, .export, .duplicate]
        return WorkspaceBatchAction.allCases.filter { !missing.contains($0) }
    }

    public var availableSettingsCategories: [WorkspaceSettingsCategory] {
        WorkspaceSettingsCategory.allCases.filter { category in
            switch category {
            case .penCaseAndPencil: canCustomizeTools
            case .paperAndDefaults: canChooseNoteDefaults
            case .appearanceAndIcons, .cloudAndSync, .privacyAndVault: true
            }
        }
    }

    // MARK: - Loading

    /// Reads the workspace again, for example after a note was closed. Changes that are still being
    /// written stay on screen.
    public func reload() {
        guard let library, !isReloadQueued else { return }
        isReloadQueued = true
        if loadState != .loaded {
            loadState = .loading
        }
        enqueue {
            self.isReloadQueued = false
            do {
                self.stored = try await library.contents()
                self.loadState = .loaded
                self.showStored()
            } catch {
                if self.loadState == .loaded {
                    self.report("Could not refresh your notes.", error)
                } else {
                    self.loadState = .failed(Self.reason(error))
                }
            }
        }
    }

    /// Returns when every queued library call has finished.
    func waitForLibrary() async {
        while let tail = queueTail {
            await tail.value
            if tail == queueTail { return }
        }
    }

    private func enqueue(_ work: @escaping @MainActor @Sendable () async -> Void) {
        let previous = queueTail
        queueTail = Task {
            await previous?.value
            await work()
        }
    }

    /// Shows a change at once and writes it through. A failed write takes exactly that change back.
    /// `write` may return the change to keep when the library decided something itself.
    private func commit(
        _ failure: String,
        edit: @escaping WorkspaceEdit,
        write: @escaping @MainActor @Sendable (any NoteLibrary) async throws -> WorkspaceEdit?
    ) {
        var contents = WorkspaceContents(folders: folders, notes: notes)
        edit(&contents)
        show(contents)

        guard let library else { return }
        lastChangeID += 1
        let changeID = lastChangeID
        pending.append(PendingChange(id: changeID, edit: edit))
        enqueue {
            do {
                if let confirmed = try await write(library) {
                    confirmed(&self.stored)
                } else {
                    edit(&self.stored)
                }
            } catch {
                self.report(failure, error)
            }
            self.pending.removeAll { $0.id == changeID }
            self.showStored()
        }
    }

    private func showStored() {
        var contents = stored
        for change in pending {
            change.edit(&contents)
        }
        show(contents)
        pictureRevision += 1
    }

    private func show(_ contents: WorkspaceContents) {
        folders = contents.folders
        notes = contents.notes
    }

    private func report(_ failure: String, _ error: any Error) {
        alertMessage = "\(failure) \(Self.reason(error))"
    }

    private nonisolated static func reason(_ error: any Error) -> String {
        switch error as? NoteLibraryError {
        case .needsNewerApp?: "A newer version of the app is needed."
        case .locked?: "Unlock the vault first."
        case .damaged?: "The file is damaged."
        case .notFound?: "It no longer exists."
        case .storage(let detail)?: detail
        case nil: error.localizedDescription
        }
    }

    // MARK: - Derived Appearance Tokens

    public var activeAccentTheme: InkAccentTheme {
        InkAccentTheme(rawValue: appearanceConfig.accent_theme_id) ?? .inkBlue
    }

    public var preferredColorScheme: ColorScheme? {
        switch appearanceConfig.color_scheme {
        case "light": return .light
        case "dark": return .dark
        default: return nil
        }
    }

    public var currentSectionTitle: String {
        switch selectedSection {
        case .allNotes:
            return "All Notes"
        case .favorites:
            return "Favorites"
        case .vault:
            return "Vault"
        case .trash:
            return "Trash"
        case .folder(let folderID):
            return folders.first(where: { $0.id == folderID })?.name ?? "Folder"
        case .tag(let tagName):
            return "#\(tagName)"
        }
    }

    public var activeFolders: [WorkspaceFolder] {
        folders
            .filter { $0.trashedAtMs == nil }
            .sorted { $0.orderKey < $1.orderKey }
    }

    public var rootFolders: [WorkspaceFolder] {
        activeFolders.filter { $0.parentID == nil }
    }

    /// Restoring a folder also restores its subtree.
    var trashedFolders: [WorkspaceFolder] {
        let trashed = folders.filter { $0.trashedAtMs != nil }
        let ids = Set(trashed.map(\.id))
        return trashed.filter { folder in
            guard let parentID = folder.parentID else { return true }
            return !ids.contains(parentID)
        }
        .sorted { ($0.trashedAtMs ?? 0) > ($1.trashedAtMs ?? 0) }
    }

    public func childFolders(of parentID: String) -> [WorkspaceFolder] {
        activeFolders.filter { $0.parentID == parentID }
    }

    public var visibleSubfolders: [WorkspaceFolder] {
        guard pinFoldersFirst else { return [] }
        switch selectedSection {
        case .allNotes:
            return rootFolders
        case .folder(let folderID):
            return childFolders(of: folderID)
        case .favorites, .vault, .trash, .tag:
            return []
        }
    }

    public var allTags: [String] {
        var tagSet = Set<String>()
        for note in notes where note.trashedAtMs == nil {
            if excludeLockedFromSearch && note.isLocked { continue }
            for tag in note.tags {
                tagSet.insert(tag)
            }
        }
        return tagSet.sorted()
    }

    public var visibleNotes: [WorkspaceNote] {
        let trimmedQuery = searchText.trimmingCharacters(in: .whitespacesAndNewlines)

        let filtered = notes.filter { note in
            let inTrash = note.trashedAtMs != nil

            switch selectedSection {
            case .allNotes:
                if inTrash || note.isLocked { return false }
            case .favorites:
                if inTrash || !note.isFavorite || note.isLocked { return false }
            case .vault:
                if inTrash || !note.isLocked { return false }
            case .trash:
                if !inTrash { return false }
            case .folder(let folderID):
                if inTrash || note.folderID != folderID { return false }
            case .tag(let tag):
                if inTrash || !note.tags.contains(tag) { return false }
                if excludeLockedFromSearch && note.isLocked { return false }
            }

            if !trimmedQuery.isEmpty {
                if excludeLockedFromSearch && note.isLocked && selectedSection != .vault {
                    return false
                }
                let titleMatches = note.title.localizedStandardContains(trimmedQuery)
                let tagMatches = note.tags.contains { $0.localizedStandardContains(trimmedQuery) }
                return titleMatches || tagMatches
            }

            return true
        }

        return sortNotes(filtered)
    }

    public var isInTrashSection: Bool {
        selectedSection == .trash
    }

    // MARK: - Cold-Path Preference Synchronization (`UniFFI`)

    public func loadPreferencesFromStore() {
        guard let client = preferencesClient else { return }

        if let raw = try? client.getUiPreferenceJson(key: InkPreferenceKey.appearanceEyeCare),
           let data = raw.data(using: .utf8),
           let decoded = try? decoder.decode(AppearanceEyeCarePayload.self, from: data)
        {
            appearanceConfig = decoded
        }

        if let raw = try? client.getUiPreferenceJson(key: InkPreferenceKey.eraserPrefs),
           let data = raw.data(using: .utf8),
           let decoded = try? decoder.decode(EraserPreferencesPayload.self, from: data)
        {
            eraserPrefs = decoded
        }

        if let raw = try? client.getUiPreferenceJson(key: InkPreferenceKey.toolbarLayout),
           let data = raw.data(using: .utf8),
           let decoded = try? decoder.decode(ToolbarLayoutPayload.self, from: data)
        {
            toolbarLayout = decoded
        }

        if let raw = try? client.getUiPreferenceJson(key: InkPreferenceKey.penCase),
           let data = raw.data(using: .utf8),
           let decoded = try? decoder.decode(CustomPenCasePayload.self, from: data)
        {
            penCase = decoded
        }
    }

    public func persistAppearanceConfig() {
        appearanceConfig.paper_warmth = min(max(appearanceConfig.paper_warmth, 0.0), 1.0)
        appearance.save { [weak self] error in
            self?.alertMessage = "Could not save the appearance. (\(error))"
        }
        persistCodable(
            appearanceConfig,
            key: InkPreferenceKey.appearanceEyeCare,
            schemaVersion: appearanceConfig.schema_version
        )
    }

    public func persistEraserPrefs() {
        eraserPrefs.radius_pt = min(max(eraserPrefs.radius_pt, 4.0), 120.0)
        eraserPrefs.hold_to_erase_sensitivity = min(eraserPrefs.hold_to_erase_sensitivity, 100)
        persistCodable(
            eraserPrefs,
            key: InkPreferenceKey.eraserPrefs,
            schemaVersion: eraserPrefs.schema_version
        )
    }

    public func persistToolbarLayout() {
        toolbarLayout.sidebar_width_pt = min(max(toolbarLayout.sidebar_width_pt, 240.0), 440.0)
        persistCodable(
            toolbarLayout,
            key: InkPreferenceKey.toolbarLayout,
            schemaVersion: toolbarLayout.schema_version
        )
    }

    public func persistPenCase() throws {
        guard let client = preferencesClient else { return }
        let data = try encoder.encode(penCase)
        guard let json = String(data: data, encoding: .utf8) else { return }
        try client.setUiPreferenceJson(
            key: InkPreferenceKey.penCase,
            schemaVersion: penCase.schema_version,
            payloadJson: json
        )
    }

    public func resetPaperPreferences() {
        appearance.paperDefaults.selection = .init()
        appearanceConfig.export_with_original_light_paper = AppearanceEyeCarePayload().export_with_original_light_paper
        persistAppearanceConfig()
    }

    private func persistCodable<T: Encodable>(_ value: T, key: String, schemaVersion: UInt16) {
        guard let client = preferencesClient else { return }
        do {
            let data = try encoder.encode(value)
            guard let json = String(data: data, encoding: .utf8) else { return }
            try client.setUiPreferenceJson(key: key, schemaVersion: schemaVersion, payloadJson: json)
        } catch {
            alertMessage = "Failed to save preference '\(key)': \(error.localizedDescription)"
        }
    }

    // MARK: - Zero-Restart Alternate App Icon Selection

    public func selectAlternateAppIcon(_ option: AlternateAppIconOption) async {
        guard !isChangingAppIcon, canChangeAppIcon else { return }
        let targetName = option.alternateIconName
        iconStatusMessage = nil
        guard iconApplicator.currentAlternateIconName != targetName else {
            appearanceConfig.alternate_app_icon_name = targetName
            return
        }
        isChangingAppIcon = true
        defer { isChangingAppIcon = false }
        do {
            try await iconApplicator.setAlternateIconName(targetName)
            appearanceConfig.alternate_app_icon_name = targetName
            persistAppearanceConfig()
        } catch {
            iconStatusMessage = "Could not change the app icon to \(option.displayName). \(error.localizedDescription)"
        }
    }

    // MARK: - Note & Folder Operations

    /// - Returns: the new note, or `nil` when it could not be stored or another one is still being
    ///   stored. With a library the ID comes from there, so the note appears once it is stored.
    public func createNote(
        title: String,
        folderID: String? = nil,
        template: PaperTemplate.Style? = nil
    ) async -> WorkspaceNote? {
        let resolvedTitle = title.trimmingCharacters(in: .whitespacesAndNewlines)
        let finalTitle = resolvedTitle.isEmpty ? "Untitled Note" : resolvedTitle
        let resolvedFolderID: String?
        if let folderID {
            resolvedFolderID = folderID
        } else if case .folder(let currentFolderID) = selectedSection {
            resolvedFolderID = currentFolderID
        } else {
            resolvedFolderID = nil
        }

        if let library {
            return await storeNewNote(
                title: finalTitle, folderID: resolvedFolderID, paper: appearance.paperDefaults.paper(style: template),
                in: library
            )
        }

        let now = Self.nowUnixMs()
        let lastKey = notes.map(\.orderKey).max()
        let newKey = WorkspaceLexoRank.between(lastKey, nil)
        var initialTags: [String] = []
        if let template {
            initialTags.append(template.name.lowercased())
        }

        let note = WorkspaceNote(
            id: UUID().uuidString,
            folderID: resolvedFolderID,
            title: finalTitle,
            orderKey: newKey,
            pageCount: 1,
            strokeCount: 0,
            isFavorite: selectedSection == .favorites,
            isLocked: selectedSection == .vault,
            trashedAtMs: nil,
            createdAtMs: now,
            updatedAtMs: now,
            tags: initialTags,
            packageURL: nil,
            coverAccentHex: activeAccentHexString()
        )
        notes.insert(note, at: 0)
        return note
    }

    private func storeNewNote(
        title: String,
        folderID: String?,
        paper: PaperTemplate,
        in library: any NoteLibrary
    ) async -> WorkspaceNote? {
        guard !isCreatingNote else { return nil }
        isCreatingNote = true
        let isFavorite = selectedSection == .favorites

        return await withCheckedContinuation { continuation in
            enqueue {
                var created: WorkspaceNote?
                do {
                    let note: WorkspaceNote
                    if let creator = library as? any TemplatedNoteCreating {
                        note = try await creator.createNote(
                            title: title, folderID: folderID, template: paper, inVault: false
                        )
                    } else {
                        note = try await library.createNote(title: title, folderID: folderID)
                    }
                    self.stored.notes.insert(note, at: 0)
                    self.showStored()
                    if isFavorite {
                        self.toggleFavorite(noteID: note.id)
                    }
                    created = note
                } catch {
                    self.report("Could not create the note.", error)
                }
                self.isCreatingNote = false
                continuation.resume(returning: created)
            }
        }
    }

    var selectedFolderID: String? {
        if case .folder(let id) = selectedSection { return id }
        return nil
    }

    // MARK: - Vault

    public enum VaultSheet: String, Identifiable {
        case setUp, unlock, changePassphrase
        public var id: String { rawValue }
    }

    /// Opens `note` as soon as the vault is open.
    func askToUnlock(for note: WorkspaceNote) {
        noteWaitingForVault = note
        vaultSheet = .unlock
    }

    func vaultWasUnlocked() {
        guard let note = noteWaitingForVault else { return }
        noteWaitingForVault = nil
        openNote(note)
    }

    func vaultSheetWasClosed() {
        if vault?.status != .unlocked { noteWaitingForVault = nil }
    }

    public func renameNote(noteID: String, title: String) {
        let trimmed = title.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, notes.contains(where: { $0.id == noteID }) else { return }
        let now = Self.nowUnixMs()
        commit("Could not rename the note.") { contents in
            contents.updateNote(noteID) { note in
                note.title = trimmed
                note.updatedAtMs = now
            }
        } write: { library in
            try await library.renameNote(id: noteID, title: trimmed)
            return nil
        }
    }

    public func createFolder(name: String, parentID: String? = nil, colorHex: String = "#007AFF") {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        if let library {
            enqueue {
                do {
                    let folder = try await library.createFolder(name: trimmed, parentID: parentID, colorHex: colorHex)
                    self.stored.folders.append(folder)
                    self.showStored()
                } catch {
                    self.report("Could not create the folder.", error)
                }
            }
            return
        }
        let lastKey = folders.filter { $0.parentID == parentID }.map(\.orderKey).max()
        let folder = WorkspaceFolder(
            id: UUID().uuidString,
            parentID: parentID,
            name: trimmed,
            orderKey: WorkspaceLexoRank.between(lastKey, nil),
            colorHex: colorHex
        )
        folders.append(folder)
    }

    /// Recursively checks descendants for locked notes before allowing folder deletion (Spec 05 §4.2).
    @discardableResult
    public func deleteFolder(id folderID: String) -> Bool {
        let subtreeIDs = WorkspaceContents(folders: folders).folderSubtree(folderID)
        let hasLockedFolder = folders.contains { subtreeIDs.contains($0.id) && $0.isLocked }
        let lockedNotesCount = notes.filter { note in
            guard let fid = note.folderID else { return false }
            return subtreeIDs.contains(fid) && note.isLocked && note.trashedAtMs == nil
        }.count

        if hasLockedFolder || lockedNotesCount > 0 {
            alertMessage = "Locked folders or folders containing locked notes cannot be deleted."
            return false
        }

        let now = Self.nowUnixMs()
        commit("Could not delete the folder.") { contents in
            let subtree = contents.folderSubtree(folderID)
            for idx in contents.folders.indices where subtree.contains(contents.folders[idx].id) {
                contents.folders[idx].trashedAtMs = contents.folders[idx].trashedAtMs ?? now
            }
            for idx in contents.notes.indices {
                if let fid = contents.notes[idx].folderID, subtree.contains(fid) {
                    contents.notes[idx].trashedAtMs = contents.notes[idx].trashedAtMs ?? now
                }
            }
        } write: { library in
            try await library.trashFolder(id: folderID)
            return nil
        }
        if case .folder(let current) = selectedSection, subtreeIDs.contains(current) {
            selectedSection = .allNotes
        }
        return true
    }

    /// Brings back a trashed folder with everything inside it.
    public func restoreFolder(id folderID: String) {
        guard folders.contains(where: { $0.id == folderID && $0.trashedAtMs != nil }) else { return }
        let now = Self.nowUnixMs()
        commit("Could not restore the folder.") { contents in
            let subtree = contents.folderSubtree(folderID)
            for idx in contents.folders.indices where subtree.contains(contents.folders[idx].id) {
                contents.folders[idx].trashedAtMs = nil
            }
            // Another window can have deleted the parent since. Below it the folder would be out of reach.
            if let idx = contents.folders.firstIndex(where: { $0.id == folderID }),
               let parentID = contents.folders[idx].parentID,
               contents.folders.contains(where: { $0.id == parentID && $0.trashedAtMs != nil }) {
                contents.folders[idx].parentID = nil
            }
            for idx in contents.notes.indices {
                if let fid = contents.notes[idx].folderID, subtree.contains(fid) {
                    contents.notes[idx].trashedAtMs = nil
                    contents.notes[idx].updatedAtMs = now
                }
            }
        } write: { library in
            try await library.restoreFolder(id: folderID)
            return nil
        }
    }

    public func toggleFavorite(noteID: String) {
        guard let note = notes.first(where: { $0.id == noteID }) else { return }
        let isFavorite = !note.isFavorite
        let now = Self.nowUnixMs()
        commit("Could not change the favorite.") { contents in
            contents.updateNote(noteID) { note in
                note.isFavorite = isFavorite
                note.updatedAtMs = now
            }
        } write: { library in
            try await library.setFavorite(id: noteID, isFavorite)
            return nil
        }
    }

    public func openNote(_ note: WorkspaceNote) {
        if isSelectionMode {
            toggleNoteSelection(note.id)
            return
        }
        documentRouter?.openDocument(note: note)
    }

    public func startVoiceNote() {
        let folderID: String?
        if case .folder(let id) = selectedSection {
            folderID = id
        } else {
            folderID = nil
        }
        documentRouter?.startVoiceRecording(inFolderID: folderID)
    }

    // MARK: - LexoRank Drag & Drop Reordering

    public func reorderNote(draggedID: String, targetID: String) {
        guard draggedID != targetID else { return }
        let orderedWithoutDragged = visibleNotes
            .filter { $0.id != draggedID }
            .sorted { $0.orderKey < $1.orderKey }
        guard let targetIdx = orderedWithoutDragged.firstIndex(where: { $0.id == targetID }),
              notes.contains(where: { $0.id == draggedID })
        else { return }

        // Keys repeat across folders, so the neighbour before is the last one with a smaller key.
        let nextKey = orderedWithoutDragged[targetIdx].orderKey
        let previous = orderedWithoutDragged[..<targetIdx].last(where: { $0.orderKey < nextKey })
        let previousID = previous?.id
        let newKey = WorkspaceLexoRank.between(previous?.orderKey, nextKey)
        let now = Self.nowUnixMs()
        commit("Could not move the note.") { contents in
            contents.updateNote(draggedID) { note in
                note.orderKey = newKey
                note.updatedAtMs = now
            }
        } write: { library in
            let storedKey = try await library.reorderNote(
                id: draggedID,
                after: self.stored.notes.first(where: { $0.id == previousID })?.orderKey,
                before: self.stored.notes.first(where: { $0.id == targetID })?.orderKey
            )
            return { contents in
                contents.updateNote(draggedID) { note in
                    note.orderKey = storedKey
                    note.updatedAtMs = now
                }
            }
        }
        sortOption = .customOrder
    }

    public func reorderFolder(draggedID: String, targetID: String) {
        guard draggedID != targetID,
              let dragged = folders.first(where: { $0.id == draggedID }),
              let targetFolder = folders.first(where: { $0.id == targetID })
        else { return }
        // `NoteLibrary` cannot give a folder another parent.
        guard library == nil || dragged.parentID == targetFolder.parentID else { return }

        let siblingsWithoutDragged = activeFolders.filter {
            $0.parentID == targetFolder.parentID && $0.id != draggedID
        }
        guard let targetPos = siblingsWithoutDragged.firstIndex(where: { $0.id == targetID }) else { return }
        let nextKey = targetFolder.orderKey
        let previous = siblingsWithoutDragged[..<targetPos].last(where: { $0.orderKey < nextKey })
        let previousID = previous?.id
        let parentID = targetFolder.parentID
        let newKey = WorkspaceLexoRank.between(previous?.orderKey, nextKey)
        commit("Could not move the folder.") { contents in
            guard let idx = contents.folders.firstIndex(where: { $0.id == draggedID }) else { return }
            contents.folders[idx].parentID = parentID
            contents.folders[idx].orderKey = newKey
        } write: { library in
            let storedKey = try await library.reorderFolder(
                id: draggedID,
                after: self.stored.folders.first(where: { $0.id == previousID })?.orderKey,
                before: self.stored.folders.first(where: { $0.id == targetID })?.orderKey
            )
            return { contents in
                guard let idx = contents.folders.firstIndex(where: { $0.id == draggedID }) else { return }
                contents.folders[idx].orderKey = storedKey
            }
        }
    }

    // MARK: - Selection & 8 Batch Actions

    public func enterSelectionMode(selecting noteID: String? = nil) {
        isSelectionMode = true
        if let noteID {
            selectedNoteIDs.insert(noteID)
        }
    }

    public func toggleNoteSelection(_ noteID: String) {
        if selectedNoteIDs.contains(noteID) {
            selectedNoteIDs.remove(noteID)
        } else {
            selectedNoteIDs.insert(noteID)
        }
    }

    public func performBatchAction(_ action: WorkspaceBatchAction) {
        guard availableBatchActions.contains(action) else { return }
        switch action {
        case .selectAll:
            let visibleIDs = Set(visibleNotes.map(\.id))
            if selectedNoteIDs == visibleIDs && !visibleIDs.isEmpty {
                selectedNoteIDs.removeAll()
            } else {
                selectedNoteIDs = visibleIDs
            }
        case .merge:
            mergeSelectedNotes()
        case .export:
            exportSelectedNotes()
        case .duplicate:
            duplicateSelectedNotes()
        case .move:
            if !selectedNoteIDs.isEmpty {
                isMoveSheetPresented = true
            }
        case .recover:
            recoverNotes(selectedNoteIDs)
        case .delete:
            deleteSelectedNotes()
        case .close:
            exitSelectionMode()
        }
    }

    public func moveSelectedNotes(toFolderID targetFolderID: String?) {
        let now = Self.nowUnixMs()
        let ids = notes.map(\.id).filter { selectedNoteIDs.contains($0) }
        if !ids.isEmpty {
            commit("Could not move the notes.") { contents in
                for id in ids {
                    contents.updateNote(id) { note in
                        note.folderID = targetFolderID
                        note.updatedAtMs = now
                    }
                }
            } write: { library in
                try await library.moveNotes(ids: ids, toFolder: targetFolderID)
                return nil
            }
        }
        isMoveSheetPresented = false
        exitSelectionMode()
    }

    public func exitSelectionMode() {
        selectedNoteIDs.removeAll()
        isSelectionMode = false
    }

    private func mergeSelectedNotes() {
        let selected = visibleNotes.filter { selectedNoteIDs.contains($0.id) }
        guard selected.count >= 2 else { return }
        documentRouter?.mergeDocuments(notes: selected)

        let mergedPages = selected.reduce(0) { $0 + $1.pageCount }
        let mergedStrokes = selected.reduce(0) { $0 + $1.strokeCount }
        let mergedTags = Array(Set(selected.flatMap(\.tags))).sorted()
        let now = Self.nowUnixMs()
        let merged = WorkspaceNote(
            id: UUID().uuidString,
            folderID: selected.first?.folderID,
            title: "\(selected[0].title) + \(selected.count - 1) merged",
            orderKey: WorkspaceLexoRank.between(notes.map(\.orderKey).max(), nil),
            pageCount: mergedPages,
            strokeCount: mergedStrokes,
            isFavorite: selected.contains(where: \.isFavorite),
            isLocked: selected.contains(where: \.isLocked),
            trashedAtMs: nil,
            createdAtMs: now,
            updatedAtMs: now,
            tags: mergedTags,
            packageURL: nil,
            coverAccentHex: selected[0].coverAccentHex
        )
        notes.insert(merged, at: 0)
        exitSelectionMode()
    }

    private func exportSelectedNotes() {
        let selected = visibleNotes.filter { selectedNoteIDs.contains($0.id) }
        guard !selected.isEmpty else { return }
        documentRouter?.exportDocuments(notes: selected)
        exitSelectionMode()
    }

    private func duplicateSelectedNotes() {
        let selected = visibleNotes.filter { selectedNoteIDs.contains($0.id) }
        guard !selected.isEmpty else { return }
        let now = Self.nowUnixMs()
        var lastKey = notes.map(\.orderKey).max()
        for source in selected {
            let nextKey = WorkspaceLexoRank.between(lastKey, nil)
            lastKey = nextKey
            let copy = WorkspaceNote(
                id: UUID().uuidString,
                folderID: source.folderID,
                title: "\(source.title) Copy",
                orderKey: nextKey,
                pageCount: source.pageCount,
                strokeCount: source.strokeCount,
                isFavorite: source.isFavorite,
                isLocked: source.isLocked,
                trashedAtMs: nil,
                createdAtMs: now,
                updatedAtMs: now,
                tags: source.tags,
                packageURL: nil,
                coverAccentHex: source.coverAccentHex
            )
            notes.insert(copy, at: 0)
        }
        exitSelectionMode()
    }

    func recoverNotes(_ selection: Set<String>) {
        let now = Self.nowUnixMs()
        let ids = notes.filter { selection.contains($0.id) && $0.trashedAtMs != nil }.map(\.id)
        for id in ids {
            commit("Could not restore the note.") { contents in
                // A note whose folder is still in the trash comes back to the root.
                let trashedFolderIDs = Set(contents.folders.filter { $0.trashedAtMs != nil }.map(\.id))
                contents.updateNote(id) { note in
                    note.trashedAtMs = nil
                    note.updatedAtMs = now
                    if let fid = note.folderID, trashedFolderIDs.contains(fid) {
                        note.folderID = nil
                    }
                }
            } write: { library in
                try await library.restoreNote(id: id)
                return nil
            }
        }
        exitSelectionMode()
    }

    func requestEmptyTrash() {
        requestDeletion(of: Set(notes.map(\.id)))
    }

    func requestDeletion(of selection: Set<String>) {
        guard isInTrashSection else { return }
        let ids = notes.filter { $0.trashedAtMs != nil && selection.contains($0.id) }.map(\.id)
        if !ids.isEmpty { pendingDeletion = ids }
    }

    func confirmDeletion(_ ids: [String]) {
        pendingDeletion = nil
        guard !ids.isEmpty else { return }
        guard !ids.contains(where: { isNoteOpen($0) }) else {
            alertMessage = "Close the open notes before deleting them permanently."
            return
        }
        let selected = Set(ids)
        commit("Could not delete the selected notes.") { contents in
            contents.notes.removeAll { selected.contains($0.id) && $0.trashedAtMs != nil }
        } write: { library in
            try await library.deletePermanently(ids: ids)
            return nil
        }
        exitSelectionMode()
    }

    private func deleteSelectedNotes() {
        if isInTrashSection {
            requestDeletion(of: selectedNoteIDs)
            return
        } else {
            let now = Self.nowUnixMs()
            let ids = notes.filter { selectedNoteIDs.contains($0.id) && $0.trashedAtMs == nil }.map(\.id)
            for id in ids {
                commit("Could not delete the note.") { contents in
                    contents.updateNote(id) { note in
                        note.trashedAtMs = now
                    }
                } write: { library in
                    try await library.trashNote(id: id)
                    return nil
                }
            }
        }
        exitSelectionMode()
    }

    // MARK: - Helpers

    private func sortNotes(_ input: [WorkspaceNote]) -> [WorkspaceNote] {
        switch sortOption {
        case .modifiedDescending:
            return input.sorted { $0.updatedAtMs > $1.updatedAtMs }
        case .createdDescending:
            return input.sorted { $0.createdAtMs > $1.createdAtMs }
        case .titleAscending:
            return input.sorted { $0.title.localizedCaseInsensitiveCompare($1.title) == .orderedAscending }
        case .customOrder:
            return input.sorted { $0.orderKey < $1.orderKey }
        }
    }

    private func activeAccentHexString() -> String {
        switch activeAccentTheme {
        case .inkBlue: "#007AFF"
        case .forestGreen: "#1E7F4F"
        case .deepIndigo: "#4338CA"
        case .plumPurple: "#8B3A8F"
        case .coralRose: "#D9485F"
        case .graphiteMono: "#3A3D42"
        }
    }

    private nonisolated static func nowUnixMs() -> Int64 {
        Int64(Date().timeIntervalSince1970 * 1000.0)
    }

    // MARK: - Seed Data for Clean First Launch

    public nonisolated static func defaultFolders() -> [WorkspaceFolder] {
        [
            WorkspaceFolder(
                id: "folder-lectures",
                parentID: nil,
                name: "Lectures",
                orderKey: "0|h00000:",
                colorHex: "#007AFF",
                iconName: "book.closed.fill"
            ),
            WorkspaceFolder(
                id: "folder-research",
                parentID: nil,
                name: "Research",
                orderKey: "0|i00000:",
                colorHex: "#1E7F4F",
                iconName: "doc.text.magnifyingglass"
            ),
            WorkspaceFolder(
                id: "folder-linear-algebra",
                parentID: "folder-lectures",
                name: "Linear Algebra",
                orderKey: "0|h00000:",
                colorHex: "#4338CA",
                iconName: "function"
            )
        ]
    }

    public nonisolated static func defaultNotes() -> [WorkspaceNote] {
        let now = nowUnixMs()
        return [
            WorkspaceNote(
                id: "note-welcome",
                folderID: "folder-lectures",
                title: "Welcome to InkForge",
                orderKey: "0|h00000:",
                pageCount: 3,
                strokeCount: 142,
                isFavorite: true,
                isLocked: false,
                createdAtMs: now - 86_400_000,
                updatedAtMs: now - 3_600_000,
                tags: ["guide", "getting-started"],
                coverAccentHex: "#007AFF"
            ),
            WorkspaceNote(
                id: "note-eigenvalues",
                folderID: "folder-linear-algebra",
                title: "Eigenvalues & Eigenvectors",
                orderKey: "0|i00000:",
                pageCount: 8,
                strokeCount: 624,
                isFavorite: false,
                isLocked: false,
                createdAtMs: now - 172_800_000,
                updatedAtMs: now - 7_200_000,
                tags: ["math", "exam"],
                coverAccentHex: "#4338CA"
            ),
            WorkspaceNote(
                id: "note-journal",
                folderID: "folder-research",
                title: "Literature Review Notes",
                orderKey: "0|j00000:",
                pageCount: 5,
                strokeCount: 310,
                isFavorite: true,
                isLocked: false,
                createdAtMs: now - 259_200_000,
                updatedAtMs: now - 14_400_000,
                tags: ["research", "reading"],
                coverAccentHex: "#1E7F4F"
            )
        ]
    }
}

// MARK: - Notes on Paper of Choice

extension WorkspaceViewModel: TemplatedNoteCreating {
    public func createNote(
        title: String, folderID: String?, template: PaperTemplate, inVault: Bool
    ) async throws -> WorkspaceNote {
        guard let creator = library as? any TemplatedNoteCreating else {
            throw NoteLibraryError.storage("This library has no paper templates.")
        }
        return try await withCheckedThrowingContinuation { continuation in
            enqueue {
                do {
                    let note = try await creator.createNote(
                        title: title, folderID: folderID, template: template, inVault: inVault
                    )
                    self.stored.notes.insert(note, at: 0)
                    self.showStored()
                    if self.selectedSection == .favorites, !inVault {
                        self.toggleFavorite(noteID: note.id)
                    }
                    continuation.resume(returning: note)
                } catch {
                    continuation.resume(throwing: error)
                }
            }
        }
    }
}
