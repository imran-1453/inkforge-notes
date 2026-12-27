#if DEBUG
import Foundation
import ObjectiveC.runtime
import os
import QuartzCore
import UIKit

/// Record of an off-main-thread layout invalidation ("Crash A1" guard).
public struct MainThreadViolation: Sendable, Equatable {
    public let targetClass: String
    public let selectorName: String
    public let queueLabel: String
    public let timestamp: Date

    public init(targetClass: String, selectorName: String, queueLabel: String, timestamp: Date = Date()) {
        self.targetClass = targetClass; self.selectorName = selectorName
        self.queueLabel = queueLabel; self.timestamp = timestamp
    }
}

/// Debug-only tripwire catching off-main `UIView.setNeedsLayout` and `CALayer.setNeedsLayout` calls.
/// Swizzling is installed at most once, invokes cached original `IMP`s directly on the main thread
/// (zero heap allocations on the fast path, race-safe with `uninstall()`), and bounces off-main
/// calls safely onto the main queue instead of invoking UIKit/Core Animation off-main.
public enum MainThreadTripwire {
    private typealias SetNeedsLayoutIMP = @convention(c) (AnyObject, Selector) -> Void

    private static let logger = Logger(subsystem: "com.inkforge.notes", category: "tripwire")
    private static var setNeedsLayoutSelector: Selector { #selector(CALayer.setNeedsLayout) }
    private static let maxStoredViolations = 64

    private struct State: Sendable {
        var isInstalled = false
        var assertOnViolation = false
        var originalViewIMPBits: UInt = 0
        var originalLayerIMPBits: UInt = 0
        var violationCount: UInt64 = 0
        var violations: [MainThreadViolation] = []
        var onViolation: (@Sendable (MainThreadViolation) -> Void)?
    }

    private static let stateLock = OSAllocatedUnfairLock(initialState: State())

    public static var isInstalled: Bool { stateLock.withLock { $0.isInstalled } }
    public static var violationCount: UInt64 { stateLock.withLock { $0.violationCount } }
    public static var recentViolations: [MainThreadViolation] { stateLock.withLock { $0.violations } }

    /// Installs layout swizzles at most once; repeated calls only update the active handler.
    public static func install(
        assertOnViolation: Bool = false,
        onViolation: (@Sendable (MainThreadViolation) -> Void)? = nil
    ) {
        stateLock.withLock { state in
            state.assertOnViolation = assertOnViolation
            state.onViolation = onViolation
            guard !state.isInstalled else { return }
            if state.originalViewIMPBits == 0,
               let m = class_getInstanceMethod(UIView.self, setNeedsLayoutSelector)
            {
                state.originalViewIMPBits = UInt(bitPattern: method_getImplementation(m))
            }
            if state.originalLayerIMPBits == 0,
               let m = class_getInstanceMethod(CALayer.self, setNeedsLayoutSelector)
            {
                state.originalLayerIMPBits = UInt(bitPattern: method_getImplementation(m))
            }
            exchangeLayoutMethods()
            state.isInstalled = true
        }
    }

    /// Reverses the swizzles cleanly and clears the active handler.
    public static func uninstall() {
        stateLock.withLock { state in
            state.onViolation = nil
            state.assertOnViolation = false
            guard state.isInstalled else { return }
            exchangeLayoutMethods()
            state.isInstalled = false
        }
    }

    public static func resetViolations() {
        stateLock.withLock { state in
            state.violationCount = 0
            state.violations.removeAll(keepingCapacity: false)
        }
    }

    public static func currentQueueLabel() -> String {
        let label = String(cString: __dispatch_queue_get_label(nil))
        return label.isEmpty ? "unknown" : label
    }

    private static func exchangeLayoutMethods() {
        exchange(cls: UIView.self, original: setNeedsLayoutSelector, swizzled: #selector(UIView.ink_tripwire_setNeedsLayout))
        exchange(cls: CALayer.self, original: setNeedsLayoutSelector, swizzled: #selector(CALayer.ink_tripwire_setNeedsLayout))
    }

    private static func exchange(cls: AnyClass, original: Selector, swizzled: Selector) {
        guard let originalMethod = class_getInstanceMethod(cls, original),
              let swizzledMethod = class_getInstanceMethod(cls, swizzled)
        else { return }
        method_exchangeImplementations(originalMethod, swizzledMethod)
    }

    fileprivate static func invokeOriginalViewLayout(_ view: AnyObject) {
        let bits = stateLock.withLock { $0.originalViewIMPBits }
        guard let imp = OpaquePointer(bitPattern: bits) else { return }
        unsafeBitCast(imp, to: SetNeedsLayoutIMP.self)(view, setNeedsLayoutSelector)
    }

    fileprivate static func invokeOriginalLayerLayout(_ layer: AnyObject) {
        let bits = stateLock.withLock { $0.originalLayerIMPBits }
        guard let imp = OpaquePointer(bitPattern: bits) else { return }
        unsafeBitCast(imp, to: SetNeedsLayoutIMP.self)(layer, setNeedsLayoutSelector)
    }

    fileprivate static func recordOffMainViolation(targetClass: String, selectorName: String) {
        let violation = MainThreadViolation(
            targetClass: targetClass, selectorName: selectorName, queueLabel: currentQueueLabel()
        )
        let (handler, shouldAssert) = stateLock.withLock { state -> ((@Sendable (MainThreadViolation) -> Void)?, Bool) in
            state.violationCount &+= 1
            if state.violations.count >= maxStoredViolations { state.violations.removeFirst() }
            state.violations.append(violation)
            return (state.onViolation, state.assertOnViolation)
        }

        logger.fault(
            "MainThreadTripwire: \(violation.targetClass, privacy: .public).\(violation.selectorName, privacy: .public) off main on '\(violation.queueLabel, privacy: .public)'"
        )
        handler?(violation)
        if shouldAssert {
            assertionFailure("MainThreadTripwire: \(violation.targetClass).\(violation.selectorName) on '\(violation.queueLabel)'")
        }
    }

    fileprivate static func bounceViewLayoutToMain(_ view: UIView) {
        let weakRef = WeakAnyObject(view)
        DispatchQueue.main.async {
            if let target = weakRef.object {
                invokeOriginalViewLayout(target)
            }
        }
    }

    fileprivate static func bounceLayerLayoutToMain(_ layer: CALayer) {
        let weakRef = WeakAnyObject(layer)
        DispatchQueue.main.async {
            if let target = weakRef.object {
                invokeOriginalLayerLayout(target)
            }
        }
    }
}

/// Concurrency safety (`@unchecked Sendable`): carries only a weak object reference so a
/// caught off-main layout call can be safely bounced to the main queue without retaining it.
private final class WeakAnyObject: @unchecked Sendable {
    weak var object: AnyObject?
    init(_ object: AnyObject) { self.object = object }
}

fileprivate extension UIView {
    @objc nonisolated func ink_tripwire_setNeedsLayout() {
        if Thread.isMainThread {
            MainThreadTripwire.invokeOriginalViewLayout(self)
            return
        }
        MainThreadTripwire.recordOffMainViolation(
            targetClass: String(describing: type(of: self)), selectorName: "setNeedsLayout"
        )
        MainThreadTripwire.bounceViewLayoutToMain(self)
    }
}

fileprivate extension CALayer {
    @objc func ink_tripwire_setNeedsLayout() {
        if Thread.isMainThread {
            MainThreadTripwire.invokeOriginalLayerLayout(self)
            return
        }
        MainThreadTripwire.recordOffMainViolation(
            targetClass: String(describing: type(of: self)), selectorName: "setNeedsLayout"
        )
        MainThreadTripwire.bounceLayerLayoutToMain(self)
    }
}
#endif
