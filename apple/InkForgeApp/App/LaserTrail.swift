import Foundation
import InkCoreFFI
import QuartzCore
import simd

/// A five-second, 240 Hz history. Only the live canvas reads it.
@MainActor
final class LaserTrail {
    private struct Sample {
        var position: SIMD2<Float> = .zero
        var time: CFTimeInterval = 0
    }

    private var samples = Array(repeating: Sample(), count: 1201)
    private var first = 0
    private var count = 0
    private var tail = false
    private var duration: CFTimeInterval = 1.5
    private var radius: Float = 4
    private var color = InkPackedColor.unpack(0)
    private var opacity = 1.0
    private var lifted: CFTimeInterval?

    var isVisible: Bool { count > 0 }

    func begin(brush: BrushConfigC, fade: CFTimeInterval) {
        clear()
        tail = brush.flags & SlotBrush.FlagBit.laserTail != 0
        duration = min(max(fade, 0.5), 5)
        radius = min(max(brush.base_width, 2), 14)
        color = InkPackedColor.unpack(brush.rgba_packed)
        opacity = Double(brush.opacity)
    }

    func append(_ batch: UnsafeBufferPointer<RawTouchSample>) {
        let now = CACurrentMediaTime()
        for sample in batch where sample.x.isFinite && sample.y.isFinite {
            if !tail { count = 0 }
            if count == samples.count {
                first = (first + 1) % samples.count
                count -= 1
            }
            let index = (first + count) % samples.count
            samples[index] = Sample(position: SIMD2(sample.x, sample.y), time: now)
            count += 1
        }
    }

    func lift() { lifted = CACurrentMediaTime() }

    func clear() {
        count = 0
        first = 0
        lifted = nil
    }

    func expired(at time: CFTimeInterval) -> Bool {
        guard let lifted else { return false }
        return time - lifted >= duration
    }

    /// A tapered ribbon and a round head. The shader interpolates distance to the hot core.
    func draw(at time: CFTimeInterval, into ring: TripleBufferRing<InkRibbonVertex>) -> LiveInk? {
        let sides = 20
        guard count > 0, (count - 1) * 6 + sides * 3 <= ring.capacityPerSlot else { return nil }
        let vertices = ring.activeRawPointer()
        var written = 0
        func emit(_ point: SIMD2<Float>, _ edge: Float, _ rgba: UInt32) {
            vertices[written] = InkRibbonVertex(
                pos: (point.x, point.y), rgba_packed: rgba, edge_dist: edge, arc_length: 0, flags: 0
            )
            written += 1
        }
        func packed(_ alpha: Double) -> UInt32 {
            InkPackedColor.pack(red: color.red, green: color.green, blue: color.blue, alpha: alpha * opacity)
        }
        while count > 1, time - samples[first].time >= duration {
            first = (first + 1) % samples.count
            count -= 1
        }
        var previous = samples[first].position
        var previousAlpha = 0.0
        for i in 0..<count {
            let sample = samples[(first + i) % samples.count]
            let position = sample.position
            let age = i == count - 1 ? time - (lifted ?? time) : time - sample.time
            let alpha = min(1, max(0, 1 - age / duration))
            let delta = position - previous
            if simd_length_squared(delta) > 0.0001 {
                let normal = simd_normalize(SIMD2(-delta.y, delta.x)) * radius
                let start = normal * Float(previousAlpha)
                let end = normal * Float(alpha)
                let from = packed(previousAlpha)
                let to = packed(alpha)
                emit(previous + start, 1, from)
                emit(previous - start, -1, from)
                emit(position + end, 1, to)
                emit(position + end, 1, to)
                emit(previous - start, -1, from)
                emit(position - end, -1, to)
            }
            previous = position
            previousAlpha = alpha
        }
        let head = packed(previousAlpha)
        var point = previous + SIMD2(radius, 0)
        for i in 1...sides {
            let angle = 2 * Float.pi * Float(i) / Float(sides)
            let next = previous + SIMD2(cos(angle), sin(angle)) * radius
            emit(previous, 0, head)
            emit(point, 1, head)
            emit(next, 1, head)
            point = next
        }
        return LiveInk(content: .ribbon(vertexCount: written), buffer: ring.activeBuffer, isLaser: true)
    }
}
