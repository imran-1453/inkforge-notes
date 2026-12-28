import Foundation
import UIKit

/// Watches the memory and the main thread for as long as the app runs.
@MainActor
final class AppHealth {
    /// The switch in the Settings app of the iPad that shows the performance panel.
    static let showsPanelKey = "ShowPerformancePanel"

    let telemetry: TelemetryHUDModel
    private let watchdog: MainThreadWatchdog

    init(frames: FrameSynchronizer) {
        watchdog = MainThreadWatchdog()
        telemetry = TelemetryHUDModel(watchdog: watchdog, frameSynchronizer: frames)
    }

    func start() {
        MemoryBudgetGuard.shared.installMemoryWarningObserver()
        watchdog.start(enableMetricKit: true)
        #if DEBUG
        MainThreadTripwire.install()
        #endif
    }
}

/// Runs `action` whenever the system asks for memory, as long as this object lives.
final class MemoryRelief: Sendable {
    private let memory: MemoryBudgetGuard
    private let token: EvictionHandlerToken

    init(
        memory: MemoryBudgetGuard = .shared, label: String,
        action: @escaping @MainActor @Sendable () async -> Void
    ) {
        self.memory = memory
        token = memory.registerEvictionHandler(tier: .immediate, label: label) {
            Task { @MainActor in await action() }
        }
    }

    deinit {
        memory.unregisterEvictionHandler(token)
    }
}
