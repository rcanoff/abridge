import Foundation

struct ServerOperationError: LocalizedError, Equatable {
    let message: String

    var errorDescription: String? {
        message
    }
}

actor ServerService: ServerServing {
    private var handle: ServerHandle?
    private var currentSignature: ServerLaunchSignature?
    private var hasInitializedLogging = false
    private var activity = ActivityHistory()
    private var remoteSetupFailed = false

    private let mailCredentials: any MailCredentialStoring
    private let approvals: ActionApprovalCenter?
    private let mailDataDir: String
    private let fingerprinter = MailSecretsFingerprinter()
    /// Accounts left out of the last start because their Keychain items could not be read.
    private var unavailableMailIdentifiers: Set<String> = []

    init(
        mailCredentials: any MailCredentialStoring = MailKeychainCredentialStore(),
        mailDataDir: String = MailDataDirectory.path,
        approvals: ActionApprovalCenter? = nil
    ) {
        self.mailCredentials = mailCredentials
        self.mailDataDir = mailDataDir
        self.approvals = approvals
    }

    func refreshStatus() async -> ServerRunState {
        guard let handle else {
            return .stopped
        }

        let status = serverStatus(handle: handle)

        if let error = status.lastError, !error.isEmpty {
            return .error(error)
        }

        return status.running ? .running : .stopped
    }

    func start(host: String, request: ServerLaunchRequest) async throws {
        if !hasInitializedLogging {
            initLogging()
            hasInitializedLogging = true
        }

        // Secrets stay in this local only until `createServer` has copied them into Rust.
        var launch = ServerLaunchConfig.mailLaunchAccounts(for: request.accounts, credentials: mailCredentials)
        defer { launch.configs.removeAll() }
        unavailableMailIdentifiers = launch.unavailableIdentifiers
        let signature = ServerLaunchSignature(
            host: host,
            port: request.port,
            bots: launch.restrictingMail(in: request.bots),
            mailAccounts: request.accounts,
            mailSecretsFingerprint: fingerprinter.fingerprint(launch.configs)
        )

        if handle != nil, currentSignature != signature {
            try await stop()
        }

        if handle == nil {
            let config = ServerLaunchConfig.makeServerConfig(
                signature: signature,
                // MCP clients see the app's marketing version as serverInfo.version.
                appVersion: Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "",
                mailAccounts: launch.configs,
                mailDataDir: mailDataDir
            )
            do {
                let bridge = AppleProviderBridge(approvals: approvals)
                handle = try createServerWithApprovals(config: config, provider: bridge, owner: bridge)
            } catch let error as CoreError {
                throw ServerOperationError(message: ServerService.userMessage(for: error))
            }
            currentSignature = signature
        }

        guard let handle else {
            throw ServerOperationError(message: ServerService.userMessage(for: .StateUnavailable))
        }

        try bind(handle, logging: request.logging)
        if let remote = request.remote {
            do {
                try handle.enableRemote(host: remote.host, peers: remote.peers)
            } catch {
                // A failed remote configuration must never make authenticated localhost unavailable.
                remoteSetupFailed = true
            }
        }
    }

    func updateAccess(_ request: ServerLaunchRequest) throws {
        guard let handle, var signature = currentSignature,
              signature.port == request.port, signature.mailAccounts == request.accounts
        else {
            throw ServerOperationError(message: ServerService.userMessage(for: .StateUnavailable))
        }
        // The running mail accounts (including any omitted at launch) have not changed.
        // Reuse their exact scope without reading passwords or starting new sync workers.
        let available = Set(request.accounts.map(\.identifier)).subtracting(unavailableMailIdentifiers)
        let bots = MailLaunchAccounts.restrictingMail(in: request.bots, available: available)
        let guards = ServerLaunchConfig.mailGuards(for: bots)
        do {
            try handle.updateAccess(update: LiveAccess(
                bots: bots,
                enabledCapabilities: BotPolicy.capabilities(for: bots),
                writableMail: Array(guards.writable),
                sendableMail: Array(guards.sendable),
                remoteEnabled: request.remote != nil,
                host: request.remote?.host,
                peers: request.remote?.peers ?? []
            ))
        } catch let error as CoreError {
            throw ServerOperationError(message: Self.userMessage(for: error))
        }
        signature.bots = bots
        currentSignature = signature
        remoteSetupFailed = false
    }

    func openTunnel(for botID: String) throws -> TunnelSession {
        guard let handle, !Task.isCancelled else { throw TunnelSetupError.unavailable }
        return try handle.openTunnel(botId: botID)
    }

    func remoteStatus(peer: RemotePeer?) -> RemoteStatus? {
        remoteSetupFailed ? .unavailable : handle?.remoteStatus(peer: peer)
    }

    func beginRemotePairing() throws -> any RemotePairingProtocol {
        guard !Task.isCancelled else { throw RemoteAccessError.interrupted }
        guard let handle, !remoteSetupFailed else { throw RemoteAccessError.unavailable }
        do {
            return try handle.beginRemotePairing()
        } catch {
            throw RemoteAccessError.unavailable
        }
    }

    private func bind(_ handle: ServerHandle, logging: Bool) throws {
        handle.setUsageLoggingEnabled(enabled: logging)
        do {
            try startServer(handle: handle)
        } catch let error as CoreError {
            activity.archive(handle.usageAuditEntries())
            self.handle = nil
            currentSignature = nil
            throw ServerOperationError(message: ServerService.userMessage(for: error))
        }
    }

    func stop() async throws {
        guard let handle else { return }
        // Even a failed stop must release the old credential snapshot and its Rust handle.
        defer {
            remoteSetupFailed = false
            activity.archive(handle.usageAuditEntries())
            self.handle = nil
            currentSignature = nil
        }
        do {
            try stopServer(handle: handle)
        } catch let error as CoreError {
            throw ServerOperationError(message: ServerService.userMessage(for: error))
        }
    }

    func setUsageLoggingEnabled(_ enabled: Bool) async {
        handle?.setUsageLoggingEnabled(enabled: enabled)
    }

    func usageLoggingEnabled() async -> Bool {
        guard let handle else { return true }
        return handle.usageLoggingEnabled()
    }

    func usageAuditEntries() async -> [UsageAuditEntry] {
        activity.including(handle?.usageAuditEntries() ?? [])
    }

    func clearUsageAuditEntries() async {
        activity.clear()
        handle?.clearUsageAuditEntries()
    }

    func recentClientHandshakes() async -> [ClientHandshake] {
        handle?.recentClientHandshakes() ?? []
    }

    func mailAccountStatuses() async -> [MailAccountStatus] {
        guard let handle else { return [] }
        return handle.mailAccountStatuses()
    }

    func unavailableMailAccountIDs() async -> Set<String> {
        unavailableMailIdentifiers
    }
}

extension ServerService {
    static func userMessage(for error: CoreError) -> String {
        switch error {
        case let .InvalidConfig(message):
            "Invalid server configuration: \(message)"
        case .AlreadyRunning:
            "Server is already running."
        case .StateUnavailable:
            "Server state is unavailable."
        case let .BindFailed(message):
            "Failed to bind server: \(message)"
        case let .RuntimeFailed(message):
            "Server error: \(message)"
        case .StartCancelled:
            "Server start was cancelled."
        case let .StorageFailed(message):
            "Mail storage error: \(message)"
        case let .ResourceListFailed(message):
            message
        }
    }
}
