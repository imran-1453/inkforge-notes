import Foundation
import os
import SwiftUI

/// Pre-allocated fixed-capacity ring sampler: zero heap allocations per frame on `recordFrame`.
private final class TelemetryFrameSampler: Sendable {
    private static let capacity = 64

    private struct Ring {
        var values: [Double]
        var count = 0, writeIndex = 0
        var sum = 0.0

        init(capacity: Int) { self.values = [Double](repeating: 0, count: capacity) }

        @inline(__always)
        mutating func append(_ value: Double) {
            guard value.isFinite, value >= 0 else { return }
            if count == values.count { sum -= values[writeIndex] } else { count += 1 }
            values[writeIndex] = value
            sum += value
            writeIndex = (writeIndex + 1) & (values.count - 1)
        }

        mutating func reset() { count = 0; writeIndex = 0; sum = 0 }
        var average: Double { count > 0 ? sum / Double(count) : 0 }

        func p99(scratch: inout [Double]) -> Double {
            let n = count
            guard n > 0 else { return 0 }
            if n == 1 { return values[0] }
            for i in 0..<n { scratch[i] = values[i] }
            for i in 1..<n {
                let key = scratch[i]; var j = i - 1
                while j >= 0 && scratch[j] > key { scratch[j + 1] = scratch[j]; j -= 1 }
                scratch[j + 1] = key
            }
            return scratch[min(n - 1, max(0, Int(ceil(0.99 * Double(n))) - 1))]
        }
    }

    private struct State: Sendable {
        var lastTimestampSec = 0.0
        var frameDelta = Ring(capacity: TelemetryFrameSampler.capacity)
        var cpuMicros = Ring(capacity: TelemetryFrameSampler.capacity)
        var gpuMicros = Ring(capacity: TelemetryFrameSampler.capacity)
        var sortScratch = [Double](repeating: 0, count: TelemetryFrameSampler.capacity)
        var totalFrames: UInt64 = 0
    }

    private let stateLock = OSAllocatedUnfairLock(initialState: State())

    @inline(__always)
    func recordFrame(timestampSec: Double, cpuMicros: Double, gpuMicros: Double) {
        stateLock.withLock { state in
            if state.lastTimestampSec > 0 {
                let delta = timestampSec - state.lastTimestampSec
                // After a longer gap the pen was held still or lifted: that says nothing about frames.
                if delta.isFinite, delta > 0.0001, delta < 0.1 { state.frameDelta.append(delta) }
            }
            if timestampSec.isFinite, timestampSec > 0 { state.lastTimestampSec = timestampSec }
            state.cpuMicros.append(cpuMicros)
            if gpuMicros > 0 { state.gpuMicros.append(gpuMicros) }
            state.totalFrames &+= 1
        }
    }

    func reset() {
        stateLock.withLock {
            $0.lastTimestampSec = 0; $0.frameDelta.reset(); $0.cpuMicros.reset(); $0.gpuMicros.reset(); $0.totalFrames = 0
        }
    }

    func summary() -> (fps: Double, cpuP99: Double, gpuP99: Double) {
        stateLock.withLock { state in
            let avgDelta = state.frameDelta.average
            return (
                avgDelta > 0 ? (1.0 / avgDelta) : 0,
                state.cpuMicros.p99(scratch: &state.sortScratch),
                state.gpuMicros.p99(scratch: &state.sortScratch)
            )
        }
    }
}

public struct TelemetryHUDSnapshot: Sendable, Equatable {
    public let fps: Double
    public let cpuP99Micros: Double
    public let gpuP99Micros: Double
    public let physFootprintMB: Double
    public let availableMB: Double
    public let maxSingleBitmapMB: Double
    public let isLowMemory: Bool
    public let liveMetalCanvases: Int
    public let canvasBitmapMB: Double
    public let rendererLockWaits: UInt64
    public let clampedRenders: UInt64
    public let droppedFrames: UInt64
    public let stallCount: UInt64
    public let tripwireViolations: UInt64

