import Foundation

enum TunnelStatus: Equatable {
    case stopped, starting, online, offline, rejected, notFound, keychain, failed

    var needsAttention: Bool {
        switch self {
        case .rejected, .notFound, .keychain, .failed: true
        case .stopped, .starting, .online, .offline: false
        }
    }
}

private struct TunnelHealthDetails: Decodable {
    let lastSuccess: String?
    let lastAccepted: String?
    let lastFailure: String?
    let inProgress: Int?
    let consecutiveFailures: Int?
    let httpStatus: Int?

    enum CodingKeys: String, CodingKey {
        case lastSuccess = "last_success"
        case lastAccepted = "last_accepted"
        case lastFailure = "last_failure"
        case inProgress = "in_progress"
        case consecutiveFailures = "consecutive_failures"
        case httpStatus = "http_status"
    }
}

/// The helper can report `ready` before its first authenticated poll. Only a successful
/// poll proves OpenAI accepted the key; only an accepted reply completes the guide test.
struct TunnelHealth: Decodable {
    private struct Component: Decodable {
        let status: String
        let details: TunnelHealthDetails?
    }

    private let live: Bool
    private let ready: Bool
    private let components: [String: Component]

    var status: TunnelStatus {
        guard let control = components["control-plane"], let poll = control.details else { return .starting }
        if (poll.consecutiveFailures ?? 0) > 0 {
            return switch poll.httpStatus {
            case 401, 403: .rejected
            case 404: .notFound
            default: .offline
            }
        }
        guard poll.lastSuccess != nil else { return .starting }
        return live && ready && control.status == "ok" ? .online : .offline
    }

    enum Delivery { case pending, accepted, unconfirmed }

    /// Health is aggregate. If any delivery failed after the request, we need a fresh
    /// test: neither that failure nor a later acceptance can be tied to a specific reply.
    func delivery(requestMicros: UInt64) -> Delivery {
        guard requestMicros > 0, status == .online,
              let delivery = components["response-delivery"]?.details, delivery.inProgress == 0
        else { return .pending }
        let request = Date(timeIntervalSince1970: Double(requestMicros) / 1_000_000)
        if let failure = delivery.lastFailure {
            guard let failed = try? Date(failure, strategy: .iso8601), failed < request else { return .unconfirmed }
        }
        guard let stamp = delivery.lastAccepted, let accepted = try? Date(stamp, strategy: .iso8601),
              accepted >= request else { return .pending }
        return .accepted
    }
}
