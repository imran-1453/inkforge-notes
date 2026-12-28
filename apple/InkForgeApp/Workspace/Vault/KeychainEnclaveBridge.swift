import Foundation
import LocalAuthentication
import Security

public protocol VaultBiometricKeys: Sendable {
    /// A fresh key for a new vault. It replaces any older one, so never call it for an existing vault.
    func enroll() async throws -> Data
    func read() async throws -> Data
    func cancelPrompt() async
}

/// One account per workspace. Only the random device key enters the biometric item.
public actor KeychainEnclaveBridge: VaultBiometricKeys {
    private let account: String
    private var prompt: LAContext?

    public init(workspaceID: String) { account = workspaceID }

    public func enroll() async throws -> Data {
        _ = try context()
        guard let control = SecAccessControlCreateWithFlags(
            nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, .biometryCurrentSet, nil
        ) else { throw VaultIssue.biometricsUnavailable }

        var bytes = Data(count: 32)
        let result = bytes.withUnsafeMutableBytes { buffer -> OSStatus in
            guard let address = buffer.baseAddress else { return errSecParam }
            return SecRandomCopyBytes(kSecRandomDefault, buffer.count, address)
        }
        guard result == errSecSuccess else {
            bytes.erase()
            throw VaultIssue.biometricsUnavailable
        }
        // The keychain outlives the app. A key of an earlier vault opens nothing any more, and
        // after a change of the face or fingerprints it could be neither read nor replaced.
        SecItemDelete(query() as CFDictionary)
        SecItemDelete(query(marker: true) as CFDictionary)
        var item = query()
        item[kSecAttrAccessControl as String] = control
        item[kSecValueData as String] = bytes
        let status = SecItemAdd(item as CFDictionary, nil)
        item.removeAll()
        if status != errSecSuccess {
            bytes.erase()
            throw VaultIssue.biometricsUnavailable
        }
        // This marker contains no secret. It survives invalidation of the biometric item.
        var marker = query(marker: true)
        marker[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        marker[kSecValueData as String] = Data([1])
        let marked = SecItemAdd(marker as CFDictionary, nil)
        guard marked == errSecSuccess else {
            SecItemDelete(query() as CFDictionary)
            bytes.erase()
            throw VaultIssue.biometricsUnavailable
        }
        return bytes
    }

    public func read() async throws -> Data {
        let context = try context()
        guard SecItemCopyMatching(query(marker: true) as CFDictionary, nil) == errSecSuccess else {
            throw VaultIssue.biometricsNotSetUp
        }
        prompt = context
        defer {
            context.invalidate()
            if prompt === context { prompt = nil }
        }
        do {
            let passed: Bool = try await withCheckedThrowingContinuation { continuation in
                context.evaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, localizedReason: "Unlock your notes vault.") {
                    passed, error in
                    if let error { continuation.resume(throwing: error) }
                    else { continuation.resume(returning: passed) }
                }
            }
            guard passed, prompt === context else { throw VaultIssue.biometricCancelled }
        } catch let error as LAError {
            switch error.code {
            case .userCancel, .appCancel, .systemCancel, .userFallback, .invalidContext:
                throw VaultIssue.biometricCancelled
            case .biometryNotEnrolled: throw VaultIssue.biometricsChanged
            default: throw VaultIssue.biometricsUnavailable
            }
        }
        context.interactionNotAllowed = true
        var item = query()
        item[kSecUseAuthenticationContext as String] = context
        item[kSecReturnData as String] = true
        var value: CFTypeRef?
        switch SecItemCopyMatching(item as CFDictionary, &value) {
        case errSecSuccess:
            guard let bytes = value as? Data, bytes.count == 32 else { throw VaultIssue.biometricsUnavailable }
            return bytes
        case errSecItemNotFound, errSecAuthFailed: throw VaultIssue.biometricsChanged
        case errSecUserCanceled: throw VaultIssue.biometricCancelled
        default: throw VaultIssue.biometricsUnavailable
        }
    }

    public func cancelPrompt() {
        prompt?.invalidate()
        prompt = nil
    }

    private func context() throws -> LAContext {
        let context = LAContext()
        var error: NSError?
        let allowed = context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &error)
        if context.biometryType == .faceID,
           Bundle.main.object(forInfoDictionaryKey: "NSFaceIDUsageDescription") == nil {
            throw VaultIssue.biometricsUnavailable
        }
        guard allowed else {
            if error?.code == LAError.Code.biometryNotEnrolled.rawValue,
               SecItemCopyMatching(query(marker: true) as CFDictionary, nil) == errSecSuccess {
                throw VaultIssue.biometricsChanged
            }
            throw VaultIssue.biometricsUnavailable
        }
        return context
    }

    private func query(marker: Bool = false) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: marker ? "com.inkforge.vault.enrolled" : "com.inkforge.vault.device-key",
            kSecAttrAccount as String: account
        ]
    }
}

extension Data {
    mutating func erase() {
        resetBytes(in: startIndex..<endIndex)
        removeAll(keepingCapacity: false)
    }
}
