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
            List(WorkspaceSettingsCategory.allCases, selection: selectionBinding) { category in
                NavigationLink(value: category) {
                    Label(category.title, systemImage: category.systemImage)
                        .font(.body)
                        .inkMinimumTapTarget(alignment: .leading)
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
            penCaseAndPencilForm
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
                        ForEach(InkAccentTheme.allCases) { theme in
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

            Section("App Icon") {
                AlternateIconPickerView(viewModel: viewModel)
            }
        }
    }

    // MARK: - 2. Pen Case & Apple Pencil Pro

    private var penCaseAndPencilForm: some View {
        Form {
            Section("Toolbar & Pen Case") {
                Picker("Toolbar Style", selection: $viewModel.toolbarLayout.style) {
                    Text("Floating").tag("floating")
                    Text("Top Sticky").tag("topSticky")
                }
                .pickerStyle(.segmented)
                .frame(minHeight: InkTheme.HIG.minimumTapTarget)
                .onChange(of: viewModel.toolbarLayout.style) {
                    viewModel.persistToolbarLayout()
                }

                Toggle(
                    "Show Inline Quick Strip in Floating Mode",
                    isOn: $viewModel.toolbarLayout.floating_quick_extension_expanded
                )
                .frame(minHeight: InkTheme.HIG.minimumTapTarget)
                .onChange(of: viewModel.toolbarLayout.floating_quick_extension_expanded) {
                    viewModel.persistToolbarLayout()
                }

                Stepper(
                    value: $viewModel.penCase.global_stability,
                    in: 0...10
                ) {
                    HStack {
                        Text("Global Writing Stability")
                        Spacer()
                        Text("\(viewModel.penCase.global_stability) / 10")
                            .foregroundStyle(InkTheme.textSecondary)
                            .monospacedDigit()
                    }
                    .frame(minHeight: InkTheme.HIG.minimumTapTarget)
                }
                .onChange(of: viewModel.penCase.global_stability) {
                    try? viewModel.persistPenCase()
                }
            }

            Section("Apple Pencil Pro") {
                Picker("Squeeze Action", selection: $viewModel.eraserPrefs.pencil_squeeze_action) {
                    Text("Arc Menu").tag("arcMenu")
                    Text("Switch Eraser").tag("switchEraser")
                    Text("Switch Last Tool").tag("switchLastTool")
                    Text("Undo").tag("undo")
                }
                .frame(minHeight: InkTheme.HIG.minimumTapTarget)
                .onChange(of: viewModel.eraserPrefs.pencil_squeeze_action) {
                    viewModel.persistEraserPrefs()
                }

                Picker("Double-Tap Action", selection: $viewModel.eraserPrefs.pencil_double_tap_action) {
                    Text("Switch Eraser").tag("switchEraser")
                    Text("Switch Last Tool").tag("switchLastTool")
                    Text("Show Color Palette").tag("showColorPalette")
                    Text("Off").tag("none")
                }
                .frame(minHeight: InkTheme.HIG.minimumTapTarget)
                .onChange(of: viewModel.eraserPrefs.pencil_double_tap_action) {
                    viewModel.persistEraserPrefs()
                }
            }

            Section("4-Channel Eraser Ergonomics") {
                Picker("Default Eraser Mode", selection: $viewModel.eraserPrefs.mode) {
                    Text("Stroke").tag("stroke")
                    Text("Precision").tag("precision")
                    Text("Lasso").tag("lasso")
                }
                .pickerStyle(.segmented)
                .frame(minHeight: InkTheme.HIG.minimumTapTarget)
                .onChange(of: viewModel.eraserPrefs.mode) {
                    viewModel.persistEraserPrefs()
                }

                Toggle(
                    "Auto-Deselect After Use",
                    isOn: $viewModel.eraserPrefs.auto_deselect_after_use
                )
                .frame(minHeight: InkTheme.HIG.minimumTapTarget)
                .onChange(of: viewModel.eraserPrefs.auto_deselect_after_use) {
                    viewModel.persistEraserPrefs()
                }

                Toggle(
                    "Erase Highlighter Only",
                    isOn: $viewModel.eraserPrefs.erase_highlighter_only
                )
                .frame(minHeight: InkTheme.HIG.minimumTapTarget)
                .onChange(of: viewModel.eraserPrefs.erase_highlighter_only) {
                    viewModel.persistEraserPrefs()
                }

                Toggle(
                    "Erase Masking Tapes",
                    isOn: $viewModel.eraserPrefs.erase_masking_tapes
                )
                .frame(minHeight: InkTheme.HIG.minimumTapTarget)
                .onChange(of: viewModel.eraserPrefs.erase_masking_tapes) {
                    viewModel.persistEraserPrefs()
                }

                Toggle(
                    "Scribble-to-Erase",
                    isOn: $viewModel.eraserPrefs.scribble_to_erase_enabled
                )
                .frame(minHeight: InkTheme.HIG.minimumTapTarget)
                .onChange(of: viewModel.eraserPrefs.scribble_to_erase_enabled) {
                    viewModel.persistEraserPrefs()
                }

                Toggle(
                    "Hold-to-Erase",
                    isOn: $viewModel.eraserPrefs.hold_to_erase_enabled
                )
                .frame(minHeight: InkTheme.HIG.minimumTapTarget)
                .onChange(of: viewModel.eraserPrefs.hold_to_erase_enabled) {
                    viewModel.persistEraserPrefs()
                }

                if viewModel.eraserPrefs.hold_to_erase_enabled {
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text("Hold-to-Erase Sensitivity")
                            Spacer()
                            Text("\(viewModel.eraserPrefs.hold_to_erase_sensitivity)%")
                                .foregroundStyle(InkTheme.textSecondary)
                                .monospacedDigit()
                        }

                        Slider(
                            value: Binding(
                                get: { Double(viewModel.eraserPrefs.hold_to_erase_sensitivity) },
                                set: { viewModel.eraserPrefs.hold_to_erase_sensitivity = UInt8($0.rounded()) }
                            ),
                            in: 0...100,
                            step: 5
                        )
                        .frame(minHeight: InkTheme.HIG.minimumTapTarget)
                        .onChange(of: viewModel.eraserPrefs.hold_to_erase_sensitivity) {
                            viewModel.persistEraserPrefs()
                        }
                    }
                }
            }
        }
    }

    // MARK: - 3. Paper & Defaults

    private var paperAndDefaultsForm: some View {
        Form {
            Section("New Notebook Defaults") {
                Picker("Default Paper Size", selection: $viewModel.defaultPaperSize) {
                    ForEach(WorkspacePaperSizeOption.allCases) { size in
                        Text(size.rawValue).tag(size)
                    }
                }
                .frame(minHeight: InkTheme.HIG.minimumTapTarget)

                Picker("Default Paper Template", selection: $viewModel.defaultPaperTemplate) {
                    ForEach(WorkspacePaperTemplateOption.allCases) { template in
                        Text(template.rawValue).tag(template)
                    }
                }
                .frame(minHeight: InkTheme.HIG.minimumTapTarget)

                Toggle("Horizontal Page Scrolling", isOn: $viewModel.defaultScrollDirectionHorizontal)
                    .frame(minHeight: InkTheme.HIG.minimumTapTarget)
            }
            .disabled(!viewModel.canChooseTemplate)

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
                    viewModel.resetPreferences()
                } label: {
                    Text("Reset Interface Preferences to Defaults")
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
            Section {
                Toggle("Unlock Vault with Face ID / Touch ID", isOn: $viewModel.biometricVaultEnabled)
                    .frame(minHeight: InkTheme.HIG.minimumTapTarget)

                Toggle("Exclude Locked Notes from Search", isOn: $viewModel.excludeLockedFromSearch)
                    .frame(minHeight: InkTheme.HIG.minimumTapTarget)
            } header: {
                Text("Encrypted Note Vault")
            } footer: {
                Text("Locked notes are encrypted locally and excluded from full-text search indexes unless explicitly enabled.")
            }
            .disabled(!viewModel.canUseVault)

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
