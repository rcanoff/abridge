import Foundation

/// Full Disk Access is one system-wide grant. ABridge reads it by probing the protected stores it reads.
enum FullDiskAccessStatus: Equatable {
    case granted
    case notGranted
    /// None of the probed stores exists yet, so the grant can't be read.
    case notSetUp
    case unknown

    var grantsAccess: Bool {
        self == .granted
    }

    var displayName: String {
        switch self {
        case .granted:
            "Granted"
        case .notGranted:
            "Not granted"
        case .notSetUp:
            "Open Notes or Messages once to check"
        case .unknown:
            "Unknown"
        }
    }
}

enum ProtectedStoreProbeOutcome: Equatable, Sendable {
    case opened
    case posixError(Int32)
}

enum FullDiskAccessStatusMapper {
    static func map(_ outcome: ProtectedStoreProbeOutcome) -> FullDiskAccessStatus {
        switch outcome {
        case .opened:
            .granted
        case let .posixError(code) where code == ENOENT:
            .notSetUp
        case let .posixError(code) where code == EPERM || code == EACCES:
            .notGranted
        case .posixError:
            .unknown
        }
    }

    /// One grant covers every store: a store that opens proves it, a permission error disproves it,
    /// and missing stores say nothing.
    static func map(_ outcomes: [ProtectedStoreProbeOutcome]) -> FullDiskAccessStatus {
        let statuses = outcomes.map { outcome in Self.map(outcome) }
        if statuses.contains(.granted) {
            return .granted
        }
        if statuses.contains(.notGranted) {
            return .notGranted
        }
        if statuses.isEmpty || statuses.contains(.unknown) {
            return .unknown
        }
        return .notSetUp
    }
}
