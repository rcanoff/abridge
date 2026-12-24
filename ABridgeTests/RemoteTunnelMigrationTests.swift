@testable import ABridge
import Foundation
import Testing

/// Saved Dot tunnels compete with computers for an agent's one remote slot.
extension RemoteMigrationTests {
    @Test(arguments: [OpenAITunnel.Mode.draft, .prepared, .active, .paused, .removing], ["dot", "custom"])
    func aCurrentDotTunnelWinsUnlessItIsBeingRemoved(mode: OpenAITunnel.Mode, client: String) throws {
        let (one, two) = (bot("a", client: client), bot("b"))
        let tunnel = OpenAITunnel(id: "tunnel_" + String(repeating: "a", count: 32), issued: one.issued, mode: mode)
        settings.openAITunnels = [one.id: tunnel]
        try storage.saveBearerToken(record([one, two], devices: [device("a", one), device("b", two)].map(fields)))
        let store = open()
        #expect(store.device(for: one.id) == (mode == .removing ? device("a", one) : nil))
        #expect(store.device(for: two.id) == device("b", two))
        #expect(store.remote?.host == host)
        #expect(settings.openAITunnels == [one.id: tunnel])
        #expect(open().remote == store.remote)
    }

    @Test(arguments: [OpenAITunnel.Mode.draft, .prepared, .active, .paused, .removing], [false, true])
    func pausedRecordsRefuseADotTunnelUnlessItIsBeingRemoved(mode: OpenAITunnel.Mode, asks: Bool) throws {
        var one = bot("a")
        if asks {
            one.permissions["contacts"] = BotGrant(enabled: true, tools: [edit], askTools: [edit])
        }
        let tunnel = OpenAITunnel(id: "tunnel_" + String(repeating: "a", count: 32), issued: one.issued, mode: mode)
        settings.openAITunnels = [one.id: tunnel]
        let paused = fields(device("a", one)).merging(["isPaused": true]) { $1 }
        let raw = try record([one], devices: [paused], version: asks ? 5 : 4)
        try storage.saveBearerToken(raw)
        let store = open()
        #expect((store.loadError == nil) == (mode == .removing))
        #expect(store.profiles == (mode == .removing ? [one] : []))
        #expect(store.device(for: one.id)?.isPaused == (mode == .removing ? true : nil))
        #expect(try storage.loadBearerToken() == raw)
        #expect(settings.openAITunnels == [one.id: tunnel])
    }

    @Test
    func aStaleDotTunnelDoesNotDisplaceAComputer() throws {
        let id = "tunnel_" + String(repeating: "a", count: 32)
        let (dot, custom) = (bot("a"), bot("b", client: "custom"))
        let raw = try record([dot, custom], devices: [device("a", dot), device("b", custom)].map(fields))
        for tunnels in [
            [dot.id: OpenAITunnel(id: id, issued: dot.issued.addingTimeInterval(-1), mode: .active)],
            [dot.id: OpenAITunnel(id: "tunnel_bad", issued: dot.issued, mode: .active)],
            ["deleted-agent": OpenAITunnel(id: id, issued: dot.issued, mode: .active)],
        ] {
            settings.openAITunnels = tunnels
            try storage.saveBearerToken(raw)
            #expect(open().remote?.devices == [device("a", dot), device("b", custom)])
            if tunnels[dot.id] != nil {
                #expect(settings.openAITunnels[dot.id]?.mode == .removing)
            }
            #expect(try storage.loadBearerToken() == raw)
        }
    }

    @Test(arguments: [false, true])
    func aDuplicateTunnelIDKeepsTheComputerAndStartsNoOtherTunnel(paused: Bool) throws {
        let id = "tunnel_" + String(repeating: "a", count: 32)
        let (one, two) = (bot("a"), bot("b"))
        let computer = fields(device("a", one)).merging(["isPaused": paused]) { $1 }
        let raw = try record([one, two], devices: [computer], version: paused ? 4 : 2)
        let stale = one.issued.addingTimeInterval(-1)
        for own in [
            OpenAITunnel(id: id, issued: one.issued, mode: .active),
            OpenAITunnel(id: id, issued: stale, mode: .active),
            OpenAITunnel(id: "tunnel_bad", issued: one.issued, mode: .draft),
            OpenAITunnel(id: id, issued: one.issued, mode: .removing),
        ] {
            let other = OpenAITunnel(id: own.id, issued: two.issued, mode: .active)
            settings.openAITunnels = [one.id: own, two.id: other]
            try storage.saveBearerToken(raw)
            // The second launch must not undo the first.
            for store in [open(), open()] {
                #expect(store.loadError == nil)
                #expect(store.remote?.devices.map(\.id) == [device("a", one).id])
                #expect(store.device(for: one.id)?.isPaused == paused)
                #expect(settings.openAITunnels[one.id]?.mode == .removing)
                #expect(settings.openAITunnels[two.id]?.mode == .paused)
            }
            #expect(settings.openAITunnels.mapValues(\.id) == [one.id: own.id, two.id: own.id])
            #expect(try storage.loadBearerToken() == raw)
            try finishRemoval(of: own.id, from: one, keeping: two)
            #expect(open().device(for: one.id)?.isPaused == paused)
            #expect(try storage.loadBearerToken() == raw)
        }
    }

