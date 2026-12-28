import SwiftUI
import UIKit
import XCTest
@testable import InkForgeApp

@MainActor
final class ToolbarTests: XCTestCase {
    private func editorItems(includeFuture: Bool = false) -> [ToolbarItemSpec] {
        var specs: [(String, String, String, Bool)] = [("back", "Back", "chevron.backward", true), ("paper", "Paper", "doc.plaintext", true), ("undo", "Undo", "arrow.uturn.backward", true), ("redo", "Redo", "arrow.uturn.forward", false)]
        if includeFuture {
            specs += [("sidebar", "Sidebar", "sidebar.leading", true), ("search", "Search", "magnifyingglass", true), ("appearance", "Appearance", "sun.max", true), ("audio", "Audio", "waveform", true), ("share", "Share", "square.and.arrow.up", true), ("ruler", "Ruler", "ruler", true)]
        }
        return specs.map { ToolbarItemSpec(id: $0.0, title: $0.1, systemImage: $0.2, isEnabled: $0.3, action: {}) }
    }

    private func full16SlotPenCase() -> PenCaseModel {
        let model = PenCaseModel()
        for kind in [PenSlotKind.pencil, .technical, .calligraphy, .watercolor, .dashed, .laser, .maskingTape, .ruler, .fountain, .ballpoint, .highlighter] { _ = model.addSlot(kind: kind) }
        return model
    }

    func testRustDefaultsAndCorruptedPayloadSanitization() {
        let model = ToolbarModel()
        XCTAssertTrue(ToolbarModel.validate(model.payload).isEmpty)
        XCTAssertEqual(model.style, .floating)
        XCTAssertEqual(model.dockEdge, .trailing)
        XCTAssertFalse(model.isPenCaseCollapsed)
        XCTAssertTrue(model.isQuickExtensionExpanded)
        XCTAssertEqual(model.leadingToolIDs, ["back", "sidebar", "undo", "redo"])
        XCTAssertEqual(model.trailingToolIDs, ["appearance", "search", "audio", "share"])
        XCTAssertEqual(model.hiddenToolIDs, ["ruler", "laser"])
        XCTAssertEqual(model.payload.sidebar_width_pt, 300.0, accuracy: 1e-4)

        let corrupted = ToolbarLayoutPayload(schema_version: 0, style: "badStyle", pen_case_dock_edge: "diagonal", leading_tool_ids: ["", "undo", "undo", "  "], trailing_tool_ids: ["undo", "share", "share"], hidden_tool_ids: ["back", "share", "ruler", "ruler"], sidebar_edge: "center", sidebar_width_pt: .nan, sidebar_presentation: "popup")
        XCTAssertFalse(ToolbarModel.validate(corrupted).isEmpty)
        let repaired = ToolbarModel(payload: corrupted)
        XCTAssertTrue(ToolbarModel.validate(repaired.payload).isEmpty)
        XCTAssertEqual(repaired.style, .floating)
        XCTAssertEqual(repaired.dockEdge, .trailing)
        XCTAssertEqual(repaired.leadingToolIDs, ["back", "undo"])
        XCTAssertEqual(repaired.trailingToolIDs, ["share"])
        XCTAssertEqual(repaired.hiddenToolIDs, ["ruler"])
        XCTAssertEqual(repaired.payload.sidebar_width_pt, 300.0, accuracy: 1e-4)
    }

