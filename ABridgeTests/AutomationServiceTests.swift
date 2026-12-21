@testable import ABridge
import CoreServices
import Foundation
import Testing

@Suite("AutomationService")
struct AutomationServiceTests {
    @Test
    @MainActor
    func currentStatusDoesNotSendConsentEvent() {
        let events = CallCounter()
        let service = AutomationService(
            determinePermission: { OSStatus(errAEEventWouldRequireUserConsent) },
            sendConsentEvent: { events.increment() },
            launchAppIfNeeded: {}
        )

        #expect(service.currentStatus() == .notDetermined)
        #expect(events.value == 0)
    }

    @Test
    @MainActor
    func requestAccessLaunchesAppSendsEventThenReadsStatus() async throws {
        let events = CallCounter()
        let launches = CallCounter()
        let service = AutomationService(
            determinePermission: { events.value == 1 ? noErr : OSStatus(errAEEventWouldRequireUserConsent) },
            sendConsentEvent: { events.increment() },
            launchAppIfNeeded: { launches.increment() }
        )

        let status = try await service.requestAccess()

        #expect(status == .granted)
        #expect(launches.value == 1)
        #expect(events.value == 1)
    }

    @Test
    @MainActor
    func requestAccessReportsDenialAfterEvent() async throws {
        let service = AutomationService(
            determinePermission: { OSStatus(errAEEventNotPermitted) },
            sendConsentEvent: {},
            launchAppIfNeeded: {}
        )

        #expect(try await service.requestAccess() == .denied)
    }

    @Test
    @MainActor
    func requestAccessPropagatesLaunchFailure() async {
        let events = CallCounter()
        let service = AutomationService(
            determinePermission: { noErr },
            sendConsentEvent: { events.increment() },
            launchAppIfNeeded: { throw StubFailure() }
        )

        await #expect(throws: StubFailure.self) {
            try await service.requestAccess()
        }
        #expect(events.value == 0)
    }

    @Test
    @MainActor
    func requestAccessPropagatesEventFailure() async {
        let service = AutomationService(
            determinePermission: { noErr },
            sendConsentEvent: { throw StubFailure() },
            launchAppIfNeeded: {}
        )

        await #expect(throws: StubFailure.self) {
            try await service.requestAccess()
        }
    }

    @Test
    func targetsNameTheScriptedApps() {
        #expect(AutomationTarget.notes.bundleIdentifier == "com.apple.Notes")
        #expect(AutomationTarget.notes.consentScript == "Application('Notes').accounts.length")
        #expect(AutomationTarget.messages.bundleIdentifier == "com.apple.MobileSMS")
        #expect(AutomationTarget.messages.consentScript == "Application('com.apple.MobileSMS').accounts.length")
    }
}

private struct StubFailure: Error, Equatable {}

private final class CallCounter: @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0

    func increment() {
        lock.lock()
        count += 1
        lock.unlock()
    }

    var value: Int {
        lock.lock()
        defer { lock.unlock() }
        return count
    }
}
