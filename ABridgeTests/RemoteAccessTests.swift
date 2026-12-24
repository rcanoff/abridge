@testable import ABridge
import Foundation
import Testing

@MainActor
struct RemoteAccessTests {
    let defaults: UserDefaults
    let suite: String
    let storage = MockBearerTokenStore()
    let host = RemoteHost(secret: Data(repeating: 3, count: 64), regionId: 7)
    let service = MockServerService()

    init() throws {
        let name = "RemoteAccessTests.\(UUID().uuidString)"
        defaults = try #require(UserDefaults(suiteName: name))
        suite = name
    }

    func open() -> BotStore {
        BotStore(settings: AppSettings(defaults: defaults), calendars: nil, storage: storage)
    }

    func device(_ key: String, _ bot: BotProfile) -> RemoteDevice {
        RemoteDevice(id: String(repeating: key, count: 64), name: "Device \(key)", botID: bot.id)
    }

    @Test
    func grokOpensAnUnsentPublicPromptWithoutPairingCredentials() throws {
        let url = try #require(GrokBotSetup.promptURL)
        let components = try #require(URLComponents(url: url, resolvingAgainstBaseURL: false))
        #expect(components.scheme == "grokbot")
        #expect(components.host == "app")
        #expect(components.path == "/v1/prompt")
        #expect(components.queryItems == [URLQueryItem(name: "text", value: GrokBotSetup.prompt)])
        #expect(components.user == nil)
        #expect(components.password == nil)
        #expect(components.fragment == nil)
        #expect((1 ... 1000).contains(GrokBotSetup.prompt.count))
    }

    @Test
    func enablingExperimentsDoesNotRestoreAStaleRemoteOptIn() {
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set(true, forKey: "remoteAccessEnabled")
        let settings = AppSettings(defaults: defaults)
        #expect(!settings.remoteAccessEnabled)
        settings.experimentalFeaturesEnabled = true
        #expect(!AppSettings(defaults: defaults).remoteAccessEnabled)
    }

