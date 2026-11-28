@testable import ABridge
import CoreServices
import Testing

@Suite("AutomationStatus")
struct AutomationStatusTests {
    @Test
    func mapNoErrorIsGranted() {
        let status = AutomationStatusMapper.map(noErr)
        #expect(status == .granted)
        #expect(status.isDenied == false)
    }

    @Test
    func mapEventNotPermittedIsDenied() {
        let status = AutomationStatusMapper.map(OSStatus(errAEEventNotPermitted))
        #expect(status == .denied)
        #expect(status.isDenied)
        #expect(status.displayName == "Denied")
    }

    @Test
    func mapWouldRequireUserConsentIsNotDetermined() {
        let status = AutomationStatusMapper.map(OSStatus(errAEEventWouldRequireUserConsent))
        #expect(status == .notDetermined)
        #expect(status.displayName == "Not determined")
    }

    @Test
    func mapProcessNotFoundIsUnknown() {
        let status = AutomationStatusMapper.map(OSStatus(procNotFound))
        #expect(status == .unknown)
        #expect(status.displayName == "App not running")
    }

    @Test
    func mapUnexpectedStatusIsUnknown() {
        #expect(AutomationStatusMapper.map(-1) == .unknown)
    }
}