    func testUnknownIDsPreservedBackPinnedAndEmptyPayload() {
        let items = editorItems()
        let ids = items.map(\.id)
        let model = ToolbarModel()
        let resolved = model.resolvedBlocks(from: items)
        XCTAssertEqual(resolved.leading.map(\.id), ["back", "undo", "redo"])
        XCTAssertEqual(resolved.trailing.map(\.id), ["paper"])
        XCTAssertTrue(resolved.hidden.isEmpty)

        XCTAssertFalse(model.canHideItem(id: "back"))
        XCTAssertFalse(model.hideItem(id: "back"))
        XCTAssertFalse(model.moveItem(id: "back", to: .hidden, availableIDs: ids))
        XCTAssertTrue(model.moveItemWithinBlock(id: "redo", block: .leading, offset: -1, availableIDs: ids))
        XCTAssertEqual(model.leadingToolIDs, ["back", "sidebar", "redo", "undo"])
        XCTAssertTrue(model.hideItem(id: "undo"))
        XCTAssertEqual(model.leadingToolIDs, ["back", "sidebar", "redo"])
        XCTAssertEqual(model.hiddenToolIDs, ["ruler", "laser", "undo"])
        XCTAssertTrue(model.moveItem(id: "paper", to: .leading, at: 1, availableIDs: ids))
        XCTAssertEqual(model.leadingToolIDs, ["back", "sidebar", "paper", "redo"])
        XCTAssertEqual(model.trailingToolIDs, ["appearance", "search", "audio", "share"])
        model.swapLeadingAndTrailing(availableIDs: ids)
        XCTAssertEqual(model.leadingToolIDs, ["appearance", "search", "audio", "share"])
        XCTAssertEqual(model.trailingToolIDs, ["back", "sidebar", "paper", "redo"])
        XCTAssertTrue(model.showItem(id: "undo", in: .leading, availableIDs: ids))
        XCTAssertTrue(ToolbarModel.validate(model.payload).isEmpty)

        let empty = ToolbarModel(payload: ToolbarLayoutPayload(leading_tool_ids: [], trailing_tool_ids: [], hidden_tool_ids: []))
        let emptyResolved = empty.resolvedBlocks(from: items)
        XCTAssertTrue(emptyResolved.leading.isEmpty)
        XCTAssertEqual(emptyResolved.trailing.map(\.id), ["back", "paper", "undo", "redo"])
        XCTAssertTrue(emptyResolved.hidden.isEmpty)
    }

    func testSingleOnChangeStyleSwitchPreservesPenAndReset() {
        var emitted: [ToolbarLayoutPayload] = []
        let model = ToolbarModel { emitted.append($0) }
        let penCase = PenCaseModel()
        XCTAssertTrue(penCase.selectSlot(id: "slot-highlighter-yellow"))
        model.setStyle(.floating)
        XCTAssertEqual(emitted.count, 0)
        model.toggleStyle()
        XCTAssertEqual(model.style, .topSticky)
        XCTAssertEqual(penCase.activeSlot.slot_id, "slot-highlighter-yellow")
        model.setDockEdge(.bottom)
        model.setPenCaseCollapsed(true)
        model.toggleQuickExtension()
        model.resetToDefaults()
        XCTAssertEqual(model.payload, ToolbarModel.defaultPayload())
        XCTAssertEqual(emitted.count, 5)
        for payload in emitted { XCTAssertTrue(ToolbarModel.validate(payload).isEmpty) }
    }

    func testDockingGeometryNearestEdgeAndClamping() {
        let safe = CGRect(x: 0, y: 24, width: 1024, height: 744)
        XCTAssertEqual(ToolbarDockingGeometry.nearestEdge(for: CGPoint(x: 512, y: 60), in: safe), .top)
        XCTAssertEqual(ToolbarDockingGeometry.nearestEdge(for: CGPoint(x: 512, y: 740), in: safe), .bottom)
        XCTAssertEqual(ToolbarDockingGeometry.nearestEdge(for: CGPoint(x: 40, y: 400), in: safe), .leading)
        XCTAssertEqual(ToolbarDockingGeometry.nearestEdge(for: CGPoint(x: 990, y: 400), in: safe), .trailing)
        XCTAssertNil(ToolbarDockingGeometry.nearestEdge(for: CGPoint(x: 512, y: 400), in: safe))
        XCTAssertEqual(ToolbarDockingGeometry.nearestEdge(for: CGPoint(x: 990, y: 400), in: safe, isRightToLeft: true), .leading)
        XCTAssertEqual(ToolbarDockingGeometry.nearestEdge(for: CGPoint(x: 40, y: 400), in: safe, isRightToLeft: true), .trailing)

        let size = CGSize(width: 240, height: 68)
        let clamped = ToolbarDockingGeometry.clampedCenter(CGPoint(x: -500, y: 9999), itemSize: size, in: safe)
        XCTAssertGreaterThanOrEqual(clamped.x - size.width * 0.5, safe.minX + 12 - 0.01)
        XCTAssertLessThanOrEqual(clamped.y + size.height * 0.5, safe.maxY - 12 + 0.01)
        let nanSafe = ToolbarDockingGeometry.clampedCenter(CGPoint(x: CGFloat.nan, y: CGFloat.infinity), itemSize: size, in: safe)
        XCTAssertEqual(nanSafe.x, safe.midX, accuracy: 0.01)
        XCTAssertEqual(nanSafe.y, safe.midY, accuracy: 0.01)
        for edge in DockEdge.allCases {
            let c = ToolbarDockingGeometry.dockedCenter(for: edge, itemSize: size, in: safe, topClearance: 72)
            XCTAssertGreaterThanOrEqual(c.x - size.width * 0.5, safe.minX + 12 - 0.01)
            XCTAssertLessThanOrEqual(c.x + size.width * 0.5, safe.maxX - 12 + 0.01)
            XCTAssertGreaterThanOrEqual(c.y - size.height * 0.5, safe.minY + 84 - 0.01)
            XCTAssertLessThanOrEqual(c.y + size.height * 0.5, safe.maxY - 12 + 0.01)
        }
    }

