import Foundation

protocol ABridgeAppStoreMaking: Sendable {
    @MainActor func makeStores() -> ABridgeAppBootstrap.Stores
}

struct ProductionABridgeAppStoreMaker: ABridgeAppStoreMaking {
    var loadCredentials = true

    @MainActor
    func makeStores() -> ABridgeAppBootstrap.Stores {
        let appSettings = AppSettings()
        let mailCredentials = MailKeychainCredentialStore()
        let serverStore = ServerStore(serverService: ServerService(mailCredentials: mailCredentials))
        let calendars = LiveEventKitEnvironment.calendarSharingStore
        let bots = loadCredentials ? BotStore(
            settings: appSettings,
            calendars: calendars,
            storage: BearerTokenStoreFactory.make(useKeychain: appSettings.useKeychainForAPIKey)
        ) : BotStore(profiles: [])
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
            bots: bots, appStore: store
        )
        return ABridgeAppBootstrap.Stores(
            appSettings: appSettings,
            serverStore: serverStore,
            store: store,
            settingsStore: settingsStore,
            calendarSharingStore: calendars,
            mailAccountsStore: MailAccountsStore(
                appSettings: appSettings,
                settingsStore: settingsStore,
                serverStore: serverStore,
                credentials: mailCredentials
            )
        )
    }
}
