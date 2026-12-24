@preconcurrency import EventKit
import Foundation

extension EventKitProvider {
    struct UpdateEventArguments {
        let calendarIdentifier: OptionalField<String>
        let title: OptionalField<String>
        let notes: OptionalField<String>
        let location: OptionalField<String>
        let url: OptionalField<URL>
        let timeZone: OptionalField<TimeZone>
        let startDate: OptionalField<Date>
        let endDate: OptionalField<Date>
        let isAllDay: OptionalField<Bool>
        let availability: OptionalField<EKEventAvailability>
        let structuredLocation: OptionalField<EKStructuredLocation>
        let alarms: OptionalField<[EKAlarm]>
        let recurrenceRules: OptionalField<[EKRecurrenceRule]>
    }

    func updateEvent(payloadJson: String) -> ProviderResponse {
        mutateEvent(payloadJson: payloadJson, prepare: { event, dictionary in
            let changes = try parseUpdateEventArguments(dictionary)
            try validateEventUpdate(changes, for: event)
            return changes
        }, apply: { event, changes in
            try applyUpdateEventArguments(changes, to: event)
        })
    }

    func mutateEvent(
        payloadJson: String,
        apply: (EKEvent, [String: Any]) throws -> Void
    ) -> ProviderResponse {
        mutateEvent(payloadJson: payloadJson, prepare: { _, dictionary in dictionary }, apply: apply)
    }

    private func mutateEvent<Change>(
        payloadJson: String,
        prepare: (EKEvent, [String: Any]) throws -> Change,
        apply: (EKEvent, Change) throws -> Void
    ) -> ProviderResponse {
        guard isEventAuthorized else {
            return errorResponse(code: "permission_denied", message: "Calendars access not granted")
        }

        do {
            let dictionary = try parseJSONObject(from: Data(payloadJson.utf8))
            let span = try eventMutationSpan(in: dictionary)
            let event = try eventReadyToMutate(
                identifier: SchemaTrustedPayload.requiredString(dictionary, "event_identifier"),
                occurrenceDate: optionalOccurrenceDate(dictionary)
            )
            let changes = try prepare(event, dictionary)
            try review?.inspect(event: event, span: span, provider: self, moving: true)
            try apply(event, changes)
            try store.saveEvent(event, span: span, commit: true)

            let payload = try EventKitSerialization.jsonString(
                from: serializedEventJSONObject(from: event)
            )
            return ProviderResponse(ok: true, payloadJson: payload, errorJson: nil)
        } catch let error as EventKitProviderError {
            return providerErrorResponse(from: error)
        } catch {
            return providerError(from: error)
        }
    }

    private func applyUpdateEventArguments(_ arguments: UpdateEventArguments, to event: EKEvent) throws {
        if case let .present(identifier?) = arguments.calendarIdentifier {
            try moveEvent(event, toCalendar: identifier)
        }
        try applyOptionalEventTitle(from: arguments, to: event)
        applyOptionalEventStringFields(from: arguments, to: event)
        if case let .present(start?) = arguments.startDate { event.startDate = start }
        if case let .present(end?) = arguments.endDate { event.endDate = end }
        if case let .present(allDay?) = arguments.isAllDay { event.isAllDay = allDay }
        applyOptionalEventAvailability(from: arguments, to: event)
        applyOptionalEventStructuredLocation(from: arguments, to: event)
        applyOptionalEventCollectionFields(from: arguments, to: event)
    }

    private func applyOptionalEventTitle(from arguments: UpdateEventArguments, to event: EKEvent) throws {
        switch arguments.title {
        case .absent:
            return
        case let .present(title):
            guard let title else { return }
            event.title = title
        }
    }

    private func applyOptionalEventStringFields(from arguments: UpdateEventArguments, to event: EKEvent) {
        switch arguments.notes {
        case .absent:
            break
        case let .present(notes):
            event.notes = notes
        }

        switch arguments.location {
        case .absent:
            break
        case let .present(location):
            event.location = location
        }

        switch arguments.url {
        case .absent:
            break
        case let .present(url):
            event.url = url
        }

        switch arguments.timeZone {
        case .absent:
            break
        case let .present(timeZone):
            event.timeZone = timeZone
        }
    }

