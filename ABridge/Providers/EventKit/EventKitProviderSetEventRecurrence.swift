@preconcurrency import EventKit
import Foundation

extension EventKitProvider {
    func setEventRecurrence(payloadJson: String) -> ProviderResponse {
        mutateEvent(payloadJson: payloadJson) { event, dictionary in
            let rules = SchemaTrustedPayload.requiredArray(dictionary, "recurrence_rules")
            event.recurrenceRules = try EventKitDeserialization.recurrenceRules(from: rules) ?? []
        }
    }
}
