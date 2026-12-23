@testable import ABridge
import Foundation

actor MockServerService: ServerServing {
    var refreshResult: ServerRunState = .stopped
    var startError: ServerOperationError?
    var stopError: ServerOperationError?

    private var startEnteredYield: (() -> Void)?
    private var startProceedContinuation: CheckedContinuation<Void, Never>?

    private(set) var startCallCount = 0
    private(set) var stopCallCount = 0
    private(set) var lastStartHost: String?
    private(set) var lastStartPort: UInt16?
    private(set) var lastEnabledCapabilities: [String]?
    private(set) var lastMailAccounts: [MailAccount]?
    private(set) var activeBots: [BotAccess] = []
    private(set) var activeRemote: RemoteAccess?
    private var stopEntered: AsyncStream<Void>.Continuation?
    private var allowStop: CheckedContinuation<Void, Never>?
    var mailAccountStatusesResult: [MailAccountStatus] = []
    var unavailableMailAccountIDsResult: Set<String> = []
    private(set) var lastStartUsageLoggingEnabled: Bool?
    private(set) var usageLoggingEnabledState = true
    private(set) var setUsageLoggingEnabledCallCount = 0
    private(set) var usageAuditEntriesResult: [UsageAuditEntry] = []

    func refreshStatus() async -> ServerRunState {
        refreshResult
    }

    func start(host: String, request: ServerLaunchRequest) async throws {
        startCallCount += 1
        lastStartHost = host
        lastStartPort = request.port
        lastEnabledCapabilities = BotPolicy.capabilities(for: request.bots)
        lastMailAccounts = request.accounts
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
        activeBots = request.bots
        activeRemote = request.remote
        refreshResult = .running
    }

    func stop() async throws {
        stopCallCount += 1
        if let stopEntered {
            stopEntered.yield(())
            stopEntered.finish()
            self.stopEntered = nil
            await withCheckedContinuation { allowStop = $0 }
        }
        refreshResult = .stopped
        activeBots = []
        activeRemote = nil

        if let stopError {
            throw stopError
        }
    }

    func openTunnel(for _: String) throws -> TunnelSession {
        throw TunnelSetupError.unavailable
    }

    func remoteStatus() -> RemoteStatus? {
        activeRemote == nil ? nil : .ready
    }

    func beginRemotePairing() throws -> RemotePairing {
        throw RemoteAccessError.unavailable
    }

    func holdStop() -> AsyncStream<Void> {
        AsyncStream { stopEntered = $0 }
    }

    func resumeStop() {
        allowStop?.resume()
        allowStop = nil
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
