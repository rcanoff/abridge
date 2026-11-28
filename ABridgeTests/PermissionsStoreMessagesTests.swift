@testable import ABridge
import Foundation
import Testing

@Suite("PermissionsStoreMessages")
struct PermissionsStoreMessagesTests {
    @Test
    @MainActor
    func messagesSettingsIDsMarkReadAndSendAccess() throws {
        let store = try isolatedStore("PermissionsStoreMessagesTests.requires")
        #expect(!store.requiresAppleMessagesAccess)
        #expect(!store.requiresAppleMessagesWriteAccess)

        try store.setChecked(true, for: settingsID(for: "messages.read"))
        #expect(store.requiresAppleMessagesAccess)
        #expect(!store.requiresAppleMessagesWriteAccess)
        #expect(!store.requiresAppleNotesAccess)

        try store.setChecked(true, for: settingsID(for: "messages.send"))
        #expect(store.requiresAppleMessagesWriteAccess)
        #expect(!store.requiresAppleNotesWriteAccess)
    }

    @Test
    @MainActor
    func turningMessagesOnLeavesSendOff() throws {
        let store = try isolatedStore("PermissionsStoreMessagesTests.enableDefaults")
        let read = try settingsID(for: "messages.read")
        let search = try settingsID(for: "messages.search")
        let send = try settingsID(for: "messages.send")

        store.setProviderEnabled(true, for: .messages)

        #expect(store.checkedCapabilityIDs == [read, search])
        #expect(store.savedCapabilityIDs == [read, search])
        #expect(store.defaultOnCapabilityIDs(for: .messages) == [read, search])
        #expect(store.shippedCapabilityIDs(for: .messages) == [read, search, send])
        #expect(store.enableState(for: .messages) == .on)
        #expect(!store.requiresAppleMessagesWriteAccess)
        #expect(store.checkedShippedCount(for: .notes) == 0)
    }

    @Test
    @MainActor
    func checkedSendStaysOnAcrossReloadAndProviderSwitch() throws {
        let suiteName = "PermissionsStoreMessagesTests.sendPersists"
        let defaults = try #require(UserDefaults(suiteName: suiteName))
        defaults.removePersistentDomain(forName: suiteName)
        let send = try settingsID(for: "messages.send")
        let store = PermissionsStore(appSettings: AppSettings(defaults: defaults))

        store.setProviderEnabled(true, for: .messages)
        store.setChecked(true, for: send)
        store.setProviderEnabled(true, for: .messages)
        #expect(store.checkedCapabilityIDs.contains(send))

        let reloaded = PermissionsStore(appSettings: AppSettings(defaults: defaults))
        #expect(reloaded.checkedCapabilityIDs.contains(send))
        #expect(reloaded.requiresAppleMessagesWriteAccess)
        #expect(reloaded.enableState(for: .messages) == .on)

        reloaded.reloadFromSettings()
        #expect(reloaded.checkedCapabilityIDs.contains(send))

        reloaded.setProviderEnabled(false, for: .messages)
        #expect(!reloaded.checkedCapabilityIDs.contains(send))
    }

    @Test
    @MainActor
    func turningNotesOnStillChecksEveryNotesCapability() throws {
        let store = try isolatedStore("PermissionsStoreMessagesTests.notesUnchanged")

        store.setProviderEnabled(true, for: .notes)

        let notes = CapabilityCatalog.notesCapabilities.filter(\.shipped).map(\.id)
        #expect(store.defaultOnCapabilityIDs(for: .notes) == notes)
        #expect(store.checkedCapabilityIDs == Set(notes))
        #expect(store.enableState(for: .notes) == .on)
        #expect(store.requiresAppleNotesWriteAccess)
        #expect(CapabilityCatalog.notesCapabilities.allSatisfy { !$0.isOptIn })
    }

    @Test
    @MainActor
    func onlySendIsOptIn() {
        #expect(CapabilityCatalog.optInCapabilityIDs == ["messages.send"])
        #expect(CapabilityCatalog.messagesCapabilities.filter(\.isOptIn).map(\.capabilityID) == ["messages.send"])
    }

    @Test
    @MainActor
    func toggleAppliesMessagesReadsWithFullDiskAccessOnly() throws {
        let store = try isolatedStore("PermissionsStoreMessagesTests.reads")
        let read = try settingsID(for: "messages.read")

        #expect(!store.shouldApplySavedCapabilitiesAfterToggle(
            enabling: true,
            capabilityID: read,
            authorization: authorization(fullDiskAccessGranted: false, messagesAutomationDenied: false)
        ))
        #expect(store.shouldApplySavedCapabilitiesAfterToggle(
            enabling: true,
            capabilityID: read,
            authorization: authorization(fullDiskAccessGranted: true, messagesAutomationDenied: true)
        ))
    }

    @Test
    @MainActor
    func toggleAppliesMessagesSendOnlyWhenMessagesAutomationIsNotDenied() throws {
        let store = try isolatedStore("PermissionsStoreMessagesTests.send")
        let send = try settingsID(for: "messages.send")

        #expect(!store.shouldApplySavedCapabilitiesAfterToggle(
            enabling: true,
            capabilityID: send,
            authorization: authorization(fullDiskAccessGranted: true, messagesAutomationDenied: true)
        ))
        #expect(store.shouldApplySavedCapabilitiesAfterToggle(
            enabling: true,
            capabilityID: send,
            authorization: authorization(fullDiskAccessGranted: true, messagesAutomationDenied: false)
        ))
        // Notes' Automation denial does not hold back Messages.
        #expect(store.shouldApplySavedCapabilitiesAfterToggle(
            enabling: true,
            capabilityID: send,
            authorization: ApplePermissionAuthorization(
                remindersAuthorized: false,
                eventsAuthorized: false,
                contactsAuthorized: false,
                locationAuthorized: false,
                fullDiskAccessGranted: true,
                notesAutomationDenied: true,
                messagesAutomationDenied: false
            )
        ))
    }

    @MainActor
    private func isolatedStore(_ suiteName: String) throws -> PermissionsStore {
        let defaults = try #require(UserDefaults(suiteName: suiteName))
        defaults.removePersistentDomain(forName: suiteName)
        return PermissionsStore(appSettings: AppSettings(defaults: defaults))
    }

    private func settingsID(for capabilityID: String) throws -> String {
        try #require(CapabilityCatalog.messagesCapabilities.first { $0.capabilityID == capabilityID }).id
    }

    private func authorization(
        fullDiskAccessGranted: Bool,
        messagesAutomationDenied: Bool
    ) -> ApplePermissionAuthorization {
        ApplePermissionAuthorization(
            remindersAuthorized: false,
            eventsAuthorized: false,
            contactsAuthorized: false,
            locationAuthorized: false,
            fullDiskAccessGranted: fullDiskAccessGranted,
            messagesAutomationDenied: messagesAutomationDenied
        )
    }
}
