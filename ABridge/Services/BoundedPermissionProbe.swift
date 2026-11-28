import CoreServices
import Dispatch
import Synchronization

/// Runs a permission check that may never return off the calling thread and waits for it at most
/// `deadline`. `AEDeterminePermissionToAutomateTarget` can wait on a semaphore forever for some
/// running targets (Messages), even without asking the user.
///
/// At most one check runs at a time, so a stuck check holds one thread rather than one per call.
/// While it runs, calls answer with the last known result. A check that finishes after its
/// deadline still records its result for the next call.
final class BoundedPermissionProbe: Sendable {
    private struct State {
        var isProbing = false
        var lastResult: OSStatus?
    }

    private let determine: @Sendable () -> OSStatus
    private let deadline: Duration
    private let state = Mutex(State())

    init(deadline: Duration, determine: @escaping @Sendable () -> OSStatus) {
        self.deadline = deadline
        self.determine = determine
    }

    /// The check's answer, or the last known one when it is still running or misses the deadline.
    /// Nil when no check has ever finished.
    func currentResult() -> OSStatus? {
        let startsProbe = state.withLock { state in
            guard !state.isProbing else { return false }
            state.isProbing = true
            return true
        }
        guard startsProbe else { return lastResult }

        let finished = DispatchSemaphore(value: 0)
        DispatchQueue.global(qos: .userInitiated).async { [self] in
            let result = determine()
            state.withLock { state in
                state.lastResult = result
                state.isProbing = false
            }
            finished.signal()
        }
        _ = finished.wait(timeout: .now() + Self.dispatchInterval(deadline))
        return lastResult
    }

    private var lastResult: OSStatus? {
        state.withLock { $0.lastResult }
    }

    private static func dispatchInterval(_ duration: Duration) -> DispatchTimeInterval {
        let (seconds, attoseconds) = duration.components
        return .nanoseconds(Int(seconds) * 1_000_000_000 + Int(attoseconds / 1_000_000_000))
    }
}
