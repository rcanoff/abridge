@testable import ABridge
import Foundation
import Testing

@Suite("ServerStore")
struct ServerStoreTests {
    @Test
    @MainActor
    func refreshStatusMapsRunning() async {
        let mock = MockServerService()
        await mock.setRefreshResult(.running)
        let store = ServerStore(serverService: mock)

        await store.refreshStatus()

        #expect(store.runState == .running)
        #expect(store.lastError == nil)
    }

    @Test
    @MainActor
    func refreshStatusMapsStopped() async {
        let mock = MockServerService()
        await mock.setRefreshResult(.stopped)
        let store = ServerStore(serverService: mock)

        await store.refreshStatus()

        #expect(store.runState == .stopped)
        #expect(store.lastError == nil)
    }

    @Test
    @MainActor
    func startServerSuccessUpdatesRunningState() async {
        let mock = MockServerService()
        await mock.setRefreshResult(.running)
        let store = ServerStore(serverService: mock)

        await store.startServer(port: 3020, bots: [])

        #expect(store.runState == .running)
        #expect(store.isStarting == false)
        #expect(store.lastError == nil)
        #expect(store.activePort == 3020)
        #expect(await mock.activeBots.isEmpty)
        #expect(await mock.lastEnabledCapabilities == [])
        #expect(await mock.startCallCount == 1)
        #expect(await mock.lastStartHost == "127.0.0.1")
        #expect(await mock.lastStartPort == 3020)
    }

    @Test
    @MainActor
    func startServerFailureSetsLastError() async {
        let mock = MockServerService()
        await mock.setStartError(ServerOperationError(message: "failed to bind server: port in use"))
        let store = ServerStore(serverService: mock)

        await store.startServer(port: 3020, bots: [])

        #expect(store.lastError == "failed to bind server: port in use")
        #expect(store.isStarting == false)
        #expect(store.runState == .error("failed to bind server: port in use"))
    }

    @Test
    @MainActor
    func stopServerClearsRunningState() async {
        let mock = MockServerService()
        await mock.setRefreshResult(.running)
        let store = ServerStore(serverService: mock)
        await store.startServer(port: 3020, bots: [])

        await store.stopServer()

        #expect(store.runState == .stopped)
        #expect(store.lastError == nil)
        #expect(await mock.stopCallCount == 1)
    }

    @Test
    @MainActor
    func rotatingOneTokenReplacesTheRunningSnapshot() async {
        let mock = MockServerService()
        let store = ServerStore(serverService: mock)
        var first = BotAccess(botId: "first", bearerToken: "old", toolNames: ["mapkit_search_places"],
                              reminderListIds: nil, calendarIds: nil, mailAccountTools: [:])
        let second = BotAccess(botId: "second", bearerToken: "other", toolNames: ["vision_detect_barcodes"],
                               reminderListIds: nil, calendarIds: nil, mailAccountTools: [:])
        await store.startServer(port: 3020, bots: [first, second])
        first.bearerToken = "new"
        await store.startServer(port: 3020, bots: [first, second])

        #expect(store.runState == .running)
        #expect(await mock.activeBots == [first, second])
        #expect(await mock.stopCallCount == 1)
        #expect(await mock.startCallCount == 2)
    }

    @Test
    @MainActor
    func loggingChangeWhileBindingAppliesToTheNewHandle() async {
        let mock = MockServerService()
        let held = await mock.enableStartHold()
        let store = ServerStore(serverService: mock)
        let starting = Task { await store.startServer(port: 3020, bots: []) }
        for await _ in held {
            break
        }
        await store.setUsageLoggingEnabled(false)
        await mock.releaseHeldStart()
        await starting.value

        #expect(await mock.usageLoggingEnabledState == false)
        #expect(store.runState == .running)
    }

    @Test
    @MainActor
    func refreshStatusPreservesStartupErrorWhenServiceReportsStopped() async {
        let mock = MockServerService()
        await mock.setStartError(ServerOperationError(message: "failed to bind server: port in use"))
        await mock.setRefreshResult(.stopped)
        let store = ServerStore(serverService: mock)

        await store.startServer(port: 3020, bots: [])

        #expect(store.runState == .error("failed to bind server: port in use"))
        #expect(store.lastError == "failed to bind server: port in use")

        await store.refreshStatus()

        #expect(store.runState == .error("failed to bind server: port in use"))
        #expect(store.lastError == "failed to bind server: port in use")
    }

    @Test
    @MainActor
    func stopServerClearsStartupErrorState() async {
        let mock = MockServerService()
        await mock.setStartError(ServerOperationError(message: "failed to bind server: port in use"))
        let store = ServerStore(serverService: mock)

        await store.startServer(port: 3020, bots: [])

        await store.stopServer()

        #expect(store.runState == .stopped)
        #expect(store.lastError == nil)
    }

    @Test
    @MainActor
    func startServerGuardsDoubleStartWhileRunning() async {
        let mock = MockServerService()
        await mock.setRefreshResult(.running)
        let store = ServerStore(serverService: mock)
        await store.startServer(port: 3020, bots: [])

        await store.startServer(port: 3020, bots: [])

        #expect(await mock.startCallCount == 1)
    }
}
