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
    func savedSetupIsScopedToOneBotAndRevocationRemovesItsCredential() throws {
        let domain = UUID().uuidString
        let defaults = try #require(UserDefaults(suiteName: domain))
        defer { defaults.removePersistentDomain(forName: domain) }
        let settings = AppSettings(defaults: defaults)
        let chief = try BotStore.newProfile(name: "Chief", client: "dot")
        let copy = try BotStore.newProfile(name: "Copy", client: "dot", copying: chief)
        let bots = BotStore(profiles: [chief, copy])
        let storage = MockBearerTokenStore()
        let store = OpenAITunnelStore(
            settings: settings, bots: bots, server: ServerStore(serverService: MockServerService())
        ) { _, _ in storage }
        let identifier = "tunnel_1234567890abcdef1234567890abcdef"
        try store.saveID(identifier, for: chief.id)
        #expect(throws: TunnelSetupError.duplicate) { try store.saveID(identifier, for: copy.id) }
        let key = "sk-proj-" + UUID().uuidString
        try store.saveKey(key, for: chief.id)
        store.resume(chief.id)
        #expect(try storage.loadBearerToken() == key)
        #expect(store.record(for: copy.id) == nil)
        let persisted = try #require(defaults.data(forKey: "openAITunnels"))
        #expect(persisted.range(of: Data(key.utf8)) == nil)
        store.pause(chief.id)
        let restored = AppSettings(defaults: defaults)
        #expect(restored.openAITunnels[chief.id]?.mode == .paused)
        #expect(restored.openAITunnels[chief.id]?.id == identifier)
        try store.saveKey("sk-proj-" + UUID().uuidString, for: chief.id)
        #expect(try storage.loadBearerToken() != key)
        var revoked = chief
        revoked.token = nil
        try bots.replace([revoked, copy])
        store.profilesChanged()
        #expect(try storage.loadBearerToken() == nil)
        #expect(store.record(for: chief.id) == nil)
        #expect(throws: TunnelSetupError.unavailable) { try store.saveID(identifier, for: chief.id) }
    }

    @Test
    func failedDisconnectStaysStoppedAndCanBeRetriedAfterUnlock() throws {
        let domain = UUID().uuidString
        let defaults = try #require(UserDefaults(suiteName: domain))
        defer { defaults.removePersistentDomain(forName: domain) }
        let bot = try BotStore.newProfile(name: "Chief", client: "dot")
        let settings = AppSettings(defaults: defaults)
        let vault = MockBearerTokenStore()
        var locked = false
        let store = OpenAITunnelStore(
            settings: settings, bots: BotStore(profiles: [bot]), server: ServerStore(serverService: MockServerService())
        ) { _, _ in
            if locked { return LockedVault() }
            return vault
        }
        let identifier = "tunnel_1234567890abcdef1234567890abcdef"
        try store.saveID(identifier, for: bot.id)
        try store.saveKey("sk-proj-" + UUID().uuidString, for: bot.id)
        store.resume(bot.id)
        locked = true
        #expect(throws: TunnelSetupError.keychain) { try store.disconnect(bot.id) }
        store.resume(bot.id)
        #expect(store.isRemoving(bot.id))
        #expect(store.record(for: bot.id) == nil)
        #expect(throws: TunnelSetupError.unavailable) { try store.saveID(identifier, for: bot.id) }
        locked = false
        try store.disconnect(bot.id)
        #expect(!store.isRemoving(bot.id))
        #expect(try vault.loadBearerToken() == nil)
        try store.saveID(identifier, for: bot.id)
        #expect(store.record(for: bot.id)?.mode == .draft)
    }

    @Test
    func badClipboardValuesAndKeychainFailureNeverActivateATunnel() throws {
        let domain = UUID().uuidString
        let defaults = try #require(UserDefaults(suiteName: domain))
        defer { defaults.removePersistentDomain(forName: domain) }
        let bot = try BotStore.newProfile(name: "Chief", client: "dot")
        let store = OpenAITunnelStore(settings: AppSettings(defaults: defaults), bots: BotStore(profiles: [bot]),
                                      server: ServerStore(serverService: MockServerService())) { _, _ in LockedVault() }
        for value in [
            "sk-proj-wrong-field", "tunnel_", "tunnel_123/x", "tunnel_123\n--other",
            "tunnel_1234567890abcdef", "tunnel_xy_1234567890abcdef1234567890abcdef",
            "tunnel_1234567890ABCDEF1234567890abcdef",
        ] {
            #expect(throws: TunnelSetupError.invalidID) { try store.saveID(value, for: bot.id) }
        }
        try store.saveID("tunnel_org1_1234567890abcdef1234567890abcdef", for: bot.id)
        for key in ["tunnel_1234567890abcdef", "sk-admin-012345678901234567890", "sk-123456\nabc"] {
            #expect(throws: TunnelSetupError.invalidKey) { try store.saveKey(key, for: bot.id) }
        }
        #expect(throws: TunnelSetupError.keychain) {
            try store.saveKey("sk-proj-" + UUID().uuidString, for: bot.id)
        }
        #expect(store.record(for: bot.id)?.mode == .draft)
    }

    @Test
    func selectingADotDoesNotChangeTheDefaultTabForOtherClients() throws {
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
        try context.choose(BotStore.newProfile(name: "Other", client: "custom"))
        #expect(workspace.tab == .permissions)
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
