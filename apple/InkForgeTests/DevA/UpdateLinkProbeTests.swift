import UIKit
import XCTest

/// Diagnosis only, never merged: which UIUpdateLink setting crashes the simulator?
@available(iOS 18.0, *)
@MainActor
final class UpdateLinkProbeTests: XCTestCase {
    private final class Target: NSObject {
        var count = 0
        @MainActor @objc func fire(_ link: UIUpdateLink, info: UIUpdateInfo) { count += 1 }
    }

    func testAClosureOnly() async throws { try await probe { link, _, count in
        link.addAction { _, _ in count() }
    } }

    func testBSelectorAfterEventDispatch() async throws { try await probe { link, target, _ in
        link.addAction(to: .afterEventDispatch, target: target, selector: #selector(Target.fire(_:info:)))
    } }

    func testCSelectorAfterLowLatency() async throws { try await probe { link, target, _ in
        link.addAction(to: .afterLowLatencyEventDispatch, target: target, selector: #selector(Target.fire(_:info:)))
    } }

    func testDClosureWantsLowLatency() async throws { try await probe { link, _, count in
        link.wantsLowLatencyEventDispatch = true
        link.addAction { _, _ in count() }
    } }

    func testEClosureWantsImmediate() async throws { try await probe { link, _, count in
        link.wantsImmediatePresentation = true
        link.addAction { _, _ in count() }
    } }

    func testFClosureFrameRate() async throws { try await probe { link, _, count in
        link.preferredFrameRateRange = CAFrameRateRange(minimum: 80, maximum: 120, preferred: 120)
        link.addAction { _, _ in count() }
    } }

    private func probe(
        _ configure: (UIUpdateLink, Target, @escaping () -> Void) -> Void
    ) async throws {
        let scene = try XCTUnwrap(
            UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        )
        let window = UIWindow(windowScene: scene)
        window.rootViewController = UIViewController()
        window.isHidden = false
        defer { window.isHidden = true }
        let view = UIView(frame: CGRect(x: 0, y: 0, width: 50, height: 50))
        window.addSubview(view)
        let link = UIUpdateLink(view: view)
        link.requiresContinuousUpdates = true
        let target = Target()
        nonisolated(unsafe) var calls = 0
        configure(link, target) { calls += 1 }
        link.isEnabled = true
        try await Task.sleep(for: .milliseconds(500))
        link.isEnabled = false
        XCTAssertGreaterThan(calls + target.count, 0)
    }
}
