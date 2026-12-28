import CoreGraphics
import Foundation
import Observation

/// Visual layout mode for the editor toolbars (CONTRACTS.md Section 8.1).
public enum ToolbarStyle: String, CaseIterable, Codable, Hashable, Identifiable, Sendable {
    case floating, topSticky
    public var id: String { rawValue }
    public var title: String { self == .floating ? "Floating" : "Top Sticky" }
    public var systemImage: String { self == .floating ? "rectangle.inset.filled" : "menubar.rectangle" }
    public var toggled: ToolbarStyle { self == .floating ? .topSticky : .floating }
}

/// Edge where the floating pen case can dock (CONTRACTS.md Section 8.1).
public enum DockEdge: String, CaseIterable, Codable, Hashable, Identifiable, Sendable {
    case top, bottom, leading, trailing
    public var id: String { rawValue }
    public var orientation: PenCaseOrientation { (self == .top || self == .bottom) ? .horizontal : .vertical }
    public func accessibleTitle(isRightToLeft: Bool = false) -> String {
        switch self {
        case .top: "Top"
        case .bottom: "Bottom"
        case .leading: isRightToLeft ? "Right" : "Left"
        case .trailing: isRightToLeft ? "Left" : "Right"
        }
    }
}

/// Logical container for a toolbar action item.
public enum ToolbarBlock: String, CaseIterable, Hashable, Sendable {
    case leading, trailing, hidden
}

/// Host-supplied description of an available toolbar action button.
public struct ToolbarItemSpec: Identifiable, Sendable {
    public let id: String
    public let title: String
    public let systemImage: String
    public let isEnabled: Bool
    public let isSelected: Bool
    public let action: @MainActor () -> Void

    public init(id: String, title: String, systemImage: String, isEnabled: Bool = true, isSelected: Bool = false, action: @escaping @MainActor () -> Void) {
        self.id = id
        self.title = title
        self.systemImage = systemImage
        self.isEnabled = isEnabled
        self.isSelected = isSelected
        self.action = action
    }
}

/// Optional pen-case callbacks shared across toolbar host views.
@MainActor
public struct ToolbarPenCaseCallbacks {
    public var onOpenSlotSettings: ((PenSlotPayload) -> Void)?
    public var onRequestAddTool: (() -> Void)?
    public var onRequestThicknessPopover: ((Int, Float) -> Void)?
    public var onRequestAddColor: (() -> Void)?
    public init(onOpenSlotSettings: ((PenSlotPayload) -> Void)? = nil, onRequestAddTool: (() -> Void)? = nil, onRequestThicknessPopover: ((Int, Float) -> Void)? = nil, onRequestAddColor: (() -> Void)? = nil) {
        self.onOpenSlotSettings = onOpenSlotSettings
        self.onRequestAddTool = onRequestAddTool
        self.onRequestThicknessPopover = onRequestThicknessPopover
        self.onRequestAddColor = onRequestAddColor
    }
}

/// Available items resolved into visible leading/trailing blocks and hidden items.
public struct ResolvedToolbarBlocks: Sendable {
    public let leading: [ToolbarItemSpec]
    public let trailing: [ToolbarItemSpec]
    public let hidden: [ToolbarItemSpec]
}

/// Pure result describing which item IDs fit directly on the bar and which move to `•••`.
public struct ToolbarBarLayoutPlan: Equatable, Sendable {
    public let visibleLeadingIDs: [String]
    public let visibleTrailingIDs: [String]
    public let overflowIDs: [String]
}

