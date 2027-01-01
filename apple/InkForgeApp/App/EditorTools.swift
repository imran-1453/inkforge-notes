import Combine
import Foundation
import InkCoreFFI
import Observation
import os
import UIKit

private let log = Logger(subsystem: "com.inkforge.notes", category: "EditorTools")

/// Everything an open page needs from the currently chosen tool.
struct ActiveToolState: Sendable {
    var brush: BrushConfigC
    var eraser: InkEraser
    var touchOptions: InkTouchOptions
    var laserFadeDuration: TimeInterval = 1.5
    var scribblesErase = true
}

/// Shared editor tool state for the whole app: pen case, toolbar layout, eraser preferences,
/// and per-tool color palettes.
@MainActor
@Observable
final class EditorTools {
    /// Tools that reach the canvas in step 1 (`maskingTape`, `lasso`, `ruler` wait for later).
    static let supportedToolKinds: Set<PenSlotKind> = [
        .fountain, .ballpoint, .pencil, .highlighter,
        .technical, .calligraphy, .watercolor, .dashed, .laser, .eraser,
    ]
    static let supportedEraserModes: [EraserMode] = EraserMode.allCases

    struct LoadedPreferences: Sendable {
        var toolbar: ToolbarLayoutPayload?
        var penCase: CustomPenCasePayload?
        var eraser: EraserPreferencesPayload?
        var palettes: ToolPaletteLibrary?
    }

    let penCase: PenCaseModel
    let toolbar: ToolbarModel
    let palettes: ToolPaletteModel

    private(set) var activeTool: ActiveToolState
    @ObservationIgnored var saveDebounce: Duration = .milliseconds(300)

    @ObservationIgnored private let storage: (any PreferencesStore)?
    @ObservationIgnored private let toolSubject: CurrentValueSubject<ActiveToolState, Never>
    @ObservationIgnored private var lastRecordedPenCase: CustomPenCasePayload
    @ObservationIgnored private var lastRecordedEraser: EraserPreferencesPayload
    @ObservationIgnored private var pendingOrder: [String] = []
    @ObservationIgnored private var pendingValues: [String: PendingWrite] = [:]
    @ObservationIgnored private var debounceTask: Task<Void, Never>?
    @ObservationIgnored private var writeTask: Task<Void, Never>?
    @ObservationIgnored private var lifecycleCancellables: Set<AnyCancellable> = []

    var toolPublisher: AnyPublisher<ActiveToolState, Never> { toolSubject.eraseToAnyPublisher() }

    /// Reads and decodes all four preference keys off the main thread.
    /// Any unreadable value becomes `nil` so `init` falls back to defaults without overwriting it.
    nonisolated static func load(from storage: any PreferencesStore) async -> LoadedPreferences {
        async let toolbar = decode(ToolbarLayoutPayload.self, key: InkPreferenceKey.toolbarLayout, from: storage)
        async let penCase = decode(CustomPenCasePayload.self, key: InkPreferenceKey.penCase, from: storage)
        async let eraser = decode(EraserPreferencesPayload.self, key: InkPreferenceKey.eraserPrefs, from: storage)
        async let palettes = decode(ToolPaletteLibrary.self, key: InkPreferenceKey.paletteLibrary, from: storage)
        return await LoadedPreferences(toolbar: toolbar, penCase: penCase, eraser: eraser, palettes: palettes)
    }

