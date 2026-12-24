@testable import ABridge
import Foundation
import Testing

/// Shares the isolated defaults, credentials and server of `RemoteAccessTests`.
extension RemoteAccessTests {
    @Test(arguments: [
        ("0123456789abcdef", true),
        ("0123456789ABCDEF", true),
        (" \n0123456789abcdef\t\n", true),
        ("", false),
        ("0123456789abcdee", false),
        ("0123456789abcde", false),
        ("0123456789abcdefa", false),
        ("01234567 89abcdef", false),
        ("０123456789abcdef", false),
        ("0123456789abcdeg", false),
        ("fedcba9876543210", false),
    ])
    func fingerprintMatchesOnlyTheExactSixteenCharacters(entry: String, matches: Bool) {
        let peer = "0123456789abcdef" + String(repeating: "a", count: 48)
        #expect(RemotePairingSheet.fingerprintMatches(entry, peerKey: peer) == matches)
    }

    @Test
    func fingerprintOfAnotherPeerDoesNotMatch() {
        let shown = "0123456789abcdef"
        let other = "0123456789abcdee" + String(repeating: "a", count: 48)
        #expect(!RemotePairingSheet.fingerprintMatches(shown, peerKey: other))
        #expect(!RemotePairingSheet.fingerprintMatches("0123", peerKey: "0123"))
    }

