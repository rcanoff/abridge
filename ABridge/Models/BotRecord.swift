import Foundation

/// The entire credential store, including revoked profiles and the last deletion, is one atomic value.
struct BotRecord: Codable {
    private let version: Int
    private(set) var profiles: [BotProfile]
    let remote: RemoteAccess?
    /// Names the apps with a selection for each agent, so a lost selection is damage and never reads as all.
    private let resourceScopes: [String: Set<String>]?

    init(
        validating profiles: [BotProfile], previous: [BotProfile] = [], remote: RemoteAccess? = nil,
        allowingRepeatedOwners: Bool = false
    ) throws {
        // An older app must refuse the record, not silently turn Ask into Allow or resume a paused computer.
        // 2 is plain, 3 has Ask, 4 has a paused computer, and 5 has both.
        // 6 to 9 are the same four with selected chats, folders or contacts.
        resourceScopes = Self.scopes(in: profiles)
        version = (Self.hasApprovals(profiles) ? 3 : 2) + (Self.hasPauses(remote) ? 2 : 0)
            + (resourceScopes == nil ? 0 : 4)
        self.profiles = profiles
        self.remote = remote
        var names = Set<String>()
        var identifiers = Set<String>()
        var tokens = Set<String>()
        var owners: [String: String] = [:]
        for profile in previous {
            if let token = profile.token { owners[token] = profile.id }
        }
        for (index, profile) in profiles.enumerated() {
            for (key, grant) in profile.permissions { try grant.validateApproval(for: key) }
            if let grant = profile.permissions[ProviderPermissionKind.mail.rawValue],
               grant != .mail(profile.mailTools, enabled: grant.enabled, asking: grant.mailAccountAsk ?? [:])
            {
                throw BotStoreError.invalidProfile
            }
            let name = try Self.validatedName(profile.name)
            guard names.insert(name.folding(options: .caseInsensitive, locale: nil)).inserted else {
                throw BotStoreError.duplicateName
            }
            if name != profile.name { self.profiles[index].name = name }
            try Self.validateClient(profile.client)
            guard !profile.id.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                  identifiers.insert(profile.id).inserted else { throw BotStoreError.invalidProfile }
            guard let token = profile.token else { continue }
            guard Self.isIssuedKey(token), tokens.insert(token).inserted,
                  owners[token] == nil || owners[token] == profile.id else { throw BotStoreError.invalidCredential }
        }
        try remote?.validate(profiles: profiles, allowingRepeatedOwners: allowingRepeatedOwners)
    }

    static func validatedName(_ name: String) throws -> String {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard (1 ... 48).contains(trimmed.count) else { throw BotStoreError.invalidName }
        return trimmed
    }

    static func validateClient(_ client: String) throws {
        guard ["dot", "grok-bot", "custom"].contains(client) || AgentHarness(rawValue: client) != nil else {
            throw BotStoreError.invalidProfile
        }
    }

