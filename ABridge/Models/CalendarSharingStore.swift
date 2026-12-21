@preconcurrency import EventKit
import Foundation
import Observation

/// Which EventKit calendars MCP tools may access. A kind without a saved selection shares every
/// calendar (the default); a saved selection limits access to those calendar identifiers.
@Observable
@MainActor
final class CalendarSharingStore {
    private(set) var sharedIdentifiersByKind: [CalendarSharingKind: Set<String>]

    @ObservationIgnored private let defaults: UserDefaults
    @ObservationIgnored private let loadCalendars: @MainActor (CalendarSharingKind) -> [EKCalendar]

    init(
        defaults: UserDefaults = .standard,
        loadCalendars: @escaping @MainActor (CalendarSharingKind) -> [EKCalendar]
    ) {
        self.defaults = defaults
        self.loadCalendars = loadCalendars
        var stored: [CalendarSharingKind: Set<String>] = [:]
        for kind in CalendarSharingKind.allCases {
            if let identifiers = defaults.stringArray(forKey: Self.defaultsKey(for: kind)) {
                stored[kind] = Set(identifiers)
            }
        }
        sharedIdentifiersByKind = stored
    }

    /// `nil` when every calendar of `kind` is shared.
    func sharedIdentifiers(for kind: CalendarSharingKind) -> Set<String>? {
        sharedIdentifiersByKind[kind]
    }

    /// Pass `nil` to share every calendar of `kind`.
    func setSharedIdentifiers(_ identifiers: Set<String>?, for kind: CalendarSharingKind) {
        sharedIdentifiersByKind[kind] = identifiers
        let key = Self.defaultsKey(for: kind)
        if let identifiers {
            defaults.set(identifiers.sorted(), forKey: key)
        } else {
            defaults.removeObject(forKey: key)
        }
    }

    func scopeSummary(for kind: CalendarSharingKind) -> String {
        guard let identifiers = sharedIdentifiers(for: kind) else {
            return "All \(kind.pluralNoun), including new ones"
        }
        let calendars = availableCalendars(for: kind)
        let count = calendars.count { identifiers.contains($0.calendarIdentifier) }
        return "\(count) of \(calendars.count) \(kind.pluralNoun) shared"
    }

    /// Every calendar of `kind` on this Mac, shared or not.
    func availableCalendars(for kind: CalendarSharingKind) -> [EKCalendar] {
        loadCalendars(kind)
    }

    private static func defaultsKey(for kind: CalendarSharingKind) -> String {
        "sharedCalendarIdentifiers.\(kind.rawValue)"
    }
}
