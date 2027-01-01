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
                WindowRootView(environment: environment, services: services)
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
        .task { await environment.start() }
    }
}

private struct WindowRootView: View {
    let environment: AppEnvironment
    let services: AppServices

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
        .task {
            if router == nil {
                router = AppDocumentRouter(environment: environment, services: services)
            }
        }
    }
}