    func testOverflowLayoutNarrowDuplicatesAndPinnedBack() {
        let wide = ToolbarOverflowLayout.plan(leadingIDs: ["back", "undo", "redo"], trailingIDs: ["appearance", "search", "share"], hiddenIDs: ["ruler"], availableWidth: 600)
        XCTAssertEqual(wide, ToolbarBarLayoutPlan(visibleLeadingIDs: ["back", "undo", "redo"], visibleTrailingIDs: ["appearance", "search", "share"], overflowIDs: ["ruler"]))
        let tight = ToolbarOverflowLayout.plan(leadingIDs: ["back", "undo", "undo", "redo"], trailingIDs: ["undo", "appearance", "share"], hiddenIDs: ["back", "ruler"], availableWidth: 140)
        XCTAssertEqual(tight, ToolbarBarLayoutPlan(visibleLeadingIDs: ["back", "undo", "redo"], visibleTrailingIDs: [], overflowIDs: ["appearance", "share", "ruler"]))
        let ultraNarrow = ToolbarOverflowLayout.plan(leadingIDs: ["back", "undo", "redo"], trailingIDs: ["paper"], hiddenIDs: [], availableWidth: 20)
        XCTAssertEqual(ultraNarrow, ToolbarBarLayoutPlan(visibleLeadingIDs: ["back"], visibleTrailingIDs: [], overflowIDs: ["undo", "redo", "paper"]))
        XCTAssertEqual(ToolbarOverflowLayout.plan(leadingIDs: [], trailingIDs: [], hiddenIDs: [], availableWidth: 300), ToolbarBarLayoutPlan(visibleLeadingIDs: [], visibleTrailingIDs: [], overflowIDs: []))
    }

    func testTouchesAndCompactLayoutAcrossStylesEdgesAndNarrow16Slots() throws {
        let items = editorItems()
        for edge in DockEdge.allCases {
            try assertFloatingEdge(edge: edge, penCase: PenCaseModel(), items: items, size: CGSize(width: 1024, height: 768), checkHitTest: true)
            try assertFloatingEdge(edge: edge, penCase: full16SlotPenCase(), items: items, size: CGSize(width: 375, height: 768), checkHitTest: false)
        }
        try assertStickyTouchRouting(items: items)
    }

