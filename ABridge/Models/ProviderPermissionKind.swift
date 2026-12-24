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

    /// Calendar collection whose MCP sharing the user can narrow, if any.
    var calendarSharingKind: CalendarSharingKind? {
        switch self {
        case .reminders: .reminderLists
        case .calendarsAndEvents: .eventCalendars
        case .contacts, .notes, .messages, .mapkit, .corelocation, .vision, .mail: nil
        }
    }

    /// Apps whose chats, folders or cards each agent selects for itself.
    var hasAgentSelection: Bool {
        switch self {
        case .messages, .notes, .contacts: true
        case .reminders, .calendarsAndEvents, .mail, .mapkit, .corelocation, .vision: false
        }
    }
}
