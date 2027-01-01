import XCTest
@testable import InkForgeApp

final class PageLayoutTests: XCTestCase {
    func testSmallPagesNeverOverrunLivePageBudget() {
        let sizes = (0..<1000).map { CGSize(width: 1 + $0 % 200, height: 1 + $0 % 280) }
        let viewport = CGSize(width: 1366, height: 1024)
        for mode in [ViewportMode.verticalContinuous, .horizontalContinuous] {
            let layout = PageLayoutEngine(sizes: sizes, mode: mode, selected: 0, rtl: true, viewport: viewport)
            let width = viewport.width / layout.minimumZoom
            let height = viewport.height / layout.minimumZoom
            for frame in layout.frames {
                let rect = CGRect(x: frame.maxX - width, y: frame.maxY - height, width: width, height: height)
                XCTAssertLessThanOrEqual(layout.visiblePages(in: rect).count, PageLayoutEngine.pageLimit)
            }
        }
    }

    func testPageLayoutBinarySearchMatchesBruteForce() {
        let sizes = (0..<1000).map { CGSize(width: 240 + $0 % 311, height: 300 + $0 % 509) }
        for mode in ViewportMode.allCases {
            for rtl in [false, true] {
                let layout = PageLayoutEngine(sizes: sizes, mode: mode, selected: 456, rtl: rtl)
                for i in stride(from: 0, to: 1000, by: 7) {
                    let page = layout.frames[i]
                    let rect = CGRect(x: page.midX - 400, y: page.midY - 600, width: 800, height: 1200)
                    let matches = sizes.indices.filter {
                        (mode != .singlePage || $0 == 456) && layout.frames[$0].intersects(rect)
                    }
                    XCTAssertEqual(layout.visiblePages(in: rect).sorted(), matches)
                }
                let empty = CGRect(x: -100, y: -100, width: 10, height: 10)
                XCTAssertTrue(layout.visiblePages(in: empty).isEmpty)
            }
        }
    }
}