    private func assertFloatingEdge(edge: DockEdge, penCase: PenCaseModel, items: [ToolbarItemSpec], size: CGSize, checkHitTest: Bool) throws {
        let tm = ToolbarModel()
        tm.setStyle(.floating)
        tm.setDockEdge(edge)
        let probeBox = HitProbeBox()
        let frameBox = BarFramesBox()
        let view = EditorToolbarHostView(toolbarModel: tm, penCaseModel: penCase, availableItems: items) { CanvasHitProbeView(box: probeBox).ignoresSafeArea() }
            .onPreferenceChange(ToolbarBarFramesKey.self) { frameBox.frames = $0 }
        let (window, host) = makeWindowHost(view: view, size: size, style: .light)
        defer { dismiss(window) }
        let probe = try XCTUnwrap(probeBox.view)
        let local = frameBox.frames.mapValues { host.view.convert($0, from: nil) }
        let keys = ["floating.functionBar", "floating.penCase", "floating.quickStrip", "floating.dragHandle", "floating.quickToggle"]
        let rects = try keys.map { try XCTUnwrap(local[$0], "Missing \($0) on \(edge.rawValue)") }
        let safeBounds = host.view.bounds.inset(by: host.view.safeAreaInsets)
        let insetBounds = safeBounds.insetBy(dx: 11, dy: 11)
        for (k, r) in zip(keys, rects) { XCTAssertTrue(insetBounds.contains(r), "\(k) \(r) must stay 12pt inside safe area \(safeBounds) on \(edge.rawValue) at \(size)") }

        let penCaseRect = rects[1], stripRect = rects[2], handleRect = rects[3], toggleRect = rects[4]
        if edge.orientation == .horizontal {
            XCTAssertLessThanOrEqual(abs(penCaseRect.minX - handleRect.maxX), 9.0, "Handle must hug pen case on \(edge.rawValue)")
            XCTAssertLessThanOrEqual(abs(toggleRect.minX - penCaseRect.maxX), 9.0, "Toggle must hug pen case on \(edge.rawValue)")
            let vGap = edge == .top ? stripRect.minY - penCaseRect.maxY : penCaseRect.minY - stripRect.maxY
            XCTAssertLessThanOrEqual(abs(vGap), 11.0, "Quick strip must hug pen case on \(edge.rawValue)")
        } else {
            XCTAssertLessThanOrEqual(abs(penCaseRect.minY - handleRect.maxY), 9.0, "Handle must hug pen case on \(edge.rawValue)")
            XCTAssertLessThanOrEqual(abs(toggleRect.minY - penCaseRect.maxY), 9.0, "Toggle must hug pen case on \(edge.rawValue)")
            let hGap = edge == .leading ? stripRect.minX - penCaseRect.maxX : penCaseRect.minX - stripRect.maxX
            XCTAssertLessThanOrEqual(abs(hGap), 11.0, "Quick strip must hug pen case on \(edge.rawValue)")
            XCTAssertLessThanOrEqual(stripRect.width, 325.0, "Side quick strip must stay <= 320pt on \(edge.rawValue)")
        }

        guard checkHitTest else { return }
        assertBarHitsAndPassThrough(bars: Array(zip(keys, rects)), hostView: host.view, probe: probe, context: "floating.\(edge.rawValue)")
        if edge.orientation == .vertical {
            for pt in [CGPoint(x: stripRect.midX, y: stripRect.minY - 10), CGPoint(x: stripRect.midX, y: stripRect.maxY + 10)] {
                let hit = host.view.hitTest(pt, with: nil)
                XCTAssertTrue(hit === probe || hit?.isDescendant(of: probe) == true, "Empty side area \(pt) must hit canvas on \(edge.rawValue)")
            }
        }
    }

    private func assertStickyTouchRouting(items: [ToolbarItemSpec]) throws {
        let tm = ToolbarModel()
        tm.setStyle(.topSticky)
        let probeBox = HitProbeBox()
        let frameBox = BarFramesBox()
        let view = EditorToolbarHostView(toolbarModel: tm, penCaseModel: PenCaseModel(), availableItems: items) { CanvasHitProbeView(box: probeBox).ignoresSafeArea() }
            .onPreferenceChange(ToolbarBarFramesKey.self) { frameBox.frames = $0 }
        let (window, host) = makeWindowHost(view: view, size: CGSize(width: 1024, height: 768), style: .light)
        defer { dismiss(window) }
        let probe = try XCTUnwrap(probeBox.view)
        let local = frameBox.frames.mapValues { host.view.convert($0, from: nil) }
        let topBar = try XCTUnwrap(local["sticky.topBar"])
        let strip = try XCTUnwrap(local["sticky.quickStrip"])
        assertBarHitsAndPassThrough(bars: [("sticky.topBar", topBar), ("sticky.quickStrip", strip)], hostView: host.view, probe: probe, context: "topSticky")
    }

