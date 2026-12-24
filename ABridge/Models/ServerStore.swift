import Foundation
import Observation

@Observable
@MainActor
final class ServerStore {
    private(set) var runState: ServerRunState = .stopped
    private(set) var lastError: String?
    private(set) var activePort: UInt16?
    private(set) var clients: [ClientHandshake] = []
    private(set) var unavailableMailIDs: Set<String> = []
    private(set) var generation = 0
    /// Also changes for live updates that can replace an authorization without restarting the server.
    private(set) var accessRevision = 0
    private(set) var isStarting = false
    let host = "127.0.0.1"

    private let serverService: any ServerServing
    let approvals: ActionApprovalCenter
    @ObservationIgnored private var desired: ServerLaunchRequest?
    @ObservationIgnored private var worker: Task<Void, Never>?
    @ObservationIgnored private var accessUpdates: [(previous: ServerLaunchRequest, next: ServerLaunchRequest)] = []
    @ObservationIgnored private var hasHandle = false
    @ObservationIgnored weak var tunnels: OpenAITunnelStore?
    @ObservationIgnored var withdrawInvitation: (() -> Void)?

    init(serverService: (any ServerServing)? = nil,
         mailCredentials: any MailCredentialStoring = MailKeychainCredentialStore())
    {
        let approvals = ActionApprovalCenter()
        self.approvals = approvals
        self.serverService = serverService ?? ServerService(mailCredentials: mailCredentials, approvals: approvals)
    }

    func isServing(_ access: BotAccess, accounts: [MailAccount], remote: RemoteAccess?) -> Bool {
        guard let desired, runState == .running, !isStarting, activePort == desired.port,
              desired.accounts == accounts, desired.bots.contains(access)
        else {
            return false
        }
        // A label change is not a change of identity. The grant and this agent's binding
        // must stay valid through every queued update, even if another agent changes.
        let device = remote?.devices.first { $0.botID == access.botId }
        func matches(_ launch: ServerLaunchRequest) -> Bool {
            let other = launch.remote?.devices.first { $0.botID == access.botId }
            return device?.id == other?.id && device?.isPaused == other?.isPaused
                && (device == nil || remote?.host == launch.remote?.host)
        }
        return matches(desired) && accessUpdates.allSatisfy {
            $0.previous.bots.contains(access) && matches($0.previous)
        }
    }

    func refreshStatus() async {
        guard !isStarting else { return }
        let revision = generation
        let state = await serverService.refreshStatus()
        guard revision == generation else { return }
        if case .error = runState, activePort == nil { return }
        runState = state
        if case let .error(message) = state {
            lastError = message
        } else {
            lastError = nil
        }
        if state != .running {
            if activePort != nil {
                generation += 1
                withdrawInvitation?()
            }
            approvals.cancelAll()
            tunnels?.stopAll()
            activePort = nil
            clients = []
        }
    }

    func startServer(
        port: UInt16,
        bots: [BotAccess],
        mailAccounts: [MailAccount] = [],
        usageLoggingEnabled: Bool = true,
        remote: RemoteAccess? = nil,
        forceRestart: Bool = false
    ) async {
        let launch = ServerLaunchRequest(
            port: port, bots: bots, accounts: mailAccounts, logging: usageLoggingEnabled, remote: remote
        )
        if !forceRestart, desired == launch, runState == .running || isStarting {
            await worker?.value
            return
        }
        if !forceRestart, let current = desired, hasHandle, !isStarting, runState == .running,
           current.port == launch.port, current.accounts == launch.accounts
        {
            if current.remote != nil, launch.remote == nil {
                generation += 1
                tunnels?.stopAll()
            }
            desired = launch
            accessRevision += 1
            accessUpdates.append((current, launch))
            if worker == nil {
                worker = Task { await drainAccessUpdates() }
            }
            // Logging has its own live setter. Never replay a queued snapshot over a later toggle.
            if current.logging != launch.logging { await serverService.setUsageLoggingEnabled(launch.logging) }
            await worker?.value
            return
        }
        await apply(launch)
    }

    func stopServer() async {
        await apply(nil)
    }

    /// Do not coalesce a revoke followed by a resume: the earlier session must actually die.
    /// Cold changes can supersede the queue because they retire the whole handle.
    private func drainAccessUpdates() async {
        while let update = accessUpdates.first {
            do {
                try await serverService.updateAccess(update.next)
                if !isStarting { accessUpdates.removeFirst() }
            } catch {
                let stoppingForFailure = !isStarting
                if stoppingForFailure { prepareRestart(nil) }
                let revision = generation
                await reconcile()
                if stoppingForFailure, generation == revision, runState == .stopped { fail(error) }
                return
            }
        }
        if isStarting {
            await reconcile()
        } else {
            finishWorker()
        }
    }

