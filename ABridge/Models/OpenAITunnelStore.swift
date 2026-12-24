import Foundation
import Observation

/// One open setup form. Compare by identity: a form left over from an earlier attempt must not write to the next.
@MainActor
final class DotSetupAttempt {
    fileprivate let botID: String
    fileprivate let issued: Date
    fileprivate var tunnelID: String?

    fileprivate init(bot: BotProfile, tunnelID: String?) {
        botID = bot.id
        issued = bot.issued
        self.tunnelID = tunnelID
    }
}

@MainActor @Observable
final class OpenAITunnelStore {
    private let settings: AppSettings
    private let bots: BotStore
    private let server: ServerStore
    private let vault: (String, String) -> any BearerTokenPersisting
    private var statuses: [String: TunnelStatus] = [:]
    private var attempts: [String: DotSetupAttempt] = [:]
    private(set) var removalFailed = false
    private(set) var unconfirmed = Set<String>()
    @ObservationIgnored private var runs: [String: Run] = [:]

    @MainActor private final class Run {
        let botID: String
        let id: String
        let issued: Date
        var task: Task<Void, Never>?
        var lease: TunnelSession?
        var client: OpenAITunnelClient?

        init(botID: String, record: OpenAITunnel) {
            self.botID = botID
            id = record.id
            issued = record.issued
        }

        func stop() {
            lease?.cancel()
            task?.cancel()
            client?.stop()
            lease = nil
            client = nil
            task = nil
        }
    }

    init(
        settings: AppSettings, bots: BotStore, server: ServerStore,
        vault: @escaping (String, String) -> any BearerTokenPersisting = { botID, tunnelID in
            KeychainService(service: BearerTokenServiceName.current() + ".openai-tunnel",
                            account: botID + ":" + tunnelID)
        }
    ) {
        self.settings = settings
        self.bots = bots
        self.server = server
        self.vault = vault
    }

    func record(for botID: String) -> OpenAITunnel? {
        guard let record = settings.openAITunnels[botID], record.mode != .removing else { return nil }
        return record
    }

    func isRemoving(_ botID: String) -> Bool {
        settings.openAITunnels[botID]?.mode == .removing
    }

    func status(for botID: String) -> TunnelStatus {
        statuses[botID] ?? .stopped
    }

    private func profile(_ botID: String) -> BotProfile? {
        bots.profiles.first { $0.id == botID && $0.token != nil }
    }

    private var remoteAllowed: Bool {
        settings.experimentalFeaturesEnabled && settings.remoteAccessEnabled
    }

    /// A paired computer, even paused, or a pending invitation holds the agent's only remote slot.
    private func slotFree(_ botID: String) -> Bool {
        bots.device(for: botID) == nil && bots.pairing?.bot.id != botID
    }

    private func isDuplicate(_ id: String, for botID: String) -> Bool {
        settings.openAITunnels.contains { $0.key != botID && $0.value.id == id }
    }

    private func mayRun(_ botID: String, _ record: OpenAITunnel) -> Bool {
        remoteAllowed && !server.isStarting && server.runState == .running && server.activePort == settings.mcpPort
            && profile(botID)?.issued == record.issued && OpenAITunnel.validID(record.id)
            && slotFree(botID) && !isDuplicate(record.id, for: botID)
    }

    func canOpen(_ botID: String) -> Bool {
        guard let record = record(for: botID), record.mode == .active else { return false }
        return mayRun(botID, record)
    }

    func beginSetup(for bot: BotProfile) throws -> DotSetupAttempt {
        guard remoteAllowed else { throw TunnelSetupError.remoteOff }
        guard profile(bot.id)?.issued == bot.issued else { throw TunnelSetupError.unavailable }
        let record = settings.openAITunnels[bot.id]
        guard slotFree(bot.id), !isSettingUp(bot.id), record?.mode != .removing else {
            throw TunnelSetupError.occupied
        }
        guard record == nil || record?.issued == bot.issued else { throw TunnelSetupError.unavailable }
        let attempt = DotSetupAttempt(bot: bot, tunnelID: record?.id)
        attempts[bot.id] = attempt
        return attempt
    }

