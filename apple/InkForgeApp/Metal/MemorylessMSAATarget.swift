import Foundation
import Metal
import os

// MARK: - Error & Configuration Contracts

/// Errors produced when configuring or allocating an MSAA render target.
public enum MSAATargetError: Error, Sendable, Equatable {
    /// Width or height is non-positive (`<= 0`).
    case invalidDimensions(width: Int, height: Int)
    /// Requested sample count is non-positive (`<= 0`).
    case invalidSampleCount(Int)
    /// Both `.memoryless` and `.private` `MTLTexture` allocations failed.
    case textureAllocationFailed(width: Int, height: Int, sampleCount: Int)
    /// `MTLRenderPassDescriptor.colorAttachments[0]` was unavailable.
    case missingColorAttachment
}

/// Immutable configuration describing a multisample render target.
public struct MSAATargetConfiguration: Sendable, Equatable {
    /// Target width in pixels (`> 0`).
    public let width: Int
    /// Target height in pixels (`> 0`).
    public let height: Int
    /// Color attachment pixel format (defaults to `.bgra8Unorm`).
    public let pixelFormat: MTLPixelFormat
    /// Requested MSAA sample count (`4` for 4x MSAA, `1` for direct single-sample).
    public let sampleCount: Int
    /// When `true`, attempts `.memoryless` tile storage on Apple TBDR GPUs (0 bytes VRAM).
    public let preferMemoryless: Bool

    public init(
        width: Int,
        height: Int,
        pixelFormat: MTLPixelFormat = .bgra8Unorm,
        sampleCount: Int = 4,
        preferMemoryless: Bool = true
    ) {
        self.width = width
        self.height = height
        self.pixelFormat = pixelFormat
        self.sampleCount = sampleCount
        self.preferMemoryless = preferMemoryless
    }
}

// MARK: - MemorylessMSAATarget

/// Apple TBDR `.memoryless` 4x MSAA render target manager with graceful `.private` fallback.
///
/// On Apple Silicon (A14–A18, M1–M4), a `2732×2048` 4x MSAA render target normally
/// consumes `~89 MB` of VRAM; configuring `MTLStorageMode.memoryless` resolves all
/// 4 samples inside on-chip TBDR tile memory with **0 bytes** of system RAM allocation.
///
/// On steady-state frames with unchanged dimensions/format/sample count, `MemorylessMSAATarget`
/// reuses its cached `MTLTexture` with **zero allocations per frame**.
///
/// Concurrency safety (`@unchecked Sendable`):
/// - `device`, `defaultPreferMemoryless`, and `defaultSampleCount` are immutable `let` constants.
/// - All mutable texture cache state is serialized via `OSAllocatedUnfairLock`.
public final class MemorylessMSAATarget: @unchecked Sendable {
    private struct CachedTargetState {
        var configuration: MSAATargetConfiguration?
        var texture: (any MTLTexture)?
        var effectiveSampleCount: Int = 1
        var storageMode: MTLStorageMode = .private
        var isUsingMemoryless: Bool = false
        var estimatedVRAMBytes: Int = 0
        var allocationCount: Int = 0
    }

    /// Backing Metal device used to create multisample textures.
    public let device: any MTLDevice

    /// Default preference for `.memoryless` tile storage when `configureRenderPass` is called
    /// without an explicit override.
    public let defaultPreferMemoryless: Bool

    /// Default MSAA sample count when `configureRenderPass` is called without an explicit override.
    public let defaultSampleCount: Int

    private let stateLock = OSAllocatedUnfairLock(uncheckedState: CachedTargetState())

