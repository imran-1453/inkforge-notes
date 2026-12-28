import CoreGraphics
import Foundation
import InkCoreFFI
import Metal
import Observation
import SwiftUI

/// Immutable preview request compared field-by-field without retroactive `BrushConfigC` conformances.
public struct BrushPreviewRequest: Equatable, Sendable {
    public let brush: BrushConfigC
    public let size: CGSize
    public let scale: CGFloat

    public init(brush: BrushConfigC, size: CGSize, scale: CGFloat) {
        self.brush = brush
        self.size = size
        self.scale = scale
    }

    public static func == (lhs: Self, rhs: Self) -> Bool {
        let a = lhs.brush
        let b = rhs.brush
        return lhs.size == rhs.size && lhs.scale == rhs.scale
            && a.brush_kind == b.brush_kind && a.width_source == b.width_source
            && a.nib_rule == b.nib_rule && a.rotation_mode == b.rotation_mode
            && a.base_width == b.base_width && a.min_width_mul == b.min_width_mul
            && a.max_width_mul == b.max_width_mul && a.nib_angle_rad == b.nib_angle_rad
            && a.nib_thin == b.nib_thin && a.streamline == b.streamline
            && a.opacity == b.opacity && a.rgba_packed == b.rgba_packed
            && a.stamp_spacing == b.stamp_spacing && a.flags == b.flags && a.reserved == b.reserved
    }
}

