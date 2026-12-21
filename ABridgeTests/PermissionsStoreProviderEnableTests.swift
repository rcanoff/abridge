@testable import ABridge
import Foundation
import Testing

@Suite("PermissionsStoreProviderEnable")
struct PermissionsStoreProviderEnableTests {
    @MainActor
    private func makeStore(suite: String) throws -> (PermissionsStore, UserDefaults) {
        let defaults = try #require(UserDefaults(suiteName: suite))
        defaults.removePersistentDomain(forName: suite)
        return (PermissionsStore(appSettings: AppSettings(defaults: defaults)), defaults)
    }

    @Test
    @MainActor
    func newProvidersPublishOnlyExplicitReadTools() throws {
        let (store, _) = try makeStore(suite: "PermissionsStoreProviderEnable.defaults")
        for kind in ProviderPermissionKind.allCases {
            store.setProviderEnabled(true, for: kind)
        }
        #expect(store.savedCapabilityIDs == [
            "read", "search", "calendars-read", "events-read", "events-search", "contacts-read", "contacts-search",
            "messages-read", "messages-search", "notes-read", "notes-search", "vision-barcodes", "corelocation-read",
            "mail-read", "mail-search", "mapkit-search", "mapkit-geocode", "mapkit-routing", "mapkit-read",
        ])
    }

    @Test
    @MainActor
    func pauseOnUpgradeRestoresOnlyChosenToolsAfterRelaunch() throws {
        let (_, defaults) = try makeStore(suite: "PermissionsStoreProviderEnable.upgrade")
        defaults.set(["messages-send", "messages-search", "contacts-read"], forKey: "savedCapabilityIDs")
        let store = PermissionsStore(appSettings: AppSettings(defaults: defaults))
        #expect(store.requiresAppleMessagesWriteAccess)
        store.setProviderEnabled(false, for: .messages)
        store.setProviderEnabled(false, for: .messages)
        let settings = AppSettings(defaults: defaults)
        #expect(settings.enabledMessagesCapabilityIDs.isEmpty)
        #expect(settings.enabledContactsCapabilityIDs == ["contacts.read"])
        let relaunched = PermissionsStore(appSettings: settings)
        relaunched.setProviderEnabled(true, for: .messages)
        relaunched.setProviderEnabled(true, for: .messages)
        #expect(Set(settings.enabledMessagesCapabilityIDs) == ["messages.search", "messages.send"])
    }

    @Test
    @MainActor
    func presetNarrowsActiveAndPausedAppsWithoutAddingReads() throws {
        let (_, defaults) = try makeStore(suite: "PermissionsStoreProviderEnable.preset")
        let settings = AppSettings(defaults: defaults)
        settings.saveCapabilityIDs([
            "events-search", "calendars-delete", "messages-send", "messages-search", "vision-text", "mail-send",
        ])
        let store = PermissionsStore(appSettings: settings)
        store.setProviderEnabled(false, for: .messages)
        store.setProviderEnabled(false, for: .vision)
        store.applyReadOnlyPreset()
        #expect(store.savedCapabilityIDs == ["events-search"])

        let relaunched = PermissionsStore(appSettings: AppSettings(defaults: defaults))
        relaunched.setProviderEnabled(true, for: .messages)
        relaunched.setProviderEnabled(true, for: .vision)
        relaunched.setProviderEnabled(true, for: .mail)
        #expect(relaunched.savedCapabilityIDs == ["events-search", "messages-search"])
    }

    @Test
    @MainActor
    func editingPausedToolsAndRestrictingDuringSetupCannotPublishWrites() throws {
        let (store, defaults) = try makeStore(suite: "PermissionsStoreProviderEnable.setup")
        let sharing = CalendarSharingStore(defaults: defaults) { _ in [] }
        var editor = store.draft(for: .notes, calendarSharingStore: sharing)
        editor.selectedIDs = ["notes-edit", "notes-search"]
        store.save(editor, calendarSharingStore: sharing)
        #expect(store.savedCapabilityIDs.isEmpty)
        let setup = store.draft(for: .notes, calendarSharingStore: sharing, enabling: true, readOnlySetup: true)
        store.save(setup, calendarSharingStore: sharing)
        #expect(store.savedCapabilityIDs == ["notes-search"])
    }

    @Test
    @MainActor
    func mixedWhenPartial() throws {
        let (store, _) = try makeStore(suite: "PermissionsStoreProviderEnable.mixed")
        store.setChecked(true, for: "read")
        #expect(store.enableState(for: .reminders) == .mixed)
    }
}
