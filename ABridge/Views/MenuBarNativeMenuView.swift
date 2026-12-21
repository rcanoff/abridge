import AppKit
import SwiftUI

struct MenuBarNativeMenuView: View {
    @Bindable var serverStore: ServerStore
    @Bindable var settingsStore: SettingsStore
    let permissionsStore: PermissionsStore
    let appStore: AppStore
    let calendarSharingStore: CalendarSharingStore
    let inSetup: Bool
    let presentationStore: AppPresentationStore
    let updaterService: SparkleUpdaterService
    let appQuitter: any AppQuitting

    var body: some View {
        Button("Open ABridge") { open(.overview) }

        Divider()

        Button {} label: {
            statusLabel
        }
        .disabled(true)

        Button("\(settingsStore.serverActionTitle) Server") {
            Task { await settingsStore.toggleServer() }
        }
        .disabled(serverStore.isStarting)

        Button("Copy MCP Endpoint") { copyEndpoint() }
            .disabled(!settingsStore.canConfigureAgent)

        Divider()
        Group {
            Button("Manage Permissions…") { open(.permissions) }
            if let kind = firstIssue {
                Button("Review \(kind.title) Access…") {
                    settingsStore.reviewPermissions(for: kind)
                    presentationStore.requestSettingsWindow()
                }
            }
            Button("Recent Activity…") { open(.activity) }
        }
        .disabled(inSetup)

        Divider()

        Button(updaterService.updateTitle) {
            updaterService.checkForUpdates()
        }
        .disabled(!updaterService.canCheckForUpdates)

        Button("Quit ABridge") {
            appQuitter.terminate()
        }
        .disabled(AppQuitCoordinator.isQuitDisabled(serverStore: serverStore))
    }

    private var firstIssue: ProviderPermissionKind? {
        ProviderPermissionKind.allCases.first {
            permissionsStore.summary(for: $0, appStore: appStore, calendarSharingStore: calendarSharingStore)
                .issue != nil
        }
    }

    private func open(_ tab: SettingsTab) {
        settingsStore.selectedTab = tab
        presentationStore.requestSettingsWindow()
    }

    private var statusLabel: some View {
        let runState = serverStore.runState
        let label = settingsStore.isPaused ? "MCP Server Paused" : MenuBarMCPStatusFormatting.statusLabel(for: runState)
        let color = settingsStore.isPaused ? Color.orange : MenuBarMCPStatusFormatting.statusColor(for: runState)

        return HStack(spacing: 6) {
            Circle()
                .fill(color)
                .frame(width: 8, height: 8)
                .accessibilityHidden(true)
            Text(label)
            if !serverStore.clients.isEmpty {
                Text("· \(serverStore.clients.count) authenticated")
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel(label)
    }

    private func copyEndpoint() {
        guard settingsStore.canConfigureAgent else { return }
        let endpoint = settingsStore.endpointURL
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(endpoint, forType: .string)
    }
}
