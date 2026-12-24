import Foundation
import Observation

enum BotStoreError: LocalizedError, Equatable {
    case invalidName
    case duplicateName
    case invalidProfile
    case invalidCredential
    case generationFailed
    case unavailable
    case saveFailed

    var errorDescription: String? {
        switch self {
        case .invalidName: "Enter an agent name between 1 and 48 characters."
        case .duplicateName: "An agent already has that name. Choose another name."
        case .invalidProfile: "Each agent needs its own identifier and a valid client."
        case .invalidCredential: "Each active agent needs its own valid access key."
        case .generationFailed: "ABridge couldn’t generate an access key. Try again."
        case .unavailable: "ABridge couldn’t safely load the saved agents. Check credential storage and reopen ABridge."
        case .saveFailed: "ABridge couldn’t save the agents. No changes were applied."
        }
    }
}

@Observable
@MainActor
final class BotStore {
    private(set) var profiles: [BotProfile] = []
    /// Confirmed pairings only, including paused ones.
    private(set) var remote: RemoteAccess?
    /// Reserves the one disposable invitation. It is never saved.
    var pairing: RemoteEnrollment?
    private(set) var loadError: String?

    /// Saved Dot tunnels share the agent's one remote slot. Nil only for an unsaved store.
    @ObservationIgnored private let settings: AppSettings?
    @ObservationIgnored private var storage: (any BearerTokenPersisting)?
    @ObservationIgnored private var lastRecord: String?

    init(settings: AppSettings, calendars: CalendarSharingStore?, storage: any BearerTokenPersisting) {
        self.settings = settings
        self.storage = storage
        do {
            guard let raw = try storage.loadBearerToken() else { return }
            lastRecord = raw
            if BotRecord.isIssuedKey(raw) {
                let grants = BotPolicy.migratedGrants(settings: settings, calendars: calendars)
                try replace([BotProfile(name: "Default", client: "custom", token: raw, permissions: grants)])
            } else {
                let (record, migrated) = try BotRecord.decode(
                    raw, accounts: settings.mailAccounts, tunnels: settings.openAITunnels
                )
                if migrated {
                    try persist(record.profiles, remote: record.remote)
                } else {
                    profiles = record.profiles
                    remote = record.remote?.confirmed
                }
                retireConflictingTunnels(in: settings)
            }
        } catch {
            loadError = BotStoreError.unavailable.localizedDescription
        }
    }

    init(profiles: [BotProfile]) {
        settings = nil
        self.profiles = profiles
    }

    /// Only a stale, malformed or duplicate tunnel can survive next to a confirmed computer.
    /// Pause duplicate IDs even without a paired computer: deleting an obsolete record
    /// must never make its previously blocked sibling start automatically.
    private func retireConflictingTunnels(in settings: AppSettings) {
        let saved = settings.openAITunnels
        var tunnels = saved
        for (botID, tunnel) in saved {
            if device(for: botID) != nil {
                tunnels[botID]?.mode = .removing
            } else if tunnel.mode == .active, saved.contains(where: { $0.key != botID && $0.value.id == tunnel.id }) {
                tunnels[botID]?.mode = .paused
            }
        }
        // One assignment saves the pauses and the removals together. Unchanged tunnels are not written.
        settings.openAITunnels = tunnels
    }

    func replace(_ profiles: [BotProfile]) throws {
        let kept = remote?.retainingDevices(from: self.profiles, in: profiles)
        try persist(profiles, remote: kept)
    }

    func addRemoteDevice(_ device: RemoteDevice, host: RemoteHost, pending: Bool = false) throws {
        // A draft or a tunnel still being removed holds the slot too.
        guard settings?.openAITunnels[device.botID] == nil else { throw BotStoreError.invalidProfile }
        if let remote, remote.host != host { throw BotStoreError.invalidProfile }
        var updated = RemoteAccess(host: host, devices: (remote?.devices ?? []) + [device])
        if pending { updated.pendingPeer = device.id }
        try persist(profiles, remote: updated)
    }

