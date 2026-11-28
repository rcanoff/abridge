import Foundation

enum ProviderPermissionKind: String, CaseIterable, Identifiable {
    case reminders
    case calendarsAndEvents
    case contacts
    case notes
    case messages
    case mapkit
    case corelocation
    case vision
    case mail

    var id: String {
        rawValue
    }

    var title: String {
        switch self {
        case .reminders: "Reminders"
        case .calendarsAndEvents: "Calendars & Events"
        case .contacts: "Contacts"
        case .notes: "Notes"
        case .messages: "Messages"
        case .mapkit: "MapKit"
        case .corelocation: "Core Location"
        case .vision: "Vision"
        case .mail: "Mail"
        }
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
        case .notes: "Reading needs Full Disk Access. Writing asks to control Notes."
        case .messages: "Reading needs Full Disk Access. Sending asks to control Messages."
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

enum ProviderPermissionStatus: Equatable {
    case notInUse
    case needsAccess
    case blocked
    case ready

    static func compute(
        checkedShippedCount: Int,
        needsOSAccess: Bool,
        osGrantsReadAccess: Bool,
        osIsDeniedOrRestricted: Bool
    ) -> ProviderPermissionStatus {
        guard checkedShippedCount > 0 else { return .notInUse }
        guard needsOSAccess else { return .ready }
        if osGrantsReadAccess {
            return .ready
        }
        if osIsDeniedOrRestricted {
            return .blocked
        }
        return .needsAccess
    }

    var label: String {
        switch self {
        case .notInUse: "Not in use"
        case .needsAccess: "Needs access"
        case .blocked: "Blocked"
        case .ready: "Ready"
        }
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
