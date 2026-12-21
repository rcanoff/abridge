import Foundation
import Observation

@Observable
@MainActor
final class PermissionsStore {
    let appSettings: AppSettings
    private let serverStore: ServerStore?

    init(appSettings: AppSettings, serverStore: ServerStore? = nil) {
        self.serverStore = serverStore
        self.appSettings = appSettings
    }

    var unavailableMailIDs: Set<String> {
        serverStore?.unavailableMailIDs ?? []
    }

    var checkedCapabilityIDs: Set<String> {
        appSettings.activeCapabilityIDs
    }

    var savedCapabilityIDs: Set<String> {
        appSettings.savedCapabilityIDs
    }

    var requiresAppleRemindersAccess: Bool {
        requiresAccess(to: CapabilityCatalog.remindersCapabilities)
    }

    var requiresAppleContactsAccess: Bool {
        requiresAccess(to: CapabilityCatalog.contactsCapabilities)
    }

    var requiresAppleLocationAccess: Bool {
        requiresAccess(to: CapabilityCatalog.corelocationCapabilities)
    }

    var requiresAppleNotesAccess: Bool {
        requiresAccess(to: CapabilityCatalog.notesCapabilities)
    }

    var requiresAppleNotesWriteAccess: Bool {
        requiresWriteAccess(to: CapabilityCatalog.notesCapabilities, gate: .notes)
    }

    var requiresAppleMessagesAccess: Bool {
        requiresAccess(to: CapabilityCatalog.messagesCapabilities)
    }

    var requiresAppleMessagesWriteAccess: Bool {
        requiresWriteAccess(to: CapabilityCatalog.messagesCapabilities, gate: .messages)
    }

    private func requiresAccess(to capabilities: [CapabilityDefinition]) -> Bool {
        capabilities.contains { $0.shipped && checkedCapabilityIDs.contains($0.id) }
    }

    private func requiresWriteAccess(
        to capabilities: [CapabilityDefinition],
        gate: ScriptedAppCapabilityGate
    ) -> Bool {
        capabilities.contains {
            $0.shipped && checkedCapabilityIDs.contains($0.id) && gate.isWrite($0.capabilityID)
        }
    }

    func setChecked(_ checked: Bool, for capabilityID: String) {
        var updated = checkedCapabilityIDs
        if checked {
            updated.insert(capabilityID)
        } else {
            updated.remove(capabilityID)
        }
        appSettings.saveCapabilityIDs(updated)
    }

    func shouldApplySavedCapabilitiesAfterToggle(
        enabling: Bool,
        capabilityID: String,
        authorization: ApplePermissionAuthorization
    ) -> Bool {
        guard enabling else { return true }

        if CapabilityCatalog.calendarsCapabilities.contains(where: { $0.id == capabilityID && $0.shipped }) {
            return authorization.eventsAuthorized
        }

        if CapabilityCatalog.eventsCapabilities.contains(where: { $0.id == capabilityID && $0.shipped }) {
            return authorization.eventsAuthorized
        }

        if CapabilityCatalog.contactsCapabilities.contains(where: { $0.id == capabilityID && $0.shipped }) {
            return authorization.contactsAuthorized
        }

        if CapabilityCatalog.mapkitCapabilities.contains(where: { $0.id == capabilityID && $0.shipped }) {
            return true
        }

        if CapabilityCatalog.corelocationCapabilities.contains(where: { $0.id == capabilityID && $0.shipped }) {
            return authorization.locationAuthorized
        }

        if CapabilityCatalog.visionCapabilities.contains(where: { $0.id == capabilityID }) {
            return true
        }

        // Mail needs no OS access; the server receives it once an account exists.
        if CapabilityCatalog.mailCapabilities.contains(where: { $0.id == capabilityID && $0.shipped }) {
            return true
        }

        if let decision = scriptedAppDecision(
            capabilityID: capabilityID,
            in: CapabilityCatalog.notesCapabilities,
            gate: .notes,
            grant: ScriptedAppAccessGrant(
                fullDiskAccessGranted: authorization.fullDiskAccessGranted,
                automationAllowsWrite: !authorization.notesAutomationDenied
            )
        ) ?? scriptedAppDecision(
            capabilityID: capabilityID,
            in: CapabilityCatalog.messagesCapabilities,
            gate: .messages,
            grant: ScriptedAppAccessGrant(
                fullDiskAccessGranted: authorization.fullDiskAccessGranted,
                automationAllowsWrite: !authorization.messagesAutomationDenied
            )
        ) {
            return decision
        }

        return authorization.remindersAuthorized
    }

