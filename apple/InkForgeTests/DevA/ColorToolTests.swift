import InkColdBridge
import SwiftUI
import UIKit
import XCTest
@testable import InkForgeApp

@MainActor
final class ColorToolTests: XCTestCase {
    func testFactoryJSONMatchesRustAndRoundTrips() throws {
        let store = try UiPreferencesStore.openInMemory()
        let raw = try XCTUnwrap(store.getUiPreferenceJson(key: "palette_library"))
        let original = try JSONDecoder().decode(ToolPaletteLibrary.self, from: Data(raw.utf8))
        XCTAssertEqual(original, .factory)
        XCTAssertEqual(ToolPaletteModel().library, original)
        let data = try JSONEncoder().encode(original)
        let json = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        XCTAssertEqual(Set(json.keys), ["schema_version", "active_palette_by_tool", "recent_colors_rgba_packed", "palettes"])
        XCTAssertEqual(try JSONDecoder().decode(ToolPaletteLibrary.self, from: data), original)
        try assertRustAccepts(original)
    }

    func testSwatchEditsAreIsolatedAndHonorCapacity() throws {
        let model = ToolPaletteModel()
        let classic = try XCTUnwrap(model.activePalette(for: .fountain))
        let pastel = try XCTUnwrap(model.activePalette(for: .highlighter))
        let red = InkPackedColor.packBytes(255, 0, 0, 128)
        XCTAssertTrue(model.addColor(red, for: .highlighter))
        let copy = try XCTUnwrap(model.activePalette(for: .highlighter))
        XCTAssertFalse(copy.is_builtin)
        XCTAssertEqual(copy.swatches_rgba_packed, pastel.swatches_rgba_packed + [red])
        XCTAssertEqual(model.activePalette(for: .fountain), classic)
        XCTAssertEqual(model.library.palettes.first { $0.id == pastel.id }, pastel)
        XCTAssertFalse(model.replaceColor(at: -1, with: red, for: .highlighter))
        XCTAssertFalse(model.moveColor(from: 0, to: 50, for: .highlighter))
        XCTAssertTrue(model.moveColor(from: 6, to: 0, for: .highlighter))
        XCTAssertEqual(model.activePalette(for: .highlighter)?.swatches_rgba_packed.first, red)
        XCTAssertTrue(model.replaceColor(at: 0, with: 0, for: .highlighter))
        XCTAssertTrue(model.removeColor(at: 0, for: .highlighter))
        XCTAssertEqual(model.activePalette(for: .highlighter)?.swatches_rgba_packed, pastel.swatches_rgba_packed)
        XCTAssertTrue(model.setActivePalette(id: copy.id, for: .ballpoint))
        XCTAssertTrue(model.removeColor(at: 0, for: .ballpoint))
        XCTAssertNotEqual(model.activePalette(for: .ballpoint)?.id, copy.id)
        XCTAssertEqual(model.activePalette(for: .highlighter)?.id, copy.id)

        let full = try XCTUnwrap(model.createPalette(name: "Full"))
        XCTAssertTrue(model.setActivePalette(id: full, for: .pencil))
        for _ in 0..<50 { XCTAssertTrue(model.addColor(red, for: .pencil)) }
        XCTAssertFalse(model.addColor(0, for: .pencil))
        XCTAssertEqual(model.activePalette(for: .pencil)?.swatches_rgba_packed.count, 50)
        try assertRustAccepts(model.library)
    }

    func testPaletteManagementAndNotifications() throws {
        var updates: [ToolPaletteLibrary] = []
        let model = ToolPaletteModel(onChange: { updates.append($0) })
        let classic = try XCTUnwrap(model.activePalette(for: .fountain))
        XCTAssertFalse(model.renamePalette(id: classic.id, name: "Other"))
        XCTAssertFalse(model.deletePalette(id: classic.id))
        XCTAssertNil(model.createPalette(name: "\t\u{0085} "))
        XCTAssertFalse(model.setActivePalette(id: "missing", for: .fountain))
        let id = try XCTUnwrap(model.copyPalette(id: classic.id))
        XCTAssertEqual(updates.count, 1)
        XCTAssertEqual(model.library.palettes.last?.swatches_rgba_packed, classic.swatches_rgba_packed)
        XCTAssertTrue(model.renamePalette(id: id, name: "  Revision "))
        XCTAssertFalse(model.renamePalette(id: id, name: "Revision"))
        XCTAssertTrue(model.movePalette(id: id, to: 0))
        XCTAssertEqual(model.library.palettes.first?.name, "Revision")
        XCTAssertTrue(model.setActivePalette(id: id, for: .fountain))
        XCTAssertTrue(model.deletePalette(id: id))
        XCTAssertEqual(model.activePalette(for: .fountain), classic)
        XCTAssertEqual(updates.count, 5)
        XCTAssertEqual(updates.last, model.library)
        try assertRustAccepts(model.library)
    }

