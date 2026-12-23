import Foundation
import Observation

@Observable
@MainActor
final class AppSettings {
    private enum Keys {
        static let mcpPort = "mcpPort"
        static let mcpEnabled = "mcpEnabled"
        static let usageLoggingEnabled = "usageLoggingEnabled"
        static let experimentalFeaturesEnabled = "experimentalFeaturesEnabled"
        static let remoteAccessEnabled = "remoteAccessEnabled"
        static let launchAtLogin = "launchAtLogin"
        static let savedCapabilityIDs = "savedCapabilityIDs"
        static let pausedCapabilityIDs = "pausedCapabilityIDs"
        static let useKeychainForAPIKey = "useKeychainForAPIKey"
        static let appIconMode = "appIconMode"
        static let mailAccounts = "mailAccounts"
        static let openAITunnels = "openAITunnels"
    }

    private let defaults: UserDefaults

    var hasSavedConfiguration: Bool {
        [
            Keys.mcpPort, Keys.mcpEnabled, Keys.usageLoggingEnabled, Keys.launchAtLogin,
            Keys.experimentalFeaturesEnabled, Keys.remoteAccessEnabled,
            Keys.savedCapabilityIDs, Keys.useKeychainForAPIKey, Keys.appIconMode, Keys.mailAccounts,
        ].contains { defaults.object(forKey: $0) != nil }
    }

    var mcpPort: UInt16 {
        didSet {
            guard mcpPort != oldValue else { return }
            defaults.set(Int(mcpPort), forKey: Keys.mcpPort)
        }
    }

    var mcpEnabled: Bool {
        didSet {
            guard mcpEnabled != oldValue else { return }
            defaults.set(mcpEnabled, forKey: Keys.mcpEnabled)
        }
    }

    var usageLoggingEnabled: Bool {
        didSet {
            guard usageLoggingEnabled != oldValue else { return }
            defaults.set(usageLoggingEnabled, forKey: Keys.usageLoggingEnabled)
        }
    }

    var experimentalFeaturesEnabled: Bool {
        didSet {
            guard experimentalFeaturesEnabled != oldValue else { return }
            defaults.set(experimentalFeaturesEnabled, forKey: Keys.experimentalFeaturesEnabled)
            if !experimentalFeaturesEnabled { remoteAccessEnabled = false }
            refreshActiveCapabilities()
        }
    }

    var remoteAccessEnabled: Bool {
        didSet {
            guard remoteAccessEnabled != oldValue else { return }
            defaults.set(remoteAccessEnabled, forKey: Keys.remoteAccessEnabled)
        }
    }

    var launchAtLogin: Bool {
        didSet {
            guard launchAtLogin != oldValue else { return }
            defaults.set(launchAtLogin, forKey: Keys.launchAtLogin)
        }
    }

    var useKeychainForAPIKey: Bool {
        didSet {
            guard useKeychainForAPIKey != oldValue else { return }
            defaults.set(useKeychainForAPIKey, forKey: Keys.useKeychainForAPIKey)
        }
    }

    var appIconMode: AppIconMode {
        didSet {
            guard appIconMode != oldValue else { return }
            defaults.set(appIconMode.rawValue, forKey: Keys.appIconMode)
        }
    }

    private(set) var savedCapabilityIDs: Set<String> {
        didSet {
            defaults.set(Array(savedCapabilityIDs), forKey: Keys.savedCapabilityIDs)
            refreshActiveCapabilities()
        }
    }

    /// Keep the user's choices across opt-out, but never publish them without consent.
    private(set) var activeCapabilityIDs = Set<String>()

    private static let experimentalIDs = Set(
        ProviderPermissionKind.experimentalApps.flatMap { $0.shippedCapabilities.map(\.id) }
    )

    private func refreshActiveCapabilities() {
        activeCapabilityIDs = experimentalFeaturesEnabled
            ? savedCapabilityIDs : savedCapabilityIDs.subtracting(Self.experimentalIDs)
    }

