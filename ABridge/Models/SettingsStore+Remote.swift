import Foundation

extension SettingsStore {
    var remoteDevices: [RemoteDevice] {
        bots.remote?.devices ?? []
    }

    private var canPair: Bool {
        appSettings.experimentalFeaturesEnabled && appSettings.remoteAccessEnabled && canConfigureAgent
    }

    func applyRemoteAccessChange(_ enabled: Bool) async {
        guard !enabled || appSettings.experimentalFeaturesEnabled else { return }
        appSettings.remoteAccessEnabled = enabled
        await refreshBotAccess()
    }

    func beginRemotePairing() async throws -> RemotePairing {
        guard canPair, bots.profiles.contains(where: { $0.token != nil }) else { throw RemoteAccessError.unavailable }
        return try await serverStore.beginRemotePairing()
    }

    func approveRemotePairing(
        _ pairing: any RemotePairingProtocol, peerKey: String, bot: BotProfile, name: String
    ) async throws {
        defer { pairing.cancel() }
        let revision = serverStore.generation
        try validateDevice(peerKey: peerKey, name: name, bot: bot)
        let host: RemoteHost
        do {
            host = try await pairing.approve(peerKey: peerKey)
        } catch {
            throw RemoteAccessError.interrupted
        }
        // Re-check the exact permission snapshot after the other machine saved its profile.
        guard !Task.isCancelled, canPair, serverStore.generation == revision, bots.profiles.contains(bot) else {
            throw RemoteAccessError.interrupted
        }
        let device = RemoteDevice(id: peerKey, name: name, botID: bot.id)
        try await persistDevice(device, host: host, pending: true)
        do {
            try await pairing.finish()
        } catch {
            // Only confirmed grants are used on refresh or restore. No rollback write is needed.
            throw RemoteAccessError.interrupted
        }
        guard bots.profiles.contains(bot) else { throw RemoteAccessError.notActivated }
        try await persistDevice(device, host: host, pending: false)
        await refreshBotAccess()
        guard remoteDevices.contains(device) else { throw RemoteAccessError.notActivated }
    }

    private func persistDevice(_ device: RemoteDevice, host: RemoteHost, pending: Bool) async throws {
        do {
            try bots.addRemoteDevice(device, host: host, pending: pending)
        } catch {
            if bots.loadError != nil { await disableStaleAccess() }
            if !pending { throw RemoteAccessError.notActivated }
            throw error
        }
    }

    private func validateDevice(peerKey: String, name: String, bot: BotProfile) throws {
        guard canPair, bot.token != nil, bots.profiles.contains(bot) else { throw RemoteAccessError.interrupted }
        guard RemoteAccess.validName(name) else { throw RemoteAccessError.invalidName }
        guard !remoteDevices.contains(where: { $0.id == peerKey }) else { throw RemoteAccessError.alreadyPaired }
    }

    func removeRemoteDevice(_ device: RemoteDevice) async throws {
        do {
            try bots.removeRemoteDevice(device)
        } catch let error as BotStoreError where error == .saveFailed || error == .unavailable {
            // Never keep serving a grant which the user just tried to revoke.
            await disableStaleAccess()
            throw error
        }
        await refreshBotAccess()
        if let message = serverStore.lastError { throw ServerOperationError(message: message) }
    }
}
