import Foundation
import Observation

@Observable
@MainActor
final class PermissionsStore {
    private(set) var checkedCapabilityIDs: Set<String>

    private let appSettings: AppSettings

    init(appSettings: AppSettings) {
        self.appSettings = appSettings
        checkedCapabilityIDs = appSettings.savedCapabilityIDs
    }

    var savedCapabilityIDs: Set<String> {
        appSettings.savedCapabilityIDs
    }

    var requiresAppleRemindersAccess: Bool {
        checkedCapabilityIDs.contains { id in
            CapabilityCatalog.remindersCapabilities.contains { $0.id == id && $0.shipped }
        }
    }

    var requiresAppleContactsAccess: Bool {
        checkedCapabilityIDs.contains { id in
            CapabilityCatalog.contactsCapabilities.contains { $0.id == id && $0.shipped }
        }
    }

    var requiresAppleLocationAccess: Bool {
        checkedCapabilityIDs.contains { id in
            CapabilityCatalog.corelocationCapabilities.contains { $0.id == id && $0.shipped }
        }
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
        checkedCapabilityIDs.contains { id in
            capabilities.contains { $0.id == id && $0.shipped }
        }
    }

    private func requiresWriteAccess(
        to capabilities: [CapabilityDefinition],
        gate: ScriptedAppCapabilityGate
    ) -> Bool {
        checkedCapabilityIDs.contains { id in
            capabilities.contains { capability in
                capability.id == id && capability.shipped && gate.isWrite(capability.capabilityID)
            }
        }
    }

    func setChecked(_ checked: Bool, for capabilityID: String) {
        if checked {
            checkedCapabilityIDs.insert(capabilityID)
        } else {
            checkedCapabilityIDs.remove(capabilityID)
        }
        persistCapabilities()
    }

    func persistCapabilities() {
        appSettings.saveCapabilityIDs(checkedCapabilityIDs)
    }

    func reloadFromSettings() {
        checkedCapabilityIDs = appSettings.savedCapabilityIDs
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
        return gate.shouldSend(
            capabilityID: capability.capabilityID,
            fullDiskAccessGranted: grant.fullDiskAccessGranted,
            automationDenied: !grant.automationAllowsWrite
        )
    }

    var requiresCalendarAccess: Bool {
        checkedCapabilityIDs.contains { id in
            CapabilityCatalog.calendarsCapabilities.contains { $0.id == id && $0.shipped }
                || CapabilityCatalog.eventsCapabilities.contains { $0.id == id && $0.shipped }
        }
    }

    func shippedCapabilityIDs(for kind: ProviderPermissionKind) -> [String] {
        shippedCapabilities(for: kind).map(\.id)
    }

    /// What turning the provider on checks: every shipped capability except the opt-in ones.
    func defaultOnCapabilityIDs(for kind: ProviderPermissionKind) -> [String] {
        shippedCapabilities(for: kind).filter { !$0.isOptIn }.map(\.id)
    }

    private func shippedCapabilities(for kind: ProviderPermissionKind) -> [CapabilityDefinition] {
        let capabilities = switch kind {
        case .reminders: CapabilityCatalog.remindersCapabilities
        case .calendarsAndEvents: CapabilityCatalog.calendarsCapabilities + CapabilityCatalog.eventsCapabilities
        case .contacts: CapabilityCatalog.contactsCapabilities
        case .notes: CapabilityCatalog.notesCapabilities
        case .messages: CapabilityCatalog.messagesCapabilities
        case .mapkit: CapabilityCatalog.mapkitCapabilities
        case .corelocation: CapabilityCatalog.corelocationCapabilities
        case .vision: CapabilityCatalog.visionCapabilities
        case .mail: CapabilityCatalog.mailCapabilities
        }
        return capabilities.filter(\.shipped)
    }

    func checkedShippedCount(for kind: ProviderPermissionKind) -> Int {
        shippedCapabilityIDs(for: kind).count(where: { checkedCapabilityIDs.contains($0) })
    }

    func enableState(for kind: ProviderPermissionKind) -> ProviderEnableState {
        let defaultOn = defaultOnCapabilityIDs(for: kind)
        return .compute(
            checked: checkedShippedCount(for: kind),
            checkedDefaultOn: defaultOn.count(where: { checkedCapabilityIDs.contains($0) }),
            totalDefaultOn: defaultOn.count
        )
    }

    func enableAllShipped(for kind: ProviderPermissionKind) {
        for id in shippedCapabilityIDs(for: kind) {
            checkedCapabilityIDs.insert(id)
        }
        persistCapabilities()
    }

    func disableAllShipped(for kind: ProviderPermissionKind) {
        for id in shippedCapabilityIDs(for: kind) {
            checkedCapabilityIDs.remove(id)
        }
        persistCapabilities()
    }

    /// Turning a provider on checks its default-on capabilities and leaves opt-in ones as they are;
    /// turning it off clears every shipped capability.
    func setProviderEnabled(_ enabled: Bool, for kind: ProviderPermissionKind) {
        if enabled {
            for id in defaultOnCapabilityIDs(for: kind) {
                checkedCapabilityIDs.insert(id)
            }
            persistCapabilities()
        } else {
            disableAllShipped(for: kind)
        }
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
        notesAutomationAllowsWrite = !appStore.notesAutomationStatus.isDenied
        messagesAutomationAllowsWrite = !appStore.messagesAutomationStatus.isDenied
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
