import Foundation
import Observation

@Observable
@MainActor
final class ServerStore {
    private(set) var runState: ServerRunState = .stopped
    private(set) var lastError: String?
    private(set) var bearerToken: String?
    private(set) var activePort: UInt16?
    private(set) var clients: [ClientHandshake] = []
    private(set) var unavailableMailIDs: Set<String> = []
    private(set) var generation = 0
    private(set) var isStarting = false
    let host = "127.0.0.1"

    private let serverService: any ServerServing
    private let calendarSharingStore: CalendarSharingStore?
    @ObservationIgnored private var pendingTokenStore: (any BearerTokenStoring)?
    @ObservationIgnored private var desired: ServerLaunchRequest?
    @ObservationIgnored private var worker: Task<Void, Never>?
    @ObservationIgnored private var rotationPending = false
    @ObservationIgnored private var hasHandle = false

    init(serverService: any ServerServing = ServerService(), calendarSharingStore: CalendarSharingStore? = nil) {
        self.calendarSharingStore = calendarSharingStore
        self.serverService = serverService
    }

    func reconfigureTokenStore(useKeychain: Bool) async {
        pendingTokenStore = BearerTokenStoreFactory.make(useKeychain: useKeychain)
        await apply(runState == .running ? desired : nil)
    }

    func refreshStatus() async {
        guard !isStarting else { return }
        let revision = generation
        let state = await serverService.refreshStatus()
        guard revision == generation else { return }
        if case .stopped = state, case .error = runState { return }
        runState = state
        if case let .error(message) = state {
            lastError = message
        } else {
            lastError = nil
        }
        if state != .running {
            activePort = nil
            clients = []
        }
    }

    func refreshBearerToken() async {
        guard !isStarting else { return }
        let revision = generation
        do {
            let token = if runState == .running {
                await serverService.activeBearerToken()
            } else {
                try await serverService.loadBearerToken()
            }
            guard revision == generation else { return }
            bearerToken = token
        } catch {
            guard revision == generation else { return }
            lastError = (error as? ServerOperationError)?.message ?? error.localizedDescription
        }
    }

    func startServer(
        port: UInt16,
        enabledCapabilities: [String],
        mailAccounts: [MailAccount] = [],
        usageLoggingEnabled: Bool = true
    ) async {
        let launch = ServerLaunchRequest(port: port, capabilities: enabledCapabilities, accounts: mailAccounts,
                                         calendarScope: calendarSharingStore?.sharedIdentifiersByKind ?? [:],
                                         logging: usageLoggingEnabled)
        if desired == launch, runState == .running || isStarting {
            await worker?.value
            return
        }
        await apply(launch)
    }

    func stopServer() async {
        await apply(nil)
    }

    func restartServer(
        port: UInt16,
        enabledCapabilities: [String],
        mailAccounts: [MailAccount] = [],
        usageLoggingEnabled: Bool = true
    ) async {
        await apply(ServerLaunchRequest(port: port, capabilities: enabledCapabilities, accounts: mailAccounts,
                                        calendarScope: calendarSharingStore?.sharedIdentifiersByKind ?? [:],
                                        logging: usageLoggingEnabled))
    }

    func resetBearerToken(
        port: UInt16,
        enabledCapabilities: [String],
        mailAccounts: [MailAccount] = [],
        restartIfRunning: Bool,
        usageLoggingEnabled: Bool = true
    ) async {
        let restart = restartIfRunning && (runState == .running || (isStarting && desired != nil))
        rotationPending = true
        let launch = ServerLaunchRequest(port: port, capabilities: enabledCapabilities, accounts: mailAccounts,
                                         calendarScope: calendarSharingStore?.sharedIdentifiersByKind ?? [:],
                                         logging: usageLoggingEnabled)
        await apply(restart ? launch : nil)
    }

    /// Only the worker touches the handle. While a call is suspended, a newer request replaces
    /// its target, including a stop. A stale completion is never published as a usable endpoint.
    private func apply(_ launch: ServerLaunchRequest?) async {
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
                try await retireHandle()
            } catch {
                // A failed credential change or stop is a barrier, even if another start arrived.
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
                let state = await serverService.refreshStatus()
                let token = await serverService.activeBearerToken()
                let unavailable = await serverService.unavailableMailAccountIDs()
                guard revision == generation else { continue }
                runState = state
                if case let .error(message) = state { lastError = message }
                if state == .running {
                    unavailableMailIDs = unavailable
                    activePort = launch.port
                    bearerToken = token
                }
            } catch {
                guard revision == generation else { continue }
                fail(error)
            }
            return
        }
    }

    private func fail(_ error: Error) {
        let message = (error as? ServerOperationError)?.message ?? error.localizedDescription
        runState = .error(message)
        lastError = message
    }

    private func retireHandle() async throws {
        if let pendingTokenStore {
            await serverService.replaceTokenStore(pendingTokenStore)
            self.pendingTokenStore = nil
        }
        if rotationPending {
            rotationPending = false
            bearerToken = try await serverService.resetBearerToken()
        } else if hasHandle {
            try await serverService.stop()
        }
        hasHandle = false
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