    @Test
    func competingEnrollmentIsBusyBeforeAndAfterTheInvitationArrives() async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let (settings, bot) = try await ready()
        let other = try otherBot(in: settings)
        let session = PairingTestSession(peer: device("a", bot).id, host: host)
        await service.queuePairing(session, onBegin: {
            await #expect(throws: RemoteAccessError.busy) { try await settings.beginRemotePairing(for: other) }
        })
        let request = try await settings.beginRemotePairing(for: bot)
        await #expect(throws: RemoteAccessError.busy) { try await settings.beginRemotePairing(for: other) }
        #expect(settings.bots.pairing === request)
        #expect(session.isCancelled == false)
        settings.cancelRemotePairing(request)
        #expect(session.isCancelled)
        #expect(settings.bots.pairing == nil)
    }

    @Test
    func cancellingDuringAnAccessUpdateLeavesTheInvitationForTheNextAgent() async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let (settings, bot) = try await ready()
        let other = try otherBot(in: settings)
        let third = try BotStore.newProfile(name: "Third", client: "custom")
        let live = PairingTestSession(peer: device("b", other).id, host: host)
        await service.queuePairing(live)
        let entered = await service.holdAccessUpdate()
        let change = Task { try await settings.saveBots([bot, other, third]) }
        for await _ in entered { break }

        let first = Task.immediate { try await settings.beginRemotePairing(for: bot) }
        if let request = settings.bots.pairing { settings.cancelRemotePairing(request) }
        let second = Task.immediate { try await settings.beginRemotePairing(for: other) }
        await service.resumeAccessUpdate()
        try await change.value

        await #expect(throws: RemoteAccessError.interrupted) { try await first.value }
        let request = try await second.value
        #expect(request.bot == other)
        #expect(settings.bots.pairing === request)
        #expect(live.isCancelled == false)
        settings.cancelRemotePairing(request)
        #expect(live.isCancelled)
    }

    @Test
    func staleInvitationNeverEvictsTheNextEnrollment() async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let (settings, bot) = try await ready()
        let other = try otherBot(in: settings)
        let stale = PairingTestSession(peer: device("a", bot).id, host: host)
        let live = PairingTestSession(peer: device("b", other).id, host: host)
        await service.queuePairing(stale, onBegin: {
            let first = try #require(settings.bots.pairing)
            settings.cancelRemotePairing(first)
            let second = try await enroll(settings, other, live)
            settings.cancelRemotePairing(first)
            #expect(settings.bots.pairing === second)
        })
        await #expect(throws: RemoteAccessError.interrupted) { try await settings.beginRemotePairing(for: bot) }
        #expect(settings.bots.pairing?.bot == other)
        #expect(stale.isCancelled)
        #expect(live.isCancelled == false)
    }

    @Test(arguments: [OpenAITunnel.Mode.draft, .prepared, .active, .paused, .removing])
    func tunnelInAnyStateReservesItsAgent(mode: OpenAITunnel.Mode) async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let (settings, _) = try await ready()
        let dot = try otherBot(in: settings)
        let id = "tunnel_" + String(repeating: "a", count: 32)
        settings.appSettings.openAITunnels[dot.id] = OpenAITunnel(id: id, issued: dot.issued, mode: mode)
        await #expect(throws: RemoteAccessError.alreadyPaired) { try await settings.beginRemotePairing(for: dot) }
        #expect(settings.bots.pairing == nil)
    }

    @Test
    func openTunnelSetupReservesItsAgentBeforeAnIDIsSaved() async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let (settings, _) = try await ready()
        let dot = try otherBot(in: settings)
        let setup = try settings.tunnels.beginSetup(for: dot)
        await #expect(throws: RemoteAccessError.alreadyPaired) { try await settings.beginRemotePairing(for: dot) }
        settings.tunnels.endSetup(setup)
        let request = try await enroll(settings, dot, PairingTestSession(peer: device("a", dot).id, host: host))
        #expect(settings.bots.pairing === request)
    }

    @Test
    func wrongPeerIsNeverSentForApproval() async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let (settings, bot) = try await ready()
        let session = PairingTestSession(peer: device("a", bot).id, host: host, onApprove: {
            Issue.record("The unverified device was approved")
        })
        let request = try await enroll(settings, bot, session)
        await #expect(throws: RemoteAccessError.interrupted) {
            try await settings.approveRemotePairing(request, peerKey: device("b", bot).id, name: "Laptop")
        }
        #expect(session.isCancelled)
        #expect(settings.bots.pairing == nil)
        #expect(open().remote == nil)
    }

    @Test
    func changedProfileAtFinishIsNotActivated() async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let (settings, bot) = try await ready()
        let other = try otherBot(in: settings)
        let peer = device("a", bot).id
        let request = try await enroll(settings, bot, PairingTestSession(peer: peer, host: host, onFinish: {
            var changed = bot
            changed.permissions[ProviderPermissionKind.reminders.rawValue] = BotGrant(enabled: true)
            try await settings.saveBots([changed, other])
        }))
        await #expect(throws: RemoteAccessError.notActivated) {
            try await settings.approveRemotePairing(request, peerKey: peer, name: "Laptop")
        }
        #expect(settings.remoteDevices.isEmpty)
        #expect(open().remote == nil)
    }

    @Test(arguments: [false, true])
    func turningRemoteAccessOffThenOnInvalidatesAnApproval(acknowledged: Bool) async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let (settings, bot) = try await ready()
        let peer = device("a", bot).id
        let toggle: @MainActor @Sendable () async throws -> Void = {
            await settings.applyRemoteAccessChange(false)
            #expect(settings.bots.pairing == nil)
            await settings.applyRemoteAccessChange(true)
        }
        let session = acknowledged ? PairingTestSession(peer: peer, host: host, onFinish: toggle)
            : PairingTestSession(peer: peer, host: host, onApprove: toggle)
        let request = try await enroll(settings, bot, session)
        await #expect(throws: acknowledged ? RemoteAccessError.notActivated : .interrupted) {
            try await settings.approveRemotePairing(request, peerKey: peer, name: "Laptop")
        }
        #expect(session.isCancelled)
        #expect(settings.bots.pairing == nil)
        #expect(settings.remoteDevices.isEmpty)
        #expect(open().remote == nil)
        #expect(await service.activeRemote?.peers.isEmpty == true)
    }

    @Test
    func runningApprovalKeepsItsReservationAndIsAcceptedOnce() async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let (settings, bot) = try await ready()
        let peer = device("a", bot).id
        let session = PairingTestSession(peer: peer, host: host, onApprove: {
            let request = try #require(settings.bots.pairing)
            settings.cancelRemotePairing(request)
            await #expect(throws: RemoteAccessError.interrupted) {
                try await settings.approveRemotePairing(request, peerKey: peer, name: "Second")
            }
            #expect(settings.bots.pairing === request)
        })
        let request = try await enroll(settings, bot, session)
        try await settings.approveRemotePairing(request, peerKey: peer, name: "First")
        #expect(settings.remoteDevices.map(\.name) == ["First"])
        #expect(settings.bots.pairing == nil)
    }

    @Test
    func pausedDeviceReservesItsAgentAndResumesOnlyWithRemoteAccess() async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let (settings, bot) = try await ready()
        let laptop = device("a", bot)
        try settings.bots.addRemoteDevice(laptop, host: host)
        await settings.applyRemoteAccessChange(false)
        try await settings.setRemotePaused(true, for: laptop)
        let paused = try #require(settings.bots.device(for: bot.id))
        #expect(paused.isPaused)
        #expect(open().device(for: bot.id) == paused)
        await #expect(throws: RemoteAccessError.unavailable) {
            try await settings.setRemotePaused(false, for: paused)
        }
        await settings.applyRemoteAccessChange(true)
        #expect(settings.bots.device(for: bot.id) == paused)
        await #expect(throws: RemoteAccessError.alreadyPaired) { try await settings.beginRemotePairing(for: bot) }
        try await settings.renameRemoteDevice(paused, to: "Home")
        try await settings.setRemotePaused(false, for: paused)
        let renamed = RemoteDevice(id: laptop.id, name: "Home", botID: bot.id)
        #expect(settings.bots.device(for: bot.id) == renamed)
        #expect(open().device(for: bot.id) == renamed)
    }

    @Test
    func agentsMayShareADeviceLabelButNotADeviceKey() async throws {
        defer { defaults.removePersistentDomain(forName: suite) }
        let (settings, bot) = try await ready()
        let other = try otherBot(in: settings)
        let first = device("a", bot).id
        let second = device("b", other).id
        let one = try await enroll(settings, bot, PairingTestSession(peer: first, host: host))
        try await settings.approveRemotePairing(one, peerKey: first, name: "Laptop")
        let duplicate = try await enroll(settings, other, PairingTestSession(peer: first, host: host))
        await #expect(throws: RemoteAccessError.alreadyPaired) {
            try await settings.approveRemotePairing(duplicate, peerKey: first, name: "Laptop")
        }
        let two = try await enroll(settings, other, PairingTestSession(peer: second, host: host))
        try await settings.approveRemotePairing(two, peerKey: second, name: "Laptop")
        #expect(open().remote?.devices == [
            RemoteDevice(id: first, name: "Laptop", botID: bot.id),
            RemoteDevice(id: second, name: "Laptop", botID: other.id),
        ])
    }
}
