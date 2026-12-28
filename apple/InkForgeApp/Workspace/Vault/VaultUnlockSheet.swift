import SwiftUI

public struct VaultUnlockSheet: View {
    @Environment(\.dismiss) private var dismiss
    @Bindable private var controller: VaultController
    private let onUnlocked: () -> Void

    public init(controller: VaultController, onUnlocked: @escaping () -> Void = {}) {
        self.controller = controller
        self.onUnlocked = onUnlocked
    }

    public var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    switch controller.status {
                    case .unlocked:
                        Text("Your vault is unlocked.")
                        vaultButton("Lock Vault") { Task { await controller.lock() } }
                    case .locked:
                        Text("Choose how to unlock your private notes.")
                        Picker("Unlock with", selection: Binding(get: { controller.method }, set: { controller.select($0) })) {
                            ForEach(VaultUnlockMethod.allCases, id: \.self) { Text($0.rawValue).tag($0) }
                        }.inkMinimumTapTarget(alignment: .leading)
                        switch controller.method {
                        case .passphrase: vaultSecretField("Passphrase", text: $controller.passphrase)
                        case .recovery: vaultSecretField("Recovery key", text: $controller.recoveryInput)
                        case .biometrics: EmptyView()
                        }
                        vaultButton("Unlock Vault") {
                            Task {
                                if await controller.unlock(controller.method) {
                                    dismiss()
                                    onUnlocked()
                                }
                            }
                        }
                    case .notCreated:
                        Text("Set up a vault before using it.")
                    }
                    if let issue = controller.issue { vaultMessage(issue) }
                    if controller.busy { ProgressView("Working…") }
                }.padding(20).disabled(controller.busy)
            }
            .foregroundStyle(InkTheme.textPrimary)
            .background(InkTheme.surfaceGrouped)
            .navigationTitle("Vault")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close") { dismiss() }.inkMinimumTapTarget()
                }
            }
        }
        .modifier(VaultSheetLifecycle(controller: controller))
        .task { await controller.refresh() }
    }
}
