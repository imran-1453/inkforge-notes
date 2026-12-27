import Foundation
import Observation

/// The objects the whole app shares.
struct AppServices {
    let resources: CanvasResources
    let library: any NoteLibrary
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
    /// Note ID to the window that edits it. A window that goes away drops out by itself.
    @ObservationIgnored private let editors = NSMapTable<NSString, AnyObject>.strongToWeakObjects()
    @ObservationIgnored private var isStarting = false
    private let frames = FrameSynchronizer()

    init() {
        // Before everything else, so that no trip to the background is missed.
        frames.installLifecycleObservers()
    }

    /// Call it again after a failure to retry.
    func start() async {
        if case .ready = phase { return }
        guard !isStarting else { return }
        isStarting = true
        defer { isStarting = false }
        phase = .starting

        let frames = frames
        do {
            // Compiling pipelines and opening the storage must not block the main thread.
            let services = try await Task.detached(priority: .userInitiated) {
                try Self.makeServices(frames: frames)
            }.value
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

    func releaseNote(_ id: String) {
        editors.removeObject(forKey: id as NSString)
    }

    private nonisolated static func makeServices(frames: FrameSynchronizer) throws -> AppServices {
        let context = try MetalDeviceContext.shared()
        let tips = try BrushTipAtlas(device: context.device)
        let resources = try CanvasResources(
            context: context,
            renderer: StrokeRenderer(context: context, tips: tips),
            tips: tips,
            frames: frames
        )

        let folder = storageFolder()
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        return AppServices(resources: resources, library: try makeLibrary(in: folder))
    }

    /// UI tests pass `-InkStorageFolder <name>` to start with a clean, separate library.
    private nonisolated static func storageFolder() -> URL {
        let name = UserDefaults.standard.string(forKey: "InkStorageFolder") ?? "Library"
        return URL.applicationSupportDirectory.appending(path: name, directoryHint: .isDirectory)
    }

    /// The only place that creates the note library. It throws until the Rust storage is connected.
    private nonisolated static func makeLibrary(in folder: URL) throws -> any NoteLibrary {
        throw NoteLibraryError.storage("Storage not connected: this build cannot read or save notes yet.")
    }
}