    init(
        loaded: LoadedPreferences = LoadedPreferences(),
        storage: (any PreferencesStore)? = nil,
        notificationCenter: NotificationCenter = .default
    ) {
        self.storage = storage
        let toolbarPayload = Self.validated(
            loaded.toolbar, key: InkPreferenceKey.toolbarLayout,
            isValid: { ToolbarModel.validate($0).isEmpty }, fallback: ToolbarModel.defaultPayload()
        )
        let penCasePayload = Self.validated(
            loaded.penCase, key: InkPreferenceKey.penCase,
            isValid: { PenCaseModel.validate($0).isEmpty }, fallback: PenCaseModel.defaultPayload()
        )
        let eraserPayload = Self.validated(
            loaded.eraser, key: InkPreferenceKey.eraserPrefs,
            isValid: { PenCaseModel.validateEraser($0).isEmpty }, fallback: PenCaseModel.defaultEraserPreferences()
        )

        toolbar = ToolbarModel(payload: toolbarPayload)
        penCase = PenCaseModel(payload: penCasePayload, eraserPreferences: eraserPayload)
        palettes = ToolPaletteModel(library: loaded.palettes ?? .factory)

        // Ensure the active tool reaches the canvas without deleting or saving hidden stored slots.
        if !Self.supportedToolKinds.contains(penCase.activeKind) {
            _ = penCase.switchBackToLastWritingPen()
        }

        lastRecordedPenCase = penCase.payload
        lastRecordedEraser = penCase.eraserPreferences
        let initialTool = Self.makeActiveTool(from: penCase)
        activeTool = initialTool
        toolSubject = CurrentValueSubject(initialTool)

        syncQuickColorsFromPalettes()
        installModelCallbacks()
        if storage != nil { installLifecycleObservers(on: notificationCenter) }
    }

    /// Called by `InkTouchView` after a one-shot eraser stroke finishes.
    func handleOneShotEraserUsed() {
        guard penCase.isEraserActive else { return }
        _ = penCase.switchBackToLastWritingPen()
    }

    /// Writes any pending preference changes immediately and waits until all writes finish.
    func flush() async {
        while writeTask != nil || !pendingOrder.isEmpty {
            debounceTask?.cancel()
            debounceTask = nil
            startWriteIfNeeded()
            await writeTask?.value
        }
    }

    // MARK: - Tool Mapping

    static func makeActiveTool(from penCase: PenCaseModel) -> ActiveToolState {
        let eraser = SlotBrush.eraser(from: penCase.eraserPreferences)
        let isEraser = penCase.isEraserActive

        var touchOptions = InkTouchOptions()
        touchOptions.isEraserSelected = isEraser
        touchOptions.usesLassoEraser = eraser.mode == .lasso
        touchOptions.isHoldToEraseEnabled = penCase.eraserPreferences.hold_to_erase_enabled
        touchOptions.allowsFingerHoldToErase = false
        touchOptions.holdToEraseSensitivity = penCase.eraserPreferences.hold_to_erase_sensitivity

        let brush: BrushConfigC
        if isEraser {
            touchOptions.brushFlags = penCase.eraserPreferences.auto_deselect_after_use
                ? SlotBrush.FlagBit.autoDeselectHint : 0
            let fallbackSlot = penCase.payload.previous_writing_slot_id.flatMap { id in
                penCase.slots.first { $0.slot_id == id }
            } ?? penCase.slots.first { PenSlotKind(rawValue: $0.tool_kind)?.isWritingPen == true }
            brush = fallbackSlot.flatMap {
                SlotBrush.brushConfig(for: $0, globalStability: penCase.payload.global_stability)
            } ?? .defaultPen
        } else {
            let config = SlotBrush.brushConfig(
                for: penCase.activeSlot, globalStability: penCase.payload.global_stability, autoDeselectHint: false
            ) ?? .defaultPen
            brush = config
            touchOptions.brushFlags = config.flags
        }
        if brush.brush_kind == 8 { touchOptions.isHoldToEraseEnabled = false }
        return ActiveToolState(
            brush: brush, eraser: eraser, touchOptions: touchOptions,
            laserFadeDuration: TimeInterval(penCase.activeSlot.laser_fade_duration_sec),
            scribblesErase: penCase.eraserPreferences.scribble_to_erase_enabled
        )
    }

    // MARK: - Wiring & Persistence

    private func installModelCallbacks() {
        toolbar.onChange = { [weak self] payload in self?.enqueue(.toolbar(payload)) }
        penCase.onChange = { [weak self] change in
            guard let self else { return }
            let next = Self.makeActiveTool(from: self.penCase)
            self.activeTool = next
            self.toolSubject.send(next)
            if change.payload != self.lastRecordedPenCase {
                self.lastRecordedPenCase = change.payload
                self.enqueue(.penCase(change.payload))
            }
            if change.eraserPreferences != self.lastRecordedEraser {
                self.lastRecordedEraser = change.eraserPreferences
                self.enqueue(.eraser(change.eraserPreferences))
            }
        }
        palettes.onChange = { [weak self] library in
            guard let self else { return }
            self.syncQuickColorsFromPalettes()
            self.enqueue(.palettes(library))
        }
    }

