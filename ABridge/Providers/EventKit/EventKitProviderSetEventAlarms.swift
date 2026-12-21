@preconcurrency import EventKit
import Foundation

extension EventKitProvider {
    func setEventAlarms(payloadJson: String) -> ProviderResponse {
        mutateEvent(payloadJson: payloadJson) { event, dictionary in
            let alarms = SchemaTrustedPayload.requiredArray(dictionary, "alarms")
            event.alarms = try EventKitDeserialization.alarms(from: alarms) ?? []
        }
    }
}
