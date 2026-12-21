import Foundation

enum ProviderPermissionKind: String, CaseIterable, Identifiable {
    case messages
    case calendarsAndEvents
    case reminders
    case mail
    case contacts
    case notes
    case mapkit
    case corelocation
    case vision

    static let experimentalApps: [Self] = [.messages, .notes]
    static let standardApps = allCases.filter { !$0.isExperimental }

    var isExperimental: Bool {
        Self.experimentalApps.contains(self)
    }

    var id: String {
        rawValue
    }

    var title: String {
        switch self {
        case .reminders: "Reminders"
        case .calendarsAndEvents: "Calendars"
        case .contacts: "Contacts"
        case .notes: "Notes"
        case .messages: "Messages"
        case .mapkit: "Maps"
        case .corelocation: "Location"
        case .vision: "Vision"
        case .mail: "Mail"
        }
    }

    var systemImage: String {
        switch self {
        case .reminders: "checklist"
        case .calendarsAndEvents: "calendar"
        case .contacts: "person.crop.circle"
        case .notes: "note.text"
        case .messages: "message.fill"
        case .mapkit: "map.fill"
        case .corelocation: "location.fill"
        case .vision: "eye.fill"
        case .mail: "envelope.fill"
        }
    }

    var shippedCapabilities: [CapabilityDefinition] {
        CapabilityCatalog.shippedByProvider[self] ?? []
    }

    var needsOSAccess: Bool {
        switch self {
        case .mapkit, .vision, .mail: false
        case .reminders, .calendarsAndEvents, .contacts, .notes, .messages, .corelocation: true
        }
    }

    /// Which macOS grant each kind of tool needs, for providers that need more than one.
    var accessSummary: String? {
        switch self {
        case .notes: "Reading needs Full Disk Access. Making changes also needs Automation for Notes."
        case .messages: "Reading needs Full Disk Access. Sending also needs Automation for Messages."
        case .reminders, .calendarsAndEvents, .contacts, .mapkit, .corelocation, .vision, .mail: nil
        }
    }

    /// Calendar collection whose MCP sharing the user can narrow, if any.
    var calendarSharingKind: CalendarSharingKind? {
        switch self {
        case .reminders: .reminderLists
        case .calendarsAndEvents: .eventCalendars
        case .contacts, .notes, .messages, .mapkit, .corelocation, .vision, .mail: nil
        }
    }
}

struct ProviderPermissionDraft: Identifiable {
    let kind: ProviderPermissionKind
    var enabled: Bool
    var selectedIDs: Set<String>
    var sharesAll: Bool
    var calendarIDs: Set<String>

    var id: String {
        kind.id
    }

    var canSave: Bool {
        !enabled || (!selectedIDs.isEmpty && (kind.calendarSharingKind == nil || sharesAll || !calendarIDs.isEmpty))
    }

    mutating func allowFullAccess() {
        selectedIDs = Set(kind.shippedCapabilities.lazy.map(\.id))
    }

    mutating func allowActions() {
        selectedIDs.formUnion(kind.shippedCapabilities.lazy.filter { !$0.isReadOnly }.map(\.id))
    }

    mutating func restrictToReadOnly() {
        selectedIDs.formIntersection(kind.shippedCapabilities.filter(\.isReadOnly).map(\.id))
        if selectedIDs.isEmpty { enabled = false }
    }
}

struct ProviderPermissionSummary {
    let selectedCount: Int
    let availableCount: Int
    let detail: String
    let issue: String?
    let scope: String?

    var isEnabled: Bool {
        selectedCount > 0
    }
}

extension PermissionsStore {
    func summary(
        for kind: ProviderPermissionKind,
        appStore: AppStore,
        calendarSharingStore: CalendarSharingStore
    ) -> ProviderPermissionSummary {
        let selected = kind.shippedCapabilities.filter { checkedCapabilityIDs.contains($0.id) }
        guard !selected.isEmpty else {
            let saved = appSettings.pausedCapabilityIDs[kind.id] != nil
            return ProviderPermissionSummary(
                selectedCount: 0, availableCount: 0, detail: saved ? "Off · Choices saved" : "Off",
                issue: nil, scope: nil
            )
        }
        let access = ProviderToolAccess(kind: kind, appStore: appStore, permissions: self)
        var missing: String?
        let available = selected.filter { tool in
            guard let reason = access.requirement(for: tool) else { return true }
            if missing == nil { missing = reason }
            return false
        }
        let scope: String?
        if let sharing = kind.calendarSharingKind, !available.isEmpty {
            scope = calendarSharingStore.scopeSummary(for: sharing)
        } else if kind == .mail, !access.accounts.isEmpty {
            let count = access.accounts.count
            scope = count == 1 ? "1 account" : "\(count) accounts"
        } else {
            scope = nil
        }
        return ProviderPermissionSummary(
            selectedCount: selected.count,
            availableCount: available.count,
            detail: detail(for: kind, available: available, partial: missing != nil),
            issue: missing,
            scope: scope
        )
    }

