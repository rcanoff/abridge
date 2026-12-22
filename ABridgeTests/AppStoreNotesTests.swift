@testable import ABridge
import Foundation
import Testing

@Suite("AppStoreNotes")
struct AppStoreNotesTests {
    @Test
    @MainActor
    func requestNotesAutomationAccessUpdatesStatus() async {
        let automation = MockAutomationService()
        automation.status = .notDetermined
        automation.requestResult = .success(.granted)
        let store = TestStores.appStore(notesAutomationService: automation)

        await store.requestNotesAutomationAccess()

        #expect(store.notesAutomationStatus == .granted)
        #expect(automation.requestCallCount == 1)
        #expect(store.lastError == nil)
        #expect(store.isRequestingNotesAutomation == false)
    }

    @Test
    @MainActor
    func requestNotesAutomationAccessSurfacesLaunchError() async {
        let automation = MockAutomationService()
        automation.requestResult = .failure(NotesAutomationRequestFailure(message: "Notes did not launch"))
        let store = TestStores.appStore(
            folderAccessService: MockFolderAccessService(),
            notesAutomationService: automation
        )

        await store.requestNotesAutomationAccess()

        #expect(store.lastError == "Notes did not launch")
        #expect(store.isRequestingNotesAutomation == false)
    }

    @Test
    @MainActor
    func requestingNotesDoesNotRequestMessages() async {
        let folders = MockFolderAccessService()
        let store = TestStores.appStore(folderAccessService: folders)
        await store.requestFolderAccess(.notes)
        #expect(store.folderAccess[.notes] == .granted)
        #expect(store.folderAccess[.messages] == .notGranted)
        #expect(folders.requests == [.notes])
    }

    @Test
    @MainActor
    func forgettingNotesPreservesMessagesAndAttachments() async {
        let folders = MockFolderAccessService()
        let store = TestStores.appStore(folderAccessService: folders)
        await store.requestFolderAccess(.messages)
        await store.requestFolderAccess(.attachments)
        await store.requestFolderAccess(.notes)
        #expect(OSAccessGrantSnapshot(from: store).notesGrant.folderGranted)

        store.forgetFolder(.notes)
        #expect(OSAccessGrantSnapshot(from: store).notesGrant.folderGranted == false)
        store.refreshStatus()
        let grants = OSAccessGrantSnapshot(from: store)
        #expect(grants.notesGrant.folderGranted == false)
        #expect(grants.messagesGrant.folderGranted)
        #expect(grants.hasAccess(to: .attachments))
    }

    @Test
    @MainActor
    func openAutomationPrivacySettingsUsesPrivacyAutomation() {
        let urlOpener = MockURLOpener()
        let store = TestStores.appStore(urlOpener: urlOpener)

        store.openAutomationPrivacySettings()

        #expect(
            urlOpener.openedURL?.absoluteString
                == "x-apple.systempreferences:com.apple.preference.security?Privacy_Automation"
        )
        #expect(store.lastError == nil)
    }
}

private struct NotesAutomationRequestFailure: LocalizedError {
    let message: String

    var errorDescription: String? {
        message
    }
}
