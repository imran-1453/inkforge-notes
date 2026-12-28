import XCTest
import SwiftUI
@testable import InkForgeApp

@MainActor
final class VaultScreenTests: XCTestCase {
    func testWrongPassphraseLeavesVaultLockedAndClearsField() async {
        let controller = VaultController(vault: FakeVault(reject: true), biometrics: FakeBiometrics())
        controller.passphrase = "Caf\u{0065}\u{0301}1234"
        let unlocked = await controller.unlock(.passphrase)
        XCTAssertFalse(unlocked)
        XCTAssertEqual(controller.status, .locked)
        XCTAssertEqual(controller.issue, .wrongPassphrase)
        XCTAssertTrue(controller.passphrase.isEmpty)
    }

    func testChangedBiometricsFallsBackToNormalizedPassphrase() async {
        let vault = FakeVault()
        let controller = VaultController(vault: vault, biometrics: FakeBiometrics())
        let biometricUnlock = await controller.unlock(.biometrics)
        XCTAssertFalse(biometricUnlock)
        XCTAssertEqual(controller.issue, .biometricsChanged)
        controller.passphrase = "Cafe\u{0301}1234"
        let passphraseUnlock = await controller.unlock(.passphrase)
        let normalized = await vault.receivedNFC
        XCTAssertTrue(passphraseUnlock)
        XCTAssertTrue(normalized)
        XCTAssertEqual(controller.status, .unlocked)
    }

    func testCloseAndBackgroundClearSecrets() async {
        let vault = FakeVault()
        let controller = VaultController(vault: vault, biometrics: FakeBiometrics())
        controller.newPassphrase = "Sample1234"
        controller.confirmation = controller.newPassphrase
        await controller.create()
        XCTAssertNotNil(controller.recoveryDisplay)
        controller.passphrase = "OldSecret1"
        controller.recoveryInput = "1234"
        controller.close()
        XCTAssertNil(controller.recoveryDisplay)
        XCTAssertTrue(controller.passphrase.isEmpty && controller.recoveryInput.isEmpty)
        controller.newPassphrase = "NewSecret1"
        controller.confirmation = controller.newPassphrase
        await controller.background()
        XCTAssertTrue(controller.newPassphrase.isEmpty && controller.confirmation.isEmpty)
        XCTAssertEqual(controller.status, .locked)
    }

    func testVaultScreenshots() async throws {
        for mode in SheetScreenshot.modes {
            let setup = VaultController(vault: FakeVault(), biometrics: FakeBiometrics())
            try await SheetScreenshot.attach(VaultSetupSheet(controller: setup), name: "Vault setup",
                                             width: 600, mode: mode, to: self)
            setup.newPassphrase = "Sample1234"
            setup.confirmation = setup.newPassphrase
            await setup.create()
            try await SheetScreenshot.attach(VaultSetupSheet(controller: setup), name: "Recovery key",
                                             width: 600, mode: mode, to: self)
            let unlock = VaultController(vault: FakeVault(), biometrics: FakeBiometrics())
            try await SheetScreenshot.attach(VaultUnlockSheet(controller: unlock), name: "Vault unlock",
                                             width: 600, mode: mode, to: self)
        }
    }
}

private actor FakeVault: NoteVault {
    let reject: Bool
    private var state: NoteVaultStatus = .locked
    private(set) var receivedNFC = false

    init(reject: Bool = false) { self.reject = reject }
    func status() -> NoteVaultStatus { state }
    func create(passphrase: Data, deviceKey: Data?) -> Data {
        state = .unlocked
        return Data(repeating: 0xAF, count: 24)
    }
    func unlock(method: VaultUnlockMethod, secret: Data) throws {
        receivedNFC = secret == Data("Café1234".utf8)
        if reject { throw VaultIssue.wrongPassphrase }
        state = .unlocked
    }
    func changePassphrase(method: VaultUnlockMethod, secret: Data, newPassphrase: Data) {}
    func lock() { state = .locked }
}

private struct FakeBiometrics: VaultBiometricKeys {
    func enroll() async throws -> Data { throw VaultIssue.biometricsUnavailable }
    func read() async throws -> Data { throw VaultIssue.biometricsChanged }
    func cancelPrompt() async {}
}