    @Test
    func approvalRejectsBotRotationWhileAwaitingTheDevice() async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let (settings, bot) = try await ready()
        let laptop = device("a", bot)
        let request = try await enroll(settings, bot, PairingTestSession(peer: laptop.id, host: host, onApprove: {
            try await settings.saveBots([BotStore.renew(bot)])
        }))
        await #expect(throws: RemoteAccessError.interrupted) {
            try await settings.approveRemotePairing(request, peerKey: laptop.id, name: laptop.name)
        }
        #expect(open().remote == nil)
        #expect(settings.remoteDevices.isEmpty)
        #expect(settings.bots.pairing == nil)
    }

    @Test
    func pausingAfterConfirmationRetainsThePairingButDoesNotResumeTheServer() async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let (settings, bot) = try await ready()
        let laptop = device("a", bot)
        let request = try await enroll(settings, bot, PairingTestSession(peer: laptop.id, host: host, onFinish: {
            #expect(open().remote == nil)
            await settings.toggleServer()
        }))
        try await settings.approveRemotePairing(request, peerKey: laptop.id, name: laptop.name)
        #expect(open().remote?.devices == [laptop])
        #expect(settings.isPaused)
        #expect(settings.serverStore.activePort == nil)
    }

    @Test
    func interruptedConfirmationNeverPublishesTheDeviceEvenAfterRestart() async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let (settings, bot) = try await ready()
        let first = try device("b", otherBot(in: settings))
        try settings.bots.addRemoteDevice(first, host: host)
        await settings.refreshBotAccess()
        let laptop = device("a", bot)
        let request = try await enroll(settings, bot, PairingTestSession(peer: laptop.id, host: host, onFinish: {
            #expect(open().remote?.devices == [first])
            await settings.refreshBotAccess()
            #expect(settings.remoteDevices == [first])
            throw RemoteAccessError.interrupted
        }))
        await #expect(throws: RemoteAccessError.interrupted) {
            try await settings.approveRemotePairing(request, peerKey: laptop.id, name: laptop.name)
        }
        #expect(open().remote?.devices == [first])
        #expect(settings.remoteDevices == [first])
    }

    @Test(arguments: [false, true])
    func losingTheListenerDuringConfirmationCannotAuthorizeTheOldRequest(restart: Bool) async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let (settings, bot) = try await ready()
        let laptop = device("a", bot)
        let request = try await enroll(settings, bot, PairingTestSession(peer: laptop.id, host: host, onFinish: {
            if restart {
                await settings.restartServer()
            } else {
                await service.setRefreshResult(.error("listener stopped"))
                await settings.serverStore.refreshStatus()
            }
        }))
        await #expect(throws: RemoteAccessError.notActivated) {
            try await settings.approveRemotePairing(request, peerKey: laptop.id, name: laptop.name)
        }
        #expect(open().remote == nil)
        #expect(await service.activeRemote?.peers.isEmpty == true)
        #expect(await service.startCallCount == (restart ? 2 : 1))
    }

    @Test
    func aColdRestartReleasesAnObsoleteInvitationBeforeTheNextAgentEnrolls() async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let (settings, bot) = try await ready()
        let other = try otherBot(in: settings)
        let stale = PairingTestSession(peer: device("a", bot).id, host: host)
        _ = try await enroll(settings, bot, stale)
        await settings.restartServer()
        #expect(stale.isCancelled)
        #expect(settings.bots.pairing == nil)
        let current = try await enroll(settings, other, PairingTestSession(peer: device("b", other).id, host: host))
        #expect(settings.bots.pairing === current)
        settings.cancelRemotePairing(current)
    }

    func ready() async throws -> (SettingsStore, BotProfile) {
        let app = AppSettings(defaults: defaults)
        app.experimentalFeaturesEnabled = true
        let store = open()
        let bot = try BotStore.newProfile(name: "Test", client: "custom")
        let other = try BotStore.newProfile(name: "Other", client: "dot")
        try store.replace([bot, other])
        let settings = TestStores.settingsStore(
            appSettings: app, serverStore: ServerStore(serverService: service), bots: store
        )
        await settings.applyMCPEnabledChange(true)
        await settings.applyRemoteAccessChange(true)
        return (settings, bot)
    }

    /// The second agent `ready` saves, which can use a Dot tunnel.
    func otherBot(in settings: SettingsStore) throws -> BotProfile {
        try #require(settings.bots.profiles.first { $0.client == "dot" })
    }

    func enroll(
        _ settings: SettingsStore, _ bot: BotProfile, _ session: PairingTestSession
    ) async throws -> RemoteEnrollment {
        await service.queuePairing(session)
        return try await settings.beginRemotePairing(for: bot)
    }

    @Test
    func rotationAndDeletionNeverRestoreAnOldDevice() throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let store = open()
        var first = try BotStore.newProfile(name: "Work", client: "dot")
        let second = try BotStore.newProfile(name: "Home", client: "custom")
        try store.replace([first, second])
        let laptop = device("a", first)
        let desktop = device("b", second)
        try store.addRemoteDevice(laptop, host: host)
        try store.addRemoteDevice(desktop, host: host)
        first.name = "Work laptop"
        try store.replace([first, second])
        #expect(open().remote?.devices == [laptop, desktop])
        #expect(open().remote?.host == host)
        try store.replace([BotStore.renew(first), second])
        #expect(open().remote?.devices == [desktop])
        try store.replace([first])
        #expect(open().remote == nil)
        try store.replace([first, second])
        #expect(open().remote == nil)
    }

    @Test
    func cannotRebindADeviceOrSubstituteThePairedHost() throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let store = open()
        let one = try BotStore.newProfile(name: "One", client: "custom")
        let two = try BotStore.newProfile(name: "Two", client: "custom")
        try store.replace([one, two])
        try store.addRemoteDevice(device("a", one), host: host)
        let otherHost = RemoteHost(secret: Data(repeating: 8, count: 64), regionId: 9)
        #expect(throws: BotStoreError.invalidProfile) { try store.addRemoteDevice(device("a", two), host: host) }
        #expect(throws: BotStoreError.invalidProfile) { try store.addRemoteDevice(device("b", two), host: otherHost) }
        #expect(throws: BotStoreError.invalidProfile) { try store.addRemoteDevice(device("0", two), host: host) }
        #expect(open().remote?.devices == [device("a", one)])
        var revoked = one
        revoked.token = nil
        try store.replace([revoked, two])
        #expect(open().remote == nil)
        #expect(throws: BotStoreError.invalidProfile) { try store.addRemoteDevice(device("c", revoked), host: host) }
    }

    @Test
    func optInPauseRevocationAndExperimentOptOut() async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let app = AppSettings(defaults: defaults)
        let store = open()
        let bot = try BotStore.newProfile(name: "Test", client: "custom")
        let other = try BotStore.newProfile(name: "Other", client: "custom")
        try store.replace([bot, other])
        try store.addRemoteDevice(device("a", bot), host: host)
        try store.addRemoteDevice(device("b", other), host: host)
        let settings = TestStores.settingsStore(
            appSettings: app, serverStore: ServerStore(serverService: service), bots: store
        )
        await settings.applyMCPEnabledChange(true)
        await settings.applyRemoteAccessChange(true)
        #expect(await service.activeRemote == nil)
        app.experimentalFeaturesEnabled = true
        await settings.refreshBotAccess()
        #expect(await service.activeRemote == nil)
        await settings.applyRemoteAccessChange(true)
        #expect(await service.activeRemote?.devices.count == 2)
        #expect(AppSettings(defaults: defaults).remoteAccessEnabled)
        await settings.toggleServer()
        #expect(await service.activeRemote == nil)
        await settings.toggleServer()
        #expect(await service.activeRemote?.devices.count == 2)
        try await settings.removeRemoteDevice(device("a", bot))
        #expect(await service.activeRemote?.devices == [device("b", other)])
        #expect(open().remote?.devices == [device("b", other)])
        app.experimentalFeaturesEnabled = false
        await settings.refreshBotAccess()
        #expect(await service.activeRemote == nil)
        #expect(!AppSettings(defaults: defaults).remoteAccessEnabled)
        #expect(await service.activeBots.first?.botId == bot.id)
    }

    enum DeviceChange: CaseIterable { case pause, revoke, rename }

    @Test(arguments: DeviceChange.allCases)
    func staleCredentialStorageFailsClosedOnDeviceChanges(change: DeviceChange) async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let (settings, bot) = try await ready()
        let laptop = device("a", bot)
        try settings.bots.addRemoteDevice(laptop, host: host)
        await settings.refreshBotAccess()
        #expect(await service.activeRemote?.devices == [laptop])
        try storage.deleteBearerToken()
        await #expect(throws: BotStoreError.unavailable) {
            switch change {
            case .pause: try await settings.setRemotePaused(true, for: laptop)
            case .revoke: try await settings.removeRemoteDevice(laptop)
            case .rename: try await settings.renameRemoteDevice(laptop, to: "Desk")
            }
        }
        #expect(await service.activeRemote == nil)
        #expect(settings.appSettings.remoteAccessEnabled == false)
        #expect(settings.appSettings.mcpEnabled == false)
        #expect(settings.remoteDevices.isEmpty)
    }
}

