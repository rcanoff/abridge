@testable import ABridge
import Foundation
import Testing

@Suite("Native server controls")
@MainActor
struct ServerControlTests {
    @Test
    func revocationWinsWhileTheFirstBindIsSuspended() async {
        let mock = MockServerService()
        let held = await mock.enableStartHold()
        let server = ServerStore(serverService: mock)
        let first = Task { await server.startServer(port: 3020, enabledCapabilities: ["messages.send"]) }
        for await _ in held {
            break
        }
        #expect(server.activePort == nil)
        Task { await mock.releaseHeldStart() }
        await server.restartServer(port: 3020, enabledCapabilities: ["diagnostics.read"])
        await first.value
        #expect(await mock.lastEnabledCapabilities == ["diagnostics.read"])
        #expect(await mock.stopCallCount == 1)
        #expect(server.activePort == 3020)
        #expect(server.runState == .running)
    }

    @Test
    func disablingDuringStartupDoesNotPublishCredentials() async {
        let mock = MockServerService()
        let held = await mock.enableStartHold()
        let server = ServerStore(serverService: mock)
        let first = Task { await server.startServer(port: 3020, enabledCapabilities: []) }
        for await _ in held {
            break
        }
        Task { await mock.releaseHeldStart() }
        await server.stopServer()
        await first.value
        #expect(server.runState == .stopped)
        #expect(server.activePort == nil)
        #expect(await mock.activeBearerToken() == nil)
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
        #expect(await mock.startCallCount == 1)
        await settings.toggleServer()
        #expect(server.activePort == 4123)
        #expect(settings.canConfigureAgent)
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
        #expect(settings.copyBearerToken() == nil)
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
        let old = ClientHandshake(clientId: "omp", timestampUtc: "2026-01-19T13:00:00.000Z", count: 1)
        let other = ClientHandshake(clientId: "codex", timestampUtc: "2026-01-19T13:01:00.000Z", count: 2)
        #expect(!AgentHarness.omp.hasConnected(in: [old, other], after: 1))
        #expect(AgentHarness.codex.hasConnected(in: [old, other], after: 1))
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
    func scopeOnlyChangesReplaceTheServerSnapshot() async throws {
        let suite = UUID().uuidString
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let sharing = CalendarSharingStore(defaults: defaults) { _ in [] }
        sharing.setSharedIdentifiers(["home"], for: .eventCalendars)
        let mock = MockServerService()
        let server = ServerStore(serverService: mock, calendarSharingStore: sharing)
        await server.startServer(port: 3020, enabledCapabilities: ["eventkit.events.read"])
        sharing.setSharedIdentifiers(["work"], for: .eventCalendars)
        #expect(await mock.lastCalendarScope[.eventCalendars] == ["home"])
        await server.startServer(port: 3020, enabledCapabilities: ["eventkit.events.read"])
        #expect(await mock.lastCalendarScope[.eventCalendars] == ["work"])
        #expect(await mock.stopCallCount == 1)
    }

    @Test
    func aNewConfigurationCannotHideFailedRotation() async {
        let mock = MockServerService()
        let server = ServerStore(serverService: mock)
        await server.startServer(port: 3020, enabledCapabilities: [])
        await mock.setResetBearerTokenError(.init(message: "Rotation denied"))
        let held = await mock.holdRotation()
        let reset = Task {
            await server.resetBearerToken(port: 3020, enabledCapabilities: [], restartIfRunning: true)
        }
        for await _ in held {
            break
        }
        Task { await mock.resumeRotation() }
        await server.startServer(port: 4100, enabledCapabilities: [])
        await reset.value
        #expect(server.lastError == "Rotation denied")
        #expect(server.activePort == nil)
        #expect(await mock.startCallCount == 1)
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
