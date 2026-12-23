import Foundation
import Observation

@MainActor @Observable
final class OpenAITunnelStore {
    private let settings: AppSettings
    private let bots: BotStore
    private let server: ServerStore
    private let vault: (String, String) -> any BearerTokenPersisting
    private var statuses: [String: TunnelStatus] = [:]
    private(set) var removalFailed = false
    private(set) var unconfirmed = Set<String>()
    @ObservationIgnored private var runs: [String: Run] = [:]

    @MainActor private final class Run {
        var task: Task<Void, Never>?
        var lease: TunnelSession?
        var client: OpenAITunnelClient?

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
        bots.profiles.first { $0.id == botID && $0.client == "dot" && $0.token != nil }
    }

    func saveID(_ id: String, for botID: String) throws {
        guard let bot = profile(botID) else { throw TunnelSetupError.unavailable }
        guard OpenAITunnel.validID(id) else { throw TunnelSetupError.invalidID }
        guard !settings.openAITunnels.contains(where: { $0.key != botID && $0.value.id == id }) else {
            throw TunnelSetupError.duplicate
        }
        if let prior = settings.openAITunnels[botID], prior.mode != .draft { throw TunnelSetupError.unavailable }
        settings.openAITunnels[botID] = OpenAITunnel(id: id, issued: bot.issued)
    }

    func saveKey(_ key: String, for botID: String) throws {
        guard var record = record(for: botID), profile(botID)?.issued == record.issued,
              OpenAITunnel.validID(record.id) else { throw TunnelSetupError.unavailable }
        guard OpenAITunnel.validKey(key) else { throw TunnelSetupError.invalidKey }
        do {
            try vault(botID, record.id).saveBearerToken(key)
        } catch {
            throw TunnelSetupError.keychain
        }
        stop(botID)
        record.mode = .prepared
        settings.openAITunnels[botID] = record
    }

    func resume(_ botID: String) {
        guard let record = record(for: botID), record.mode != .draft, profile(botID)?.issued == record.issued,
              OpenAITunnel.validID(record.id) else { return }
        settings.openAITunnels[botID]?.mode = .active
        start(botID, id: record.id)
    }

    func pause(_ botID: String) {
        guard record(for: botID)?.mode == .active else { return }
        stop(botID)
        settings.openAITunnels[botID]?.mode = .paused
    }

    func disconnect(_ botID: String) throws {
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
        guard bots.loadError == nil else { return }
        removalFailed = false
        for (botID, record) in settings.openAITunnels where
            record.mode == .removing || profile(botID)?.issued != record.issued
        {
            do { try disconnect(botID) } catch { removalFailed = true }
        }
    }

    func restore() {
        profilesChanged()
        for (botID, record) in settings.openAITunnels where record.mode == .active {
            guard OpenAITunnel.validID(record.id), profile(botID)?.issued == record.issued else { continue }
            start(botID, id: record.id)
        }
    }

    func stopAll() {
        for run in runs.values {
            run.stop()
        }
        runs.removeAll()
        statuses.removeAll()
        unconfirmed.removeAll()
    }

    private func stop(_ botID: String, status: TunnelStatus = .stopped) {
        runs.removeValue(forKey: botID)?.stop()
        unconfirmed.remove(botID)
        statuses[botID] = status == .stopped ? nil : status
    }

    private func start(_ botID: String, id: String) {
        stop(botID)
        guard let port = server.activePort, server.runState == .running else { return }
        let run = Run()
        runs[botID] = run
        statuses[botID] = .starting
        run.task = Task { [weak self] in
            guard let self else { return }
            do {
                try Task.checkCancellation()
                let lease = try await server.openTunnel(for: botID)
                guard !Task.isCancelled else { lease.cancel(); return }
                run.lease = lease
                let client = try await OpenAITunnelClient.launch(
                    id: id, port: port, lease: lease, vault: vault(botID, id)
                )
                guard !Task.isCancelled else { client.stop(); return }
                run.client = client
                try await monitor(client, lease: lease, botID: botID)
            } catch {
                guard !Task.isCancelled else { return }
                stop(botID, status: error as? TunnelSetupError == .keychain ? .keychain : .failed)
            }
        }
    }

    private func monitor(_ client: OpenAITunnelClient, lease: TunnelSession, botID: String) async throws {
        var unavailableSince: ContinuousClock.Instant?
        while !Task.isCancelled, client.isRunning {
            do {
                let health = try await client.health()
                try Task.checkCancellation()
                unavailableSince = nil
                let status = health.status
                if status.needsAttention {
                    stop(botID, status: status)
                    return
                }
                if statuses[botID] != status { statuses[botID] = status }
                if status == .online { observe(lease, health: health, botID: botID) }
            } catch {
                try Task.checkCancellation()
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
        try Task.checkCancellation()
        stop(botID, status: .failed)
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
                }
                return
            }
        }
        unconfirmed.remove(botID)
        record.discovered = true
        settings.openAITunnels[botID] = record
    }
}
