@testable import ABridge
import AppKit
import Foundation

/// Builds `AppStore` and `SettingsStore` for tests. Full Disk Access and Automation default to
/// mocks, so no test probes TCC or sends Apple events to Notes or Messages: the real Automation
/// check can block for good while Messages runs. Other arguments keep the app's defaults.
@MainActor
enum TestStores {
    static func appStore(
        permissionService: any RemindersPermissionChecking = RemindersPermissionService(),
        eventsPermissionService: any EventsPermissionChecking = EventsPermissionService(),
        contactsPermissionService: any ContactsPermissionChecking = ContactsPermissionService(),
        locationPermissionService: any LocationPermissionChecking = LocationPermissionService(),
        fullDiskAccessService: any FullDiskAccessChecking = MockFullDiskAccessService(),
        notesAutomationService: any AutomationChecking = MockAutomationService(),
        messagesAutomationService: any AutomationChecking = MockAutomationService(),
        experimentalFeaturesEnabled: @escaping () -> Bool = { true },
        urlOpener: any URLOpening = NSWorkspace.shared
    ) -> AppStore {
        AppStore(
            permissionService: permissionService,
            eventsPermissionService: eventsPermissionService,
            contactsPermissionService: contactsPermissionService,
            locationPermissionService: locationPermissionService,
            fullDiskAccessService: fullDiskAccessService,
            notesAutomationService: notesAutomationService,
            messagesAutomationService: messagesAutomationService,
            experimentalFeaturesEnabled: experimentalFeaturesEnabled,
            urlOpener: urlOpener
        )
    }

    static func settingsStore(
        appSettings: AppSettings,
        serverStore: ServerStore,
        permissionService: any RemindersPermissionChecking = RemindersPermissionService(),
        eventsPermissionService: any EventsPermissionChecking = EventsPermissionService(),
        contactsPermissionService: any ContactsPermissionChecking = ContactsPermissionService(),
        locationPermissionService: any LocationPermissionChecking = LocationPermissionService(),
        fullDiskAccessService: any FullDiskAccessChecking = MockFullDiskAccessService(),
        notesAutomationService: any AutomationChecking = MockAutomationService(),
        messagesAutomationService: any AutomationChecking = MockAutomationService(),
        launchAtLoginService: any LaunchAtLoginManaging = SMAppLaunchAtLoginService(),
        migrateTokenStorage: @escaping @Sendable (Bool, Bool) throws -> Void = { useKeychain, fromKeychainEnabled in
            try BearerTokenMigrator.migrate(useKeychain: useKeychain, fromKeychainEnabled: fromKeychainEnabled)
        }
    ) -> SettingsStore {
        SettingsStore(
            appSettings: appSettings,
            serverStore: serverStore,
            permissionService: permissionService,
            eventsPermissionService: eventsPermissionService,
            contactsPermissionService: contactsPermissionService,
            locationPermissionService: locationPermissionService,
            fullDiskAccessService: fullDiskAccessService,
            notesAutomationService: notesAutomationService,
            messagesAutomationService: messagesAutomationService,
            launchAtLoginService: launchAtLoginService,
            migrateTokenStorage: migrateTokenStorage
        )
    }
}
