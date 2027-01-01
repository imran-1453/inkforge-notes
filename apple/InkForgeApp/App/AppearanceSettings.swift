import Foundation
import InkColdBridge
import Observation
import os

private let log = Logger(subsystem: "com.inkforge.notes", category: "Appearance")

/// Light or dark and the accent color. All windows share one, so they always look the same.
@MainActor
@Observable
public final class AppearanceSettings {
    public var config: AppearanceEyeCarePayload
    let paperDefaults: PaperDefaultsSettings

    @ObservationIgnored private let storage: AppearanceStorage?
    @ObservationIgnored private var lastSave: Task<Void, Never>?

    /// Without a `storage` they are kept in memory only (previews and tests).
    init(
        config: AppearanceEyeCarePayload = AppearanceEyeCarePayload(),
        storage: AppearanceStorage? = nil,
        paperDefaults: PaperDefaultsSettings = PaperDefaultsSettings()
    ) {
        self.config = config
        self.storage = storage
        self.paperDefaults = paperDefaults
    }

    /// Writes in the background, in the order of the calls.
    func save(onFailure: @escaping @MainActor (any Error) -> Void) {
        guard let storage else { return }
        let config = config
        let previous = lastSave
        lastSave = Task {
            await previous?.value
            do {
                try await storage.save(config)
            } catch {
                onFailure(error)
            }
        }
    }

    func waitForSaves() async {
        await lastSave?.value
    }
}

/// Raw JSON access to the shared `ui_preferences` store, always off the main thread.
protocol PreferencesStore: Sendable {
    func preferenceJSON(forKey key: String) async throws -> String?
    func setPreference<T: Encodable & Sendable>(
        _ value: T, schemaVersion: UInt16, forKey key: String
    ) async throws
}

/// The `ui_preferences` table in `meta.sqlite`, shared by appearance and editor tools.
///
/// SQLite blocks, so the actor has a queue of its own instead of a thread of the shared pool.
actor AppearanceStorage: PreferencesStore {
    private let queue = DispatchSerialQueue(label: "com.inkforge.notes.appearance", qos: .userInitiated)
    private let store: UiPreferencesStore

    nonisolated var unownedExecutor: UnownedSerialExecutor { queue.asUnownedSerialExecutor() }

    /// Never call it on the main thread.
    ///
    /// - Parameter folder: the folder of the note library.
    init(folder: URL) throws {
        let database = folder.appending(path: "meta.sqlite", directoryHint: .notDirectory)
        store = try UiPreferencesStore.open(dbPath: database.path(percentEncoded: false))
    }

    func preferenceJSON(forKey key: String) throws -> String? {
        try store.getUiPreferenceJson(key: key)
    }

    func setPreference<T: Encodable & Sendable>(
        _ value: T, schemaVersion: UInt16, forKey key: String
    ) throws {
        let json = String(decoding: try JSONEncoder().encode(value), as: UTF8.self)
        try store.setUiPreferenceJson(key: key, schemaVersion: schemaVersion, payloadJson: json)
    }

    /// Settings that cannot be read must not keep the notes closed, so they become the defaults.
    func load() -> AppearanceEyeCarePayload {
        do {
            guard let json = try store.getUiPreferenceJson(key: InkPreferenceKey.appearanceEyeCare) else {
                return AppearanceEyeCarePayload()
            }
            return try JSONDecoder().decode(AppearanceEyeCarePayload.self, from: Data(json.utf8))
        } catch {
            log.error("Cannot read the appearance: \(String(describing: error), privacy: .public)")
            return AppearanceEyeCarePayload()
        }
    }

    func save(_ config: AppearanceEyeCarePayload) throws {
        let json = String(decoding: try JSONEncoder().encode(config), as: UTF8.self)
        try store.setUiPreferenceJson(
            key: InkPreferenceKey.appearanceEyeCare,
            schemaVersion: config.schema_version,
            payloadJson: json
        )
    }
}