extension RemoteAccessTests {
    @Test
    func grokSetupReturnsToConnectionsWithoutStartingADotOrGrantingAccess() async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let (settings, _) = try await ready()
        await settings.applyRemoteAccessChange(false)
        settings.appSettings.experimentalFeaturesEnabled = false
        let context = BotContext(
            settings: settings, app: TestStores.appStore(),
            calendars: CalendarSharingStore(defaults: defaults) { _ in [] }, workspace: BotWorkspace()
        )
        let grok = try await context.create(name: "Work", client: "grok-bot", copying: nil)
        context.choose(grok)
        context.beginRemoteSetup(for: grok)
        #expect(settings.selectedTab == .permissions)
        #expect(!settings.appSettings.experimentalFeaturesEnabled)
        settings.appSettings.experimentalFeaturesEnabled = true
        context.continueRemoteSetup()
        #expect(settings.selectedTab == .mcp)
        #expect(!settings.appSettings.remoteAccessEnabled)
        await settings.applyRemoteAccessChange(true)
        context.continueRemoteSetup()
        #expect(settings.selectedTab == .overview)
        #expect(context.workspace.tab == .connection)
        #expect(context.selected?.id == grok.id)
        #expect(context.selected?.permissions.isEmpty == true)
        #expect(context.activeSetup == nil)
        #expect(settings.bots.pairing == nil)
        #expect(context.returningAgent == nil)
    }

    @Test(.timeLimit(.minutes(1)), arguments: [false, true])
    func listenerPollSurvivesOnlyLiveAccessUpdates(restart: Bool) async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let (settings, bot) = try await ready()
        let laptop = device("a", bot)
        try settings.bots.addRemoteDevice(laptop, host: host)
        await settings.refreshBotAccess()
        let entered = await service.holdStatus(for: nil)
        let pending = Task { await settings.serverStore.remoteStatus(for: nil) }
        for await _ in entered { break }
        if restart {
            await settings.restartServer()
        } else {
            try await settings.setRemotePaused(true, for: laptop)
        }
        await service.releaseStatus()
        let result = await pending.value
        #expect(result == (restart ? nil : .ready))
    }

    @Test(.timeLimit(.minutes(1)), arguments: [false, true])
    func aLateGuideCannotMarkTheNextAgentOrAResumedDevice(switchAgent: Bool) async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let (settings, bot) = try await ready()
        let first = device("a", bot)
        let second = try device("b", otherBot(in: settings))
        try settings.bots.addRemoteDevice(first, host: host)
        try settings.bots.addRemoteDevice(second, host: host)
        await settings.refreshBotAccess()
        let server = settings.serverStore
        let peer = RemotePeer(peerKey: first.id, botId: bot.id)
        let entered = await service.holdStatus(for: peer)
        let pending = Task { await server.remoteStatus(for: first) }
        for await _ in entered { break }
        if switchAgent {
            pending.cancel()
        } else {
            try await settings.setRemotePaused(true, for: first)
            let paused = try #require(settings.bots.device(for: bot.id))
            try await settings.setRemotePaused(false, for: paused)
        }
        await service.releaseStatus()
        #expect(await pending.value == nil)
        #expect(await server.remoteStatus(for: second) == .ready)
        #expect(await server.remoteStatus(for: nil) == .ready)
        if switchAgent { #expect(await server.remoteStatus(for: first) == .guideSent) }
    }
}
