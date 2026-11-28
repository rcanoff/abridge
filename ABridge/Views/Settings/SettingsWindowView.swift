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

    var body: some View {
        NavigationSplitView {
            List(SettingsTab.allCases, selection: $settingsStore.selectedTab) { tab in
                Label(tab.title, systemImage: SettingsDesign.symbol(for: tab))
                    .tag(tab)
            }
            .navigationSplitViewColumnWidth(min: 140, ideal: 148, max: 180)
        } detail: {
            NavigationStack {
                switch settingsStore.selectedTab {
                case .mcp:
                    MCPSettingsView(
                        settingsStore: settingsStore,
                        serverStore: serverStore,
                        presentationStore: presentationStore
                    )
                case .permissions:
                    PermissionsSettingsView(
                        permissionsStore: permissionsStore,
                        settingsStore: settingsStore,
                        appStore: appStore,
                        calendarSharingStore: calendarSharingStore
                    )
                case .mail:
                    MailSettingsView(
                        mailAccountsStore: mailAccountsStore,
                        settingsStore: settingsStore,
                        permissionsStore: permissionsStore,
                        serverStore: serverStore
                    )
                case .diagnostics:
                    DiagnosticsSettingsView(settingsStore: settingsStore)
                case .developer:
                    DeveloperSettingsView(settingsStore: settingsStore)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        }
        .frame(minWidth: 560, minHeight: 420)
        .background(SettingsWindowKeyFocus())
        .onAppear {
            presentationStore.settingsWindowDidOpen()
        }
        .onDisappear {
            presentationStore.settingsWindowDidClose()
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