    private func prepareRestart(_ launch: ServerLaunchRequest?) {
        accessUpdates.removeAll()
        approvals.cancelAll()
        tunnels?.stopAll()
        desired = launch
        generation += 1
        accessRevision += 1
        withdrawInvitation?()
        activePort = nil
        clients = []
        lastError = nil
        isStarting = true
        runState = .starting
    }

    /// Only the worker touches the handle. A stop or cold restart takes precedence over
    /// queued policy changes and never publishes a stale completion as a usable endpoint.
    private func apply(_ launch: ServerLaunchRequest?) async {
        prepareRestart(launch)
        if let worker {
            await worker.value
            return
        }
        let task = Task { await reconcile() }
        worker = task
        await task.value
    }

    private func finishWorker() {
        isStarting = false
        worker = nil
        if runState == .running, desired?.remote != nil { tunnels?.restore() }
    }

    private func reconcile() async {
        defer { finishWorker() }
        while true {
            let revision = generation
            do {
                if hasHandle {
                    try await serverService.stop()
                    hasHandle = false
                }
            } catch {
                // A failed stop is a barrier, even if another start arrived.
                fail(error)
                return
            }
            do {
                guard revision == generation else { continue }
                guard let launch = desired else {
                    runState = .stopped
                    return
                }
                try await serverService.start(host: host, request: launch)
                hasHandle = true
                guard revision == generation else { continue }
                if let logging = desired?.logging, logging != launch.logging {
                    await serverService.setUsageLoggingEnabled(logging)
                }
                let state = await serverService.refreshStatus()
                let unavailable = await serverService.unavailableMailAccountIDs()
                guard revision == generation else { continue }
                publish(state, port: launch.port, unavailable: unavailable)
            } catch {
                guard revision == generation else { continue }
                fail(error)
            }
            return
        }
    }

    private func publish(_ state: ServerRunState, port: UInt16, unavailable: Set<String>) {
        runState = state
        if case let .error(message) = state { lastError = message }
        if state == .running {
            unavailableMailIDs = unavailable
            activePort = port
        }
    }

    private func fail(_ error: Error) {
        let message = (error as? ServerOperationError)?.message ?? error.localizedDescription
        runState = .error(message)
        lastError = message
    }

    func openTunnel(for botID: String) async throws -> TunnelSession {
        await worker?.value
        guard desired?.remote != nil, tunnels?.canOpen(botID) == true else { throw TunnelSetupError.unavailable }
        let revision = generation
        let lease = try await serverService.openTunnel(for: botID)
        guard revision == generation, !Task.isCancelled, tunnels?.canOpen(botID) == true else {
            lease.cancel()
            throw TunnelSetupError.unavailable
        }
        return lease
    }

    func remoteStatus(for device: RemoteDevice?) async -> RemoteStatus? {
        // A live policy change can replace a device grant without replacing the listener.
        var currentRevision: Int { device == nil ? generation : accessRevision }
        let revision = currentRevision
        if device != nil { await worker?.value }
        guard revision == currentRevision, !Task.isCancelled, runState == .running, desired?.remote != nil
        else { return nil }
        let peer = device.map { RemotePeer(peerKey: $0.id, botId: $0.botID) }
        let status = await serverService.remoteStatus(peer: peer)
        guard revision == currentRevision, runState == .running, !Task.isCancelled else { return nil }
        return status
    }

    func beginRemotePairing(while isCurrent: () -> Bool) async throws -> any RemotePairingProtocol {
        await worker?.value
        // The user can abandon this sheet and reserve the next invitation while the update drains.
        guard isCurrent() else { throw RemoteAccessError.interrupted }
        guard runState == .running, desired?.remote != nil else { throw RemoteAccessError.unavailable }
        return try await serverService.beginRemotePairing()
    }

    func refreshClients() async {
        guard runState == .running else { return }
        let revision = generation
        let latest = await serverService.recentClientHandshakes()
        guard revision == generation, runState == .running, latest != clients else { return }
        clients = latest
    }

    func clearUsageAuditEntries() async {
        await serverService.clearUsageAuditEntries()
    }

    func setUsageLoggingEnabled(_ enabled: Bool) async {
        desired?.logging = enabled
        await serverService.setUsageLoggingEnabled(enabled)
    }

    func usageLoggingEnabled() async -> Bool {
        await serverService.usageLoggingEnabled()
    }

    func usageAuditEntries() async -> [UsageAuditEntry] {
        await serverService.usageAuditEntries()
    }

    func mailAccountStatuses() async -> [MailAccountStatus] {
        await serverService.mailAccountStatuses()
    }

    func unavailableMailAccountIDs() async -> Set<String> {
        await serverService.unavailableMailAccountIDs()
    }
}
