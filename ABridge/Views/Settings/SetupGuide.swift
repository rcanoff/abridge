import SwiftUI

struct SetupGuide: View {
    let settings: SettingsStore
    let permissions: PermissionsStore
    let app: AppStore
    let calendars: CalendarSharingStore
    let step: SetupProgress
    let move: (SetupProgress?) -> Void

    private var hasSelection: Bool {
        ProviderPermissionKind.allCases.contains { kind in
            kind != .mail && permissions.checkedShippedCount(for: kind) > 0
        }
    }

    private var hasUsableSelection: Bool {
        ProviderPermissionKind.allCases.contains { kind in
            guard kind != .mail else { return false }
            let summary = permissions.summary(for: kind, appStore: app, calendarSharingStore: calendars)
            guard summary.availableCount > 0 else { return false }
            guard let collection = kind.calendarSharingKind, let selected = calendars.sharedIdentifiers(for: collection)
            else { return true }
            return calendars.availableCalendars(for: collection).contains { selected.contains($0.calendarIdentifier) }
        }
    }

    var body: some View {
        VStack(spacing: 20) {
            HStack(spacing: 18) {
                ForEach(SetupProgress.allCases, id: \.self) { item in
                    Label(item.rawValue, systemImage: symbol(for: item))
                        .foregroundStyle(item == step ? Color.accentColor : .secondary)
                        .font(.headline)
                }
                Spacer()
                Button("Skip setup") { move(nil) }.buttonStyle(.link)
            }
            Divider()
            switch step {
            case .start:
                welcome
            case .apps:
                VStack(alignment: .leading, spacing: 6) {
                    Text("Which apps can your agent read?").font(.title2.bold())
                    Text("Choose an app to review access. Changes take effect when you enable it.")
                        .foregroundStyle(.secondary)
                    PermissionsSettingsView(
                        permissionsStore: permissions, settingsStore: settings, appStore: app,
                        calendarSharingStore: calendars, readOnlySetup: true
                    )
                    .scrollContentBackground(.hidden)
                }
                HStack {
                    Button("Back") { move(.start) }
                    if hasSelection, !hasUsableSelection {
                        Text("Grant access to at least one app or skip setup.").foregroundStyle(.secondary)
                    }
                    Spacer()
                    Button("Continue") { move(.connect) }
                        .keyboardShortcut(.defaultAction)
                        .disabled(!hasUsableSelection || !settings.canConfigureAgent)
                }
                if let error = settings.serverStore.lastError {
                    Text(error).foregroundStyle(.red)
                    ServerActionButton(settings: settings)
                }
            case .connect, .verify:
                AgentConnectionView(
                    settings: settings,
                    verifying: Binding(get: { step == .verify }, set: { move($0 ? .verify : .connect) }),
                    onboarding: true, back: { move(.apps) }, finish: { move(nil) }
                )
                .frame(maxWidth: 540)
                .padding(.vertical, 16)
            }
        }
        .padding(28)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(.background)
        .onChange(of: step, initial: true) { _, step in step.save() }
    }

    private func symbol(for item: SetupProgress) -> String {
        let steps = SetupProgress.allCases
        let position = steps.firstIndex(of: item) ?? 0
        if position < (steps.firstIndex(of: step) ?? 0) { return "checkmark.circle.fill" }
        return "\(position + 1).circle" + (item == step ? ".fill" : "")
    }

    private var welcome: some View {
        VStack(spacing: 16) {
            Spacer()
            BridgeLogo(size: 92)
            Text("Welcome to ABridge").font(.largeTitle.bold())
            Text("Connect an agent to the apps on this Mac. You decide what it can read and what it can change.")
                .multilineTextAlignment(.center)
                .foregroundStyle(.secondary)
            VStack(alignment: .leading, spacing: 12) {
                Label(
                    "Local MCP server · 127.0.0.1:\(String(settings.appSettings.mcpPort))",
                    systemImage: "server.rack"
                )
                Divider()
                Label(hasSelection ? "You can review your app choices next." : "Nothing is shared until you choose it.",
                      systemImage: "lock.shield")
            }
            .padding(18)
            .background(.quaternary, in: .rect(cornerRadius: 12))
            if let error = settings.serverStore.lastError {
                Text(error).foregroundStyle(.red).textSelection(.enabled)
                Button("Open server settings…") {
                    move(nil)
                    settings.selectedTab = .mcp
                }
            }
            Spacer()
            Button(settings.canConfigureAgent ? "Choose apps" : "Start server") {
                Task {
                    if !settings.canConfigureAgent { await settings.applyMCPEnabledChange(true) }
                    if !Task.isCancelled, settings.canConfigureAgent { move(.apps) }
                }
            }
            .keyboardShortcut(.defaultAction)
            .controlSize(.large)
            .disabled(settings.serverStore.isStarting)
        }
        .frame(maxWidth: 460)
    }
}