    func endSetup(_ attempt: DotSetupAttempt) {
        if attempts[attempt.botID] === attempt { attempts[attempt.botID] = nil }
    }

    func isSettingUp(_ botID: String) -> Bool {
        guard let attempt = attempts[botID] else { return false }
        return isCurrent(attempt)
    }

    private func isCurrent(_ attempt: DotSetupAttempt) -> Bool {
        let record = settings.openAITunnels[attempt.botID]
        return attempts[attempt.botID] === attempt && remoteAllowed && slotFree(attempt.botID)
            && profile(attempt.botID)?.issued == attempt.issued && record?.id == attempt.tunnelID
            && (record == nil || record?.issued == attempt.issued) && record?.mode != .removing
    }

    private func requireCurrent(_ attempt: DotSetupAttempt) throws {
        guard !isCurrent(attempt) else { return }
        endSetup(attempt)
        throw remoteAllowed ? TunnelSetupError.expired : .remoteOff
    }

    func saveID(_ id: String, attempt: DotSetupAttempt) throws {
        try requireCurrent(attempt)
        guard settings.openAITunnels[attempt.botID] == nil else { throw TunnelSetupError.occupied }
        guard OpenAITunnel.validID(id) else { throw TunnelSetupError.invalidID }
        guard !isDuplicate(id, for: attempt.botID) else { throw TunnelSetupError.duplicate }
        settings.openAITunnels[attempt.botID] = OpenAITunnel(id: id, issued: attempt.issued)
        attempt.tunnelID = id
    }

    func saveKey(_ key: String, attempt: DotSetupAttempt) throws {
        try requireCurrent(attempt)
        let botID = attempt.botID
        guard var record = record(for: botID), OpenAITunnel.validID(record.id) else {
            throw TunnelSetupError.unavailable
        }
        guard !isDuplicate(record.id, for: botID) else { throw TunnelSetupError.duplicate }
        guard OpenAITunnel.validKey(key) else { throw TunnelSetupError.invalidKey }
        do {
            try vault(botID, record.id).saveBearerToken(key)
        } catch {
            throw TunnelSetupError.keychain
        }
        stop(botID)
        record.mode = .prepared
        // The plugin still belongs to this tunnel, but its last test used the previous key.
        record.verifiedAt = nil
        settings.openAITunnels[botID] = record
    }

    func resume(_ botID: String) {
        guard let record = record(for: botID), record.mode != .draft, mayRun(botID, record) else { return }
        settings.openAITunnels[botID]?.mode = .active
        start(botID, record)
    }

    func pause(_ botID: String) {
        guard record(for: botID)?.mode == .active else { return }
        stop(botID)
        settings.openAITunnels[botID]?.mode = .paused
    }

    func disconnect(_ botID: String) throws {
        attempts[botID] = nil
        guard let record = settings.openAITunnels[botID] else { return }
        stop(botID)
        if record.mode != .draft {
            settings.openAITunnels[botID]?.mode = .removing
            do {
                try vault(botID, record.id).deleteBearerToken()
            } catch {
                throw TunnelSetupError.keychain
            }
        }
        settings.openAITunnels[botID] = nil
    }

    /// Deletion, revocation or rotation must never silently attach a previous workspace to a new key.
    func profilesChanged() {
        for attempt in attempts.values where !isCurrent(attempt) {
            endSetup(attempt)
        }
        guard bots.loadError == nil else { return }
        removalFailed = false
        for (botID, record) in settings.openAITunnels where
            record.mode == .removing || profile(botID)?.issued != record.issued
        {
            do { try disconnect(botID) } catch { removalFailed = true }
        }
    }

    /// Safe to repeat: stops runs that lost their access and leaves the others alone. A tunnel that needs
    /// attention waits for `resume`, or for `stopAll` to clear its status.
    func restore() {
        profilesChanged()
        for run in runs.values where !owns(run) {
            discard(run)
        }
        for (botID, record) in settings.openAITunnels where record.mode == .active && runs[botID] == nil {
            if !status(for: botID).needsAttention, mayRun(botID, record) { start(botID, record) }
        }
    }

    func stopAll() {
        for run in runs.values {
            run.stop()
        }
        runs.removeAll()
        attempts.removeAll()
        statuses.removeAll()
        unconfirmed.removeAll()
    }

