@preconcurrency import EventKit
import Foundation

extension EventKitStoreing {
    func calendars(for kind: CalendarSharingKind) -> [EKCalendar] {
        switch kind {
        case .reminderLists: reminderCalendars()
        case .eventCalendars: eventCalendars()
        }
    }
}

/// Keeps list queries, item lookups and mutation destinations inside the same calendar selection.
@MainActor
final class SharedCalendarsEventKitStore: EventKitStoreing {
    private let base: any EventKitStoreing
    private let sharedIdentifiers: @MainActor (CalendarSharingKind) -> Set<String>?
    /// EventKit can treat an empty calendar array as all calendars. Never submit that query.
    private static let noCalendars = NSPredicate(value: false)

    /// Each request keeps an immutable snapshot, independent of concurrent bots and Settings edits.
    init(base: any EventKitStoreing, sharing: [CalendarSharingKind: Set<String>]) {
        self.base = base
        sharedIdentifiers = { sharing[$0] }
    }

    init(base: any EventKitStoreing, sharing: CalendarSharingStore) {
        self.base = base
        sharedIdentifiers = sharing.sharedIdentifiers(for:)
    }

    private func isShared(_ calendar: EKCalendar?, for kind: CalendarSharingKind) -> Bool {
        guard let identifiers = sharedIdentifiers(kind) else { return true }
        guard let calendar else { return false }
        return identifiers.contains(calendar.calendarIdentifier)
    }

    func reminderAuthorizationStatus() -> EKAuthorizationStatus {
        base.reminderAuthorizationStatus()
    }

    func eventAuthorizationStatus() -> EKAuthorizationStatus {
        base.eventAuthorizationStatus()
    }

    func reminderCalendars() -> [EKCalendar] {
        base.reminderCalendars().filter { isShared($0, for: .reminderLists) }
    }

    func eventCalendars() -> [EKCalendar] {
        base.eventCalendars().filter { isShared($0, for: .eventCalendars) }
    }

    func predicateForReminders(in calendars: [EKCalendar]) -> NSPredicate {
        guard !calendars.isEmpty else { return Self.noCalendars }
        return base.predicateForReminders(in: calendars)
    }

    func predicateForIncompleteReminders(
        withDueDateStarting startDate: Date?,
        ending endDate: Date?,
        calendars: [EKCalendar]
    ) -> NSPredicate {
        guard !calendars.isEmpty else { return Self.noCalendars }
        return base.predicateForIncompleteReminders(
            withDueDateStarting: startDate,
            ending: endDate,
            calendars: calendars
        )
    }

    func predicateForCompletedReminders(
        withCompletionDateStarting startDate: Date?,
        ending endDate: Date?,
        calendars: [EKCalendar]
    ) -> NSPredicate {
        guard !calendars.isEmpty else { return Self.noCalendars }
        return base.predicateForCompletedReminders(
            withCompletionDateStarting: startDate,
            ending: endDate,
            calendars: calendars
        )
    }

    /// Check returned objects too, including a calendar change while EventKit was fetching.
    func fetchReminders(matching predicate: NSPredicate) throws -> [EKReminder] {
        guard predicate !== Self.noCalendars else { return [] }
        return try base.fetchReminders(matching: predicate).filter { isShared($0.calendar, for: .reminderLists) }
    }

    func fetchReminder(withIdentifier id: String) throws -> EKReminder? {
        guard sharedIdentifiers(.reminderLists)?.isEmpty != true,
              let reminder = try base.fetchReminder(withIdentifier: id),
              isShared(reminder.calendar, for: .reminderLists)
        else {
            return nil
        }
        return reminder
    }

    func makeReminder() -> EKReminder {
        base.makeReminder()
    }

    func saveReminder(_ reminder: EKReminder, commit: Bool) throws {
        try base.saveReminder(reminder, commit: commit)
    }

    func removeReminder(_ reminder: EKReminder, commit: Bool) throws {
        try base.removeReminder(reminder, commit: commit)
    }

    func sources() -> [EKSource] {
        base.sources()
    }

    func defaultReminderSource() -> EKSource? {
        base.defaultReminderSource()
    }

    func defaultEventSource() -> EKSource? {
        base.defaultEventSource()
    }

    func makeReminderCalendar() -> EKCalendar {
        base.makeReminderCalendar()
    }

    func makeEventCalendar() -> EKCalendar {
        base.makeEventCalendar()
    }

    func saveCalendar(_ calendar: EKCalendar, commit: Bool) throws {
        try base.saveCalendar(calendar, commit: commit)
    }

    func removeCalendar(_ calendar: EKCalendar, commit: Bool) throws {
        try base.removeCalendar(calendar, commit: commit)
    }

    func predicateForEvents(withStart startDate: Date, end endDate: Date, calendars: [EKCalendar]) -> NSPredicate {
        guard !calendars.isEmpty else { return Self.noCalendars }
        return base.predicateForEvents(withStart: startDate, end: endDate, calendars: calendars)
    }

    func fetchEvents(matching predicate: NSPredicate) throws -> [EKEvent] {
        guard predicate !== Self.noCalendars else { return [] }
        return try base.fetchEvents(matching: predicate).filter { isShared($0.calendar, for: .eventCalendars) }
    }

    func fetchEvent(withIdentifier id: String) throws -> EKEvent? {
        guard sharedIdentifiers(.eventCalendars)?.isEmpty != true,
              let event = try base.fetchEvent(withIdentifier: id),
              isShared(event.calendar, for: .eventCalendars)
        else {
            return nil
        }
        return event
    }

    func makeEvent() -> EKEvent {
        base.makeEvent()
    }

    func saveEvent(_ event: EKEvent, span: EKSpan, commit: Bool) throws {
        try base.saveEvent(event, span: span, commit: commit)
    }

    func removeEvent(_ event: EKEvent, span: EKSpan, commit: Bool) throws {
        try base.removeEvent(event, span: span, commit: commit)
    }

    func canRespondToInvitation(for event: EKEvent) -> Bool {
        base.canRespondToInvitation(for: event)
    }

    func acceptEventInvitation(_ event: EKEvent) throws {
        try base.acceptEventInvitation(event)
    }

    func declineEventInvitation(_ event: EKEvent) throws {
        try base.declineEventInvitation(event)
    }

    func tentativeEventInvitation(_ event: EKEvent) throws {
        try base.tentativeEventInvitation(event)
    }

    func eventIdentifier(for event: EKEvent) -> String? {
        base.eventIdentifier(for: event)
    }
}