    private func syncQuickColorsFromPalettes() {
        for kind in PenSlotKind.allCases where kind.supportsColorStrip {
            guard let swatches = palettes.activePalette(for: kind)?.swatches_rgba_packed else { continue }
            let normalized = swatches.map { raw -> UInt32 in
                let rgba = InkPackedColor.unpack(raw)
                return InkPackedColor.pack(red: rgba.red, green: rgba.green, blue: rgba.blue, alpha: rgba.alpha)
            }
            penCase.setQuickColors(normalized, for: kind)
        }
    }

    private func installLifecycleObservers(on center: NotificationCenter) {
        for name in [UIApplication.willResignActiveNotification, UIApplication.didEnterBackgroundNotification] {
            center.publisher(for: name)
                .sink { [weak self] _ in Task { @MainActor [weak self] in self?.flushForBackground() } }
                .store(in: &lifecycleCancellables)
        }
    }

    private func flushForBackground() {
        guard writeTask != nil || !pendingOrder.isEmpty else { return }
        let time = ExtraRunningTime(name: "Save editor tools")
        Task { [weak self] in
            await self?.flush()
            time.end()
        }
    }

    private func enqueue(_ write: PendingWrite) {
        guard storage != nil else { return }
        pendingValues[write.key] = write
        pendingOrder.removeAll { $0 == write.key }
        pendingOrder.append(write.key)

        debounceTask?.cancel()
        let delay = saveDebounce
        debounceTask = Task { [weak self] in
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled, let self else { return }
            self.debounceTask = nil
            self.startWriteIfNeeded()
        }
    }

    private func startWriteIfNeeded() {
        guard writeTask == nil, !pendingOrder.isEmpty, let storage else { return }
        writeTask = Task { [weak self] in
            defer { self?.writeTask = nil }
            while let self, !self.pendingOrder.isEmpty {
                let batch = self.pendingOrder.compactMap { self.pendingValues.removeValue(forKey: $0) }
                self.pendingOrder.removeAll()
                for item in batch {
                    do {
                        try await item.write(to: storage)
                    } catch {
                        log.error("Cannot save \(item.key, privacy: .public): \(String(describing: error), privacy: .public)")
                    }
                }
            }
        }
    }

    private static func validated<T>(_ value: T?, key: String, isValid: (T) -> Bool, fallback: T) -> T {
        if let value, isValid(value) { return value }
        if value != nil { log.error("Stored \(key, privacy: .public) is invalid; using defaults.") }
        return fallback
    }

    private nonisolated static func decode<T: Decodable & Sendable>(
        _ type: T.Type, key: String, from storage: any PreferencesStore
    ) async -> T? {
        do {
            guard let json = try await storage.preferenceJSON(forKey: key) else { return nil }
            return try JSONDecoder().decode(T.self, from: Data(json.utf8))
        } catch {
            log.error("Cannot read \(key, privacy: .public): \(String(describing: error), privacy: .public)")
            return nil
        }
    }

    private enum PendingWrite: Sendable {
        case toolbar(ToolbarLayoutPayload)
        case penCase(CustomPenCasePayload)
        case eraser(EraserPreferencesPayload)
        case palettes(ToolPaletteLibrary)

        var key: String {
            switch self {
            case .toolbar: InkPreferenceKey.toolbarLayout
            case .penCase: InkPreferenceKey.penCase
            case .eraser: InkPreferenceKey.eraserPrefs
            case .palettes: InkPreferenceKey.paletteLibrary
            }
        }

        func write(to storage: any PreferencesStore) async throws {
            switch self {
            case .toolbar(let p): try await storage.setPreference(p, schemaVersion: p.schema_version, forKey: key)
            case .penCase(let p): try await storage.setPreference(p, schemaVersion: p.schema_version, forKey: key)
            case .eraser(let p): try await storage.setPreference(p, schemaVersion: p.schema_version, forKey: key)
            case .palettes(let l): try await storage.setPreference(l, schemaVersion: l.schema_version, forKey: key)
            }
        }
    }
}
