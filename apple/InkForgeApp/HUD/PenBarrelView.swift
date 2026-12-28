import SwiftUI

/// Layout axis for `CustomPenCaseView` and `PenBarrelView`.
public enum PenCaseOrientation: String, CaseIterable, Hashable, Sendable { case horizontal, vertical }

/// Pure visual inputs for `PenBarrelView` so `.equatable()` skips redraws when unchanged.
public struct PenBarrelSpec: Equatable, Hashable, Sendable {
    public let kind: PenSlotKind
    public let rgbaPacked: UInt32
    public let opacity: Float
    public let baseWidthPt: Float
    public let linePattern: UInt8
    public let tapeMode: UInt8
    public let isSelected: Bool
    public let orientation: PenCaseOrientation
    public let eraserMode: EraserMode?
    public let isDark: Bool

    public init(
        kind: PenSlotKind, rgbaPacked: UInt32, opacity: Float = 1.0, baseWidthPt: Float = 1.6,
        linePattern: UInt8 = 0, tapeMode: UInt8 = 0, isSelected: Bool = false,
        orientation: PenCaseOrientation = .horizontal, eraserMode: EraserMode? = nil, isDark: Bool = false
    ) {
        self.kind = kind; self.rgbaPacked = rgbaPacked; self.opacity = opacity
        self.baseWidthPt = baseWidthPt; self.linePattern = linePattern; self.tapeMode = tapeMode
        self.isSelected = isSelected; self.orientation = orientation; self.eraserMode = eraserMode; self.isDark = isDark
    }

    public init(slot: PenSlotPayload, isSelected: Bool, orientation: PenCaseOrientation = .horizontal, eraserMode: EraserMode? = nil, isDark: Bool = false) {
        self.init(
            kind: PenSlotKind(rawValue: slot.tool_kind) ?? .fountain, rgbaPacked: slot.rgba_packed,
            opacity: slot.opacity, baseWidthPt: slot.base_width_pt, linePattern: slot.line_pattern,
            tapeMode: slot.tape_mode, isSelected: isSelected, orientation: orientation, eraserMode: eraserMode, isDark: isDark
        )
    }
}

/// 5-layer procedural SwiftUI `Canvas` pen body (Spec 09 §2.2). Zero images; redraws only when `spec` changes.
public struct PenBarrelView: View, Equatable {
    public let spec: PenBarrelSpec
    public init(spec: PenBarrelSpec) { self.spec = spec }
    public init(slot: PenSlotPayload, isSelected: Bool, orientation: PenCaseOrientation = .horizontal, eraserMode: EraserMode? = nil, isDark: Bool = false) {
        self.spec = PenBarrelSpec(slot: slot, isSelected: isSelected, orientation: orientation, eraserMode: eraserMode, isDark: isDark)
    }

    public var body: some View {
        Canvas(opaque: false, colorMode: .nonLinear, rendersAsynchronously: false, renderer: Self.makeRenderer(spec: spec))
            .accessibilityHidden(true)
    }

    private nonisolated static func makeRenderer(spec: PenBarrelSpec) -> (inout GraphicsContext, CGSize) -> Void {
        { context, size in
            var ctx = context
            let w: CGFloat = 28, h: CGFloat = 52
            if spec.orientation == .vertical {
                let s = min(size.width / h, size.height / w)
                ctx.translateBy(x: size.width * 0.5, y: size.height * 0.5)
                ctx.rotate(by: .degrees(-90)); ctx.scaleBy(x: s, y: s); ctx.translateBy(x: -w * 0.5, y: -h * 0.5)
            } else {
                let s = min(size.width / w, size.height / h)
                ctx.translateBy(x: (size.width - w * s) * 0.5, y: (size.height - h * s) * 0.5); ctx.scaleBy(x: s, y: s)
            }
            // 5 layers (Spec 09 §2.2): L4 barrel -> L3 color/opacity -> L2 collar/state -> L1 nib -> L5 badge.
            drawBarrelBody(&ctx, spec: spec); drawColorBand(&ctx, spec: spec); drawCollar(&ctx, spec: spec)
            drawNib(&ctx, spec: spec); drawPatternBadge(&ctx, spec: spec)
        }
    }