    /// An empty paused selection means the user removed every tool.
    var pausedCapabilityIDs: [String: [String]] {
        didSet {
            guard pausedCapabilityIDs != oldValue else { return }
            defaults.set(pausedCapabilityIDs, forKey: Keys.pausedCapabilityIDs)
        }
    }

    var openAITunnels: [String: OpenAITunnel] {
        didSet {
            guard openAITunnels != oldValue else { return }
            if let data = try? JSONEncoder().encode(openAITunnels) {
                defaults.set(data, forKey: Keys.openAITunnels)
            }
        }
    }

    /// Non-secret mail account settings. Passwords and database keys stay in the Keychain.
    var mailAccounts: [MailAccount] {
        didSet {
            guard mailAccounts != oldValue else { return }
            if let data = try? JSONEncoder().encode(mailAccounts) {
                defaults.set(data, forKey: Keys.mailAccounts)
            }
        }
    }

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults

        let storedPort = defaults.integer(forKey: Keys.mcpPort)
        if let port = UInt16(exactly: storedPort), port > 0 {
            mcpPort = port
        } else {
            mcpPort = 3020
        }
        mcpEnabled = defaults.bool(forKey: Keys.mcpEnabled)
        let experiments = defaults.bool(forKey: Keys.experimentalFeaturesEnabled)
        experimentalFeaturesEnabled = experiments
        let remoteOptIn = defaults.bool(forKey: Keys.remoteAccessEnabled)
        if !experiments, remoteOptIn { defaults.removeObject(forKey: Keys.remoteAccessEnabled) }
        remoteAccessEnabled = experiments && remoteOptIn
        if defaults.object(forKey: Keys.usageLoggingEnabled) != nil {
            usageLoggingEnabled = defaults.bool(forKey: Keys.usageLoggingEnabled)
        } else {
            usageLoggingEnabled = true
        }
        launchAtLogin = defaults.bool(forKey: Keys.launchAtLogin)
        if defaults.object(forKey: Keys.useKeychainForAPIKey) != nil {
            useKeychainForAPIKey = defaults.bool(forKey: Keys.useKeychainForAPIKey)
        } else {
            useKeychainForAPIKey = true
        }
        appIconMode = defaults.string(forKey: Keys.appIconMode).flatMap(AppIconMode.init(rawValue:)) ?? .menuBar

        if let stored = defaults.stringArray(forKey: Keys.savedCapabilityIDs) {
            savedCapabilityIDs = Set(stored)
        } else {
            savedCapabilityIDs = []
        }
        pausedCapabilityIDs = defaults.dictionary(forKey: Keys.pausedCapabilityIDs) as? [String: [String]] ?? [:]