    public static let empty = TelemetryHUDSnapshot(
        fps: 0, cpuP99Micros: 0, gpuP99Micros: 0, physFootprintMB: 0, availableMB: 0,
        maxSingleBitmapMB: 0, isLowMemory: false, liveMetalCanvases: 0, canvasBitmapMB: 0,
        rendererLockWaits: 0, clampedRenders: 0, droppedFrames: 0, stallCount: 0, tripwireViolations: 0
    )
}

/// Telemetry model performing zero per-frame heap allocations on `recordFrame(...)`
/// and publishing UI snapshots only on a throttled refresh tick (default 4 Hz).
@MainActor
public final class TelemetryHUDModel: ObservableObject {
    public nonisolated static let defaultRefreshIntervalSec: TimeInterval = 0.25
    private nonisolated static let bytesPerMiB: Double = 1024.0 * 1024.0

    @Published public private(set) var snapshot: TelemetryHUDSnapshot = .empty
    @Published public var isExpanded = true

    private let sampler = TelemetryFrameSampler()
    private let memoryProvider: any MemoryBudgetProvider
    private let canvasCensus: CanvasCensus
    private let renderCensus: RenderCensus
    private let watchdog: MainThreadWatchdog?
    private let frameSynchronizer: FrameSynchronizer?

    public nonisolated init(
        memoryProvider: any MemoryBudgetProvider = MemoryBudgetGuard.shared,
        canvasCensus: CanvasCensus = .shared,
        renderCensus: RenderCensus = .shared,
        watchdog: MainThreadWatchdog? = nil,
        frameSynchronizer: FrameSynchronizer? = nil
    ) {
        self.memoryProvider = memoryProvider; self.canvasCensus = canvasCensus
        self.renderCensus = renderCensus; self.watchdog = watchdog; self.frameSynchronizer = frameSynchronizer
    }

    @inline(__always)
    public nonisolated func recordFrame(timestampSec: Double, cpuMicros: Double, gpuMicros: Double = 0) {
        sampler.recordFrame(timestampSec: timestampSec, cpuMicros: cpuMicros, gpuMicros: gpuMicros)
    }

    public nonisolated func resetSampler() { sampler.reset() }

    public nonisolated func captureSnapshot() -> TelemetryHUDSnapshot {
        let (fps, cpuP99, gpuP99) = sampler.summary()
        let memory = memoryProvider.currentSnapshot()
        let canvas = canvasCensus.snapshot
        let render = renderCensus.snapshot
        let frameTelemetry = frameSynchronizer?.telemetrySnapshot()

        return TelemetryHUDSnapshot(
            fps: fps,
            cpuP99Micros: cpuP99 > 0 ? cpuP99 : render.lastFrameCpuMicros,
            gpuP99Micros: gpuP99 > 0 ? gpuP99 : render.lastFrameGpuMicros,
            physFootprintMB: Double(memory.physFootprintBytes) / Self.bytesPerMiB,
            availableMB: Double(memory.availableHeadroomBytes) / Self.bytesPerMiB,
            maxSingleBitmapMB: Double(memory.maxSingleBitmapBytes) / Self.bytesPerMiB,
            isLowMemory: memory.isLowMemoryThresholdHit,
            liveMetalCanvases: canvas.liveMetalCanvases,
            canvasBitmapMB: Double(max(0, canvas.bitmapBytes)) / Self.bytesPerMiB,
            rendererLockWaits: render.rendererLockWaits,
            clampedRenders: render.clampedRenders + UInt64(max(0, canvas.clampedRenders)),
            droppedFrames: max(render.droppedFrames, frameTelemetry?.droppedFrames ?? 0),
            stallCount: watchdog?.stallCount ?? 0,
            tripwireViolations: Self.tripwireViolations
        )
    }

    /// Only debug builds carry the tripwire.
    private nonisolated static var tripwireViolations: UInt64 {
        #if DEBUG
        MainThreadTripwire.violationCount
        #else
        0
        #endif
    }

    public func refresh() { snapshot = captureSnapshot() }
}

/// Live developer telemetry panel using existing `InkTheme` tokens, Dynamic Type, and `>= 44x44 pt` targets.
public struct TelemetryHUD: View {
    @ObservedObject private var model: TelemetryHUDModel
    private let refreshIntervalSec: TimeInterval

