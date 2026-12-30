import CoreGraphics
import Foundation
import Observation

/// The objects the whole app shares.
struct AppServices {
    let resources: CanvasResources
    let library: any NoteLibrary
    let appearance: AppearanceSettings
    let tools: EditorTools
    /// One for all notes and windows: once a pencil was seen, fingers draw nowhere.
    let contactFilter: PalmRejectionEngine
    let telemetry: TelemetryHUDModel
    /// One for all windows, like the vault itself.
    let vault: VaultController
    let openEditors: OpenEditors
}

/// Creates the shared objects once and knows which notes are open in which window.
@MainActor
@Observable
final class AppEnvironment {
    enum Phase {
        case starting
        case ready(AppServices)
        case failed(String)
    }

    private(set) var phase = Phase.starting
    private(set) var workspaceRevision: UInt64 = 0
    /// Note ID to the window that edits it. A window that goes away drops out by itself.
    @ObservationIgnored private let editors = NSMapTable<NSString, AnyObject>.strongToWeakObjects()
    @ObservationIgnored private var pictureRead: (id: String, task: Task<NotePicturePage, any Error>)?
    @ObservationIgnored private var isStarting = false
    private let frames = FrameSynchronizer()
    private let contactFilter = PalmRejectionEngine()
    private let health: AppHealth
    private let openEditors = OpenEditors()

    init() {
        // Before everything else, so that no trip to the background is missed.
        frames.installLifecycleObservers()
        health = AppHealth(frames: frames)
        health.start()
        contactFilter.loadSensitivity()
    }

    /// Call it again after a failure to retry.
    func start() async {
        if case .ready = phase { return }
        guard !isStarting else { return }
        isStarting = true
        defer { isStarting = false }
        phase = .starting

        let frames = frames
        let contactFilter = contactFilter
        let telemetry = health.telemetry
        let openEditors = openEditors
        do {
            // Compiling pipelines and opening the storage must not block the main thread.
            let services = try await Task.detached(priority: .userInitiated) {
                try await Self.makeServices(
                    frames: frames, contactFilter: contactFilter, telemetry: telemetry,
                    openEditors: openEditors
                ) { [weak self] in self?.workspaceDidChange() }
            }.value
            openEditors.lockWhenInBackground(services.vault)
            await services.vault.syncStatus()
            phase = .ready(services)
        } catch NoteLibraryError.storage(let reason) {
            phase = .failed(reason)
        } catch NoteLibraryError.needsNewerApp {
            phase = .failed("Your notes were saved by a newer version of the app. Update the app to open them.")
        } catch NoteLibraryError.damaged {
            phase = .failed("The note storage is damaged. Nothing was changed.")
        } catch {
            phase = .failed("Drawing could not be started on this device. (\(error))")
        }
    }

    /// One note may be edited in one window only, or the older copy would overwrite the newer one.
    ///
    /// - Returns: `false` when another window has the note open.
    func claimNote(_ id: String, for window: AnyObject) -> Bool {
        if let other = editors.object(forKey: id as NSString), other !== window { return false }
        editors.setObject(window, forKey: id as NSString)
        return true
    }

    func isNoteOpen(_ id: String) -> Bool {
        editors.object(forKey: id as NSString) != nil
    }

    func releaseNote(_ id: String) {
        editors.removeObject(forKey: id as NSString)
    }

    func workspaceDidChange() {
        workspaceRevision += 1
    }

    func waitForPictureRead(_ id: String) async {
        if let pictureRead, pictureRead.id == id {
            _ = await pictureRead.task.result
        }
    }

    func notePicture(_ key: NotePictureKey) async -> CGImage? {
        guard case .ready(let services) = phase, let library = services.library as? RustNoteLibrary,
              let pictures = library.pictures
        else { return nil }
        return await pictures.image(for: key) { [weak self] in
            try await self?.readPicturePage(key.noteID, library: library)
        }
    }

    private func readPicturePage(_ id: String, library: RustNoteLibrary) async throws -> NotePicturePage? {
        guard editors.object(forKey: id as NSString) == nil else { return nil }
        // A window claims the note before waiting for this read and opening its own document.
        let read = Task.detached(priority: .utility) {
            try await NotePicturePage.read(noteID: id, in: library.folder)
        }
        pictureRead = (id, read)
        defer { pictureRead = nil }
        return try await withTaskCancellationHandler {
            try await read.value
        } onCancel: {
            read.cancel()
        }
    }

    private nonisolated static func makeServices(
        frames: FrameSynchronizer, contactFilter: PalmRejectionEngine, telemetry: TelemetryHUDModel,
        openEditors: OpenEditors, picturesRemoved: @escaping @MainActor @Sendable () -> Void
    ) async throws -> AppServices {
        let context = try MetalDeviceContext.shared()
        let tips = try BrushTipAtlas(device: context.device)
        let renderer = try StrokeRenderer(context: context, tips: tips)
        let resources = try CanvasResources(
            context: context,
            renderer: renderer,
            tips: tips,
            frames: frames
        )

        let folder = storageFolder()
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let pictureDirectory = URL.cachesDirectory.appending(path: "Note Pictures", directoryHint: .isDirectory)
            .appending(path: folder.lastPathComponent, directoryHint: .isDirectory)
        let pictureRenderer = NotePictureRenderer(context: context, renderer: renderer, budget: resources.budget)
        let pictures = NotePictures(
            directory: pictureDirectory, budget: resources.budget,
            render: { try await pictureRenderer.render($0) }, picturesRemoved: picturesRemoved
        )
        let library = try RustNoteLibrary(folder: folder, pictures: pictures)
        let appearanceStorage: AppearanceStorage
        do {
            appearanceStorage = try AppearanceStorage(folder: folder)
        } catch {
            throw NoteLibraryError.storage("The settings could not be opened. (\(error))")
        }
        // Read before the first screen appears, so that it never flashes in the wrong colors or tools.
        let config = await appearanceStorage.load()
        let loadedTools = await EditorTools.load(from: appearanceStorage)
        let presets = (try? await RustPaperTemplateSource().presets()) ?? []
        let paperDefaults = await PaperDefaultsSettings(workspaceID: folder.lastPathComponent, presets: presets)
        return AppServices(
            resources: resources,
            library: library,
            appearance: await AppearanceSettings(config: config, storage: appearanceStorage, paperDefaults: paperDefaults),
            tools: await EditorTools(loaded: loadedTools, storage: appearanceStorage),
            contactFilter: contactFilter,
            telemetry: telemetry,
            vault: await VaultController(
                vault: RustNoteVault(workspaceFolder: folder),
                biometrics: KeychainEnclaveBridge(workspaceID: folder.lastPathComponent)
            ),
            openEditors: openEditors
        )
    }

    /// UI tests pass `-InkStorageFolder <name>` to start with a clean, separate library.
    private nonisolated static func storageFolder() -> URL {
        let name = UserDefaults.standard.string(forKey: "InkStorageFolder") ?? "Library"
        return URL.applicationSupportDirectory.appending(path: name, directoryHint: .isDirectory)
    }
}
