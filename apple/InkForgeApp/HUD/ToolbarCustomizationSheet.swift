import SwiftUI

/// Customization sheet for reordering toolbar blocks, moving items between leading/trailing,
/// hiding/showing items (with `"back"` always pinned), swapping sides for left-handed users, and resetting.
public struct ToolbarCustomizationSheet: View {
    public let model: ToolbarModel
    public let availableItems: [ToolbarItemSpec]
    public var accentTheme: InkAccentTheme
    public var onDismiss: (() -> Void)?

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var targetedBlock: ToolbarBlock?
    @State private var targetedItemID: String?

    public init(model: ToolbarModel, availableItems: [ToolbarItemSpec], accentTheme: InkAccentTheme = InkTheme.defaultAccent, onDismiss: (() -> Void)? = nil) {
        self.model = model
        self.availableItems = availableItems
        self.accentTheme = accentTheme
        self.onDismiss = onDismiss
    }

    private var availableIDs: [String] { availableItems.map(\.id) }
    private var cardShape: RoundedRectangle { RoundedRectangle(cornerRadius: InkTheme.Radius.settingsGroup, style: .continuous) }

    public var body: some View {
        let resolved = model.resolvedBlocks(from: availableItems)
        VStack(alignment: .leading, spacing: 0) {
            header
            Divider().overlay(InkTheme.dividerSubtle)
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    stylePickerSection
                    quickActionsBar
                    blockSection(title: "Leading Block", block: .leading, items: resolved.leading)
                    blockSection(title: "Trailing Block", block: .trailing, items: resolved.trailing)
                    blockSection(title: "Hidden in Overflow (•••)", block: .hidden, items: resolved.hidden)
                }
                .padding(16)
            }
        }
        .frame(minWidth: 320, idealWidth: 420)
        .background(InkTheme.surfaceGrouped)
        .accessibilityIdentifier("toolbar.customization.sheet")
    }

    private var header: some View {
        HStack {
            VStack(alignment: .leading, spacing: 2) {
                Text("Customize Toolbar").font(.headline).foregroundStyle(InkTheme.textPrimary)
                Text("Reorder, move between sides, or hide optional tools.").font(.caption).foregroundStyle(InkTheme.textSecondary)
            }
            Spacer(minLength: 8)
            if let onDismiss {
                Button(action: onDismiss) {
                    Text("Done").font(.body.weight(.semibold)).foregroundStyle(accentTheme.override.primaryColor)
                        .padding(.horizontal, 8).inkMinimumTapTarget()
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("toolbar.customization.done")
            }
        }
        .padding(.horizontal, 16).padding(.vertical, 10).background(InkTheme.surfaceElevated)
    }

    private var stylePickerSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Toolbar Style").font(.subheadline.weight(.semibold)).foregroundStyle(InkTheme.textSecondary).accessibilityAddTraits(.isHeader)
            HStack(spacing: 10) {
                ForEach(ToolbarStyle.allCases) { option in
                    let selected = model.style == option
                    let accent = accentTheme.override.primaryColor
                    Button {
                        withAnimation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion)) { model.setStyle(option) }
                    } label: {
                        HStack(spacing: 8) {
                            Image(systemName: option.systemImage).font(.body.weight(.semibold))
                            Text(option.title).font(.subheadline.weight(selected ? .semibold : .regular)).multilineTextAlignment(.leading)
                        }
                        .foregroundStyle(selected ? accent : InkTheme.textPrimary)
                        .frame(maxWidth: .infinity, minHeight: InkTheme.HIG.minimumTapTarget).padding(.horizontal, 12)
                        .background(cardShape.fill(selected ? accentTheme.override.tintFillColor : InkTheme.surfaceElevated))
                        .overlay(cardShape.strokeBorder(selected ? accent : InkTheme.dividerSubtle, lineWidth: selected ? 1.5 : 0.75))
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(selected ? [.isButton, .isSelected] : [.isButton])
                    .accessibilityIdentifier("toolbar.customization.style.\(option.rawValue)")
                }
            }
        }
    }

    private var quickActionsBar: some View {
        let layout = dynamicTypeSize.isAccessibilitySize ? AnyLayout(VStackLayout(spacing: 8)) : AnyLayout(HStackLayout(spacing: 10))
        return layout {
            actionPill("Swap Sides", symbol: "arrow.left.arrow.right", tint: InkTheme.textPrimary, label: "Swap Left and Right Blocks", id: "toolbar.customization.swapSides") {
                withAnimation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion)) { model.swapLeadingAndTrailing(availableIDs: availableIDs) }
            }
            actionPill("Reset Defaults", symbol: "arrow.counterclockwise", tint: InkTheme.statusDestructive, label: "Reset Toolbar to Defaults", id: "toolbar.customization.reset") {
                withAnimation(InkTheme.interactiveAnimation(reduceMotion: reduceMotion)) { model.resetToDefaults() }
            }
        }
    }

    private func actionPill(_ title: String, symbol: String, tint: Color, label: String, id: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Label(title, systemImage: symbol).font(.subheadline.weight(.medium)).foregroundStyle(tint)
                .frame(maxWidth: .infinity, minHeight: InkTheme.HIG.minimumTapTarget).padding(.horizontal, 12)
                .background(cardShape.fill(InkTheme.surfaceElevated))
                .overlay(cardShape.strokeBorder(InkTheme.dividerSubtle, lineWidth: 0.75))
        }
        .buttonStyle(.plain).accessibilityLabel(label).accessibilityIdentifier(id)
    }

    private func blockSection(title: String, block: ToolbarBlock, items: [ToolbarItemSpec]) -> some View {
        let isTarget = targetedBlock == block
        let sectionShape = RoundedRectangle(cornerRadius: InkTheme.Radius.noteCard, style: .continuous)
        return VStack(alignment: .leading, spacing: 8) {
            Text(title).font(.subheadline.weight(.semibold)).foregroundStyle(InkTheme.textSecondary).accessibilityAddTraits(.isHeader)
            VStack(spacing: 6) {
                if items.isEmpty {
                    Text(block == .hidden ? "No hidden tools." : "No tools in this block.")
                        .font(.footnote).foregroundStyle(InkTheme.textTertiary)
                        .frame(maxWidth: .infinity, minHeight: InkTheme.HIG.minimumTapTarget, alignment: .leading)
                        .padding(.horizontal, 12).background(cardShape.fill(InkTheme.surfaceElevated.opacity(0.65)))
                } else {
                    ForEach(Array(items.enumerated()), id: \.element.id) { index, item in
                        itemRow(item: item, index: index, count: items.count, block: block)
                    }
                }
            }
            .padding(6)
            .background(sectionShape.fill(isTarget ? accentTheme.override.tintFillColor : Color.clear))
            .overlay(sectionShape.strokeBorder(isTarget ? accentTheme.override.primaryColor : InkTheme.dividerSubtle, style: StrokeStyle(lineWidth: isTarget ? 1.5 : 0.75, dash: isTarget ? [5, 4] : [])))
            .dropDestination(for: String.self) { dropped, _ in
                targetedBlock = nil
                guard let id = dropped.first else { return false }
                return model.moveItem(id: id, to: block, at: nil, availableIDs: availableIDs)
            } isTargeted: { hit in
                targetedBlock = hit ? block : (targetedBlock == block ? nil : targetedBlock)
            }
        }
        .accessibilityIdentifier("toolbar.customization.section.\(block.rawValue)")
    }

    private func itemRow(item: ToolbarItemSpec, index: Int, count: Int, block: ToolbarBlock) -> some View {
        let isPinned = !model.canHideItem(id: item.id)
        let isTargeted = targetedItemID == item.id
        let layout = dynamicTypeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8)) : AnyLayout(HStackLayout(spacing: 8))

        return layout {
            HStack(spacing: 10) {
                Image(systemName: "line.3.horizontal").font(.caption.weight(.semibold)).foregroundStyle(InkTheme.textTertiary).accessibilityHidden(true)
                Image(systemName: item.systemImage).font(.body.weight(.medium)).foregroundStyle(accentTheme.override.primaryColor).frame(width: 24)
                Text(item.title).font(.body).foregroundStyle(InkTheme.textPrimary).frame(maxWidth: .infinity, alignment: .leading)
                if isPinned {
                    Text("Always Visible").font(.caption2.weight(.semibold)).foregroundStyle(accentTheme.override.primaryColor)
                        .padding(.horizontal, 8).padding(.vertical, 3).background(Capsule().fill(accentTheme.override.badgeBackgroundColor))
                }
            }
            rowControls(item: item, index: index, count: count, block: block, isPinned: isPinned)
        }
        .padding(.horizontal, 10).padding(.vertical, 6).frame(minHeight: InkTheme.HIG.minimumTapTarget)
        .background(cardShape.fill(InkTheme.surfaceElevated))
        .overlay(cardShape.strokeBorder(isTargeted ? accentTheme.override.primaryColor : InkTheme.dividerSubtle, lineWidth: isTargeted ? 1.8 : 0.5))
        .draggable(item.id)
        .dropDestination(for: String.self) { dropped, _ in
            targetedItemID = nil
            guard let dragged = dropped.first, dragged != item.id else { return false }
            return model.moveItem(id: dragged, to: block, at: index, availableIDs: availableIDs)
        } isTargeted: { hit in
            targetedItemID = hit ? item.id : (targetedItemID == item.id ? nil : targetedItemID)
        }
        .accessibilityElement(children: .contain)
        .accessibilityAction(named: "Move Up") { _ = model.moveItemWithinBlock(id: item.id, block: block, offset: -1, availableIDs: availableIDs) }
        .accessibilityAction(named: "Move Down") { _ = model.moveItemWithinBlock(id: item.id, block: block, offset: 1, availableIDs: availableIDs) }
        .accessibilityIdentifier("toolbar.customization.row.\(item.id)")
    }

    private func rowControls(item: ToolbarItemSpec, index: Int, count: Int, block: ToolbarBlock, isPinned: Bool) -> some View {
        HStack(spacing: 2) {
            if block != .hidden {
                iconControl("chevron.up", enabled: index > 0, label: "Move \(item.title) earlier") { _ = model.moveItemWithinBlock(id: item.id, block: block, offset: -1, availableIDs: availableIDs) }
                iconControl("chevron.down", enabled: index < count - 1, label: "Move \(item.title) later") { _ = model.moveItemWithinBlock(id: item.id, block: block, offset: 1, availableIDs: availableIDs) }
                let other: ToolbarBlock = block == .leading ? .trailing : .leading
                iconControl(block == .leading ? "arrow.right.to.line" : "arrow.left.to.line", enabled: true, tint: InkTheme.textSecondary, label: "Move \(item.title) to \(other == .leading ? "Leading" : "Trailing") block") {
                    _ = model.moveItem(id: item.id, to: other, availableIDs: availableIDs)
                }
                if !isPinned {
                    iconControl("eye.slash", enabled: true, tint: InkTheme.statusDestructive, label: "Hide \(item.title)") { _ = model.hideItem(id: item.id) }
                }
            } else {
                showControl("Leading", label: "Show \(item.title) in Leading block") { _ = model.showItem(id: item.id, in: .leading, availableIDs: availableIDs) }
                showControl("Trailing", label: "Show \(item.title) in Trailing block") { _ = model.showItem(id: item.id, in: .trailing, availableIDs: availableIDs) }
            }
        }
    }

    private func iconControl(_ symbol: String, enabled: Bool, tint: Color = InkTheme.textPrimary, label: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol).font(.caption.weight(.semibold))
                .foregroundStyle(enabled ? tint : InkTheme.textTertiary).inkMinimumTapTarget()
        }
        .buttonStyle(.plain).disabled(!enabled).accessibilityLabel(label)
    }

    private func showControl(_ title: String, label: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title).font(.caption.weight(.medium)).foregroundStyle(accentTheme.override.primaryColor)
                .padding(.horizontal, 8).inkMinimumTapTarget()
        }
        .buttonStyle(.plain).accessibilityLabel(label)
    }
}
