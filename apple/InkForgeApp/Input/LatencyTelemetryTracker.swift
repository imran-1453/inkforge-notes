import QuartzCore

/// Sample-to-glass latency and frame pacing of the strokes drawn so far.
public struct LatencyMetricsSnapshot: Sendable, Equatable {
    /// Latency samples since the start. The percentiles cover the newest 1024 of them.
    public let sampleCount: UInt64
    public let p50GlassMillis: Double
    public let p90GlassMillis: Double
    public let p99GlassMillis: Double
    public let penDownFrames: UInt64
    /// Frames that came more than 1.35 frame intervals after the previous one of their stroke.
    public let lateFrames: UInt64
    public let longestFrameGapMillis: Double
    public let lateEstimatedForceUpdates: UInt64
}

/// Measures from a touch sample to the estimated time its frame is on screen. It cannot see the
/// glass itself. Recording does not allocate; `snapshot()` does.
@MainActor
public final class LatencyTelemetryTracker {
    static let windowCapacity = 1024
    private static let lateGapFactor = 1.35

    private var latencies = [Double](repeating: 0, count: LatencyTelemetryTracker.windowCapacity)
    private var sampleCount: UInt64 = 0
    private var countedSampleTime: CFTimeInterval = 0
    private var previousPresentationTime: CFTimeInterval?
    private var penDownFrames: UInt64 = 0
    private var lateFrames: UInt64 = 0
    private var longestFrameGapMillis = 0.0
    private var lateEstimatedForceUpdates: UInt64 = 0

    public init() {}

    /// The pause before a stroke is not a gap between frames.
    public func beginStroke() {
        previousPresentationTime = nil
    }

    /// Call once for every frame drawn while the pen is down.
    ///
    /// - Parameters:
    ///   - newestSampleTime: `UITouch.timestamp` of the newest real, never a predicted, sample in
    ///     the frame. A sample counts once, so a pen held still does not look like latency.
    ///   - presentationTime: from the frame driver.
    ///   - frameInterval: from the frame driver.
    public func recordFrame(
        newestSampleTime: CFTimeInterval,
        presentationTime: CFTimeInterval,
        frameInterval: CFTimeInterval
    ) {
        penDownFrames += 1
        if let previousPresentationTime {
            let gap = presentationTime - previousPresentationTime
            longestFrameGapMillis = max(longestFrameGapMillis, gap * 1000)
            if gap > frameInterval * Self.lateGapFactor {
                lateFrames += 1
            }
        }
        previousPresentationTime = presentationTime

        guard newestSampleTime > countedSampleTime, presentationTime >= newestSampleTime else {
            return
        }
        countedSampleTime = newestSampleTime
        let slot = Int(sampleCount % UInt64(Self.windowCapacity))
        latencies[slot] = (presentationTime - newestSampleTime) * 1000
        sampleCount += 1
    }

    /// The real force of a sample arrived after its stroke had ended.
    public func recordLateForceUpdate() {
        lateEstimatedForceUpdates += 1
    }

    public func snapshot() -> LatencyMetricsSnapshot {
        let count = Int(min(sampleCount, UInt64(Self.windowCapacity)))
        let sorted = latencies.prefix(count).sorted()
        // Nearest rank.
        func percentile(_ percent: Int) -> Double {
            sorted.isEmpty ? 0 : sorted[(sorted.count * percent + 99) / 100 - 1]
        }
        return LatencyMetricsSnapshot(
            sampleCount: sampleCount,
            p50GlassMillis: percentile(50),
            p90GlassMillis: percentile(90),
            p99GlassMillis: percentile(99),
            penDownFrames: penDownFrames,
            lateFrames: lateFrames,
            longestFrameGapMillis: longestFrameGapMillis,
            lateEstimatedForceUpdates: lateEstimatedForceUpdates
        )
    }
}
