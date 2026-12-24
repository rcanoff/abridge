import AppKit
import SwiftUI

struct MenuBarNativeMenuView: View {
    @Bindable var serverStore: ServerStore
    @Bindable var settingsStore: SettingsStore
    let inSetup: Bool
    let presentationStore: AppPresentationStore
    let updaterService: SparkleUpdaterService
    let appQuitter: any AppQuitting

    var body: some View {
        let status = MenuBarServerStatus(serverStore.runState, isPaused: settingsStore.isPaused)
        Button("Open ABridge", systemImage: "macwindow") { open(.overview) }

        Divider()

        Label {
            if serverStore.clients.isEmpty {
                Text(status.label)
            } else {
                Text("\(status.label) · \(serverStore.clients.count) authenticated")
            }
        } icon: {
            Image(systemName: status.symbol)
                .symbolRenderingMode(.palette)
                .foregroundStyle(status.color)
        }
        .disabled(true)

        Button("\(settingsStore.serverActionTitle) Server", systemImage: status.actionSymbol) {
            Task { await settingsStore.toggleServer() }
        }
        .disabled(serverStore.isStarting)

        Button("Copy MCP Endpoint", systemImage: "doc.on.doc") { copyEndpoint() }
            .disabled(!settingsStore.canConfigureAgent)

        Divider()
        Group {
            Button("Manage Agents…", systemImage: "cpu") { open(.overview) }
            Button("macOS Access…", systemImage: "checkmark.shield") { open(.permissions) }
            Button("Recent Activity…", systemImage: "waveform.path.ecg") { open(.activity) }
            Button("Mail Accounts…", systemImage: "envelope") { open(.mail) }
            Button("MCP Server…", systemImage: "server.rack") { open(.mcp) }
            Button("General Settings…", systemImage: "gearshape") { open(.general) }
                .keyboardShortcut(",")
        }
        .disabled(inSetup)

        Divider()

        Button(updaterService.updateTitle, systemImage: "arrow.triangle.2.circlepath") {
            updaterService.checkForUpdates()
        }
        .disabled(!updaterService.canCheckForUpdates)

        Button("Quit ABridge", systemImage: "power") {
            appQuitter.terminate()
        }
        .disabled(AppQuitCoordinator.isQuitDisabled(serverStore: serverStore))
    }

    private func open(_ tab: SettingsTab) {
        settingsStore.selectedTab = tab
        presentationStore.requestSettingsWindow()
    }

    private func copyEndpoint() {
        guard settingsStore.canConfigureAgent else { return }
        let endpoint = settingsStore.endpointURL
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(endpoint, forType: .string)
    }
}
