import Foundation
import Observation

enum SettingsTab: String, CaseIterable, Identifiable {
    case overview = "Bots"
    case permissions = "macOS Access"
    case mail = "Mail Accounts"
    case activity = "All Activity"
    case mcp = "MCP Server"
    case general = "General"

    var id: String {
        rawValue
    }

    var title: String {
        self == .overview ? String(localized: "Agents") : rawValue
    }
}

@Observable
@MainActor
final class SettingsStore {
    var selectedTab: SettingsTab = .overview
    private(set) var isPaused = false
    private(set) var tokenStorageError: String?
    private(set) var launchAtLoginError: String?
    private(set) var usageAuditEntries: [UsageAuditEntry] = []

    let appSettings: AppSettings
    let bots: BotStore
    let serverStore: ServerStore
    let tunnels: OpenAITunnelStore
    private let appStore: AppStore
    private let launchAtLoginService: any LaunchAtLoginManaging
    private let makeStorage: (Bool) -> any BearerTokenPersisting
    private var didPerformLaunchRestore = false
    private var didPerformLaunchAtLoginReconcile = false

    init(
        appSettings: AppSettings,
        serverStore: ServerStore,
        bots: BotStore,
        appStore: AppStore,
        launchAtLoginService: any LaunchAtLoginManaging = SMAppLaunchAtLoginService(),
        makeStorage: @escaping (Bool) -> any BearerTokenPersisting = { BearerTokenStoreFactory.make(useKeychain: $0) }
    ) {
        self.appSettings = appSettings
        self.serverStore = serverStore
        self.bots = bots
        self.appStore = appStore
        self.launchAtLoginService = launchAtLoginService
        self.makeStorage = makeStorage
        tunnels = OpenAITunnelStore(settings: appSettings, bots: bots, server: serverStore)
        serverStore.tunnels = tunnels
        serverStore.withdrawInvitation = { [weak self] in
            guard let self, let request = self.bots.pairing else { return }
            cancelRemotePairing(request)
        }
        serverStore.approvals.resolveBot = { [weak self] id, tool in
            self?.botRequestingApproval(id: id, tool: tool)
        }
    }

    /// Ask is a restriction on an existing grant. Never substitute a new credential or stale OS grant.
    private func botRequestingApproval(id: String, tool: String) -> String? {
        guard canConfigureAgent, bots.loadError == nil else { return nil }
        appStore.refreshStatus()
        let experimental = appSettings.experimentalFeaturesEnabled
        let accounts = appSettings.mailAccounts
        let remote = experimental && appSettings.remoteAccessEnabled ? bots.remote ?? RemoteAccess() : nil
        guard let bot = bots.profiles.first(where: { $0.id == id }),
              let current = BotPolicy.access(for: bot, grants: OSAccessGrantSnapshot(from: appStore),
                                             experimental: experimental, accounts: accounts),
              current.approvals != nil, current.toolNames.contains(tool),
              serverStore.isServing(current, accounts: accounts, remote: remote) else { return nil }
        return bot.name
    }

    var endpointURL: String {
        MenuBarEndpointFormatting.endpointURL(port: appSettings.mcpPort)
    }

    var canConfigureAgent: Bool {
        shouldRun && serverStore.runState == .running && serverStore.activePort == appSettings.mcpPort
            && !serverStore.isStarting
    }

    private var shouldRun: Bool {
        appSettings.mcpEnabled && !isPaused
    }

    var serverActionTitle: String {
        if isPaused { return "Resume" }
        return switch serverStore.runState {
        case .running: "Pause"
        case .starting: "Starting…"
        case .error: "Retry"
        case .stopped: "Start"
        }
    }

    func toggleServer() async {
        if serverStore.runState == .running {
            isPaused = true
            await serverStore.stopServer()
        } else {
            await applyMCPEnabledChange(true)
        }
    }

    func applyUsageLoggingChange(_ enabled: Bool) async {
        appSettings.usageLoggingEnabled = enabled
        await serverStore.setUsageLoggingEnabled(enabled)
    }

    func applyKeychainStorageChange(_ useKeychain: Bool) async {
        guard useKeychain != appSettings.useKeychainForAPIKey, !serverStore.isStarting else { return }
        tokenStorageError = nil
        let source = makeStorage(appSettings.useKeychainForAPIKey)
        let destination = makeStorage(useKeychain)
        bots.useStorage(source)
        guard bots.loadError == nil else {
            tokenStorageError = bots.loadError
            await disableStaleAccess()
            return
        }
        do {
            try BearerTokenMigrator.migrate(from: source, to: destination)
        } catch {
            tokenStorageError = "Couldn’t move the saved agents. Check credential storage and try again."
            return
        }
        appSettings.useKeychainForAPIKey = useKeychain
        bots.useStorage(destination)
        if let error = bots.loadError {
            tokenStorageError = error
            await disableStaleAccess()
        } else if serverStore.runState == .running {
            await restartServer()
        }
    }

