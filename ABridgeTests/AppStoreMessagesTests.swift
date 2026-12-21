@testable import ABridge
import Foundation
import Testing

@Suite("AppStoreMessages")
struct AppStoreMessagesTests {
    @Test
    @MainActor
    func requestMessagesAutomationAccessUpdatesStatus() async {
        let notesAutomation = MockAutomationService()
        let messagesAutomation = MockAutomationService()
        messagesAutomation.status = .notDetermined
        messagesAutomation.requestResult = .success(.granted)
        let store = TestStores.appStore(
            fullDiskAccessService: MockFullDiskAccessService(),
            notesAutomationService: notesAutomation,
            messagesAutomationService: messagesAutomation
        )

        await store.requestMessagesAutomationAccess()

        #expect(store.messagesAutomationStatus == .granted)
        #expect(messagesAutomation.requestCallCount == 1)
        #expect(notesAutomation.requestCallCount == 0)
        #expect(store.lastError == nil)
        #expect(store.isRequestingMessagesAutomation == false)
    }

    @Test
    @MainActor
    func requestMessagesAutomationAccessSurfacesLaunchError() async {
        let messagesAutomation = MockAutomationService()
        messagesAutomation.requestResult = .failure(
            MessagesAutomationRequestFailure(message: "Messages did not launch")
        )
        let store = TestStores.appStore(
            fullDiskAccessService: MockFullDiskAccessService(),
            notesAutomationService: MockAutomationService(),
            messagesAutomationService: messagesAutomation
        )

        await store.requestMessagesAutomationAccess()

        #expect(store.lastError == "Messages did not launch")
        #expect(store.isRequestingMessagesAutomation == false)
    }

    @Test
    @MainActor
    func refreshStatusReadsSharedFullDiskAccessAndEachAppsAutomation() {
        let fullDiskAccess = MockFullDiskAccessService()
        fullDiskAccess.status = .granted
        let notesAutomation = MockAutomationService()
        notesAutomation.status = .denied
        let messagesAutomation = MockAutomationService()
        messagesAutomation.status = .granted
        let store = TestStores.appStore(
            permissionService: MockRemindersPermissionService(),
            eventsPermissionService: MockEventsPermissionService(),
            contactsPermissionService: MockContactsPermissionService(),
            locationPermissionService: MockLocationPermissionService(),
            fullDiskAccessService: fullDiskAccess,
            notesAutomationService: notesAutomation,
            messagesAutomationService: messagesAutomation
        )

        store.refreshStatus()

        #expect(store.fullDiskAccessStatus == .granted)
        #expect(store.notesAutomationStatus == .denied)
        #expect(store.messagesAutomationStatus == .granted)
    }

    @Test
    @MainActor
    func pendingMessagesAutomationKeepsRequestAllAvailable() {
        let reminders = MockRemindersPermissionService()
        let events = MockEventsPermissionService()
        let contacts = MockContactsPermissionService()
        let location = MockLocationPermissionService()
        reminders.status = .authorized
        events.status = .authorized
        contacts.status = .authorized
        location.status = .authorized
        let notesAutomation = MockAutomationService()
        notesAutomation.status = .granted
        let messagesAutomation = MockAutomationService()
        messagesAutomation.status = .notDetermined
        let store = TestStores.appStore(
            permissionService: reminders,
            eventsPermissionService: events,
            contactsPermissionService: contacts,
            locationPermissionService: location,
            fullDiskAccessService: MockFullDiskAccessService(),
            notesAutomationService: notesAutomation,
            messagesAutomationService: messagesAutomation
        )

        store.refreshStatus()

        #expect(store.hasPendingOSAccessRequest)
    }

    @Test
    @MainActor
    func optOutSkipsDiskAndAutomationChecksAndPrompts() async {
        let disk = MockFullDiskAccessService()
        disk.status = .granted
        let automation = MockAutomationService()
        automation.status = .granted
        let store = TestStores.appStore(
            permissionService: MockRemindersPermissionService(),
            eventsPermissionService: MockEventsPermissionService(),
            contactsPermissionService: MockContactsPermissionService(),
            locationPermissionService: MockLocationPermissionService(),
            fullDiskAccessService: disk, notesAutomationService: automation, messagesAutomationService: automation,
            experimentalFeaturesEnabled: { false }
        )
        store.refreshStatus()
        store.refreshMessagesStatus()
        store.refreshNotesStatus()
        await store.requestMessagesAutomationAccess()
        await store.requestNotesAutomationAccess()
        #expect(store.fullDiskAccessStatus == .unknown)
        #expect(store.notesAutomationStatus == .unknown)
        #expect(store.messagesAutomationStatus == .unknown)
        #expect(automation.requestCallCount == 0)
    }
}

private struct MessagesAutomationRequestFailure: LocalizedError {
    let message: String

    var errorDescription: String? {
        message
    }
}
