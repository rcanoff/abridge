@testable import ABridge
import Foundation
import Testing

@Suite("OpenAI secure MCP tunnel")
@MainActor
struct OpenAITunnelTests {
    @Test
    func anIdleHelperAndAStaleDeliveryCannotVerifyAConnection() throws {
        let connecting = try health(poll: "{}")
        #expect(connecting.status == .starting)
        let success = #"{"last_success":"2026-01-01T10:00:00Z","consecutive_failures":0}"#
        let ready = try health(poll: success)
        #expect(ready.status == .online)
        #expect(ready.delivery(requestMicros: 0) == .pending)
        #expect(ready.delivery(requestMicros: 1_001_000) == .pending)
        let accepted = try health(poll: success, delivery: """
        {"last_accepted":"1970-01-01T00:00:02.321456Z","in_progress":0}
        """)
        #expect(accepted.delivery(requestMicros: 0) == .pending)
        #expect(accepted.delivery(requestMicros: 2_321_457) == .pending)
        #expect(accepted.delivery(requestMicros: 2_321_455) == .accepted)
    }

    @Test
    func aLaterUnrelatedReplyCannotVerifyAFailedOrPendingGuide() throws {
        let poll = #"{"last_success":"2026-01-01T10:00:00Z","consecutive_failures":0}"#
        let pending = try health(poll: poll, delivery: """
        {"last_accepted":"1970-01-01T00:00:04Z","in_progress":1}
        """)
        #expect(pending.delivery(requestMicros: 2_000_000) == .pending)
        let failed = try health(poll: poll, delivery: """
        {"last_accepted":"1970-01-01T00:00:04Z","last_failure":"1970-01-01T00:00:03Z","in_progress":0}
        """)
        #expect(failed.delivery(requestMicros: 2_000_000) == .unconfirmed)
        #expect(failed.delivery(requestMicros: 3_500_000) == .accepted)
    }

    @Test
    func aFailureAfterAcceptanceOffersAnotherTestRatherThanGuessingWhichRequestFailed() throws {
        let poll = #"{"last_success":"2026-01-01T10:00:00Z"}"#
        let ambiguous = try health(poll: poll, delivery: """
        {"last_accepted":"1970-01-01T00:00:03Z","last_failure":"1970-01-01T00:00:04Z","in_progress":0}
        """)
        #expect(ambiguous.delivery(requestMicros: 2_000_000) == .unconfirmed)
        #expect(ambiguous.delivery(requestMicros: 5_000_000) == .pending)
        let retry = try health(poll: poll, delivery: """
        {"last_accepted":"1970-01-01T00:00:06Z","last_failure":"1970-01-01T00:00:04Z","in_progress":0}
        """)
        #expect(retry.delivery(requestMicros: 5_000_000) == .accepted)
    }