    // Layer 4: 3D cylindrical shaded barrel body.
    private nonisolated static func drawBarrelBody(_ ctx: inout GraphicsContext, spec: PenBarrelSpec) {
        let body = Path(roundedRect: CGRect(x: 6, y: 18, width: 16, height: 33), cornerRadius: 4)
        let stops: [Gradient.Stop] = spec.isDark
            ? [.init(color: Color(red: 0.22, green: 0.24, blue: 0.28), location: 0), .init(color: Color(red: 0.37, green: 0.40, blue: 0.46), location: 0.32), .init(color: Color(red: 0.15, green: 0.17, blue: 0.20), location: 1)]
            : [.init(color: Color(red: 0.85, green: 0.87, blue: 0.90), location: 0), .init(color: Color(red: 0.99, green: 0.99, blue: 1.00), location: 0.32), .init(color: Color(red: 0.73, green: 0.76, blue: 0.81), location: 1)]
        ctx.fill(body, with: .linearGradient(Gradient(stops: stops), startPoint: CGPoint(x: 6, y: 18), endPoint: CGPoint(x: 22, y: 18)))
        let edge = spec.isDark ? Color.white.opacity(spec.isSelected ? 0.45 : 0.18) : Color.black.opacity(spec.isSelected ? 0.38 : 0.16)
        ctx.stroke(body, with: .color(edge), lineWidth: spec.isSelected ? 1.1 : 0.7)
    }

    // Layer 3: Live ink color band with opacity checkerboard when translucent.
    private nonisolated static func drawColorBand(_ ctx: inout GraphicsContext, spec: PenBarrelSpec) {
        let band = CGRect(x: 6.4, y: 22.5, width: 15.2, height: 6.5)
        let u = InkPackedColor.unpack(spec.rgbaPacked), alpha = min(Double(spec.opacity), u.alpha)
        if alpha < 0.96 && spec.kind.supportsColorStrip {
            for r in 0..<2 { for c in 0..<5 where (r + c).isMultiple(of: 2) {
                ctx.fill(Path(CGRect(x: band.minX + CGFloat(c) * 3.25, y: band.minY + CGFloat(r) * 3.25, width: 3.25, height: 3.25).intersection(band)), with: .color(Color.gray.opacity(0.32)))
            } }
        }
        let fill = spec.kind == .eraser ? Color(red: 0.94, green: 0.62, blue: 0.68) : Color(red: u.red, green: u.green, blue: u.blue, opacity: alpha)
        ctx.fill(Path(band), with: .color(fill))
        ctx.fill(Path(CGRect(x: band.minX + 3, y: band.minY, width: 3.2, height: band.height)), with: .color(Color.white.opacity(0.22)))
    }

    // Layer 2: Metallic collar + selection highlight bar.
    private nonisolated static func drawCollar(_ ctx: inout GraphicsContext, spec: PenBarrelSpec) {
        let collar = Path(roundedRect: CGRect(x: 7, y: 14.5, width: 14, height: 4), cornerRadius: 1.4)
        let grad = Gradient(colors: spec.isDark ? [Color(white: 0.42), Color(white: 0.72), Color(white: 0.32)] : [Color(white: 0.60), Color(white: 0.94), Color(white: 0.52)])
        ctx.fill(collar, with: .linearGradient(grad, startPoint: CGPoint(x: 7, y: 14), endPoint: CGPoint(x: 21, y: 14)))
        if spec.isSelected {
            ctx.fill(Path(roundedRect: CGRect(x: 8.5, y: 15.8, width: 11, height: 1.5), cornerRadius: 0.75), with: .color(spec.isDark ? .white : Color.black.opacity(0.75)))
        }
    }

