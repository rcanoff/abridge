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
    private(set) var remote: RemoteAccess?
    private(set) var loadError: String?

    @ObservationIgnored private var storage: (any BearerTokenPersisting)?
    @ObservationIgnored private var lastRecord: String?

    init(settings: AppSettings, calendars: CalendarSharingStore?, storage: any BearerTokenPersisting) {
        self.storage = storage
        do {
            guard let raw = try storage.loadBearerToken() else { return }
            lastRecord = raw
            if BotRecord.isIssuedKey(raw) {
                let grants = BotPolicy.migratedGrants(settings: settings, calendars: calendars)
                try replace([BotProfile(name: "Default", client: "custom", token: raw, permissions: grants)])
            } else {
                let (record, migrated) = try BotRecord.decode(raw, accounts: settings.mailAccounts)
                if migrated {
                    try replace(record.profiles)
                } else {
                    profiles = record.profiles
                    remote = record.remote?.confirmed
                }
            }
        } catch {
            loadError = BotStoreError.unavailable.localizedDescription
        }
    }

    init(profiles: [BotProfile]) {
        self.profiles = profiles
    }

    func replace(_ profiles: [BotProfile]) throws {
        let kept = remote?.retainingDevices(from: self.profiles, in: profiles)
        try persist(profiles, remote: kept)
    }

    func addRemoteDevice(_ device: RemoteDevice, host: RemoteHost, pending: Bool = false) throws {
        if let remote, remote.host != host { throw BotStoreError.invalidProfile }
        var updated = RemoteAccess(host: host, devices: (remote?.devices ?? []) + [device])
        if pending { updated.pendingPeer = device.id }
        try persist(profiles, remote: updated)
    }

    func removeRemoteDevice(_ device: RemoteDevice) throws {
        guard var updated = remote, updated.devices.contains(device) else { throw BotStoreError.invalidProfile }
        updated.devices.removeAll { $0.id == device.id }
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
