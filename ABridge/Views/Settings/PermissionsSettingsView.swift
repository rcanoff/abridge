import SwiftUI

struct PermissionsSettingsView: View {
    @Bindable var permissionsStore: PermissionsStore
    @Bindable var settingsStore: SettingsStore
    @Bindable var appStore: AppStore
    let calendarSharingStore: CalendarSharingStore
    /// Previous OS grant flags for external System Settings reconciliation after refresh.
    @State private var previousOSGrants: OSAccessGrantSnapshot

    init(
        permissionsStore: PermissionsStore,
        settingsStore: SettingsStore,
        appStore: AppStore,
        calendarSharingStore: CalendarSharingStore
    ) {
        self.permissionsStore = permissionsStore
        self.settingsStore = settingsStore
        self.appStore = appStore
        self.calendarSharingStore = calendarSharingStore
        _previousOSGrants = State(initialValue: OSAccessGrantSnapshot(from: appStore))
    }

    var body: some View {
        Form {
            Section {
                Text(
                    "macOS access gates which tools can go live. Enable a provider for a full shipped default set, "
                        + "or customize tools for fine-grained MCP capabilities."
                )
                .font(.callout)
                .foregroundStyle(.secondary)

                Button("Request all permissions") {
                    Task { await appStore.requestAllPendingAccess() }
                }
                .disabled(!appStore.hasPendingOSAccessRequest || appStore.isRequestingAnyOSAccess)
            }

            ForEach(ProviderPermissionKind.allCases) { kind in
                Section {
                    providerCard(for: kind)
                }
            }
        }
        .formStyle(.grouped)
        .navigationTitle("Permissions")
        .onAppear {
            permissionsStore.reloadFromSettings()
            refreshStatusAndReapplyIfAccessGranted()
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            refreshStatusAndReapplyIfAccessGranted()
        }
        .onChange(of: appStore.permissionStatus.grantsReadAccess) { _, remindersAuthorized in
            guard remindersAuthorized, permissionsStore.requiresAppleRemindersAccess else { return }
            previousOSGrants.reminders = true
            applyAfterMutation()
        }
        .onChange(of: appStore.calendarPermissionStatus.grantsReadAccess) { _, eventsAuthorized in
            guard eventsAuthorized, permissionsStore.requiresCalendarAccess else { return }
            previousOSGrants.events = true
            applyAfterMutation()
        }
        .onChange(of: appStore.contactsPermissionStatus.grantsReadAccess) { _, contactsAuthorized in
            guard contactsAuthorized, permissionsStore.requiresAppleContactsAccess else { return }
            previousOSGrants.contacts = true
            applyAfterMutation()
        }
        .onChange(of: appStore.locationPermissionStatus.grantsReadAccess) { _, locationAuthorized in
            guard locationAuthorized, permissionsStore.requiresAppleLocationAccess else { return }
            previousOSGrants.location = true
            applyAfterMutation()
        }
        .onChange(of: appStore.fullDiskAccessStatus.grantsAccess) { _, _ in
            reapplyIfScriptedAppGrantChanged()
        }
        .onChange(of: appStore.notesAutomationStatus.isDenied) { _, _ in
            reapplyIfScriptedAppGrantChanged()
        }
        .onChange(of: appStore.messagesAutomationStatus.isDenied) { _, _ in
            reapplyIfScriptedAppGrantChanged()
        }
        .safeAreaInset(edge: .bottom) {
            if let lastError = appStore.lastError {
                Text(lastError)
                    .font(.caption)
                    .foregroundStyle(.red)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding()
            }
        }
    }

