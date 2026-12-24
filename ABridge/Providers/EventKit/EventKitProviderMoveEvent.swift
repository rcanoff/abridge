@preconcurrency import EventKit
import Foundation

extension EventKitProvider {
    func moveEvent(payloadJson: String) -> ProviderResponse {
        mutateEvent(payloadJson: payloadJson) { event, dictionary in
            try moveEvent(event, toCalendar: SchemaTrustedPayload.requiredString(dictionary, "calendar_identifier"))
        }
    }

    func moveEvent(_ event: EKEvent, toCalendar identifier: String) throws {
        let destination = review == nil ? store.eventCalendars().first(where: { $0.calendarIdentifier == identifier })
            : review?.eventDestination
        guard let calendar = destination, calendar.calendarIdentifier == identifier else {
            throw EventKitProviderError.invalidArguments("Unknown calendar_identifier: \(identifier)")
        }
        event.calendar = calendar
    }
}