    private func applyOptionalEventAvailability(from arguments: UpdateEventArguments, to event: EKEvent) {
        switch arguments.availability {
        case .absent:
            return
        case let .present(availability):
            if let availability {
                event.availability = availability
            } else {
                event.availability = .notSupported
            }
        }
    }

    private func applyOptionalEventStructuredLocation(from arguments: UpdateEventArguments, to event: EKEvent) {
        switch arguments.structuredLocation {
        case .absent:
            return
        case let .present(structuredLocation):
            event.structuredLocation = structuredLocation
        }
    }

    private func applyOptionalEventCollectionFields(from arguments: UpdateEventArguments, to event: EKEvent) {
        switch arguments.alarms {
        case .absent:
            break
        case let .present(alarms):
            event.alarms = alarms
        }

        switch arguments.recurrenceRules {
        case .absent:
            break
        case let .present(recurrenceRules):
            event.recurrenceRules = recurrenceRules
        }
    }

    private func validateEventUpdate(_ arguments: UpdateEventArguments, for event: EKEvent) throws {
        if case .present(nil) = arguments.isAllDay {
            throw EventKitProviderError.invalidArguments("is_all_day must be a boolean")
        }
        let start = switch arguments.startDate {
        case .absent: event.startDate
        case let .present(value): value
        }
        let end = switch arguments.endDate {
        case .absent: event.endDate
        case let .present(value): value
        }
        guard let start else { throw EventKitProviderError.invalidArguments("start_date must be an ISO8601 string") }
        guard let end else { throw EventKitProviderError.invalidArguments("end_date must be an ISO8601 string") }
        if start > end {
            throw EventKitProviderError.invalidArguments("start_date must not be after end_date")
        }
    }

    private func parseUpdateEventArguments(_ dictionary: [String: Any]) throws -> UpdateEventArguments {
        let timeZone: OptionalField<TimeZone>
        switch try EventKitDeserialization.optionalPresentString(dictionary, key: "time_zone") {
        case .absent:
            timeZone = .absent
        case let .present(timeZoneIdentifier):
            if let timeZoneIdentifier {
                guard let resolved = TimeZone(identifier: timeZoneIdentifier) else {
                    throw EventKitProviderError.invalidArguments("time_zone must be a valid timezone identifier")
                }
                timeZone = .present(resolved)
            } else {
                timeZone = .present(nil)
            }
        }

        return try UpdateEventArguments(
            calendarIdentifier: EventKitDeserialization.optionalPresentString(dictionary, key: "calendar_identifier"),
            title: EventKitDeserialization.optionalPresentString(dictionary, key: "title"),
            notes: EventKitDeserialization.optionalPresentString(dictionary, key: "notes"),
            location: EventKitDeserialization.optionalPresentString(dictionary, key: "location"),
            url: EventKitDeserialization.optionalPresentURL(dictionary, key: "url"),
            timeZone: timeZone,
            startDate: EventKitDeserialization.optionalPresentISO8601Date(dictionary, key: "start_date"),
            endDate: EventKitDeserialization.optionalPresentISO8601Date(dictionary, key: "end_date"),
            isAllDay: EventKitDeserialization.optionalPresentBool(dictionary, key: "is_all_day"),
            availability: EventKitDeserialization.optionalPresentEventAvailability(dictionary, key: "availability"),
            structuredLocation: EventKitDeserialization.optionalPresentStructuredLocation(
                dictionary,
                key: "structured_location"
            ),
            alarms: EventKitDeserialization.optionalPresentAlarms(dictionary, key: "alarms"),
            recurrenceRules: EventKitDeserialization.optionalPresentRecurrenceRules(
                dictionary,
                key: "recurrence_rules"
            )
        )
    }
}
