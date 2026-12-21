import SwiftUI

struct ProviderAccessSection: View {
    let kind: ProviderPermissionKind
    let selectedIDs: Set<String>
    let appStore: AppStore
    let applyLatest: () -> Void

    var body: some View {
        Section {
            switch kind {
            case .reminders:
                accessRow(
                    "Reminders", granted: appStore.permissionStatus.grantsReadAccess,
                    status: appStore.permissionStatus.displayName,
                    request: AppStore.isStillRequestable(appStore.permissionStatus) ? appStore.requestAccess : nil,
                    settings: appStore.openRemindersPrivacySettings
                )
            case .calendarsAndEvents:
                accessRow(
                    "Calendars", granted: appStore.calendarPermissionStatus.grantsReadAccess,
                    status: appStore.calendarPermissionStatus.displayName,
                    request: AppStore.isStillRequestable(appStore.calendarPermissionStatus)
                        ? appStore.requestCalendarAccess : nil,
                    settings: appStore.openCalendarPrivacySettings
                )
            case .contacts:
                accessRow(
                    "Contacts", granted: appStore.contactsPermissionStatus.grantsReadAccess,
                    status: appStore.contactsPermissionStatus.displayName,
                    request: AppStore.isStillRequestable(appStore.contactsPermissionStatus)
                        ? appStore.requestContactsAccess : nil,
                    settings: appStore.openContactsPrivacySettings
                )
            case .corelocation:
                accessRow(
                    "Location Services", granted: appStore.locationPermissionStatus.grantsReadAccess,
                    status: appStore.locationPermissionStatus.displayName,
                    request: AppStore.isStillRequestable(appStore.locationPermissionStatus)
                        ? appStore.requestLocationAccess : nil,
                    settings: appStore.openLocationPrivacySettings
                )
            case .notes, .messages:
                scriptedAccess
            case .mapkit, .mail, .vision:
                EmptyView()
            }
        } header: {
            Text("macOS access")
        } footer: {
            if let summary = kind.accessSummary {
                Text(summary)
            }
        }
    }

    @ViewBuilder private var scriptedAccess: some View {
        let disk = appStore.fullDiskAccessStatus
        accessRow("Full Disk Access", granted: disk.grantsAccess, status: disk.displayName,
                  settings: appStore.openFullDiskAccessSettings)
        let gate: ScriptedAppCapabilityGate = kind == .notes ? .notes : .messages
        let selected = kind.shippedCapabilities.filter { selectedIDs.contains($0.id) }.map(\.capabilityID)
        if selected.contains(where: gate.isWrite) {
            let automation = kind == .notes ? appStore.notesAutomationStatus : appStore.messagesAutomationStatus
            let request = kind == .notes ? appStore.requestNotesAutomationAccess : appStore
                .requestMessagesAutomationAccess
            accessRow(
                "Automation for \(kind.title)", granted: automation == .granted,
                status: automation.displayName, request: AppStore.isStillRequestable(automation) ? request : nil,
                settings: appStore.openAutomationPrivacySettings
            )
            let access = gate.access(
                for: selected, fullDiskAccessGranted: disk.grantsAccess, automationDenied: automation != .granted
            )
            if access.blocksWrites, !gate.readCapabilityIDs.isDisjoint(with: selected) {
                Text(kind == .notes ? "Reading still works. Allow Automation to make changes."
                    : "Reading still works. Allow Automation to send.")
                    .foregroundStyle(.secondary)
            }
        }
    }

    private func accessRow(
        _ title: String,
        granted: Bool,
        status: String,
        request: (@MainActor () async -> Void)? = nil,
        settings: @escaping @MainActor () -> Void
    ) -> some View {
        LabeledContent {
            if granted {
                Label(status, systemImage: "checkmark.circle.fill").foregroundStyle(.green)
            } else if let request {
                Button("Allow \(title)…") {
                    Task {
                        let previous = OSAccessGrantSnapshot(from: appStore)
                        await request()
                        if previous != OSAccessGrantSnapshot(from: appStore) { applyLatest() }
                    }
                }
                .disabled(appStore.isRequestingAnyOSAccess)
            } else {
                Button("Open System Settings", action: settings)
                    .accessibilityLabel("Open \(title) in System Settings")
            }
        } label: {
            Text(title)
            if !granted { Text(status) }
        }
    }
}
