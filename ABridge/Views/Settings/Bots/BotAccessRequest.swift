import AppKit
import Combine
import SwiftUI

struct BotAccessRequest: View {
    let context: BotContext
    let gate: BotAccessGate
    @Environment(\.colorScheme) private var scheme
    @State private var confirming = false

    private var allowed: Bool {
        gate.allowed(in: context)
    }

    private var canForgetFolder: Bool {
        if case .folder = gate { return allowed }
        return false
    }

    private var confirmationRole: ButtonRole? {
        canForgetFolder || (gate == .experimental && allowed) ? .destructive : nil
    }

    var body: some View {
        requestButton
            .disabled(context.app.isRequestingAnyOSAccess)
            .alert(prompt, isPresented: $confirming) {
                Button("Cancel", role: .cancel) {}
                Button(confirmation, role: confirmationRole) {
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
            Button(requestTitle) { confirming = true }
                .buttonStyle(BotButtonStyle())
                .accessibilityLabel("Request \(gate.title)")
        }
    }

    private var requestTitle: String {
        if case .folder = gate { return "Choose…" }
        return "Request…"
    }

    private var prompt: String {
        if gate == .experimental {
            return allowed ? "Turn off experimental features?" : "Enable experimental features?"
        }
        return allowed ? "Manage \(gate.title)" : "Request \(gate.title)?"
    }

    private var confirmation: String {
        if gate == .experimental { return allowed ? "Turn off" : "Enable experimental features" }
        if case .folder = gate { return allowed ? "Forget Folder" : "Choose Folder…" }
        return request == nil ? "Open System Settings" : "Continue"
    }

    private var message: String {
        var text = gate.explanation
        if gate == .experimental, allowed {
            text = "Turning this off hides Notes and Messages and disconnects all remote devices. "
                + "Pairings are saved, but you’ll need to turn Remote Access back on separately."
        }
        text += allowed
            ? "\n\nRemoving access blocks the affected tools for every agent. Their saved choices stay in place."
            : "\n\nThis applies to ABridge on this Mac. It doesn’t select tools for any agent."
        let affected = context.settings.bots.profiles.filter { bot in
            bot.token != nil && ProviderPermissionKind.botOrder.contains { kind in
                let grant = bot.grant(for: kind)
                guard grant.enabled else { return false }
                if gate == .folder(.attachments), kind == .messages,
                   grant.tools.contains("messages_send_message") { return true }
                let tools = kind.botTools.filter { grant.tools.contains($0.id) }
                return !tools.isEmpty && BotAccessHint.gates(for: kind, tools: tools).contains(gate)
            }
        }
        if !affected.isEmpty {
            text += allowed ? "\n\nAffected agents: " : "\n\nPreviously configured tools may resume for: "
            text += affected.map(\.name).formatted()
        }
        if case let .folder(folder) = gate {
            if allowed {
                text += "\n\nForget ~/\(folder.path)? ABridge won’t use this folder again until you choose it. "
                    + "This doesn’t change macOS permissions. Remove any Full Disk Access separately in "
                    + "System Settings → Privacy & Security."
            } else {
                text += "\n\nChoose only ~/\(folder.path)."
                if context.app.folderAccess[folder] == .notSetUp { text += " \(folder.setupHint)" }
            }
        }
        return text
    }

    private var request: (@MainActor () async -> Void)? {
        let app = context.app
        return switch gate {
        case let .folder(folder) where allowed: { app.forgetFolder(folder) }
        case let .folder(folder): { await app.requestFolderAccess(folder) }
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
            let window = NSApp.mainWindow
            let menuOwner = NSWorkspace.shared.menuBarOwningApplication
            await request()
            await restoreFocus(to: window, menuOwner: menuOwner)
            if context.grants != previous { await context.settings.refreshBotAccess() }
        } else {
            openSettings()
        }
    }

    private func restoreFocus(to window: NSWindow?, menuOwner: NSRunningApplication?) async {
        guard let window, let menuOwner, menuOwner != .current, !NSApp.isActive else { return }
        // macOS rejects activation while the privacy prompt is dismissing. Only reclaim
        // focus if it returns to the app that owned the menu bar when Settings was active.
        let handoff = NSWorkspace.shared.publisher(for: \.frontmostApplication)
            .first { $0?.activationPolicy == .regular || $0 == .current }
            .timeout(.seconds(1), scheduler: RunLoop.main)
        for await app in handoff.values where app == menuOwner {
            guard menuOwner.isActive, !NSApp.isHidden, window.isVisible, !window.isMiniaturized,
                  window.isOnActiveSpace else { return }
            NSApp.activate(ignoringOtherApps: true)
            window.makeKeyAndOrderFront(nil)
        }
    }

    private func openSettings() {
        switch gate {
        case .calendars: context.app.openCalendarPrivacySettings()
        case .reminders: context.app.openRemindersPrivacySettings()
        case .contacts: context.app.openContactsPrivacySettings()
        case .location: context.app.openLocationPrivacySettings()
        case .messages, .notes: context.app.openAutomationPrivacySettings()
        case .folder, .experimental: break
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
