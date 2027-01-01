import SwiftUI

/// Clean 5-category iPadOS `NavigationSplitView` Settings (Spec 09 §7.5).
/// Contains ZERO promotional banners and ZERO developer/debug strings.
public struct WorkspaceSettingsSplitView: View {
    @Bindable private var viewModel: WorkspaceViewModel
    @Environment(\.dismiss) private var dismiss

    public init(viewModel: WorkspaceViewModel) {
        self.viewModel = viewModel
    }

    public var body: some View {
        NavigationSplitView {
            List(selection: selectionBinding) {
                preparedToolItems(viewModel.availableSettingsCategories, id: \.id) { category in
                    NavigationLink(value: category) {
                        Label(category.title, systemImage: category.systemImage)
                            .font(.body)
                            .inkMinimumTapTarget(alignment: .leading)
                    }
                    .tag(category)
                }
            }
            .listStyle(.sidebar)
            .navigationTitle("Settings")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Done") {
                        dismiss()
                    }
                    .inkMinimumTapTarget()
                }
            }
        } detail: {
            NavigationStack {
                detailView(for: viewModel.selectedSettingsCategory)
                    .navigationTitle(viewModel.selectedSettingsCategory.title)
                    .navigationBarTitleDisplayMode(.inline)
                    .toolbar {
                        ToolbarItem(placement: .confirmationAction) {
                            Button("Done") {
                                dismiss()
                            }
                            .inkMinimumTapTarget()
                        }
                    }
            }
        }
        .tint(viewModel.activeAccentTheme.override.primaryColor)
        .preferredColorScheme(viewModel.preferredColorScheme)
    }

    private var selectionBinding: Binding<WorkspaceSettingsCategory?> {
        Binding(
            get: { viewModel.selectedSettingsCategory },
            set: { newValue in
                if let newValue {
                    viewModel.selectedSettingsCategory = newValue
                }
            }
        )
    }

    @ViewBuilder
    private func detailView(for category: WorkspaceSettingsCategory) -> some View {
        switch category {
        case .appearanceAndIcons:
            appearanceAndIconsForm
        case .penCaseAndPencil:
            PenCaseSettingsForm(tools: viewModel.tools)
        case .paperAndDefaults:
            paperAndDefaultsForm
        case .cloudAndSync:
            cloudAndSyncForm
        case .privacyAndVault:
            privacyAndVaultForm
        }
    }

    // MARK: - 1. Appearance & Icons

    private var appearanceAndIconsForm: some View {
        Form {
            Section("Theme") {
                Picker("Appearance", selection: $viewModel.appearanceConfig.color_scheme) {
                    Text("System").tag("system")
                    Text("Light").tag("light")
                    Text("Dark").tag("dark")
                }
                .pickerStyle(.segmented)
                .frame(minHeight: InkTheme.HIG.minimumTapTarget)
                .onChange(of: viewModel.appearanceConfig.color_scheme) {
                    viewModel.persistAppearanceConfig()
                }

                VStack(alignment: .leading, spacing: 10) {
                    Text("Accent Color")
                        .font(.subheadline.weight(.medium))
                        .foregroundStyle(InkTheme.textSecondary)

                    LazyVGrid(
                        columns: [GridItem(.adaptive(minimum: 52, maximum: 76), spacing: 8)],
                        spacing: 8
                    ) {
                        preparedToolItems(InkAccentTheme.allCases, id: \.id) { theme in
                            let isSelected = viewModel.activeAccentTheme == theme
                            Button {
                                viewModel.appearanceConfig.accent_theme_id = theme.rawValue
                                viewModel.persistAppearanceConfig()
                            } label: {
                                VStack(spacing: 4) {
                                    ZStack {
                                        Circle()
                                            .fill(theme.override.primaryColor)
                                            .frame(width: 28, height: 28)

                                        if isSelected {
                                            Circle()
                                                .strokeBorder(theme.override.primaryColor, lineWidth: 2)
                                                .frame(width: 36, height: 36)
                                        }
                                    }
                                    .inkMinimumTapTarget()

                                    Text(theme.displayName)
                                        .font(.caption2)
                                        .foregroundStyle(InkTheme.textSecondary)
                                        .lineLimit(1)
                                }
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel("\(theme.displayName) accent theme")
                        }
                    }
                }
                .padding(.vertical, 4)
            }

            if viewModel.canAdjustPaperTone {
                paperToneSection
            }

            Section("App Icon") {
                AlternateIconPickerView(viewModel: viewModel)
            }
        }
    }

    private var paperToneSection: some View {
        Section {
            Toggle(
                "Smart Dark Paper",
                isOn: $viewModel.appearanceConfig.smart_dark_paper_enabled
            )
            .frame(minHeight: InkTheme.HIG.minimumTapTarget)
            .onChange(of: viewModel.appearanceConfig.smart_dark_paper_enabled) {
                viewModel.persistAppearanceConfig()
            }

            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    Text("Paper Warmth")
                        .font(.body)
                    Spacer()
                    Text(paperWarmthDescription)
                        .font(.caption)
                        .foregroundStyle(InkTheme.textSecondary)
                        .monospacedDigit()
                }

                Slider(
                    value: $viewModel.appearanceConfig.paper_warmth,
                    in: 0.0...1.0,
                    step: 0.05
                ) {
                    Text("Paper Warmth")
                } minimumValueLabel: {
                    Circle()
                        .fill(InkTheme.paperPureWhite.color)
                        .overlay(Circle().strokeBorder(InkTheme.dividerStrong, lineWidth: 0.75))
                        .frame(width: 18, height: 18)
                } maximumValueLabel: {
                    Circle()
                        .fill(InkTheme.paperWarmCream.color)
                        .overlay(Circle().strokeBorder(InkTheme.dividerStrong, lineWidth: 0.75))
                        .frame(width: 18, height: 18)
                }
                .frame(minHeight: InkTheme.HIG.minimumTapTarget)
                .onChange(of: viewModel.appearanceConfig.paper_warmth) {
                    viewModel.persistAppearanceConfig()
                }

                RoundedRectangle(cornerRadius: InkTheme.Radius.settingsGroup, style: .continuous)
                    .fill(
                        InkTheme.paperPreviewColor(
                            warmth: viewModel.appearanceConfig.paper_warmth,
                            smartDarkEnabled: viewModel.appearanceConfig.smart_dark_paper_enabled
                        )
                    )
                    .overlay(
                        HStack {
                            Text("Live Paper Preview")
                                .font(.caption.weight(.medium))
                                .foregroundStyle(
                                    viewModel.appearanceConfig.smart_dark_paper_enabled
                                        ? Color.white
                                        : InkTheme.textPrimary
                                )
                            Spacer()
                        }
                        .padding(.horizontal, 12)
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: InkTheme.Radius.settingsGroup, style: .continuous)
                            .strokeBorder(InkTheme.dividerSubtle, lineWidth: 0.75)
                    )
                    .frame(height: 36)
            }

            Toggle(
                "Export with Original Light Paper",
                isOn: $viewModel.appearanceConfig.export_with_original_light_paper
            )
            .frame(minHeight: InkTheme.HIG.minimumTapTarget)
            .onChange(of: viewModel.appearanceConfig.export_with_original_light_paper) {
                viewModel.persistAppearanceConfig()
            }
        } header: {
            Text("Eye Care & Paper Tone")
        } footer: {
            Text("Smart Dark Paper adapts page and ink tones in perceptual OKLab space while preserving original light paper for PDF and image exports.")
        }
    }

    // MARK: - 3. Paper & Defaults

    private var paperAndDefaultsForm: some View {
        Form {
            Section("New Notebook Defaults") {
                ChoiceRow("Default Paper Size", selection: $viewModel.defaultPaperSize,
                          options: PaperDefaultsSettings.sizes.map { (value: $0, name: $0.name) })
                ChoiceRow("Default Paper Template", selection: $viewModel.defaultPaperTemplate,
                          options: PaperTemplate.Style.allCases.map { (value: $0, name: $0.name) })
            }

            Section("Export Defaults") {
                Toggle(
                    "Export with Original Light Paper",
                    isOn: $viewModel.appearanceConfig.export_with_original_light_paper
                )
                .frame(minHeight: InkTheme.HIG.minimumTapTarget)
                .onChange(of: viewModel.appearanceConfig.export_with_original_light_paper) {
                    viewModel.persistAppearanceConfig()
                }
            }

            Section("Reset") {
                Button(role: .destructive) {
                    viewModel.resetPaperPreferences()
                } label: {
                    Text("Reset Paper Preferences")
                        .inkMinimumTapTarget(alignment: .leading)
                }
            }
        }
    }

    // MARK: - 4. Cloud & Sync

    private var cloudAndSyncForm: some View {
        Form {
            Section {
                Toggle("iCloud Sync", isOn: $viewModel.iCloudSyncEnabled)
                    .frame(minHeight: InkTheme.HIG.minimumTapTarget)

                Toggle("Sync Over Cellular", isOn: $viewModel.cellularSyncEnabled)
                    .frame(minHeight: InkTheme.HIG.minimumTapTarget)
                    .disabled(!viewModel.iCloudSyncEnabled)
            } header: {
                Text("Personal iCloud")
            } footer: {
                Text("Documents stay local-first in atomic .lnote packages and synchronize deltas via CloudKit.")
            }
            .disabled(!viewModel.canSync)

            Section("Additional Sync Providers") {
                Label("WebDAV & Nextcloud", systemImage: "externaldrive.connected.to.line.below")
                    .frame(minHeight: InkTheme.HIG.minimumTapTarget)
                Label("Google Drive", systemImage: "icloud.and.arrow.up")
                    .frame(minHeight: InkTheme.HIG.minimumTapTarget)
                Label("OneDrive", systemImage: "cloud")
                    .frame(minHeight: InkTheme.HIG.minimumTapTarget)
                Label("S3-Compatible Storage", systemImage: "server.rack")
                    .frame(minHeight: InkTheme.HIG.minimumTapTarget)
            }
        }
    }

    // MARK: - 5. Privacy & Vault

    private var privacyAndVaultForm: some View {
        Form {
            Section("Encrypted Note Vault") {
                Text("Vault notes are encrypted on this iPad. The vault locks after 5 minutes without use.")
            }

            Section("Network Privacy") {
                Toggle("Local Wi-Fi Transfer", isOn: $viewModel.localWiFiTransferEnabled)
                    .frame(minHeight: InkTheme.HIG.minimumTapTarget)

                Toggle("Offline-Only Mode", isOn: $viewModel.offlineOnlyModeEnabled)
                    .frame(minHeight: InkTheme.HIG.minimumTapTarget)
            }
            .disabled(!viewModel.canSync)
        }
    }

    private var paperWarmthDescription: String {
        let pct = Int((viewModel.appearanceConfig.paper_warmth * 100.0).rounded())
        if pct == 0 {
            return "Pure White"
        }
        if pct >= 95 {
            return "Warm Cream"
        }
        return "\(pct)% Warm"
    }
}
