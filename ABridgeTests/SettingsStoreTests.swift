@testable import ABridge
import Foundation
import Testing

@Suite("SettingsStore")
struct SettingsStoreTests {
    @Test
    @MainActor
    func performLaunchRestoreAtAppStartupStartsWhenMCPEnabled() async throws {
        let suiteName = "SettingsStoreTests.launchRestore"
        let defaults = try #require(UserDefaults(suiteName: suiteName))
        defaults.removePersistentDomain(forName: suiteName)
        let appSettings = AppSettings(defaults: defaults)
        appSettings.mcpEnabled = true
        let bot = TestStores.bot(.reminders, ["eventkit_reminders_list_lists"])

        let permissionMock = MockRemindersPermissionService()
        permissionMock.status = .authorized
        let mock = MockServerService()
        let serverStore = ServerStore(serverService: mock)
        let settingsStore = TestStores.settingsStore(
            appSettings: appSettings,
            serverStore: serverStore,
            bots: BotStore(profiles: [bot]),
            permissionService: permissionMock
        )

        await settingsStore.performLaunchRestoreIfNeeded()

        #expect(await mock.startCallCount == 1)
        #expect(await mock.lastEnabledCapabilities == ["eventkit.reminders.read"])
        #expect(await mock.activeBots.first?.toolNames == ["eventkit_reminders_list_lists"])
    }

    @Test
    @MainActor
    func performLaunchRestoreAtAppStartupSkipsWhenMCPEnabledOff() async throws {
        let suiteName = "SettingsStoreTests.launchRestoreSkip"
        let defaults = try #require(UserDefaults(suiteName: suiteName))
        defaults.removePersistentDomain(forName: suiteName)
        let appSettings = AppSettings(defaults: defaults)
        appSettings.mcpEnabled = false

        let mock = MockServerService()
        let serverStore = ServerStore(serverService: mock)
        let settingsStore = TestStores.settingsStore(appSettings: appSettings, serverStore: serverStore)

        await settingsStore.performLaunchRestoreIfNeeded()

        #expect(await mock.startCallCount == 0)
    }

    @Test
    @MainActor
    func performLaunchRestoreIsIdempotent() async throws {
        let suiteName = "SettingsStoreTests.launchRestoreIdempotent"
        let defaults = try #require(UserDefaults(suiteName: suiteName))
        defaults.removePersistentDomain(forName: suiteName)
        let appSettings = AppSettings(defaults: defaults)
        appSettings.mcpEnabled = true

        let mock = MockServerService()
        let serverStore = ServerStore(serverService: mock)
        let settingsStore = TestStores.settingsStore(appSettings: appSettings, serverStore: serverStore)

        await settingsStore.performLaunchRestoreIfNeeded()
        await settingsStore.performLaunchRestoreIfNeeded()

        #expect(await mock.startCallCount == 1)
    }

    @Test
    @MainActor
    func performLaunchRestoreReadsPersistedSettingsWithoutViewLifecycle() async throws {
        let suiteName = "SettingsStoreTests.launchRestorePersisted"
        let defaults = try #require(UserDefaults(suiteName: suiteName))
        defaults.removePersistentDomain(forName: suiteName)

        // Persist as if the user enabled MCP in a prior session.
        defaults.set(true, forKey: "mcpEnabled")
        defaults.set(3030, forKey: "mcpPort")
        defaults.set(["read"], forKey: "savedCapabilityIDs")
        let legacy = "0123456789abcdef0123456789abcdef"
        let credentials = MockBearerTokenStore(storedToken: legacy)
        let calendars = CalendarSharingStore(defaults: defaults) { _ in [] }
        calendars.setSharedIdentifiers(["work"], for: .reminderLists)

        let permissionMock = MockRemindersPermissionService()
        permissionMock.status = .authorized
        let mock = MockServerService()

        // Mirror ABridgeApp.init() wiring — no SwiftUI views or onAppear callbacks.
        let appSettings = AppSettings(defaults: defaults)
        let serverStore = ServerStore(serverService: mock)
        let settingsStore = TestStores.settingsStore(
            appSettings: appSettings,
            serverStore: serverStore,
            bots: BotStore(settings: appSettings, calendars: calendars, storage: credentials),
            permissionService: permissionMock
        )

        await settingsStore.performLaunchRestoreIfNeeded()

        #expect(appSettings.mcpEnabled)
        #expect(appSettings.mcpPort == 3030)
        #expect(await mock.startCallCount == 1)
        #expect(await mock.lastStartPort == 3030)
        #expect(await mock.lastEnabledCapabilities == ["eventkit.reminders.read"])
        #expect(await mock.activeBots.first?.bearerToken == legacy)
        #expect(await mock.activeBots.first?.reminderListIds == ["work"])
    }