/// Pure width-fitting and overflow calculation for sticky and floating function bars.
public enum ToolbarOverflowLayout: Sendable {
    public static func plan(
        leadingIDs: [String], trailingIDs: [String], hiddenIDs: [String],
        availableWidth: CGFloat, itemWidth: CGFloat = 44, itemSpacing: CGFloat = 4,
        blockGap: CGFloat = 12, pinnedIDs: Set<String> = [ToolbarModel.pinnedBackItemID]
    ) -> ToolbarBarLayoutPlan {
        let safeWidth = availableWidth.isFinite ? max(availableWidth, 0) : 0
        let step = itemWidth.isFinite ? max(itemWidth, 1) : 44
        let spacing = itemSpacing.isFinite ? max(itemSpacing, 0) : 0
        let gap = blockGap.isFinite ? max(blockGap, 0) : 0
        var seen = Set<String>()
        var visLead = leadingIDs.filter { !$0.isEmpty && seen.insert($0).inserted }
        var visTrail = trailingIDs.filter { !$0.isEmpty && seen.insert($0).inserted }
        let cleanHidden = hiddenIDs.filter { !$0.isEmpty && !pinnedIDs.contains($0) && seen.insert($0).inserted }
        var spilledTrail: [String] = []
        var spilledLead: [String] = []

        func neededWidth() -> CGFloat {
            let leadW = visLead.isEmpty ? 0 : CGFloat(visLead.count) * step + CGFloat(visLead.count - 1) * spacing
            let trailW = visTrail.isEmpty ? 0 : CGFloat(visTrail.count) * step + CGFloat(visTrail.count - 1) * spacing
            return leadW + ((!visLead.isEmpty && !visTrail.isEmpty) ? gap : 0) + trailW
        }

        while neededWidth() > safeWidth {
            if let idx = visTrail.lastIndex(where: { !pinnedIDs.contains($0) }) {
                spilledTrail.append(visTrail.remove(at: idx))
            } else if let idx = visLead.lastIndex(where: { !pinnedIDs.contains($0) }) {
                spilledLead.append(visLead.remove(at: idx))
            } else {
                break
            }
        }
        return ToolbarBarLayoutPlan(visibleLeadingIDs: visLead, visibleTrailingIDs: visTrail, overflowIDs: Array(spilledLead.reversed() + spilledTrail.reversed() + cleanHidden))
    }

    public static func planSingleRow(itemIDs: [String], hiddenIDs: [String], availableWidth: CGFloat, itemWidth: CGFloat = 44, itemSpacing: CGFloat = 4, pinnedIDs: Set<String> = [ToolbarModel.pinnedBackItemID]) -> ToolbarBarLayoutPlan {
        plan(leadingIDs: itemIDs, trailingIDs: [], hiddenIDs: hiddenIDs, availableWidth: availableWidth, itemWidth: itemWidth, itemSpacing: itemSpacing, blockGap: 0, pinnedIDs: pinnedIDs)
    }
}

/// Pure geometry helpers for 4-edge docking, 72pt snap threshold, and safe-area clamping.
public enum ToolbarDockingGeometry: Sendable {
    public static let snapThreshold: CGFloat = 72
    public static let edgeInset: CGFloat = 12

    public static func nearestEdge(for point: CGPoint, in safeRect: CGRect, snapThreshold: CGFloat = snapThreshold, isRightToLeft: Bool = false) -> DockEdge? {
        guard safeRect.width > 0, safeRect.height > 0, point.x.isFinite, point.y.isFinite, snapThreshold.isFinite, snapThreshold >= 0 else { return nil }
        let leftDist = max(0, point.x - safeRect.minX)
        let rightDist = max(0, safeRect.maxX - point.x)
        let candidates: [(DockEdge, CGFloat)] = [
            (.top, max(0, point.y - safeRect.minY)), (.bottom, max(0, safeRect.maxY - point.y)),
            (.leading, isRightToLeft ? rightDist : leftDist), (.trailing, isRightToLeft ? leftDist : rightDist),
        ]
        guard let best = candidates.min(by: { $0.1 < $1.1 }), best.1 <= snapThreshold else { return nil }
        return best.0
    }

    public static func clampedCenter(_ point: CGPoint, itemSize: CGSize, in safeRect: CGRect, inset: CGFloat = edgeInset) -> CGPoint {
        let pad = inset.isFinite ? max(inset, 0) : edgeInset
        let halfW = itemSize.width.isFinite ? max(itemSize.width, 0) * 0.5 : 0
        let halfH = itemSize.height.isFinite ? max(itemSize.height, 0) * 0.5 : 0
        let (minX, maxX) = (safeRect.minX + pad + halfW, safeRect.maxX - pad - halfW)
        let (minY, maxY) = (safeRect.minY + pad + halfH, safeRect.maxY - pad - halfH)
        return CGPoint(
            x: (minX <= maxX && point.x.isFinite) ? min(max(point.x, minX), maxX) : safeRect.midX,
            y: (minY <= maxY && point.y.isFinite) ? min(max(point.y, minY), maxY) : safeRect.midY
        )
    }