/// Renders brush previews off the main thread using the real Rust `InkEngine` and Metal 3 `StrokeRenderer`.
public actor BrushPreviewEngine {
    public static let shared = BrushPreviewEngine()
    private static let scratchLimit = 1 << 18
    private static let strokeIDLo: UInt64 = 0x494E_4B5F_5052_4556
    private static let strokeIDHi: UInt64 = 1

    private let queue = DispatchSerialQueue(label: "com.inkforge.hud.brushPreview", qos: .userInitiated)
    private let injectedResources: CanvasResources?
    private var context: MetalDeviceContext?
    private var renderer: (any StrokeRendering)?
    private var engine: InkEngineHandle?
    private var vertices: [InkRibbonVertex] = Array(repeating: InkRibbonVertex(), count: 4096)
    private var stamps: [StampInstance] = Array(repeating: StampInstance(), count: 2048)

    public nonisolated var unownedExecutor: UnownedSerialExecutor { queue.asUnownedSerialExecutor() }

    public init(resources: CanvasResources? = nil) {
        self.injectedResources = resources
    }

    /// Renders a deterministic S-curve stroke through the Rust engine and Metal renderer.
    public func render(_ request: BrushPreviewRequest) -> CGImage? {
        guard request.size.width > 1, request.size.height > 1, request.scale > 0, request.brush.brush_kind != 8 else { return nil }
        do {
            let (device, strokeRenderer, inkEngine) = try ensurePipeline()
            let samples = Self.buildCurveSamples(for: request.brush, in: request.size, scale: request.scale)
            try inkEngine.beginStroke(strokeIdLo: Self.strokeIDLo, strokeIdHi: Self.strokeIDHi, layerId: 1, brush: request.brush)
            defer { try? inkEngine.cancelStroke() }
            try inkEngine.pushSamples(samples)
            guard let geometry = try makeGeometry(for: request.brush, engine: inkEngine, device: device) else { return nil }
            let region = RenderRegion(covering: CGRect(origin: .zero, size: request.size), scale: request.scale)
            return try strokeRenderer.image(of: [geometry], in: region)
        } catch {
            return nil
        }
    }

    private func ensurePipeline() throws -> (any MTLDevice, any StrokeRendering, InkEngineHandle) {
        if let context, let renderer, let engine { return (context.device, renderer, engine) }
        let resolvedContext: MetalDeviceContext
        let resolvedRenderer: any StrokeRendering
        if let injectedResources {
            resolvedContext = injectedResources.context
            resolvedRenderer = injectedResources.renderer
        } else {
            let shared = try MetalDeviceContext.shared()
            resolvedContext = shared.defaultLibrary != nil
                ? shared
                : try MetalDeviceContext(device: shared.device, shaderBundle: Bundle(for: MetalDeviceContext.self))
            let tips = try BrushTipAtlas(device: resolvedContext.device)
            resolvedRenderer = StrokeRenderer(context: resolvedContext, tips: tips)
        }
        let createdEngine = try InkEngineHandle()
        self.context = resolvedContext
        self.renderer = resolvedRenderer
        self.engine = createdEngine
        return (resolvedContext.device, resolvedRenderer, createdEngine)
    }

    private func makeGeometry(for brush: BrushConfigC, engine: InkEngineHandle, device: any MTLDevice) throws -> StrokeGeometry? {
        var patch = StrokePatchHeader()
        let id = StrokeID(lo: Self.strokeIDLo, hi: Self.strokeIDHi)
        if brush.isStamped {
            let count = try fillGrowing(&stamps, blank: StampInstance(), limit: Self.scratchLimit) { buf in
                try engine.withRawHandle { try Self.unpackCount(ink_tessellate_stamps_into($0, buf.baseAddress, UInt(buf.count), &patch), from: $0) }
            }
            guard count > 0 else { return nil }
            let content = stamps.withUnsafeBufferPointer { StrokeGeometry.Content(stamps: UnsafeBufferPointer(rebasing: $0[..<count])) }
            return StrokeGeometry(id: id, role: brush.inkRole, content: content, buffer: try Self.makeBuffer(stamps, count: count, device: device), bounds: Self.bounds(from: patch))
        }
        let count = try fillGrowing(&vertices, blank: InkRibbonVertex(), limit: Self.scratchLimit) { buf in
            try engine.withRawHandle { try Self.unpackCount(ink_tessellate_ribbon_into($0, buf.baseAddress, UInt(buf.count), &patch), from: $0) }
        }
        guard count > 0 else { return nil }
        return StrokeGeometry(id: id, role: brush.inkRole, content: .ribbon(vertexCount: count), buffer: try Self.makeBuffer(vertices, count: count, device: device), bounds: Self.bounds(from: patch))
    }

    private static func unpackCount(_ packed: UInt64, from engine: OpaquePointer) throws -> Int {
        guard packed != .max else { throw MetalRingError.ffiError(InkStatus(ffiRaw: ink_get_last_error(engine))) }
        return Int(packed & 0xFFFF_FFFF)
    }

    private static func makeBuffer<Element>(_ elements: [Element], count: Int, device: any MTLDevice) throws -> any MTLBuffer {
        let buffer = elements.withUnsafeBytes { bytes in
            bytes.baseAddress.flatMap { device.makeBuffer(bytes: $0, length: count * MemoryLayout<Element>.stride, options: .storageModeShared) }
        }
        guard let buffer else { throw MetalRingError.allocationFailed }
        return buffer
    }

    private static func bounds(from patch: StrokePatchHeader) -> CGRect {
        CGRect(x: CGFloat(patch.dirty_min.0), y: CGFloat(patch.dirty_min.1), width: CGFloat(patch.dirty_max.0 - patch.dirty_min.0), height: CGFloat(patch.dirty_max.1 - patch.dirty_min.1))
    }

    private static func buildCurveSamples(for brush: BrushConfigC, in size: CGSize, scale: CGFloat) -> [RawTouchSample] {
        let count = 48
        let width = Double(size.width)
        let height = Double(size.height)
        let marginX = min(max(width * 0.09, 14.0), width * 0.25)
        let spanX = max(width - 2.0 * marginX, 1.0)
        let ampY = min(height * 0.28, max(2.0, (height - Double(brush.base_width)) * 0.34))
        let zoom = Float(max(scale, 1.0))

        return (0..<count).map { index in
            let t = Double(index) / Double(count - 1)
            let altitude: Float = brush.brush_kind == 4 ? Float(0.82 + 0.25 * cos(.pi * t)) : Float(.pi / 3.0)
            let phase: UInt8 = index == 0 ? 0 : (index == count - 1 ? 2 : 1)
            return RawTouchSample(
                x: Float(marginX + spanX * t), y: Float(height * 0.5 - ampY * sin(2.0 * .pi * t)),
                force: Float(0.25 + 0.70 * sin(.pi * t)), altitude: altitude, azimuth: 0.4, roll_angle: 0,
                timestamp_sec: Double(index) / 120.0, estimation_update_index: 0, phase: phase,
                input_kind: 0, flags: 0, zoom_scale: zoom
            )
        }
    }
}

