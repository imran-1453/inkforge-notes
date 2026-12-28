import SwiftUI
import UIKit
import XCTest
@testable import InkForgeApp

@MainActor
final class PaperTemplateTests: XCTestCase {
    func testContractJSONRoundTrip() throws {
        let json = """
        {"schemaVersion":1,"id":"ruled","style":"ruled","paperSize":{"kind":"custom","width_pt":500,"height_pt":700},"orientation":"portrait","backgroundRgba":4294967295,"primaryLineRgba":3520453631,"accentLineRgba":4014220441,"spacingPt":22.68,"lineWidthPt":0.5,"marginsPt":[24,24,24,24]}
        """
        let template = try PaperTemplate(json: json)
        let result = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(template.json().utf8)) as? [String: Any])
        let expected = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any])
        XCTAssertEqual(Set(result.keys), Set(expected.keys))
        XCTAssertEqual(result["paperSize"] as? NSDictionary, expected["paperSize"] as? NSDictionary)
        XCTAssertEqual(try PaperTemplate(json: template.json()), template)
    }

    func testNewestPreviewWinsAndKeepsPreviousPaperWhileWaiting() async {
        let source = HeldPaperSource()
        let preview = PaperPreviewModel()
        let paper = PaperTemplate.blank
        let first = Task { await preview.load(paper, from: source) }
        await source.waitFor(22.68)
        await source.finish(22.68)
        await first.value

        var older = paper
        older.spacingPt = 20
        var newer = paper
        newer.spacingPt = 30
        let slow = Task { await preview.load(older, from: source) }
        await source.waitFor(20)
        let fast = Task { await preview.load(newer, from: source) }
        await source.waitFor(30)
        XCTAssertEqual(preview.shapes, HeldPaperSource.shapes(22.68))
        await source.finish(30)
        await fast.value
        await source.finish(20)
        await slow.value
        XCTAssertEqual(preview.shapes, HeldPaperSource.shapes(30))
    }

    func testBothApplyActionsUseTheirOwnScope() async throws {
        let actions = PaperActions()
        let sheet = TemplateSwitcherSheet(initialTemplate: .blank, source: RustPaperTemplateSource(), switcher: actions)
        try await sheet.apply(.currentPage, template: .blank)
        try await sheet.apply(.allPages, template: .blank)
        let scopes = await actions.scopes
        XCTAssertEqual(scopes, [.currentPage, .allPages])
    }

    func testCreateAndSwitcherScreenshots() async throws {
        let source = RustPaperTemplateSource()
        let presets = try await source.presets()
        let ruled = try XCTUnwrap(presets.first { $0.style == .ruled })
        let actions = PaperActions()
        for mode in SheetScreenshot.modes {
            let create = CreateNoteDialogView(
                initialTemplate: ruled, source: source, creator: actions, allowsVault: true
            ) { _ in }
            try await SheetScreenshot.attach(create, name: "Create wide", width: 900, mode: mode, to: self)
            try await SheetScreenshot.attach(create, name: "Create narrow", width: 390, mode: mode, to: self)
            let switcher = TemplateSwitcherSheet(initialTemplate: ruled, source: source, switcher: actions)
            try await SheetScreenshot.attach(switcher, name: "Template switcher", width: 680, mode: mode, to: self)
        }
    }
}

private actor HeldPaperSource: PaperTemplateSource {
    private var pending: [Float: CheckedContinuation<[PaperShape], Never>] = [:]
    private var waiting: [Float: CheckedContinuation<Void, Never>] = [:]

    func presets() -> [PaperTemplate] { [.blank] }
    func shapes(for template: PaperTemplate) async -> [PaperShape] {
        await withCheckedContinuation {
            pending[template.spacingPt] = $0
            waiting.removeValue(forKey: template.spacingPt)?.resume()
        }
    }
    func waitFor(_ spacing: Float) async {
        if pending[spacing] == nil { await withCheckedContinuation { waiting[spacing] = $0 } }
    }
    func finish(_ spacing: Float) { pending.removeValue(forKey: spacing)?.resume(returning: Self.shapes(spacing)) }
    static func shapes(_ spacing: Float) -> [PaperShape] { [.fillRect(0, 0, spacing, 100, .max)] }
}

private actor PaperActions: TemplateSwitching, TemplatedNoteCreating {
    private(set) var scopes: [PaperTemplateScope] = []
    func applyTemplate(_ template: PaperTemplate, scope: PaperTemplateScope) { scopes.append(scope) }
    func createNote(title: String, folderID: String?, template: PaperTemplate, inVault: Bool) throws -> WorkspaceNote {
        throw CancellationError()
    }
}

@MainActor
enum SheetScreenshot {
    static let modes: [(String, ColorScheme, DynamicTypeSize)] = [
        ("dark", .dark, .large), ("accessibility", .light, .accessibility5)
    ]

    static func attach(
        _ view: some View, name: String, width: CGFloat,
        mode: (String, ColorScheme, DynamicTypeSize), to test: XCTestCase
    ) async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let frame = CGRect(x: 0, y: 0, width: width, height: 880)
        let window = UIWindow(windowScene: scene)
        window.frame = frame
        window.overrideUserInterfaceStyle = mode.1 == .dark ? .dark : .light
        // Without an app scene the phase would be `background`.
        let host = UIHostingController(rootView: view
            .environment(\.colorScheme, mode.1).environment(\.dynamicTypeSize, mode.2)
            .environment(\.scenePhase, .active))
        window.rootViewController = host
        window.isHidden = false
        defer { window.isHidden = true }
        try await Task.sleep(for: .milliseconds(350))
        let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
            XCTAssertTrue(window.drawHierarchy(in: window.bounds, afterScreenUpdates: true))
        }
        let attachment = XCTAttachment(image: image)
        attachment.name = "\(name) - \(mode.0)"
        attachment.lifetime = .keepAlways
        test.add(attachment)
    }
}
