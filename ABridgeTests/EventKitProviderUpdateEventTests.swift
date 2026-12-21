@testable import ABridge
import EventKit
import Foundation
import Testing

@Suite("EventKitProviderUpdateEvent")
struct EventKitProviderUpdateEventTests {
    private static let eventReadKeys: Set<String> = [
        "calendar_item_identifier",
        "calendar_item_external_identifier",
        "calendar",
        "title",
        "location",
        "url",
        "notes",
        "creation_date",
        "last_modified_date",
        "has_alarms",
        "has_recurrence_rules",
        "has_notes",
        "has_attendees",
        "time_zone",
        "attendees",
        "event_identifier",
        "availability",
        "start_date",
        "end_date",
        "is_all_day",
        "occurrence_date",
        "is_detached",
        "status",
        "birthday_contact_identifier",
        "organizer",
        "structured_location",
        "alarms",
        "recurrence_rules",
    ]

    @MainActor
    private func providerWithEvent(
        title: String = "Original title"
    ) -> (EventKitProvider, MockEventKitStore) {
        let mockStore = MockEventKitStore()
        mockStore.eventAuthorizationStatusValue = .fullAccess
        mockStore.eventCalendarsList = [
            mockStore.makeTestEventCalendar(calendarIdentifier: "cal-work", title: "Work"),
        ]
        mockStore.events = [
            mockStore.makeTestEvent(
                calendarItemIdentifier: "evt-update-1",
                calendarIdentifier: "cal-work",
                title: title,
                startDate: Date(timeIntervalSince1970: 1_700_000_000),
                endDate: Date(timeIntervalSince1970: 1_700_003_600)
            ),
        ]
        return (EventKitProvider(store: mockStore), mockStore)
    }

    @Test
    @MainActor
    func updateEventReturnsFaithfulPayload() throws {
        let (provider, mockStore) = providerWithEvent()

        let response = provider.handle(
            operation: "update_event",
            payloadJson: #"{"event_identifier":"evt-evt-update-1","title":"Updated title"}"#
        )

        #expect(response.ok == true)
        #expect(mockStore.events.count == 1)
        #expect(mockStore.events[0].title == "Updated title")

        let data = try #require(response.payloadJson.data(using: .utf8))
        let decoded = try JSONSerialization.jsonObject(with: data)
        let event = try #require(decoded as? [String: Any])

        #expect(Set(event.keys) == Self.eventReadKeys)
        #expect(event["title"] as? String == "Updated title")
    }

    @Test
    @MainActor
    func updateEventAppliesOptionalFields() {
        let (provider, mockStore) = providerWithEvent()

        let response = provider.handle(
            operation: "update_event",
            payloadJson: """
            {"event_identifier":"evt-evt-update-1","notes":"Updated notes","location":"HQ",\
            "is_all_day":true,"availability":"busy"}
            """
        )

        #expect(response.ok == true)
        #expect(response.payloadJson.contains("Updated notes"))
        #expect(response.payloadJson.contains("HQ"))
        #expect(response.payloadJson.contains("\"is_all_day\":true"))
        #expect(response.payloadJson.contains("\"availability\":\"not_supported\""))
        #expect(mockStore.events[0].notes == "Updated notes")
        #expect(mockStore.events[0].location == "HQ")
        #expect(mockStore.events[0].isAllDay == true)
    }

    @Test
    @MainActor
    func updateEventMovesCalendarWhenCalendarIdentifierProvided() {
        let (provider, mockStore) = providerWithEvent()
        let targetCalendar = mockStore.makeTestEventCalendar(
            calendarIdentifier: "cal-personal",
            title: "Personal"
        )
        mockStore.eventCalendarsList.append(targetCalendar)

        let response = provider.handle(
            operation: "update_event",
            payloadJson: #"{"event_identifier":"evt-evt-update-1","calendar_identifier":"cal-personal"}"#
        )

        #expect(response.ok == true)
        #expect(response.payloadJson.contains("cal-personal"))
        #expect(mockStore.events[0].calendar?.calendarIdentifier == "cal-personal")
    }

    @Test
    @MainActor
    func updateEventUnknownIDReturnsInvalidArguments() {
        let (provider, _) = providerWithEvent()

        let response = provider.handle(
            operation: "update_event",
            payloadJson: #"{"event_identifier":"missing","title":"Nope"}"#
        )

        #expect(response.ok == false)
        #expect(response.errorJson?.contains("invalid_arguments") == true)
        #expect(response.errorJson?.contains("Unknown event_identifier") == true)
    }

    @Test
    @MainActor
    func updateEventUnknownCalendarReturnsInvalidArguments() {
        let (provider, _) = providerWithEvent()

        let response = provider.handle(
            operation: "update_event",
            payloadJson: #"{"event_identifier":"evt-evt-update-1","calendar_identifier":"missing-cal"}"#
        )

        #expect(response.ok == false)
        #expect(response.errorJson?.contains("invalid_arguments") == true)
        #expect(response.errorJson?.contains("Unknown calendar_identifier") == true)
    }

