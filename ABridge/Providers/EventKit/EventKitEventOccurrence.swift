@preconcurrency import EventKit
import Foundation

extension EventKitProvider {
    private enum OccurrenceTarget {
        case allDay(String, midnightUTC: Date)
        case instant(Date)
    }

    func eventReadyToMutate(identifier: String, occurrenceDate: String?) throws -> EKEvent {
        guard let event = try store.fetchEvent(withIdentifier: identifier) else {
            throw EventKitProviderError.invalidArguments("Unknown event_identifier: \(identifier)")
        }
        if let occurrenceDate {
            return try resolveOccurrence(
                identifier: eventIdentifier(of: event),
                occurrenceDate: occurrenceDate,
                calendars: store.eventCalendars()
            )
        }
        return try eventWithoutOccurrenceDate(event)
    }

    /// A title lookup has already constrained the calendar, date window and title. Do not fetch outside it.
    func eventReadyToMutate(in series: [EKEvent], occurrenceDate: String?) throws -> EKEvent {
        guard let event = series.first else {
            throw EventKitProviderError.coded(code: "not_found", message: "No matching event")
        }
        if let occurrenceDate {
            return try uniqueOccurrence(
                in: series,
                identifier: eventIdentifier(of: event),
                target: parseOccurrenceTarget(occurrenceDate),
                occurrenceDate: occurrenceDate
            )
        }
        return try eventWithoutOccurrenceDate(event, multipleMatches: series.count > 1)
    }

    private func eventWithoutOccurrenceDate(_ event: EKEvent, multipleMatches: Bool = false) throws -> EKEvent {
        if event.hasRecurrenceRules || event.isDetached || multipleMatches {
            let identifier = eventIdentifier(of: event)
            let calendars = try eventCalendars(calendarIdentifier: event.calendar?.calendarIdentifier)
            let hints = try upcomingOccurrenceStarts(identifier: identifier, calendars: calendars)
            throw EventKitProviderError.coded(
                code: "occurrence_required",
                message: occurrenceRequiredMessage(identifier: identifier, hints: hints)
            )
        }
        return event
    }

    func eventIdentifier(of event: EKEvent) -> String {
        store.eventIdentifier(for: event) ?? event.calendarItemIdentifier
    }

    func resolveOccurrence(
        identifier: String,
        occurrenceDate: String,
        calendars: [EKCalendar]
    ) throws -> EKEvent {
        let target = try parseOccurrenceTarget(occurrenceDate)
        let window = occurrenceWindow(for: target)
        let predicate = store.predicateForEvents(withStart: window.start, end: window.end, calendars: calendars)
        let events = try store.fetchEvents(matching: predicate)
        return try uniqueOccurrence(in: events, identifier: identifier, target: target, occurrenceDate: occurrenceDate)
    }

    private func uniqueOccurrence(
        in events: [EKEvent],
        identifier: String,
        target: OccurrenceTarget,
        occurrenceDate: String
    ) throws -> EKEvent {
        var match: EKEvent?
        for event in events where eventIdentifier(of: event) == identifier && occurrenceMatches(event, target) {
            guard match == nil else {
                throw EventKitProviderError.coded(
                    code: "occurrence_ambiguous",
                    message: "More than one occurrence starts at \(occurrenceDate). Nothing was changed."
                )
            }
            match = event
        }
        guard let event = match else {
            throw EventKitProviderError.coded(
                code: "not_found",
                message: "No occurrence of \(identifier) at \(occurrenceDate)"
            )
        }
        return event
    }

    func eventMutationSpan(in dictionary: [String: Any]) throws -> EKSpan {
        guard let value = dictionary["span"] else {
            return .thisEvent
        }
        guard let span = value as? String else {
            throw EventKitProviderError.invalidArguments("span must be this_event or future_events")
        }
        switch span {
        case "this_event":
            return .thisEvent
        case "future_events":
            return .futureEvents
        default:
            throw EventKitProviderError.invalidArguments("span must be this_event or future_events")
        }
    }

    func optionalOccurrenceDate(_ dictionary: [String: Any]) throws -> String? {
        guard dictionary["occurrence_date"] != nil else {
            return nil
        }
        guard let value = dictionary["occurrence_date"] as? String else {
            throw EventKitProviderError.invalidArguments(
                "occurrence_date must be an offset date-time or an all-day YYYY-MM-DD"
            )
        }
        return value
    }

