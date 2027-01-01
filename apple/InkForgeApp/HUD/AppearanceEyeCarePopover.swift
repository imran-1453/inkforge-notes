import SwiftUI

struct AppearanceEyeCarePopover: View {
    @Bindable var appearance: AppearanceSettings
    @Environment(\.dismiss) private var dismiss
    @State private var saveFailed = false

    var body: some View {
        VStack(spacing: 8) {
            HStack {
                Text("Appearance & Eye Care").font(.headline).accessibilityAddTraits(.isHeader)
                Spacer()
                Button { dismiss() } label: { Text("Done").inkMinimumTapTarget() }
                    .accessibilityIdentifier("editor.appearanceDone")
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    Picker("App Theme", selection: $appearance.config.color_scheme) {
                        Text("System").tag("system")
                        Text("Light").tag("light")
                        Text("Dark").tag("dark")
                    }
                    .pickerStyle(.segmented)
                    .inkMinimumTapTarget()
                    Toggle("Smart Dark Paper", isOn: $appearance.config.smart_dark_paper_enabled)
                        .inkMinimumTapTarget()
                        .accessibilityIdentifier("editor.smartPaper")
                    HStack {
                        preview(false)
                        preview(true)
                    }
                    Divider().overlay(InkTheme.dividerSubtle)
                    HStack {
                        Text("Paper Warmth")
                        Spacer()
                        Text(appearance.config.paper_warmth, format: .percent.precision(.fractionLength(0)))
                            .monospacedDigit().foregroundStyle(InkTheme.textSecondary)
                    }
                    Slider(value: $appearance.config.paper_warmth, in: 0...1) {
                        Text("Paper Warmth")
                    } minimumValueLabel: {
                        Image(systemName: "snowflake")
                    } maximumValueLabel: {
                        Image(systemName: "sun.max")
                    }
                    .inkMinimumTapTarget()
                    .accessibilityIdentifier("editor.warmth")
                    Toggle("Export with Original Light Paper", isOn: $appearance.config.export_with_original_light_paper)
                        .inkMinimumTapTarget()
                        .accessibilityIdentifier("editor.originalPaper")
                }
            }
        }
        .padding(16)
        .frame(width: 340, height: 440)
        .presentationCompactAdaptation(.popover)
        .onChange(of: appearance.config) {
            appearance.save { _ in saveFailed = true }
        }
        .alert("Could Not Save Appearance", isPresented: $saveFailed) {
            Button("OK", role: .cancel) {}
        }
    }

    private func preview(_ dark: Bool) -> some View {
        Text(dark ? "Dark" : "Light")
            .font(.callout.italic())
            .foregroundStyle(dark ? InkTheme.inkSmartLight.color : InkTheme.paperSmartDark.color)
            .frame(maxWidth: .infinity, minHeight: 48)
            .background(InkTheme.paperPreviewColor(warmth: appearance.config.paper_warmth, smartDarkEnabled: dark))
            .clipShape(RoundedRectangle(cornerRadius: 8))
            .overlay(RoundedRectangle(cornerRadius: 8).stroke(InkTheme.dividerStrong))
            .accessibilityHidden(true)
    }
}
