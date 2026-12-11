import SwiftUI
import UIKit

/// RGBA components in sRGB space (`0.0...1.0`) for deterministic, testable semantic tokens.
public struct InkRGBA: Equatable, Hashable, Sendable {
    public let r: Double
    public let g: Double
    public let b: Double
    public let a: Double

    public init(r: Double, g: Double, b: Double, a: Double = 1.0) {
        self.r = r
        self.g = g
        self.b = b
        self.a = a
    }

    public init(hex: UInt32, alpha: Double = 1.0) {
        self.r = Double((hex >> 16) & 0xFF) / 255.0
        self.g = Double((hex >> 8) & 0xFF) / 255.0
        self.b = Double(hex & 0xFF) / 255.0
        self.a = alpha
    }

    public var uiColor: UIColor {
        UIColor(red: CGFloat(r), green: CGFloat(g), blue: CGFloat(b), alpha: CGFloat(a))
    }

    public var color: Color {
        Color(red: r, green: g, blue: b, opacity: a)
    }
}

/// Pair of light and dark sRGB values backing a single semantic token.
public struct InkAdaptiveToken: Equatable, Hashable, Sendable {
    public let light: InkRGBA
    public let dark: InkRGBA

    public init(light: InkRGBA, dark: InkRGBA) {
        self.light = light
        self.dark = dark
    }

    public var color: Color {
        let lightRGBA = light
        let darkRGBA = dark
        return Color(
            uiColor: UIColor { traitCollection in
                traitCollection.userInterfaceStyle == .dark ? darkRGBA.uiColor : lightRGBA.uiColor
            }
        )
    }
}

/// The 4-6 accent-only token overrides allowed per accent theme (Spec 09 §8.2).
/// Neutral surfaces, text hierarchy, dividers, status colors, and glass materials
/// ALWAYS come from `InkTheme` single-source tokens and are never duplicated per theme.
public struct InkAccentOverride: Equatable, Hashable, Sendable {
    public static let overriddenTokenCount: Int = 5

    public let primary: InkAdaptiveToken
    public let tintFill: InkAdaptiveToken
    public let subtleBorder: InkAdaptiveToken
    public let badgeBackground: InkAdaptiveToken
    public let onPrimary: InkAdaptiveToken

    public var primaryColor: Color { primary.color }
    public var tintFillColor: Color { tintFill.color }
    public var subtleBorderColor: Color { subtleBorder.color }
    public var badgeBackgroundColor: Color { badgeBackground.color }
    public var onPrimaryColor: Color { onPrimary.color }
}

