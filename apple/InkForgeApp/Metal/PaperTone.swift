import Foundation
import simd

/// Display only. The application theme and the stored document never enter the transform.
struct PaperTone: Sendable, Equatable {
    let dark: Bool
    let warmth: Float

    init(dark: Bool = false, warmth: Float = 0) {
        self.dark = dark
        self.warmth = dark || !warmth.isFinite ? 0 : min(1, max(0, warmth))
    }

    init(_ config: AppearanceEyeCarePayload) {
        self.init(dark: config.smart_dark_paper_enabled, warmth: config.paper_warmth)
    }

    var paper: InkRGBA { color(.max) }

    /// Templates use RRGGBBAA, unlike stroke buffers. Evaluate once per distinct
    /// vector colour, never per pixel. The Metal implementation handles raster data.
    func color(_ rgba: UInt32) -> InkRGBA {
        let original = InkRGBA(hex: rgba >> 8, alpha: Double(rgba & 255) / 255)
        if !dark {
            if warmth == 0 { return original }
            let cream = InkTheme.paperWarmCream
            let amount = Double(warmth)
            return InkRGBA(
                r: original.r, g: original.g * (1 - (1 - cream.g) * amount),
                b: original.b * (1 - (1 - cream.b) * amount), a: original.a
            )
        }
        let rgb = Self.darkRGB(SIMD3(original.r, original.g, original.b))
        return InkRGBA(r: rgb.x, g: rgb.y, b: rgb.z, a: original.a)
    }

    /// Double-precision reference for the fragment shader and T-028 vector paints.
    static func darkRGB(_ rgb: SIMD3<Double>, marker: Bool = false) -> SIMD3<Double> {
        let light = InkTheme.inkSmartLight
        let end = SIMD3(light.r, light.g, light.b)
        if rgb == .zero || simd_reduce_max(simd_abs(rgb * 255 - SIMD3(18, 22, 31))) < 0.5 {
            return end
        }
        let value = lab(rgb)
        let ramp = pow(min(1, max(0, 1 - value.x)), 1.05)
        if rgb.x == rgb.y && rgb.y == rgb.z {
            let dark = InkTheme.paperSmartDark
            let start = SIMD3(dark.r, dark.g, dark.b)
            if rgb.x == 1 { return start }
            return start + (end - start) * ramp
        }
        let inverted = 0.20 + 0.74 * ramp
        let l = marker ? max(value.x, inverted) : inverted
        func linear(_ scale: Double) -> SIMD3<Double> {
            let a = value.y * scale * 1.08
            let b = value.z * scale * 1.08
            let roots = SIMD3(
                l + 0.3963377774 * a + 0.2158037573 * b,
                l - 0.1055613458 * a - 0.0638541728 * b,
                l - 0.0894841775 * a - 1.2914855480 * b
            )
            let v = roots * roots * roots
            return SIMD3(
                simd_dot(v, SIMD3(4.0767416621, -3.3077115913, 0.2309699292)),
                simd_dot(v, SIMD3(-1.2684380046, 2.6097574011, -0.3413193965)),
                simd_dot(v, SIMD3(-0.0041960863, -0.7034186147, 1.7076147010))
            )
        }
        func fits(_ v: SIMD3<Double>) -> Bool { simd_reduce_min(v) >= 0 && simd_reduce_max(v) <= 1 }
        var result = linear(1)
        if !fits(result) {
            var lo = 0.0, hi = 1.0
            for _ in 0..<8 {
                let mid = (lo + hi) / 2
                if fits(linear(mid)) { lo = mid } else { hi = mid }
            }
            result = linear(lo)
        }
        func encode(_ x: Double) -> Double {
            x <= 0.0031308 ? x * 12.92 : 1.055 * pow(x, 1 / 2.4) - 0.055
        }
        return SIMD3(encode(result.x), encode(result.y), encode(result.z))
    }

    static func lab(_ rgb: SIMD3<Double>) -> SIMD3<Double> {
        func decode(_ x: Double) -> Double {
            x <= 0.04045 ? x / 12.92 : pow((x + 0.055) / 1.055, 2.4)
        }
        let v = SIMD3(decode(rgb.x), decode(rgb.y), decode(rgb.z))
        let roots = SIMD3(
            cbrt(simd_dot(v, SIMD3(0.4122214708, 0.5363325363, 0.0514459929))),
            cbrt(simd_dot(v, SIMD3(0.2119034982, 0.6806995451, 0.1073969566))),
            cbrt(simd_dot(v, SIMD3(0.0883024619, 0.2817188376, 0.6299787005)))
        )
        return SIMD3(
            simd_dot(roots, SIMD3(0.2104542553, 0.7936177850, -0.0040720468)),
            simd_dot(roots, SIMD3(1.9779984951, -2.4285922050, 0.4505937099)),
            simd_dot(roots, SIMD3(0.0259040371, 0.7827717662, -0.8086757660))
        )
    }
}
