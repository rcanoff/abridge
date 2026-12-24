@testable import ABridge
import Foundation
import Testing

@Suite("Native server controls")
@MainActor
struct ServerControlTests {
    @Test(arguments: [false, true])
    func deletingABotRemovesOnlyItsCredentialsAndCannotBeUndoneByAStaleEdit(revoked: Bool) async throws {
        let suite = UUID().uuidString
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let appSettings = AppSettings(defaults: defaults)
        let storage = MockBearerTokenStore()
        let bots = BotStore(settings: appSettings, calendars: nil, storage: storage)
        let mock = MockServerService()
        let settings = TestStores.settingsStore(
            appSettings: appSettings, serverStore: ServerStore(serverService: mock), bots: bots
        )
        let context = BotContext(
            settings: settings, app: TestStores.appStore(),
            calendars: CalendarSharingStore(defaults: defaults) { _ in [] }, workspace: BotWorkspace()
        )
        let first = try BotStore.newProfile(name: "First", client: "omp")
        var target = TestStores.bot(.mapkit, ["mapkit_search_places"])
        if revoked { target.token = nil }
        let last = try BotStore.newProfile(name: "Last", client: "omp")
        try bots.replace([first, target, last])
        await settings.applyMCPEnabledChange(true)
        context.choose(target, tab: .token)
        #expect(await mock.activeBots.contains { $0.botId == target.id } == !revoked)

        try await context.delete(target)
        #expect(context.selected?.id == last.id)
        #expect(context.workspace.tab == .permissions)
        #expect(await mock.activeBots.map(\.botId) == [first.id, last.id])
        await #expect(throws: BotStoreError.invalidProfile) { try await context.save(target, event: "Stale edit") }
        #expect(BotStore(settings: appSettings, calendars: nil, storage: storage).profiles == [first, last])

        try await context.delete(last)
        #expect(context.selected?.id == first.id)
        #expect(await mock.activeBots.first?.bearerToken == first.token)
        try await context.delete(first)
        #expect(context.selected == nil)
        #expect(context.workspace.selectedID == nil)
        #expect(await mock.activeBots.isEmpty)
        #expect(BotStore(settings: appSettings, calendars: nil, storage: storage).profiles.isEmpty)
    }

    @Test(arguments: [false, true])
    func deletionDistinguishesAStorageFailureFromAFailedAccessUpdate(writeFails: Bool) async throws {
        let suite = UUID().uuidString
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let mock = MockServerService()
        let target = try BotStore.newProfile(name: "Temporary", client: "dot")
        let survivor = try BotStore.newProfile(name: "Keep", client: "omp")
        let bots = BotStore(profiles: [target, survivor])
        let settings = TestStores.settingsStore(
            appSettings: AppSettings(defaults: defaults), serverStore: ServerStore(serverService: mock), bots: bots
        )
        let context = BotContext(
            settings: settings, app: TestStores.appStore(),
            calendars: CalendarSharingStore(defaults: defaults) { _ in [] }, workspace: BotWorkspace()
        )
        await settings.applyMCPEnabledChange(true)
        context.choose(target)
        if writeFails {
            bots.useStorage(UnwritableBotStorage())
            await #expect(throws: BotStoreError.saveFailed) { try await context.delete(target) }
            #expect(context.selected == target)
            #expect(bots.profiles == [target, survivor])
        } else {
            await mock.failAccessUpdate()
            try await context.delete(target)
            #expect(context.selected == survivor)
            #expect(bots.profiles == [survivor])
            #expect(context.workspace.error?.title == "Agent deleted, but the server couldn’t update access")
            #expect(context.workspace.error?.message == "access update failed")
        }
        #expect(await mock.activeBots.isEmpty)
    }

