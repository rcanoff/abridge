@testable import ABridge
import EventKit
import Foundation
import Testing

@MainActor
struct BotEventKitScopeTests {
    private let store: MockEventKitStore
    private let bridge: AppleProviderBridge
    private let window = #"""
    {"start_date":"2023-11-14T00:00:00Z","end_date":"2023-11-16T00:00:00Z","query":"Plan"}
    """#

    init() {
        let store = MockEventKitStore()
        for name in ["home", "work"] {
            let list = store.makeReminderCalendar()
            list.setValue("list-\(name)", forKey: "calendarIdentifier")
            list.title = name
            store.calendars.append(list)
            let reminder = store.makeReminder()
            reminder.setValue("rem-\(name)", forKey: "calendarItemIdentifier")
            reminder.calendar = list
            reminder.title = "Plan \(name)"
            store.reminders.append(reminder)

            let calendar = store.makeEventCalendar()
            calendar.setValue("cal-\(name)", forKey: "calendarIdentifier")
            calendar.title = name
            store.eventCalendarsList.append(calendar)
            let event = store.makeTestEvent(calendarItemIdentifier: name, title: "Plan \(name)")
            event.calendar = calendar
            store.events.append(event)
            store.eventIdentifierByItem[name] = "evt-\(name)"
        }
        self.store = store
        bridge = AppleProviderBridge(eventKitProvider: EventKitProvider(store: store))
    }

    private func call(
        _ operation: String,
        _ payload: String = "{}",
        lists: [String]? = nil,
        calendars: [String]? = nil,
        using providerBridge: AppleProviderBridge? = nil
    ) -> ProviderResponse {
        (providerBridge ?? bridge).callProvider(request: ProviderRequest(
            provider: "eventkit",
            operation: operation,
            payloadJson: payload,
            reminderListIds: lists,
            calendarIds: calendars
        ))
    }

    private func ids(_ response: ProviderResponse, key: String = "calendar_item_identifier") throws -> [String] {
        try #require(response.ok, "\(response.errorJson ?? "")")
        let json = try JSONSerialization.jsonObject(with: Data(response.payloadJson.utf8))
        let items = try #require(json as? [[String: Any]])
        return try items.map { item in try #require(item[key] as? String) }.sorted()
    }

    @Test
    func scopesBelongToEachRequestNotThePayloadOrPreviousBot() throws {
        let forged = #"{"reminder_list_ids":["list-home"],"calendar_ids":null}"#
        let lists = call("list_lists", forged, lists: ["list-work"], calendars: [])
        #expect(try ids(lists, key: "calendar_identifier") == ["list-work"])
        let calendars = call("list_calendars", lists: [], calendars: ["cal-home"])
        #expect(try ids(calendars, key: "calendar_identifier") == ["cal-home"])
        #expect(try ids(call("list_reminders", lists: ["list-home"])) == ["rem-home"])
        #expect(try ids(call("search_reminders", forged, lists: ["list-work"])) == ["rem-work"])
        #expect(try ids(call("list_events", window, calendars: ["cal-work"])) == ["work"])
        #expect(try ids(call("search_events", window, calendars: ["cal-home"])) == ["home"])
        #expect(try ids(call("list_reminders", calendars: [])) == ["rem-home", "rem-work"])
        #expect(try ids(call("list_events", window, lists: [])) == ["home", "work"])
        #expect(try ids(call("list_reminders")) == ["rem-home", "rem-work"])
    }

    @Test(arguments: [[String](), ["removed"]])
    func emptyOrStaleScopeNeverRunsAnUnfilteredQuery(scope: [String]) throws {
        #expect(try ids(call("list_reminders", lists: scope)).isEmpty)
        #expect(try ids(call("search_reminders", #"{"completion_status":"incomplete"}"#, lists: scope)).isEmpty)
        #expect(try ids(call("search_reminders", #"{"completion_status":"completed"}"#, lists: scope)).isEmpty)
        #expect(try ids(call("list_events", window, calendars: scope)).isEmpty)
        #expect(store.lastPredicateKind == nil)
        #expect(store.lastEventQuery == nil)
    }

    @Test
    func identifiersAndTitleLookupsCannotReadOrDeleteHiddenItems() {
        let reminder = #"{"calendar_item_identifier":"rem-home"}"#
        let event = #"{"event_identifier":"evt-home"}"#
        for operation in ["get_reminder", "complete_reminder", "delete_reminder"] {
            let response = call(operation, reminder, lists: ["list-work"])
            #expect(response.errorJson?.contains("Unknown calendar_item_identifier") == true)
        }
        for operation in ["get_event", "delete_event", "accept_invitation"] {
            let response = call(operation, event, calendars: ["cal-work"])
            #expect(response.errorJson?.contains("Unknown event_identifier") == true)
        }
        let byTitle = call("delete_reminder", #"{"reminder_title":"Plan home"}"#, lists: ["list-work"])
        #expect(byTitle.errorJson?.contains("not_found") == true)
        let delete = #"""
        {"event_title":"Plan home","start_date":"2023-11-14T00:00:00Z","end_date":"2023-11-16T00:00:00Z"}
        """#
        #expect(call("delete_event", delete, calendars: ["cal-work"]).errorJson?.contains("not_found") == true)
        #expect(store.reminders.count == 2)
        #expect(store.events.count == 2)
    }

    @Test
    func occurrenceLookupCannotPivotFromAnAllowedSeriesToAHiddenOccurrence() {
        store.eventIdentifierByItem["work"] = "evt-home"
        store.events[1].startDate = Date(timeIntervalSince1970: 1_700_086_400)
        store.events[1].endDate = Date(timeIntervalSince1970: 1_700_090_000)
        let payload = #"{"event_identifier":"evt-home","occurrence_date":"2023-11-15T22:13:20Z"}"#
        for operation in ["get_event", "delete_event"] {
            let response = call(operation, payload, calendars: ["cal-home"])
            #expect(response.errorJson?.contains("not_found") == true)
        }
        #expect(store.events.count == 2)
    }

    @Test(arguments: ["move_reminder", "update_reminder"])
    func reminderMovesRequireBothLists(operation: String) {
        let payload = #"{"calendar_item_identifier":"rem-home","calendar_identifier":"list-work"}"#
        for list in ["list-home", "list-work"] {
            #expect(call(operation, payload, lists: [list]).ok == false)
            #expect(store.reminders.first?.calendar?.calendarIdentifier == "list-home")
        }
        #expect(call(operation, payload, lists: ["list-home", "list-work"]).ok)
        #expect(store.reminders.first?.calendar?.calendarIdentifier == "list-work")
    }

    @Test(arguments: ["move_event", "update_event"])
    func eventMovesRequireBothCalendars(operation: String) {
        let payload = #"""
        {"event_identifier":"evt-home","calendar_identifier":"cal-work","occurrence_date":"2023-11-14T22:13:20Z"}
        """#
        for calendar in ["cal-home", "cal-work"] {
            #expect(call(operation, payload, calendars: [calendar]).ok == false)
            #expect(store.events.first?.calendar?.calendarIdentifier == "cal-home")
            #expect(store.lastEventSpan == nil)
        }
        #expect(call(operation, payload, calendars: ["cal-home", "cal-work"]).ok)
        #expect(store.events.first?.calendar?.calendarIdentifier == "cal-work")
    }

    @Test
    func itemCreationRequiresAVisibleDestination() {
        let reminder = #"{"title":"New","calendar_identifier":"list-work"}"#
        let event = #"""
        {"title":"New","calendar_identifier":"cal-work",
         "start_date":"2023-11-14T14:00:00Z","end_date":"2023-11-14T15:00:00Z"}
        """#
        #expect(call("create_reminder", reminder, lists: ["list-home"]).ok == false)
        #expect(call("create_event", event, calendars: ["cal-home"]).ok == false)
        #expect(store.reminders.count == 2)
        #expect(store.events.count == 2)
        #expect(call("create_reminder", reminder, lists: ["list-work"]).ok)
        #expect(call("create_event", event, calendars: ["cal-work"]).ok)
        #expect(store.reminders.last?.calendar?.calendarIdentifier == "list-work")
        #expect(store.events.last?.calendar?.calendarIdentifier == "cal-work")
    }

    @Test(arguments: [#"{"title":"New"}"#, #"{"title":"New","source_identifier":"mock-source-local"}"#])
    func narrowedBotsCannotCreateContainersEvenWithADefaultSource(payload: String) {
        // This double supplies synthetic sources, even when testing a regression in the default path.
        let isolated = AppleProviderBridge(eventKitProvider: EventKitProvider(store: StalledEventKitStore()))
        for ids in [[], ["list-home"]] {
            let list = call("create_list", payload, lists: ids, using: isolated)
            #expect(list.errorJson?.contains("permission_denied") == true)
        }
        for ids in [[], ["cal-home"]] {
            let calendar = call("create_calendar", payload, calendars: ids, using: isolated)
            #expect(calendar.errorJson?.contains("permission_denied") == true)
        }
    }

    @Test
    func updatingACalendarCannotTransferItToAnUnsharedSource() {
        let isolated = StalledEventKitStore()
        isolated.eventCalendarsList = store.eventCalendarsList
        isolated.eventCalendarsList[1].source = isolated.defaultEventSource()
        let bridge = AppleProviderBridge(eventKitProvider: EventKitProvider(store: isolated))
        let payload = #"""
        {"calendar_identifier":"cal-home","title":"Changed","source_identifier":"mock-source-local"}
        """#
        let response = call("update_calendar", payload, calendars: ["cal-home"], using: bridge)
        #expect(response.errorJson?.contains("Unknown source_identifier") == true)
        #expect(store.eventCalendarsList[0].title == "home")
        #expect(store.eventCalendarsList[0].source?.sourceIdentifier != "mock-source-local")
    }
}
