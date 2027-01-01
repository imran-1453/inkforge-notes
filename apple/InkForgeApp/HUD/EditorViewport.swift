import SwiftUI

/// The scroll view owns the transform. Only the page number and zoom HUD observe its changes.
@MainActor
@Observable
final class EditorViewport {
    @ObservationIgnored weak var scroll: PageStackScrollView?
    private(set) var index = 0
    private(set) var percent = 100
    private(set) var locked = false
    private(set) var showingZoom = false
    @ObservationIgnored private var lastZoom: CGFloat?
    @ObservationIgnored private var hideTask: Task<Void, Never>?

    func report(page: Int, zoom: CGFloat, pinching: Bool) {
        if page != index { index = page }
        guard lastZoom != zoom else { return }
        let initial = lastZoom == nil
        lastZoom = zoom
        percent = Int((zoom * 100).rounded())
        if pinching {
            hideTask?.cancel()
            hideTask = nil
            showingZoom = true
        } else if !initial { showZoom() }
    }

    func toggleLock() {
        locked.toggle()
        scroll?.setZoomLocked(locked)
        showZoom()
    }

    func showZoom() {
        hideTask?.cancel()
        showingZoom = true
        guard !locked else { return }
        hideTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(2500))
            guard !Task.isCancelled else { return }
            self?.showingZoom = false
        }
    }
}

struct ViewportMenu: View {
    @Binding var mode: ViewportMode
    let viewport: EditorViewport
    let read: () -> Void

    var body: some View {
        Menu {
            Picker("Page Layout", selection: $mode) {
                Text("Vertical Continuous").tag(ViewportMode.verticalContinuous)
                Text("Horizontal Continuous").tag(ViewportMode.horizontalContinuous)
                Text("Single Page").tag(ViewportMode.singlePage)
            }
            .pickerStyle(.inline)
            Section {
                Button("Reading Mode", systemImage: "book", action: read)
                Button(viewport.locked ? "Unlock Zoom" : "Lock Zoom",
                       systemImage: viewport.locked ? "lock.open" : "lock", action: viewport.toggleLock)
                Menu("Zoom", systemImage: "magnifyingglass") {
                    ZoomChoices(viewport: viewport)
                }
            }
        } label: {
            Image(systemName: "rectangle.split.2x1").inkMinimumTapTarget()
        }
        .accessibilityLabel("View Options")
        .accessibilityIdentifier("editor.view")
    }
}

private struct ZoomChoices: View {
    let viewport: EditorViewport

    var body: some View {
        Button("Fit Width") { apply(.fitWidth) }
        Button("Fit Page") { apply(.fitPage) }
        preparedToolItems([100, 150, 200, 300], id: \.self) { value in
            Button("\(value)%") { apply(.percent(CGFloat(value) / 100)) }
        }
    }

    private func apply(_ preset: ZoomPreset) {
        viewport.scroll?.zoom(to: preset)
        viewport.showZoom()
    }
}

struct ZoomLockView: View {
    let viewport: EditorViewport
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        HStack(spacing: 0) {
            Menu {
                ZoomChoices(viewport: viewport)
            } label: {
                Text("\(viewport.percent)%").monospacedDigit().inkMinimumTapTarget()
            }
            .accessibilityLabel("Zoom \(viewport.percent) percent")
            .accessibilityIdentifier("editor.zoom")
            Button(action: viewport.toggleLock) {
                Image(systemName: viewport.locked ? "lock.fill" : "lock.open")
                    .inkMinimumTapTarget()
            }
            .accessibilityLabel(viewport.locked ? "Unlock Zoom" : "Lock Zoom")
            .accessibilityIdentifier("editor.lock")
        }
        .font(.subheadline.weight(.semibold))
        .foregroundStyle(InkTheme.textPrimary)
        .padding(.leading, 12)
        .padding(.trailing, 4)
        .inkGlassCapsuleSurface()
        .opacity(viewport.showingZoom ? 1 : 0)
        .animation(reduceMotion ? nil : .easeInOut(duration: 0.15), value: viewport.showingZoom)
        .allowsHitTesting(viewport.showingZoom)
        .accessibilityHidden(!viewport.showingZoom)
    }
}

struct PageIndicatorView: View {
    let viewport: EditorViewport
    let count: Int
    @State private var jumping = false
    @State private var number = ""

    private var target: Int? {
        guard let value = Int(number), (1...count).contains(value) else { return nil }
        return value - 1
    }

    var body: some View {
        HStack(spacing: 0) {
            arrow(-1)
            Button {
                number = ""
                jumping = true
            } label: {
                Text("\(viewport.index + 1) / \(count)")
                    .font(.subheadline.weight(.medium)).monospacedDigit()
                    .inkMinimumTapTarget()
            }
            .accessibilityLabel("Page \(viewport.index + 1) of \(count)")
            .accessibilityHint("Jump to page")
            .accessibilityIdentifier("editor.number")
            .alert("Go to Page", isPresented: $jumping) {
                TextField("Page number", text: $number).keyboardType(.numberPad)
                Button("Go") { if let target { viewport.scroll?.jump(to: target) } }
                    .disabled(target == nil)
                Button("Cancel", role: .cancel) {}
            } message: {
                Text("Enter a page from 1 to \(count).")
            }
            arrow(1)
        }
    }

    private func arrow(_ step: Int) -> some View {
        let index = viewport.index + step
        return Button { viewport.scroll?.jump(to: index) } label: {
            Image(systemName: step < 0 ? "chevron.backward" : "chevron.forward")
                .inkMinimumTapTarget()
        }
        .disabled(!(0..<count).contains(index))
        .accessibilityLabel(step < 0 ? "Previous Page" : "Next Page")
        .accessibilityIdentifier(step < 0 ? "editor.previous" : "editor.next")
    }
}
