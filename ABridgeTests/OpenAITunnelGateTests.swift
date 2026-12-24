@testable import ABridge
import Foundation
import Testing

@Suite("OpenAI tunnel access gates", .timeLimit(.minutes(1)))
@MainActor
struct OpenAITunnelGateTests {
    enum Drift: CaseIterable { case remoteOff, experimentsOff, rotated, revoked, deleted, paired, pairing, replacedID }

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

    @Test(arguments: [false, true], [false, true])
    func aServerRestartRetiresTheOpenSetupButKeepsASavedID(stopping: Bool, savedID: Bool) async throws {
        let context = await setupContext()
        let settings = context.settings
        context.setUpTunnel(.connect, for: bot)
        let presented = try #require(context.activeSetup)
        let stale = try settings.tunnels.beginSetup(for: bot)
        if savedID { try settings.tunnels.saveID(TunnelFixture.firstID, attempt: stale) }
        #expect(context.activeSetup == presented)

        if stopping {
            await settings.toggleServer()
            #expect(context.activeSetup == nil)
            await settings.toggleServer()
        } else {
            await settings.restartServer()
        }
        // The server is ready again and nothing cleared the old presentation, yet it stays retired.
        #expect(context.remoteReady)
        #expect(context.workspace.tunnelSetup == presented)
        #expect(context.activeSetup == nil)
        #expect(throws: TunnelSetupError.expired) {
            try settings.tunnels.saveID(TunnelFixture.secondID, attempt: stale)
        }

        context.setUpTunnel(.connect, for: bot)
        #expect(context.activeSetup != nil)
        let current = try settings.tunnels.beginSetup(for: bot)
        #expect(settings.tunnels.record(for: bot.id)?.id == (savedID ? TunnelFixture.firstID : nil))
        #expect(throws: TunnelSetupError.expired) {
            try settings.tunnels.saveID(TunnelFixture.secondID, attempt: stale)
        }
        if !savedID { try settings.tunnels.saveID(TunnelFixture.firstID, attempt: current) }
        #expect(settings.tunnels.record(for: bot.id)?.mode == .draft)
    }

    @Test
    func anOpenSetupSurvivesAnAccessRefreshButNotAnUnreadyServer() async {
        let context = await setupContext()
        context.setUpTunnel(.connect, for: bot)
        let generation = fixture.server.generation
        await context.settings.refreshBotAccess()
        #expect(context.activeSetup != nil)
        fixture.settings.mcpPort += 1
        #expect(fixture.server.generation == generation)
        #expect(context.activeSetup == nil)
    }

    /// Uses the settings store's own tunnels, so these tests save only draft IDs and never a key.
    private func setupContext() async -> BotContext {
        fixture.settings.mcpEnabled = true
        let settings = TestStores.settingsStore(
            appSettings: fixture.settings, serverStore: fixture.server, bots: fixture.bots
        )
        await settings.refreshBotAccess()
        return BotContext(
            settings: settings, app: TestStores.appStore(),
            calendars: CalendarSharingStore(defaults: fixture.defaults) { _ in [] }, workspace: BotWorkspace()
        )
    }

    private func apply(_ drift: Drift) throws {
        switch drift {
        case .remoteOff: fixture.settings.remoteAccessEnabled = false
        case .experimentsOff: fixture.settings.experimentalFeaturesEnabled = false
        case .rotated: try fixture.bots.replace([BotStore.renew(bot), other])
        case .deleted: try fixture.bots.replace([other])
        case .revoked:
            var revoked = bot
            revoked.token = nil
            try fixture.bots.replace([revoked, other])
        case .paired: _ = try fixture.pair(bot)
        case .pairing: fixture.bots.pairing = RemoteEnrollment(bot: bot, generation: 0)
        case .replacedID:
            fixture.settings.openAITunnels[bot.id] = OpenAITunnel(
                id: TunnelFixture.secondID, issued: bot.issued, mode: .active
            )
        }
    }
}

extension OpenAITunnelGateTests {
    @Test
    func dotSetupWaitsForBothOptInsThenReturnsToTheSameAgent() async {
        let context = await setupContext()
        await context.settings.applyRemoteAccessChange(false)
        fixture.settings.experimentalFeaturesEnabled = false
        context.choose(other)
        context.beginRemoteSetup(for: other)

        #expect(context.settings.selectedTab == .permissions)
        #expect(!fixture.settings.experimentalFeaturesEnabled)
        fixture.settings.experimentalFeaturesEnabled = true
        context.continueRemoteSetup()
        #expect(context.settings.selectedTab == .mcp)
        #expect(!fixture.settings.remoteAccessEnabled)

        await context.settings.applyRemoteAccessChange(true)
        #expect(context.activeSetup == nil)
        context.continueRemoteSetup()
        #expect(context.settings.selectedTab == .overview)
        #expect(context.activeSetup?.botID == other.id)
        #expect(context.selected?.permissions == other.permissions)
        #expect(context.returningAgent == nil)
    }

    @Test
    func aPausedServerKeepsTheDraftButDoesNotReopenTheOldForm() async throws {
        let context = await setupContext()
        context.choose(other)
        context.beginRemoteSetup(for: other)
        let initial = try #require(context.activeSetup)
        let tunnels = context.settings.tunnels
        let attempt = try tunnels.beginSetup(for: other)
        try tunnels.saveID(TunnelFixture.firstID, attempt: attempt)
        await context.settings.toggleServer()
        context.beginRemoteSetup(for: other)
        #expect(context.settings.selectedTab == .mcp)
        #expect(context.settings.isPaused)
        #expect(context.activeSetup == nil)

        await context.settings.toggleServer()
        context.continueRemoteSetup()
        #expect(context.activeSetup?.botID == other.id)
        #expect(context.activeSetup?.generation != initial.generation)
        #expect(tunnels.record(for: other.id)?.id == TunnelFixture.firstID)
        #expect(throws: TunnelSetupError.expired) { try tunnels.saveID(TunnelFixture.secondID, attempt: attempt) }
    }

    @Test(arguments: [Drift.rotated, .revoked, .deleted, .paired, .pairing])
    func aSettingsReturnCannotFollowAnUnavailableAgent(drift: Drift) async throws {
        let context = await setupContext()
        fixture.settings.remoteAccessEnabled = false
        context.beginRemoteSetup(for: bot)
        #expect(context.returningAgent?.id == bot.id)
        try apply(drift)
        fixture.settings.remoteAccessEnabled = true
        context.continueRemoteSetup()
        fixture.bots.pairing = nil
        #expect(context.returningAgent == nil)
        context.continueRemoteSetup()
        #expect(context.settings.selectedTab == .mcp)
        #expect(context.activeSetup == nil)
    }

    @Test
    func leavingSetupCannotRedirectAnotherAgentOrReopenAPausedTunnel() async {
        let context = await setupContext()
        context.choose(other)
        await context.settings.applyRemoteAccessChange(false)
        context.beginRemoteSetup(for: other)
        context.choose(bot)
        await context.settings.applyRemoteAccessChange(true)
        context.continueRemoteSetup()
        #expect(context.selected?.id == bot.id)
        #expect(context.workspace.tab == .permissions)
        #expect(context.activeSetup == nil)

        fixture.settings.openAITunnels[other.id] = OpenAITunnel(
            id: TunnelFixture.firstID, issued: other.issued, mode: .paused
        )
        context.choose(other)
        context.beginRemoteSetup(for: other)
        #expect(context.workspace.tab == .connection)
        #expect(context.activeSetup == nil)
        #expect(context.settings.tunnels.record(for: other.id)?.mode == .paused)
    }
}
