@testable import ABridge
import Foundation
import Testing

@Suite("SettingsStoreGatedCapabilities")
@MainActor
struct SettingsStoreGatedCapabilitiesTests {
    private let mock = MockServerService()
    private let reminders = MockRemindersPermissionService()
    private let contacts = MockContactsPermissionService()
    private let location = MockLocationPermissionService()

    private func makeSettings(_ bot: BotProfile) throws -> SettingsStore {
        let defaults = try #require(UserDefaults(suiteName: UUID().uuidString))
        let appSettings = AppSettings(defaults: defaults)
        appSettings.mcpEnabled = true
        return TestStores.settingsStore(
            appSettings: appSettings, serverStore: ServerStore(serverService: mock), bots: BotStore(profiles: [bot]),
            permissionService: reminders, contactsPermissionService: contacts, locationPermissionService: location
        )
    }

    @Test
    func losingRemindersAccessRemovesTheToolUntilReauthorized() async throws {
        let bot = TestStores.bot(.reminders, ["eventkit_reminders_list_lists"])
        let settings = try makeSettings(bot)
        reminders.status = .authorized
        await settings.performLaunchRestoreIfNeeded()
        #expect(await mock.lastEnabledCapabilities == ["eventkit.reminders.read"])
        reminders.status = .denied
        await settings.refreshBotAccess()
        #expect(await mock.startCallCount == 2)
        #expect(await mock.lastEnabledCapabilities == [])
        #expect(await mock.activeBots.flatMap(\.toolNames).isEmpty)
        reminders.status = .authorized
        await settings.refreshBotAccess()
        #expect(await mock.activeBots.first?.toolNames == ["eventkit_reminders_list_lists"])
    }

    @Test
    func losingContactsAccessRemovesContacts() async throws {
        let settings = try makeSettings(TestStores.bot(.contacts, ["contacts_list_contacts"]))
        contacts.status = .authorized
        await settings.performLaunchRestoreIfNeeded()
        #expect(await mock.lastEnabledCapabilities == ["contacts.read"])
        contacts.status = .denied
        await settings.refreshBotAccess()
        #expect(await mock.startCallCount == 2)
        #expect(await mock.lastEnabledCapabilities == [])
    }

    @Test
    func rotationAndRestoreNeverGrantRemindersWithoutAuthorization() async throws {
        let bot = TestStores.bot(.reminders, ["eventkit_reminders_list_lists"])
        let settings = try makeSettings(bot)
        reminders.status = .denied
        await settings.performLaunchRestoreIfNeeded()
        #expect(await mock.startCallCount == 1)
        #expect(await mock.lastEnabledCapabilities == [])
        reminders.status = .notDetermined
        try await settings.saveBots([BotStore.renew(bot)])
        #expect(await mock.lastEnabledCapabilities == [])
        #expect(await mock.activeBots.flatMap(\.toolNames).isEmpty)
    }

    @Test
    func locationGatesCoreLocationWithoutBlockingMaps() async throws {
        var bot = TestStores.bot(.mapkit, ["mapkit_search_places"])
        bot.permissions["corelocation"] = BotGrant(enabled: true, tools: ["corelocation_get_current_location"])
        let settings = try makeSettings(bot)
        location.status = .denied
        await settings.refreshBotAccess()
        #expect(await mock.lastEnabledCapabilities == ["mapkit.search"])
        location.status = .authorized
        await settings.refreshBotAccess()
        #expect(await mock.lastEnabledCapabilities?.sorted() == ["corelocation.read", "mapkit.search"])
    }

    @Test
    func launchAndPermissionRepairRespectExperimentalConsentOnUpgrade() async throws {
        let suite = "SettingsStoreTests.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set(["messages-send", "notes-read", "mapkit-search"], forKey: "savedCapabilityIDs")
        let appSettings = AppSettings(defaults: defaults)
        appSettings.mcpEnabled = true
        let disk = MockFolderAccessService()
        disk.statuses = [.messages: .granted, .notes: .granted]
        let automation = MockAutomationService()
        automation.status = .granted
        let credentials = MockBearerTokenStore(storedToken: "0123456789abcdef0123456789abcdef")
        let settings = TestStores.settingsStore(
            appSettings: appSettings, serverStore: ServerStore(serverService: mock),
            bots: BotStore(settings: appSettings, calendars: nil, storage: credentials),
            folderAccessService: disk, notesAutomationService: automation, messagesAutomationService: automation
        )
        await settings.performLaunchRestoreIfNeeded()
        #expect(await mock.lastEnabledCapabilities == ["mapkit.search"])
        appSettings.experimentalFeaturesEnabled = true
        await settings.restartServer()
        let tools = try #require(await mock.lastEnabledCapabilities)
        #expect(Set(tools) == ["mapkit.search", "notes.read", "messages.send"])
    }
}
