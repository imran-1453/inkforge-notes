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
        let vault = FakeVault(state: .notCreated)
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

    func testRecoveryKeySurvivesATripToAnotherApp() async {
        let vault = FakeVault(state: .notCreated)
        let controller = VaultController(vault: vault, biometrics: FakeBiometrics())
        controller.newPassphrase = "Sample1234"
        controller.confirmation = controller.newPassphrase
        await controller.create()
        let key = controller.recoveryDisplay
        XCTAssertNotNil(key)

        await controller.background()
        XCTAssertEqual(controller.recoveryDisplay, key)
        let locked = await vault.status()
        XCTAssertEqual(locked, .locked)
        XCTAssertEqual(controller.status, .locked)

        controller.close()
        XCTAssertNil(controller.recoveryDisplay)
        XCTAssertFalse(controller.mustStayOpen)
    }

    func testLeavingDuringCreationStillShowsTheRecoveryKey() async {
        let vault = FakeVault(state: .notCreated, isSlow: true)
        let controller = VaultController(vault: vault, biometrics: FakeBiometrics())
        controller.newPassphrase = "Sample1234"
        controller.confirmation = controller.newPassphrase
        let creation = Task { await controller.create() }
        while !controller.busy { await Task.yield() }
        XCTAssertTrue(controller.mustStayOpen)
        await controller.background()
        await creation.value
        XCTAssertNotNil(controller.recoveryDisplay)
        XCTAssertNil(controller.issue)
    }

    func testExistingVaultKeepsItsDeviceKey() async {
        let biometrics = CountingBiometrics()
        let controller = VaultController(vault: FakeVault(), biometrics: biometrics)
        controller.newPassphrase = "Sample1234"
        controller.confirmation = controller.newPassphrase
        controller.useBiometrics = true
        await controller.create()
        let count = await biometrics.enrollments
        XCTAssertEqual(count, 0)
        XCTAssertNotNil(controller.issue)
        XCTAssertNil(controller.recoveryDisplay)
    }

    func testVaultScreenshots() async throws {
        for mode in SheetScreenshot.modes {
            let setup = VaultController(vault: FakeVault(state: .notCreated), biometrics: FakeBiometrics())
            try await SheetScreenshot.attach(VaultSetupSheet(controller: setup), name: "Vault setup",
                                             width: 600, mode: mode, to: self)
            let created = VaultController(vault: FakeVault(state: .notCreated), biometrics: FakeBiometrics())
            created.newPassphrase = "Sample1234"
            created.confirmation = created.newPassphrase
            await created.create()
            try await SheetScreenshot.attach(VaultSetupSheet(controller: created), name: "Recovery key",
                                             width: 600, mode: mode, to: self)
            let unlock = VaultController(vault: FakeVault(), biometrics: FakeBiometrics())
            try await SheetScreenshot.attach(VaultUnlockSheet(controller: unlock), name: "Vault unlock",
                                             width: 600, mode: mode, to: self)
        }
    }
}

private actor FakeVault: NoteVault {
    let reject: Bool
    let isSlow: Bool
    private var state: NoteVaultStatus
    private(set) var receivedNFC = false

    init(reject: Bool = false, state: NoteVaultStatus = .locked, isSlow: Bool = false) {
        self.reject = reject
        self.state = state
        self.isSlow = isSlow
    }
    func status() -> NoteVaultStatus { state }
    func create(passphrase: Data, deviceKey: Data?) async -> Data {
        if isSlow { try? await Task.sleep(for: .milliseconds(200)) }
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

private actor CountingBiometrics: VaultBiometricKeys {
    private(set) var enrollments = 0
    func enroll() -> Data {
        enrollments += 1
        return Data(repeating: 7, count: 32)
    }
    func read() throws -> Data { throw VaultIssue.biometricsNotSetUp }
    func cancelPrompt() {}
}