    // Layer 1: Kind-specific nib / tip vector geometry.
    private nonisolated static func drawNib(_ ctx: inout GraphicsContext, spec: PenBarrelSpec) {
        let ink = InkPackedColor.color(from: spec.rgbaPacked, ignoreAlpha: true)
        let metal = spec.isDark ? Color(white: 0.76) : Color(white: 0.44)
        switch spec.kind {
        case .fountain:
            ctx.fill(poly([(14, 2), (19.5, 11.5), (18, 15), (10, 15), (8.5, 11.5)]), with: .color(metal))
            ctx.stroke(seg((14, 2.5), (14, 10)), with: .color(ink), lineWidth: 1.0)
            ctx.fill(Path(ellipseIn: CGRect(x: 12.8, y: 9.2, width: 2.4, height: 2.4)), with: .color(ink))
        case .highlighter:
            let chisel = poly([(10, 5.5), (18, 2.5), (18.5, 14.8), (9.5, 14.8)])
            ctx.fill(chisel, with: .color(ink.opacity(max(Double(spec.opacity), 0.55))))
            ctx.stroke(chisel, with: .color(Color.black.opacity(0.2)), lineWidth: 0.6)
        case .pencil:
            ctx.fill(poly([(14, 2.5), (20, 14.8), (8, 14.8)]), with: .color(Color(red: 0.89, green: 0.75, blue: 0.57)))
            ctx.fill(poly([(14, 2.2), (16.4, 7.2), (11.6, 7.2)]), with: .color(ink))
        case .calligraphy:
            ctx.fill(poly([(9.5, 3.5), (18.5, 3.5), (17.5, 14.8), (10.5, 14.8)]), with: .color(metal))
            ctx.fill(Path(CGRect(x: 9.5, y: 3, width: 9, height: 2)), with: .color(ink))
        case .watercolor:
            var p = Path(); p.move(to: CGPoint(x: 14, y: 1.8))
            p.addQuadCurve(to: CGPoint(x: 18.5, y: 14.8), control: CGPoint(x: 20.5, y: 9))
            p.addLine(to: CGPoint(x: 9.5, y: 14.8)); p.addQuadCurve(to: CGPoint(x: 14, y: 1.8), control: CGPoint(x: 7.5, y: 9))
            ctx.fill(p, with: .color(ink.opacity(0.85)))
        case .technical, .dashed:
            ctx.fill(Path(roundedRect: CGRect(x: 10.5, y: 8, width: 7, height: 6.8), cornerRadius: 1), with: .color(metal))
            ctx.fill(Path(CGRect(x: 13, y: 2.2, width: 2, height: 6.2)), with: .color(ink))
        case .laser:
            ctx.fill(Path(roundedRect: CGRect(x: 10, y: 6.5, width: 8, height: 8.3), cornerRadius: 2), with: .color(metal))
            ctx.fill(Path(ellipseIn: CGRect(x: 10.5, y: 2, width: 7, height: 7)), with: .color(ink.opacity(0.35)))
            ctx.fill(Path(ellipseIn: CGRect(x: 12.2, y: 3.7, width: 3.6, height: 3.6)), with: .color(ink))
        case .maskingTape:
            ctx.fill(Path(roundedRect: CGRect(x: 8.5, y: 4.5, width: 11, height: 10.3), cornerRadius: 2), with: .color(ink.opacity(0.85)))
            ctx.stroke(seg((9.5, 12), (18.5, 6.5)), with: .color(Color.white.opacity(0.65)), lineWidth: 1.2)
        case .eraser:
            let tip = Path(roundedRect: CGRect(x: 7.5, y: 3.2, width: 13, height: 11.6), cornerRadius: 3.5)
            ctx.fill(tip, with: .color(Color(red: 0.96, green: 0.68, blue: 0.74)))
            ctx.stroke(tip, with: .color(Color.black.opacity(0.18)), lineWidth: 0.7)
        case .lasso:
            ctx.stroke(Path(ellipseIn: CGRect(x: 8.5, y: 3.5, width: 11, height: 10)), with: .color(metal), style: StrokeStyle(lineWidth: 1.5, dash: [2.2, 1.8]))
        case .ruler:
            ctx.fill(Path(roundedRect: CGRect(x: 9.5, y: 3.2, width: 9, height: 11.6), cornerRadius: 1.5), with: .color(metal.opacity(0.85)))
            for y in [5.5, 8.5, 11.5] { ctx.stroke(seg((9.5, y), (13.5, y)), with: .color(Color.white.opacity(0.85)), lineWidth: 0.9) }
        case .ballpoint:
            ctx.fill(poly([(14, 3), (19.2, 14.8), (8.8, 14.8)]), with: .color(metal))
            ctx.fill(Path(ellipseIn: CGRect(x: 12.6, y: 2, width: 2.8, height: 2.8)), with: .color(ink))
        }
    }