    /// ABridge generated unhyphenated UUIDs before switching to prefixed 32-byte base64url keys.
    /// A malformed record must never become a bearer credential with the legacy grants.
    static func isIssuedKey(_ token: String) -> Bool {
        if token.hasPrefix(APIKeyFormatting.livePrefix) {
            let body = token.dropFirst(APIKeyFormatting.livePrefix.count)
            return body.wholeMatch(of: #/[A-Za-z0-9_-]{43}/#) != nil
        }
        return token.wholeMatch(of: #/[A-Fa-f0-9]{32}/#) != nil
    }

    private static func hasApprovals(_ profiles: [BotProfile]) -> Bool {
        profiles.contains { $0.permissions.values.contains(where: \.requiresApproval) }
    }

    private static func hasPauses(_ remote: RemoteAccess?) -> Bool {
        remote?.devices.contains(where: \.isPaused) == true
    }

    private static func scopes(in profiles: [BotProfile]) -> [String: Set<String>]? {
        var result: [String: Set<String>] = [:]
        for profile in profiles {
            for (key, grant) in profile.permissions where grant.resources != nil {
                guard ProviderPermissionKind(rawValue: key)?.hasAgentSelection == true else { continue }
                result[profile.id, default: []].insert(key)
            }
        }
        return result.isEmpty ? nil : result
    }

    /// The version states which restrictions a record carries, so a damaged record cannot lose them.
    private func validateVersion() throws {
        let isScoped = (6 ... 9).contains(version)
        let base = isScoped ? version - 4 : version
        guard (base == 3 || base == 5) == Self.hasApprovals(profiles),
              (base == 4 || base == 5) == Self.hasPauses(remote),
              isScoped == (resourceScopes != nil),
              !isScoped || resourceScopes == Self.scopes(in: profiles)
        else { throw BotStoreError.invalidProfile }
    }

    /// Before version 6 a selection for these apps granted nothing. Keep it off instead of activating it now.
    private mutating func disableOldSelections() -> Bool {
        guard version < 6, let scopes = Self.scopes(in: profiles) else { return false }
        for index in profiles.indices {
            for key in scopes[profiles[index].id] ?? [] {
                profiles[index].permissions[key]?.enabled = false
                profiles[index].permissions[key]?.resources = []
            }
        }
        return true
    }

    /// Only versions 2 and 3 could hold several connections for one agent. Later ones are refused, not reduced.
    private func limitingConnections(
        tunnels: [String: OpenAITunnel], disabledSelections: Bool
    ) throws -> (record: Self, migrated: Bool) {
        let isLegacy = version < 4
        let valid = try Self(validating: profiles, remote: remote, allowingRepeatedOwners: isLegacy)
        let confirmed = valid.remote?.confirmed
        let kept = confirmed?.onePerAgent(profiles: valid.profiles, tunnels: tunnels)
        // A pending key alone is no reason to write. It is never published.
        guard kept != confirmed || disabledSelections else { return (valid, false) }
        guard kept == confirmed || isLegacy else { throw BotStoreError.invalidProfile }
        return try (Self(validating: valid.profiles, remote: kept), true)
    }

    static func decode(
        _ raw: String, accounts: [MailAccount], tunnels: [String: OpenAITunnel] = [:]
    ) throws -> (record: Self, migrated: Bool) {
        let data = Data(raw.utf8)
        var record = try JSONDecoder().decode(Self.self, from: data)
        try record.validateVersion()
        let disabledSelections = record.disableOldSelections()
        switch record.version {
        case 1:
            guard record.remote == nil else { throw BotStoreError.invalidProfile }
            let key = ProviderPermissionKind.mail.rawValue
            for index in record.profiles.indices {
                guard let grant = record.profiles[index].permissions[key] else { continue }
                guard grant.mailAccountTools == nil else { throw BotStoreError.unavailable }
                record.profiles[index].permissions[key] = BotPolicy.migratedMailGrant(grant, accounts: accounts)
            }
            // BotStore validates and saves the entire upgrade before publishing any credentials.
            return (record, true)
        case 2, 3, 6, 7:
            return try record.limitingConnections(tunnels: tunnels, disabledSelections: disabledSelections)
        case 4, 5, 8, 9:
            _ = try JSONDecoder().decode(PauseStates.self, from: data)
            return try record.limitingConnections(tunnels: tunnels, disabledSelections: disabledSelections)
        default:
            throw BotStoreError.unavailable
        }
    }

    func encoded() throws -> String {
        let data = try JSONEncoder().encode(self)
        guard let value = String(data: data, encoding: .utf8) else { throw BotStoreError.saveFailed }
        return value
    }
}

/// Unlike older records, versions 4, 5, 8 and 9 must state for every computer whether it is paused.
private struct PauseStates: Decodable {
    struct Remote: Decodable { let devices: [Device] }
    struct Device: Decodable { let isPaused: Bool }

    let remote: Remote
}