    private func detail(for kind: ProviderPermissionKind, available: [CapabilityDefinition], partial: Bool) -> String {
        guard !available.isEmpty else { return "No tools available" }
        if kind == .vision { return "Read-only · " + available.map(\.label).formatted() }
        if partial, kind == .messages || kind == .notes {
            return available.contains { $0.capabilityID.hasSuffix(".read") } ? "Reading works" : "Search works"
        }
        guard available.contains(where: { !$0.isReadOnly }) else { return "Read-only" }
        if available.count == kind.shippedCapabilities.count {
            switch kind {
            case .messages: return "Read, search and send"
            case .mapkit: return "Read and open navigation"
            case .reminders, .calendarsAndEvents, .contacts, .notes: return "Full access"
            case .mail, .corelocation, .vision: break
            }
        }
        return available.map { $0.toolTitle(in: kind) }.formatted()
    }
}

/// Validate saved Mail identities once per presentation, not once for every selected tool.
@MainActor
struct ProviderToolAccess {
    private let kind: ProviderPermissionKind
    private let appStore: AppStore
    let accounts: [MailAccount]
    let accountIssue: String?

    init(kind: ProviderPermissionKind, appStore: AppStore, permissions: PermissionsStore) {
        self.kind = kind
        self.appStore = appStore
        let saved = kind == .mail ? permissions.appSettings.mailAccounts : []
        if saved.isEmpty {
            accounts = []
            accountIssue = kind == .mail ? "Add an account in Mail" : nil
        } else {
            accounts = MailAccountValidation.usableAccounts(saved, unavailableIDs: permissions.unavailableMailIDs)
            accountIssue = accounts.isEmpty ? "Repair an account in Mail" : nil
        }
    }

    func requirement(for tool: CapabilityDefinition) -> String? {
        switch kind {
        case .reminders:
            return appStore.permissionStatus.grantsReadAccess ? nil : "Needs Reminders access"
        case .calendarsAndEvents:
            return appStore.calendarPermissionStatus.grantsReadAccess ? nil : "Needs Calendar access"
        case .contacts:
            return appStore.contactsPermissionStatus.grantsReadAccess ? nil : "Needs Contacts access"
        case .corelocation:
            return appStore.locationPermissionStatus.grantsReadAccess ? nil : "Needs Location Services"
        case .notes, .messages:
            guard appStore.fullDiskAccessStatus.grantsAccess else { return "Needs Full Disk Access" }
            let automation = kind == .notes ? appStore.notesAutomationStatus : appStore.messagesAutomationStatus
            let gate: ScriptedAppCapabilityGate = kind == .notes ? .notes : .messages
            let access = gate.shouldSend(
                capabilityID: tool.capabilityID,
                fullDiskAccessGranted: true,
                automationDenied: automation != .granted
            )
            if access { return nil }
            return kind == .notes ? "Changes need Automation" : "Sending needs Automation"
        case .mail:
            return mailRequirement(for: tool)
        case .vision, .mapkit:
            return nil
        }
    }

    private func mailRequirement(for tool: CapabilityDefinition) -> String? {
        if let accountIssue { return accountIssue }
        if tool.isReadOnly { return nil }
        if tool.capabilityID == "mail.send" {
            return accounts.contains(where: \.allowSend) ? nil : "Allow sending on a Mail account"
        }
        return accounts.contains(where: \.allowWrite) ? nil : "Allow changes on a Mail account"
    }
}

extension CapabilityDefinition {
    func toolTitle(in kind: ProviderPermissionKind) -> String {
        guard kind == .calendarsAndEvents else { return label }
        return capabilityID.hasPrefix("eventkit.calendars.") ? "Calendars: \(label)" : "Events: \(label)"
    }
}

enum ProviderEnableState: Equatable {
    case off
    case on
    case mixed

    /// `checked` counts every checked shipped capability. The switch reads `on` once every capability
    /// it turns on is checked, so an unchecked opt-in capability is not a custom selection.
    static func compute(checked: Int, checkedDefaultOn: Int, totalDefaultOn: Int) -> ProviderEnableState {
        guard checked > 0 else { return .off }
        return checkedDefaultOn >= totalDefaultOn ? .on : .mixed
    }
}
