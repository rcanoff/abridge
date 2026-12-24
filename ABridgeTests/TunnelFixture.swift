@testable import ABridge
import Foundation
import Testing

/// Isolated settings, in-memory keys and a server whose leases never reach a helper.
@MainActor
final class TunnelFixture {
    static let firstID = "tunnel_1234567890abcdef1234567890abcdef"
    static let secondID = "tunnel_abcdef1234567890abcdef1234567890"

    let defaults: UserDefaults
    let settings: AppSettings
    let bots: BotStore
    let service = TunnelService()
    let server: ServerStore
    let vaults = TunnelVaults()
    let store: OpenAITunnelStore
    private let domain = UUID().uuidString

    init(_ profiles: BotProfile...) throws {
        defaults = try #require(UserDefaults(suiteName: domain))
        settings = AppSettings(defaults: defaults)
        settings.experimentalFeaturesEnabled = true
        settings.remoteAccessEnabled = true
        bots = BotStore(profiles: profiles)
        server = ServerStore(serverService: service)
        store = OpenAITunnelStore(settings: settings, bots: bots, server: server) { [vaults] botID, tunnelID in
            vaults.open(botID, tunnelID)
        }
        server.tunnels = store
    }

    deinit {
        UserDefaults.standard.removePersistentDomain(forName: domain)
    }

    static func key() -> String {
        "sk-proj-" + UUID().uuidString
    }

    func access(_ bot: BotProfile) throws -> BotAccess {
        try BotAccess(botId: bot.id, bearerToken: #require(bot.token), toolNames: [], reminderListIds: nil,
                      calendarIds: nil, mailAccountTools: [:])
    }

    func startServer(bots access: [BotAccess] = []) async {
        let enabled = settings.experimentalFeaturesEnabled && settings.remoteAccessEnabled
        await server.startServer(
            port: settings.mcpPort, bots: access, remote: enabled ? bots.remote ?? RemoteAccess() : nil
        )
    }

    func connect(_ bot: BotProfile, _ id: String) throws {
        let attempt = try store.beginSetup(for: bot)
        defer { store.endSetup(attempt) }
        try store.saveID(id, attempt: attempt)
        try store.saveKey(Self.key(), attempt: attempt)
    }

    func pair(_ bot: BotProfile) throws -> RemoteDevice {
        let device = RemoteDevice(id: String(repeating: "a", count: 64), name: "Laptop", botID: bot.id)
        try bots.addRemoteDevice(device, host: RemoteHost(secret: Data(repeating: 3, count: 64), regionId: 7))
        return device
    }
}

actor TunnelService: ServerServing {
    nonisolated let opened: AsyncStream<Void>
    private let opening: AsyncStream<Void>.Continuation
    private var state = ServerRunState.stopped
    private(set) var remoteEnabled = false
    private(set) var starts = 0
    private var holding = false
    private var pending: [CheckedContinuation<TestLease, Never>] = []

    init() {
        (opened, opening) = AsyncStream.makeStream()
    }

    func holdOpens() {
        holding = true
    }

    /// Completes the oldest held request.
    func release() -> TestLease? {
        guard !pending.isEmpty else { return nil }
        let lease = TestLease()
        pending.removeFirst().resume(returning: lease)
        return lease
    }

    func openTunnel(for _: String) async throws -> TunnelSession {
        guard state == .running, remoteEnabled, holding else { throw TunnelSetupError.unavailable }
        let lease: TestLease = await withCheckedContinuation {
            pending.append($0)
            opening.yield()
        }
        return lease
    }

    func start(host _: String, request: ServerLaunchRequest) {
        starts += 1
        state = .running
        remoteEnabled = request.remote != nil
    }

    func updateAccess(_ request: ServerLaunchRequest) async throws {
        guard state == .running else { throw TunnelSetupError.unavailable }
        remoteEnabled = request.remote != nil
    }

    func stop() {
        state = .stopped
        remoteEnabled = false
    }

    func refreshStatus() -> ServerRunState {
        state
    }

    func beginRemotePairing() throws -> any RemotePairingProtocol {
        throw RemoteAccessError.unavailable
    }

    func remoteStatus(peer _: RemotePeer?) -> RemoteStatus? {
        remoteEnabled ? .ready : nil
    }

    func setUsageLoggingEnabled(_: Bool) {}
    func usageLoggingEnabled() -> Bool {
        true
    }

    func usageAuditEntries() -> [UsageAuditEntry] {
        []
    }

    func recentClientHandshakes() -> [ClientHandshake] {
        []
    }

    func clearUsageAuditEntries() {}
    func mailAccountStatuses() -> [MailAccountStatus] {
        []
    }

    func unavailableMailAccountIDs() -> Set<String> {
        []
    }
}