    @Test
    @MainActor
    func launchRestoreFailureSurvivesPostRestoreRefresh() async throws {
        let suiteName = "SettingsStoreTests.launchRestoreFailure"
        let defaults = try #require(UserDefaults(suiteName: suiteName))
        defaults.removePersistentDomain(forName: suiteName)
        let appSettings = AppSettings(defaults: defaults)
        appSettings.mcpEnabled = true

        let mock = MockServerService()
        await mock.setStartError(ServerOperationError(message: "failed to bind server: port in use"))
        await mock.setRefreshResult(.stopped)
        let serverStore = ServerStore(serverService: mock)
        let settingsStore = TestStores.settingsStore(appSettings: appSettings, serverStore: serverStore)

        // Mirror ABridgeApp.init() launch task ordering.
        await settingsStore.performLaunchRestoreIfNeeded()
        await serverStore.refreshStatus()

        #expect(serverStore.runState == .error("failed to bind server: port in use"))
        #expect(serverStore.lastError == "failed to bind server: port in use")
    }

    @Test
    @MainActor
    func unreadableAccessRecordFailsClosedAtRestoreWithoutReplacingIt() async throws {
        let suite = UUID().uuidString
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let appSettings = AppSettings(defaults: defaults)
        appSettings.mcpEnabled = true
        let storage = MockBearerTokenStore(storedToken: "{damaged")
        let bots = BotStore(settings: appSettings, calendars: nil, storage: storage)
        let mock = MockServerService()
        let settings = TestStores.settingsStore(
            appSettings: appSettings, serverStore: ServerStore(serverService: mock), bots: bots
        )
        await settings.performLaunchRestoreIfNeeded()
        #expect(bots.loadError != nil)
        #expect(settings.canConfigureAgent == false)
        #expect(await mock.startCallCount == 0)
        #expect(try storage.loadBearerToken() == "{damaged")
    }

    @Test
    @MainActor
    func savingWhileDisabledKeepsTheTokenForExplicitStart() async throws {
        let suiteName = "SettingsStoreTests.disabledSave"
        let defaults = try #require(UserDefaults(suiteName: suiteName))
        defaults.removePersistentDomain(forName: suiteName)
        let appSettings = AppSettings(defaults: defaults)
        appSettings.mcpEnabled = false

        let mock = MockServerService()
        let serverStore = ServerStore(serverService: mock)
        let settingsStore = TestStores.settingsStore(appSettings: appSettings, serverStore: serverStore)

        let bot = TestStores.bot(.mapkit, ["mapkit_search_places"])
        try await settingsStore.saveBots([bot])

        #expect(await mock.startCallCount == 0)
        #expect(settingsStore.bots.profiles == [bot])
        await settingsStore.applyMCPEnabledChange(true)
        #expect(await mock.activeBots.first?.bearerToken == bot.token)
        #expect(serverStore.lastError == nil)
    }

    @Test
    @MainActor
    func rotationRestartsWithTheReplacementCredentialAndPreservesLogging() async throws {
        let suiteName = "SettingsStoreTests.rotation"
        let defaults = try #require(UserDefaults(suiteName: suiteName))
        defaults.removePersistentDomain(forName: suiteName)
        let appSettings = AppSettings(defaults: defaults)
        appSettings.mcpEnabled = true

        let mock = MockServerService()
        appSettings.usageLoggingEnabled = false
        let serverStore = ServerStore(serverService: mock)
        let bot = TestStores.bot(.mapkit, ["mapkit_search_places"])
        let settingsStore = TestStores.settingsStore(
            appSettings: appSettings, serverStore: serverStore, bots: BotStore(profiles: [bot])
        )
        await settingsStore.performLaunchRestoreIfNeeded()
        let renewed = try BotStore.renew(bot)
        try await settingsStore.saveBots([renewed])

        #expect(await mock.activeBots.first?.bearerToken == renewed.token)
        #expect(await mock.lastStartUsageLoggingEnabled == false)
        #expect(await mock.startCallCount == 2)
        #expect(serverStore.lastError == nil)
    }

