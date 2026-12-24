@testable import ABridge
import EventKit
import Foundation
import Testing

@MainActor
struct InvitationActionReviewTests {
    private func preparedReview(_ operation: String) throws -> (NativeActionReview, MockEventKitStore) {
        let store = MockEventKitStore()
        store.eventCalendarsList = [store.makeTestEventCalendar(calendarIdentifier: "cal-invite", title: "Work")]
        let event = store.makeTestEvent(
            calendarItemIdentifier: "evt-invite-1",
            calendarIdentifier: "cal-invite",
            title: "Team sync"
        )
        store.attachMockCurrentUserAttendee(to: event, status: .pending)
        store.events = [event]

        let payload = #"{"event_identifier":"evt-evt-invite-1"}"#
        let request = ProviderRequest(provider: "eventkit", operation: operation, payloadJson: payload,
                                      reminderListIds: [], calendarIds: ["cal-invite"])
        let provider = EventKitProvider(store: store)
        let review = try NativeActionReview(payload: payload) { gate in
            provider.scoped(for: request, review: gate).handle(operation: request.operation, payloadJson: payload)
        }
        try #require(review.prepare() == nil)
        return (review, store)
    }

    private func responses(in store: MockEventKitStore) -> [String: Set<String>] {
        [
            "accept_invitation": store.acceptedInvitationEventIDs,
            "decline_invitation": store.declinedInvitationEventIDs,
            "tentative_invitation": store.tentativeInvitationEventIDs,
        ].filter { $0.value.isEmpty == false }
    }

    private func status(in store: MockEventKitStore) throws -> EKParticipantStatus {
        let event = try #require(store.events.first)
        return try #require(EventKitMockParticipantSupport.currentUserAttendee(on: event)).participantStatus
    }

    private func expectUnanswered(
        _ store: MockEventKitStore,
        sourceLocation: SourceLocation = #_sourceLocation
    ) throws {
        #expect(store.invitationAttempts == 0, sourceLocation: sourceLocation)
        #expect(responses(in: store).isEmpty, sourceLocation: sourceLocation)
        #expect(try status(in: store) == .pending, sourceLocation: sourceLocation)
        #expect(store.lastEventSpan == nil, "The event must not be saved", sourceLocation: sourceLocation)
    }

    @Test(arguments: ["accept_invitation", "decline_invitation", "tentative_invitation"])
    func deniedReviewShowsTheEventAndLeavesTheInvitationUnanswered(operation: String) throws {
        let (review, store) = try preparedReview(operation)

        // Denial abandons the review, so execute is never called.
        #expect(review.previewJSON?.contains("Team sync") == true)
        try expectUnanswered(store)
    }

    @Test(arguments: ["accept_invitation", "decline_invitation", "tentative_invitation"])
    func cancellationAtLiveAuthorizationLeavesTheInvitationUnanswered(operation: String) throws {
        let (review, store) = try preparedReview(operation)
        var claims = 0

        let response = review.execute {
            claims += 1
            return false
        }

        #expect(response == nil)
        #expect(claims == 1)
        try expectUnanswered(store)
    }

    @Test(arguments: zip(
        ["accept_invitation", "decline_invitation", "tentative_invitation"],
        [EKParticipantStatus.accepted, .declined, .tentative]
    ))
    func approvalSendsOnlyTheReviewedResponseOnce(operation: String, expected: EKParticipantStatus) throws {
        let (review, store) = try preparedReview(operation)
        var claims = 0
        let authorize: @MainActor () -> Bool = {
            claims += 1
            return true
        }

        let response = review.execute(ifAuthorized: authorize)

        #expect(response?.ok == true)
        #expect(claims == 1)
        #expect(store.invitationAttempts == 1)
        #expect(responses(in: store) == [operation: ["evt-invite-1"]])
        #expect(try status(in: store) == expected)
        #expect(store.lastEventSpan == .thisEvent)

        // Cleared so that a repeated save would be visible.
        store.lastEventSpan = nil
        let repeated = review.execute(ifAuthorized: authorize)

        #expect(repeated == nil)
        #expect(claims == 1)
        #expect(store.invitationAttempts == 1)
        #expect(responses(in: store) == [operation: ["evt-invite-1"]])
        #expect(try status(in: store) == expected)
        #expect(store.lastEventSpan == nil)
    }
}
