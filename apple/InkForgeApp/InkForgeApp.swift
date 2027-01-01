import SwiftUI

@main
struct InkForgeApp: App {
    @State private var environment = AppEnvironment()

    init() {
        #if DEBUG && targetEnvironment(simulator)
        // Context menus on a slow CI simulator can hang in their opening animation.
        if ProcessInfo.processInfo.arguments.contains("-InkUITestNoAnimations") {
            UIView.setAnimationsEnabled(false)
        }
        #endif
    }

    var body: some Scene {
        WindowGroup {
            LaunchView(environment: environment)
        }
    }
}

private struct LaunchView: View {
    let environment: AppEnvironment
    @State private var pendingPdfURL: URL?

    var body: some View {
        Group {
            switch environment.phase {
            case .starting:
                ProgressView {
                    Text("Starting…")
                        .foregroundStyle(InkTheme.textPrimary)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(InkTheme.surfaceGrouped.ignoresSafeArea())
            case .ready(let services):
                WindowRootView(
                    environment: environment,
                    services: services,
                    pendingPdfURL: $pendingPdfURL
                )
            case .failed(let message):
                ContentUnavailableView {
                    Label("InkForge Notes Could Not Start", systemImage: "exclamationmark.triangle")
                } description: {
                    Text(message)
                } actions: {
                    Button {
                        Task { await environment.start() }
                    } label: {
                        Text("Try Again").inkMinimumTapTarget()
                    }
                    .buttonStyle(.borderedProminent)
                }
            }
        }
        .onOpenURL { url in
            guard url.isFileURL, url.pathExtension.lowercased() == "pdf" else { return }
            pendingPdfURL = url
        }
        .task { await environment.start() }
    }
}

private struct WindowRootView: View {
    let environment: AppEnvironment
    let services: AppServices
    @Binding var pendingPdfURL: URL?

    @State private var router: AppDocumentRouter?

    var body: some View {
        Group {
            if let router {
                if let note = router.openedNote {
                    EditorScreen(note: note, services: services) { router.close() }
                        .tint(router.workspace.activeAccentTheme.override.primaryColor)
                        .preferredColorScheme(router.workspace.preferredColorScheme)
                } else {
                    WorkspaceRootView(viewModel: router.workspace)
                        .environment(\.notePictureEnvironment, environment)
                }
            } else {
                ProgressView()
            }
        }
        .onChange(of: environment.workspaceRevision) {
            router?.workspace.reload()
        }
        .onChange(of: pendingPdfURL) { _, _ in
            consumePendingPdfIfReady()
        }
        .onChange(of: router?.openedNote?.id) { _, _ in
            consumePendingPdfIfReady()
        }
        .task {
            if router == nil {
                router = AppDocumentRouter(environment: environment, services: services)
                consumePendingPdfIfReady()
            }
        }
    }

    private func consumePendingPdfIfReady() {
        guard let router, router.openedNote == nil, let url = pendingPdfURL else { return }
        pendingPdfURL = nil
        router.workspace.importPdf(from: url)
    }
}
