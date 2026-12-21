@testable import ABridge
import Foundation
import Testing

@Suite("SettingsStoreKeychainStorage")
@MainActor
struct SettingsStoreKeychainStorageTests {
    private let source = MockBearerTokenStore()
    private let destination = MockBearerTokenStore()
    private let mock = MockServerService()

    private func makeSettingsStore(
        destination: any BearerTokenPersisting
    ) throws -> SettingsStore {
        let suite = UUID().uuidString
        let defaults = try #require(UserDefaults(suiteName: suite))
        let appSettings = AppSettings(defaults: defaults)
        let bots = BotStore(settings: appSettings, calendars: nil, storage: source)
        return TestStores.settingsStore(
            appSettings: appSettings,
            serverStore: ServerStore(serverService: mock),
            bots: bots,
            makeStorage: { [source] useKeychain in useKeychain ? source : destination }
        )
    }

    @Test
    func migrationMovesTheWholeRecordAndRedirectsSubsequentSaves() async throws {
        let settings = try makeSettingsStore(destination: destination)
        let bot = TestStores.bot(.mapkit, ["mapkit_search_places"])
        let revoked = BotProfile(name: "Revoked", client: "custom", token: nil)
        try await settings.saveBots([bot, revoked])
        await settings.applyMCPEnabledChange(true)
        let record = try #require(try source.loadBearerToken())

        await settings.applyKeychainStorageChange(false)

        #expect(settings.appSettings.useKeychainForAPIKey == false)
        #expect(try source.loadBearerToken() == nil)
        #expect(try destination.loadBearerToken() == record)
        #expect(await mock.activeBots.map(\.botId) == [bot.id])
        #expect(await mock.stopCallCount == 1)
        #expect(await mock.startCallCount == 2)
        try await settings.saveBots([revoked])
        #expect(try source.loadBearerToken() == nil)
        let loaded = BotStore(settings: settings.appSettings, calendars: nil, storage: destination)
        #expect(loaded.profiles.map(\.id) == [revoked.id])
        #expect(loaded.profiles.first?.token == nil)
        #expect(await mock.activeBots.isEmpty)
    }

    @Test
    func migrationFailurePreservesTheRunningServerAndOriginalStore() async throws {
        let settings = try makeSettingsStore(destination: UnwritableBotStorage())
        let bot = TestStores.bot(.mapkit, ["mapkit_search_places"])
        try await settings.saveBots([bot])
        await settings.applyMCPEnabledChange(true)
        let record = try #require(try source.loadBearerToken())

        await settings.applyKeychainStorageChange(false)

        #expect(settings.appSettings.useKeychainForAPIKey)
        #expect(settings.tokenStorageError != nil)
        #expect(try source.loadBearerToken() == record)
        #expect(await mock.stopCallCount == 0)
        #expect(settings.serverStore.runState == .running)
        try await settings.saveBots([])
        #expect(try source.loadBearerToken() != record)
    }

    @Test
    func switchingWhileStoppedDoesNotStartTheServer() async throws {
        let settings = try makeSettingsStore(destination: destination)
        await settings.applyKeychainStorageChange(false)
        #expect(settings.appSettings.useKeychainForAPIKey == false)
        #expect(await mock.stopCallCount == 0)
        #expect(await mock.startCallCount == 0)
    }

    @Test
    func emptySourceCannotResurrectAnOldDestinationCredential() async throws {
        let settings = try makeSettingsStore(destination: destination)
        try destination.saveBearerToken("stale-secret")
        await settings.applyKeychainStorageChange(false)
        #expect(settings.appSettings.useKeychainForAPIKey)
        #expect(settings.tokenStorageError != nil)
        #expect(try destination.loadBearerToken() == "stale-secret")
    }
}

struct UnwritableBotStorage: BearerTokenPersisting {
    private let failure = KeychainError(message: "Storage unavailable")

    func loadBearerToken() throws -> String? {
        nil
    }

    func saveBearerToken(_: String) throws {
        throw failure
    }

    func deleteBearerToken() throws {
        throw failure
    }
}
