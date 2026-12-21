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
        store.appSettings.experimentalFeaturesEnabled = true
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
    func upgradeRequiresOptInAndPreservesPreviousChoicesAcrossRelaunch() throws {
        let (_, defaults) = try makeStore(suite: "PermissionsStoreProviderEnable.upgrade")
        defaults.set(["messages-send", "messages-search", "notes-edit", "contacts-read"], forKey: "savedCapabilityIDs")
        let store = PermissionsStore(appSettings: AppSettings(defaults: defaults))
        #expect(!store.appSettings.experimentalFeaturesEnabled)
        #expect(store.checkedCapabilityIDs == ["contacts-read"])
        store.applyFullAccessPreset(for: ProviderPermissionKind.standardApps)
        #expect(!store.requiresAppleMessagesAccess)
        #expect(!store.requiresAppleNotesAccess)
        store.applyReadOnlyPreset(for: ProviderPermissionKind.standardApps)
        store.appSettings.experimentalFeaturesEnabled = true
        #expect(store.appSettings.enabledNotesCapabilityIDs == ["notes.edit"])
        #expect(store.requiresAppleMessagesWriteAccess)
        store.setProviderEnabled(false, for: .messages)
        store.setProviderEnabled(false, for: .messages)
        let settings = AppSettings(defaults: defaults)
        #expect(settings.experimentalFeaturesEnabled)
        #expect(settings.enabledMessagesCapabilityIDs.isEmpty)
        #expect(Set(settings.enabledContactsCapabilityIDs) == ["contacts.read", "contacts.search"])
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
        settings.experimentalFeaturesEnabled = true
        settings.saveCapabilityIDs([
            "events-search", "calendars-delete", "messages-send", "messages-search", "vision-text", "mail-send",
        ])
        let store = PermissionsStore(appSettings: settings)
        store.setProviderEnabled(false, for: .messages)
        store.setProviderEnabled(false, for: .vision)
        store.applyReadOnlyPreset(for: ProviderPermissionKind.allCases)
        #expect(store.savedCapabilityIDs == ["events-search"])

        let relaunched = PermissionsStore(appSettings: AppSettings(defaults: defaults))
        relaunched.setProviderEnabled(true, for: .messages)
        relaunched.setProviderEnabled(true, for: .vision)
        relaunched.setProviderEnabled(true, for: .mail)
        #expect(relaunched.savedCapabilityIDs == ["events-search", "messages-search", "vision-text"])
    }

    @Test
    @MainActor
    func fullAccessAddsOnlyMissingToolsForEnabledAppsAndPreservesScope() throws {
        let suite = "PermissionsStoreProviderEnable.\(UUID().uuidString)"
        let (store, defaults) = try makeStore(suite: suite)
        defer { defaults.removePersistentDomain(forName: suite) }
        let sharing = CalendarSharingStore(defaults: defaults) { _ in [] }
        sharing.setSharedIdentifiers(["work"], for: .eventCalendars)
        store.appSettings.experimentalFeaturesEnabled = true
        store.appSettings.saveCapabilityIDs(["messages-search", "events-read", "notes-search"])
        store.setProviderEnabled(false, for: .notes)

        #expect(Set(store.toolsToAdd(for: .messages).map(\.id)) == ["messages-read", "messages-send"])
        #expect(store.toolsToAdd(for: .notes).isEmpty)
        #expect(store.toolsToAdd(for: .contacts).isEmpty)
        store.applyFullAccessPreset(for: ProviderPermissionKind.standardApps)
        #expect(!store.requiresAppleMessagesWriteAccess)
        store.applyFullAccessPreset(for: ProviderPermissionKind.experimentalApps)

        let relaunched = PermissionsStore(appSettings: AppSettings(defaults: defaults))
        #expect(relaunched.requiresAppleMessagesWriteAccess)
        #expect(relaunched.savedCapabilityIDs.contains("calendars-delete"))
        #expect(relaunched.savedCapabilityIDs.contains("events-search"))
        #expect(relaunched.toolsToAdd(for: .messages).isEmpty)
        #expect(relaunched.checkedShippedCount(for: .notes) == 0)
        #expect(relaunched.checkedShippedCount(for: .contacts) == 0)
        #expect(sharing.sharedIdentifiers(for: .eventCalendars) == ["work"])
        relaunched.setProviderEnabled(true, for: .notes)
        #expect(relaunched.appSettings.enabledNotesCapabilityIDs == ["notes.search"])
        relaunched.applyReadOnlyPreset(for: ProviderPermissionKind.experimentalApps)
        #expect(relaunched.savedCapabilityIDs.contains("calendars-delete"))
        #expect(relaunched.requiresAppleMessagesWriteAccess == false)
        #expect(Set(relaunched.appSettings.enabledMessagesCapabilityIDs) == ["messages.read", "messages.search"])
    }

    @Test
    @MainActor
    func editingFullAccessDoesNotEnableAPausedAppOrPublishBeforeSave() throws {
        let suite = "PermissionsStoreProviderEnable.\(UUID().uuidString)"
        let (store, defaults) = try makeStore(suite: suite)
        defer { defaults.removePersistentDomain(forName: suite) }
        let sharing = CalendarSharingStore(defaults: defaults) { _ in [] }
        store.appSettings.experimentalFeaturesEnabled = true
        var draft = store.draft(for: .messages, calendarSharingStore: sharing)
        draft.allowFullAccess()
        #expect(draft.selectedIDs == ["messages-read", "messages-search", "messages-send"])
        #expect(draft.enabled == false)
        store.save(draft, calendarSharingStore: sharing)
        #expect(store.savedCapabilityIDs.isEmpty)

        var active = store.draft(for: .messages, calendarSharingStore: sharing, enabling: true)
        active.restrictToReadOnly()
        store.save(active, calendarSharingStore: sharing)
        active.allowFullAccess()
        #expect(store.requiresAppleMessagesWriteAccess == false)
        store.save(active, calendarSharingStore: sharing)
        #expect(store.requiresAppleMessagesWriteAccess)
    }

    @Test
    @MainActor
    func setupFullAccessRespectsScopeAndDoesNotOverwritePriorChoices() throws {
        let (store, defaults) = try makeStore(suite: "PermissionsStoreProviderEnable.setup")
        let sharing = CalendarSharingStore(defaults: defaults) { _ in [] }
        let basic = store.draft(for: .calendarsAndEvents, calendarSharingStore: sharing, enabling: true)
        #expect(basic.selectedIDs == ["calendars-read", "events-read", "events-search"])
        var full = store.draft(
            for: .calendarsAndEvents, calendarSharingStore: sharing, enabling: true, fullAccessForNewApps: true
        )
        #expect(full.selectedIDs.contains("events-delete"))
        #expect(!full.selectedIDs.contains("events-invitations"))
        #expect(!full.canSave)
        store.save(full, calendarSharingStore: sharing)
        #expect(store.checkedCapabilityIDs.isEmpty)
        full.calendarIDs = ["work"]
        store.save(full, calendarSharingStore: sharing)
        #expect(store.checkedCapabilityIDs.contains("events-delete"))
        #expect(sharing.sharedIdentifiers(for: .eventCalendars) == ["work"])

        store.setChecked(true, for: "vision-text")
        store.setProviderEnabled(false, for: .vision)
        let restored = store.draft(
            for: .vision, calendarSharingStore: sharing, enabling: true, fullAccessForNewApps: true
        )
        #expect(restored.selectedIDs == ["vision-text"])
    }

    @Test(arguments: ProviderPermissionKind.allCases)
    @MainActor
    func readOnlyKeepsAnalysisAndRemovesActionsWithoutAddingTools(kind: ProviderPermissionKind) throws {
        let suite = "PermissionsStoreProviderEnable.\(UUID().uuidString)"
        let (store, defaults) = try makeStore(suite: suite)
        defer { defaults.removePersistentDomain(forName: suite) }
        store.appSettings.experimentalFeaturesEnabled = true
        let sharing = CalendarSharingStore(defaults: defaults) { _ in [] }
        var draft = store.draft(for: kind, calendarSharingStore: sharing, enabling: true)
        let initial = draft.selectedIDs
        draft.allowFullAccess()
        draft.restrictToReadOnly()
        if kind == .vision {
            #expect(initial == ["vision-barcodes"])
            #expect(draft.selectedIDs == ["vision-text", "vision-document", "vision-faces", "vision-barcodes"])
        } else {
            #expect(draft.selectedIDs == initial)
        }
        #expect(store.checkedCapabilityIDs.isEmpty)
    }

    @Test(arguments: [ProviderPermissionKind.messages, .mapkit])
    @MainActor
    func actionShortcutDoesNotRestoreOtherReads(kind: ProviderPermissionKind) throws {
        let suite = "PermissionsStoreProviderEnable.\(UUID().uuidString)"
        let (store, defaults) = try makeStore(suite: suite)
        defer { defaults.removePersistentDomain(forName: suite) }
        store.appSettings.experimentalFeaturesEnabled = true
        let sharing = CalendarSharingStore(defaults: defaults) { _ in [] }
        var draft = store.draft(for: kind, calendarSharingStore: sharing, enabling: true)
        let read = kind == .messages ? "messages-search" : "mapkit-search"
        let action = kind == .messages ? "messages-send" : "mapkit-navigation"
        draft.selectedIDs = [read]
        draft.allowActions()
        #expect(draft.selectedIDs == [read, action])
        draft.restrictToReadOnly()
        #expect(draft.selectedIDs == [read])
    }

    @Test
    @MainActor
    func mixedWhenPartial() throws {
        let (store, _) = try makeStore(suite: "PermissionsStoreProviderEnable.mixed")
        store.setChecked(true, for: "read")
        #expect(store.enableState(for: .reminders) == .mixed)
    }
}