    private func providerCard(for kind: ProviderPermissionKind) -> ProviderPermissionsCard {
        let os = osWiring(for: kind)
        let hint = unavailableHint(for: kind)
        return ProviderPermissionsCard(
            kind: kind,
            status: hint != nil ? .notInUse : ProviderPermissionStatus.compute(
                checkedShippedCount: permissionsStore.checkedShippedCount(for: kind),
                needsOSAccess: kind.needsOSAccess,
                osGrantsReadAccess: os.grantsReadAccess,
                osIsDeniedOrRestricted: os.isDeniedOrRestricted
            ),
            checkedShippedCount: permissionsStore.checkedShippedCount(for: kind),
            enableState: permissionsStore.enableState(for: kind),
            osAccessTitle: os.title,
            osAccessStatusLabel: os.statusLabel,
            osGrantsReadAccess: os.grantsReadAccess,
            osIsDeniedOrRestricted: os.isDeniedOrRestricted,
            isRequesting: os.isRequesting,
            capabilityGroups: capabilityGroups(for: kind),
            capabilityBinding: binding(for:),
            onEnableChange: { setProviderEnabled($0, for: kind) },
            onEnableAll: { enableAll(for: kind) },
            onDisableAll: { disableAll(for: kind) },
            onRequestAccess: os.onRequest,
            onOpenSystemSettings: os.onOpenSettings,
            requestsAccess: os.requestsAccess,
            accessRowGranted: os.accessRowGranted,
            secondaryOSAccess: secondaryOSAccess(for: kind),
            unavailableHint: hint,
            calendarSharingStore: calendarSharingStore
        )
    }

    private func capabilityGroups(
        for kind: ProviderPermissionKind
    ) -> [(header: String?, items: [CapabilityDefinition])] {
        switch kind {
        case .reminders:
            [(header: nil, items: CapabilityCatalog.remindersCapabilities.filter(\.shipped))]
        case .calendarsAndEvents:
            [
                (header: "Calendars", items: CapabilityCatalog.calendarsCapabilities.filter(\.shipped)),
                (header: "Events", items: CapabilityCatalog.eventsCapabilities.filter(\.shipped)),
            ]
        case .contacts:
            [(header: nil, items: CapabilityCatalog.contactsCapabilities.filter(\.shipped))]
        case .notes:
            [(header: nil, items: CapabilityCatalog.notesCapabilities.filter(\.shipped))]
        case .messages:
            [(header: nil, items: CapabilityCatalog.messagesCapabilities.filter(\.shipped))]
        case .mapkit:
            [(header: nil, items: CapabilityCatalog.mapkitCapabilities.filter(\.shipped))]
        case .corelocation:
            [(header: nil, items: CapabilityCatalog.corelocationCapabilities.filter(\.shipped))]
        case .vision:
            [(header: nil, items: CapabilityCatalog.visionCapabilities.filter(\.shipped))]
        case .mail:
            [(header: nil, items: CapabilityCatalog.mailCapabilities.filter(\.shipped))]
        }
    }

    private func osWiring(for kind: ProviderPermissionKind) -> ProviderOSWiring {
        switch kind {
        case .reminders: remindersOSWiring
        case .calendarsAndEvents: calendarsOSWiring
        case .contacts: contactsOSWiring
        case .notes: notesFullDiskAccessOSWiring
        case .messages: messagesFullDiskAccessOSWiring
        case .mapkit: mapkitOSWiring
        case .corelocation: corelocationOSWiring
        case .vision: visionOSWiring
        case .mail: mailOSWiring
        }
    }

    func osAccessLabel(granted: Bool, displayName: String) -> String {
        granted ? "Granted" : displayName
    }

    private func isDeniedOrRestricted(_ status: RemindersPermissionStatus) -> Bool {
        status == .denied || status == .restricted
    }

    private func isDeniedOrRestricted(_ status: EventsPermissionStatus) -> Bool {
        status == .denied || status == .restricted
    }

    private func isDeniedOrRestricted(_ status: ContactsPermissionStatus) -> Bool {
        status == .denied || status == .restricted
    }

    private func isDeniedOrRestricted(_ status: LocationPermissionStatus) -> Bool {
        status == .denied || status == .restricted
    }

