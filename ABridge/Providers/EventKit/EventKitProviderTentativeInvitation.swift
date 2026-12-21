@preconcurrency import EventKit
import Foundation

extension EventKitProvider {
    func tentativeInvitation(payloadJson: String) -> ProviderResponse {
        mutateEvent(payloadJson: payloadJson) { event, _ in
            try store.tentativeEventInvitation(event)
        }
    }
}
