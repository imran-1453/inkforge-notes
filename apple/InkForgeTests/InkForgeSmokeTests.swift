import InkColdBridge
import InkCoreFFI
import XCTest

final class InkForgeSmokeTests: XCTestCase {
    func testHotAndColdAbiVersionsMatch() {
        XCTAssertEqual(ink_core_abi_version(), coldPathAbiVersion())
        XCTAssertGreaterThanOrEqual(coldPathFormatVersion(), 2)
    }
}
