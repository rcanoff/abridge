@testable import ABridge
import Foundation

final class MockABridgeAppStoreMaker: ABridgeAppStoreMaking, @unchecked Sendable {
    private let suiteName: String
    private(set) var makeStoresCallCount = 0

    init(suiteName: String = "MockABridgeAppStoreMaker.stores") {
        self.suiteName = suiteName
    }

    @MainActor
    func makeStores() -> ABridgeAppBootstrap.Stores {
        makeStoresCallCount += 1
        let defaults = UserDefaults(suiteName: suiteName) ?? .standard
        defaults.removePersistentDomain(forName: suiteName)
        let appSettings = AppSettings(defaults: defaults)
        let mock = MockServerService()
        let serverStore = ServerStore(serverService: mock)
        let permissionService = RemindersPermissionService()
        let eventsPermissionService = EventsPermissionService()
        let contactsPermissionService = ContactsPermissionService()
        let locationPermissionService = LocationPermissionService()
        let fullDiskAccessService = MockFullDiskAccessService()
        let notesAutomationService = Self.grantedAutomation()
        let messagesAutomationService = Self.grantedAutomation()
        let store = TestStores.appStore(
            permissionService: permissionService,
            eventsPermissionService: eventsPermissionService,
            contactsPermissionService: contactsPermissionService,
            locationPermissionService: locationPermissionService,
            fullDiskAccessService: fullDiskAccessService,
            notesAutomationService: notesAutomationService,
            messagesAutomationService: messagesAutomationService
        )
        let settingsStore = TestStores.settingsStore(
            appSettings: appSettings,
            serverStore: serverStore,
            permissionService: permissionService,
            eventsPermissionService: eventsPermissionService,
            contactsPermissionService: contactsPermissionService,
            locationPermissionService: locationPermissionService,
            fullDiskAccessService: fullDiskAccessService,
            notesAutomationService: notesAutomationService,
            messagesAutomationService: messagesAutomationService
        )
        let permissionsStore = PermissionsStore(appSettings: appSettings)
        return ABridgeAppBootstrap.Stores(
            appSettings: appSettings,
            serverStore: serverStore,
            store: store,
            permissionsStore: permissionsStore,
            settingsStore: settingsStore,
            calendarSharingStore: CalendarSharingStore(defaults: defaults) { _ in [] },
            mailAccountsStore: MailAccountsStore(
                appSettings: appSettings,
                credentials: MockMailCredentialStore(),
                core: MockMailCoreService(),
                fetchStatuses: { [] },
                applyAccountsChange: {}
            )
        )
    }

    @MainActor
    private static func grantedAutomation() -> MockAutomationService {
        let service = MockAutomationService()
        service.status = .granted
        return service
    }
}