    func testRecentColorsAndSingleUndo() {
        let model = ToolPaletteModel()
        let black = InkPackedColor.packBytes(0, 0, 0)
        let red = InkPackedColor.packBytes(255, 0, 0)
        for value in 0..<20 {
            model.selectColor(InkPackedColor.packBytes(value, 0, 0), replacing: black, for: .fountain)
        }
        XCTAssertEqual(model.library.recent_colors_rgba_packed,
                       (4..<20).reversed().map { InkPackedColor.packBytes($0, 0, 0) })
        let repeated = InkPackedColor.packBytes(5, 0, 0)
        model.selectColor(repeated, replacing: red, for: .fountain)
        model.selectColor(repeated, replacing: repeated, for: .fountain)
        XCTAssertEqual(model.library.recent_colors_rgba_packed.first, repeated)
        XCTAssertEqual(Set(model.library.recent_colors_rgba_packed).count, 16)
        XCTAssertNil(model.undoColor(for: .highlighter, current: repeated))
        XCTAssertNil(model.undoColor(for: .fountain, current: black))
        XCTAssertEqual(model.undoColor(for: .fountain, current: repeated), red)
        XCTAssertEqual(model.library.recent_colors_rgba_packed.first, red)
        XCTAssertNil(model.undoColor(for: .fountain, current: red))
    }

    func testInvalidLibrariesAndImports() throws {
        var invalid = ToolPaletteLibrary.factory
        invalid.active_palette_by_tool["fountain"] = "missing"
        XCTAssertEqual(ToolPaletteModel(library: invalid).library, .factory)
        invalid = .factory
        invalid.palettes.append(invalid.palettes[0])
        XCTAssertEqual(ToolPaletteModel(library: invalid).library, .factory)
        invalid = .factory
        invalid.schema_version = 0
        XCTAssertEqual(ToolPaletteModel(library: invalid).library, .factory)
        let model = ToolPaletteModel()
        let classic = try XCTUnwrap(model.activePalette(for: .fountain))
        let export = try model.exportPaletteJSON(id: classic.id)
        XCTAssertEqual(try JSONDecoder().decode(NamedColorPalette.self, from: Data(export.utf8)), classic)
        for input in ["{}", "[]", String(repeating: "x", count: 16_385),
                      #"{"palette_id":"x","name":" ","is_builtin":false,"swatches_rgba_packed":[]}"#,
                      #"{"palette_id":"x","name":"X","is_builtin":false,"swatches_rgba_packed":[-1]}"#] {
            XCTAssertThrowsError(try model.importPaletteJSON(input))
        }
        var oversized = classic
        oversized.swatches_rgba_packed = Array(repeating: 0, count: 51)
        let json = try JSONEncoder().encode(oversized)
        XCTAssertThrowsError(try model.importPaletteJSON(String(decoding: json, as: UTF8.self)))
        XCTAssertEqual(model.library, .factory)
        let imported = try model.importPaletteJSON(export)
        let second = try model.importPaletteJSON(export)
        XCTAssertNotEqual(imported, classic.id)
        XCTAssertNotEqual(imported, second)
        XCTAssertEqual(model.activePalette(for: .fountain), classic)
        XCTAssertEqual(model.library.palettes.last?.swatches_rgba_packed, classic.swatches_rgba_packed)
        XCTAssertEqual(model.library.palettes.last?.is_builtin, false)
        try assertRustAccepts(model.library)
    }

    func testPackedRoundTripAndOpacityPreservesHue() throws {
        for alpha in 0...255 {
            for channel in 0...alpha {
                let ratio = alpha > 0 ? Double(channel) / Double(alpha) : 0
                let packed = InkPackedColor.pack(red: ratio, green: 1 - ratio, blue: 0.6, alpha: Double(alpha) / 255)
                XCTAssertEqual(PickerColor(packed: packed).packed, packed)
            }
        }
        var color = try XCTUnwrap(PickerColor(hex: "#F3A14280"))
        let hue = color.hue
        let packed = color.packed
        color.opacity = 0
        XCTAssertEqual(color.hue, hue)
        XCTAssertEqual(color.packed, 0)
        color.opacity = 128.0 / 255
        XCTAssertEqual(color.packed, packed)
        XCTAssertEqual(color.hex, "#F3A14280")
        XCTAssertEqual(PickerColor(hex: "#ff9300")?.hex, "#FF9300")
        XCTAssertNil(PickerColor(hex: "#FG0000"))
        XCTAssertNil(PickerColor(hex: "+12345"))
    }