    @Test
    @MainActor
    func updateEventStartAfterEndReturnsInvalidArguments() {
        let (provider, _) = providerWithEvent()

        let response = provider.handle(
            operation: "update_event",
            payloadJson: """
            {"event_identifier":"evt-evt-update-1",\
            "start_date":"2023-11-15T22:13:20Z","end_date":"2023-11-14T22:13:20Z"}
            """
        )

        #expect(response.ok == false)
        #expect(response.errorJson?.contains("invalid_arguments") == true)
        #expect(response.errorJson?.contains("start_date must not be after end_date") == true)
    }

    @Test
    @MainActor
    func updateEventPermissionDeniedWhenUnauthorized() {
        let mockStore = MockEventKitStore()
        mockStore.eventAuthorizationStatusValue = .denied
        let provider = EventKitProvider(store: mockStore)

        let response = provider.handle(
            operation: "update_event",
            payloadJson: #"{"event_identifier":"evt-1","title":"Event"}"#
        )

        #expect(response.ok == false)
        #expect(response.errorJson?.contains("permission_denied") == true)
    }

    @Test
    @MainActor
    func updateOneOccurrenceLeavesLaterOccurrences() {
        let mockStore = weeklyStandupSeries()
        let provider = EventKitProvider(store: mockStore)
        let thisOne = provider.handle(
            operation: "update_event",
            payloadJson: occurrenceUpdate("Moved", date: mockStore.events[0].startDate, span: "this_event")
        )
        #expect(thisOne.ok == true, "\(thisOne.errorJson ?? "")")
        #expect(mockStore.lastEventSpan == .thisEvent)
        #expect(mockStore.events[0].title == "Moved")
        #expect(mockStore.events[1].title == "Standup")

        let future = provider.handle(
            operation: "update_event",
            payloadJson: occurrenceUpdate("Rest", date: mockStore.events[1].startDate, span: "future_events")
        )
        #expect(future.ok == true, "\(future.errorJson ?? "")")
        #expect(mockStore.lastEventSpan == .futureEvents)
        #expect(mockStore.events[1].title == "Rest")
        #expect(mockStore.events[0].title == "Moved")
    }

    @MainActor
    private func weeklyStandupSeries() -> MockEventKitStore {
        let mockStore = MockEventKitStore()
        mockStore.eventAuthorizationStatusValue = .fullAccess
        mockStore.eventCalendarsList = [
            mockStore.makeTestEventCalendar(calendarIdentifier: "cal-work", title: "Work"),
        ]
        let soon = Date(timeIntervalSince1970: 1_700_000_000)
        let later = soon.addingTimeInterval(7 * 86400)
        mockStore.events = [soon, later].enumerated().map { index, start in
            let event = mockStore.makeTestEvent(
                calendarItemIdentifier: "occ-\(index)",
                calendarIdentifier: "cal-work",
                title: "Standup",
                startDate: start,
                endDate: start.addingTimeInterval(1800)
            )
            event.recurrenceRules = [EKRecurrenceRule(recurrenceWith: .weekly, interval: 1, end: nil)]
            mockStore.eventIdentifierByItem[event.calendarItemIdentifier] = "series-standup"
            return event
        }
        return mockStore
    }

    private func occurrenceUpdate(_ title: String, date: Date, span: String) -> String {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime]
        formatter.timeZone = .current
        let start = formatter.string(from: date)
        return """
        {"event_identifier":"series-standup","title":"\(title)",\
        "occurrence_date":"\(start)","span":"\(span)"}
        """
    }

    @Test
    @MainActor
    func updateRecurringEventWithoutOccurrenceDateChangesNothing() {
        let mockStore = weeklyStandupSeries()
        let provider = EventKitProvider(store: mockStore)

        let response = provider.handle(
            operation: "update_event",
            payloadJson: #"{"event_identifier":"series-standup","title":"Nope"}"#
        )

        #expect(response.ok == false)
        #expect(response.errorJson?.contains("occurrence_required") == true)
        #expect(mockStore.events[0].title == "Standup")
        #expect(mockStore.lastEventSpan == nil)
    }
}

