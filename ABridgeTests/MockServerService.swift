@testable import ABridge
import Foundation
import Synchronization

/// Exercise the MainActor reentrancy points without making any network calls.
final class PairingTestSession: RemotePairingProtocol {
    typealias Step = @MainActor @Sendable () async throws -> Void

    private let peer: String
    private let host: RemoteHost
    private let onApprove: Step
    private let onFinish: Step
    private let cancelled = Mutex(false)

    var isCancelled: Bool {
        cancelled.withLock { $0 }
    }

    init(peer: String, host: RemoteHost, onApprove: @escaping Step = {}, onFinish: @escaping Step = {}) {
        self.peer = peer
        self.host = host
        self.onApprove = onApprove
        self.onFinish = onFinish
    }

    func approve(peerKey _: String) async throws -> RemoteHost {
        try await onApprove()
        return host
    }

    func finish() async throws {
        try await onFinish()
    }

    func cancel() {
        cancelled.withLock { $0 = true }
    }

    func snapshot() -> RemotePairingStatus {
        RemotePairingStatus(invitation: nil, peerKey: isCancelled ? nil : peer, failed: isCancelled)
    }
}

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
    private(set) var remoteTransitions: [Bool] = []
    private var accessError: ServerOperationError?
    private var accessEntered: AsyncStream<Void>.Continuation?
    private var allowUpdate: CheckedContinuation<Void, Never>?
    private var stopEntered: AsyncStream<Void>.Continuation?
    private var allowStop: CheckedContinuation<Void, Never>?
    var mailAccountStatusesResult: [MailAccountStatus] = []
    var unavailableMailAccountIDsResult: Set<String> = []
    private(set) var lastStartUsageLoggingEnabled: Bool?
    private(set) var usageLoggingEnabledState = true
    private(set) var setUsageLoggingEnabledCallCount = 0
    private(set) var usageAuditEntriesResult: [UsageAuditEntry] = []
    private var pairings: [(session: PairingTestSession, onBegin: PairingTestSession.Step)] = []
    private var statusEntered: AsyncStream<Void>.Continuation?
    private var allowStatus: CheckedContinuation<Void, Never>?
    private var verifiedPeer: RemotePeer?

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

    func holdAccessUpdate() -> AsyncStream<Void> {
        AsyncStream { accessEntered = $0 }
    }

    func resumeAccessUpdate() {
        allowUpdate?.resume()
        allowUpdate = nil
    }

    func failAccessUpdate() {
        accessError = ServerOperationError(message: "access update failed")
    }

    func updateAccess(_ request: ServerLaunchRequest) async throws {
        if let accessEntered {
            accessEntered.yield(())
            accessEntered.finish()
            self.accessEntered = nil
            await withCheckedContinuation { allowUpdate = $0 }
        }
        if let accessError { throw accessError }
        activeRemote = request.remote
        activeBots = request.bots
        lastEnabledCapabilities = BotPolicy.capabilities(for: request.bots)
        remoteTransitions.append(request.remote != nil)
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

    func holdVerifiedStatus(for peer: RemotePeer) -> AsyncStream<Void> {
        verifiedPeer = peer
        return AsyncStream { statusEntered = $0 }
    }

    func releaseStatus() {
        allowStatus?.resume()
        allowStatus = nil
    }

    func remoteStatus(peer: RemotePeer?) async -> RemoteStatus? {
        guard activeRemote != nil else { return nil }
        guard let peer, peer == verifiedPeer else { return .ready }
        if let statusEntered {
            statusEntered.yield(())
            statusEntered.finish()
            self.statusEntered = nil
            await withCheckedContinuation { allowStatus = $0 }
        }
        return .verified
    }

    func beginRemotePairing() async throws -> any RemotePairingProtocol {
        guard !pairings.isEmpty else { throw RemoteAccessError.unavailable }
        let next = pairings.removeFirst()
        try await next.onBegin()
        return next.session
    }

    /// `onBegin` runs while the store waits for its invitation.
    func queuePairing(_ session: PairingTestSession, onBegin: @escaping PairingTestSession.Step = {}) {
        pairings.append((session, onBegin))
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