/// Coalesces rapid preview requests so only the newest runs while keeping the previous image visible.
@MainActor @Observable
public final class BrushPreviewController {
    public private(set) var image: CGImage?
    @ObservationIgnored private var pendingRequest: BrushPreviewRequest?
    @ObservationIgnored private var activeTask: Task<Void, Never>?
    @ObservationIgnored private let renderWork: @Sendable (BrushPreviewRequest) async -> CGImage?

    public init(engine: BrushPreviewEngine = .shared) {
        self.renderWork = { await engine.render($0) }
    }

    init(renderWork: @escaping @Sendable (BrushPreviewRequest) async -> CGImage?) {
        self.renderWork = renderWork
    }

    public func request(_ request: BrushPreviewRequest) {
        pendingRequest = request
        guard activeTask == nil else { return }
        activeTask = Task { [weak self] in await self?.drainLoop() }
    }

    public func cancel() {
        pendingRequest = nil
        activeTask?.cancel()
        activeTask = nil
    }

    private func drainLoop() async {
        while let next = pendingRequest {
            pendingRequest = nil
            let rendered = await renderWork(next)
            guard !Task.isCancelled else { break }
            if let rendered { image = rendered }
        }
        activeTask = nil
    }
}

/// Live `268x72 pt` brush preview drawn by the real Rust engine and Metal 3 `StrokeRenderer`.
public struct BrushPreviewCanvas: View {
    public static let defaultSize = CGSize(width: 268, height: 72)

    public let brush: BrushConfigC
    public let previewSize: CGSize
    public let accessibilityDescription: String

    @Environment(\.displayScale) private var displayScale
    @State private var controller: BrushPreviewController

    public init(brush: BrushConfigC, size: CGSize = BrushPreviewCanvas.defaultSize, engine: BrushPreviewEngine = .shared, accessibilityDescription: String = "Live brush stroke preview") {
        self.brush = brush
        self.previewSize = size
        self.accessibilityDescription = accessibilityDescription
        self._controller = State(initialValue: BrushPreviewController(engine: engine))
    }

    public init(slot: PenSlotPayload, globalStability: UInt8, size: CGSize = BrushPreviewCanvas.defaultSize, engine: BrushPreviewEngine = .shared, accessibilityDescription: String? = nil) {
        let resolved = SlotBrush.brushConfig(for: slot, globalStability: globalStability) ?? .defaultPen
        let label = accessibilityDescription ?? "Live stroke preview, \(InkPackedColor.accessibleName(for: slot.rgba_packed))"
        self.init(brush: resolved, size: size, engine: engine, accessibilityDescription: label)
    }

    public var body: some View {
        let scale = max(displayScale, 2.0)
        let request = BrushPreviewRequest(brush: brush, size: previewSize, scale: scale)
        ZStack {
            RoundedRectangle(cornerRadius: InkTheme.Radius.noteCard, style: .continuous).fill(backdropColor)
            if let cgImage = controller.image {
                Image(decorative: cgImage, scale: scale).resizable().interpolation(.high).scaledToFit()
            }
        }
        .frame(width: previewSize.width, height: previewSize.height)
        .clipShape(RoundedRectangle(cornerRadius: InkTheme.Radius.noteCard, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: InkTheme.Radius.noteCard, style: .continuous).strokeBorder(InkTheme.dividerStrong, lineWidth: 0.75))
        .onAppear { controller.request(request) }
        .onChange(of: request) { _, updated in controller.request(updated) }
        .onDisappear { controller.cancel() }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(accessibilityDescription)
        .accessibilityIdentifier("brushPreview.canvas")
    }

    private var backdropColor: Color {
        let c = InkPackedColor.unpack(brush.rgba_packed)
        let luma = 0.299 * c.red + 0.587 * c.green + 0.114 * c.blue
        return (luma > 0.92 && brush.opacity > 0.45) ? InkTheme.paperSmartDark.color : InkTheme.paperPureWhite.color
    }
}
