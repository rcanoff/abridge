import Foundation

protocol ABridgeAppStoreMaking: Sendable {
    @MainActor func makeStores() -> ABridgeAppBootstrap.Stores
}

struct ProductionABridgeAppStoreMaker: ABridgeAppStoreMaking {
    @MainActor
    func makeStores() -> ABridgeAppBootstrap.Stores {
        let appSettings = AppSettings()
        let mailCredentials = MailKeychainCredentialStore()
        let serverStore = ServerStore(
            serverService: ServerService(
                tokenStore: BearerTokenStoreFactory.make(useKeychain: appSettings.useKeychainForAPIKey),
                mailCredentials: mailCredentials
            ),
            calendarSharingStore: LiveEventKitEnvironment.calendarSharingStore
        )
        let permissionService = RemindersPermissionService()
        let eventsPermissionService = EventsPermissionService()
        let contactsPermissionService = ContactsPermissionService()
        // Shared with Core Location MCP gates so UI and tools see the same sticky location status.
        let locationPermissionService = LiveLocationPermission.service
        let fullDiskAccessService = FullDiskAccessService()
        let notesAutomationService = AutomationService(target: .notes)
        let messagesAutomationService = AutomationService(target: .messages)
        let store = AppStore(
            permissionService: permissionService,
            eventsPermissionService: eventsPermissionService,
            contactsPermissionService: contactsPermissionService,
            locationPermissionService: locationPermissionService,
            fullDiskAccessService: fullDiskAccessService,
            notesAutomationService: notesAutomationService,
            messagesAutomationService: messagesAutomationService,
            experimentalFeaturesEnabled: { appSettings.experimentalFeaturesEnabled }
        )
        let settingsStore = SettingsStore(
            appSettings: appSettings, serverStore: serverStore,
            permissionService: permissionService,
            eventsPermissionService: eventsPermissionService,
            contactsPermissionService: contactsPermissionService,
            locationPermissionService: locationPermissionService,
            fullDiskAccessService: fullDiskAccessService,
            notesAutomationService: notesAutomationService,
            messagesAutomationService: messagesAutomationService
        )
        return ABridgeAppBootstrap.Stores(
            appSettings: appSettings,
            serverStore: serverStore,
            store: store,
            permissionsStore: PermissionsStore(appSettings: appSettings, serverStore: serverStore),
            settingsStore: settingsStore,
            // Each server generation gets an immutable snapshot of the picker’s current selection.
            calendarSharingStore: LiveEventKitEnvironment.calendarSharingStore,
            mailAccountsStore: MailAccountsStore(
                appSettings: appSettings,
                settingsStore: settingsStore,
                serverStore: serverStore,
                credentials: mailCredentials
            )
        )
    }
}