    func testEyedropperCornersAndScale() throws {
        let image = try quadrants()
        let sampler = PixelEyedropperSampler(image: image, frame: CGRect(x: 15, y: 30, width: 400, height: 160))
        for (point, color) in [
            (CGPoint(x: 15, y: 30), InkPackedColor.packBytes(255, 0, 0)),
            (CGPoint(x: 415, y: 30), InkPackedColor.packBytes(0, 255, 0)),
            (CGPoint(x: 15, y: 190), InkPackedColor.packBytes(0, 0, 255)),
            (CGPoint(x: 415, y: 190), InkPackedColor.packBytes(255, 255, 0)),
            (CGPoint(x: 214, y: 111), InkPackedColor.packBytes(0, 0, 255)),
            (CGPoint(x: 215, y: 109), InkPackedColor.packBytes(0, 255, 0)),
        ] {
            XCTAssertEqual(sampler.sample(at: point)?.color, color)
        }
        XCTAssertNil(PixelEyedropperSampler(image: image, frame: .zero).sample(at: .zero))
    }

    func testColorToolScreenshots() throws {
        let model = ToolPaletteModel()
        let color = InkPackedColor.packBytes(251, 207, 232, 128)
        capture(ColorPickerSheet(model: model, tool: .highlighter, color: .constant(color)),
                size: CGSize(width: 340, height: 440), name: "color-swatches")
        capture(ColorPickerSheet(model: model, tool: .highlighter, color: .constant(color), initialMode: .custom),
                size: CGSize(width: 340, height: 640), name: "color-square-dark", dark: true)
        _ = model.createPalette(name: "Study notes")
        capture(PaletteManagerView(model: model, tool: .highlighter).environment(\.dynamicTypeSize, .accessibility2),
                size: CGSize(width: 350, height: 660), name: "palette-manager-accessibility")
        let image = try quadrants()
        let size = CGSize(width: 480, height: 360)
        capture(ZStack {
            Image(decorative: image, scale: 1).resizable().interpolation(.none)
            PixelEyedropperOverlay(image: image, imageFrame: CGRect(origin: .zero, size: size),
                                  oldColor: color, onPick: { _ in }, onCancel: {})
        }, size: size, name: "pixel-eyedropper")
    }

    private func assertRustAccepts(_ library: ToolPaletteLibrary) throws {
        let store = try UiPreferencesStore.openInMemory()
        let data = try JSONEncoder().encode(library)
        try store.setUiPreferenceJson(key: "palette_library", schemaVersion: library.schema_version,
                                      payloadJson: String(decoding: data, as: UTF8.self))
    }

    private func quadrants() throws -> CGImage {
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        let image = UIGraphicsImageRenderer(size: CGSize(width: 40, height: 40), format: format).image { context in
            for (index, color) in [UIColor.red, .green, .blue, .yellow].enumerated() {
                context.cgContext.setFillColor(color.cgColor)
                context.fill(CGRect(x: (index % 2) * 20, y: (index / 2) * 20, width: 20, height: 20))
            }
        }
        return try XCTUnwrap(image.cgImage)
    }

    private func capture<V: View>(_ view: V, size: CGSize, name: String, dark: Bool = false) {
        let scheme: ColorScheme = dark ? .dark : .light
        let wrapped = view.frame(width: size.width, height: size.height)
            .background(InkTheme.surfaceElevated).environment(\.colorScheme, scheme).ignoresSafeArea()
        let host = UIHostingController(rootView: wrapped)
        host.overrideUserInterfaceStyle = dark ? .dark : .light
        host.view.frame = CGRect(origin: .zero, size: size)
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        let window = scene.map { UIWindow(windowScene: $0) } ?? UIWindow(frame: host.view.bounds)
        window.frame = CGRect(origin: .zero, size: size)
        window.overrideUserInterfaceStyle = host.overrideUserInterfaceStyle
        window.rootViewController = host
        window.isHidden = false
        defer {
            window.isHidden = true
            window.rootViewController = nil
        }
        host.view.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.06))
        let image = UIGraphicsImageRenderer(size: size).image { context in
            let rect = CGRect(origin: .zero, size: size)
            if !host.view.drawHierarchy(in: rect, afterScreenUpdates: true) {
                host.view.layer.render(in: context.cgContext)
            }
        }
        XCTAssertNotNil(image.cgImage)
        let attachment = XCTAttachment(image: image)
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }
}
