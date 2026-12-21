@preconcurrency import EventKit
import Foundation

extension EventKitProvider {
    func declineInvitation(payloadJson: String) -> ProviderResponse {
        mutateEvent(payloadJson: payloadJson) { event, _ in
            try store.declineEventInvitation(event)
        }
    }
}
