import Foundation
import Observation
import InkColdBridge

public enum NoteVaultStatus: Sendable, Equatable { case notCreated, locked, unlocked }
public enum VaultUnlockMethod: String, CaseIterable, Sendable {
    case passphrase = "Passphrase", recovery = "Recovery Key", biometrics = "Face ID or Touch ID"
}

public protocol NoteVault: Sendable {
    func status() async throws -> NoteVaultStatus
    func create(passphrase: Data, deviceKey: Data?) async throws -> Data
    func unlock(method: VaultUnlockMethod, secret: Data) async throws
    func changePassphrase(method: VaultUnlockMethod, secret: Data, newPassphrase: Data) async throws
    func lock() async throws
}

public enum VaultIssue: Error, Equatable {
    case wrongPassphrase, wrongRecoveryKey, weakPassphrase, mismatch, invalidRecoveryKey, damaged
    case biometricsChanged, biometricsUnavailable, biometricsNotSetUp, biometricCancelled, unavailable

    var message: String {
        switch self {
        case .wrongPassphrase: "That passphrase is incorrect."
        case .wrongRecoveryKey: "That recovery key is incorrect."
        case .weakPassphrase: "Use at least 8 characters and two kinds of characters, such as letters and numbers."
        case .mismatch: "The passphrases do not match."
        case .invalidRecoveryKey: "Enter all 48 characters of your recovery key."
        case .damaged: "The vault is damaged and could not be opened."
        case .biometricsChanged: "Face ID or Touch ID has changed. Use your passphrase."
        case .biometricsUnavailable: "Face ID or Touch ID is unavailable. Use your passphrase."
        case .biometricsNotSetUp: "Face ID or Touch ID is not set up for this vault. Use your passphrase."
        case .biometricCancelled: "Face ID or Touch ID was cancelled."
        case .unavailable: "The vault could not complete the request. Try again."
        }
    }
}

/// Keep one controller per workspace and forward app background events to it.
@MainActor @Observable
public final class VaultController {
    public private(set) var status: NoteVaultStatus = .locked
    public private(set) var issue: VaultIssue?
    public private(set) var busy = false
    var passphrase = ""
    var newPassphrase = ""
    var confirmation = ""
    var recoveryInput = ""
    var useBiometrics = false
    var method: VaultUnlockMethod = .passphrase
    private var recovery = Data()
    /// From the start of the creation until the recovery key is on screen.
    private var isCreating = false
    private var revision = 0
    private let vault: any NoteVault
    private let biometrics: any VaultBiometricKeys

    public init(vault: any NoteVault, biometrics: any VaultBiometricKeys) {
        self.vault = vault
        self.biometrics = biometrics
    }

    var recoveryDisplay: String? {
        guard !recovery.isEmpty else { return nil }
        return recovery.enumerated().map { offset, byte in
            (offset > 0 && offset.isMultiple(of: 2) ? "  " : "") + String(format: "%02X", Int(byte))
        }.joined()
    }

    public func refresh() async {
        _ = await run { ticket in
            let state = try await vault.status()
            if revision == ticket { status = state }
        }
    }

    /// The recovery key exists only once. While it is made or shown, a trip to another app must not
    /// close the screen: people keep such keys in a password manager.
    var mustStayOpen: Bool { isCreating || !recovery.isEmpty }

    /// Asks for the state without touching what the user is typing. The vault can lock itself.
    public func syncStatus() async {
        guard !busy, let state = try? await vault.status(), !busy, state != status else { return }
        status = state
    }

    func create() async {
        guard !busy else { return }
        isCreating = true
        defer { isCreating = false }
        _ = await run { ticket in
            var password = try takeNewPassphrase()
            defer { password.erase() }
            // A new device key would replace the one of an existing vault.
            guard try await vault.status() == .notCreated else { throw VaultIssue.unavailable }
            var deviceKey = Data()
            defer { deviceKey.erase() }
            if useBiometrics {
                do { deviceKey = try await biometrics.enroll() }
                catch { useBiometrics = false; throw error }
            }
            try check(ticket)
            var key = try await vault.create(passphrase: password, deviceKey: deviceKey.isEmpty ? nil : deviceKey)
            defer { key.erase() }
            guard key.count == 24 else { throw VaultIssue.damaged }
            swap(&key, &recovery)
            // The app may have gone to the background, which locks the vault.
            status = try await vault.status()
        }
    }

    func unlock(_ method: VaultUnlockMethod) async -> Bool {
        await run { ticket in
            var secret = try await takeSecret(method)
            defer { secret.erase() }
            try check(ticket)
            try await vault.unlock(method: method, secret: secret)
            try await acceptUnlock(ticket)
        }
    }

    func changePassphrase() async -> Bool {
        await run { ticket in
            var password = try takeNewPassphrase()
            defer { password.erase() }
            let selected = method
            var secret = try await takeSecret(selected)
            defer { secret.erase() }
            try check(ticket)
            try await vault.changePassphrase(method: selected, secret: secret, newPassphrase: password)
        }
    }

    public func lock() async {
        close()
        do {
            try await vault.lock()
        } catch {
            issue = error as? VaultIssue ?? .unavailable
        }
        status = (try? await vault.status()) ?? .locked
    }

    /// Locks the vault and forgets all secrets, except a recovery key that nobody has written down.
    public func background() async {
        guard mustStayOpen else {
            await lock()
            return
        }
        eraseInputs()
        try? await vault.lock()
        status = (try? await vault.status()) ?? .locked
    }

    public func close() {
        revision += 1
        eraseInputs()
        recovery.erase()
        useBiometrics = false
        method = .passphrase
        issue = nil
        Task { await biometrics.cancelPrompt() }
    }