    @Test(arguments: [OpenAITunnel.Mode.removing, .active])
    func clearingADuplicateWithNoPairedComputersDoesNotEnableItsSibling(mode: OpenAITunnel.Mode) throws {
        let (one, two) = (bot("a"), bot("b"))
        let id = TunnelFixture.firstID
        let issued = mode == .removing ? one.issued : one.issued.addingTimeInterval(-1)
        settings.experimentalFeaturesEnabled = true
        settings.remoteAccessEnabled = true
        settings.openAITunnels = [
            one.id: OpenAITunnel(id: id, issued: issued, mode: mode),
            two.id: OpenAITunnel(id: id, issued: two.issued, mode: .active),
        ]
        try storage.saveBearerToken(BotRecord(validating: [one, two]).encoded())
        try finishRemoval(of: id, from: one, keeping: two)
        #expect(open().profiles == [one, two])
        #expect(settings.openAITunnels[two.id]?.mode == .paused)
    }

    /// Deletes the retired key, then checks that the freed tunnel ID did not restart the other agent.
    private func finishRemoval(of id: String, from one: BotProfile, keeping two: BotProfile) throws {
        let vaults = TunnelVaults()
        for bot in [one, two] {
            try vaults.storage(bot.id, id).saveBearerToken(TunnelFixture.key())
        }
        let tunnels = OpenAITunnelStore(
            settings: settings, bots: open(), server: ServerStore(serverService: TunnelService())
        ) { vaults.open($0, $1) }
        tunnels.restore()
        #expect(tunnels.removalFailed == false)
        #expect(try vaults.storage(one.id, id).loadBearerToken() == nil)
        #expect(try vaults.storage(two.id, id).loadBearerToken() != nil)
        let paused = [two.id: OpenAITunnel(id: id, issued: two.issued, mode: .paused)]
        #expect(settings.openAITunnels == paused)
        #expect(AppSettings(defaults: isolated.defaults).openAITunnels == paused)
    }

    @Test
    func aDuplicateTunnelIDDropsNeitherOfTwoPairedComputers() throws {
        let (one, two) = (bot("a"), bot("b"))
        let tunnel = OpenAITunnel(id: "tunnel_" + String(repeating: "a", count: 32), issued: one.issued, mode: .active)
        settings.openAITunnels = [one.id: tunnel, two.id: tunnel]
        let saved = [device("a", one), device("b", two), device("c", one)]
        try storage.saveBearerToken(record([one, two], devices: saved.map(fields)))
        #expect(open().remote?.devices == [device("a", one), device("b", two)])
        #expect(settings.openAITunnels.values.map(\.mode) == [.removing, .removing])
    }

    @Test(arguments: [OpenAITunnel.Mode.draft, .prepared, .active, .paused, .removing], [false, true])
    func pairingRefusesAnAgentWithASavedTunnel(mode: OpenAITunnel.Mode, pending: Bool) throws {
        let one = bot("a")
        let store = open()
        try store.replace([one])
        let raw = try storage.loadBearerToken()
        let tunnel = OpenAITunnel(id: "tunnel_" + String(repeating: "a", count: 32), issued: one.issued, mode: mode)
        settings.openAITunnels = [one.id: tunnel]
        #expect(throws: BotStoreError.invalidProfile) {
            try store.addRemoteDevice(device("a", one), host: host, pending: pending)
        }
        #expect(store.remote == nil)
        #expect(try storage.loadBearerToken() == raw)
        #expect(settings.openAITunnels == [one.id: tunnel])
    }
}

/// Each test case owns one suite instance, so its settings go away however the case ends.
final class IsolatedDefaults {
    let defaults: UserDefaults
    private let domain = UUID().uuidString

    init() throws {
        defaults = try #require(UserDefaults(suiteName: domain))
    }

    deinit {
        UserDefaults.standard.removePersistentDomain(forName: domain)
    }
}
