import AppKit
import SwiftUI

struct SettingsWindowView: View {
    @Bindable var settingsStore: SettingsStore
    @Bindable var permissionsStore: PermissionsStore
    @Bindable var serverStore: ServerStore
    @Bindable var appStore: AppStore
    let calendarSharingStore: CalendarSharingStore
    let mailAccountsStore: MailAccountsStore
    let presentationStore: AppPresentationStore
    let updaterService: SparkleUpdaterService
    @Binding var setup: SetupProgress?

    var body: some View {
        Group {
            if let setup {
                SetupGuide(settings: settingsStore, permissions: permissionsStore, app: appStore,
                           calendars: calendarSharingStore, step: setup, move: moveSetup)
            } else {
                NavigationSplitView {
                    List(selection: $settingsStore.selectedTab) {
                        HStack(spacing: 8) {
                            BridgeLogo(size: 40)
                            VStack(alignment: .leading) {
                                Text("ABridge").font(.headline)
                                Text("Settings").font(.caption).foregroundStyle(.secondary)
                            }
                        }
                        .padding(.bottom, 10)
                        .selectionDisabled()
                        ForEach(SettingsTab.allCases) { tab in
                            if tab == .mcp { Divider().padding(.vertical, 4) }
                            Label(tab.title, systemImage: SettingsDesign.symbol(for: tab))
                                .badge(issues(for: tab))
                                .tag(tab)
                        }
                    }
                    .navigationSplitViewColumnWidth(min: 168, ideal: 190, max: 250)
                } detail: {
                    NavigationStack {
                        detail.navigationTitle(settingsStore.selectedTab.title)
                    }
                }
            }
        }
        .frame(minWidth: 760, minHeight: 560)
        .background(SettingsWindowKeyFocus())
        .onAppear {
            presentationStore.settingsWindowDidOpen()
            refreshAccess()
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            refreshAccess()
        }
        .onDisappear { presentationStore.settingsWindowDidClose() }
    }

    private func issues(for tab: SettingsTab) -> Int {
        guard tab == .permissions || tab == .experimental else { return 0 }
        let apps = tab == .experimental ? ProviderPermissionKind.experimentalApps : ProviderPermissionKind.standardApps
        return apps.count {
            permissionsStore.summary(for: $0, appStore: appStore, calendarSharingStore: calendarSharingStore)
                .issue != nil
        }
    }

    private func refreshAccess() {
        appStore.refreshStatus()
        guard serverStore.runState == .running || serverStore.isStarting else { return }
        Task { await permissionsStore.applyLatest(to: settingsStore, appStore: appStore) }
    }

    private func moveSetup(_ next: SetupProgress?) {
        guard setup != nil else { return }
        if next == nil { SetupProgress.finish() }
        setup = next
    }

    @ViewBuilder private var detail: some View {
        switch settingsStore.selectedTab {
        case .overview:
            OverviewSettingsView(settings: settingsStore, permissions: permissionsStore,
                                 app: appStore, calendars: calendarSharingStore)
        case .mcp:
            MCPSettingsView(settingsStore: settingsStore, serverStore: serverStore)
        case .permissions, .experimental:
            PermissionsSettingsView(
                permissionsStore: permissionsStore, settingsStore: settingsStore,
                appStore: appStore, calendarSharingStore: calendarSharingStore,
                page: settingsStore.selectedTab == .experimental ? .experimental : .permissions,
                focusedProvider: settingsStore.focusedProvider, openMail: { settingsStore.selectedTab = .mail }
            )
            .id(settingsStore.selectedTab)
        case .mail:
            MailSettingsView(mailAccountsStore: mailAccountsStore, settingsStore: settingsStore,
                             permissionsStore: permissionsStore, serverStore: serverStore)
        case .activity:
            DiagnosticsSettingsView(settingsStore: settingsStore, permissions: permissionsStore,
                                    app: appStore, calendars: calendarSharingStore)
        case .general:
            GeneralSettingsView(settingsStore: settingsStore, presentationStore: presentationStore,
                                updater: updaterService)
        }
    }
}

/// Ensures the Settings window becomes key when opened from the menu bar extra.
/// Without this, controls render with inactive gray accents until the user refocuses the window.
private struct SettingsWindowKeyFocus: NSViewRepresentable {
    func makeNSView(context _: Context) -> NSView {
        SettingsWindowKeyFocusView(frame: .zero)
    }

    func updateNSView(_: NSView, context _: Context) {}
}

private final class SettingsWindowKeyFocusView: NSView {
    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        guard let window else { return }
        NSApp.activate(ignoringOtherApps: true)
        window.makeKeyAndOrderFront(nil)
    }
}