    public init(model: TelemetryHUDModel, refreshIntervalSec: TimeInterval = TelemetryHUDModel.defaultRefreshIntervalSec) {
        self.model = model
        self.refreshIntervalSec = max(0.1, refreshIntervalSec)
    }

    public var body: some View {
        TimelineView(.periodic(from: .now, by: refreshIntervalSec)) { context in
            hudCard.onChange(of: context.date) { _, _ in model.refresh() }
        }
        .onAppear { model.refresh() }
    }

    private var hudCard: some View {
        let s = model.snapshot
        return VStack(alignment: .leading, spacing: 8) {
            headerRow(snapshot: s)
            if model.isExpanded {
                Divider().overlay(InkTheme.dividerSubtle)
                metricsGrid(snapshot: s)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .frame(minWidth: 260, maxWidth: 340, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: InkTheme.Radius.floatingOverlay, style: .continuous)
                .fill(InkTheme.glassPanelTint)
        )
        .inkGlassPanelSurface(cornerRadius: InkTheme.Radius.floatingOverlay)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Developer Telemetry HUD")
    }

    private func headerRow(snapshot s: TelemetryHUDSnapshot) -> some View {
        HStack(spacing: 8) {
            Circle().fill(statusColor(for: s)).frame(width: 8, height: 8).accessibilityHidden(true)
            Text("Telemetry").font(.footnote.weight(.semibold)).foregroundStyle(InkTheme.textPrimary)
            Spacer(minLength: 8)
            Text(String(format: "%.0f FPS", s.fps))
                .font(.footnote.weight(.semibold).monospacedDigit())
                .foregroundStyle(InkTheme.textPrimary)

            Button { model.resetSampler(); model.refresh() } label: {
                Image(systemName: "arrow.counterclockwise")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(InkTheme.textSecondary)
            }
            .buttonStyle(.plain)
            .inkMinimumTapTarget()
            .accessibilityLabel("Reset Telemetry")

            Button { model.isExpanded.toggle() } label: {
                Image(systemName: model.isExpanded ? "chevron.up" : "chevron.down")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(InkTheme.textSecondary)
            }
            .buttonStyle(.plain)
            .inkMinimumTapTarget()
            .accessibilityLabel(model.isExpanded ? "Collapse Telemetry" : "Expand Telemetry")
        }
    }

    private func metricsGrid(snapshot s: TelemetryHUDSnapshot) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            metricRow("FPS", value: String(format: "%.1f", s.fps))
            metricRow("CPU p99", value: String(format: "%.0f µs", s.cpuP99Micros))
            metricRow("phys_footprint", value: String(format: "%.1f MB", s.physFootprintMB))
            metricRow("avail", value: s.availableMB > 0
                ? String(format: "%.1f MB", s.availableMB)
                : String(format: "Sim (%.0f MB cap)", s.maxSingleBitmapMB))
            metricRow("liveMetalCanvases", value: "\(s.liveMetalCanvases)")
            metricRow("rendererLockWaits", value: "\(s.rendererLockWaits)")
            Divider().overlay(InkTheme.dividerSubtle)
            metricRow("maxBitmap / clamped", value: String(format: "%.0f MB / %llu", s.maxSingleBitmapMB, s.clampedRenders))
            metricRow("stalls / tripwires", value: "\(s.stallCount) / \(s.tripwireViolations)")
        }
    }

    private func metricRow(_ label: String, value: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(label).font(.caption).foregroundStyle(InkTheme.textSecondary).lineLimit(1)
            Spacer(minLength: 8)
            Text(value).font(.caption.weight(.medium).monospacedDigit()).foregroundStyle(InkTheme.textPrimary).lineLimit(1)
        }
    }

    private func statusColor(for s: TelemetryHUDSnapshot) -> Color {
        if s.stallCount > 0 || s.tripwireViolations > 0 || s.isLowMemory { return InkTheme.statusDestructive }
        if s.cpuP99Micros > 250 || s.rendererLockWaits > 0 || s.droppedFrames > 0 { return InkTheme.statusWarning }
        return InkTheme.statusSuccess
    }
}