    /// Creates a new MSAA target manager bound to `device`.
    ///
    /// - Parameters:
    ///   - device: The `MTLDevice` used for texture allocation and capability queries.
    ///   - preferMemoryless: Whether to prefer `.memoryless` storage on Apple TBDR GPUs.
    ///   - defaultSampleCount: Default sample count (`4` by default; falls back gracefully
    ///     if the device does not support the requested sample count).
    public init(
        device: any MTLDevice,
        preferMemoryless: Bool = true,
        defaultSampleCount: Int = 4
    ) {
        self.device = device
        self.defaultPreferMemoryless = preferMemoryless
        self.defaultSampleCount = defaultSampleCount
    }

    /// Convenience initializer bound to a `MetalDeviceContext`.
    public convenience init(
        context: MetalDeviceContext,
        preferMemoryless: Bool = true
    ) {
        self.init(
            device: context.device,
            preferMemoryless: preferMemoryless,
            defaultSampleCount: context.preferredMSAASampleCount
        )
    }

    // MARK: - Observable State (Thread-Safe)

    /// Currently cached `type2DMultisample` texture, or `nil` if uninitialized, invalidated,
    /// or operating in single-sample (`sampleCount == 1`) mode.
    public var currentTexture: (any MTLTexture)? {
        stateLock.withLockUnchecked { $0.texture }
    }

    /// Configuration for which the current target state was prepared, if any.
    public var currentConfiguration: MSAATargetConfiguration? {
        stateLock.withLockUnchecked { $0.configuration }
    }

    /// Effective sample count in use (`4`, `2`, or `1`).
    public var effectiveSampleCount: Int {
        stateLock.withLockUnchecked { $0.effectiveSampleCount }
    }

    /// Active `MTLStorageMode` (`.memoryless` or `.private`) for the cached texture.
    public var currentStorageMode: MTLStorageMode {
        stateLock.withLockUnchecked { $0.storageMode }
    }

    /// `true` when the active multisample target uses Apple TBDR `.memoryless` storage.
    public var isUsingMemoryless: Bool {
        stateLock.withLockUnchecked { $0.isUsingMemoryless }
    }

    /// Estimated backing VRAM footprint in bytes (`0` when `.memoryless` or single-sample).
    public var estimatedVRAMBytes: Int {
        stateLock.withLockUnchecked { $0.estimatedVRAMBytes }
    }

    /// Cumulative number of multisample texture allocations performed (for zero-alloc verification).
    public var allocationCount: Int {
        stateLock.withLockUnchecked { $0.allocationCount }
    }

    /// `true` when a cached multisample `MTLTexture` is currently held.
    public var hasCachedTexture: Bool {
        stateLock.withLockUnchecked { $0.texture != nil }
    }

    // MARK: - Texture Provisioning & Render Pass Wiring

