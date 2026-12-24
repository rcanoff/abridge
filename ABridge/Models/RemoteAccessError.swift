import Foundation

enum RemoteAccessError: LocalizedError, Equatable {
    case unavailable
    case interrupted
    case invalidName
    case alreadyPaired
    case busy
    case notActivated

    var errorDescription: String? {
        switch self {
        case .unavailable: "Remote Access isn’t ready. Check your connection and restart the server."
        case .interrupted: "The invitation expired or the connection changed. Pair again with a new invitation."
        case .invalidName: "Use a device name of 1 to 48 characters on one line."
        case .alreadyPaired: "This agent or device already has a remote connection. Disconnect it first."
        case .busy: "Another device is being paired. Finish or cancel that first."
        case .notActivated:
            "The connector saved its profile, but ABridge couldn't activate it. Check credential storage, "
                + "then remove that profile on the other device and pair again."
        }
    }
}
