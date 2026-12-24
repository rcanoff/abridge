@testable import ABridge
import Foundation
import Testing

@Suite("OpenAI tunnel access gates", .timeLimit(.minutes(1)))
@MainActor
struct OpenAITunnelGateTests {
    enum Drift: CaseIterable { case remoteOff, experimentsOff, rotated, paired, pairing, replacedID }

    private let bot: BotProfile
    private let other: BotProfile
    private let fixture: TunnelFixture
    private var store: OpenAITunnelStore {
        fixture.store
    }

    init() throws {
        bot = try BotStore.newProfile(name: "Chief", client: "custom")
        other = try BotStore.newProfile(name: "Copy", client: "dot", copying: bot)
        fixture = try TunnelFixture(bot, other)
    }

    @Test(arguments: [Drift.remoteOff, .experimentsOff])
    func optingOutDeniesSetupAndResumeButStillAllowsPause(drift: Drift) async throws {
        await fixture.startServer()
        try fixture.connect(bot, TunnelFixture.firstID)
        store.resume(bot.id)
        let attempt = try store.beginSetup(for: other)
        try apply(drift)
        #expect(!store.canOpen(bot.id))
        #expect(!store.isSettingUp(other.id))
        #expect(throws: TunnelSetupError.remoteOff) { try store.saveID(TunnelFixture.secondID, attempt: attempt) }
        #expect(throws: TunnelSetupError.remoteOff) { try store.beginSetup(for: other) }
        store.pause(bot.id)
        store.resume(bot.id)
        #expect(store.record(for: bot.id)?.mode == .paused)
    }

    @Test
    func aStoppedServerAllowsEditingADraftButNotResuming() throws {
        try fixture.connect(bot, TunnelFixture.firstID)
        store.resume(bot.id)
        #expect(store.record(for: bot.id)?.mode == .prepared)
    }

    @Test
    func aPausedOrPendingComputerReservesOnlyItsOwnAgent() async throws {
        await fixture.startServer()
        let device = try fixture.pair(bot)
        try fixture.bots.setPaused(true, for: device)
        fixture.bots.pairing = RemoteEnrollment(bot: other, generation: fixture.server.generation)
        for profile in [bot, other] {
            #expect(throws: TunnelSetupError.occupied) { try store.beginSetup(for: profile) }
        }
        fixture.bots.pairing = nil
        try fixture.connect(other, TunnelFixture.secondID)
        store.resume(other.id)
        #expect(store.canOpen(other.id))
    }

    @Test
    func aStaleFormCannotWriteToTheNextAttempt() throws {
        let stale = try store.beginSetup(for: bot)
        #expect(throws: TunnelSetupError.occupied) { try store.beginSetup(for: bot) }
        store.endSetup(stale)
        let current = try store.beginSetup(for: bot)
        store.endSetup(stale)
        #expect(store.isSettingUp(bot.id))
        #expect(throws: TunnelSetupError.expired) { try store.saveID(TunnelFixture.firstID, attempt: stale) }
        try store.saveID(TunnelFixture.firstID, attempt: current)
        #expect(throws: TunnelSetupError.occupied) { try store.saveID(TunnelFixture.secondID, attempt: current) }
        let opened = fixture.vaults.opened
        #expect(throws: TunnelSetupError.expired) { try store.saveKey(TunnelFixture.key(), attempt: stale) }
        try store.disconnect(bot.id)
        #expect(!store.isSettingUp(bot.id))
        #expect(throws: TunnelSetupError.expired) { try store.saveKey(TunnelFixture.key(), attempt: current) }
        #expect(fixture.vaults.opened == opened)
    }

    @Test
    func duplicatedAgentsPauseAndDisconnectIndependently() async throws {
        await fixture.startServer()
        try fixture.connect(bot, TunnelFixture.firstID)
        #expect(store.record(for: other.id) == nil)
        try fixture.connect(other, TunnelFixture.secondID)
        store.resume(bot.id)
        store.resume(other.id)
        store.pause(bot.id)
        #expect(store.canOpen(other.id))
        try store.disconnect(bot.id)
        #expect(store.canOpen(other.id))
        #expect(try fixture.vaults.storage(other.id, TunnelFixture.secondID).loadBearerToken() != nil)
        fixture.settings.openAITunnels[bot.id] = OpenAITunnel(id: TunnelFixture.secondID, issued: bot.issued)
        #expect(!store.canOpen(other.id))
    }

    @Test
    func restoreStaysOffWhileDisabledAndKeepsARunningClient() async throws {
        fixture.settings.openAITunnels[bot.id] = OpenAITunnel(
            id: TunnelFixture.firstID, issued: bot.issued, mode: .active
        )
        fixture.settings.remoteAccessEnabled = false
        await fixture.startServer()
        store.restore()
        store.restore()
        #expect(store.status(for: bot.id) == .stopped)
        #expect(fixture.vaults.opened == 0)
        #expect(AppSettings(defaults: fixture.defaults).openAITunnels[bot.id]?.mode == .active)

        // A full restart restores the saved mode from inside the server's own start.
        fixture.settings.remoteAccessEnabled = true
        await fixture.service.holdOpens()
        await fixture.server.stopServer()
        await fixture.startServer()
        for await _ in fixture.service.opened { break }
        store.restore()
        store.restore()
        // No key is stored, so the surviving run ends before it can launch a helper.
        let lease = try #require(await fixture.service.release())
        for await _ in lease.cancelled {}
        #expect(store.status(for: bot.id) == .keychain)
        #expect(fixture.vaults.opened == 1)

        // Another agent's edit must not retry a tunnel that needs attention. The user can.
        store.restore()
        #expect(store.status(for: bot.id) == .keychain)
        store.resume(bot.id)
        #expect(store.status(for: bot.id) == .starting)
        store.stopAll()
    }

