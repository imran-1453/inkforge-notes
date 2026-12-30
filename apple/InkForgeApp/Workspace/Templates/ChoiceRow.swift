import SwiftUI

/// A named choice from a menu. The name stays visible, and at the largest text sizes the value
/// moves below it instead of breaking inside words.
struct ChoiceRow<Value: Hashable>: View {
    let title: String
    let options: [(value: Value, name: String)]
    @Binding var selection: Value
    @Environment(\.dynamicTypeSize) private var textSize

    init(_ title: String, selection: Binding<Value>, options: [(value: Value, name: String)]) {
        self.title = title
        self.options = options
        _selection = selection
    }

    var body: some View {
        let isLarge = textSize.isAccessibilitySize
        let layout = isLarge
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout())
        layout {
            Text(title).accessibilityHidden(true)
            if !isLarge { Spacer(minLength: 12) }
            Menu {
                Picker(title, selection: $selection) {
                    preparedToolItems(options, id: \.value) { Text($0.name).tag($0.value) }
                }
            } label: {
                HStack(spacing: 4) {
                    Text(currentName).multilineTextAlignment(.leading)
                    Image(systemName: "chevron.up.chevron.down").imageScale(.small)
                }
                .foregroundStyle(InkTheme.accentPrimary())
                .inkMinimumTapTarget()
                .contentShape(Rectangle())
            }
            .accessibilityLabel(title)
            .accessibilityValue(currentName)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var currentName: String {
        options.first { $0.value == selection }?.name ?? ""
    }
}
