import SwiftUI

struct PixelEyedropperSampler {
    struct Sample {
        let color: UInt32
        let patch: CGImage
        let patchOffset: CGPoint
    }

    let image: CGImage
    let frame: CGRect
    static let radius = 5

    func sample(at point: CGPoint) -> Sample? {
        guard frame.width > 0, frame.height > 0, frame.width.isFinite, frame.height.isFinite,
              frame.minX.isFinite, frame.minY.isFinite, point.x.isFinite, point.y.isFinite else { return nil }
        let x = pixel(point.x, origin: frame.minX, length: frame.width, count: image.width)
        let y = pixel(point.y, origin: frame.minY, length: frame.height, count: image.height)
        let radius = Self.radius
        let bounds = CGRect(x: 0, y: 0, width: image.width, height: image.height)
        let target = CGRect(x: x - radius, y: y - radius, width: radius * 2 + 1, height: radius * 2 + 1)
        let crop = target.intersection(bounds)
        guard let patch = image.cropping(to: crop),
              let center = patch.cropping(to: CGRect(x: x - Int(crop.minX), y: y - Int(crop.minY), width: 1, height: 1)),
              let color = packedPixel(center) else { return nil }
        return Sample(color: color, patch: patch,
                      patchOffset: CGPoint(x: crop.minX - target.minX, y: crop.minY - target.minY))
    }

    private func pixel(_ coordinate: CGFloat, origin: CGFloat, length: CGFloat, count: Int) -> Int {
        let fraction = min(1, max(0, (coordinate - origin) / length))
        return min(count - 1, Int(fraction * CGFloat(count)))
    }

    private func packedPixel(_ center: CGImage) -> UInt32? {
        guard let space = CGColorSpace(name: CGColorSpace.sRGB) else { return nil }
        let bitmapInfo = CGBitmapInfo.byteOrder32Big.rawValue | CGImageAlphaInfo.premultipliedLast.rawValue
        guard let context = CGContext(data: nil, width: 1, height: 1, bitsPerComponent: 8,
                                      bytesPerRow: 4, space: space, bitmapInfo: bitmapInfo),
              let data = context.data else { return nil }
        context.setBlendMode(.copy)
        context.draw(center, in: CGRect(x: 0, y: 0, width: 1, height: 1))
        let rgba = data.assumingMemoryBound(to: UInt8.self)
        let alpha = Double(rgba[3])
        guard alpha > 0 else { return 0 }
        return InkPackedColor.pack(red: Double(rgba[0]) / alpha, green: Double(rgba[1]) / alpha,
                                   blue: Double(rgba[2]) / alpha, alpha: alpha / 255)
    }
}

public struct PixelEyedropperOverlay: View {
    private let sampler: PixelEyedropperSampler
    private let oldColor: UInt32
    private let onPick: (UInt32) -> Void
    private let onCancel: () -> Void
    /// The loupe shows the screen. The chip and final choice use the document colour.
    private let storedColor: (@Sendable (CGPoint) async -> UInt32?)?
    @State private var location: CGPoint?
    @State private var picking = false
    @State private var resolved: (point: CGPoint, color: UInt32)?

    private struct Request: Equatable {
        let point: CGPoint
        let picking: Bool
    }

    /// The image frame uses the overlay's local coordinate space, with its origin at the top left.
    public init(image: CGImage, imageFrame: CGRect, oldColor: UInt32,
                onPick: @escaping (UInt32) -> Void, onCancel: @escaping () -> Void,
                storedColor: (@Sendable (CGPoint) async -> UInt32?)? = nil) {
        self.storedColor = storedColor
        sampler = PixelEyedropperSampler(image: image, frame: imageFrame)
        self.oldColor = oldColor
        self.onPick = onPick
        self.onCancel = onCancel
    }