        openAITunnels = defaults.data(forKey: Keys.openAITunnels)
            .flatMap { try? JSONDecoder().decode([String: OpenAITunnel].self, from: $0) } ?? [:]
        mailAccounts = defaults.data(forKey: Keys.mailAccounts)
            .flatMap { try? JSONDecoder().decode([MailAccount].self, from: $0) } ?? []
        refreshActiveCapabilities()
    }

    func saveCapabilityIDs(_ ids: Set<String>) {
        if experimentalFeaturesEnabled {
            savedCapabilityIDs = ids
        } else {
            savedCapabilityIDs = ids.subtracting(Self.experimentalIDs)
                .union(savedCapabilityIDs.intersection(Self.experimentalIDs))
        }
    }

    var enabledMCPCapabilityIDs: [String] {
        enabledReminderCapabilityIDs
            + enabledCalendarCapabilityIDs
            + enabledEventsCapabilityIDs
            + enabledContactsCapabilityIDs
    }

    var enabledReminderCapabilityIDs: [String] {
        CapabilityCatalog.remindersCapabilities
            .filter { $0.shipped && savedCapabilityIDs.contains($0.id) }
            .map(\.capabilityID)
    }

    var enabledCalendarCapabilityIDs: [String] {
        CapabilityCatalog.calendarsCapabilities
            .filter { $0.shipped && savedCapabilityIDs.contains($0.id) }
            .map(\.capabilityID)
    }

    var enabledEventsCapabilityIDs: [String] {
        CapabilityCatalog.eventsCapabilities
            .filter { $0.shipped && savedCapabilityIDs.contains($0.id) }
            .map(\.capabilityID)
    }

    var enabledContactsCapabilityIDs: [String] {
        CapabilityCatalog.contactsCapabilities
            .filter { $0.shipped && savedCapabilityIDs.contains($0.id) }
            .map(\.capabilityID)
    }

    var enabledNotesCapabilityIDs: [String] {
        CapabilityCatalog.notesCapabilities
            .filter { $0.shipped && activeCapabilityIDs.contains($0.id) }
            .map(\.capabilityID)
    }

    var enabledMessagesCapabilityIDs: [String] {
        CapabilityCatalog.messagesCapabilities
            .filter { $0.shipped && activeCapabilityIDs.contains($0.id) }
            .map(\.capabilityID)
    }

    var enabledMapKitCapabilityIDs: [String] {
        CapabilityCatalog.mapkitCapabilities
            .filter { $0.shipped && savedCapabilityIDs.contains($0.id) }
            .map(\.capabilityID)
    }

    var enabledCoreLocationCapabilityIDs: [String] {
        CapabilityCatalog.corelocationCapabilities
            .filter { $0.shipped && savedCapabilityIDs.contains($0.id) }
            .map(\.capabilityID)
    }

    var enabledVisionCapabilityIDs: [String] {
        CapabilityCatalog.visionCapabilities
            .filter { $0.shipped && savedCapabilityIDs.contains($0.id) }
            .map(\.capabilityID)
    }

    var enabledMailCapabilityIDs: [String] {
        CapabilityCatalog.mailCapabilities
            .filter { $0.shipped && savedCapabilityIDs.contains($0.id) }
            .map(\.capabilityID)
    }

    func serverEnabledMCPCapabilityIDs(
        remindersAuthorized: Bool,
        eventsAuthorized: Bool,
        contactsAuthorized: Bool,
        locationAuthorized: Bool,
        notesFolderGranted: Bool = false,
        messagesFolderGranted: Bool = false,
        notesAutomationDenied: Bool = true,
        messagesAutomationDenied: Bool = true
    ) -> [String] {
        var capabilities = ["diagnostics.read"]
        if remindersAuthorized {
            capabilities.append(contentsOf: enabledReminderCapabilityIDs)
        }
        if eventsAuthorized {
            capabilities.append(contentsOf: enabledCalendarCapabilityIDs)
            capabilities.append(contentsOf: enabledEventsCapabilityIDs)
        }
        if contactsAuthorized {
            capabilities.append(contentsOf: enabledContactsCapabilityIDs)
        }
        capabilities.append(
            contentsOf: ScriptedAppCapabilityGate.notes.serverCapabilityIDs(
                enabled: enabledNotesCapabilityIDs,
                folderGranted: notesFolderGranted,
                automationDenied: notesAutomationDenied
            )
        )
        capabilities.append(
            contentsOf: ScriptedAppCapabilityGate.messages.serverCapabilityIDs(
                enabled: enabledMessagesCapabilityIDs,
                folderGranted: messagesFolderGranted,
                automationDenied: messagesAutomationDenied
            )
        )
        capabilities.append(contentsOf: enabledMapKitCapabilityIDs)
        if locationAuthorized {
            capabilities.append(contentsOf: enabledCoreLocationCapabilityIDs)
        }
        capabilities.append(contentsOf: enabledVisionCapabilityIDs)
        // Mail tools exist only for configured accounts.
        if !mailAccounts.isEmpty {
            capabilities.append(contentsOf: enabledMailCapabilityIDs)
        }
        return capabilities
    }
}
