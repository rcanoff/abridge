import SwiftUI

enum BotTab: String, CaseIterable {
    case connection = "Connections"
    case permissions = "Permissions"
    case token = "Access token"
    case activity = "Activity"
}

enum BotAction {
    case clear, regenerate, revoke, issue
}

enum BotDialog {
    case rename, duplicate, disconnectTunnel
    case confirm(BotAction)
    case deleteBot(BotProfile)
    case mailAccount(MailAccount?)
    case removeMailAccount(MailAccount)
    case editor(ProviderPermissionKind)
    case preset(readOnly: Bool)
    case test
}

@MainActor @Observable
final class BotWorkspace {
    var selectedID: String?
    var tab = BotTab.permissions
    var adding = false
    var tunnelSetup: DotSetup?
    var remoteReturn: (id: String, issued: Date)?
    var dialog: BotDialog?
    var error: (title: String, message: String)?
    var showingDiagnostics = false
    var connecting = false
    let activity = BotActivity()
}

@MainActor
struct BotContext {
    let settings: SettingsStore
    let app: AppStore
    let calendars: CalendarSharingStore
    let workspace: BotWorkspace

    private static let standardApps = ProviderPermissionKind.botOrder.filter { !$0.isExperimental }

    var visibleApps: [ProviderPermissionKind] {
        settings.appSettings.experimentalFeaturesEnabled ? ProviderPermissionKind.botOrder : Self.standardApps
    }

    var experimentalGates: [BotAccessGate] {
        guard settings.appSettings.experimentalFeaturesEnabled else { return [] }
        return [.folder(.messages), .folder(.attachments), .messages, .folder(.notes), .notes]
    }

    func applyingPreset(_ permissions: [String: BotGrant], to bot: BotProfile) -> BotProfile {
        var updated = bot
        // An unchecked app is cleared; an app hidden by experimental consent is untouched.
        for app in visibleApps {
            let prior = bot.grant(for: app)
            var grant = permissions[app.rawValue]
            if app.hasAgentSelection {
                // Only the editor chooses these resources. A preset keeps that choice, paused or not.
                if grant == nil {
                    if !isEnabled(app, for: bot) { continue }
                } else if BotResourceScope(prior) == .noAccess {
                    continue
                }
                grant?.resources = prior.resources
                if prior.resources != nil {
                    grant?.tools.subtract(app.botTools.filter(\.requiresAllResources).map(\.id))
                }
            }
            updated.permissions[app.rawValue] = grant?.preservingAsk(from: prior)
        }
        return updated
    }

    var profiles: [BotProfile] {
        settings.bots.profiles
    }

    var accounts: [MailAccount] {
        settings.appSettings.mailAccounts
    }

    var grants: OSAccessGrantSnapshot {
        OSAccessGrantSnapshot(from: app)
    }

    var selected: BotProfile? {
        profiles.first { $0.id == workspace.selectedID } ?? profiles.first
    }

    /// The two opt-ins, whatever the local server state.
    var remoteAllowed: Bool {
        settings.appSettings.experimentalFeaturesEnabled && settings.appSettings.remoteAccessEnabled
    }

    var remoteReady: Bool {
        remoteAllowed && settings.canConfigureAgent
    }

    /// Setup belongs to one agent and one server generation. A stop or restart ends the form for good;
    /// the saved tunnel ID and key stay, so reopening setup continues from them.
    var activeSetup: DotSetup? {
        guard remoteReady, let setup = workspace.tunnelSetup, setup.generation == settings.serverStore.generation,
              let bot = selected, bot.id == setup.botID, canOwnTunnel(bot) else { return nil }
        return setup
    }

    func canOwnTunnel(_ bot: BotProfile) -> Bool {
        bot.token != nil && settings.bots.device(for: bot.id) == nil
            && settings.bots.pairing?.bot.id != bot.id && !settings.tunnels.isRemoving(bot.id)
    }

    func canSetUpTunnel(_ mode: DotSetupMode, for bot: BotProfile) -> Bool {
        guard remoteReady, canOwnTunnel(bot) else { return false }
        let record = settings.tunnels.record(for: bot.id)
        return switch mode {
        case .connect: true
        case .replace: record != nil && record?.mode != .draft
        case .test: settings.tunnels.canOpen(bot.id)
        }
    }

    func setUpTunnel(_ mode: DotSetupMode, for bot: BotProfile) {
        guard selected?.id == bot.id, canSetUpTunnel(mode, for: bot) else { return }
        workspace.tab = .connection
        workspace.tunnelSetup = DotSetup(botID: bot.id, mode: mode, generation: settings.serverStore.generation)
    }

    /// Keep only the agent identity across settings changes, never a credential or a live form.
    var returningAgent: BotProfile? {
        guard let target = workspace.remoteReturn, let bot = selected,
              bot.id == target.id, bot.issued == target.issued, canBeginRemoteSetup(bot) else { return nil }
        return bot
    }

