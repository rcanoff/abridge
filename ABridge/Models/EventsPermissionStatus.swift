import EventKit
import Foundation

enum EventsPermissionStatus: Equatable, CaseIterable {
    case unknown
    case notDetermined
    case authorized
    case writeOnly
    case denied
    case restricted

    var grantsReadAccess: Bool {
        self == .authorized
    }

    var displayName: String {
        switch self {
        case .unknown:
            "Unknown"
        case .notDetermined:
            "Not Determined"
        case .authorized:
            "Authorized"
        case .writeOnly:
            "Write Only"
        case .denied:
            "Denied"
        case .restricted:
            "Restricted"
        }
    }
}

enum EventsPermissionStatusMapper {
    static func map(_ status: EKAuthorizationStatus) -> EventsPermissionStatus {
        switch status {
        case .notDetermined:
            .notDetermined
        case .fullAccess:
            .authorized
        case .writeOnly:
            .writeOnly
        case .denied:
            .denied
        case .restricted:
            .restricted
        @unknown default:
            .unknown
        }
    }
}
