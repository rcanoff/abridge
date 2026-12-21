@testable import ABridge
import Foundation

actor MockServerService: ServerServing {
    var refreshResult: ServerRunState = .stopped
    var bearerTokenResult = "mock-bearer-token"
    var loadBearerTokenError: ServerOperationError?
    var startError: ServerOperationError?
    var stopError: ServerOperationError?
    var resetBearerTokenError: ServerOperationError?

    private var startEnteredYield: (() -> Void)?
    private var startProceedContinuation: CheckedContinuation<Void, Never>?

    private(set) var startCallCount = 0
    private(set) var stopCallCount = 0
    private(set) var lastStartHost: String?
    private(set) var lastStartPort: UInt16?
    private(set) var lastEnabledCapabilities: [String]?
    private(set) var lastMailAccounts: [MailAccount]?
    private(set) var lastCalendarScope: [CalendarSharingKind: Set<String>] = [:]
    private var rotationEntered: AsyncStream<Void>.Continuation?
    private var allowRotation: CheckedContinuation<Void, Never>?
    var mailAccountStatusesResult: [MailAccountStatus] = []
    var unavailableMailAccountIDsResult: Set<String> = []
    private(set) var lastStartUsageLoggingEnabled: Bool?
    private(set) var activeBearerToken: String?
    private(set) var usageLoggingEnabledState = true
    private(set) var setUsageLoggingEnabledCallCount = 0
    private(set) var recordApiKeyRotationCallCount = 0
    private(set) var usageAuditEntriesResult: [UsageAuditEntry] = []

    func refreshStatus() async -> ServerRunState {
        refreshResult
    }

    func loadBearerToken() async throws -> String {
        if let loadBearerTokenError {
            throw loadBearerTokenError
        }
        return bearerTokenResult
    }

    func activeBearerToken() async -> String? {
        activeBearerToken
    }

    func start(host: String, request: ServerLaunchRequest) async throws {
        startCallCount += 1
        lastStartHost = host
        lastStartPort = request.port
        lastEnabledCapabilities = request.capabilities
        lastMailAccounts = request.accounts
        lastCalendarScope = request.calendarScope
        lastStartUsageLoggingEnabled = request.logging

        if let startError {
            throw startError
        }

        if let startEnteredYield {
            startEnteredYield()
            self.startEnteredYield = nil
            await withCheckedContinuation { startProceedContinuation = $0 }
        }

        usageLoggingEnabledState = request.logging
        activeBearerToken = bearerTokenResult
        refreshResult = .running
    }

    func stop() async throws {
        stopCallCount += 1
        refreshResult = .stopped
        activeBearerToken = nil

        if let stopError {
            throw stopError
        }
    }

    func holdRotation() -> AsyncStream<Void> {
        AsyncStream { rotationEntered = $0 }
    }

    func resumeRotation() {
        allowRotation?.resume()
        allowRotation = nil
    }

    func resetBearerToken() async throws -> String {
        if let rotationEntered {
            rotationEntered.yield(())
            rotationEntered.finish()
            self.rotationEntered = nil
            await withCheckedContinuation { allowRotation = $0 }
        }
        if let resetBearerTokenError {
            throw resetBearerTokenError
        }

        if refreshResult == .running {
            recordApiKeyRotationCallCount += 1
            try await stop()
        }
        bearerTokenResult = "rotated-\(bearerTokenResult)"
        activeBearerToken = bearerTokenResult
        return bearerTokenResult
    }

    func setUsageLoggingEnabled(_ enabled: Bool) async {
        setUsageLoggingEnabledCallCount += 1
        usageLoggingEnabledState = enabled
    }

    func usageLoggingEnabled() async -> Bool {
        usageLoggingEnabledState
    }

    func usageAuditEntries() async -> [UsageAuditEntry] {
        usageAuditEntriesResult
    }

    func recentClientHandshakes() async -> [ClientHandshake] {
        []
    }

    func clearUsageAuditEntries() async {
        usageAuditEntriesResult.removeAll()
    }

    func mailAccountStatuses() async -> [MailAccountStatus] {
        mailAccountStatusesResult
    }

    func unavailableMailAccountIDs() async -> Set<String> {
        unavailableMailAccountIDsResult
    }

    func setMailAccountStatusesResult(_ statuses: [MailAccountStatus]) {
        mailAccountStatusesResult = statuses
    }

    func replaceTokenStore(_: any BearerTokenStoring) async {}

    func setUsageAuditEntriesResult(_ entries: [UsageAuditEntry]) {
        usageAuditEntriesResult = entries
    }

    func setRefreshResult(_ result: ServerRunState) {
        refreshResult = result
    }

    func setStartError(_ error: ServerOperationError?) {
        startError = error
    }

    func setStopError(_ error: ServerOperationError?) {
        stopError = error
    }

    func setResetBearerTokenError(_ error: ServerOperationError?) {
        resetBearerTokenError = error
    }

    func setBearerTokenResult(_ token: String) {
        bearerTokenResult = token
    }

    func enableStartHold() -> AsyncStream<Void> {
        AsyncStream { continuation in
            startEnteredYield = { continuation.yield(()) }
        }
    }

    func releaseHeldStart() {
        startProceedContinuation?.resume()
        startProceedContinuation = nil
    }
}