extension EventKitProviderUpdateEventTests {
    @Test(arguments: ["this_event", "future_events"])
    @MainActor
    func specializedWritesTargetTheSelectedStart(span: String) {
        let store = weeklyStandupSeries()
        store.eventCalendarsList.append(store.makeTestEventCalendar(calendarIdentifier: "cal-home"))
        let provider = EventKitProvider(store: store)
        let target = """
        "event_identifier":"series-standup","occurrence_date":"2023-11-21T17:13:20-05:00","span":"\(span)"
        """
        let expected: EKSpan = span == "this_event" ? .thisEvent : .futureEvents

        let alarms = provider.handle(
            operation: "set_event_alarms",
            payloadJson: #"{\#(target),"alarms":[{"relative_offset":-600}]}"#
        )
        #expect(alarms.ok, "\(alarms.errorJson ?? "")")
        #expect(store.lastEventSpan == expected)
        #expect(store.events[0].hasAlarms == false)
        #expect(store.events[1].alarms?.first?.relativeOffset == -600)

        store.lastEventSpan = nil
        let recurrence = provider.handle(
            operation: "set_event_recurrence",
            payloadJson: #"{\#(target),"recurrence_rules":[{"frequency":"daily","interval":2}]}"#
        )
        #expect(recurrence.ok, "\(recurrence.errorJson ?? "")")
        #expect(store.lastEventSpan == expected)
        #expect(store.events[0].recurrenceRules?.first?.frequency == .weekly)
        #expect(store.events[1].recurrenceRules?.first?.frequency == .daily)

        store.lastEventSpan = nil
        let move = provider.handle(
            operation: "move_event",
            payloadJson: #"{\#(target),"calendar_identifier":"cal-home"}"#
        )
        #expect(move.ok, "\(move.errorJson ?? "")")
        #expect(store.lastEventSpan == expected)
        #expect(store.events[0].calendar?.calendarIdentifier == "cal-work")
        #expect(store.events[1].calendar?.calendarIdentifier == "cal-home")
    }

    @Test(arguments: [
        ("move_event", #""calendar_identifier":"cal-home""#),
        ("set_event_alarms", #""alarms":[{"relative_offset":-60}]"#),
        ("set_event_recurrence", #""recurrence_rules":[]"#),
        ("update_event", #""title":"Changed""#),
        ("delete_event", #""span":"future_events""#),
        ("accept_invitation", #""span":"this_event""#),
        ("decline_invitation", #""span":"this_event""#),
        ("tentative_invitation", #""span":"this_event""#),
    ])
    @MainActor
    func recurringWritesNeverDefaultToFirst(operation: String, fields: String) {
        let store = weeklyStandupSeries()
        store.eventCalendarsList.append(store.makeTestEventCalendar(calendarIdentifier: "cal-home"))
        let response = EventKitProvider(store: store).handle(
            operation: operation,
            payloadJson: #"{"event_identifier":"series-standup",\#(fields)}"#
        )
        #expect(response.errorJson?.contains("occurrence_required") == true)
        #expect(store.lastEventSpan == nil)
        #expect(store.events.count == 2)
    }

    @Test(arguments: [
        (#""occurrence_date":"2023-02-29""#, "invalid_arguments"),
        (#""occurrence_date":"2023-11-21T22:13:20""#, "invalid_arguments"),
        (#""occurrence_date":"2023-11-21T22:13:20Zjunk""#, "invalid_arguments"),
        (#""occurrence_date":"2023-11-21T22:13:20Z","span":"all""#, "invalid_arguments"),
        (#""occurrence_date":"2023-11-21T22:13:20Z","span":null"#, "invalid_arguments"),
        (#""occurrence_date":"2023-11-21T22:13:19.900Z""#, "not_found"),
        (#""occurrence_date":"2023-11-21""#, "not_found"),
    ])
    @MainActor
    func unsafeTargetsLeaveAlarmsUnchanged(fields: String, code: String) {
        let store = weeklyStandupSeries()
        let response = EventKitProvider(store: store).handle(
            operation: "set_event_alarms",
            payloadJson: #"{"event_identifier":"series-standup","alarms":[{"relative_offset":-60}],\#(fields)}"#
        )
        #expect(response.errorJson?.contains(code) == true)
        #expect(store.lastEventSpan == nil)
        #expect(store.events.allSatisfy { !$0.hasAlarms })
    }

    @Test
    @MainActor
    func duplicateStartsAreNotResolvedByStoreOrder() {
        let store = weeklyStandupSeries()
        let start: Date = store.events[0].startDate
        store.events[1].startDate = start
        let response = EventKitProvider(store: store).handle(
            operation: "update_event",
            payloadJson: occurrenceUpdate("Wrong", date: start, span: "future_events")
        )
        #expect(response.errorJson?.contains("occurrence_ambiguous") == true)
        #expect(store.lastEventSpan == nil)
        #expect(store.events.allSatisfy { $0.title == "Standup" })
    }

    @Test
    @MainActor
    func titleDeleteCannotEscapeItsSearchWindow() {
        let store = weeklyStandupSeries()
        let response = EventKitProvider(store: store).handle(
            operation: "delete_event",
            payloadJson: """
            {"event_title":"Standup","start_date":"2023-11-14T00:00:00Z","end_date":"2023-11-15T00:00:00Z",\
            "occurrence_date":"2023-11-21T22:13:20Z","span":"future_events"}
            """
        )
        #expect(response.errorJson?.contains("not_found") == true)
        #expect(store.events.count == 2)
        #expect(store.lastEventSpan == nil)
    }
}
