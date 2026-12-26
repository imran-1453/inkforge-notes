import Metal

/// Built-in brush tips. Raw values are the `texture_atlas_id`s of `crates/ink-brushes`.
public enum BrushTip: UInt16, CaseIterable, Sendable {
    case pencil = 1
    case watercolor = 2
    case softBrush = 3

    /// Tip opacity at texel (`x`, `y`) of an `edge` x `edge` texture, in `0...1`.
    ///
    /// Pure and seeded by constants, so every launch and device draws the same tip. Always zero
    /// outside the inscribed circle, because the point-sprite path cuts rotated corners.
    func coverage(x: Int, y: Int, edge: Int) -> Float {
        let u = (Float(x) + 0.5) / Float(edge) * 2 - 1
        let v = (Float(y) + 0.5) / Float(edge) * 2 - 1
        let r = (u * u + v * v).squareRoot()
        guard r < 1 else { return 0 }

        // Noise cell sizes below are fractions of the tip, independent of the resolution.
        let px = (Float(x) + 0.5) / Float(edge)
        let py = (Float(y) + 0.5) / Float(edge)
        func noise(_ cell: Float, _ seed: UInt32) -> Float {
            valueNoise(px / cell, py / cell, seed: seed)
        }

        switch self {
        case .pencil:
            // Graphite: hard specks with faint dust between them and a crumbling border.
            let coarse: Float = 0.6 * noise(0.07, 1)
            let fine: Float = 0.4 * noise(0.031, 2)
            let grain = smoothstep(0.36, 0.62, coarse + fine)
            let crumble: Float = 0.22 * noise(0.11, 3)
            let border = r + crumble * smoothstep(0.3, 0.8, r)
            return (1 - smoothstep(0.62, 0.97, border)) * (0.12 + 0.88 * grain)
        case .watercolor:
            // Mottled wash with a ragged, wet border. No dark rim: overlapping stamps of one
            // stroke would show it as a chain of rings.
            let bulge: Float = 0.2 * (noise(0.24, 4) - 0.5)
            let fray: Float = 0.06 * (noise(0.08, 5) - 0.5)
            let wash = 1 - smoothstep(0.45, 0.98, r + bulge + fray)
            let clouds: Float = 0.65 * noise(0.27, 6)
            let spots: Float = 0.35 * noise(0.1, 7)
            let pigment: Float = 1 - 0.35 * (clouds + spots)
            return pigment * wash * (1 - smoothstep(0.93, 1, r))
        case .softBrush:
            let falloff = 1 - r * r
            return falloff * falloff
        }
    }
}

public enum BrushTipAtlasError: Error, Sendable, Equatable {
    case textureAllocationFailed
}

/// One small procedurally drawn alpha texture per `BrushTip` (about 22 KB each).
///
/// Create it once, off the main thread, when the canvas starts.
///
/// Concurrency safety (`@unchecked Sendable`): the textures are written only in `init`.
public final class BrushTipAtlas: @unchecked Sendable {
    static let edge = 128
    /// Smaller levels would be too coarse to keep the corners empty.
    static let smallestMipEdge = 8

    private let textures: [BrushTip: any MTLTexture]

    public init(device: any MTLDevice) throws {
        var textures: [BrushTip: any MTLTexture] = [:]
        for tip in BrushTip.allCases {
            textures[tip] = try Self.makeTexture(for: tip, device: device)
        }
        self.textures = textures
    }

    /// Texture for `BrushDescriptor.texture_atlas_id` (the low 15 bits of
    /// `StampInstance.texture_slot_and_seed`). `nil` means an untextured round stamp.
    public func texture(forAtlasID id: UInt16) -> (any MTLTexture)? {
        BrushTip(rawValue: id).flatMap { textures[$0] }
    }

    private static func makeTexture(
        for tip: BrushTip,
        device: any MTLDevice
    ) throws -> any MTLTexture {
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: .a8Unorm, width: edge, height: edge, mipmapped: true
        )
        descriptor.mipmapLevelCount = (edge / smallestMipEdge).trailingZeroBitCount + 1
        descriptor.storageMode = .shared
        descriptor.usage = .shaderRead
        guard let texture = device.makeTexture(descriptor: descriptor) else {
            throw BrushTipAtlasError.textureAllocationFailed
        }
        texture.label = "com.inkforge.metal.brushTip.\(tip)"

        var size = edge
        var level = (0..<edge * edge).map { tip.coverage(x: $0 % edge, y: $0 / edge, edge: edge) }
        for mip in 0..<descriptor.mipmapLevelCount {
            if mip > 0 {
                level = halved(level, size: size)
                size /= 2
            }
            let bytes = level.map { UInt8(($0 * 255).rounded()) }
            texture.replace(
                region: MTLRegionMake2D(0, 0, size, size),
                mipmapLevel: mip,
                withBytes: bytes,
                bytesPerRow: size
            )
        }
        return texture
    }

    private static func halved(_ level: [Float], size: Int) -> [Float] {
        let half = size / 2
        return (0..<half * half).map { index in
            let i = (index / half) * 2 * size + (index % half) * 2
            return (level[i] + level[i + 1] + level[i + size] + level[i + size + 1]) / 4
        }
    }
}

// MARK: - Deterministic noise

private func smoothstep(_ low: Float, _ high: Float, _ x: Float) -> Float {
    let t = min(max((x - low) / (high - low), 0), 1)
    return t * t * (3 - 2 * t)
}

/// Bilinear value noise in `0...1` for non-negative coordinates.
private func valueNoise(_ x: Float, _ y: Float, seed: UInt32) -> Float {
    let ix = x.rounded(.down)
    let iy = y.rounded(.down)
    let fx = smoothstep(0, 1, x - ix)
    let fy = smoothstep(0, 1, y - iy)
    let column = UInt32(ix)
    let row = UInt32(iy)
    let top = latticeValue(column, row, seed)
        + (latticeValue(column + 1, row, seed) - latticeValue(column, row, seed)) * fx
    let bottom = latticeValue(column, row + 1, seed)
        + (latticeValue(column + 1, row + 1, seed) - latticeValue(column, row + 1, seed)) * fx
    return top + (bottom - top) * fy
}

private func latticeValue(_ x: UInt32, _ y: UInt32, _ seed: UInt32) -> Float {
    var hash = x &* 374_761_393 &+ y &* 668_265_263 &+ seed &* 2_246_822_519
    hash = (hash ^ (hash >> 13)) &* 1_274_126_177
    hash ^= hash >> 16
    return Float(hash & 0xFFFF) / 65_535
}