/// The 6 curated InkForge accent themes matching `CONTRACTS.md` §8.5 (`accent_theme_id`).
public enum InkAccentTheme: String, CaseIterable, Codable, Hashable, Identifiable, Sendable {
    case inkBlue
    case forestGreen
    case deepIndigo
    case plumPurple
    case coralRose
    case graphiteMono

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .inkBlue: "Ink Blue"
        case .forestGreen: "Forest Green"
        case .deepIndigo: "Deep Indigo"
        case .plumPurple: "Plum Purple"
        case .coralRose: "Coral Rose"
        case .graphiteMono: "Graphite Mono"
        }
    }

    /// Overrides strictly 5 accent tokens; all neutral surfaces stay single-source in `InkTheme`.
    public var override: InkAccentOverride {
        switch self {
        case .inkBlue:
            return InkAccentOverride(
                primary: InkAdaptiveToken(light: InkRGBA(hex: 0x007AFF), dark: InkRGBA(hex: 0x0A84FF)),
                tintFill: InkAdaptiveToken(light: InkRGBA(hex: 0x007AFF, alpha: 0.14), dark: InkRGBA(hex: 0x0A84FF, alpha: 0.22)),
                subtleBorder: InkAdaptiveToken(light: InkRGBA(hex: 0x007AFF, alpha: 0.32), dark: InkRGBA(hex: 0x0A84FF, alpha: 0.40)),
                badgeBackground: InkAdaptiveToken(light: InkRGBA(hex: 0xE5F1FF), dark: InkRGBA(hex: 0x102A47)),
                onPrimary: InkAdaptiveToken(light: InkRGBA(hex: 0xFFFFFF), dark: InkRGBA(hex: 0xFFFFFF))
            )
        case .forestGreen:
            return InkAccentOverride(
                primary: InkAdaptiveToken(light: InkRGBA(hex: 0x1E7F4F), dark: InkRGBA(hex: 0x34C77B)),
                tintFill: InkAdaptiveToken(light: InkRGBA(hex: 0x1E7F4F, alpha: 0.14), dark: InkRGBA(hex: 0x34C77B, alpha: 0.22)),
                subtleBorder: InkAdaptiveToken(light: InkRGBA(hex: 0x1E7F4F, alpha: 0.32), dark: InkRGBA(hex: 0x34C77B, alpha: 0.40)),
                badgeBackground: InkAdaptiveToken(light: InkRGBA(hex: 0xE3F5EC), dark: InkRGBA(hex: 0x103223)),
                onPrimary: InkAdaptiveToken(light: InkRGBA(hex: 0xFFFFFF), dark: InkRGBA(hex: 0x081C12))
            )
        case .deepIndigo:
            return InkAccentOverride(
                primary: InkAdaptiveToken(light: InkRGBA(hex: 0x4338CA), dark: InkRGBA(hex: 0x818CF8)),
                tintFill: InkAdaptiveToken(light: InkRGBA(hex: 0x4338CA, alpha: 0.14), dark: InkRGBA(hex: 0x818CF8, alpha: 0.22)),
                subtleBorder: InkAdaptiveToken(light: InkRGBA(hex: 0x4338CA, alpha: 0.32), dark: InkRGBA(hex: 0x818CF8, alpha: 0.40)),
                badgeBackground: InkAdaptiveToken(light: InkRGBA(hex: 0xEAE8FF), dark: InkRGBA(hex: 0x1E1B4B)),
                onPrimary: InkAdaptiveToken(light: InkRGBA(hex: 0xFFFFFF), dark: InkRGBA(hex: 0x0E0D26))
            )
        case .plumPurple:
            return InkAccentOverride(
                primary: InkAdaptiveToken(light: InkRGBA(hex: 0x8B3A8F), dark: InkRGBA(hex: 0xD27BD6)),
                tintFill: InkAdaptiveToken(light: InkRGBA(hex: 0x8B3A8F, alpha: 0.14), dark: InkRGBA(hex: 0xD27BD6, alpha: 0.22)),
                subtleBorder: InkAdaptiveToken(light: InkRGBA(hex: 0x8B3A8F, alpha: 0.32), dark: InkRGBA(hex: 0xD27BD6, alpha: 0.40)),
                badgeBackground: InkAdaptiveToken(light: InkRGBA(hex: 0xF5E8F6), dark: InkRGBA(hex: 0x361638)),
                onPrimary: InkAdaptiveToken(light: InkRGBA(hex: 0xFFFFFF), dark: InkRGBA(hex: 0x1E0B20))
            )
        case .coralRose:
            return InkAccentOverride(
                primary: InkRGBA(hex: 0xD9485F).adaptive(dark: InkRGBA(hex: 0xFF6B81)),
                tintFill: InkRGBA(hex: 0xD9485F, alpha: 0.14).adaptive(dark: InkRGBA(hex: 0xFF6B81, alpha: 0.22)),
                subtleBorder: InkRGBA(hex: 0xD9485F, alpha: 0.32).adaptive(dark: InkRGBA(hex: 0xFF6B81, alpha: 0.40)),
                badgeBackground: InkRGBA(hex: 0xFDECEF).adaptive(dark: InkRGBA(hex: 0x3D151D)),
                onPrimary: InkRGBA(hex: 0xFFFFFF).adaptive(dark: InkRGBA(hex: 0x22090D))
            )
        case .graphiteMono:
            return InkAccentOverride(
                primary: InkRGBA(hex: 0x3A3D42).adaptive(dark: InkRGBA(hex: 0xD1D5DB)),
                tintFill: InkRGBA(hex: 0x3A3D42, alpha: 0.14).adaptive(dark: InkRGBA(hex: 0xD1D5DB, alpha: 0.22)),
                subtleBorder: InkRGBA(hex: 0x3A3D42, alpha: 0.30).adaptive(dark: InkRGBA(hex: 0xD1D5DB, alpha: 0.36)),
                badgeBackground: InkRGBA(hex: 0xECEEF1).adaptive(dark: InkRGBA(hex: 0x2A2D32)),
                onPrimary: InkRGBA(hex: 0xFFFFFF).adaptive(dark: InkRGBA(hex: 0x111214))
            )
        }
    }
}

private extension InkRGBA {
    func adaptive(dark: InkRGBA) -> InkAdaptiveToken {
        InkAdaptiveToken(light: self, dark: dark)
    }
}

