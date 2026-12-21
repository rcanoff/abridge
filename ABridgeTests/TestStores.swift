@testable import ABridge
import AppKit
import Foundation

/// No test should need a real OS grant, login item or credential just to start its server.
@MainActor
enum TestStores {
    static func appStore(
        permissionService: any RemindersPermissionChecking = MockRemindersPermissionService(),
        eventsPermissionService: any EventsPermissionChecking = MockEventsPermissionService(),
        contactsPermissionService: any ContactsPermissionChecking = MockContactsPermissionService(),
        locationPermissionService: any LocationPermissionChecking = MockLocationPermissionService(),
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

    static func bot(_ kind: ProviderPermissionKind, _ tools: Set<String>) -> BotProfile {
        BotProfile(name: "Test", client: "custom", token: "11111111111111111111111111111111", permissions: [
            kind.rawValue: BotGrant(enabled: true, tools: tools),
        ])
    }

    static func settingsStore(
        appSettings: AppSettings,
        serverStore: ServerStore,
        bots: BotStore = BotStore(profiles: []),
        permissionService: any RemindersPermissionChecking = MockRemindersPermissionService(),
        eventsPermissionService: any EventsPermissionChecking = MockEventsPermissionService(),
        contactsPermissionService: any ContactsPermissionChecking = MockContactsPermissionService(),
        locationPermissionService: any LocationPermissionChecking = MockLocationPermissionService(),
        fullDiskAccessService: any FullDiskAccessChecking = MockFullDiskAccessService(),
        notesAutomationService: any AutomationChecking = MockAutomationService(),
        messagesAutomationService: any AutomationChecking = MockAutomationService(),
        launchAtLoginService: any LaunchAtLoginManaging = MockLaunchAtLoginService(),
        makeStorage: @escaping (Bool) -> any BearerTokenPersisting = { _ in MockBearerTokenStore() }
    ) -> SettingsStore {
        let app = appStore(
            permissionService: permissionService,
            eventsPermissionService: eventsPermissionService,
            contactsPermissionService: contactsPermissionService,
            locationPermissionService: locationPermissionService,
            fullDiskAccessService: fullDiskAccessService,
            notesAutomationService: notesAutomationService,
            messagesAutomationService: messagesAutomationService,
            experimentalFeaturesEnabled: { appSettings.experimentalFeaturesEnabled }
        )
        return SettingsStore(
            appSettings: appSettings,
            serverStore: serverStore,
            bots: bots,
            appStore: app,
            launchAtLoginService: launchAtLoginService,
            makeStorage: makeStorage
        )
    }
}
