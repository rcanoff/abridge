import Foundation

extension SettingsStore {
    var remoteDevices: [RemoteDevice] {
        bots.remote?.devices ?? []
    }

    private var remoteAllowed: Bool {
        appSettings.experimentalFeaturesEnabled && appSettings.remoteAccessEnabled
    }

    func applyRemoteAccessChange(_ enabled: Bool) async {
        guard !enabled || appSettings.experimentalFeaturesEnabled else { return }
        appSettings.remoteAccessEnabled = enabled
        if !enabled { cancelInvalidPairing() }
        await refreshBotAccess()
    }

    /// The reservation is taken before the first suspension, so a competing attempt never replaces it.
    func beginRemotePairing(for bot: BotProfile) async throws -> RemoteEnrollment {
        guard bots.pairing == nil else { throw RemoteAccessError.busy }
        guard remoteAllowed, canConfigureAgent, isIssued(bot) else { throw RemoteAccessError.unavailable }
        guard hasFreeSlot(bot) else { throw RemoteAccessError.alreadyPaired }
        let request = RemoteEnrollment(bot: bot, generation: serverStore.generation)
        bots.pairing = request
        do {
            request.session = try await serverStore.beginRemotePairing { isCurrent(request) }
            guard isCurrent(request) else { throw RemoteAccessError.interrupted }
            return request
        } catch {
            release(request)
            throw error
        }
    }

    /// A running approval ends by itself. Only `cancelInvalidPairing` may interrupt it.
    func cancelRemotePairing(_ request: RemoteEnrollment) {
        guard !request.approving else { return }
        release(request)
    }

    /// Call after any change to the profiles or the remote access switches.
    func cancelInvalidPairing() {
        guard let request = bots.pairing, !remoteAllowed || !isIssued(request.bot) else { return }
        release(request)
    }

    func approveRemotePairing(_ request: RemoteEnrollment, peerKey: String, name: String) async throws {
        guard !request.approving else { throw RemoteAccessError.interrupted }
        request.approving = true
        defer { release(request) }
        guard isCurrent(request), let session = request.session, session.snapshot().peerKey == peerKey else {
            throw RemoteAccessError.interrupted
        }
        guard RemoteAccess.validName(name) else { throw RemoteAccessError.invalidName }
        guard !isPaired(peerKey) else { throw RemoteAccessError.alreadyPaired }
        let host: RemoteHost
        do {
            host = try await session.approve(peerKey: peerKey)
        } catch {
            throw RemoteAccessError.interrupted
        }
        // Re-check the exact permission snapshot after the other machine saved its profile.
        guard isCurrent(request), canSave(peerKey, host: host) else { throw RemoteAccessError.interrupted }
        let device = RemoteDevice(id: peerKey, name: name, botID: request.bot.id)
        try await persistDevice(device, host: host, pending: true)
        do {
            try await session.finish()
        } catch {
            // Only confirmed grants are used on refresh or restore. No rollback write is needed.
            throw RemoteAccessError.interrupted
        }
        // The device is acknowledged now, so a server paused meanwhile doesn't discard it.
        let pausedAfterConfirmation = isPaused && serverStore.generation == request.generation + 1
        guard isCurrent(request) || (pausedAfterConfirmation && ownsSlot(request)),
              canSave(peerKey, host: host)
        else {
            throw RemoteAccessError.notActivated
        }
        try await persistDevice(device, host: host, pending: false)
        await refreshBotAccess()
        guard bots.device(for: device.botID)?.id == peerKey else { throw RemoteAccessError.notActivated }
        if let message = serverStore.lastError { throw ServerOperationError(message: message) }
    }

    private func release(_ request: RemoteEnrollment) {
        request.session?.cancel()
        if bots.pairing === request { bots.pairing = nil }
    }

    private func isIssued(_ bot: BotProfile) -> Bool {
        bot.token != nil && bots.profiles.contains(bot)
    }

    private func hasFreeSlot(_ bot: BotProfile) -> Bool {
        bots.device(for: bot.id) == nil && appSettings.openAITunnels[bot.id] == nil && !tunnels.isSettingUp(bot.id)
    }

    private func ownsSlot(_ request: RemoteEnrollment) -> Bool {
        !Task.isCancelled && bots.pairing === request && remoteAllowed && isIssued(request.bot)
            && hasFreeSlot(request.bot)
    }

    private func isCurrent(_ request: RemoteEnrollment) -> Bool {
        ownsSlot(request) && canConfigureAgent && serverStore.generation == request.generation
    }

    private func isPaired(_ peerKey: String) -> Bool {
        remoteDevices.contains { $0.id == peerKey }
    }

    private func canSave(_ peerKey: String, host: RemoteHost) -> Bool {
        !isPaired(peerKey) && (bots.remote == nil || bots.remote?.host == host)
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

    /// A label edit needs no access refresh, unless the protected record is no longer ours.
    func renameRemoteDevice(_ device: RemoteDevice, to name: String) async throws {
        do {
            try bots.renameDevice(device, to: name)
        } catch {
            if bots.loadError != nil { await disableStaleAccess() }
            throw error
        }
    }

    /// Pausing stays available while Remote Access is off. Resuming needs it on.
    func setRemotePaused(_ paused: Bool, for device: RemoteDevice) async throws {
        if !paused {
            guard remoteAllowed, canConfigureAgent, bots.device(for: device.botID)?.id == device.id,
                  bots.profiles.contains(where: { $0.id == device.botID && $0.token != nil }),
                  tunnels.record(for: device.botID) == nil, !tunnels.isSettingUp(device.botID)
            else { throw RemoteAccessError.unavailable }
        }
        try await changeDevice { try bots.setPaused(paused, for: device) }
    }

    func removeRemoteDevice(_ device: RemoteDevice) async throws {
        try await changeDevice { try bots.removeRemoteDevice(device) }
    }

    private func changeDevice(_ change: () throws -> Void) async throws {
        do {
            try change()
        } catch let error as BotStoreError where error == .saveFailed || error == .unavailable {
            // Never keep serving a grant which the user just tried to pause or revoke.
            await disableStaleAccess()
            throw error
        }
        await refreshBotAccess()
        if let message = serverStore.lastError { throw ServerOperationError(message: message) }
    }
}