    public static func dockedCenter(for edge: DockEdge, itemSize: CGSize, in safeRect: CGRect, inset: CGFloat = edgeInset, topClearance: CGFloat = 0, isRightToLeft: Bool = false) -> CGPoint {
        let usableTop = min(safeRect.minY + (topClearance.isFinite ? max(topClearance, 0) : 0), safeRect.maxY)
        let usable = CGRect(x: safeRect.minX, y: usableTop, width: safeRect.width, height: max(0, safeRect.maxY - usableTop))
        let raw: CGPoint = switch edge {
        case .top: CGPoint(x: usable.midX, y: usable.minY)
        case .bottom: CGPoint(x: usable.midX, y: usable.maxY)
        case .leading: CGPoint(x: isRightToLeft ? usable.maxX : usable.minX, y: usable.midY)
        case .trailing: CGPoint(x: isRightToLeft ? usable.minX : usable.maxX, y: usable.midY)
        }
        return clampedCenter(raw, itemSize: itemSize, in: usable, inset: inset)
    }
}

/// `@Observable`, `@MainActor` controller around `ToolbarLayoutPayload`.
/// Never emits a payload that Rust `validate_toolbar_layout` rejects.
@Observable
@MainActor
public final class ToolbarModel {
    public nonisolated static let pinnedBackItemID = "back"
    public static let sidebarWidthRange: ClosedRange<Float> = 240.0...440.0
    private static let validSidebarEdges = Set(["leading", "trailing"])
    private static let validSidebarPresentations = Set(["sidebar", "sheet"])

    public private(set) var payload: ToolbarLayoutPayload
    public var onChange: ((ToolbarLayoutPayload) -> Void)?

    public init(payload: ToolbarLayoutPayload = ToolbarModel.defaultPayload(), onChange: ((ToolbarLayoutPayload) -> Void)? = nil) {
        self.payload = Self.sanitized(payload)
        self.onChange = onChange
    }

    public var style: ToolbarStyle { ToolbarStyle(rawValue: payload.style) ?? .floating }
    public var dockEdge: DockEdge { DockEdge(rawValue: payload.pen_case_dock_edge) ?? .trailing }
    public var isPenCaseCollapsed: Bool { payload.pen_case_collapsed }
    public var isQuickExtensionExpanded: Bool { payload.floating_quick_extension_expanded }
    public var leadingToolIDs: [String] { payload.leading_tool_ids }
    public var trailingToolIDs: [String] { payload.trailing_tool_ids }
    public var hiddenToolIDs: [String] { payload.hidden_tool_ids }

    public func setStyle(_ newStyle: ToolbarStyle) { applyMutation { $0.style = newStyle.rawValue } }
    public func toggleStyle() { setStyle(style.toggled) }
    public func setDockEdge(_ edge: DockEdge) { applyMutation { $0.pen_case_dock_edge = edge.rawValue } }
    public func setPenCaseCollapsed(_ collapsed: Bool) { applyMutation { $0.pen_case_collapsed = collapsed } }
    public func setQuickExtensionExpanded(_ expanded: Bool) { applyMutation { $0.floating_quick_extension_expanded = expanded } }
    public func toggleQuickExtension() { setQuickExtensionExpanded(!isQuickExtensionExpanded) }
    public func setReadingFocusMode(_ enabled: Bool) { applyMutation { $0.reading_focus_mode = enabled } }
    public func canHideItem(id: String) -> Bool { id != Self.pinnedBackItemID }

    @discardableResult
    public func hideItem(id: String) -> Bool { moveItem(id: id, to: .hidden) }

    @discardableResult
    public func showItem(id: String, in block: ToolbarBlock = .trailing, availableIDs: [String] = []) -> Bool {
        moveItem(id: id, to: block, at: nil, availableIDs: availableIDs)
    }

