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
        // The whole row opens the menu, as people expect it in a form.
        Menu {
            Picker(title, selection: $selection) {
                preparedToolItems(options, id: \.value) { Text($0.name).tag($0.value) }
            }
        } label: {
            layout {
                Text(title).foregroundStyle(InkTheme.textPrimary)
                if !isLarge { Spacer(minLength: 12) }
                HStack(spacing: 4) {
                    Text(currentName)
                    Image(systemName: "chevron.up.chevron.down").imageScale(.small)
                }
                .foregroundStyle(InkTheme.accentPrimary())
            }
            .multilineTextAlignment(.leading)
            .frame(maxWidth: .infinity, alignment: .leading)
            .inkMinimumTapTarget(alignment: .leading)
        }
        .accessibilityLabel(title)
        .accessibilityValue(currentName)
    }

    private var currentName: String {
        options.first { $0.value == selection }?.name ?? ""
    }
}
