import Foundation

struct ServerOperationError: Error, Equatable {
    let message: String
}

actor ServerService: ServerServing {
    private var handle: ServerHandle?
    private var currentSignature: ServerLaunchSignature?
    private var currentBearerToken: String?
    private var hasInitializedLogging = false
    private var activity = ActivityHistory()

    private var tokenStore: any BearerTokenStoring
    private let mailCredentials: any MailCredentialStoring
    private let mailDataDir: String
    private let fingerprinter = MailSecretsFingerprinter()
    /// Accounts left out of the last start because their Keychain items could not be read.
    private var unavailableMailIdentifiers: Set<String> = []

    init(
        tokenStore: any BearerTokenStoring = KeychainService(),
        mailCredentials: any MailCredentialStoring = MailKeychainCredentialStore(),
        mailDataDir: String = MailDataDirectory.path
    ) {
        self.tokenStore = tokenStore
        self.mailCredentials = mailCredentials
        self.mailDataDir = mailDataDir
    }

    func replaceTokenStore(_ store: any BearerTokenStoring) async {
        tokenStore = store
        currentBearerToken = nil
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

    func loadBearerToken() async throws -> String {
        do {
            return try tokenStore.loadOrCreateBearerToken()
        } catch let error as KeychainError {
            throw ServerOperationError(message: "Failed to load bearer token: \(error.message)")
        } catch let error as FileBearerTokenError {
            throw ServerOperationError(message: "Failed to load bearer token: \(error.message)")
        }
    }

    func activeBearerToken() async -> String? {
        currentBearerToken
    }

    func start(host: String, request: ServerLaunchRequest) async throws {
        if !hasInitializedLogging {
            initLogging()
            hasInitializedLogging = true
        }

        let token = try await loadBearerToken()
        // Secrets stay in this local only until `createServer` has copied them into Rust.
        var launch = ServerLaunchConfig.mailLaunchAccounts(for: request.accounts, credentials: mailCredentials)
        defer { launch.configs.removeAll() }
        unavailableMailIdentifiers = launch.unavailableIdentifiers
        let signature = ServerLaunchSignature(
            host: host,
            port: request.port,
            bearerToken: token,
            capabilities: ServerLaunchConfig.capabilities(
                request.capabilities,
                usableMailAccounts: launch.configs.count
            ),
            mailAccounts: request.accounts,
            mailSecretsFingerprint: fingerprinter.fingerprint(launch.configs)
        )

        if handle != nil, currentSignature != signature {
            try await stop()
        }

        if handle == nil {
            let providerBridge = await MainActor.run {
                AppleProviderBridge(eventKitProvider: LiveEventKitEnvironment.provider(sharing: request.calendarScope))
            }
            let config = ServerLaunchConfig.makeServerConfig(
                signature: signature,
                // MCP clients see the app's marketing version as serverInfo.version.
                appVersion: Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "",
                mailAccounts: launch.configs,
                mailDataDir: mailDataDir
            )
            do {
                handle = try createServer(config: config, provider: providerBridge)
            } catch let error as CoreError {
                throw ServerOperationError(message: ServerService.userMessage(for: error))
            }
            currentSignature = signature
        }

        guard let handle else {
            throw ServerOperationError(message: ServerService.userMessage(for: .StateUnavailable))
        }

        try bind(handle, token: token, logging: request.logging)
    }

    private func bind(_ handle: ServerHandle, token: String, logging: Bool) throws {
        handle.setUsageLoggingEnabled(enabled: logging)
        do {
            try startServer(handle: handle)
            currentBearerToken = token
        } catch let error as CoreError {
            activity.archive(handle.usageAuditEntries())
            self.handle = nil
            currentSignature = nil
            currentBearerToken = nil
            throw ServerOperationError(message: ServerService.userMessage(for: error))
        }
    }

    func stop() async throws {
        guard let handle else { return }
        try retire(handle)
        activity.archive(handle.usageAuditEntries())
    }

    private func retire(_ handle: ServerHandle) throws {
        do {
            try stopServer(handle: handle)
        } catch let error as CoreError {
            throw ServerOperationError(message: ServerService.userMessage(for: error))
        }

        self.handle = nil
        currentSignature = nil
        currentBearerToken = nil
    }

    func resetBearerToken() async throws -> String {
        let previous = handle
        if let previous { try retire(previous) }
        var succeeded = false
        defer {
            if let previous {
                previous.recordApiKeyRotation(success: succeeded)
                activity.archive(previous.usageAuditEntries())
            }
        }

        do {
            let token = try tokenStore.rotateBearerToken()
            succeeded = true
            currentBearerToken = token
            return token
        } catch let error as KeychainError {
            throw ServerOperationError(message: "Failed to reset bearer token: \(error.message)")
        } catch let error as FileBearerTokenError {
            throw ServerOperationError(message: "Failed to reset bearer token: \(error.message)")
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
        }
    }
}