    func device(for botID: String) -> RemoteDevice? {
        remote?.devices.first { $0.botID == botID }
    }

    func setPaused(_ paused: Bool, for device: RemoteDevice) throws {
        try update(device) { $0.isPaused = paused }
    }

    /// The name is only a label. Access does not depend on it.
    func renameDevice(_ device: RemoteDevice, to name: String) throws {
        guard RemoteAccess.validName(name) else { throw BotStoreError.invalidProfile }
        try update(device) { $0.name = name }
    }

    /// Changes the saved computer, not the caller's copy, which may predate a pause or a rename.
    private func update(_ device: RemoteDevice, _ change: (inout RemoteDevice) -> Void) throws {
        guard var updated = remote, let index = updated.devices.firstIndex(where: {
            $0.id == device.id && $0.botID == device.botID
        }) else { throw BotStoreError.invalidProfile }
        change(&updated.devices[index])
        try persist(profiles, remote: updated)
    }

    func removeRemoteDevice(_ device: RemoteDevice) throws {
        // The caller's copy may predate a pause, so match the pairing rather than the whole value.
        guard var updated = remote, let index = updated.devices.firstIndex(where: {
            $0.id == device.id && $0.botID == device.botID
        }) else { throw BotStoreError.invalidProfile }
        updated.devices.remove(at: index)
        try persist(profiles, remote: updated.devices.isEmpty ? nil : updated)
    }

    private func persist(_ profiles: [BotProfile], remote: RemoteAccess?) throws {
        guard loadError == nil else { throw BotStoreError.unavailable }
        let record = try BotRecord(validating: profiles, previous: self.profiles, remote: remote)
        if let storage {
            verifyStorage(storage)
            guard loadError == nil else { throw BotStoreError.unavailable }
            do {
                let raw = try record.encoded()
                try storage.saveBearerToken(raw)
                lastRecord = raw
            } catch {
                throw BotStoreError.saveFailed
            }
        }
        self.profiles = record.profiles
        self.remote = record.remote?.confirmed
    }

    func removeMailAccess(for identifier: String) throws {
        guard loadError == nil else { throw BotStoreError.unavailable }
        let key = ProviderPermissionKind.mail.rawValue
        var updated = profiles
        var changed = false
        for (index, profile) in profiles.enumerated() {
            guard profile.mailTools[identifier] != nil else { continue }
            var tools = profile.mailTools
            tools[identifier] = nil
            let grant = profile.grant(for: .mail)
            updated[index].permissions[key] = tools.isEmpty ? nil : .mail(
                tools, enabled: grant.enabled, asking: grant.mailAccountAsk ?? [:]
            )
            changed = true
        }
        if changed { try replace(updated) }
    }

    /// The migrator moves the record byte-for-byte before changing the selected store.
    func useStorage(_ storage: any BearerTokenPersisting) {
        self.storage = storage
        verifyStorage(storage)
    }

    private func verifyStorage(_ storage: any BearerTokenPersisting) {
        // Never restore a removed key or overwrite a newer record from a stale in-memory snapshot.
        do {
            if try storage.loadBearerToken() == lastRecord { return }
        } catch {
            // A read failure is not an empty store.
        }
        profiles = []
        remote = nil
        lastRecord = nil
        loadError = BotStoreError.unavailable.localizedDescription
    }

    static func newProfile(name: String, client: String, copying: BotProfile? = nil) throws -> BotProfile {
        try BotRecord.validateClient(client)
        return try BotProfile(
            name: BotRecord.validatedName(name), client: client, token: generateKey(),
            permissions: copying?.permissions ?? [:]
        )
    }

    static func renew(_ profile: BotProfile) throws -> BotProfile {
        var renewed = profile
        renewed.token = try generateKey()
        renewed.issued = .now
        return renewed
    }

    private static func generateKey() throws -> String {
        do {
            return try APIKeyFormatting.generateAPIKey()
        } catch {
            throw BotStoreError.generationFailed
        }
    }
}