    @Test
    func failedPollOverridesEarlierSuccessWithoutTreatingNetworkErrorsAsExpiredKeys() throws {
        let offline = try health(poll: #"{"last_success":"2026-01-01T00:00:00Z","consecutive_failures":2}"#)
        #expect(offline.status == .offline)
        #expect(try health(poll: #"{"http_status":401,"consecutive_failures":1}"#).status == .rejected)
        #expect(try health(poll: #"{"http_status":403,"consecutive_failures":1}"#).status == .rejected)
        #expect(try health(poll: #"{"http_status":404,"consecutive_failures":1}"#).status == .notFound)
    }

    @Test
    func savedSetupIsScopedToOneBotAndRevocationRemovesItsCredential() async throws {
        let chief = try BotStore.newProfile(name: "Chief", client: "dot")
        let copy = try BotStore.newProfile(name: "Copy", client: "custom", copying: chief)
        let fixture = try TunnelFixture(chief, copy)
        await fixture.startServer()
        let store = fixture.store
        let vault = fixture.vaults.storage(chief.id, TunnelFixture.firstID)
        let attempt = try store.beginSetup(for: chief)
        try store.saveID(TunnelFixture.firstID, attempt: attempt)
        let other = try store.beginSetup(for: copy)
        #expect(throws: TunnelSetupError.duplicate) { try store.saveID(TunnelFixture.firstID, attempt: other) }
        let key = TunnelFixture.key()
        try store.saveKey(key, attempt: attempt)
        #expect(store.record(for: chief.id)?.mode == .prepared)
        store.resume(chief.id)
        #expect(store.canOpen(chief.id))
        #expect(try vault.loadBearerToken() == key)
        #expect(store.record(for: copy.id) == nil)
        let persisted = try #require(fixture.defaults.data(forKey: "openAITunnels"))
        #expect(persisted.range(of: Data(key.utf8)) == nil)
        store.pause(chief.id)
        let restored = AppSettings(defaults: fixture.defaults)
        #expect(restored.openAITunnels[chief.id]?.mode == .paused)
        #expect(restored.openAITunnels[chief.id]?.id == TunnelFixture.firstID)
        try store.saveKey(TunnelFixture.key(), attempt: attempt)
        #expect(try vault.loadBearerToken() != key)
        var revoked = chief
        revoked.token = nil
        try fixture.bots.replace([revoked, copy])
        store.profilesChanged()
        #expect(try vault.loadBearerToken() == nil)
        #expect(store.record(for: chief.id) == nil)
        #expect(throws: TunnelSetupError.expired) { try store.saveID(TunnelFixture.firstID, attempt: attempt) }
        #expect(throws: TunnelSetupError.unavailable) { try store.beginSetup(for: chief) }
    }

    @Test
    func onlyASavedReplacementKeyRequiresANewGuideTest() throws {
        let bot = try BotStore.newProfile(name: "Chief", client: "dot")
        let fixture = try TunnelFixture(bot)
        try fixture.connect(bot, TunnelFixture.firstID)
        let lastTest = Date(timeIntervalSince1970: 100)
        fixture.settings.openAITunnels[bot.id]?.verifiedAt = lastTest
        fixture.settings.openAITunnels[bot.id]?.discovered = true
        let attempt = try fixture.store.beginSetup(for: bot)

        fixture.vaults.locked = true
        #expect(throws: TunnelSetupError.keychain) {
            try fixture.store.saveKey(TunnelFixture.key(), attempt: attempt)
        }
        #expect(fixture.store.record(for: bot.id)?.verifiedAt == lastTest)

        fixture.vaults.locked = false
        try fixture.store.saveKey(TunnelFixture.key(), attempt: attempt)
        let updated = try #require(fixture.store.record(for: bot.id))
        #expect(updated.discovered)
        #expect(updated.verifiedAt == nil)
        #expect(updated.mode == .prepared)
    }

    @Test
    func failedDisconnectStaysStoppedAndCanBeRetriedAfterUnlock() async throws {
        let bot = try BotStore.newProfile(name: "Chief", client: "dot")
        let fixture = try TunnelFixture(bot)
        await fixture.startServer()
        let store = fixture.store
        try fixture.connect(bot, TunnelFixture.firstID)
        store.resume(bot.id)
        fixture.vaults.locked = true
        #expect(throws: TunnelSetupError.keychain) { try store.disconnect(bot.id) }
        store.resume(bot.id)
        #expect(store.isRemoving(bot.id))
        #expect(store.record(for: bot.id) == nil)
        #expect(throws: TunnelSetupError.occupied) { try store.beginSetup(for: bot) }
        fixture.vaults.locked = false
        try store.disconnect(bot.id)
        #expect(!store.isRemoving(bot.id))
        #expect(try fixture.vaults.storage(bot.id, TunnelFixture.firstID).loadBearerToken() == nil)
        try store.saveID(TunnelFixture.firstID, attempt: store.beginSetup(for: bot))
        #expect(store.record(for: bot.id)?.mode == .draft)
    }

