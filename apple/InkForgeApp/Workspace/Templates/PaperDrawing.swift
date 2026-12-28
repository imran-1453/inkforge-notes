import CoreGraphics

public enum PaperShape: Sendable, Equatable {
    case fillRect(Float, Float, Float, Float, UInt32)
    case line(Float, Float, Float, Float, Float, UInt32)
    case dot(Float, Float, Float, UInt32)
    case strokeRect(Float, Float, Float, Float, Float, UInt32)
}

public enum PaperDrawing {
    public static func pageBounds(_ shapes: [PaperShape]) -> CGRect? {
        guard case let .fillRect(x, y, w, h, _)? = shapes.first else { return nil }
        return rect(x, y, w, h)
    }

    /// The caller sets the page transform. Coordinates and clipping are in page points, y down.
    public static func draw(_ shapes: [PaperShape], in context: CGContext, clippedTo clip: CGRect) {
        guard !clip.isEmpty else { return }
        context.saveGState()
        defer { context.restoreGState() }
        context.clip(to: clip)
        context.setLineCap(.butt)
        context.setLineJoin(.miter)
        for shape in shapes {
            switch shape {
            case let .fillRect(x, y, w, h, rgba):
                let bounds = rect(x, y, w, h)
                guard clip.intersects(bounds) else { continue }
                fill(rgba, in: context)
                context.fill(bounds)
            case let .line(x0, y0, x1, y1, width, rgba):
                let outset = CGFloat(width) / 2
                let bounds = rect(min(x0, x1), min(y0, y1), abs(x1 - x0), abs(y1 - y0))
                guard clip.intersects(bounds.insetBy(dx: -outset, dy: -outset)) else { continue }
                stroke(rgba, width: width, in: context)
                context.beginPath()
                context.move(to: CGPoint(x: CGFloat(x0), y: CGFloat(y0)))
                context.addLine(to: CGPoint(x: CGFloat(x1), y: CGFloat(y1)))
                context.strokePath()
            case let .dot(x, y, radius, rgba):
                let bounds = rect(x - radius, y - radius, radius * 2, radius * 2)
                guard clip.intersects(bounds) else { continue }
                fill(rgba, in: context)
                context.fillEllipse(in: bounds)
            case let .strokeRect(x, y, w, h, width, rgba):
                let bounds = rect(x, y, w, h)
                let outset = CGFloat(width) / 2
                guard clip.intersects(bounds.insetBy(dx: -outset, dy: -outset)) else { continue }
                stroke(rgba, width: width, in: context)
                context.stroke(bounds)
            }
        }
    }

    private static func rect(_ x: Float, _ y: Float, _ w: Float, _ h: Float) -> CGRect {
        CGRect(x: CGFloat(x), y: CGFloat(y), width: CGFloat(w), height: CGFloat(h))
    }

    private static func fill(_ rgba: UInt32, in context: CGContext) {
        context.setFillColor(red: channel(rgba, 24), green: channel(rgba, 16),
                             blue: channel(rgba, 8), alpha: channel(rgba, 0))
    }

    private static func stroke(_ rgba: UInt32, width: Float, in context: CGContext) {
        context.setStrokeColor(red: channel(rgba, 24), green: channel(rgba, 16),
                               blue: channel(rgba, 8), alpha: channel(rgba, 0))
        context.setLineWidth(CGFloat(width))
    }

    private static func channel(_ rgba: UInt32, _ shift: Int) -> CGFloat {
        CGFloat((rgba >> shift) & 255) / 255
    }
}
