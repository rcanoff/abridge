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
            )
        )
        let permissionService = RemindersPermissionService()
        let eventsPermissionService = EventsPermissionService()
        let contactsPermissionService = ContactsPermissionService()
        // Shared with Core Location MCP gates so UI and tools see the same sticky location status.
        let locationPermissionService = LiveLocationPermission.service
        let notesFullDiskAccessService = NotesFullDiskAccessService()
        let notesAutomationService = NotesAutomationService()
        let store = AppStore(
            permissionService: permissionService,
            eventsPermissionService: eventsPermissionService,
            contactsPermissionService: contactsPermissionService,
            locationPermissionService: locationPermissionService,
            notesFullDiskAccessService: notesFullDiskAccessService,
            notesAutomationService: notesAutomationService
        )
        let settingsStore = SettingsStore(
            appSettings: appSettings,
            serverStore: serverStore,
            permissionService: permissionService,
            eventsPermissionService: eventsPermissionService,
            contactsPermissionService: contactsPermissionService,
            locationPermissionService: locationPermissionService,
            notesFullDiskAccessService: notesFullDiskAccessService,
            notesAutomationService: notesAutomationService
        )
        let permissionsStore = PermissionsStore(appSettings: appSettings)
        return ABridgeAppBootstrap.Stores(
            appSettings: appSettings,
            serverStore: serverStore,
            store: store,
            permissionsStore: permissionsStore,
            settingsStore: settingsStore,
            // Shared with EventKit MCP tools so the picker and provider see one selection.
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
