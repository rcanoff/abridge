@testable import ABridge
import Foundation
import SwiftUI
import Testing

@Suite("MenuBarNativeMenu")
struct MenuBarNativeMenuTests {
    @Test(arguments: [
        (ServerRunState.running, false, "MCP Server Running", Color.green, ("checkmark.circle.fill", "pause.fill")),
        (.stopped, false, "MCP Server Stopped", .red, ("stop.circle.fill", "play.fill")),
        (.stopped, true, "MCP Server Paused", .orange, ("pause.circle.fill", "play.fill")),
        (.running, true, "MCP Server Paused", .orange, ("pause.circle.fill", "play.fill")),
        (.starting, false, "MCP Server Starting…", .yellow, ("clock.fill", "hourglass")),
        (.error("busy"), false, "MCP Server Error", .red, ("exclamationmark.triangle.fill", "arrow.clockwise")),
        (.error(""), false, "MCP Server Error", .red, ("exclamationmark.triangle.fill", "arrow.clockwise")),
    ])
    @MainActor
    func serverMenuDistinguishesStatusFromNextAction(
        state: ServerRunState, paused: Bool, label: String, color: Color, symbols: (status: String, action: String)
    ) {
        let status = MenuBarServerStatus(state, isPaused: paused)
        #expect(status.label == label)
        #expect(status.color == color)
        #expect(status.symbol == symbols.status)
        #expect(status.actionSymbol == symbols.action)
        #expect(NSImage(systemSymbolName: status.symbol, accessibilityDescription: nil) != nil)
        #expect(NSImage(systemSymbolName: status.actionSymbol, accessibilityDescription: nil) != nil)
    }

    @Test
    func endpointURLUsesConfiguredPort() {
        #expect(MenuBarEndpointFormatting.endpointURL(port: 4242) == "http://127.0.0.1:4242/mcp")
    }

    @Test
    @MainActor
    func quitIsDisabledWhenServerStoreReportsStarting() async {
        let mock = MockServerService()
        await mock.setRefreshResult(.starting)
        let serverStore = ServerStore(serverService: mock)

        await serverStore.refreshStatus()

        #expect(AppQuitCoordinator.isQuitDisabled(serverStore: serverStore))
    }

    @Test
    @MainActor
    func quitIsDisabledWhileServerStoreIsStartingServer() async {
        let mock = MockServerService()
        let startEntered = await mock.enableStartHold()
        await mock.setRefreshResult(.running)
        let serverStore = ServerStore(serverService: mock)
        let startTask = Task { await serverStore.startServer(port: 3020, bots: []) }

        for await _ in startEntered {
            #expect(AppQuitCoordinator.isQuitDisabled(serverStore: serverStore))
            break
        }

        await mock.releaseHeldStart()
        await startTask.value
        #expect(AppQuitCoordinator.isQuitDisabled(serverStore: serverStore) == false)
    }

    @Test(arguments: [ServerRunState.stopped, ServerRunState.running])
    @MainActor
    func quitIsEnabledWhenServerStoreIsIdle(runState: ServerRunState) async {
        let mock = MockServerService()
        await mock.setRefreshResult(runState)
        let serverStore = ServerStore(serverService: mock)

        await serverStore.refreshStatus()

        #expect(AppQuitCoordinator.isQuitDisabled(serverStore: serverStore) == false)
    }
}
