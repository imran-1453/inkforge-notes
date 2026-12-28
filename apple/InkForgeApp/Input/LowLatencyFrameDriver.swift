import QuartzCore
import UIKit

/// Receives the frames of a `LowLatencyFrameDriver`.
@MainActor
public protocol FrameDriverDelegate: AnyObject {
    /// All times are in seconds on the clock of `CACurrentMediaTime()`.
    ///
    /// - Parameters:
    ///   - modelTime: reference time of this frame.
    ///   - targetPresentationTime: estimate of when the frame is on screen.
    ///   - frameInterval: current time between two frames of the display.
    func frameDriverDidTick(
        modelTime: CFTimeInterval,
        targetPresentationTime: CFTimeInterval,
        frameInterval: CFTimeInterval
    )
}

/// Calls its delegate once per display frame while drawing is active, and not at all otherwise.
///
/// Uses `CADisplayLink`. The `UIUpdateLink` path of iOS 18, which also asks for low-latency pencil
/// events and immediate presentation, is off: see `usesUpdateLink`. Neither keeps the driver or the
/// host view alive.
/// There are no frames while the host view has no window or the app is in the background.
@MainActor
public final class LowLatencyFrameDriver {
    /// UIKit traps in `UIUpdateLink.requiresContinuousUpdates` in the iOS 18.5 simulator, and the app
    /// closed on an iPad with iPadOS 18.7 when a note was opened, where this path ran.
    /// Turn it on only after it has run on a real iPad.
    private static let usesUpdateLink = false
    private static let frameRates = CAFrameRateRange(minimum: 80, maximum: 120, preferred: 120)

    public weak var delegate: (any FrameDriverDelegate)?
    public private(set) var isActive = false

    private weak var hostView: UIView?
    private let proxy = LinkProxy()
    private var isRunning = false
    /// A `UIUpdateLink`. A stored property cannot name a type that iOS 17 does not have.
    private var updateLink: AnyObject?
    private var displayLink: CADisplayLink?
    private var intervals = FrameIntervalEstimator()
    private var lastModelTime: CFTimeInterval = 0

    public init(hostView: UIView) {
        self.hostView = hostView
        proxy.driver = self
        if Self.usesUpdateLink, #available(iOS 18.0, *) {
            updateLink = makeUpdateLink(for: hostView)
        }
    }

    /// `false` stops after one more frame, so that the last input still reaches the screen.
    public func setDrawingActive(_ active: Bool) {
        isActive = active
        if active, !isRunning {
            start()
        }
    }

    // MARK: - Links

    @available(iOS 18.0, *)
    private func makeUpdateLink(for view: UIView) -> UIUpdateLink {
        let link = UIUpdateLink(view: view)
        link.isEnabled = false
        // Without this the link only watches updates that something else causes.
        link.requiresContinuousUpdates = true
        link.wantsLowLatencyEventDispatch = true
        link.wantsImmediatePresentation = true
        link.preferredFrameRateRange = Self.frameRates
        link.addAction(
            to: .afterEventDispatch, target: proxy,
            selector: #selector(LinkProxy.afterEventDispatch(_:info:))
        )
        link.addAction(
            to: .afterLowLatencyEventDispatch, target: proxy,
            selector: #selector(LinkProxy.afterLowLatencyEventDispatch(_:info:))
        )
        return link
    }

    private func start() {
        guard hostView != nil else { return }
        isRunning = true
        intervals = FrameIntervalEstimator()
        if #available(iOS 18.0, *), let link = updateLink as? UIUpdateLink {
            link.isEnabled = true
        } else {
            let link = CADisplayLink(
                target: proxy, selector: #selector(LinkProxy.displayLinkDidFire(_:))
            )
            link.preferredFrameRateRange = Self.frameRates
            link.add(to: .main, forMode: .common)
            displayLink = link
        }
    }

    private func stop() {
        isRunning = false
        if #available(iOS 18.0, *) {
            (updateLink as? UIUpdateLink)?.isEnabled = false
        }
        displayLink?.invalidate()
        displayLink = nil
    }

    // MARK: - Frames

    @available(iOS 18.0, *)
    fileprivate func updateLinkDidFire(_ info: UIUpdateInfo) {
        let modelTime = info.modelTime
        // Both phases can run in one update. Only the first one may draw.
        guard isRunning, modelTime != lastModelTime else { return }
        lastModelTime = modelTime
        // The update info has no frame interval. The display cannot be faster than this.
        let fastest = hostView?.window?.screen.maximumFramesPerSecond ?? 60
        let shortest = 1 / CFTimeInterval(max(fastest, 1))
        let measured = intervals.record(modelTime) ?? shortest
        deliver(
            modelTime: modelTime,
            presentationTime: info.estimatedPresentationTime,
            frameInterval: max(measured, shortest)
        )
    }

    fileprivate func deliver(
        modelTime: CFTimeInterval,
        presentationTime: CFTimeInterval,
        frameInterval: CFTimeInterval
    ) {
        guard isRunning else { return }
        let isOnScreen = hostView?.window != nil
        // Before the call, so that the delegate can start again from within it.
        if !isActive || hostView == nil {
            stop()
        }
        guard isOnScreen else { return }
        delegate?.frameDriverDidTick(
            modelTime: modelTime,
            targetPresentationTime: presentationTime,
            frameInterval: frameInterval
        )
    }
}

/// Links retain their target. This one has only a weak way back to the driver.
@MainActor
private final class LinkProxy: NSObject {
    weak var driver: LowLatencyFrameDriver?

    @objc func displayLinkDidFire(_ link: CADisplayLink) {
        guard let driver else {
            link.invalidate()
            return
        }
        driver.deliver(
            modelTime: link.timestamp,
            presentationTime: link.targetTimestamp,
            frameInterval: link.targetTimestamp - link.timestamp
        )
    }

    @available(iOS 18.0, *)
    @objc func afterEventDispatch(_ link: UIUpdateLink, info: UIUpdateInfo) {
        // With low-latency dispatch the newest pencil samples arrive later in this update.
        guard !info.isLowLatencyEventDispatchConfirmed else { return }
        forward(link, info)
    }

    @available(iOS 18.0, *)
    @objc func afterLowLatencyEventDispatch(_ link: UIUpdateLink, info: UIUpdateInfo) {
        forward(link, info)
    }

    @available(iOS 18.0, *)
    private func forward(_ link: UIUpdateLink, _ info: UIUpdateInfo) {
        guard let driver else {
            link.isEnabled = false
            return
        }
        driver.updateLinkDidFire(info)
    }
}

/// The shortest of the last four gaps between frames, so that a missed frame does not pass for a
/// slower display.
struct FrameIntervalEstimator {
    /// A longer gap is a pause.
    private static let longestGap: CFTimeInterval = 0.1

    private var previousTime: CFTimeInterval?
    private var gaps = SIMD4<Double>(repeating: .infinity)
    private var next = 0

    /// - Returns: `nil` until there has been a gap.
    mutating func record(_ time: CFTimeInterval) -> CFTimeInterval? {
        if let previousTime, time > previousTime, time - previousTime < Self.longestGap {
            gaps[next] = time - previousTime
            next = (next + 1) % gaps.scalarCount
        }
        previousTime = time
        let shortest = gaps.min()
        return shortest.isFinite ? shortest : nil
    }
}
