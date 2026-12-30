import SwiftUI

@MainActor
struct PenCaseSettingsForm: View {
    let tools: EditorTools

    private var toolbar: ToolbarModel { tools.toolbar }
    private var penCase: PenCaseModel { tools.penCase }
    private var eraser: EraserPreferencesPayload { penCase.eraserPreferences }

    var toolbarStyle: Binding<ToolbarStyle> {
        Binding(get: { toolbar.style }, set: { toolbar.setStyle($0) })
    }

    var showFloatingQuickStrip: Binding<Bool> {
        Binding(get: { toolbar.isQuickExtensionExpanded }, set: { toolbar.setQuickExtensionExpanded($0) })
    }

    var eraserMode: Binding<EraserMode> {
        Binding(get: { penCase.activeEraserMode }, set: { _ = penCase.setEraserMode($0) })
    }

    var holdToErase: Binding<Bool> {
        Binding(get: { eraser.hold_to_erase_enabled }, set: { _ = penCase.setHoldToEraseEnabled($0) })
    }

    var body: some View {
        Form {
            Section("Toolbar & Pen Case") {
                ChoiceRow("Toolbar Style", selection: toolbarStyle,
                          options: ToolbarStyle.allCases.map { (value: $0, name: $0.title) })

                Toggle("Show Quick Strip in Floating Mode", isOn: showFloatingQuickStrip)
                    .inkMinimumTapTarget(alignment: .leading)

                stabilitySlider
            }

            Section {
                ChoiceRow("Squeeze Action", selection: squeezeAction, options: [
                    (.arcMenu, "Arc Menu"),
                    (.switchEraser, "Switch Eraser"),
                    (.switchLastTool, "Switch Last Tool"),
                    (.undo, "Undo")
                ])
                ChoiceRow("Double-Tap Action", selection: doubleTapAction, options: [
                    (.switchEraser, "Switch Eraser"),
                    (.switchLastTool, "Switch Last Tool"),
                    (.showColorPalette, "Show Color Palette"),
                    (.none, "Off")
                ])
            } header: {
                Text("Apple Pencil Gestures")
            } footer: {
                Text("Squeeze requires Apple Pencil Pro. Double tap requires Apple Pencil (2nd generation) or Apple Pencil Pro.")
            }

            Section("Eraser") {
                ChoiceRow("Default Eraser Mode", selection: eraserMode,
                          options: EditorTools.supportedEraserModes.map { (value: $0, name: $0.title) })

                Toggle("Auto-Deselect After Use", isOn: Binding(
                    get: { eraser.auto_deselect_after_use },
                    set: { _ = penCase.setAutoDeselectAfterUse($0) }
                ))
                .inkMinimumTapTarget(alignment: .leading)

                Toggle("Erase Highlighter Only", isOn: Binding(
                    get: { eraser.erase_highlighter_only },
                    set: { _ = penCase.setEraseHighlighterOnly($0) }
                ))
                .inkMinimumTapTarget(alignment: .leading)

                Toggle("Scribble-to-Erase", isOn: Binding(
                    get: { eraser.scribble_to_erase_enabled },
                    set: { penCase.setScribbleToEraseEnabled($0) }
                ))
                .inkMinimumTapTarget(alignment: .leading)

                Toggle("Hold-to-Erase", isOn: holdToErase)
                    .inkMinimumTapTarget(alignment: .leading)

                if eraser.hold_to_erase_enabled {
                    sensitivitySlider
                }
            }
        }
    }

    private var squeezeAction: Binding<PencilSqueezeAction> {
        Binding(
            get: { PencilSqueezeAction(rawValue: eraser.pencil_squeeze_action) ?? .arcMenu },
            set: { penCase.setPencilSqueezeAction($0) }
        )
    }

    private var doubleTapAction: Binding<PencilDoubleTapAction> {
        Binding(
            get: { PencilDoubleTapAction(rawValue: eraser.pencil_double_tap_action) ?? .switchEraser },
            set: { penCase.setPencilDoubleTapAction($0) }
        )
    }

    private var stabilitySlider: some View {
        let value = "\(penCase.payload.global_stability) / 10"
        return VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text("Global Writing Stability")
                Spacer()
                Text(value)
                    .foregroundStyle(InkTheme.textSecondary)
                    .monospacedDigit()
            }
            .accessibilityHidden(true)

            Slider(value: Binding(
                get: { Double(penCase.payload.global_stability) },
                set: { _ = penCase.setGlobalStability(UInt8($0.rounded())) }
            ), in: 0...10, step: 1)
            .inkMinimumTapTarget()
            .accessibilityLabel("Global Writing Stability")
            .accessibilityValue(value)
        }
    }

    private var sensitivitySlider: some View {
        let value = "\(eraser.hold_to_erase_sensitivity)%"
        return VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text("Hold-to-Erase Sensitivity")
                Spacer()
                Text(value)
                    .foregroundStyle(InkTheme.textSecondary)
                    .monospacedDigit()
            }
            .accessibilityHidden(true)

            Slider(value: Binding(
                get: { Double(eraser.hold_to_erase_sensitivity) },
                set: { _ = penCase.setHoldToEraseSensitivity(UInt8($0.rounded())) }
            ), in: 0...100, step: 5)
            .inkMinimumTapTarget()
            .accessibilityLabel("Hold-to-Erase Sensitivity")
            .accessibilityValue(value)
        }
    }
}
