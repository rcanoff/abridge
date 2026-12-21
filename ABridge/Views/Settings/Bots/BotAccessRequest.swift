import SwiftUI

struct BotAccessRequest: View {
    let context: BotContext
    let gate: BotAccessGate
    @Environment(\.colorScheme) private var scheme
    @State private var confirming = false

    private var allowed: Bool {
        gate.allowed(in: context)
    }

    var body: some View {
        requestButton
            .disabled(context.app.isRequestingAnyOSAccess)
            .alert(prompt, isPresented: $confirming) {
                Button("Cancel", role: .cancel) {}
                Button(confirmation, role: gate == .experimental && allowed ? .destructive : nil) {
                    let enable = !allowed
                    Task { await confirm(enable: enable) }
                }
            } message: {
                Text(message)
            }
    }

    @ViewBuilder private var requestButton: some View {
        if gate == .experimental {
            Button(allowed ? "Turn off…" : "Enable…") { confirming = true }
                .buttonStyle(BotButtonStyle())
                .accessibilityLabel(prompt)
        } else if allowed {
            Button { confirming = true } label: {
                HStack(spacing: 5) {
                    Image(systemName: "checkmark")
                    Text(gate == .contacts && !context.grants.contactsWrite ? "Limited" : "Allowed")
                    Image(systemName: "chevron.right").font(.system(size: 11))
                }
                .font(.system(size: 13, weight: .medium))
                .foregroundStyle(BotStyle(scheme: scheme).green)
                .padding(.horizontal, 7)
                .frame(minHeight: 30)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Manage \(gate.title), allowed")
        } else {
            Button("Request…") { confirming = true }
                .buttonStyle(BotButtonStyle())
                .accessibilityLabel("Request \(gate.title)")
        }
    }

    private var prompt: String {
        if gate == .experimental {
            return allowed ? "Turn off experimental features?" : "Enable experimental features?"
        }
        return allowed ? "Manage \(gate.title)" : "Request \(gate.title)?"
    }

    private var confirmation: String {
        if gate == .experimental { return allowed ? "Turn off" : "Enable experimental features" }
        return request == nil ? "Open System Settings" : "Continue"
    }

    private var message: String {
        var text = gate.explanation
        text += allowed
            ? "\n\nRemoving access blocks the affected tools for every bot. Their saved choices stay in place."
            : "\n\nThis applies to ABridge on this Mac. It doesn’t select tools for any bot."
        let affected = context.settings.bots.profiles.filter { bot in
            bot.token != nil && ProviderPermissionKind.botOrder.contains { kind in
                let grant = bot.grant(for: kind)
                guard grant.enabled else { return false }
                let tools = kind.botTools.filter { grant.tools.contains($0.id) }
                return !tools.isEmpty && BotAccessHint.gates(for: kind, tools: tools).contains(gate)
            }
        }
        if !affected.isEmpty {
            text += allowed ? "\n\nAffected bots: " : "\n\nPreviously configured tools may resume for: "
            text += affected.map(\.name).formatted()
        }
        if gate == .disk, context.app.fullDiskAccessStatus == .notSetUp {
            text += "\n\nOpen Notes or Messages once so ABridge can check access."
        }
        return text
    }

    private var request: (@MainActor () async -> Void)? {
        let app = context.app
        return switch gate {
        case .calendars where AppStore.isStillRequestable(app.calendarPermissionStatus): app.requestCalendarAccess
        case .reminders where AppStore.isStillRequestable(app.permissionStatus): app.requestAccess
        case .contacts where AppStore.isStillRequestable(app.contactsPermissionStatus): app.requestContactsAccess
        case .location where AppStore.isStillRequestable(app.locationPermissionStatus): app.requestLocationAccess
        case .notes where AppStore.isStillRequestable(app.notesAutomationStatus): app.requestNotesAutomationAccess
        case .messages where AppStore.isStillRequestable(app.messagesAutomationStatus):
            app.requestMessagesAutomationAccess
        default: nil
        }
    }

    private func confirm(enable: Bool) async {
        let app = context.app
        guard !app.isRequestingAnyOSAccess else { return }
        if gate == .experimental {
            context.settings.appSettings.experimentalFeaturesEnabled = enable
            app.refreshStatus()
            await context.settings.refreshBotAccess()
        } else if let request {
            let previous = context.grants
            await request()
            if context.grants != previous { await context.settings.refreshBotAccess() }
        } else {
            openSettings()
        }
    }

    private func openSettings() {
        switch gate {
        case .calendars: context.app.openCalendarPrivacySettings()
        case .reminders: context.app.openRemindersPrivacySettings()
        case .contacts: context.app.openContactsPrivacySettings()
        case .location: context.app.openLocationPrivacySettings()
        case .disk: context.app.openFullDiskAccessSettings()
        case .messages, .notes: context.app.openAutomationPrivacySettings()
        case .experimental: break
        }
    }
}

struct BotAccessRequirements: View {
    let context: BotContext
    let missing: [BotAccessGate]
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let style = BotStyle(scheme: scheme)
        VStack(spacing: 6) {
            ForEach(missing, id: \.self) { gate in
                HStack(spacing: 10) {
                    Image(systemName: "lock").accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 2) {
                        Text("\(gate.title) needed").fontWeight(.semibold)
                        Text(gate.explanation).font(.system(size: 12)).lineSpacing(2)
                    }
                    .foregroundStyle(style.orange)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    BotAccessRequest(context: context, gate: gate).fixedSize()
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .background(Color.orange.opacity(0.15), in: .rect(cornerRadius: 10))
            }
            if let error = context.app.lastError {
                Text(error).foregroundStyle(style.red).textSelection(.enabled)
            }
        }
    }
}