    func canBeginRemoteSetup(_ bot: BotProfile) -> Bool {
        guard canOwnTunnel(bot) else { return false }
        if !bot.isGrokBot { return true }
        return settings.tunnels.record(for: bot.id) == nil && !settings.tunnels.isSettingUp(bot.id)
    }

    func beginRemoteSetup(for bot: BotProfile) {
        guard let current = selected, current.id == bot.id, current.issued == bot.issued,
              canBeginRemoteSetup(current) else { return }
        guard remoteReady else {
            workspace.tunnelSetup = nil
            workspace.remoteReturn = (current.id, current.issued)
            settings.selectedTab = settings.appSettings.experimentalFeaturesEnabled ? .mcp : .permissions
            return
        }

        choose(current, tab: .connection)
        guard !current.isGrokBot else { return }
        // A paused, verified or failed connection has its own actions in Connections.
        let state = DotConnectionState(context: self, bot: current)
        if state == .setup || state == .ready { setUpTunnel(.connect, for: current) }
    }

    func continueRemoteSetup() {
        guard let bot = returningAgent else {
            workspace.remoteReturn = nil
            return
        }
        beginRemoteSetup(for: bot)
    }

    func addBot() {
        workspace.adding = true
        workspace.remoteReturn = nil
        workspace.tunnelSetup = nil
        settings.selectedTab = .overview
    }

    func choose(_ bot: BotProfile, tab: BotTab? = nil) {
        workspace.adding = false
        workspace.remoteReturn = nil
        workspace.tunnelSetup = nil
        workspace.selectedID = bot.id
        workspace.tab = tab ?? (bot.prefersConnection ? .connection : .permissions)
        settings.selectedTab = .overview
    }

    func openMail() {
        dismiss()
        settings.selectedTab = .mail
    }

    func openServer() {
        dismiss()
        settings.selectedTab = .mcp
    }

    func openMacAccess() {
        dismiss()
        settings.selectedTab = .permissions
    }

    func dismiss() {
        workspace.dialog = nil
    }

    func create(name: String, client: String, copying source: BotProfile?) async throws -> BotProfile {
        let bot = try BotStore.newProfile(name: name, client: client, copying: source)
        do {
            try await settings.saveBots(profiles + [bot])
        } catch let error as ServerOperationError {
            // The profile is saved. Remote setup continues in MCP Server, which offers a retry.
            guard source == nil, bot.prefersConnection else { throw error }
        }
        record(bot, event: source == nil ? "Agent created" : "Permissions copied", detail: "")
        return bot
    }

    func save(_ bot: BotProfile, event: String) async throws {
        // An edit that finishes after deletion must never reinsert the old token.
        guard let index = profiles.firstIndex(where: { $0.id == bot.id }) else { throw BotStoreError.invalidProfile }
        var updated = profiles
        updated[index] = bot
        try await settings.saveBots(updated)
        record(bot, event: event, detail: "")
    }

    func delete(_ bot: BotProfile) async throws {
        guard let index = profiles.firstIndex(where: { $0.id == bot.id }) else { return }
        var remaining = profiles
        remaining.remove(at: index)
        do {
            try await settings.saveBots(remaining)
        } catch let error as ServerOperationError {
            // The profile is already gone. Don't offer to delete it again.
            workspace.error = ("Agent deleted, but the server couldn’t update access", error.message)
        }
        workspace.selectedID = remaining.indices.contains(index) ? remaining[index].id : remaining.last?.id
        workspace.tab = selected?.prefersConnection == true ? .connection : .permissions
        record(bot, event: "Agent deleted", detail: "")
    }

    func record(_ bot: BotProfile, event: String, detail: String) {
        guard settings.appSettings.usageLoggingEnabled else { return }
        workspace.activity.record(bot, event: event, detail: detail)
    }

    func resume() {
        Task { await settings.toggleServer() }
    }

    /// An agent selection that shares nothing is off, whatever its saved switch says.
    func isEnabled(_ kind: ProviderPermissionKind, for bot: BotProfile) -> Bool {
        let grant = bot.grant(for: kind)
        guard grant.enabled, kind.hasAgentSelection else { return grant.enabled }
        return !grant.tools.isEmpty && BotResourceScope(grant) != .noAccess
    }

    func toggle(_ kind: ProviderPermissionKind, for bot: BotProfile) {
        var grant = bot.grant(for: kind)
        if grant.tools.isEmpty || (kind.hasAgentSelection && BotResourceScope(grant) == .noAccess) ||
            (!grant.enabled && BotAccessHint.text(for: kind, grant: grant, context: self) != nil)
        {
            workspace.dialog = .editor(kind)
            return
        }
        grant.enabled.toggle()
        var updated = bot
        updated.permissions[kind.rawValue] = grant
        let event = kind.title + (grant.enabled ? " enabled" : " turned off")
        Task {
            do {
                try await save(updated, event: event)
            } catch {
                workspace.error = ("Couldn’t update the agent", error.localizedDescription)
            }
        }
    }
}
