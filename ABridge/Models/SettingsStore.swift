import Foundation
import Observation

enum SettingsTab: String, CaseIterable, Identifiable {
    case overview = "Overview"
    case permissions = "Permissions"
    case experimental = "Experimental"
    case mail = "Mail"
    case activity = "Activity"
    case mcp = "MCP Server"
    case general = "General"

    var id: String {
        rawValue
    }

    var title: String {
        rawValue
    }
}

@Observable
@MainActor
final class SettingsStore {
    var selectedTab: SettingsTab = .overview {
        didSet { if selectedTab != oldValue { focusedProvider = nil } }
    }

    private(set) var focusedProvider: ProviderPermissionKind?
    private(set) var isPaused = false
    private(set) var tokenResetNotice: String?
    private(set) var launchAtLoginError: String?
    private(set) var usageAuditEntries: [UsageAuditEntry] = []

    let appSettings: AppSettings

    let serverStore: ServerStore
    private let permissionService: any RemindersPermissionChecking
    private let eventsPermissionService: any EventsPermissionChecking
    private let contactsPermissionService: any ContactsPermissionChecking
    private let locationPermissionService: any LocationPermissionChecking
    private let fullDiskAccessService: any FullDiskAccessChecking
    private let notesAutomationService: any AutomationChecking
    private let messagesAutomationService: any AutomationChecking
    private let launchAtLoginService: any LaunchAtLoginManaging
    private let migrateTokenStorage: @Sendable (Bool, Bool) throws -> Void
    private var didPerformLaunchRestore = false
    private var didPerformLaunchAtLoginReconcile = false

    /// The Full Disk Access and Automation services have no defaults: their real checks touch TCC
    /// and other apps, so every caller (tests included) picks them explicitly.
    init(
        appSettings: AppSettings,
        serverStore: ServerStore,
        permissionService: any RemindersPermissionChecking = RemindersPermissionService(),
        eventsPermissionService: any EventsPermissionChecking = EventsPermissionService(),
        contactsPermissionService: any ContactsPermissionChecking = ContactsPermissionService(),
        locationPermissionService: any LocationPermissionChecking = LocationPermissionService(),
        fullDiskAccessService: any FullDiskAccessChecking,
        notesAutomationService: any AutomationChecking,
        messagesAutomationService: any AutomationChecking,
        launchAtLoginService: any LaunchAtLoginManaging = SMAppLaunchAtLoginService(),
        migrateTokenStorage: @escaping @Sendable (Bool, Bool) throws -> Void = { useKeychain, fromKeychainEnabled in
            try BearerTokenMigrator.migrate(useKeychain: useKeychain, fromKeychainEnabled: fromKeychainEnabled)
        }
    ) {
        self.appSettings = appSettings
        self.serverStore = serverStore
        self.permissionService = permissionService
        self.eventsPermissionService = eventsPermissionService
        self.contactsPermissionService = contactsPermissionService
        self.locationPermissionService = locationPermissionService
        self.fullDiskAccessService = fullDiskAccessService
        self.notesAutomationService = notesAutomationService
        self.messagesAutomationService = messagesAutomationService
        self.launchAtLoginService = launchAtLoginService
        self.migrateTokenStorage = migrateTokenStorage
    }

    var endpointURL: String {
        MenuBarEndpointFormatting.endpointURL(port: appSettings.mcpPort)
    }

