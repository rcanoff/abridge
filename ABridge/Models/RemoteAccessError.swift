import Foundation

enum RemoteAccessError: LocalizedError, Equatable {
    case unavailable
    case interrupted
    case invalidName
    case alreadyPaired
    case notActivated

    var errorDescription: String? {
        switch self {
        case .unavailable: "Remote Access isn’t ready. Check your connection and restart the server."
        case .interrupted: "The invitation expired or the connection changed. Pair again with a new invitation."
        case .invalidName: "Use a device name of 1 to 48 characters on one line."
        case .alreadyPaired: "This device is already paired. Revoke its existing pairing first."
        case .notActivated:
            "The connector saved its profile, but ABridge couldn't activate it. Check credential storage, "
                + "then remove that profile on the other device and pair again."
        }
    }
}
