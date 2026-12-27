import UIKit
import XCTest

/// Diagnosis only, never merged: which UIUpdateLink setting crashes the simulator?
@available(iOS 18.0, *)
@MainActor
final class UpdateLinkProbeTests: XCTestCase {
    private var calls = 0

    /// Runs first: xcodebuild restarts the app after a crash only once a test has finished.
    func test0Nothing() {}

    func test1ActionOnly() async throws { try await probe { _ in } }
    func test2Continuous() async throws { try await probe { $0.requiresContinuousUpdates = true } }
    func test3DisabledThenContinuous() async throws { try await probe {
        $0.isEnabled = false
        $0.requiresContinuousUpdates = true
    } }
    func test4EnabledThenContinuous() async throws { try await probe {
        $0.isEnabled = true
        $0.requiresContinuousUpdates = true
    } }
    func test5ContinuousWithoutWindow() async throws {
        try await probe(inWindow: false) { $0.requiresContinuousUpdates = true }
    }
    func test6LowLatency() async throws { try await probe { $0.wantsLowLatencyEventDispatch = true } }
    func test7Immediate() async throws { try await probe { $0.wantsImmediatePresentation = true } }
    func test8FrameRate() async throws { try await probe {
        $0.preferredFrameRateRange = CAFrameRateRange(minimum: 80, maximum: 120, preferred: 120)
    } }
    func test9LowLatencyPhase() async throws { try await probe { link in
        link.addAction(to: .afterLowLatencyEventDispatch) { [weak self] _, _ in self?.calls += 1 }
    } }

    func testADisplayLink() async throws {
        let link = CADisplayLink(target: self, selector: #selector(fire))
        link.add(to: .main, forMode: .common)
        try await Task.sleep(for: .milliseconds(500))
        link.invalidate()
        print("PROBE display link calls \(calls)")
        XCTAssertGreaterThan(calls, 5)
    }

    @objc private func fire() { calls += 1 }

    private func probe(inWindow: Bool = true, _ configure: (UIUpdateLink) -> Void) async throws {
        let scene = try XCTUnwrap(
            UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        )
        let window = UIWindow(windowScene: scene)
        window.rootViewController = UIViewController()
        window.isHidden = false
        defer { window.isHidden = true }
        let view = UIView(frame: CGRect(x: 0, y: 0, width: 50, height: 50))
        if inWindow { window.addSubview(view) }
        let link = UIUpdateLink(view: view)
        print("PROBE \(name) default continuous=\(link.requiresContinuousUpdates) enabled=\(link.isEnabled)")
        configure(link)
        print("PROBE \(name) configured")
        link.addAction { [weak self] _, _ in self?.calls += 1 }
        link.isEnabled = true
        window.addSubview(view)
        try await Task.sleep(for: .milliseconds(500))
        link.isEnabled = false
        print("PROBE \(name) calls \(calls)")
    }
}
