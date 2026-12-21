@testable import ABridge
import Foundation
import Testing

@Suite("SettingsStoreCalendarCapabilities")
struct SettingsStoreCalendarCapabilitiesTests {
    @Test
    @MainActor
    func performLaunchRestoreAppliesCalendarCapabilitiesWhenEventsAuthorized() async throws {
        let suiteName = "SettingsStoreCalendarCapabilitiesTests.launchRestore"
        let defaults = try #require(UserDefaults(suiteName: suiteName))
        defaults.removePersistentDomain(forName: suiteName)
        let appSettings = AppSettings(defaults: defaults)
        appSettings.mcpEnabled = true
        let bot = TestStores.bot(.calendarsAndEvents, ["eventkit_calendars_list_calendars"])

        let remindersMock = MockRemindersPermissionService()
        remindersMock.status = .denied
        let eventsMock = MockEventsPermissionService()
        eventsMock.status = .authorized
        let mock = MockServerService()
        let serverStore = ServerStore(serverService: mock)
        let settingsStore = TestStores.settingsStore(
            appSettings: appSettings,
            serverStore: serverStore,
            bots: BotStore(profiles: [bot]),
            permissionService: remindersMock,
            eventsPermissionService: eventsMock
        )

        await settingsStore.performLaunchRestoreIfNeeded()

        #expect(await mock.startCallCount == 1)
        #expect(await mock.lastEnabledCapabilities == ["eventkit.calendars.read"])
    }

    @Test
    @MainActor
    func performLaunchRestoreOmitsCalendarCapabilitiesWithoutEventsAccess() async throws {
        let suiteName = "SettingsStoreCalendarCapabilitiesTests.launchRestoreDenied"
        let defaults = try #require(UserDefaults(suiteName: suiteName))
        defaults.removePersistentDomain(forName: suiteName)
        let appSettings = AppSettings(defaults: defaults)
        appSettings.mcpEnabled = true
        let bot = TestStores.bot(.calendarsAndEvents, ["eventkit_calendars_list_calendars"])

        let eventsMock = MockEventsPermissionService()
        eventsMock.status = .denied
        let mock = MockServerService()
        let serverStore = ServerStore(serverService: mock)
        let settingsStore = TestStores.settingsStore(
            appSettings: appSettings,
            serverStore: serverStore,
            bots: BotStore(profiles: [bot]),
            eventsPermissionService: eventsMock
        )

        await settingsStore.performLaunchRestoreIfNeeded()

        #expect(await mock.startCallCount == 1)
        #expect(await mock.lastEnabledCapabilities == [])
    }
}
