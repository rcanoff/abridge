@testable import ABridge
import Foundation
import Testing

@MainActor
struct LiveAccessTests {
    private let service = MockServerService()
    private let work = BotAccess(botId: "work", bearerToken: "second", toolNames: ["eventkit_events_list_events"],
                                 reminderListIds: nil, calendarIds: ["work"], mailAccountTools: [:])
    private let home = BotAccess(botId: "home", bearerToken: "first", toolNames: ["eventkit_events_list_events"],
                                 reminderListIds: nil, calendarIds: ["home"], mailAccountTools: [:])

    @Test
    func changingSelectedCardsKeepsTheOtherLocalAgentsApprovalValid() async {
        let server = ServerStore(serverService: service)
        var editor = BotAccess(botId: "editor", bearerToken: "first", toolNames: ["contacts_update_contact"],
                               reminderListIds: nil, calendarIds: nil, mailAccountTools: [:],
                               approvals: BotApprovals(toolNames: ["contacts_update_contact"], mailAccountTools: [:]),
                               contactIds: ["a"])
        var sibling = editor
        sibling.botId = "sibling"
        sibling.bearerToken = "second"
        await server.startServer(port: 3020, bots: [editor, sibling])
        let previous = editor
        editor.contactIds = ["b"]
        let entered = await service.holdAccessUpdate()
        let change = Task { await server.startServer(port: 3020, bots: [editor, sibling]) }
        for await _ in entered { break }
        #expect(!server.isServing(previous, accounts: [], remote: nil))
        #expect(!server.isServing(editor, accounts: [], remote: nil))
        #expect(server.isServing(sibling, accounts: [], remote: nil))
        await service.resumeAccessUpdate()
        await change.value
        #expect(server.isServing(editor, accounts: [], remote: nil))
        #expect(server.isServing(sibling, accounts: [], remote: nil))
        #expect(await service.activeBots == [editor, sibling])
        #expect(await service.stopCallCount == 0)
    }

    @Test
    func anUnrelatedAccessChangeKeepsTheListenerAndInvitationGeneration() async {
        let server = ServerStore(serverService: service)
        let host = RemoteHost(secret: Data(repeating: 3, count: 64), regionId: 7)
        let first = RemoteDevice(id: String(repeating: "a", count: 64), name: "Grok", botID: home.botId)
        let second = RemoteDevice(id: String(repeating: "b", count: 64), name: "Grok", botID: work.botId)
        let pair = RemoteAccess(host: host, devices: [first, second])
        await server.startServer(port: 3020, bots: [home, work], remote: pair)
        let generation = server.generation
        var paused = first
        paused.isPaused = true
        let one = RemoteAccess(host: host, devices: [paused, second])
        let entered = await service.holdAccessUpdate()
        let change = Task { await server.startServer(port: 3020, bots: [home, work], remote: one) }
        for await _ in entered { break }
        #expect(server.isServing(work, accounts: [], remote: one))
        #expect(!server.isServing(home, accounts: [], remote: one))
        await service.resumeAccessUpdate()
        await change.value
        #expect(await service.activeRemote?.peers.map(\.botId) == [work.botId])
        #expect(server.isServing(work, accounts: [], remote: one))
        let last = RemoteAccess(host: host, devices: [second])
        await server.startServer(port: 3020, bots: [work], remote: last)
        #expect(server.generation == generation)
        #expect(await service.activeBots == [work])
        #expect(await service.activeRemote?.devices == [second])
        #expect(await service.startCallCount == 1)
        #expect(await service.stopCallCount == 0)
        #expect(server.activePort == 3020)
        await server.stopServer()
    }

    @Test
    func renamingADeviceKeepsApprovalsBoundToTheSamePeer() async {
        let server = ServerStore(serverService: service)
        let host = RemoteHost(secret: Data(repeating: 3, count: 64), regionId: 7)
        let peer = RemoteDevice(id: String(repeating: "a", count: 64), name: "Grok", botID: home.botId)
        let original = RemoteAccess(host: host, devices: [peer])
        await server.startServer(port: 3020, bots: [home, work], remote: original)
        let renamed = RemoteDevice(id: peer.id, name: "Personal", botID: home.botId)
        let updated = RemoteAccess(host: host, devices: [renamed])
        #expect(server.isServing(home, accounts: [], remote: updated))
        #expect(server.isServing(work, accounts: [], remote: updated))
        let other = RemoteDevice(id: String(repeating: "b", count: 64), name: "Personal", botID: home.botId)
        #expect(!server.isServing(home, accounts: [], remote: RemoteAccess(host: host, devices: [other])))
        await server.stopServer()
    }

