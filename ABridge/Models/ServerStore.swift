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
    private(set) var isStarting = false
    let host = "127.0.0.1"

    private let serverService: any ServerServing
    let approvals: ActionApprovalCenter
    @ObservationIgnored private var desired: ServerLaunchRequest?
    @ObservationIgnored private var worker: Task<Void, Never>?
    @ObservationIgnored private var hasHandle = false
    @ObservationIgnored weak var tunnels: OpenAITunnelStore?

    init(serverService: (any ServerServing)? = nil,
         mailCredentials: any MailCredentialStoring = MailKeychainCredentialStore())
    {
        let approvals = ActionApprovalCenter()
        self.approvals = approvals
        self.serverService = serverService ?? ServerService(mailCredentials: mailCredentials, approvals: approvals)
    }

    func isServing(_ access: BotAccess, accounts: [MailAccount], remote: RemoteAccess?) -> Bool {
        guard let desired, runState == .running, !isStarting, activePort == desired.port else { return false }
        return desired.bots.contains(access) && desired.accounts == accounts && desired.remote == remote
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
        await apply(launch)
    }

    func stopServer() async {
        await apply(nil)
    }

    /// Only the worker touches the handle. While a call is suspended, a newer request replaces
    /// its target, including a stop. A stale completion is never published as a usable endpoint.
    private func apply(_ launch: ServerLaunchRequest?) async {
        approvals.cancelAll()
        tunnels?.stopAll()
        desired = launch
        generation += 1
        activePort = nil
        clients = []
        lastError = nil
        isStarting = true
        runState = .starting
        if let worker {
            await worker.value
            return
        }
        let task = Task { await reconcile() }
        worker = task
        await task.value
    }

    private func reconcile() async {
        defer {
            isStarting = false
            worker = nil
        }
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
            tunnels?.restore()
        }
    }

    private func fail(_ error: Error) {
        let message = (error as? ServerOperationError)?.message ?? error.localizedDescription
        runState = .error(message)
        lastError = message
    }

    func openTunnel(for botID: String) async throws -> TunnelSession {
        guard runState == .running, activePort != nil else { throw TunnelSetupError.unavailable }
        let revision = generation
        let lease = try await serverService.openTunnel(for: botID)
        guard revision == generation, !Task.isCancelled else {
            lease.cancel()
            throw TunnelSetupError.unavailable
        }
        return lease
    }

    func remoteStatus() async -> RemoteStatus? {
        guard runState == .running, desired?.remote != nil else { return nil }
        let revision = generation
        let status = await serverService.remoteStatus()
        return revision == generation ? status : nil
    }

    func beginRemotePairing() async throws -> RemotePairing {
        guard runState == .running, desired?.remote != nil else { throw RemoteAccessError.unavailable }
        let revision = generation
        let session = try await serverService.beginRemotePairing()
        guard revision == generation, !Task.isCancelled else {
            session.cancel()
            throw RemoteAccessError.interrupted
        }
        return session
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
