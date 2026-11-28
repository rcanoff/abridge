import SwiftUI

/// Notes and Messages: reading opens the app's store (Full Disk Access), writing scripts the app
/// (Automation for that app).
extension PermissionsSettingsView {
    func secondaryOSAccess(for kind: ProviderPermissionKind) -> ProviderSecondaryOSAccess? {
        switch kind {
        case .notes:
            automationAccess(
                status: appStore.notesAutomationStatus,
                isRequesting: appStore.isRequestingNotesAutomation,
                onRequest: { Task { await appStore.requestNotesAutomationAccess() } }
            )
        case .messages:
            automationAccess(
                status: appStore.messagesAutomationStatus,
                isRequesting: appStore.isRequestingMessagesAutomation,
                onRequest: { Task { await appStore.requestMessagesAutomationAccess() } }
            )
        case .reminders, .calendarsAndEvents, .contacts, .mapkit, .corelocation, .vision, .mail:
            nil
        }
    }

    var notesFullDiskAccessOSWiring: ProviderOSWiring {
        fullDiskAccessOSWiring(
            capabilities: CapabilityCatalog.notesCapabilities,
            gate: .notes,
            automationStatus: appStore.notesAutomationStatus
        )
    }

    var messagesFullDiskAccessOSWiring: ProviderOSWiring {
        fullDiskAccessOSWiring(
            capabilities: CapabilityCatalog.messagesCapabilities,
            gate: .messages,
            automationStatus: appStore.messagesAutomationStatus
        )
    }

    private func automationAccess(
        status: AutomationStatus,
        isRequesting: Bool,
        onRequest: @escaping () -> Void
    ) -> ProviderSecondaryOSAccess {
        ProviderSecondaryOSAccess(
            title: "Automation",
            statusLabel: osAccessLabel(granted: status == .granted, displayName: status.displayName),
            granted: status == .granted,
            isDeniedOrRestricted: status.isDenied,
            isRequesting: isRequesting,
            onRequest: onRequest,
            onOpenSystemSettings: { appStore.openAutomationPrivacySettings() }
        )
    }

    private func fullDiskAccessOSWiring(
        capabilities: [CapabilityDefinition],
        gate: ScriptedAppCapabilityGate,
        automationStatus: AutomationStatus
    ) -> ProviderOSWiring {
        let status = appStore.fullDiskAccessStatus
        let checkedCapabilityIDs = capabilities
            .filter { $0.shipped && permissionsStore.checkedCapabilityIDs.contains($0.id) }
            .map(\.capabilityID)
        let access = gate.access(
            for: checkedCapabilityIDs,
            fullDiskAccessGranted: status.grantsAccess,
            automationDenied: automationStatus.isDenied
        )
        return ProviderOSWiring(
            title: "Full Disk Access",
            statusLabel: osAccessLabel(granted: status.grantsAccess, displayName: status.displayName),
            grantsReadAccess: access.sendsAll,
            isDeniedOrRestricted: access.blocksWrites,
            isRequesting: false,
            onRequest: {},
            onOpenSettings: { appStore.openFullDiskAccessSettings() },
            requestsAccess: false,
            accessRowGranted: status.grantsAccess
        )
    }
}