/// Single-source semantic design tokens for InkForge Notes (Spec 09 §8.1–8.3).
/// Enforces strict 1:1 pt scaling, >= 44x44pt Apple HIG tap targets, and iOS 17+ Liquid Glass materials.
public enum InkTheme: Sendable {
    // MARK: - Default Brand Accent

    public static let defaultAccent: InkAccentTheme = .inkBlue

    public static func accentPrimary(for theme: InkAccentTheme = .inkBlue) -> Color {
        theme.override.primaryColor
    }

    public static func accentTintFill(for theme: InkAccentTheme = .inkBlue) -> Color {
        theme.override.tintFillColor
    }

    // MARK: - Single-Source Neutral Surfaces (Invariant Across All Accent Themes)

    public static let surfaceCanvasChromeToken = InkAdaptiveToken(
        light: InkRGBA(hex: 0xFFFFFF),
        dark: InkRGBA(hex: 0x0E0F10)
    )

    public static let surfaceGroupedToken = InkAdaptiveToken(
        light: InkRGBA(hex: 0xF4F5F7),
        dark: InkRGBA(hex: 0x18191B)
    )

    public static let surfaceElevatedToken = InkAdaptiveToken(
        light: InkRGBA(hex: 0xFFFFFF),
        dark: InkRGBA(hex: 0x252629)
    )

    public static var surfaceCanvasChrome: Color { surfaceCanvasChromeToken.color }
    public static var surfaceGrouped: Color { surfaceGroupedToken.color }
    public static var surfaceElevated: Color { surfaceElevatedToken.color }

    // MARK: - Liquid Glass Materials (iOS 17+ / Xcode 16 Safe)

    public static var glassPanelMaterial: Material { .ultraThinMaterial }
    public static var glassCapsuleMaterial: Material { .thinMaterial }

    public static let glassPanelTintToken = InkAdaptiveToken(
        light: InkRGBA(hex: 0xF4F5F5, alpha: 0.82),
        dark: InkRGBA(hex: 0x111316, alpha: 0.82)
    )

    public static let glassBorderHighlightToken = InkAdaptiveToken(
        light: InkRGBA(hex: 0xFFFFFF, alpha: 0.45),
        dark: InkRGBA(hex: 0xFFFFFF, alpha: 0.14)
    )

    public static var glassPanelTint: Color { glassPanelTintToken.color }
    public static var glassBorderHighlight: Color { glassBorderHighlightToken.color }

    // MARK: - Text Hierarchy

    public static let textPrimaryToken = InkAdaptiveToken(
        light: InkRGBA(hex: 0x121315),
        dark: InkRGBA(hex: 0xF5F6F8)
    )

    public static let textSecondaryToken = InkAdaptiveToken(
        light: InkRGBA(hex: 0x52555A),
        dark: InkRGBA(hex: 0xB5B8BE)
    )

    public static let textTertiaryToken = InkAdaptiveToken(
        light: InkRGBA(hex: 0x8A8D93),
        dark: InkRGBA(hex: 0x7A7D84)
    )

    public static var textPrimary: Color { textPrimaryToken.color }
    public static var textSecondary: Color { textSecondaryToken.color }
    public static var textTertiary: Color { textTertiaryToken.color }

    // MARK: - Status Colors

    public static let statusSuccessToken = InkAdaptiveToken(
        light: InkRGBA(hex: 0x1EAD28),
        dark: InkRGBA(hex: 0x30D158)
    )

    public static let statusWarningToken = InkAdaptiveToken(
        light: InkRGBA(hex: 0xFF8D28),
        dark: InkRGBA(hex: 0xFF9F0A)
    )

    public static let statusDestructiveToken = InkAdaptiveToken(
        light: InkRGBA(hex: 0xEE1E2F),
        dark: InkRGBA(hex: 0xFF453A)
    )

    public static var statusSuccess: Color { statusSuccessToken.color }
    public static var statusWarning: Color { statusWarningToken.color }
    public static var statusDestructive: Color { statusDestructiveToken.color }

    // MARK: - Dividers

    public static let dividerSubtleToken = InkAdaptiveToken(
        light: InkRGBA(hex: 0x000000, alpha: 0.08),
        dark: InkRGBA(hex: 0xFFFFFF, alpha: 0.10)
    )

    public static let dividerStrongToken = InkAdaptiveToken(
        light: InkRGBA(hex: 0x000000, alpha: 0.16),
        dark: InkRGBA(hex: 0xFFFFFF, alpha: 0.18)
    )