    // Layer 5: Pattern / texture / eraser-mode mini badge.
    private nonisolated static func drawPatternBadge(_ ctx: inout GraphicsContext, spec: PenBarrelSpec) {
        let fg = spec.isDark ? Color.white.opacity(0.82) : Color.black.opacity(0.65)
        switch spec.kind {
        case .eraser:
            switch spec.eraserMode ?? .stroke {
            case .stroke: ctx.fill(Path(roundedRect: CGRect(x: 9.5, y: 36, width: 9, height: 3.2), cornerRadius: 1.5), with: .color(fg))
            case .precision:
                ctx.fill(Path(roundedRect: CGRect(x: 9.5, y: 36, width: 3.6, height: 3.2), cornerRadius: 1), with: .color(fg))
                ctx.fill(Path(roundedRect: CGRect(x: 14.9, y: 36, width: 3.6, height: 3.2), cornerRadius: 1), with: .color(fg))
            case .lasso: ctx.stroke(Path(ellipseIn: CGRect(x: 10, y: 34.5, width: 8, height: 6)), with: .color(fg), style: StrokeStyle(lineWidth: 1.2, dash: [2, 1.5]))
            }
        case .technical, .dashed:
            let style = spec.linePattern == 1 ? StrokeStyle(lineWidth: 1.5, lineCap: .round, dash: [0.5, 2.5])
                : ((spec.linePattern >= 2 || spec.kind == .dashed) ? StrokeStyle(lineWidth: 1.4, dash: [3, 2]) : StrokeStyle(lineWidth: 1.4))
            ctx.stroke(seg((9, 38), (19, 38)), with: .color(fg), style: style)
        case .maskingTape:
            for y in [34.0, 37.5, 41.0] { ctx.stroke(seg((9.5, y + 2), (18.5, y - 1)), with: .color(fg), lineWidth: 1.0) }
        default:
            let d = 3.2 + min(max(Double(spec.baseWidthPt) / 18.0, 0.2), 1.0) * 5.6
            ctx.fill(Path(ellipseIn: CGRect(x: 14 - d * 0.5, y: 38 - d * 0.5, width: d, height: d)), with: .color(fg))
        }
    }

    private nonisolated static func poly(_ pts: [(CGFloat, CGFloat)]) -> Path {
        var p = Path(); guard let f = pts.first else { return p }
        p.move(to: CGPoint(x: f.0, y: f.1)); for pt in pts.dropFirst() { p.addLine(to: CGPoint(x: pt.0, y: pt.1)) }; p.closeSubpath(); return p
    }
    private nonisolated static func seg(_ a: (CGFloat, CGFloat), _ b: (CGFloat, CGFloat)) -> Path {
        var p = Path(); p.move(to: CGPoint(x: a.0, y: a.1)); p.addLine(to: CGPoint(x: b.0, y: b.1)); return p
    }
}