    @Test
    func badClipboardValuesAndKeychainFailureNeverActivateATunnel() throws {
        let bot = try BotStore.newProfile(name: "Chief", client: "dot")
        let fixture = try TunnelFixture(bot)
        fixture.vaults.locked = true
        let store = fixture.store
        let attempt = try store.beginSetup(for: bot)
        for value in [
            "sk-proj-wrong-field", "tunnel_", "tunnel_123/x", "tunnel_123\n--other",
            "tunnel_1234567890abcdef", "tunnel_xy_1234567890abcdef1234567890abcdef",
            "tunnel_1234567890ABCDEF1234567890abcdef",
        ] {
            #expect(throws: TunnelSetupError.invalidID) { try store.saveID(value, attempt: attempt) }
        }
        try store.saveID("tunnel_org1_1234567890abcdef1234567890abcdef", attempt: attempt)
        for key in ["tunnel_1234567890abcdef", "sk-admin-012345678901234567890", "sk-123456\nabc"] {
            #expect(throws: TunnelSetupError.invalidKey) { try store.saveKey(key, attempt: attempt) }
        }
        #expect(throws: TunnelSetupError.keychain) { try store.saveKey(TunnelFixture.key(), attempt: attempt) }
        #expect(store.record(for: bot.id)?.mode == .draft)
    }

    @Test
    func onlyRemoteClientsOpenOnConnectionsByDefault() throws {
        let domain = UUID().uuidString
        let defaults = try #require(UserDefaults(suiteName: domain))
        defer { defaults.removePersistentDomain(forName: domain) }
        let settings = TestStores.settingsStore(
            appSettings: AppSettings(defaults: defaults), serverStore: ServerStore(serverService: MockServerService())
        )
        let workspace = BotWorkspace()
        let context = BotContext(settings: settings, app: TestStores.appStore(),
                                 calendars: CalendarSharingStore(defaults: defaults) { _ in [] }, workspace: workspace)
        try context.choose(BotStore.newProfile(name: "Chief", client: "dot"))
        #expect(workspace.tab == .connection)
        try context.choose(BotStore.newProfile(name: "Cloud", client: "grok-bot"))
        #expect(workspace.tab == .connection)
        try context.choose(BotStore.newProfile(name: "Terminal", client: "grok"))
        #expect(workspace.tab == .permissions)
        try context.choose(BotStore.newProfile(name: "Other", client: "custom"))
        #expect(workspace.tab == .permissions)
    }

    @Test
    func aWithdrawnSetupCannotLaunchTheHelperAfterItsKeyWasRead() async throws {
        let vault = MockBearerTokenStore()
        try vault.saveBearerToken(TunnelFixture.key())
        await #expect(throws: TunnelSetupError.expired) {
            _ = try await OpenAITunnelClient.launch(
                id: TunnelFixture.firstID, port: 3020, lease: TestLease(), vault: vault
            ) {
                throw TunnelSetupError.expired
            }
        }
    }

    private func health(poll: String, delivery: String = "{}") throws -> TunnelHealth {
        let payload = """
        {"live":true,"ready":true,"components":{
          "control-plane":{"status":"ok","details":\(poll)},
          "response-delivery":{"status":"ok","details":\(delivery)}
        }}
        """
        return try JSONDecoder().decode(TunnelHealth.self, from: Data(payload.utf8))
    }
}

@MainActor
final class TunnelVaults {
    var locked = false
    private(set) var opened = 0
    private var stored: [String: MockBearerTokenStore] = [:]

    func open(_ botID: String, _ tunnelID: String) -> any BearerTokenPersisting {
        opened += 1
        return locked ? LockedVault() : storage(botID, tunnelID)
    }

    func storage(_ botID: String, _ tunnelID: String) -> MockBearerTokenStore {
        let account = botID + ":" + tunnelID
        if let existing = stored[account] { return existing }
        let created = MockBearerTokenStore()
        stored[account] = created
        return created
    }
}

final class TestLease: TunnelSession, @unchecked Sendable {
    let cancelled: AsyncStream<Void>
    private let ending: AsyncStream<Void>.Continuation

    init() {
        (cancelled, ending) = AsyncStream.makeStream()
        super.init(noHandle: .init())
    }

    required init(unsafeFromHandle handle: UInt64) {
        (cancelled, ending) = AsyncStream.makeStream()
        super.init(unsafeFromHandle: handle)
    }

    override func bearerToken() -> String {
        ""
    }

    override func cancel() {
        ending.finish()
    }
}

private struct LockedVault: BearerTokenPersisting {
    func loadBearerToken() throws -> String? {
        throw TunnelSetupError.keychain
    }

    func saveBearerToken(_: String) throws {
        throw TunnelSetupError.keychain
    }

    func deleteBearerToken() throws {
        throw TunnelSetupError.keychain
    }
}