    public static var dividerSubtle: Color { dividerSubtleToken.color }
    public static var dividerStrong: Color { dividerStrongToken.color }

    // MARK: - Eye-Care Paper Tokens

    public static let paperPureWhite = InkRGBA(hex: 0xFFFFFF)
    public static let paperWarmCream = InkRGBA(hex: 0xFFFEEA)
    public static let paperSmartDark = InkRGBA(hex: 0x121315)

    /// Interpolates continuously between Pure White (`#FFFFFF`, warmth = 0.0) and Warm Cream (`#FFFEEA`, warmth = 1.0),
    /// or returns OKLab Smart Dark Paper (`#121315`) when `smartDarkEnabled` is active.
    public static func paperPreviewColor(warmth: Float, smartDarkEnabled: Bool) -> Color {
        if smartDarkEnabled {
            return paperSmartDark.color
        }
        let clamped = Double(min(max(warmth, 0.0), 1.0))
        let r = paperPureWhite.r + (paperWarmCream.r - paperPureWhite.r) * clamped
        let g = paperPureWhite.g + (paperWarmCream.g - paperPureWhite.g) * clamped
        let b = paperPureWhite.b + (paperWarmCream.b - paperPureWhite.b) * clamped
        return Color(red: r, green: g, blue: b)
    }

    // MARK: - Corner Radii (Spec 09 §8.3)

    public enum Radius: Sendable {
        public static let capsule: CGFloat = 999
        public static let popover: CGFloat = 24
        public static let floatingOverlay: CGFloat = 20
        public static let noteCard: CGFloat = 14
        public static let settingsGroup: CGFloat = 10
        public static let selectionFrame: CGFloat = 6
    }

    // MARK: - Apple HIG Layout Constants (Strict 1:1 pt)

    public enum HIG: Sendable {
        public static let minimumTapTarget: CGFloat = 44
        public static let gridCardMinWidth: CGFloat = 150
        public static let gridCardMaxWidth: CGFloat = 220
        public static let gridSpacing: CGFloat = 16
    }

    // MARK: - Reduce Motion Helper (Spec 09 §8.3)

    @MainActor
    public static var isReduceMotionEnabled: Bool {
        UIAccessibility.isReduceMotionEnabled
    }

    public static func interactiveAnimation(reduceMotion: Bool) -> Animation {
        if reduceMotion {
            return .easeInOut(duration: 0.15)
        }
        return .spring(response: 0.28, dampingFraction: 0.82)
    }

    /// Parses a `#RRGGBB` hex string into a SwiftUI `Color`, falling back to `fallback`.
    public static func color(fromHex hex: String, fallback: Color = InkAccentTheme.inkBlue.override.primaryColor) -> Color {
        let cleaned = hex.trimmingCharacters(in: .whitespacesAndNewlines).replacingOccurrences(of: "#", with: "")
        guard cleaned.count == 6, let value = UInt32(cleaned, radix: 16) else {
            return fallback
        }
        return InkRGBA(hex: value).color
    }
}

// MARK: - View Modifiers (Apple HIG >= 44x44pt & Liquid Glass Surface)

public extension View {
    /// Guarantees an Apple HIG >= 44x44pt interactive tap target without shrinking visual icons.
    func inkMinimumTapTarget(alignment: Alignment = .center) -> some View {
        self
            .frame(
                minWidth: InkTheme.HIG.minimumTapTarget,
                minHeight: InkTheme.HIG.minimumTapTarget,
                alignment: alignment
            )
            .contentShape(Rectangle())
    }

    /// Applies an iOS 17+ Liquid Glass capsule surface using `.thinMaterial` and subtle specular border.
    func inkGlassCapsuleSurface() -> some View {
        self
            .background(InkTheme.glassCapsuleMaterial, in: Capsule())
            .overlay(
                Capsule()
                    .strokeBorder(InkTheme.glassBorderHighlight, lineWidth: 0.75)
            )
            .shadow(color: Color.black.opacity(0.10), radius: 12, x: 0, y: 4)
    }

    /// Applies an iOS 17+ Liquid Glass rounded panel surface using `.ultraThinMaterial`.
    func inkGlassPanelSurface(cornerRadius: CGFloat = InkTheme.Radius.popover) -> some View {
        self
            .background(
                RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                    .fill(InkTheme.glassPanelMaterial)
            )
            .overlay(
                RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                    .strokeBorder(InkTheme.dividerSubtle, lineWidth: 0.5)
            )
    }
}