    var canConfigureAgent: Bool {
        shouldRun && serverStore.runState == .running && serverStore.activePort == appSettings.mcpPort
            && !serverStore.isStarting && serverStore.bearerToken != nil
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

    func reviewPermissions(for kind: ProviderPermissionKind? = nil) {
        let experimental = kind?.isExperimental == true
        selectedTab = experimental ? .experimental : .permissions
        focusedProvider = experimental && !appSettings.experimentalFeaturesEnabled ? nil : kind
    }

    func applyUsageLoggingChange(_ enabled: Bool) async {
        appSettings.usageLoggingEnabled = enabled
        await serverStore.setUsageLoggingEnabled(enabled)
    }

    func applyKeychainStorageChange(_ useKeychain: Bool) async {
        guard useKeychain != appSettings.useKeychainForAPIKey, !serverStore.isStarting else { return }
        let previousUseKeychain = appSettings.useKeychainForAPIKey

        do {
            try migrateTokenStorage(useKeychain, previousUseKeychain)
        } catch {
            return
        }

        appSettings.useKeychainForAPIKey = useKeychain
        await serverStore.reconfigureTokenStore(useKeychain: useKeychain)
        if serverStore.runState == .stopped { await serverStore.refreshBearerToken() }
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
        tokenResetNotice = nil
        if enabled {
            await startWithCurrentAccess()
        } else {
            await serverStore.stopServer()
        }
    }

    func applyPortChange(_ port: UInt16) async {
        guard port > 0, port != appSettings.mcpPort else { return }
        appSettings.mcpPort = port
        tokenResetNotice = nil
        if shouldRun { await startWithCurrentAccess() }
    }

    func copyBearerToken() -> String? {
        canConfigureAgent ? serverStore.bearerToken : nil
    }

    func resetBearerToken() async {
        tokenResetNotice = nil
        let wasRunning = serverStore.runState == .running
        await serverStore.resetBearerToken(
            port: appSettings.mcpPort,
            enabledCapabilities: serverEnabledCapabilities,
            mailAccounts: appSettings.mailAccounts,
            restartIfRunning: shouldRun,
            usageLoggingEnabled: appSettings.usageLoggingEnabled
        )
        guard serverStore.lastError == nil else { return }
        tokenResetNotice = tokenResetNoticeMessage(
            mcpEnabled: appSettings.mcpEnabled,
            wasRunning: wasRunning
        )
    }

    func applySavedCapabilities(
        remindersAuthorized: Bool,
        eventsAuthorized: Bool,
        contactsAuthorized: Bool,
        locationAuthorized: Bool,
        fullDiskAccessGranted: Bool = false,
        notesAutomationDenied: Bool = false,
        messagesAutomationDenied: Bool = false
    ) async {
        tokenResetNotice = nil
        guard shouldRun else { return }

        await serverStore.startServer(
            port: appSettings.mcpPort,
            enabledCapabilities: appSettings.serverEnabledMCPCapabilityIDs(
                remindersAuthorized: remindersAuthorized,
                eventsAuthorized: eventsAuthorized,
                contactsAuthorized: contactsAuthorized,
                locationAuthorized: locationAuthorized,
                fullDiskAccessGranted: fullDiskAccessGranted,
                notesAutomationDenied: notesAutomationDenied,
                messagesAutomationDenied: messagesAutomationDenied
            ),
            mailAccounts: appSettings.mailAccounts,
            usageLoggingEnabled: appSettings.usageLoggingEnabled
        )
    }

    /// Rebuilds the server after the mail account list, a switch, or a password changed.
    /// Does nothing while MCP is off: the next start reads the current accounts.
    func applyMailAccountsChange() async {
        tokenResetNotice = nil
        await restartServer()
    }

    func restartServer() async {
        guard shouldRun else { return }

        await serverStore.restartServer(
            port: appSettings.mcpPort,
            enabledCapabilities: serverEnabledCapabilities,
            mailAccounts: appSettings.mailAccounts,
            usageLoggingEnabled: appSettings.usageLoggingEnabled
        )
    }

    private var serverEnabledCapabilities: [String] {
        let experimental = appSettings.experimentalFeaturesEnabled
        return appSettings.serverEnabledMCPCapabilityIDs(
            remindersAuthorized: permissionService.currentStatus().grantsReadAccess,
            eventsAuthorized: eventsPermissionService.currentStatus().grantsReadAccess,
            contactsAuthorized: contactsPermissionService.currentStatus().grantsReadAccess,
            locationAuthorized: locationPermissionService.currentStatus().grantsReadAccess,
            fullDiskAccessGranted: experimental && fullDiskAccessService.currentStatus().grantsAccess,
            notesAutomationDenied: !experimental || notesAutomationService.currentStatus() != .granted,
            messagesAutomationDenied: !experimental || messagesAutomationService.currentStatus() != .granted
        )
    }

    private func tokenResetNoticeMessage(mcpEnabled: Bool, wasRunning: Bool) -> String {
        if mcpEnabled, wasRunning {
            "Server restarted with a new token. Update your MCP client."
        } else {
            "Bearer token reset. Update your MCP client with the new token."
        }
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

        guard shouldRun else { return }
        await startWithCurrentAccess()
    }

    private func startWithCurrentAccess() async {
        await serverStore.startServer(
            port: appSettings.mcpPort,
            enabledCapabilities: serverEnabledCapabilities,
            mailAccounts: appSettings.mailAccounts,
            usageLoggingEnabled: appSettings.usageLoggingEnabled
        )
    }
}
