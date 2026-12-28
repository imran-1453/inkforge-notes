import SwiftUI

public struct VaultSetupSheet: View {
    public enum Mode { case create, changePassphrase }

    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @Bindable private var controller: VaultController
    @State private var recorded = false
    private let mode: Mode
    private let onFinished: () -> Void

    public init(controller: VaultController, mode: Mode = .create, onFinished: @escaping () -> Void = {}) {
        self.controller = controller
        self.mode = mode
        self.onFinished = onFinished
    }

    public var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    if let key = controller.recoveryDisplay {
                        Text("Write down your recovery key").font(.title2.bold())
                        Text("You’ll see this key only once. If you lose both the key and your passphrase, nobody can restore your notes.")
                        // The app switcher keeps a picture of the screen.
                        Text(phase == .background || phase == .inactive ? "Hidden" : key)
                            .font(.body.monospaced()).privacySensitive()
                            .padding(12).frame(maxWidth: .infinity, alignment: .leading)
                            .background(InkTheme.accentTintFill(), in: RoundedRectangle(cornerRadius: InkTheme.Radius.noteCard))
                            .accessibilityLabel("Recovery key").accessibilityValue(key)
                        Toggle("I’ve written down my recovery key", isOn: $recorded).inkMinimumTapTarget()
                        vaultButton("Done") { finish() }.disabled(!recorded)
                    } else {
                        form
                    }
                }.padding(20)
            }
            .foregroundStyle(InkTheme.textPrimary)
            .background(InkTheme.surfaceGrouped)
            .navigationTitle(mode == .create ? "Set Up Vault" : "Change Passphrase")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                if controller.recoveryDisplay == nil {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("Cancel") { dismiss() }.inkMinimumTapTarget().disabled(controller.busy)
                    }
                }
            }
        }
        .interactiveDismissDisabled(controller.busy || controller.recoveryDisplay != nil)
        .modifier(VaultSheetLifecycle(controller: controller))
    }

    private var form: some View {
        VStack(alignment: .leading, spacing: 16) {
            if mode == .changePassphrase {
                ChoiceRow("Verify with", selection: Binding(get: { controller.method }, set: { controller.select($0) }),
                          options: [(value: VaultUnlockMethod.passphrase, name: "Current Passphrase"),
                                    (value: .recovery, name: "Recovery Key")])
                if controller.method == .recovery {
                    vaultSecretField("Recovery key", text: $controller.recoveryInput)
                } else {
                    vaultSecretField("Current passphrase", text: $controller.passphrase)
                }
            }
            vaultSecretField("New passphrase", text: $controller.newPassphrase)
            vaultSecretField("Confirm passphrase", text: $controller.confirmation)
            Text("Use at least 8 characters and two kinds of characters, such as letters and numbers.")
                .font(.footnote).foregroundStyle(InkTheme.textSecondary)
            if mode == .create {
                Toggle("Use Face ID or Touch ID", isOn: $controller.useBiometrics).inkMinimumTapTarget()
            }
            if let issue = controller.issue { vaultMessage(issue) }
            if controller.busy { ProgressView("Working…") }
            vaultButton(mode == .create ? "Create Vault" : "Save Passphrase") {
                Task {
                    if mode == .create { await controller.create() }
                    else if await controller.changePassphrase() { finish() }
                }
            }
        }.disabled(controller.busy)
    }

    private func finish() {
        controller.close()
        dismiss()
        onFinished()
    }
}

@MainActor
struct VaultSheetLifecycle: ViewModifier {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    let controller: VaultController

    func body(content: Content) -> some View {
        content
            .onChange(of: phase) { _, phase in
                guard phase == .background else { return }
                // The app itself locks the vault, after the open notes have been saved.
                if !controller.mustStayOpen {
                    controller.close()
                    dismiss()
                }
            }
            .onDisappear { controller.close() }
    }
}

@MainActor
func vaultSecretField(_ label: String, text: Binding<String>) -> some View {
    SecureField(label, text: text)
        .textInputAutocapitalization(.never).autocorrectionDisabled()
        // Keeps the system from offering to store the passphrase with the web passwords.
        .textContentType(.oneTimeCode)
        .textFieldStyle(.roundedBorder).accessibilityLabel(label)
        .inkMinimumTapTarget(alignment: .leading).privacySensitive()
}

@MainActor
func vaultButton(_ title: String, action: @escaping @MainActor () -> Void) -> some View {
    Button(action: action) {
        // The screens set a text colour, which would win over the white of the button.
        Text(title).foregroundStyle(.white)
            .frame(minHeight: InkTheme.HIG.minimumTapTarget).frame(maxWidth: .infinity)
    }
    .buttonStyle(.borderedProminent).tint(InkTheme.accentPrimary())
}

@MainActor
func vaultMessage(_ issue: VaultIssue) -> some View {
    Text(issue.message).foregroundStyle(InkTheme.statusDestructive).accessibilityAddTraits(.updatesFrequently)
}