    @Test
    @MainActor
    func failedCredentialWriteStopsStaleAccessAndDoesNotPublishTheReplacement() async throws {
        let suiteName = "SettingsStoreTests.rotationWriteFailure"
        let defaults = try #require(UserDefaults(suiteName: suiteName))
        defaults.removePersistentDomain(forName: suiteName)
        let appSettings = AppSettings(defaults: defaults)
        appSettings.mcpEnabled = true

        let mock = MockServerService()
        let serverStore = ServerStore(serverService: mock)
        let bot = TestStores.bot(.mapkit, ["mapkit_search_places"])
        let bots = BotStore(profiles: [bot])
        let settingsStore = TestStores.settingsStore(appSettings: appSettings, serverStore: serverStore, bots: bots)
        await settingsStore.performLaunchRestoreIfNeeded()
        bots.useStorage(UnwritableBotStorage())
        let renewed = try BotStore.renew(bot)
        await #expect(throws: BotStoreError.saveFailed) { try await settingsStore.saveBots([renewed]) }
        await settingsStore.refreshBotAccess()
        #expect(bots.profiles == [bot])
        #expect(serverStore.activePort == nil)
        #expect(await mock.activeBots.isEmpty)
        #expect(await mock.startCallCount == 1)
    }

    @Test(arguments: [false, true])
    @MainActor
    func failedMailRevocationStopsTheOldSession(changingServer: Bool) async throws {
        let suite = "SettingsStoreTests.mailRevocation.\(changingServer)"
        let (config, defaults) = MailTestSupport.isolatedSettings(suite)
        defer { defaults.removePersistentDomain(forName: suite) }
        let work = MailTestSupport.account()
        config.mailAccounts = [work]
        var bot = try BotStore.newProfile(name: "Work", client: "omp")
        bot.permissions["mail"] = .mail([work.id: ["mail_get_message"]])
        let bots = BotStore(profiles: [bot])
        let service = MockServerService()
        let server = ServerStore(serverService: service)
        let settings = TestStores.settingsStore(appSettings: config, serverStore: server, bots: bots)
        let mail = MailAccountsStore(appSettings: config, settingsStore: settings, serverStore: server,
                                     credentials: MockMailCredentialStore(), core: MockMailCoreService())
        await settings.applyMCPEnabledChange(true)
        #expect(await service.activeBots.first?.mailAccountTools[work.id] == ["mail_get_message"])
        bots.useStorage(UnwritableBotStorage())
        if changingServer {
            var edit = MailAccountDraft(account: work)
            edit.preset = .gmail
            let review = try await mail.verifyEdit(edit, for: work, password: MailTestSupport.password)
            #expect(await mail.save(review) == .botAccess)
        } else {
            await mail.removeAccount(work)
            #expect(mail.lastError == MailAccountFailure.botAccess.title)
        }
        await settings.refreshBotAccess()
        #expect(await service.activeBots.isEmpty)
        #expect(!AppSettings(defaults: defaults).mcpEnabled)
        #expect(config.mailAccounts == [work])
        #expect(bots.profiles == [bot])
    }

    @Test
    @MainActor
    func rotationReportsRestartFailureAndRetryNeverRestoresOldToken() async throws {
        let suiteName = "SettingsStoreTests.rotationRestartFailure"
        let defaults = try #require(UserDefaults(suiteName: suiteName))
        defaults.removePersistentDomain(forName: suiteName)
        let appSettings = AppSettings(defaults: defaults)
        appSettings.mcpEnabled = true

        let mock = MockServerService()
        let serverStore = ServerStore(serverService: mock)
        let bot = TestStores.bot(.mapkit, ["mapkit_search_places"])
        let settingsStore = TestStores.settingsStore(
            appSettings: appSettings, serverStore: serverStore, bots: BotStore(profiles: [bot])
        )
        await settingsStore.performLaunchRestoreIfNeeded()
        try #require(serverStore.runState == .running)
        let failure = ServerOperationError(message: "failed to bind server: port in use")
        await mock.setStartError(failure)
        let renewed = try BotStore.renew(bot)
        await #expect(throws: failure) { try await settingsStore.saveBots([renewed]) }
        #expect(settingsStore.canConfigureAgent == false)
        #expect(await mock.activeBots.isEmpty)
        #expect(serverStore.lastError == "failed to bind server: port in use")
        await mock.setStartError(nil)
        await settingsStore.toggleServer()
        #expect(await mock.activeBots.first?.bearerToken == renewed.token)
    }

    @Test
    @MainActor
    func applyMCPEnabledChangeDoesNotDoubleStartAfterLaunchRestore() async throws {
        let suiteName = "SettingsStoreTests.launchRestoreNoDoubleStart"
        let defaults = try #require(UserDefaults(suiteName: suiteName))
        defaults.removePersistentDomain(forName: suiteName)
        let appSettings = AppSettings(defaults: defaults)
        appSettings.mcpEnabled = true

        let mock = MockServerService()
        await mock.setRefreshResult(.running)
        let serverStore = ServerStore(serverService: mock)
        let settingsStore = TestStores.settingsStore(appSettings: appSettings, serverStore: serverStore)

        await settingsStore.performLaunchRestoreIfNeeded()
        await settingsStore.applyMCPEnabledChange(true)

        #expect(await mock.startCallCount == 1)
    }
}