    func select(_ method: VaultUnlockMethod) {
        eraseInputs()
        issue = nil
        self.method = method
    }

    private func acceptUnlock(_ ticket: Int) async throws {
        guard revision == ticket, !Task.isCancelled else {
            try await vault.lock()
            throw CancellationError()
        }
        status = .unlocked
    }

    private func check(_ ticket: Int) throws {
        guard revision == ticket, !Task.isCancelled else { throw CancellationError() }
    }

    private func run(_ action: (Int) async throws -> Void) async -> Bool {
        guard !busy else { return false }
        let ticket = revision
        busy = true
        issue = nil
        defer { busy = false; eraseInputs() }
        do {
            try await action(ticket)
            try check(ticket)
            return true
        } catch {
            guard ticket == revision, !(error is CancellationError) else { return false }
            issue = error as? VaultIssue ?? .unavailable
            if method == .biometrics { method = .passphrase }
            return false
        }
    }

    private func eraseInputs() {
        passphrase = ""
        recoveryInput = ""
        newPassphrase = ""
        confirmation = ""
    }

    private func takeNewPassphrase() throws -> Data {
        defer { newPassphrase = ""; confirmation = "" }
        guard newPassphrase == confirmation else { throw VaultIssue.mismatch }
        let normalized = newPassphrase.precomposedStringWithCanonicalMapping
        var classes: UInt8 = 0
        for scalar in normalized.unicodeScalars {
            let props = scalar.properties
            let category = props.generalCategory
            let numeric = category == .decimalNumber || category == .letterNumber || category == .otherNumber
            if props.isLowercase { classes |= 1 }
            if props.isUppercase { classes |= 2 }
            if numeric { classes |= 4 }
            if !props.isAlphabetic && !numeric && !props.isWhitespace && category != .control { classes |= 8 }
        }
        guard normalized.unicodeScalars.count >= 8, classes.nonzeroBitCount >= 2 else {
            throw VaultIssue.weakPassphrase
        }
        return Data(normalized.utf8)
    }

    private func takeSecret(_ method: VaultUnlockMethod) async throws -> Data {
        defer { passphrase = ""; recoveryInput = "" }
        switch method {
        case .passphrase:
            return Data(passphrase.precomposedStringWithCanonicalMapping.utf8)
        case .biometrics:
            return try await biometrics.read()
        case .recovery:
            var key = Data()
            var high: UInt8?
            for byte in recoveryInput.utf8 {
                let digit: UInt8
                switch byte {
                case 48...57: digit = byte - 48
                case 65...70: digit = byte - 55
                case 97...102: digit = byte - 87
                case 9...13, 32, 45: continue
                default: key.erase(); throw VaultIssue.invalidRecoveryKey
                }
                if let first = high { key.append(first * 16 + digit); high = nil }
                else { high = digit }
            }
            guard key.count == 24, high == nil else {
                key.erase()
                throw VaultIssue.invalidRecoveryKey
            }
            return key
        }
    }
}

/// The Rust session is opened lazily on a dedicated executor and shares workspace vault state.
public actor RustNoteVault: NoteVault {
    private let queue = DispatchSerialQueue(label: "com.inkforge.notes.vault", qos: .userInitiated)
    private let folder: URL
    private var session: DocumentSession?

    nonisolated public var unownedExecutor: UnownedSerialExecutor { queue.asUnownedSerialExecutor() }
    public init(workspaceFolder: URL) { folder = workspaceFolder }

    public func status() throws -> NoteVaultStatus {
        try call {
            switch try $0.vaultStatus() {
            case .notCreated: .notCreated
            case .locked: .locked
            case .unlocked: .unlocked
            }
        }
    }

    public func create(passphrase: Data, deviceKey: Data?) throws -> Data {
        let recovery = try call { try $0.createVault(passphraseUtf8: passphrase, deviceKey: deviceKey) }
        // Only this device can use the envelope, so it does not belong in a backup.
        var envelope = folder.appending(path: ".device-envelope")
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? envelope.setResourceValues(values)
        return recovery
    }

    public func unlock(method: VaultUnlockMethod, secret: Data) throws {
        try call(method) { try $0.unlockVault(credential: credential(method, secret)) }
    }

    public func changePassphrase(method: VaultUnlockMethod, secret: Data, newPassphrase: Data) throws {
        try call(method) {
            try $0.changeVaultPassphrase(credential: credential(method, secret), newPassphraseUtf8: newPassphrase)
        }
    }

    public func lock() throws { try call { try $0.lockVault() } }

    private func call<T>(_ method: VaultUnlockMethod? = nil, _ action: (DocumentSession) throws -> T) throws -> T {
        do {
            let documents = try session ?? DocumentSession.open(workspaceDir: folder.path(percentEncoded: false))
            session = documents
            return try action(documents)
        } catch ColdCoreError.CorruptPackage { throw VaultIssue.damaged }
        catch ColdCoreError.CryptoAuthFailed {
            switch method {
            case .passphrase: throw VaultIssue.wrongPassphrase
            case .recovery: throw VaultIssue.wrongRecoveryKey
            case .biometrics: throw VaultIssue.biometricsUnavailable
            case nil: throw VaultIssue.unavailable
            }
        } catch { throw VaultIssue.unavailable }
    }

    private func credential(_ method: VaultUnlockMethod, _ bytes: Data) -> VaultCredential {
        switch method {
        case .passphrase: .passphrase(utf8: bytes)
        case .recovery: .recovery(key: bytes)
        case .biometrics: .biometric(deviceKey: bytes)
        }
    }
}
