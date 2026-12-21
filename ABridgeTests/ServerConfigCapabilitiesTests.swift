@testable import ABridge
import Foundation
import Testing

@Suite("ServerConfigCapabilities")
@MainActor
struct ServerConfigCapabilitiesTests {
    @Test
    func onlyBotGrantsContributeToTheUnionEvenWhenOSAccessAndOldSettingsAllowMore() async throws {
        let suite = UUID().uuidString
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set(["contacts-read", "read"], forKey: "savedCapabilityIDs")
        let contacts = MockContactsPermissionService()
        contacts.status = .authorized
        let reminders = MockRemindersPermissionService()
        reminders.status = .authorized
        let mock = MockServerService()
        let settings = TestStores.settingsStore(
            appSettings: AppSettings(defaults: defaults), serverStore: ServerStore(serverService: mock),
            permissionService: reminders, contactsPermissionService: contacts
        )
        await settings.applyMCPEnabledChange(true)
        #expect(await mock.lastEnabledCapabilities == [])
        #expect(await mock.activeBots.isEmpty)

        let first = TestStores.bot(.reminders, ["eventkit_reminders_list_lists"])
        var second = TestStores.bot(.mapkit, ["mapkit_search_places"])
        second.name = "Maps"
        second.token = "22222222222222222222222222222222"
        try await settings.saveBots([first, second])

        let granted = try #require(await mock.lastEnabledCapabilities)
        #expect(granted.sorted() == ["eventkit.reminders.read", "mapkit.search"])
        let active = await mock.activeBots
        #expect(active.first { $0.botId == first.id }?.toolNames == ["eventkit_reminders_list_lists"])
        #expect(active.first { $0.botId == second.id }?.toolNames == ["mapkit_search_places"])
    }
}
