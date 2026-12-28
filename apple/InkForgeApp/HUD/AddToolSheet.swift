import SwiftUI

/// Two-section tool picker ("Brush Types" and "Other Tools") constrained to Rust-valid `PenSlotKind` entries.
public struct AddToolSheet: View {
    public let model: PenCaseModel
    public var accentTheme: InkAccentTheme
    public var allowedKinds: Set<PenSlotKind>
    public var onAdded: ((PenSlotPayload) -> Void)?
    public var onDismiss: (() -> Void)?

    @Environment(\.colorScheme) private var colorScheme

    public init(
        model: PenCaseModel,
        accentTheme: InkAccentTheme = InkTheme.defaultAccent,
        allowedKinds: Set<PenSlotKind> = Set(PenSlotKind.allCases),
        onAdded: ((PenSlotPayload) -> Void)? = nil,
        onDismiss: (() -> Void)? = nil
    ) {
        self.model = model; self.accentTheme = accentTheme; self.allowedKinds = allowedKinds
        self.onAdded = onAdded; self.onDismiss = onDismiss
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Add Tool").font(.headline).foregroundStyle(InkTheme.textPrimary)
                    Text("\(model.slots.count) of \(model.effectiveMaxSlots) slots").font(.caption).foregroundStyle(InkTheme.textSecondary)
                }
                Spacer()
                if let onDismiss {
                    Button(action: onDismiss) {
                        Image(systemName: "xmark").font(.system(size: 14, weight: .semibold))
                            .foregroundStyle(InkTheme.textSecondary).inkMinimumTapTarget()
                    }
                    .buttonStyle(.plain).accessibilityLabel("Close").accessibilityIdentifier("addToolSheet.close")
                }
            }
            .padding(.leading, 16).padding(.trailing, 8).padding(.vertical, 8)

            Divider().overlay(InkTheme.dividerSubtle)

            if !model.canAddSlot {
                HStack(spacing: 8) {
                    Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(InkTheme.statusWarning)
                    Text("Pen case is full (\(model.effectiveMaxSlots) slots max).").font(.callout).foregroundStyle(InkTheme.textPrimary)
                }
                .padding(.horizontal, 16).padding(.vertical, 10).frame(maxWidth: .infinity, alignment: .leading).background(InkTheme.surfaceGrouped)
            }

            ScrollView {
                let brushes = PenSlotKind.brushTypes.filter { allowedKinds.contains($0) }
                let others = PenSlotKind.otherTools.filter { allowedKinds.contains($0) }
                VStack(alignment: .leading, spacing: 16) {
                    if !brushes.isEmpty { sectionView(title: "Brush Types", kinds: brushes) }
                    if !others.isEmpty { sectionView(title: "Other Tools", kinds: others) }
                }
                .padding(16)
            }
        }
        .frame(minWidth: 260, idealWidth: 280).inkGlassPanelSurface(cornerRadius: InkTheme.Radius.popover)
        .accessibilityElement(children: .contain).accessibilityIdentifier("addToolSheet.container")
    }

    private func sectionView(title: String, kinds: [PenSlotKind]) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(title).font(.subheadline.weight(.semibold)).foregroundStyle(InkTheme.textSecondary).accessibilityAddTraits(.isHeader)
            VStack(spacing: 6) {
                preparedToolItems(kinds, id: \.id) { kind in toolRow(kind) }
            }
        }
    }

    private func toolRow(_ kind: PenSlotKind) -> some View {
        let spec = PenBarrelSpec(
            slot: kind.makeDefaultSlot(id: "preview-\(kind.rawValue)"), isSelected: false,
            orientation: .vertical, eraserMode: kind == .eraser ? model.activeEraserMode : nil,
            isDark: colorScheme == .dark
        )
        return Button {
            if let created = model.addSlot(kind: kind) { onAdded?(created); onDismiss?() }
        } label: {
            HStack(spacing: 12) {
                PenBarrelView(spec: spec).equatable().frame(width: 40, height: 24)
                Text(kind.defaultDisplayName).font(.body)
                    .foregroundStyle(model.canAddSlot ? InkTheme.textPrimary : InkTheme.textTertiary)
                    .multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
                Image(systemName: "plus.circle").font(.body)
                    .foregroundStyle(model.canAddSlot ? accentTheme.override.primaryColor : InkTheme.textTertiary)
            }
            .padding(.horizontal, 12).padding(.vertical, 8)
            .frame(minHeight: InkTheme.HIG.minimumTapTarget)
            .background(RoundedRectangle(cornerRadius: InkTheme.Radius.settingsGroup, style: .continuous).fill(InkTheme.surfaceElevated))
            .overlay(RoundedRectangle(cornerRadius: InkTheme.Radius.settingsGroup, style: .continuous).strokeBorder(InkTheme.dividerSubtle, lineWidth: 0.5))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!model.canAddSlot)
        .accessibilityLabel("Add \(kind.defaultDisplayName)")
        .accessibilityHint(model.canAddSlot ? "Adds a new \(kind.defaultDisplayName) slot" : "Pen case is full")
        .accessibilityIdentifier("addToolSheet.item.\(kind.rawValue)")
    }
}
