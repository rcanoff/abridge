import Foundation

struct ServerOperationError: Error, Equatable {
    let message: String
}

actor ServerService: ServerServing {
    private var handle: ServerHandle?
    private var currentSignature: ServerLaunchSignature?
    private var currentBearerToken: String?
    private var hasInitializedLogging = false

    private let providerBridge: AppleProviderBridge
    private var tokenStore: any BearerTokenStoring
    private let mailCredentials: any MailCredentialStoring
    private let mailDataDir: String
    private let fingerprinter = MailSecretsFingerprinter()
    /// Accounts left out of the last start because their Keychain items could not be read.
    private var unavailableMailIdentifiers: Set<String> = []

    init(
        providerBridge: AppleProviderBridge = AppleProviderBridge(),
        tokenStore: any BearerTokenStoring = KeychainService(),
        mailCredentials: any MailCredentialStoring = MailKeychainCredentialStore(),
        mailDataDir: String = MailDataDirectory.path
    ) {
        self.providerBridge = providerBridge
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

    func start(
        host: String,
        port: UInt16,
        enabledCapabilities: [String],
        mailAccounts: [MailAccount],
        usageLoggingEnabled: Bool
    ) async throws {
        if !hasInitializedLogging {
            initLogging()
            hasInitializedLogging = true
        }

        let token = try await loadBearerToken()
        // Secrets stay in this local only until `createServer` has copied them into Rust.
        var launch = ServerLaunchConfig.mailLaunchAccounts(for: mailAccounts, credentials: mailCredentials)
        defer { launch.configs.removeAll() }
        unavailableMailIdentifiers = launch.unavailableIdentifiers
        let signature = ServerLaunchSignature(
            host: host,
            port: port,
            bearerToken: token,
            capabilities: ServerLaunchConfig.capabilities(
                enabledCapabilities,
                usableMailAccounts: launch.configs.count
            ),
            mailAccounts: mailAccounts,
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
                handle = try createServer(config: config, provider: providerBridge)
            } catch let error as CoreError {
                throw ServerOperationError(message: ServerService.userMessage(for: error))
            }
            currentSignature = signature
            currentBearerToken = token
        }

        guard let handle else {
            throw ServerOperationError(message: ServerService.userMessage(for: .StateUnavailable))
        }

        handle.setUsageLoggingEnabled(enabled: usageLoggingEnabled)

        do {
            try startServer(handle: handle)
        } catch let error as CoreError {
            throw ServerOperationError(message: ServerService.userMessage(for: error))
        }
    }

    func stop() async throws {
        guard let handle else { return }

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
        if let handle {
            handle.recordApiKeyRotation()
            try await stop()
        }

        do {
            let token = try tokenStore.rotateBearerToken()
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
        guard let handle else { return [] }
        return handle.usageAuditEntries()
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
