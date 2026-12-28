import SwiftUI

/// The state of the vault above its notes, with what the user can do about it.
struct VaultBar: View {
    let vault: VaultController
    let onOpen: (WorkspaceViewModel.VaultSheet) -> Void

    var body: some View {
        HStack(spacing: 12) {
            switch vault.status {
            case .notCreated:
                Label("Protect private notes with a passphrase.", systemImage: "lock.shield")
                Spacer(minLength: 0)
                button("Set Up Vault") { onOpen(.setUp) }
            case .locked:
                Label("The vault is locked.", systemImage: "lock.fill")
                Spacer(minLength: 0)
                button("Unlock Vault") { onOpen(.unlock) }
            case .unlocked:
                Label("The vault is open.", systemImage: "lock.open")
                Spacer(minLength: 0)
                button("Change Passphrase") { onOpen(.changePassphrase) }
                button("Lock Vault") { Task { await vault.lock() } }
            }
        }
        .font(.subheadline)
        .padding(.horizontal, 16)
        .background(.bar)
        .task { await vault.syncStatus() }
    }

    private func button(_ title: String, action: @escaping () -> Void) -> some View {
        Button(action: action) { Text(title).inkMinimumTapTarget() }
    }
}
