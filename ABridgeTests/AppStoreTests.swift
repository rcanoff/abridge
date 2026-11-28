@testable import ABridge
import Foundation
import Testing

@Suite("AppStore")
struct AppStoreTests {
    @Test
    @MainActor
    func refreshStatusUpdatesPermissionStatus() {
        let mock = MockRemindersPermissionService()
        mock.status = .denied
        let store = TestStores.appStore(
            permissionService: mock,
            fullDiskAccessService: MockFullDiskAccessService(),
            notesAutomationService: MockAutomationService(),
            messagesAutomationService: MockAutomationService()
        )

        store.refreshStatus()

        #expect(store.permissionStatus == .denied)
    }

    @Test
    @MainActor
    func requestAccessUpdatesStatusOnSuccess() async {
        let mock = MockRemindersPermissionService()
        mock.status = .notDetermined
        mock.requestResult = .success(.authorized)
        let store = TestStores.appStore(permissionService: mock)

        await store.requestAccess()

        #expect(store.permissionStatus == .authorized)
        #expect(store.isRequestingPermission == false)
        #expect(store.lastError == nil)
        #expect(mock.requestCallCount == 1)
    }

    @Test
    @MainActor
    func requestAccessSetsErrorOnFailure() async {
        let mock = MockRemindersPermissionService()
        mock.requestResult = .failure(
            RemindersPermissionError.requestFailed("permission denied by user")
        )
        let store = TestStores.appStore(
            permissionService: mock,
            fullDiskAccessService: MockFullDiskAccessService(),
            notesAutomationService: MockAutomationService(),
            messagesAutomationService: MockAutomationService()
        )

        await store.requestAccess()

        #expect(store.lastError == "permission denied by user")
        #expect(store.isRequestingPermission == false)
    }

    @Test
    @MainActor
    func requestAccessTogglesLoadingState() async {
        let mock = BlockingRemindersPermissionService()
        let store = TestStores.appStore(permissionService: mock)

        let task = Task { await store.requestAccess() }
        await Task.yield()

        #expect(store.isRequestingPermission == true)

        mock.resume(with: .success(.authorized))
        await task.value

        #expect(store.isRequestingPermission == false)
    }

    @Test
    @MainActor
    func openRemindersPrivacySettingsClearsErrorOnSuccess() {
        let urlOpener = MockURLOpener()
        urlOpener.shouldSucceed = true
        let store = TestStores.appStore(urlOpener: urlOpener)

        store.openRemindersPrivacySettings()

        #expect(store.lastError == nil)
        #expect(urlOpener.openedURL != nil)
    }

    @Test
    @MainActor
    func refreshStatusKeepsGrantedAccessAfterRequestDespiteStaleEventKit() async {
        let service = StaleRemindersPermissionService()
        let store = TestStores.appStore(
            permissionService: service,
            fullDiskAccessService: MockFullDiskAccessService(),
            notesAutomationService: MockAutomationService(),
            messagesAutomationService: MockAutomationService()
        )

        await store.requestAccess()
        store.refreshStatus()

        #expect(store.permissionStatus == .authorized)
        #expect(store.permissionStatus.grantsReadAccess)
    }

    @Test
    @MainActor
    func openRemindersPrivacySettingsSetsErrorOnFailure() {
        let urlOpener = MockURLOpener()
        urlOpener.shouldSucceed = false
        let store = TestStores.appStore(urlOpener: urlOpener)

        store.openRemindersPrivacySettings()

        #expect(store.lastError == "Unable to open Reminders privacy settings.")
    }

    @Test
    @MainActor
    func refreshStatusUpdatesCalendarPermissionStatus() {
        let mock = MockEventsPermissionService()
        mock.status = .denied
        let store = TestStores.appStore(
            eventsPermissionService: mock,
            fullDiskAccessService: MockFullDiskAccessService(),
            notesAutomationService: MockAutomationService(),
            messagesAutomationService: MockAutomationService()
        )

        store.refreshStatus()

        #expect(store.calendarPermissionStatus == .denied)
    }

    @Test
    @MainActor
    func requestCalendarAccessUpdatesStatusOnSuccess() async {
        let mock = MockEventsPermissionService()
        mock.status = .notDetermined
        mock.requestResult = .success(.authorized)
        let store = TestStores.appStore(eventsPermissionService: mock)

        await store.requestCalendarAccess()

        #expect(store.calendarPermissionStatus == .authorized)
        #expect(store.isRequestingCalendarPermission == false)
        #expect(store.lastError == nil)
        #expect(mock.requestCallCount == 1)
    }

    @Test
    @MainActor
    func requestCalendarAccessSetsErrorOnFailure() async {
        let mock = MockEventsPermissionService()
        mock.requestResult = .failure(
            EventsPermissionError.requestFailed("permission denied by user")
        )
        let store = TestStores.appStore(eventsPermissionService: mock)

        await store.requestCalendarAccess()

        #expect(store.lastError == "permission denied by user")
        #expect(store.isRequestingCalendarPermission == false)
    }

    @Test
    @MainActor
    func openCalendarPrivacySettingsClearsErrorOnSuccess() {
        let urlOpener = MockURLOpener()
        urlOpener.shouldSucceed = true
        let store = TestStores.appStore(urlOpener: urlOpener)

        store.openCalendarPrivacySettings()

        #expect(store.lastError == nil)
        #expect(urlOpener.openedURL != nil)
    }

    @Test
    @MainActor
    func openCalendarPrivacySettingsSetsErrorOnFailure() {
        let urlOpener = MockURLOpener()
        urlOpener.shouldSucceed = false
        let store = TestStores.appStore(urlOpener: urlOpener)

        store.openCalendarPrivacySettings()

        #expect(store.lastError == "Unable to open Calendars privacy settings.")
    }
}
