import UIKit

/// The pages that are open in any window. When the app leaves the screen, their ink has to reach
/// the disk before the vault is locked: afterwards nothing can be written to a vault note.
@MainActor
final class OpenEditors {
    private let editors = NSHashTable<EditorPages>.weakObjects()
    private var observation: (any NSObjectProtocol)?

    func add(_ pages: EditorPages) {
        editors.add(pages)
    }

    func lockWhenInBackground(_ vault: VaultController) {
        observation = NotificationCenter.default.addObserver(
            forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                let time = ExtraRunningTime(name: "Lock the vault")
                Task {
                    for pages in self.editors.allObjects {
                        await pages.flush()
                    }
                    await vault.background()
                    time.end()
                }
            }
        }
    }
}
