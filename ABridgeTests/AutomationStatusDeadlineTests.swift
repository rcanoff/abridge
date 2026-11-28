@testable import ABridge
import CoreServices
import Foundation
import Testing

/// `AEDeterminePermissionToAutomateTarget` can block for good (it does for Messages while it runs),
/// so `AutomationService.currentStatus()` waits for it only until a deadline.
@Suite("AutomationService status deadline")
struct AutomationStatusDeadlineTests {
    @Test
    @MainActor
    func stuckCheckIsUnknownAfterTheDeadline() {
        let determiner = BlockingDeterminer(results: [noErr])
        defer { determiner.releaseAll() }
        let service = makeService(determiner, deadline: .milliseconds(50))

        #expect(service.currentStatus() == .unknown)
        #expect(!service.currentStatus().isDenied)
    }

    @Test
    @MainActor
    func stuckCheckStartsNoSecondCheckAndLaterCallsAnswerAtOnce() async {
        let determiner = BlockingDeterminer(results: [noErr, noErr])
        defer { determiner.releaseAll() }
        let service = makeService(determiner, deadline: .milliseconds(300))

        #expect(service.currentStatus() == .unknown)
        let clock = ContinuousClock()
        let start = clock.now
        #expect(service.currentStatus() == .unknown)
        #expect(clock.now - start < .milliseconds(200))

        #expect(await waitUntil { determiner.callCount == 1 })
        #expect(service.currentStatus() == .unknown)
        #expect(determiner.callCount == 1)
    }

    @Test
    @MainActor
    func lateAnswerIsPickedUpByTheNextCall() async {
        let determiner = BlockingDeterminer(results: [noErr, OSStatus(errAEEventNotPermitted)])
        defer { determiner.releaseAll() }
        let service = makeService(determiner, deadline: .milliseconds(50))

        #expect(service.currentStatus() == .unknown)
        determiner.release(call: 0)

        // The first check answers granted after its deadline; the second stays stuck, so the
        // answer seen here is the late first one.
        #expect(await waitUntil { service.currentStatus() == .granted })
        #expect(determiner.callCount == 2)
    }

    @Test
    @MainActor
    func quickCheckAnswersWithinTheDeadline() {
        let service = AutomationService(
            determinePermission: { OSStatus(errAEEventNotPermitted) },
            sendConsentEvent: {},
            launchAppIfNeeded: {},
            statusDeadline: .seconds(5)
        )

        #expect(service.currentStatus() == .denied)
    }

    @MainActor
    private func makeService(_ determiner: BlockingDeterminer, deadline: Duration) -> AutomationService {
        AutomationService(
            determinePermission: { determiner.determine() },
            sendConsentEvent: {},
            launchAppIfNeeded: {},
            statusDeadline: deadline
        )
    }

    @MainActor
    private func waitUntil(_ condition: @MainActor () -> Bool) async -> Bool {
        for _ in 0 ..< 300 {
            if condition() {
                return true
            }
            try? await Task.sleep(for: .milliseconds(10))
        }
        return condition()
    }
}

/// A permission check whose calls each wait until the test releases them, then answer in order.
private final class BlockingDeterminer: @unchecked Sendable {
    private let lock = NSLock()
    private var calls = 0
    private let results: [OSStatus]
    private let gates: [DispatchSemaphore]

    init(results: [OSStatus]) {
        self.results = results
        gates = results.map { _ in DispatchSemaphore(value: 0) }
    }

    var callCount: Int {
        lock.withLock { calls }
    }

    func determine() -> OSStatus {
        let index = lock.withLock {
            let index = min(calls, results.count - 1)
            calls += 1
            return index
        }
        gates[index].wait()
        return results[index]
    }

    func release(call index: Int) {
        gates[index].signal()
    }

    /// Lets every waiting check return, so no test leaves a thread blocked.
    func releaseAll() {
        for gate in gates {
            gate.signal()
        }
    }
}