    @discardableResult
    public func moveItem(id: String, to targetBlock: ToolbarBlock, at visibleIndex: Int? = nil, availableIDs: [String] = []) -> Bool {
        let trimmed = id.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, targetBlock != .hidden || canHideItem(id: trimmed) else { return false }
        let known = Self.cleanSet(availableIDs)
        let path = Self.keyPath(for: targetBlock)
        applyMutation { cfg in
            if !known.isEmpty { Self.materializeUnrecorded(availableIDs, into: &cfg) }
            cfg.leading_tool_ids.removeAll { $0 == trimmed }
            cfg.trailing_tool_ids.removeAll { $0 == trimmed }
            cfg.hidden_tool_ids.removeAll { $0 == trimmed }
            if let visibleIndex, !known.isEmpty {
                var visible = cfg[keyPath: path].filter { known.contains($0) }
                visible.insert(trimmed, at: min(max(visibleIndex, 0), visible.count))
                cfg[keyPath: path] = Self.replacingVisibleOrder(in: cfg[keyPath: path], availableSet: known, newVisibleOrder: visible)
            } else {
                cfg[keyPath: path].append(trimmed)
            }
        }
        return true
    }

    @discardableResult
    public func moveItemWithinBlock(id: String, block: ToolbarBlock, offset: Int, availableIDs: [String]) -> Bool {
        guard offset != 0 else { return false }
        let known = Self.cleanSet(availableIDs)
        var cfg = payload
        if !known.isEmpty { Self.materializeUnrecorded(availableIDs, into: &cfg) }
        let rawList = cfg[keyPath: Self.keyPath(for: block)]
        let visible = known.isEmpty ? rawList : rawList.filter { known.contains($0) }
        guard let src = visible.firstIndex(of: id), visible.indices.contains(src + offset) else { return false }
        return moveItem(id: id, to: block, at: src + offset, availableIDs: availableIDs)
    }

    @discardableResult
    public func reorderBlock(_ block: ToolbarBlock, visibleIDs: [String], availableIDs: [String]) -> Bool {
        let known = Self.cleanSet(availableIDs)
        let cleaned = visibleIDs.filter { block != .hidden || canHideItem(id: $0) }
        let path = Self.keyPath(for: block)
        applyMutation { cfg in
            if !known.isEmpty { Self.materializeUnrecorded(availableIDs, into: &cfg) }
            cfg[keyPath: path] = known.isEmpty ? cleaned : Self.replacingVisibleOrder(in: cfg[keyPath: path], availableSet: known, newVisibleOrder: cleaned)
        }
        return true
    }

    public func swapLeadingAndTrailing(availableIDs: [String] = []) {
        applyMutation { cfg in
            if !availableIDs.isEmpty { Self.materializeUnrecorded(availableIDs, into: &cfg) }
            swap(&cfg.leading_tool_ids, &cfg.trailing_tool_ids)
        }
    }

    public func resetToDefaults() {
        let defaults = Self.defaultPayload()
        guard payload != defaults else { return }
        payload = defaults
        onChange?(payload)
    }

    /// Resolves host-supplied items against the stored payload while leaving unknown payload IDs untouched.
    public func resolvedBlocks(from availableItems: [ToolbarItemSpec]) -> ResolvedToolbarBlocks {
        var byID: [String: ToolbarItemSpec] = [:]
        var ordered: [ToolbarItemSpec] = []
        for item in availableItems {
            let trimmed = item.id.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty, byID[trimmed] == nil else { continue }
            byID[trimmed] = item
            ordered.append(item)
        }
        var placed = Set<String>()
        let leading = payload.leading_tool_ids.compactMap { id in (byID[id] != nil && placed.insert(id).inserted) ? byID[id] : nil }
        var trailing = payload.trailing_tool_ids.compactMap { id in (byID[id] != nil && placed.insert(id).inserted) ? byID[id] : nil }
        let hidden = payload.hidden_tool_ids.compactMap { id in (id != Self.pinnedBackItemID && byID[id] != nil && placed.insert(id).inserted) ? byID[id] : nil }
        trailing.append(contentsOf: ordered.filter { !placed.contains($0.id) })
        return ResolvedToolbarBlocks(leading: leading, trailing: trailing, hidden: hidden)
    }

    /// Exact defaults matching `crates/ink-storage/src/ui_prefs_repo.rs` (`ToolbarLayoutConfig::default`).
    public static func defaultPayload() -> ToolbarLayoutPayload {
        ToolbarLayoutPayload(
            schema_version: 1, style: ToolbarStyle.floating.rawValue, pen_case_dock_edge: DockEdge.trailing.rawValue,
            pen_case_collapsed: false, floating_quick_extension_expanded: true,
            leading_tool_ids: ["back", "sidebar", "undo", "redo"], trailing_tool_ids: ["appearance", "search", "audio", "share"],
            hidden_tool_ids: ["ruler", "laser"], sidebar_edge: "leading", sidebar_width_pt: 300.0,
            sidebar_presentation: "sidebar", reading_focus_mode: false
        )
    }