    /// Lazily creates or returns the cached `type2DMultisample` texture matching `configuration`.
    ///
    /// - Returns: The cached multisample `MTLTexture`, or `nil` when operating in single-sample
    ///   mode (`effectiveSampleCount == 1`), in which case callers render directly into the
    ///   resolve/drawable texture with `.store`.
    /// - Throws: `MSAATargetError` on invalid dimensions/sample count or texture allocation failure.
    @discardableResult
    public func ensureTexture(
        for configuration: MSAATargetConfiguration
    ) throws -> (any MTLTexture)? {
        guard configuration.width > 0, configuration.height > 0 else {
            throw MSAATargetError.invalidDimensions(
                width: configuration.width,
                height: configuration.height
            )
        }
        guard configuration.sampleCount >= 1 else {
            throw MSAATargetError.invalidSampleCount(configuration.sampleCount)
        }

        let effectiveSamples = resolveEffectiveSampleCount(requested: configuration.sampleCount)

        // Steady-state fast path: reuse cached target with zero allocations.
        let cachedHit: (hit: Bool, texture: (any MTLTexture)?) = stateLock.withLockUnchecked { state in
            guard state.configuration == configuration,
                  state.effectiveSampleCount == effectiveSamples else {
                return (false, nil)
            }
            if effectiveSamples == 1 {
                return (true, nil)
            }
            if let texture = state.texture {
                return (true, texture)
            }
            return (false, nil)
        }
        if cachedHit.hit {
            return cachedHit.texture
        }

        // Single-sample mode needs no auxiliary MSAA texture (0 bytes VRAM).
        if effectiveSamples == 1 {
            stateLock.withLockUnchecked { state in
                state.configuration = configuration
                state.texture = nil
                state.effectiveSampleCount = 1
                state.storageMode = .private
                state.isUsingMemoryless = false
                state.estimatedVRAMBytes = 0
            }
            return nil
        }

        // Allocate multisample texture outside the lock to avoid holding an unfair lock
        // across Metal resource creation.
        let (createdTexture, usedMemoryless, usedStorageMode) = try allocateMultisampleTexture(
            configuration: configuration,
            effectiveSampleCount: effectiveSamples
        )

        let vramBytes: Int
        if usedMemoryless {
            vramBytes = 0
        } else {
            let bpp = Self.bytesPerPixel(for: configuration.pixelFormat)
            vramBytes = configuration.width * configuration.height * effectiveSamples * bpp
        }

        return stateLock.withLockUnchecked { state in
            // If another thread raced and populated the exact same configuration, keep it.
            if state.configuration == configuration,
               state.effectiveSampleCount == effectiveSamples,
               let existing = state.texture {
                return existing
            }
            state.configuration = configuration
            state.texture = createdTexture
            state.effectiveSampleCount = effectiveSamples
            state.storageMode = usedStorageMode
            state.isUsingMemoryless = usedMemoryless
            state.estimatedVRAMBytes = vramBytes
            state.allocationCount += 1
            return createdTexture
        }
    }

    /// Configures `pass.colorAttachments[0]` for 4x `.memoryless` MSAA resolve (or direct
    /// single-sample `.store` when `sampleCount == 1`).
    ///
    /// - Parameters:
    ///   - pass: The render pass descriptor to configure.
    ///   - resolveTexture: The destination drawable or offscreen texture that receives the resolved pixels.
    ///   - clearColor: The background clear color applied via `loadAction = .clear`.
    ///   - sampleCount: Optional per-call sample count override (defaults to `defaultSampleCount`).
    ///   - preferMemoryless: Optional per-call `.memoryless` override (defaults to `defaultPreferMemoryless`).
    public func configureRenderPass(
        _ pass: MTLRenderPassDescriptor,
        resolveTexture: any MTLTexture,
        clearColor: MTLClearColor = MTLClearColor(red: 1.0, green: 1.0, blue: 1.0, alpha: 1.0),
        sampleCount: Int? = nil,
        preferMemoryless: Bool? = nil
    ) throws {
        guard let colorAttachment = pass.colorAttachments[0] else {
            throw MSAATargetError.missingColorAttachment
        }

        let config = MSAATargetConfiguration(
            width: resolveTexture.width,
            height: resolveTexture.height,
            pixelFormat: resolveTexture.pixelFormat,
            sampleCount: sampleCount ?? defaultSampleCount,
            preferMemoryless: preferMemoryless ?? defaultPreferMemoryless
        )

        colorAttachment.loadAction = .clear
        colorAttachment.clearColor = clearColor

        if let msaaTexture = try ensureTexture(for: config) {
            colorAttachment.texture = msaaTexture
            colorAttachment.resolveTexture = resolveTexture
            colorAttachment.storeAction = .multisampleResolve
        } else {
            colorAttachment.texture = resolveTexture
            colorAttachment.resolveTexture = nil
            colorAttachment.storeAction = .store
        }
    }

    /// Releases the cached multisample texture (e.g., on memory warning or app backgrounding).
    public func invalidate() {
        stateLock.withLockUnchecked { state in
            state.configuration = nil
            state.texture = nil
            state.effectiveSampleCount = 1
            state.storageMode = .private
            state.isUsingMemoryless = false
            state.estimatedVRAMBytes = 0
        }
    }

    // MARK: - Private Helpers