    private func assertBarHitsAndPassThrough(bars: [(String, CGRect)], hostView: UIView, probe: UIView, context: String) {
        let allRects = bars.map(\.1)
        let validBounds = hostView.bounds.inset(by: hostView.safeAreaInsets).insetBy(dx: 2, dy: 2)
        for (name, rect) in bars {
            XCTAssertFalse(hostView.hitTest(CGPoint(x: rect.midX, y: rect.midY), with: nil) === probe, "\(name) center in \(context) must intercept touches")
            var probes = [CGPoint(x: rect.minX - 8, y: rect.midY), CGPoint(x: rect.maxX + 8, y: rect.midY), CGPoint(x: rect.midX, y: rect.minY - 8), CGPoint(x: rect.midX, y: rect.maxY + 8)]
            if name == "sticky.topBar" { probes += [CGPoint(x: rect.minX + 40, y: rect.maxY + 8), CGPoint(x: rect.maxX - 40, y: rect.maxY + 8)] }
            var testedOutside = 0
            for pt in probes where validBounds.contains(pt) && allRects.allSatisfy({ !$0.insetBy(dx: -2, dy: -2).contains(pt) }) {
                testedOutside += 1
                let hit = hostView.hitTest(pt, with: nil)
                XCTAssertTrue(hit === probe || hit?.isDescendant(of: probe) == true, "Point \(pt) beside \(name) in \(context) must reach canvas")
            }
            XCTAssertGreaterThan(testedOutside, 0, "Expected at least one outside point beside \(name) in \(context)")
        }
    }

    func testVisualScreenshotsOverFakePage() throws {
        let items = editorItems()
        let full = editorItems(includeFuture: true)
        for edge in DockEdge.allCases {
            let tm = ToolbarModel()
            tm.setDockEdge(edge)
            let dark = edge == .leading
            try captureHost(tm, items: items, dark: dark, name: "toolbar-floating-\(edge.rawValue)-\(dark ? "dark" : "light")")
        }
        let bottomNarrow = ToolbarModel()
        bottomNarrow.setDockEdge(.bottom)
        try captureHost(bottomNarrow, penCase: full16SlotPenCase(), items: items, size: CGSize(width: 375, height: 768), name: "toolbar-floating-bottom-375-16slots-light")
        let collapsed = ToolbarModel()
        collapsed.setPenCaseCollapsed(true)
        try captureHost(collapsed, items: items, name: "toolbar-floating-collapsed-light")
        let sticky = ToolbarModel()
        sticky.setStyle(.topSticky)
        try captureHost(sticky, items: full, name: "toolbar-sticky-wide-light")
        try captureHost(sticky, items: full, size: CGSize(width: 375, height: 768), dark: true, name: "toolbar-sticky-narrow-375-dark")
        let sheetTM = ToolbarModel()
        _ = sheetTM.hideItem(id: "redo")
        try capture(ToolbarCustomizationSheet(model: sheetTM, availableItems: full, onDismiss: {}).environment(\.dynamicTypeSize, .accessibility2), size: CGSize(width: 460, height: 980), style: .light, name: "toolbar-customization-sheet-accessibility")
    }

    private func captureHost(_ tm: ToolbarModel, penCase: PenCaseModel = PenCaseModel(), items: [ToolbarItemSpec], size: CGSize = CGSize(width: 1024, height: 768), dark: Bool = false, name: String) throws {
        try capture(EditorToolbarHostView(toolbarModel: tm, penCaseModel: penCase, availableItems: items) { FakePage(isDark: dark) }, size: size, style: dark ? .dark : .light, name: name)
    }

