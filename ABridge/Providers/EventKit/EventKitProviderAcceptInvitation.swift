@preconcurrency import EventKit
import Foundation

extension EventKitProvider {
    func acceptInvitation(payloadJson: String) -> ProviderResponse {
        mutateEvent(payloadJson: payloadJson) { event, _ in
            try store.acceptEventInvitation(event)
        }
    }
}
