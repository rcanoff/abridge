@testable import ABridge
import Contacts
import EventKit
import Foundation
import Testing

@MainActor
struct NativeActionReviewTests {
    private func contacts(_ store: MockContactsStore, _ operation: String,
                          _ payload: String) throws -> NativeActionReview
    {
        let review = try NativeActionReview(payload: payload) { gate in
            ContactsProvider(store: store, review: gate).handle(operation: operation, payloadJson: payload)
        }
        try #require(review.prepare() == nil)
        return review
    }

    @Test func changedDefaultContainerCannotRedirectAGroup() throws {
        let store = MockContactsStore()
        let review = try contacts(store, "create_group", #"{"name":"Hiking"}"#)
        #expect(store.groups.isEmpty)
        #expect(review.previewJSON?.contains("container-1") == true)
        store.knownContainerIdentifiers.insert("container-2")
        store.defaultContainerIdentifierValue = "container-2"
        #expect(review.execute { true } == nil)
        #expect(store.groups.isEmpty)
    }

    @Test func contactsAreComparedAtDeletionAndAuthorityIsNeverReused() throws {
        let store = MockContactsStore()
        let contact = CNMutableContact()
        contact.givenName = "Riley"
        store.contacts = [contact]
        let payload = #"{"contact_identifier":"\#(contact.identifier)"}"#
        let missingAccount = try NativeActionReview(payload: payload) { gate in
            ContactsProvider(store: store, review: gate).handle(operation: "delete_contact", payloadJson: payload)
        }
        #expect(missingAccount.prepare()?.ok == false)
        #expect(missingAccount.previewJSON == nil)
        store.contactContainers[contact.identifier] = "container-1"
        contact.imageData = Data("private image".utf8)
        let photo = try contacts(store, "delete_contact", payload)
        let preview = try #require(photo.previewJSON)
        #expect(!preview.contains(Data("private image".utf8).base64EncodedString()))
        #expect(!preview.contains("image_digest"))
        contact.imageData = Data("changed image".utf8)
        #expect(photo.execute { true } == nil)
        #expect(store.contacts.count == 1)
        let stale = try contacts(store, "delete_contact", payload)
        #expect(stale.previewJSON?.contains("Riley") == true)
        contact.givenName = "Morgan"
        #expect(stale.execute { true } == nil)
        #expect(store.contacts.count == 1)
        let revoked = try contacts(store, "delete_contact", payload)
        #expect(revoked.execute { false } == nil)
        #expect(store.contacts.count == 1)
        let allowed = try contacts(store, "delete_contact", payload)
        #expect(allowed.execute { true }?.ok == true)
        #expect(store.contacts.isEmpty)
        store.contacts = [contact]
        #expect(allowed.execute { true } == nil)
        #expect(store.contacts.count == 1)
    }

    @Test func scopedReminderStaysUntouchedDuringReviewAndAfterOSRevocation() throws {
        let store = MockEventKitStore()
        let list = store.makeTestCalendar(calendarIdentifier: "list1")
        store.calendars = [list]
        let reminder = store.makeReminder()
        reminder.calendar = list
        reminder.title = "Pay rent"
        try store.saveReminder(reminder, commit: true)
        let payload = #"{"calendar_item_identifier":"\#(reminder.calendarItemIdentifier)"}"#
        let provider = EventKitProvider(store: store)
        func action(_ ids: [String]) throws -> NativeActionReview {
            let request = ProviderRequest(provider: "eventkit", operation: "complete_reminder", payloadJson: payload,
                                          reminderListIds: ids, calendarIds: [])
            return try NativeActionReview(payload: payload) { gate in
                provider.scoped(for: request, review: gate).handle(operation: request.operation, payloadJson: payload)
            }
        }
        let hidden = try action(["unshared"])
        #expect(hidden.prepare()?.ok == false)
        #expect(hidden.previewJSON == nil)
        let stale = try action(["list1"])
        #expect(stale.prepare() == nil)
        #expect(!reminder.isCompleted)
        #expect(stale.previewJSON?.contains("Pay rent") == true)
        reminder.title = "Pay a different bill"
        #expect(stale.execute { true } == nil)
        let revoked = try action(["list1"])
        #expect(revoked.prepare() == nil)
        store.authorizationStatus = .denied
        #expect(revoked.execute { true } == nil)
        #expect(!reminder.isCompleted)
        store.authorizationStatus = .fullAccess
        let reentrant = try action(["list1"])
        #expect(reentrant.prepare() == nil)
        var access = true
        store.onReminderFetch = { access = false }
        #expect(reentrant.execute { access } == nil)
        #expect(!reminder.isCompleted)
        store.onReminderFetch = nil
        let permitted = try action(["list1"])
        #expect(permitted.prepare() == nil)
        #expect(permitted.execute { true }?.ok == true)
        #expect(reminder.isCompleted)
    }

    @Test func movedEventBindsTheActualDestinationAndScope() throws {
        let store = MockEventKitStore()
        let first = store.makeTestEventCalendar(calendarIdentifier: "first")
        let last = store.makeTestEventCalendar(calendarIdentifier: "last", title: "Work")
        store.eventCalendarsList = [first, last]
        let event = store.makeTestEvent(calendarItemIdentifier: "one", title: "Standup")
        event.calendar = first
        store.events = [event]
        let id = try #require(store.eventIdentifier(for: event))
        let payload = #"{"event_identifier":"\#(id)","calendar_identifier":"last"}"#
        let request = ProviderRequest(provider: "eventkit", operation: "move_event", payloadJson: payload,
                                      reminderListIds: [], calendarIds: ["first", "last"])
        let provider = EventKitProvider(store: store)
        let action = try NativeActionReview(payload: payload) { gate in
            provider.scoped(for: request, review: gate).handle(operation: request.operation, payloadJson: payload)
        }
        #expect(action.prepare() == nil)
        #expect(action.previewJSON?.contains("Standup") == true)
        #expect(action.previewJSON?.contains("Work") == true)
        last.title = "Renamed"
        #expect(action.execute { true } == nil)
        #expect(event.calendar.calendarIdentifier == "first")
        #expect(store.lastEventSpan == nil)
    }

    @Test func listDeletionDoesNotIncludeRemindersAddedDuringReview() throws {
        let store = MockEventKitStore()
        let list = store.makeTestCalendar(calendarIdentifier: "list1")
        store.calendars = [list]
        let payload = #"{"calendar_identifier":"list1"}"#
        let request = ProviderRequest(provider: "eventkit", operation: "delete_list", payloadJson: payload)
        let review = try NativeActionReview(payload: payload) { gate in
            EventKitProvider(store: store).scoped(for: request, review: gate)
                .handle(operation: request.operation, payloadJson: payload)
        }
        #expect(review.prepare() == nil)
        let extra = store.makeReminder()
        extra.calendar = list
        extra.title = "Not reviewed"
        try store.saveReminder(extra, commit: true)
        #expect(review.execute { true } == nil)
        #expect(store.calendars.count == 1)
        #expect(store.reminders.count == 1)
    }

    @Test(arguments: [true, false])
    func aReplacedOccurrenceOfTheSameSeriesIsNotTheReviewedEvent(changedDate: Bool) throws {
        let store = MockEventKitStore()
        let calendar = store.makeTestEventCalendar(calendarIdentifier: "work")
        store.eventCalendarsList = [calendar]
        let event = store.makeTestEvent(calendarItemIdentifier: "a", title: "Daily")
        event.calendar = calendar
        store.events = [event]
        store.eventIdentifierByItem = ["a": "series", "b": "series"]
        let payload = #"{"event_identifier":"series","occurrence_date":"2023-11-14T22:13:20Z"}"#
        let request = ProviderRequest(provider: "eventkit", operation: "delete_event", payloadJson: payload)
        let review = try NativeActionReview(payload: payload) { gate in
            EventKitProvider(store: store).scoped(for: request, review: gate)
                .handle(operation: request.operation, payloadJson: payload)
        }
        #expect(review.prepare() == nil)
        let shift: TimeInterval = changedDate ? 86400 : 0
        let replacement = store.makeTestEvent(calendarItemIdentifier: changedDate ? "a" : "b", title: "Daily",
                                              startDate: event.startDate.addingTimeInterval(shift),
                                              endDate: event.endDate.addingTimeInterval(shift))
        replacement.calendar = calendar
        store.events = [replacement]
        #expect(review.execute { true } == nil)
        #expect(store.events.count == 1)
    }

    @Test(arguments: ["update_event", "delete_event"])
    func anUnboundedFutureSpanCannotBeReviewedUsingASingleOccurrence(operation: String) throws {
        let store = MockEventKitStore()
        let calendar = store.makeTestEventCalendar(calendarIdentifier: "work")
        store.eventCalendarsList = [calendar]
        let first = store.makeTestEvent(calendarItemIdentifier: "a", title: "First")
        let later = store.makeTestEvent(calendarItemIdentifier: "b", title: "Later",
                                        startDate: first.startDate.addingTimeInterval(86400),
                                        endDate: first.endDate.addingTimeInterval(86400))
        first.calendar = calendar
        later.calendar = calendar
        store.events = [first, later]
        store.eventIdentifierByItem = ["a": "series", "b": "series"]
        let title = operation == "update_event" ? #", "title":"Changed""# : ""
        let date = "2023-11-14T22:13:20Z"
        let payload = #"{"event_identifier":"series","occurrence_date":"\#(date)","span":"future_events"\#(title)}"#
        let request = ProviderRequest(provider: "eventkit", operation: operation, payloadJson: payload)
        let gate = try NativeActionReview(payload: payload) { gate in
            EventKitProvider(store: store).scoped(for: request, review: gate)
                .handle(operation: operation, payloadJson: payload)
        }
        #expect(gate.prepare()?.errorJson?.contains("this_event") == true)
        #expect(gate.previewJSON == nil)
        later.title = "Not reviewed"
        #expect(gate.execute { true } == nil)
        #expect(store.events.map(\.title) == ["First", "Not reviewed"])
        #expect(store.lastEventSpan == nil)
    }

    @Test func unboundedCalendarDeletionCannotIssueOrConsumeAnApproval() throws {
        let store = MockEventKitStore()
        store.eventCalendarsList = [store.makeTestEventCalendar(calendarIdentifier: "work")]
        let payload = #"{"calendar_identifier":"work"}"#
        let request = ProviderRequest(provider: "eventkit", operation: "delete_calendar", payloadJson: payload)
        #expect(!NativeActionReview.supports(request, tool: "eventkit_calendars_delete_calendar"))
        let review = try NativeActionReview(payload: payload) { gate in
            EventKitProvider(store: store).scoped(for: request, review: gate)
                .handle(operation: request.operation, payloadJson: payload)
        }
        #expect(review.prepare()?.errorJson?.contains("approval_denied") == true)
        #expect(review.previewJSON == nil)
        #expect(review.execute { true } == nil)
        #expect(store.eventCalendarsList.map(\.calendarIdentifier) == ["work"])
    }

    @Test(arguments: [true, false])
    func invalidUpdatesDoNotChangeTheEventBeforeReview(reversedDates: Bool) throws {
        let store = MockEventKitStore()
        let calendar = store.makeTestEventCalendar(calendarIdentifier: "work")
        store.eventCalendarsList = [calendar]
        let event = store.makeTestEvent(calendarItemIdentifier: "item", title: "Daily")
        event.calendar = calendar
        store.events = [event]
        let id = try #require(store.eventIdentifier(for: event))
        let end = event.endDate
        let change = reversedDates ? #""end_date":"2023-01-01T10:00:00Z""# : #""time_zone":"Mars/Olympus""#
        let payload = #"{"event_identifier":"\#(id)","title":"Edit",\#(change)}"#
        let request = ProviderRequest(provider: "eventkit", operation: "update_event", payloadJson: payload)
        let review = try NativeActionReview(payload: payload) { gate in
            EventKitProvider(store: store).scoped(for: request, review: gate)
                .handle(operation: request.operation, payloadJson: payload)
        }
        let error = try #require(review.prepare())
        let explanation = reversedDates ? "start_date must not be after end_date" : "time_zone must be a valid"
        #expect(error.errorJson?.contains(explanation) == true)
        #expect(review.previewJSON == nil)
        #expect(event.title == "Daily")
        #expect(event.endDate == end)
        #expect(store.lastEventSpan == nil)
    }
}