    private func setProviderEnabled(_ enabled: Bool, for kind: ProviderPermissionKind) {
        permissionsStore.setProviderEnabled(enabled, for: kind)
        applyAfterMutation()
    }

    private func enableAll(for kind: ProviderPermissionKind) {
        permissionsStore.enableAllShipped(for: kind)
        applyAfterMutation()
    }

    private func disableAll(for kind: ProviderPermissionKind) {
        permissionsStore.disableAllShipped(for: kind)
        applyAfterMutation()
    }

    private func binding(for capabilityID: String) -> Binding<Bool> {
        Binding(
            get: { permissionsStore.checkedCapabilityIDs.contains(capabilityID) },
            set: { newValue in
                permissionsStore.setChecked(newValue, for: capabilityID)
                applyAfterMutation()
            }
        )
    }

    private func applyAfterMutation() {
        Task {
            await settingsStore.applySavedCapabilities(
                remindersAuthorized: appStore.permissionStatus.grantsReadAccess,
                eventsAuthorized: appStore.calendarPermissionStatus.grantsReadAccess,
                contactsAuthorized: appStore.contactsPermissionStatus.grantsReadAccess,
                locationAuthorized: appStore.locationPermissionStatus.grantsReadAccess,
                fullDiskAccessGranted: appStore.fullDiskAccessStatus.grantsAccess,
                notesAutomationDenied: appStore.notesAutomationStatus.isDenied,
                messagesAutomationDenied: appStore.messagesAutomationStatus.isDenied
            )
        }
    }

    /// Re-send saved caps when Full Disk Access or a scripted app's Automation changes in either direction.
    private func reapplyIfScriptedAppGrantChanged() {
        let current = OSAccessGrantSnapshot(from: appStore)
        let grantChanged = scriptedAppGrantChanged(from: previousOSGrants, to: current)
        previousOSGrants.fullDiskAccess = current.fullDiskAccess
        previousOSGrants.notesAutomationAllowsWrite = current.notesAutomationAllowsWrite
        previousOSGrants.messagesAutomationAllowsWrite = current.messagesAutomationAllowsWrite
        guard grantChanged else { return }
        applyAfterMutation()
    }

    private func scriptedAppGrantChanged(
        from previous: OSAccessGrantSnapshot,
        to current: OSAccessGrantSnapshot
    ) -> Bool {
        let notesChanged = ScriptedAppAccessGrantReconciliation.shouldReapply(
            previous: previous.notesGrant,
            current: current.notesGrant,
            requiresAccess: permissionsStore.requiresAppleNotesAccess,
            requiresWriteAccess: permissionsStore.requiresAppleNotesWriteAccess
        )
        let messagesChanged = ScriptedAppAccessGrantReconciliation.shouldReapply(
            previous: previous.messagesGrant,
            current: current.messagesGrant,
            requiresAccess: permissionsStore.requiresAppleMessagesAccess,
            requiresWriteAccess: permissionsStore.requiresAppleMessagesWriteAccess
        )
        return notesChanged || messagesChanged
    }

    /// Refresh TCC status, then apply saved MCP caps when any required OS access newly became granted
    /// (e.g. user returned from System Settings), and whenever the effective Notes or Messages grant
    /// changes in either direction. Covers cases where SwiftUI `.onChange` may not fire.
    private func refreshStatusAndReapplyIfAccessGranted() {
        appStore.refreshStatus()
        let current = OSAccessGrantSnapshot(from: appStore)
        let becameAuthorized =
            (!previousOSGrants.reminders && current.reminders && permissionsStore.requiresAppleRemindersAccess)
                || (!previousOSGrants.events && current.events && permissionsStore.requiresCalendarAccess)
                || (!previousOSGrants.contacts && current.contacts && permissionsStore.requiresAppleContactsAccess)
                || (!previousOSGrants.location && current.location && permissionsStore.requiresAppleLocationAccess)
        let grantChanged = scriptedAppGrantChanged(from: previousOSGrants, to: current)
        previousOSGrants = current
        guard becameAuthorized || grantChanged else { return }
        applyAfterMutation()
    }
}