    @Test
    func aHeldLeaseSurvivesAnotherAgentsChangeButNotTheGlobalSwitch() async throws {
        // No key is stored, so a lease the store accepts ends as `.keychain` without a helper.
        fixture.settings.openAITunnels[bot.id] = OpenAITunnel(
            id: TunnelFixture.firstID, issued: bot.issued, mode: .active
        )
        await fixture.service.holdOpens()
        try await fixture.startServer(bots: [fixture.access(other)])
        for await _ in fixture.service.opened { break }
        var revoked = other
        revoked.token = nil
        try fixture.bots.replace([bot, revoked])
        await fixture.startServer()
        let kept = try #require(await fixture.service.release())
        for await _ in kept.cancelled {}
        #expect(store.status(for: bot.id) == .keychain)
        #expect(fixture.vaults.opened == 1)

        store.resume(bot.id)
        for await _ in fixture.service.opened { break }
        fixture.settings.remoteAccessEnabled = false
        await fixture.startServer()
        #expect(store.status(for: bot.id) == .stopped)
        #expect(await !fixture.service.remoteEnabled)
        fixture.settings.remoteAccessEnabled = true
        await fixture.startServer()
        for await _ in fixture.service.opened { break }
        let stale = try #require(await fixture.service.release())
        for await _ in stale.cancelled {}
        #expect(store.status(for: bot.id) == .starting)
        #expect(fixture.vaults.opened == 1)
        #expect(await fixture.service.starts == 1)
        store.stopAll()
        _ = await fixture.service.release()
    }

    @Test(arguments: Drift.allCases)
    func driftWhileOpeningDiscardsTheLeaseBeforeReadingTheKey(drift: Drift) async throws {
        await fixture.startServer()
        await fixture.service.holdOpens()
        try fixture.connect(bot, TunnelFixture.firstID)
        store.resume(bot.id)
        for await _ in fixture.service.opened { break }
        let opened = fixture.vaults.opened
        try apply(drift)
        let lease = try #require(await fixture.service.release())
        for await _ in lease.cancelled {}
        #expect(store.status(for: bot.id) == .stopped)
        #expect(store.record(for: bot.id)?.mode == .active)
        #expect(fixture.vaults.opened == opened)
    }

    @Test
    func aLateCompletionNeverStopsTheNewerRun() async throws {
        await fixture.startServer()
        await fixture.service.holdOpens()
        try fixture.connect(bot, TunnelFixture.firstID)
        store.resume(bot.id)
        for await _ in fixture.service.opened { break }
        store.resume(bot.id)
        for await _ in fixture.service.opened { break }
        let old = try #require(await fixture.service.release())
        for await _ in old.cancelled {}
        #expect(store.status(for: bot.id) == .starting)
        store.stopAll()
        #expect(store.record(for: bot.id)?.mode == .active)
        let current = try #require(await fixture.service.release())
        for await _ in current.cancelled {}
    }

    @Test
    func anOldIssuanceCannotOpenOrBeSetUp() async {
        await fixture.startServer()
        fixture.settings.openAITunnels[bot.id] = OpenAITunnel(
            id: TunnelFixture.firstID, issued: .distantPast, mode: .active
        )
        #expect(!store.canOpen(bot.id))
        store.resume(bot.id)
        #expect(store.status(for: bot.id) == .stopped)
        var stale = other
        stale.issued = .distantPast
        #expect(throws: TunnelSetupError.unavailable) { try store.beginSetup(for: stale) }
    }

    @Test
    func retryingAFailedRemovalLeavesThePairedComputerAlone() throws {
        try fixture.connect(bot, TunnelFixture.firstID)
        fixture.vaults.locked = true
        #expect(throws: TunnelSetupError.keychain) { try store.disconnect(bot.id) }
        let device = try fixture.pair(bot)
        store.restore()
        #expect(store.removalFailed)
        #expect(store.isRemoving(bot.id))
        #expect(fixture.bots.device(for: bot.id) == device)
        fixture.vaults.locked = false
        store.restore()
        #expect(!store.removalFailed)
        #expect(!store.isRemoving(bot.id))
        #expect(fixture.bots.device(for: bot.id) == device)
    }

    private func apply(_ drift: Drift) throws {
        switch drift {
        case .remoteOff: fixture.settings.remoteAccessEnabled = false
        case .experimentsOff: fixture.settings.experimentalFeaturesEnabled = false
        case .rotated: try fixture.bots.replace([BotStore.renew(bot), other])
        case .paired: _ = try fixture.pair(bot)
        case .pairing: fixture.bots.pairing = RemoteEnrollment(bot: bot, generation: 0)
        case .replacedID:
            fixture.settings.openAITunnels[bot.id] = OpenAITunnel(
                id: TunnelFixture.secondID, issued: bot.issued, mode: .active
            )
        }
    }
}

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

    func remoteStatus() -> RemoteStatus? {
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