    private func resolveEffectiveSampleCount(requested: Int) -> Int {
        if requested == 1 {
            return 1
        }
        if device.supportsTextureSampleCount(requested) {
            return requested
        }
        if requested > 4, device.supportsTextureSampleCount(4) {
            return 4
        }
        if requested > 2, device.supportsTextureSampleCount(2) {
            return 2
        }
        return 1
    }

    private func allocateMultisampleTexture(
        configuration: MSAATargetConfiguration,
        effectiveSampleCount: Int
    ) throws -> (texture: any MTLTexture, isMemoryless: Bool, storageMode: MTLStorageMode) {
        let canTryMemoryless = configuration.preferMemoryless && device.supportsFamily(.apple1)
        if canTryMemoryless {
            let memorylessDescriptor = Self.makeMultisampleDescriptor(
                configuration: configuration,
                effectiveSampleCount: effectiveSampleCount,
                storageMode: .memoryless
            )
            if let memorylessTexture = device.makeTexture(descriptor: memorylessDescriptor) {
                memorylessTexture.label = "com.inkforge.msaa.memoryless.\(effectiveSampleCount)x"
                return (memorylessTexture, true, .memoryless)
            }
        }

        // Graceful fallback for environments where `.memoryless` is disabled or unsupported.
        let privateDescriptor = Self.makeMultisampleDescriptor(
            configuration: configuration,
            effectiveSampleCount: effectiveSampleCount,
            storageMode: .private
        )
        guard let privateTexture = device.makeTexture(descriptor: privateDescriptor) else {
            throw MSAATargetError.textureAllocationFailed(
                width: configuration.width,
                height: configuration.height,
                sampleCount: effectiveSampleCount
            )
        }
        privateTexture.label = "com.inkforge.msaa.private.\(effectiveSampleCount)x"
        return (privateTexture, false, .private)
    }

    private static func makeMultisampleDescriptor(
        configuration: MSAATargetConfiguration,
        effectiveSampleCount: Int,
        storageMode: MTLStorageMode
    ) -> MTLTextureDescriptor {
        let descriptor = MTLTextureDescriptor()
        descriptor.textureType = .type2DMultisample
        descriptor.pixelFormat = configuration.pixelFormat
        descriptor.width = configuration.width
        descriptor.height = configuration.height
        descriptor.mipmapLevelCount = 1
        descriptor.sampleCount = effectiveSampleCount
        descriptor.usage = .renderTarget
        descriptor.storageMode = storageMode
        return descriptor
    }

    /// Returns bytes-per-pixel per sample for estimating `.private` fallback VRAM usage.
    public static func bytesPerPixel(for pixelFormat: MTLPixelFormat) -> Int {
        switch pixelFormat {
        case .a8Unorm, .r8Unorm, .r8Snorm, .r8Uint, .r8Sint:
            return 1
        case .r16Unorm, .r16Snorm, .r16Uint, .r16Sint, .r16Float,
             .rg8Unorm, .rg8Snorm, .rg8Uint, .rg8Sint:
            return 2
        case .r32Uint, .r32Sint, .r32Float,
             .rg16Unorm, .rg16Snorm, .rg16Uint, .rg16Sint, .rg16Float,
             .rgba8Unorm, .rgba8Unorm_srgb, .rgba8Snorm, .rgba8Uint, .rgba8Sint,
             .bgra8Unorm, .bgra8Unorm_srgb,
             .rgb10a2Unorm, .rgb10a2Uint, .rg11b10Float, .rgb9e5Float, .bgr10a2Unorm:
            return 4
        case .rg32Uint, .rg32Sint, .rg32Float,
             .rgba16Unorm, .rgba16Snorm, .rgba16Uint, .rgba16Sint, .rgba16Float:
            return 8
        case .rgba32Uint, .rgba32Sint, .rgba32Float:
            return 16
        @unknown default:
            return 4
        }
    }
}
