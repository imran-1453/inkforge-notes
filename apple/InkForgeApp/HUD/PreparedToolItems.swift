import SwiftUI

/// SwiftUI can ask ForEach for a child during layout on AsyncRenderer.
/// Build these small tool rows on the main actor, retaining the original IDs.
/// The escaping callback only returns a value and never reads the editor model.
@MainActor
func preparedToolItems<Data: Sequence, ID: Hashable, Content: View>(
    _ data: Data, id: KeyPath<Data.Element, ID>,
    @ViewBuilder content: (Data.Element) -> Content
) -> some View {
    let items = data.map { PreparedToolItem(id: $0[keyPath: id], content: content($0)) }
    return ForEach(items, content: PreparedToolItem<ID, Content>.view)
}

private struct PreparedToolItem<ID: Hashable, Content: View>: Identifiable {
    let id: ID
    let content: Content

    nonisolated static func view(_ item: Self) -> Content { item.content }
}