    /// The gate's answer for a shipped capability of this scripted app, or nil when it isn't one.
    private func scriptedAppDecision(
        capabilityID: String,
        in capabilities: [CapabilityDefinition],
        gate: ScriptedAppCapabilityGate,
        grant: ScriptedAppAccessGrant
    ) -> Bool? {
        guard let capability = capabilities.first(where: { $0.id == capabilityID && $0.shipped }) else {
            return nil
        }
        return appSettings.experimentalFeaturesEnabled && gate.shouldSend(
            capabilityID: capability.capabilityID,
            fullDiskAccessGranted: grant.fullDiskAccessGranted,
            automationDenied: !grant.automationAllowsWrite
        )
    }

    var requiresCalendarAccess: Bool {
        checkedShippedCount(for: .calendarsAndEvents) > 0
    }

    func shippedCapabilityIDs(for kind: ProviderPermissionKind) -> [String] {
        kind.shippedCapabilities.map(\.id)
    }

    func defaultOnCapabilityIDs(for kind: ProviderPermissionKind) -> [String] {
        kind.shippedCapabilities.filter { CapabilityCatalog.defaultCapabilityIDs.contains($0.capabilityID) }.map(\.id)
    }

    func checkedShippedCount(for kind: ProviderPermissionKind) -> Int {
        kind.shippedCapabilities.count { checkedCapabilityIDs.contains($0.id) }
    }

    func enableState(for kind: ProviderPermissionKind) -> ProviderEnableState {
        let defaultOn = defaultOnCapabilityIDs(for: kind)
        return .compute(
            checked: checkedShippedCount(for: kind),
            checkedDefaultOn: defaultOn.count(where: { checkedCapabilityIDs.contains($0) }),
            totalDefaultOn: defaultOn.count
        )
    }

    func setProviderEnabled(_ enabled: Bool, for kind: ProviderPermissionKind) {
        let current = checkedCapabilityIDs.intersection(shippedCapabilityIDs(for: kind))
        guard current.isEmpty == enabled else { return }
        let selection = enabled ? restoredSelection(for: kind) : current
        guard !selection.isEmpty else { return }
        saveSelection(selection, enabled: enabled, for: kind)
    }

    func optionalTools(for kind: ProviderPermissionKind) -> [CapabilityDefinition] {
        let paused = appSettings.pausedCapabilityIDs[kind.id]
        return kind.shippedCapabilities.filter {
            !$0.isReadOnly && (checkedCapabilityIDs.contains($0.id) || paused?.contains($0.id) == true)
        }
    }

    func toolsToAdd(for kind: ProviderPermissionKind) -> [CapabilityDefinition] {
        let selected = checkedCapabilityIDs
        let tools = kind.shippedCapabilities
        guard tools.contains(where: { selected.contains($0.id) }) else { return [] }
        return tools.filter { !selected.contains($0.id) }
    }

    func applyFullAccessPreset(for providers: [ProviderPermissionKind]) {
        var updated = checkedCapabilityIDs
        for kind in providers {
            updated.formUnion(toolsToAdd(for: kind).lazy.map(\.id))
        }
        appSettings.saveCapabilityIDs(updated)
    }

    func applyReadOnlyPreset(for providers: [ProviderPermissionKind]) {
        var paused = appSettings.pausedCapabilityIDs
        var updated = checkedCapabilityIDs
        for kind in providers {
            let safe = kind.shippedCapabilities.filter(\.isReadOnly).map(\.id)
            updated.subtract(kind.shippedCapabilities.lazy.filter { !$0.isReadOnly }.map(\.id))
            if let choices = paused[kind.id] {
                paused[kind.id] = choices.filter(safe.contains)
            } else if checkedShippedCount(for: kind) > 0, checkedCapabilityIDs.isDisjoint(with: safe) {
                // Removing someone's last action must not substitute a different set of read tools later.
                paused[kind.id] = []
            }
        }
        appSettings.pausedCapabilityIDs = paused
        appSettings.saveCapabilityIDs(updated)
    }