    func refreshUsageAuditEntries() async {
        let entries = await serverStore.usageAuditEntries()
        if !entries.reversed().elementsEqual(usageAuditEntries) { usageAuditEntries = entries.reversed() }
    }

    func clearActivity() async {
        await serverStore.clearUsageAuditEntries()
        usageAuditEntries.removeAll()
    }

    func usageAuditExportJSON(filter: ActivityFilter = .all) -> String {
        UsageAuditExport.jsonString(from: filter.entries(in: usageAuditEntries).reversed())
    }

    func applyMCPEnabledChange(_ enabled: Bool) async {
        appSettings.mcpEnabled = enabled
        isPaused = false
        if enabled {
            await refreshBotAccess()
        } else {
            await serverStore.stopServer()
        }
    }

    func applyPortChange(_ port: UInt16) async {
        guard port > 0, port != appSettings.mcpPort else { return }
        appSettings.mcpPort = port
        await refreshBotAccess()
    }

    func saveBots(_ profiles: [BotProfile]) async throws {
        do {
            try bots.replace(profiles)
            cancelInvalidPairing()
            tunnels.profilesChanged()
        } catch let error as BotStoreError where error == .saveFailed || error == .unavailable {
            // A failed revocation must not leave the old key serving or restore it at next launch.
            await disableStaleAccess()
            throw error
        }
        guard shouldRun else { return }
        await refreshBotAccess()
        if let message = serverStore.lastError {
            throw ServerOperationError(message: message)
        }
    }

    func disableStaleAccess() async {
        appSettings.remoteAccessEnabled = false
        appSettings.mcpEnabled = false
        cancelInvalidPairing()
        isPaused = false
        await serverStore.stopServer()
    }

    func refreshBotAccess() async {
        await startWithCurrentAccess(forceRestart: false)
    }

    /// Rebuilds the server after a mail account or its credentials change.
    /// Does nothing while MCP is off: the next start reads the current accounts.
    func applyMailAccountsChange() async {
        await restartServer()
    }

    func restartServer() async {
        await startWithCurrentAccess(forceRestart: true)
    }

    private func startWithCurrentAccess(forceRestart: Bool) async {
        cancelInvalidPairing()
        if !appSettings.remoteAccessEnabled { tunnels.stopAll() }
        guard shouldRun else { return }
        if bots.loadError != nil {
            await disableStaleAccess()
            return
        }
        if !bots.profiles.isEmpty { appStore.refreshStatus() }
        let grants = OSAccessGrantSnapshot(from: appStore)
        let experimental = appSettings.experimentalFeaturesEnabled
        let accounts = appSettings.mailAccounts
        let access = bots.profiles.compactMap {
            BotPolicy.access(for: $0, grants: grants, experimental: experimental, accounts: accounts)
        }

        await serverStore.startServer(
            port: appSettings.mcpPort,
            bots: access,
            mailAccounts: accounts,
            usageLoggingEnabled: appSettings.usageLoggingEnabled,
            remote: experimental && appSettings.remoteAccessEnabled ? bots.remote ?? RemoteAccess() : nil,
            forceRestart: forceRestart
        )
    }

    func applyLaunchAtLoginChange(_ enabled: Bool) async {
        launchAtLoginError = nil
        do {
            if enabled {
                try launchAtLoginService.register()
                appSettings.launchAtLogin = true
            } else {
                try launchAtLoginService.unregister()
                appSettings.launchAtLogin = false
            }
        } catch {
            launchAtLoginError = (error as? LocalizedError)?.errorDescription
                ?? error.localizedDescription
        }
    }

    /// Reconciles persisted launch-at-login preference with system registration status.
    /// Invoked from `ABridgeApp.init()` only — not from SwiftUI view lifecycle.
    func performLaunchAtLoginReconcileIfNeeded() async {
        guard !didPerformLaunchAtLoginReconcile else { return }
        didPerformLaunchAtLoginReconcile = true
        let systemRegistered = launchAtLoginService.isRegistered
        if appSettings.launchAtLogin != systemRegistered {
            appSettings.launchAtLogin = systemRegistered
        }
        launchAtLoginError = nil
    }

    /// Restores the MCP server once per process launch when `mcpEnabled` was persisted.
    /// Invoked from `ABridgeApp.init()` only — not from any SwiftUI view lifecycle.
    func performLaunchRestoreIfNeeded() async {
        guard !didPerformLaunchRestore else { return }
        didPerformLaunchRestore = true

        tunnels.profilesChanged()
        await refreshBotAccess()
    }
}