struct ProviderOSWiring {
    let title: String?
    let statusLabel: String
    let grantsReadAccess: Bool
    let isDeniedOrRestricted: Bool
    let isRequesting: Bool
    let onRequest: () -> Void
    let onOpenSettings: () -> Void
    var requestsAccess: Bool = true
    var accessRowGranted: Bool?
}

private extension PermissionsSettingsView {
    var remindersOSWiring: ProviderOSWiring {
        let granted = appStore.permissionStatus.grantsReadAccess
        return ProviderOSWiring(
            title: "Reminders Full Access",
            statusLabel: osAccessLabel(granted: granted, displayName: appStore.permissionStatus.displayName),
            grantsReadAccess: granted,
            isDeniedOrRestricted: isDeniedOrRestricted(appStore.permissionStatus),
            isRequesting: appStore.isRequestingPermission,
            onRequest: { Task { await appStore.requestAccess() } },
            onOpenSettings: { appStore.openRemindersPrivacySettings() }
        )
    }

    var calendarsOSWiring: ProviderOSWiring {
        let granted = appStore.calendarPermissionStatus.grantsReadAccess
        return ProviderOSWiring(
            title: "Calendars Full Access",
            statusLabel: osAccessLabel(granted: granted, displayName: appStore.calendarPermissionStatus.displayName),
            grantsReadAccess: granted,
            isDeniedOrRestricted: isDeniedOrRestricted(appStore.calendarPermissionStatus),
            isRequesting: appStore.isRequestingCalendarPermission,
            onRequest: { Task { await appStore.requestCalendarAccess() } },
            onOpenSettings: { appStore.openCalendarPrivacySettings() }
        )
    }

    var contactsOSWiring: ProviderOSWiring {
        let granted = appStore.contactsPermissionStatus.grantsReadAccess
        return ProviderOSWiring(
            title: "Contacts Access",
            statusLabel: osAccessLabel(granted: granted, displayName: appStore.contactsPermissionStatus.displayName),
            grantsReadAccess: granted,
            isDeniedOrRestricted: isDeniedOrRestricted(appStore.contactsPermissionStatus),
            isRequesting: appStore.isRequestingContactsPermission,
            onRequest: { Task { await appStore.requestContactsAccess() } },
            onOpenSettings: { appStore.openContactsPrivacySettings() }
        )
    }

    var mapkitOSWiring: ProviderOSWiring {
        ProviderOSWiring(
            title: nil,
            statusLabel: "Looks up places, routes, and Maps — no macOS privacy permission required.",
            grantsReadAccess: true,
            isDeniedOrRestricted: false,
            isRequesting: false,
            onRequest: {},
            onOpenSettings: {}
        )
    }

    var corelocationOSWiring: ProviderOSWiring {
        let granted = appStore.locationPermissionStatus.grantsReadAccess
        return ProviderOSWiring(
            title: "Location Access",
            statusLabel: osAccessLabel(granted: granted, displayName: appStore.locationPermissionStatus.displayName),
            grantsReadAccess: granted,
            isDeniedOrRestricted: isDeniedOrRestricted(appStore.locationPermissionStatus),
            isRequesting: appStore.isRequestingLocationPermission,
            onRequest: { Task { await appStore.requestLocationAccess() } },
            onOpenSettings: { appStore.openLocationPrivacySettings() }
        )
    }

    var visionOSWiring: ProviderOSWiring {
        ProviderOSWiring(
            title: nil,
            statusLabel: "Analyzes image data from MCP clients — no macOS privacy permission required.",
            grantsReadAccess: true,
            isDeniedOrRestricted: false,
            isRequesting: false,
            onRequest: {},
            onOpenSettings: {}
        )
    }
}