    private func makeWindowHost<V: View>(view: V, size: CGSize, style: UIUserInterfaceStyle) -> (UIWindow, UIHostingController<AnyView>) {
        let bg = style == .dark ? InkTheme.paperSmartDark.uiColor : InkTheme.paperPureWhite.uiColor
        let wrapped = AnyView(view.frame(maxWidth: .infinity, maxHeight: .infinity).background(Color(uiColor: bg).ignoresSafeArea()).environment(\.colorScheme, style == .dark ? .dark : .light))
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        let window = scene.map { UIWindow(windowScene: $0) } ?? UIWindow(frame: CGRect(origin: .zero, size: size))
        window.frame = CGRect(origin: .zero, size: size)
        window.overrideUserInterfaceStyle = style
        window.backgroundColor = bg
        let host = UIHostingController(rootView: wrapped)
        host.view.frame = window.bounds
        host.view.backgroundColor = bg
        window.rootViewController = host
        window.isHidden = false
        host.view.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.12))
        host.view.layoutIfNeeded()
        return (window, host)
    }

    private func capture<V: View>(_ view: V, size: CGSize, style: UIUserInterfaceStyle, name: String) throws {
        let (window, host) = makeWindowHost(view: view, size: size, style: style)
        let image = UIGraphicsImageRenderer(bounds: host.view.bounds).image { ctx in
            if !host.view.drawHierarchy(in: host.view.bounds, afterScreenUpdates: true) { host.view.layer.render(in: ctx.cgContext) }
        }
        dismiss(window)
        XCTAssertTrue(try hasVisibleContent(image), "\(name) snapshot must not be blank")
        let att = XCTAttachment(image: image)
        att.name = name
        att.lifetime = .keepAlways
        XCTContext.runActivity(named: name) { $0.add(att) }
    }

    private func dismiss(_ window: UIWindow) {
        window.isHidden = true
        window.rootViewController = nil
    }

    private func hasVisibleContent(_ image: UIImage) throws -> Bool {
        let cg = try XCTUnwrap(image.cgImage)
        var bytes = [UInt8](repeating: 0, count: cg.width * cg.height * 4)
        guard let ctx = CGContext(data: &bytes, width: cg.width, height: cg.height, bitsPerComponent: 8, bytesPerRow: cg.width * 4, space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return false }
        ctx.draw(cg, in: CGRect(x: 0, y: 0, width: cg.width, height: cg.height))
        let r0 = bytes[0], g0 = bytes[1], b0 = bytes[2]
        return stride(from: 4, to: bytes.count, by: 64).contains { bytes[$0] != r0 || bytes[$0 + 1] != g0 || bytes[$0 + 2] != b0 }
    }
}

@MainActor private final class HitProbeBox { weak var view: UIView? }
@MainActor private final class BarFramesBox { var frames: [String: CGRect] = [:] }

private struct CanvasHitProbeView: UIViewRepresentable {
    let box: HitProbeBox
    func makeUIView(context: Context) -> UIView {
        let view = UIView()
        view.backgroundColor = .clear
        view.isUserInteractionEnabled = true
        box.view = view
        return view
    }
    func updateUIView(_ uiView: UIView, context: Context) { box.view = uiView }
}

private struct FakePage: View {
    let isDark: Bool
    var body: some View {
        ZStack {
            isDark ? InkTheme.paperSmartDark.color : InkTheme.paperWarmCream.color
            Canvas { ctx, size in
                let rule = (isDark ? Color.white : Color.blue).opacity(isDark ? 0.10 : 0.14)
                for y in stride(from: CGFloat(120), to: size.height - 40, by: 34) {
                    var line = Path()
                    line.move(to: CGPoint(x: 48, y: y))
                    line.addLine(to: CGPoint(x: size.width - 48, y: y))
                    ctx.stroke(line, with: .color(rule), lineWidth: 1)
                }
                var stroke = Path()
                stroke.move(to: CGPoint(x: 110, y: 290))
                stroke.addCurve(to: CGPoint(x: min(size.width - 90, 480), y: 260), control1: CGPoint(x: 210, y: 210), control2: CGPoint(x: 310, y: 340))
                ctx.stroke(stroke, with: .color(isDark ? Color.white.opacity(0.85) : InkTheme.accentPrimary()), style: StrokeStyle(lineWidth: 3, lineCap: .round))
            }
        }
        .ignoresSafeArea()
    }
}
