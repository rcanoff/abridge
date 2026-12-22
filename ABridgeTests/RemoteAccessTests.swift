@testable import ABridge
import Foundation
import Testing

@MainActor
struct RemoteAccessTests {
    private let defaults: UserDefaults
    private let suite: String
    private let storage = MockBearerTokenStore()
    private let host = RemoteHost(secret: Data(repeating: 3, count: 64), regionId: 7)

    init() throws {
        let name = "RemoteAccessTests.\(UUID().uuidString)"
        defaults = try #require(UserDefaults(suiteName: name))
        suite = name
    }

    private func open() -> BotStore {
        BotStore(settings: AppSettings(defaults: defaults), calendars: nil, storage: storage)
    }

    private func device(_ key: String, _ bot: BotProfile) -> RemoteDevice {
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
        let pairing = PairingTestSession(host: host, onApprove: {
            try await settings.saveBots([BotStore.renew(bot)])
        })
        let laptop = device("a", bot)
        await #expect(throws: RemoteAccessError.interrupted) {
            try await settings.approveRemotePairing(pairing, peerKey: laptop.id, bot: bot, name: laptop.name)
        }
        #expect(open().remote == nil)
        #expect(settings.remoteDevices.isEmpty)
    }

    @Test
    func pausingAfterConfirmationRetainsThePairingButDoesNotResumeTheServer() async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let (settings, bot) = try await ready()
        let laptop = device("a", bot)
        let pairing = PairingTestSession(host: host, onFinish: {
            #expect(open().remote == nil)
            await settings.toggleServer()
        })
        try await settings.approveRemotePairing(pairing, peerKey: laptop.id, bot: bot, name: laptop.name)
        #expect(open().remote?.devices == [laptop])
        #expect(settings.isPaused)
        #expect(settings.serverStore.activePort == nil)
    }

    @Test
    func interruptedConfirmationNeverPublishesTheDeviceEvenAfterRestart() async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let (settings, bot) = try await ready()
        let first = device("b", bot)
        try settings.bots.addRemoteDevice(first, host: host)
        await settings.refreshBotAccess()
        let laptop = device("a", bot)
        let pairing = PairingTestSession(host: host, onFinish: {
            #expect(open().remote?.devices == [first])
            await settings.refreshBotAccess()
            #expect(settings.remoteDevices == [first])
            throw RemoteAccessError.interrupted
        })
        await #expect(throws: RemoteAccessError.interrupted) {
            try await settings.approveRemotePairing(pairing, peerKey: laptop.id, bot: bot, name: laptop.name)
        }
        #expect(open().remote?.devices == [first])
        #expect(settings.remoteDevices == [first])
    }

    private func ready() async throws -> (SettingsStore, BotProfile) {
        let app = AppSettings(defaults: defaults)
        app.experimentalFeaturesEnabled = true
        let store = open()
        let bot = try BotStore.newProfile(name: "Test", client: "custom")
        try store.replace([bot])
        let service = MockServerService()
        let settings = TestStores.settingsStore(
            appSettings: app, serverStore: ServerStore(serverService: service), bots: store
        )
        await settings.applyMCPEnabledChange(true)
        await settings.applyRemoteAccessChange(true)
        return (settings, bot)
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
        let service = MockServerService()
        let store = open()
        let bot = try BotStore.newProfile(name: "Test", client: "custom")
        try store.replace([bot])
        try store.addRemoteDevice(device("a", bot), host: host)
        try store.addRemoteDevice(device("b", bot), host: host)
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
        #expect(await service.activeRemote?.devices == [device("b", bot)])
        #expect(open().remote?.devices == [device("b", bot)])
        app.experimentalFeaturesEnabled = false
        await settings.refreshBotAccess()
        #expect(await service.activeRemote == nil)
        #expect(!AppSettings(defaults: defaults).remoteAccessEnabled)
        #expect(await service.activeBots.first?.botId == bot.id)
    }

    @Test
    func staleCredentialStorageFailsClosedOnRevocation() async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let app = AppSettings(defaults: defaults)
        app.experimentalFeaturesEnabled = true
        let store = open()
        let bot = try BotStore.newProfile(name: "Test", client: "custom")
        try store.replace([bot])
        try store.addRemoteDevice(device("a", bot), host: host)
        let service = MockServerService()
        let settings = TestStores.settingsStore(
            appSettings: app, serverStore: ServerStore(serverService: service), bots: store
        )
        await settings.applyMCPEnabledChange(true)
        await settings.applyRemoteAccessChange(true)
        try storage.deleteBearerToken()
        await #expect(throws: BotStoreError.unavailable) { try await settings.removeRemoteDevice(device("a", bot)) }
        #expect(await service.activeRemote == nil)
        #expect(!app.remoteAccessEnabled)
        #expect(!app.mcpEnabled)
        #expect(settings.remoteDevices.isEmpty)
    }
}

/// Exercise the MainActor reentrancy points without making any network calls.
private final class PairingTestSession: RemotePairingProtocol {
    let host: RemoteHost
    let onApprove: @MainActor @Sendable () async throws -> Void
    let onFinish: @MainActor @Sendable () async throws -> Void

    init(
        host: RemoteHost,
        onApprove: @escaping @MainActor @Sendable () async throws -> Void = {},
        onFinish: @escaping @MainActor @Sendable () async throws -> Void = {}
    ) {
        self.host = host
        self.onApprove = onApprove
        self.onFinish = onFinish
    }

    func approve(peerKey _: String) async throws -> RemoteHost {
        try await onApprove()
        return host
    }

    func finish() async throws {
        try await onFinish()
    }

    func cancel() {}

    func snapshot() -> RemotePairingStatus {
        RemotePairingStatus(invitation: nil, peerKey: nil, failed: false)
    }
}