    public var body: some View {
        GeometryReader { proxy in
            let point = location ?? CGPoint(x: sampler.frame.midX, y: sampler.frame.midY)
            let sample = sampler.sample(at: point)
            let request = Request(point: point, picking: picking)
            let color = resolved?.point == point ? resolved?.color : sample?.color
            ZStack(alignment: .topLeading) {
                Rectangle().fill(.clear).contentShape(Rectangle())
                    .gesture(DragGesture(minimumDistance: 0)
                        .onChanged { location = $0.location }
                        .onEnded {
                            location = $0.location
                            picking = true
                        })
                    .accessibilityHidden(true)
                if let sample {
                    let x = min(max(point.x, 48), max(48, proxy.size.width - 48))
                    let y = min(max(point.y - 64, 48), max(48, proxy.size.height - 48))
                    loupe(sample).position(x: x, y: y).allowsHitTesting(false).accessibilityHidden(true)
                }
                VStack {
                    HStack {
                        Spacer(minLength: 0)
                        Button(action: onCancel) { Text("Cancel").inkMinimumTapTarget() }
                            .padding(.horizontal, 8).background(InkTheme.surfaceElevated, in: Capsule())
                    }
                    Spacer(minLength: 0)
                    if let color { comparison(color) }
                }
                .padding(12)
            }
            .task(id: request) {
                guard let sample else { return }
                let fraction = CGPoint(
                    x: (point.x - sampler.frame.minX) / sampler.frame.width,
                    y: (point.y - sampler.frame.minY) / sampler.frame.height
                )
                let value = await storedColor?(fraction) ?? sample.color
                guard !Task.isCancelled, request.picking == picking,
                      (location ?? point) == point else { return }
                resolved = (point, value)
                if request.picking { onPick(value) }
            }
        }
        .accessibilityAction(.escape) { onCancel() }
    }

    private func loupe(_ sample: PixelEyedropperSampler.Sample) -> some View {
        let side: CGFloat = 88
        let unit = side / CGFloat(PixelEyedropperSampler.radius * 2 + 1)
        return ZStack(alignment: .topLeading) {
            InkTheme.surfaceGrouped
            Image(decorative: sample.patch, scale: 1).resizable().interpolation(.none)
                .frame(width: CGFloat(sample.patch.width) * unit, height: CGFloat(sample.patch.height) * unit)
                .offset(x: sample.patchOffset.x * unit, y: sample.patchOffset.y * unit)
        }
        .frame(width: side, height: side)
        .clipShape(Circle())
        .overlay { Circle().strokeBorder(InkTheme.surfaceElevated, lineWidth: 5) }
        .overlay {
            Circle().trim(from: 0, to: 0.5).stroke(InkPackedColor.color(from: oldColor), lineWidth: 3).rotationEffect(.degrees(180))
            Circle().trim(from: 0, to: 0.5).stroke(InkPackedColor.color(from: sample.color), lineWidth: 3)
            Image(systemName: "plus").font(.callout.bold()).foregroundStyle(.white).shadow(color: .black, radius: 2)
        }
        .shadow(color: .black.opacity(0.35), radius: 4)
    }

    private func comparison(_ color: UInt32) -> some View {
        let hex = PickerColor(packed: color).hex
        return Button { picking = true } label: {
            ViewThatFits(in: .horizontal) {
                HStack { comparisonLabels(color, hex: hex) }.fixedSize(horizontal: true, vertical: false)
                VStack(alignment: .leading) { comparisonLabels(color, hex: hex) }
            }
            .padding(.horizontal, 12)
            .inkMinimumTapTarget()
            .background(InkTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: 12))
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Use sampled color")
        .accessibilityValue("Previous: \(InkPackedColor.accessibleName(for: oldColor)), sampled: \(hex)")
    }

    private func comparisonLabels(_ color: UInt32, hex: String) -> some View {
        Group {
            Label { Text("Previous") } icon: { PaletteColorChip(color: oldColor) }
            Label { Text(hex).monospacedDigit() } icon: { PaletteColorChip(color: color) }
        }
    }
}
