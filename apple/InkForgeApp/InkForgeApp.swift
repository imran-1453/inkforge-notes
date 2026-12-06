import InkColdBridge
import InkCoreFFI
import SwiftUI

@main
struct InkForgeApp: App {
    var body: some Scene {
        WindowGroup {
            BootstrapDiagnosticsView()
        }
    }
}

private struct BootstrapDiagnosticsView: View {
    private let hotAbiVersion = ink_core_abi_version()
    private let coldAbiVersion = coldPathAbiVersion()
    private let containerFormatVersion = coldPathFormatVersion()

    var body: some View {
        VStack(spacing: 12) {
            Text("InkForge Notes")
                .font(.largeTitle.bold())
            Text("Hot C-ABI v\(hotAbiVersion) • Cold UniFFI v\(coldAbiVersion)")
                .font(.footnote.monospaced())
            Text(".lnote Container Format v\(containerFormatVersion)")
                .font(.footnote.monospaced())
                .foregroundStyle(.secondary)
        }
        .padding()
    }
}