    /// Mirrors Rust `validate_toolbar_layout` in `ui_prefs_repo.rs`.
    public static func validate(_ cfg: ToolbarLayoutPayload) -> [String] {
        var errors: [String] = []
        if cfg.schema_version == 0 { errors.append("schema_version") }
        if ToolbarStyle(rawValue: cfg.style) == nil { errors.append("style") }
        if DockEdge(rawValue: cfg.pen_case_dock_edge) == nil { errors.append("pen_case_dock_edge") }
        if !validSidebarEdges.contains(cfg.sidebar_edge) { errors.append("sidebar_edge") }
        if !validSidebarPresentations.contains(cfg.sidebar_presentation) { errors.append("sidebar_presentation") }
        if !cfg.sidebar_width_pt.isFinite || !sidebarWidthRange.contains(cfg.sidebar_width_pt) { errors.append("sidebar_width_pt") }
        return errors
    }

    public static func sanitized(_ input: ToolbarLayoutPayload) -> ToolbarLayoutPayload {
        var out = input
        out.schema_version = max(out.schema_version, 1)
        if ToolbarStyle(rawValue: out.style) == nil { out.style = ToolbarStyle.floating.rawValue }
        if DockEdge(rawValue: out.pen_case_dock_edge) == nil { out.pen_case_dock_edge = DockEdge.trailing.rawValue }
        if !validSidebarEdges.contains(out.sidebar_edge) { out.sidebar_edge = "leading" }
        if !validSidebarPresentations.contains(out.sidebar_presentation) { out.sidebar_presentation = "sidebar" }
        out.sidebar_width_pt = out.sidebar_width_pt.isFinite ? min(max(out.sidebar_width_pt, sidebarWidthRange.lowerBound), sidebarWidthRange.upperBound) : 300.0
        var seen = Set<String>()
        out.leading_tool_ids = cleanIDs(out.leading_tool_ids, seen: &seen)
        out.trailing_tool_ids = cleanIDs(out.trailing_tool_ids, seen: &seen)
        var cleanHidden: [String] = []
        for id in cleanIDs(out.hidden_tool_ids, seen: &seen) {
            if id == pinnedBackItemID { out.leading_tool_ids.insert(id, at: 0) } else { cleanHidden.append(id) }
        }
        out.hidden_tool_ids = cleanHidden
        return out
    }

    private func applyMutation(_ mutate: (inout ToolbarLayoutPayload) -> Void) {
        var next = payload
        mutate(&next)
        next = Self.sanitized(next)
        guard next != payload else { return }
        payload = next
        onChange?(payload)
    }

    private static func cleanSet(_ ids: [String]) -> Set<String> {
        Set(ids.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty })
    }

    private static func cleanIDs(_ ids: [String], seen: inout Set<String>) -> [String] {
        ids.compactMap { raw in
            let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            return (!trimmed.isEmpty && seen.insert(trimmed).inserted) ? trimmed : nil
        }
    }

    private static func materializeUnrecorded(_ availableIDs: [String], into cfg: inout ToolbarLayoutPayload) {
        let existing = Set(cfg.leading_tool_ids + cfg.trailing_tool_ids + cfg.hidden_tool_ids)
        for raw in availableIDs {
            let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty && !existing.contains(trimmed) { cfg.trailing_tool_ids.append(trimmed) }
        }
    }

    private static func replacingVisibleOrder(in stored: [String], availableSet: Set<String>, newVisibleOrder: [String]) -> [String] {
        var result: [String] = []
        var idx = 0
        for id in stored {
            if availableSet.contains(id) {
                guard idx < newVisibleOrder.count else { continue }
                result.append(newVisibleOrder[idx])
                idx += 1
            } else {
                result.append(id)
            }
        }
        result.append(contentsOf: newVisibleOrder.dropFirst(idx))
        return result
    }

    private static func keyPath(for block: ToolbarBlock) -> WritableKeyPath<ToolbarLayoutPayload, [String]> {
        switch block {
        case .leading: \.leading_tool_ids
        case .trailing: \.trailing_tool_ids
        case .hidden: \.hidden_tool_ids
        }
    }
}