    func formattedOccurrenceStart(_ event: EKEvent) -> String {
        if event.isAllDay {
            return calendarDayString(of: event.startDate, timeZone: event.timeZone)
        }
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime]
        formatter.timeZone = event.timeZone ?? .current
        return formatter.string(from: event.startDate)
    }

    func eventInternetDate(_ value: String) -> Date? {
        let withFractionalSeconds = ISO8601DateFormatter()
        withFractionalSeconds.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let date = withFractionalSeconds.date(from: value) {
            return date
        }
        let internetDateTime = ISO8601DateFormatter()
        internetDateTime.formatOptions = [.withInternetDateTime]
        return internetDateTime.date(from: value)
    }

    private func upcomingOccurrenceStarts(identifier: String, calendars: [EKCalendar]) throws -> [String] {
        let now = Date()
        let end = now.addingTimeInterval(2 * 365 * 86400)
        let predicate = store.predicateForEvents(withStart: now, end: end, calendars: calendars)
        let events = try store.fetchEvents(matching: predicate)
        let matches = events
            .filter { eventIdentifier(of: $0) == identifier && $0.startDate >= now }
            .sorted { $0.startDate < $1.startDate }
        var seen: Set<String> = []
        var hints: [String] = []
        for event in matches {
            let label = formattedOccurrenceStart(event)
            if seen.insert(label).inserted {
                hints.append(label)
            }
            if hints.count == 5 {
                break
            }
        }
        return hints
    }

    private func occurrenceRequiredMessage(identifier: String, hints: [String]) -> String {
        let span = "span is this_event (default) or future_events."
        if hints.isEmpty {
            return "occurrence_date is required for recurring event \(identifier). " +
                "No occurrence starts in the next 2 years. " +
                "Pass the start_date a list or search row showed. \(span)"
        }
        let listed = hints.joined(separator: ", ")
        return "occurrence_date is required for recurring event \(identifier). " +
            "Upcoming starts: \(listed). Pass one as occurrence_date. \(span)"
    }

    private func calendarDayString(of date: Date, timeZone: TimeZone?) -> String {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone ?? .current
        let parts = calendar.dateComponents([.year, .month, .day], from: date)
        return String(format: "%04d-%02d-%02d", parts.year ?? 0, parts.month ?? 0, parts.day ?? 0)
    }

    private func parseOccurrenceTarget(_ value: String) throws -> OccurrenceTarget {
        let day = value.prefix(10)
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = .gmt
        guard let parts = day.wholeMatch(of: #/([0-9]{4})-([0-9]{2})-([0-9]{2})/#),
              let year = Int(parts.1), let month = Int(parts.2), let dayOfMonth = Int(parts.3)
        else {
            throw EventKitProviderError.invalidArguments("occurrence_date must start with a valid YYYY-MM-DD")
        }
        let components = DateComponents(calendar: calendar, year: year, month: month, day: dayOfMonth)
        guard components.isValidDate else {
            throw EventKitProviderError.invalidArguments("occurrence_date must start with a valid YYYY-MM-DD")
        }
        if day == value, let midnight = components.date {
            return .allDay(value, midnightUTC: midnight)
        }
        let clock = #/[Tt](?:[01]\d|2[0-3]):[0-5]\d:[0-5]\d(?:\.\d+)?(?:[Zz]|[+-](?:[01]\d|2[0-3]):[0-5]\d)/#
        guard value.dropFirst(10).wholeMatch(of: clock) != nil,
              let date = eventInternetDate(value)
        else {
            throw EventKitProviderError.invalidArguments(
                "occurrence_date must be an offset date-time or an all-day YYYY-MM-DD"
            )
        }
        return .instant(date)
    }

    private func occurrenceWindow(for target: OccurrenceTarget) -> (start: Date, end: Date) {
        switch target {
        case let .allDay(_, midnight):
            (midnight.addingTimeInterval(-2 * 86400), midnight.addingTimeInterval(3 * 86400))
        case let .instant(date):
            (date.addingTimeInterval(-36 * 3600), date.addingTimeInterval(36 * 3600))
        }
    }

    private func occurrenceMatches(_ event: EKEvent, _ target: OccurrenceTarget) -> Bool {
        switch target {
        case let .allDay(day, _):
            guard event.isAllDay else { return false }
            return calendarDayString(of: event.startDate, timeZone: event.timeZone) == day
        case let .instant(date):
            // List/search serialize whole seconds. A start just across a second boundary is not a match.
            guard !event.isAllDay else { return false }
            let start = event.startDate.timeIntervalSince1970
            return start == date.timeIntervalSince1970 || start.rounded(.down) == date.timeIntervalSince1970
        }
    }
}
