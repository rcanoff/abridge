import Foundation

enum ProviderPermissionKind: String, CaseIterable, Identifiable {
    case reminders
    case calendarsAndEvents
    case contacts
    case notes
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
        case .mapkit: "MapKit"
        case .corelocation: "Core Location"
        case .vision: "Vision"
        case .mail: "Mail"
        }
    }

    var needsOSAccess: Bool {
        switch self {
        case .mapkit, .vision, .mail: false
        case .reminders, .calendarsAndEvents, .contacts, .notes, .corelocation: true
        }
    }

    /// Calendar collection whose MCP sharing the user can narrow, if any.
    var calendarSharingKind: CalendarSharingKind? {
        switch self {
        case .reminders: .reminderLists
        case .calendarsAndEvents: .eventCalendars
        case .contacts, .notes, .mapkit, .corelocation, .vision, .mail: nil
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

    static func compute(checked: Int, totalShipped: Int) -> ProviderEnableState {
        guard totalShipped > 0 else { return .off }
        if checked <= 0 {
            return .off
        }
        if checked >= totalShipped {
            return .on
        }
        return .mixed
    }
}
