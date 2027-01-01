import SwiftUI

/// Small sheet prompting once for the password of an encrypted PDF during import.
///
/// The entered password is used once to unlock the local temporary copy and is never stored.
public struct PdfPasswordSheet: View {
    public let fileName: String
    public let errorMessage: String?
    public let isUnlocking: Bool
    public let onSubmit: (String) -> Void
    public let onCancel: () -> Void

    @State private var password: String = ""
    @FocusState private var isFieldFocused: Bool

    public init(
        fileName: String,
        errorMessage: String?,
        isUnlocking: Bool,
        onSubmit: @escaping (String) -> Void,
        onCancel: @escaping () -> Void
    ) {
        self.fileName = fileName
        self.errorMessage = errorMessage
        self.isUnlocking = isUnlocking
        self.onSubmit = onSubmit
        self.onCancel = onCancel
    }

    public var body: some View {
        NavigationStack {
            VStack(alignment: .leading, spacing: 16) {
                HStack(spacing: 12) {
                    Image(systemName: "lock.doc.fill")
                        .font(.title2)
                        .foregroundStyle(InkTheme.textSecondary)
                        .accessibilityHidden(true)

                    VStack(alignment: .leading, spacing: 4) {
                        Text(fileName)
                            .font(.headline)
                            .foregroundStyle(InkTheme.textPrimary)
                            .lineLimit(2)

                        Text("Enter the PDF password to import it. The password is used once and never stored.")
                            .font(.subheadline)
                            .foregroundStyle(InkTheme.textSecondary)
                    }
                }

                SecureField("Password", text: $password)
                    .textContentType(.password)
                    .submitLabel(.done)
                    .focused($isFieldFocused)
                    .padding(.horizontal, 12)
                    .frame(minHeight: InkTheme.HIG.minimumTapTarget)
                    .background(
                        RoundedRectangle(cornerRadius: InkTheme.Radius.noteCard, style: .continuous)
                            .fill(InkTheme.surfaceElevated)
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: InkTheme.Radius.noteCard, style: .continuous)
                            .strokeBorder(InkTheme.dividerSubtle, lineWidth: 1)
                    )
                    .disabled(isUnlocking)
                    .accessibilityIdentifier("pdfPassword.field")
                    .onSubmit(submit)

                if let errorMessage {
                    Label(errorMessage, systemImage: "exclamationmark.circle")
                        .font(.footnote)
                        .foregroundStyle(InkTheme.statusDestructive)
                        .accessibilityIdentifier("pdfPassword.error")
                }

                Spacer(minLength: 0)
            }
            .padding(20)
            .background(InkTheme.surfaceGrouped.ignoresSafeArea())
            .navigationTitle("Protected PDF")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") {
                        password = ""
                        onCancel()
                    }
                    .inkMinimumTapTarget()
                    .accessibilityIdentifier("pdfPassword.cancel")
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button {
                        submit()
                    } label: {
                        if isUnlocking {
                            ProgressView()
                                .inkMinimumTapTarget()
                        } else {
                            Text("Unlock")
                                .font(.headline)
                                .inkMinimumTapTarget()
                        }
                    }
                    .disabled(password.isEmpty || isUnlocking)
                    .accessibilityIdentifier("pdfPassword.unlock")
                }
            }
        }
        .presentationDetents([.medium])
        .interactiveDismissDisabled(isUnlocking)
        .onAppear { isFieldFocused = true }
        .onDisappear { password = "" }
    }

    private func submit() {
        guard !password.isEmpty, !isUnlocking else { return }
        let entered = password
        password = ""
        onSubmit(entered)
    }
}