    @Test(arguments: ["dot", "grok-bot"])
    func savedRemoteAgentCanRecoverFromAServerFailureWithoutCreatingAnotherAgent(client: String) async throws {
        let domain = UUID().uuidString
        let defaults = try #require(UserDefaults(suiteName: domain))
        defer { defaults.removePersistentDomain(forName: domain) }
        let service = MockServerService()
        let first = try BotStore.newProfile(name: "Local", client: "omp")
        let settings = TestStores.settingsStore(
            appSettings: AppSettings(defaults: defaults), serverStore: ServerStore(serverService: service),
            bots: BotStore(profiles: [first])
        )
        let context = BotContext(
            settings: settings, app: TestStores.appStore(),
            calendars: CalendarSharingStore(defaults: defaults) { _ in [] }, workspace: BotWorkspace()
        )
        settings.appSettings.experimentalFeaturesEnabled = true
        settings.appSettings.remoteAccessEnabled = true
        await settings.applyMCPEnabledChange(true)
        context.choose(first)
        await service.failAccessUpdate()
        let agent = try await context.create(name: "Chief", client: client, copying: nil)

        #expect(context.profiles.map(\.id) == [first.id, agent.id])
        #expect(context.selected?.id == first.id)
        #expect(!settings.canConfigureAgent)
        context.choose(agent)
        context.beginRemoteSetup(for: agent)
        #expect(settings.selectedTab == .mcp)
        #expect(context.returningAgent?.id == agent.id)
        #expect(context.activeSetup == nil)

        await settings.toggleServer()
        context.continueRemoteSetup()
        #expect(context.settings.selectedTab == .overview)
        #expect(context.workspace.tab == .connection)
        #expect(context.activeSetup?.botID == (client == "dot" ? agent.id : nil))
        #expect(context.selected?.permissions.isEmpty == true)
        #expect(context.profiles.map(\.id) == [first.id, agent.id])
    }

    @Test
    func revocationWinsWhileTheFirstBindIsSuspended() async throws {
        let mock = MockServerService()
        let held = await mock.enableStartHold()
        let server = ServerStore(serverService: mock)
        let suite = UUID().uuidString
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        var bot = TestStores.bot(.mapkit, ["mapkit_search_places"])
        let settings = TestStores.settingsStore(
            appSettings: AppSettings(defaults: defaults), serverStore: server, bots: BotStore(profiles: [bot])
        )
        let first = Task { await settings.applyMCPEnabledChange(true) }
        for await _ in held {
            break
        }
        #expect(server.activePort == nil)
        Task { await mock.releaseHeldStart() }
        bot.token = nil
        try await settings.saveBots([bot])
        await first.value
        #expect(await mock.lastEnabledCapabilities == [])
        #expect(await mock.activeBots.isEmpty)
        #expect(await mock.stopCallCount == 1)
        #expect(server.activePort == 3020)
        #expect(server.runState == .running)
    }

    @Test
    func disablingDuringStartupDoesNotPublishCredentials() async {
        let mock = MockServerService()
        let held = await mock.enableStartHold()
        let server = ServerStore(serverService: mock)
        let bot = BotAccess(botId: "test", bearerToken: "secret", toolNames: ["mapkit_search_places"],
                            reminderListIds: nil, calendarIds: nil, mailAccountTools: [:])
        let first = Task { await server.startServer(port: 3020, bots: [bot]) }
        for await _ in held {
            break
        }
        Task { await mock.releaseHeldStart() }
        await server.stopServer()
        await first.value
        #expect(server.runState == .stopped)
        #expect(server.activePort == nil)
        #expect(await mock.activeBots.isEmpty)
    }

    @Test
    func pauseBlocksReconfigurationUntilExplicitResume() async throws {
        let mock = MockServerService()
        let server = ServerStore(serverService: mock)
        let suite = UUID().uuidString
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let settings = TestStores.settingsStore(appSettings: AppSettings(defaults: defaults), serverStore: server)
        await settings.applyMCPEnabledChange(true)
        #expect(settings.canConfigureAgent)
        await settings.toggleServer()
        #expect(settings.appSettings.mcpEnabled)
        #expect(settings.isPaused)
        #expect(!settings.canConfigureAgent)
        await settings.applyPortChange(4123)
        await settings.applyMailAccountsChange()
        let bot = TestStores.bot(.mapkit, ["mapkit_search_places"])
        try await settings.saveBots([bot])
        await settings.refreshBotAccess()
        #expect(await mock.startCallCount == 1)
        await settings.toggleServer()
        #expect(server.activePort == 4123)
        #expect(settings.canConfigureAgent)
        #expect(await mock.activeBots.map(\.botId) == [bot.id])
    }

    @Test
    func busyPortNeverOffersAStaleCommandAndCanBeRetried() async throws {
        let mock = MockServerService()
        let server = ServerStore(serverService: mock)
        let suite = UUID().uuidString
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let settings = TestStores.settingsStore(appSettings: AppSettings(defaults: defaults), serverStore: server)
        await settings.applyMCPEnabledChange(true)
        await settings.applyPortChange(0)
        #expect(server.activePort == 3020)
        await mock.setStartError(.init(message: "Port in use"))
        await settings.applyPortChange(4000)
        #expect(!settings.canConfigureAgent)
        #expect(await mock.activeBots.isEmpty)
        #expect(server.activePort == nil)
        #expect(server.lastError == "Port in use")
        await mock.setStartError(nil)
        await settings.toggleServer()
        #expect(settings.canConfigureAgent)
        #expect(server.activePort == 4000)
        #expect(settings.endpointURL == "http://127.0.0.1:4000/mcp")
    }