    @Test
    func aLiveUpdateAppliesLoggingWithoutReplayingItOverANewerChoice() async {
        let server = ServerStore(serverService: service)
        let remote = RemoteAccess()
        await server.startServer(port: 3020, bots: [home], remote: remote)
        await server.startServer(port: 3020, bots: [home, work], usageLoggingEnabled: false, remote: remote)
        #expect(await server.usageLoggingEnabled() == false)
        let entered = await service.holdAccessUpdate()
        let change = Task { await server.startServer(port: 3020, bots: [work], remote: remote) }
        for await _ in entered { break }
        await server.setUsageLoggingEnabled(false)
        await service.resumeAccessUpdate()
        await change.value
        #expect(await server.usageLoggingEnabled() == false)
        #expect(await service.activeBots == [work])
        #expect(await service.startCallCount == 1)
        #expect(await service.stopCallCount == 0)
        await server.stopServer()
    }

    @Test
    func offThenOnCannotSkipTheIntermediateRevocation() async {
        let server = ServerStore(serverService: service)
        await server.startServer(port: 3020, bots: [home], remote: RemoteAccess())
        let generation = server.generation
        let entered = await service.holdAccessUpdate()
        let off = Task { await server.startServer(port: 3020, bots: [home]) }
        for await _ in entered { break }
        #expect(server.activePort == 3020)
        // The MainActor cannot release the first update until the second call suspends.
        let resume = Task { await service.resumeAccessUpdate() }
        await server.startServer(port: 3020, bots: [home], remote: RemoteAccess())
        await off.value
        await resume.value
        #expect(await service.remoteTransitions == [false, true])
        #expect(server.generation != generation)
        #expect(await service.activeBots == [home])
        #expect(await service.stopCallCount == 0)
        await server.stopServer()
    }

    @Test(arguments: [false, true])
    func stopWinsAgainstAnInFlightUpdate(fail: Bool) async {
        let server = ServerStore(serverService: service)
        await server.startServer(port: 3020, bots: [home, work], remote: RemoteAccess())
        let entered = await service.holdAccessUpdate()
        let change = Task { await server.startServer(port: 3020, bots: [work], remote: RemoteAccess()) }
        for await _ in entered { break }
        if fail { await service.failAccessUpdate() }
        let resume = Task { await service.resumeAccessUpdate() }
        await server.stopServer()
        await resume.value
        await change.value
        #expect(server.runState == .stopped)
        #expect(server.lastError == nil)
        #expect(server.activePort == nil)
        #expect(await service.activeBots.isEmpty)
        #expect(await service.activeRemote == nil)
        #expect(await service.stopCallCount == 1)
    }

    @Test
    func explicitStopSupersedesAnUpdateFailureWhileTheHandleIsClosing() async {
        let server = ServerStore(serverService: service)
        await server.startServer(port: 3020, bots: [home, work], remote: RemoteAccess())
        await service.failAccessUpdate()
        let entered = await service.holdStop()
        let change = Task { await server.startServer(port: 3020, bots: [work], remote: RemoteAccess()) }
        for await _ in entered { break }
        let resume = Task { await service.resumeStop() }
        await server.stopServer()
        await resume.value
        await change.value
        #expect(server.runState == .stopped)
        #expect(server.lastError == nil)
        #expect(await service.stopCallCount == 1)
    }

    @Test
    func anUnappliedRevocationRetiresTheOldHandleInsteadOfContinuingToServe() async {
        let server = ServerStore(serverService: service)
        await server.startServer(port: 3020, bots: [home, work], remote: RemoteAccess())
        await service.failAccessUpdate()
        await server.startServer(port: 3020, bots: [work], remote: RemoteAccess())
        #expect(server.lastError == "access update failed")
        #expect(server.activePort == nil)
        #expect(await service.activeBots.isEmpty)
        #expect(await service.activeRemote == nil)
        #expect(await service.stopCallCount == 1)
    }
}