    private func stop(_ botID: String, status: TunnelStatus = .stopped) {
        runs.removeValue(forKey: botID)?.stop()
        unconfirmed.remove(botID)
        statuses[botID] = status == .stopped ? nil : status
    }

    /// The run is still the agent's newest, for the exact saved tunnel, and is still allowed.
    private func owns(_ run: Run) -> Bool {
        guard runs[run.botID] === run, canOpen(run.botID), let record = record(for: run.botID) else { return false }
        return record.id == run.id && record.issued == run.issued
    }

    /// Ends an obsolete run. `start` releases what it still holds.
    private func requireOwned(_ run: Run) throws {
        guard owns(run) else { throw CancellationError() }
    }

    /// A late completion releases only its own resources, never those of a newer run.
    private func discard(_ run: Run, status: TunnelStatus = .stopped) {
        if runs[run.botID] === run { stop(run.botID, status: status) } else { run.stop() }
    }

    private func start(_ botID: String, _ record: OpenAITunnel) {
        stop(botID)
        let run = Run(botID: botID, record: record)
        runs[botID] = run
        statuses[botID] = .starting
        run.task = Task { [weak self] in
            guard let self else { return }
            do {
                try requireOwned(run)
                guard let port = server.activePort else { throw CancellationError() }
                let lease = try await server.openTunnel(for: botID)
                run.lease = lease
                try requireOwned(run)
                let client = try await OpenAITunnelClient.launch(
                    id: run.id, port: port, lease: lease, vault: vault(botID, run.id)
                ) { try self.requireOwned(run) }
                run.client = client
                try requireOwned(run)
                try await monitor(client, lease: lease, run: run)
            } catch {
                let status: TunnelStatus = if !owns(run) || error is CancellationError {
                    .stopped
                } else {
                    error as? TunnelSetupError == .keychain ? .keychain : .failed
                }
                discard(run, status: status)
            }
        }
    }

    private func monitor(_ client: OpenAITunnelClient, lease: TunnelSession, run: Run) async throws {
        let botID = run.botID
        var unavailableSince: ContinuousClock.Instant?
        while client.isRunning {
            try requireOwned(run)
            do {
                let health = try await client.health()
                try requireOwned(run)
                unavailableSince = nil
                let status = health.status
                if status.needsAttention {
                    discard(run, status: status)
                    return
                }
                if statuses[botID] != status { statuses[botID] = status }
                if status == .online { observe(lease, health: health, botID: botID) }
            } catch {
                try requireOwned(run)
                // The URL file appears only after the client binds its ephemeral health port.
                if let unavailableSince {
                    if unavailableSince.duration(to: .now) > .seconds(10) { throw error }
                } else {
                    unavailableSince = .now
                    if statuses[botID] != .starting { statuses[botID] = .offline }
                }
            }
            let settingUp = record(for: botID)?.verifiedAt == nil || statuses[botID] == .starting
            try await Task.sleep(for: settingUp ? .seconds(1) : .seconds(5))
        }
        try requireOwned(run)
        discard(run, status: .failed)
    }

    private func observe(_ lease: TunnelSession, health: TunnelHealth, botID: String) {
        guard var record = record(for: botID) else { return }
        let guide = lease.lastGuideMicros()
        let received = Date(timeIntervalSince1970: Double(guide) / 1_000_000)
        let guideDelivery = received > (record.verifiedAt ?? .distantPast) ? health.delivery(requestMicros: guide)
            : .pending
        if guideDelivery == .accepted {
            record.verifiedAt = received
        } else {
            let discovery = record.discovered ? .pending : health.delivery(requestMicros: lease.lastListMicros())
            guard discovery == .accepted else {
                if guideDelivery == .unconfirmed || discovery == .unconfirmed, !unconfirmed.contains(botID) {
                    unconfirmed.insert(botID)
                    // A pause or restart clears transient warnings, not the need for a fresh test.
                    if guideDelivery == .unconfirmed, record.verifiedAt != nil {
                        settings.openAITunnels[botID]?.verifiedAt = nil
                    }
                }
                return
            }
        }
        unconfirmed.remove(botID)
        record.discovered = true
        settings.openAITunnels[botID] = record
    }
}