    private func restoredSelection(for kind: ProviderPermissionKind) -> Set<String> {
        guard let paused = appSettings.pausedCapabilityIDs[kind.id] else {
            return Set(defaultOnCapabilityIDs(for: kind))
        }
        return Set(paused).intersection(shippedCapabilityIDs(for: kind))
    }

    private func saveSelection(_ selected: Set<String>, enabled: Bool, for kind: ProviderPermissionKind) {
        guard !kind.isExperimental || appSettings.experimentalFeaturesEnabled else { return }
        var updated = checkedCapabilityIDs.subtracting(shippedCapabilityIDs(for: kind))
        if enabled {
            updated.formUnion(selected)
        }
        appSettings.pausedCapabilityIDs[kind.id] = enabled ? nil : selected.sorted()
        appSettings.saveCapabilityIDs(updated)
    }

    func draft(
        for kind: ProviderPermissionKind,
        calendarSharingStore: CalendarSharingStore,
        enabling: Bool = false,
        fullAccessForNewApps: Bool = false
    ) -> ProviderPermissionDraft {
        let shipped = shippedCapabilityIDs(for: kind)
        let active = checkedCapabilityIDs.intersection(shipped)
        let scope = kind.calendarSharingKind.flatMap { calendarSharingStore.sharedIdentifiers(for: $0) }
        let configured = !active.isEmpty || appSettings.pausedCapabilityIDs[kind.id] != nil
        let selection = if fullAccessForNewApps, !configured {
            Set(shipped)
        } else {
            active.isEmpty ? restoredSelection(for: kind) : active
        }
        return ProviderPermissionDraft(
            kind: kind,
            enabled: enabling || !active.isEmpty,
            selectedIDs: selection,
            sharesAll: configured && scope == nil,
            calendarIDs: scope ?? []
        )
    }

    func save(_ draft: ProviderPermissionDraft, calendarSharingStore: CalendarSharingStore) {
        guard draft.canSave else { return }
        if let scope = draft.kind.calendarSharingKind {
            calendarSharingStore.setSharedIdentifiers(draft.sharesAll ? nil : draft.calendarIDs, for: scope)
        }
        saveSelection(draft.selectedIDs, enabled: draft.enabled, for: draft.kind)
    }

    func applyLatest(to settingsStore: SettingsStore, appStore: AppStore) async {
        let grants = OSAccessGrantSnapshot(from: appStore)
        await settingsStore.applySavedCapabilities(
            remindersAuthorized: grants.reminders,
            eventsAuthorized: grants.events,
            contactsAuthorized: grants.contacts,
            locationAuthorized: grants.location,
            fullDiskAccessGranted: grants.fullDiskAccess,
            notesAutomationDenied: !grants.notesAutomationAllowsWrite,
            messagesAutomationDenied: !grants.messagesAutomationAllowsWrite
        )
    }
}

/// Previous OS grant flags for external System Settings reconciliation after refresh.
@MainActor
struct OSAccessGrantSnapshot: Equatable {
    var reminders: Bool
    var events: Bool
    var contacts: Bool
    var location: Bool
    var fullDiskAccess: Bool
    var notesAutomationAllowsWrite: Bool
    var messagesAutomationAllowsWrite: Bool

    init(from appStore: AppStore) {
        reminders = appStore.permissionStatus.grantsReadAccess
        events = appStore.calendarPermissionStatus.grantsReadAccess
        contacts = appStore.contactsPermissionStatus.grantsReadAccess
        location = appStore.locationPermissionStatus.grantsReadAccess
        fullDiskAccess = appStore.fullDiskAccessStatus.grantsAccess
        notesAutomationAllowsWrite = appStore.notesAutomationStatus == .granted
        messagesAutomationAllowsWrite = appStore.messagesAutomationStatus == .granted
    }

    var notesGrant: ScriptedAppAccessGrant {
        ScriptedAppAccessGrant(
            fullDiskAccessGranted: fullDiskAccess,
            automationAllowsWrite: notesAutomationAllowsWrite
        )
    }

    var messagesGrant: ScriptedAppAccessGrant {
        ScriptedAppAccessGrant(
            fullDiskAccessGranted: fullDiskAccess,
            automationAllowsWrite: messagesAutomationAllowsWrite
        )
    }
}
