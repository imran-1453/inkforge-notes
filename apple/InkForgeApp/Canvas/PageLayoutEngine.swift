import CoreGraphics

enum ViewportMode: String, CaseIterable, Sendable {
    case verticalContinuous, horizontalContinuous, singlePage
}

enum ZoomPreset {
    case fitWidth, fitPage, percent(CGFloat)
}

/// World coordinates stay in page points. Frames are indexed in document order,
/// even when the visual order runs from right to left.
struct PageLayoutEngine {
    static let pageLimit = 4
    let frames: [CGRect]
    let size: CGSize
    let mode: ViewportMode
    let selected: Int
    let minimumZoom: CGFloat
    private let reversed: Bool
    private var horizontal: Bool { mode == .horizontalContinuous }

    init(sizes: [CGSize], mode: ViewportMode, selected: Int, rtl: Bool, viewport: CGSize = .zero) {
        self.mode = mode
        self.selected = selected
        let horizontal = mode == .horizontalContinuous
        reversed = horizontal && rtl
        if mode == .singlePage {
            frames = sizes.map { CGRect(origin: .zero, size: $0) }
            size = sizes.indices.contains(selected) ? sizes[selected] : .zero
            minimumZoom = 0.25
            return
        }
        let extent = horizontal ? viewport.width : viewport.height
        let cross = sizes.map { horizontal ? $0.height : $0.width }.max() ?? 0
        let interior = Self.pageLimit - 1
        var result = Array(repeating: CGRect.zero, count: sizes.count)
        var start: CGFloat = 0
        var minimum: CGFloat = 0.25
        // To see five pages, the viewport must span three whole intervening pages
        // plus four gaps. Keep every visible page writable, even in a tall window.
        // Only unusually small pages could exceed the limit even at 800%.
        let gap: CGFloat = 16
        let shortest = (extent / 8 + 1 - gap * CGFloat(Self.pageLimit)) / CGFloat(interior)
        for i in sizes.indices {
            let index = reversed ? sizes.count - 1 - i : i
            let page = sizes[index]
            let origin = horizontal
                ? CGPoint(x: start, y: (cross - page.height) / 2)
                : CGPoint(x: (cross - page.width) / 2, y: start)
            result[index] = CGRect(origin: origin, size: page)
            if i > interior {
                let previous = result[reversed ? index + Self.pageLimit : index - Self.pageLimit]
                let span = start - (horizontal ? previous.maxX : previous.maxY)
                minimum = max(minimum, extent / (span - 1))
            }
            let length = horizontal ? page.width : page.height
            start += (i == sizes.count - 1 ? length : max(length, shortest)) + gap
        }
        frames = result
        let length = max(0, start - gap)
        size = horizontal ? CGSize(width: length, height: cross) : CGSize(width: cross, height: length)
        minimumZoom = min(8, minimum)
    }

    private func index(_ position: Int) -> Int {
        reversed ? frames.count - 1 - position : position
    }

    private func lowerBound(_ isAfter: (CGRect) -> Bool) -> Int {
        var low = 0
        var high = frames.count
        while low < high {
            let mid = (low + high) / 2
            if isAfter(frames[index(mid)]) { high = mid }
            else { low = mid + 1 }
        }
        return low
    }

    func visiblePages(in rect: CGRect) -> [Int] {
        guard !rect.isEmpty else { return [] }
        if mode == .singlePage {
            return frames.indices.contains(selected) && frames[selected].intersects(rect) ? [selected] : []
        }
        var position = lowerBound { horizontal ? $0.maxX >= rect.minX : $0.maxY >= rect.minY }
        var result: [Int] = []
        while position < frames.count {
            let i = index(position)
            let frame = frames[i]
            if horizontal ? frame.minX > rect.maxX : frame.minY > rect.maxY { break }
            if frame.intersects(rect) { result.append(i) }
            position += 1
        }
        return result
    }

    func page(at center: CGPoint) -> Int {
        guard !frames.isEmpty, mode != .singlePage else { return selected }
        let position = lowerBound { horizontal ? $0.maxX + 8 >= center.x : $0.maxY + 8 >= center.y }
        return index(min(position, frames.count - 1))
    }
}
