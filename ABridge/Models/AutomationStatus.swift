import CoreServices
import Foundation

/// Whether macOS lets ABridge send Apple events to one app (Automation consent is per target app).
enum AutomationStatus: Equatable {
    case granted
    case denied
    case notDetermined
    case unknown

    var isDenied: Bool {
        self == .denied
    }

    var displayName: String {
        switch self {
        case .granted:
            "Granted"
        case .denied:
            "Denied"
        case .notDetermined:
            "Not determined"
        case .unknown:
            "App not running"
        }
    }
}

enum AutomationStatusMapper {
    static func map(_ status: OSStatus) -> AutomationStatus {
        switch status {
        case noErr:
            .granted
        case OSStatus(errAEEventNotPermitted):
            .denied
        case OSStatus(errAEEventWouldRequireUserConsent):
            .notDetermined
        case OSStatus(procNotFound):
            .unknown
        default:
            .unknown
        }
    }
}