    @Test
    func setupRequiresANewHandshakeFromTheChosenAgent() {
        let bot = BotProfile(name: "Test", client: "omp", token: "secret")
        let old = ClientHandshake(clientId: "omp", timestampUtc: "2026-01-19T13:00:00Z", count: 1, botId: bot.id)
        let other = ClientHandshake(clientId: "codex", timestampUtc: "2026-01-19T13:01:00Z", count: 2, botId: bot.id)
        #expect(bot.hasConnected(as: .omp, in: [old, other], after: 1) == false)
        #expect(bot.hasConnected(as: .codex, in: [old, other], after: 1))
    }

    @Test
    func onboardingDoesNotInterruptAnExistingConfiguration() throws {
        let suite = UUID().uuidString
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let fresh = AppSettings(defaults: defaults)
        #expect(SetupProgress.initialStep(for: fresh, defaults: defaults) == .start)
        fresh.mcpEnabled = true
        #expect(SetupProgress.initialStep(for: fresh, defaults: defaults) == nil)
        SetupProgress.apps.save(in: defaults)
        #expect(SetupProgress.initialStep(for: fresh, defaults: defaults) == .apps)
        SetupProgress.finish(in: defaults)
        #expect(SetupProgress.initialStep(for: fresh, defaults: defaults) == nil)
    }

    @Test
    func scopeOnlyChangesReplaceTheServerSnapshot() async {
        var bot = BotAccess(botId: "test", bearerToken: "secret", toolNames: ["eventkit_events_list_events"],
                            reminderListIds: nil, calendarIds: ["home"], mailAccountTools: [:])
        let mock = MockServerService()
        let server = ServerStore(serverService: mock)
        await server.startServer(port: 3020, bots: [bot])
        bot.calendarIds = ["work"]
        #expect(await mock.activeBots.first?.calendarIds == ["home"])
        await server.startServer(port: 3020, bots: [bot])
        #expect(await mock.activeBots.first?.calendarIds == ["work"])
        #expect(await mock.stopCallCount == 0)
    }

    @Test
    func aNewConfigurationCannotHideFailedRetirementDuringRotation() async throws {
        let mock = MockServerService()
        let server = ServerStore(serverService: mock)
        let suite = UUID().uuidString
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        var bot = TestStores.bot(.mapkit, ["mapkit_search_places"])
        let settings = TestStores.settingsStore(
            appSettings: AppSettings(defaults: defaults), serverStore: server, bots: BotStore(profiles: [bot])
        )
        await settings.applyMCPEnabledChange(true)
        let failure = ServerOperationError(message: "Stop failed")
        // A failed live rotation must retire the old handle, even while a port change is queued.
        await mock.failAccessUpdate()
        await mock.setStopError(failure)
        let held = await mock.holdStop()
        bot.token = "22222222222222222222222222222222"
        let reset = Task {
            try await settings.saveBots([bot])
        }
        for await _ in held {
            break
        }
        Task { await mock.resumeStop() }
        await settings.applyPortChange(4100)
        await #expect(throws: failure) { try await reset.value }
        await server.refreshStatus()
        #expect(server.lastError == "Stop failed")
        #expect(settings.canConfigureAgent == false)
        #expect(server.activePort == nil)
        #expect(await mock.startCallCount == 1)

        await settings.refreshBotAccess()
        #expect(await mock.stopCallCount == 2)
        #expect(await mock.startCallCount == 1)
        #expect(server.activePort == nil)
        #expect(server.lastError == "Stop failed")
    }

    @Test
    func activityKeepsTheNewestEventsAcrossReplacementAndCanBeCleared() {
        let event = UsageAuditEntry(timestampUtc: "2026-01-19T10:00:00.000Z", eventType: "server_stop",
                                    toolName: nil, success: true, durationMs: nil)
        let failure = UsageAuditEntry(timestampUtc: "2026-01-19T11:00:00.000Z", eventType: "tool_call",
                                      toolName: "messages_send_message", success: false, durationMs: 42)
        var history = ActivityHistory()
        history.archive(Array(repeating: event, count: 110))
        let combined = history.including([failure])
        #expect(combined.count == 100)
        #expect(combined.last == failure)
        #expect(ActivityFilter.failures.entries(in: combined) == [failure])
        history.clear()
        #expect(history.including([]).isEmpty)
    }
}
