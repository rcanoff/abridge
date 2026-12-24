import Foundation

/// The entire credential store, including revoked profiles and the last deletion, is one atomic value.
struct BotRecord: Codable {
    private let version: Int
    private(set) var profiles: [BotProfile]
    let remote: RemoteAccess?

    init(validating profiles: [BotProfile], previous: [BotProfile] = [], remote: RemoteAccess? = nil) throws {
        // An older app must refuse the record, not silently turn Ask into Allow.
        version = Self.hasApprovals(profiles) ? 3 : 2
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
        try remote?.validate(profiles: profiles)
    }

    static func validatedName(_ name: String) throws -> String {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard (1 ... 48).contains(trimmed.count) else { throw BotStoreError.invalidName }
        return trimmed
    }

    static func validateClient(_ client: String) throws {
        guard client == "dot" || client == "custom" || AgentHarness(rawValue: client) != nil else {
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

    static func decode(_ raw: String, accounts: [MailAccount]) throws -> (record: Self, migrated: Bool) {
        var record = try JSONDecoder().decode(Self.self, from: Data(raw.utf8))
        if (1 ... 3).contains(record.version), (record.version == 3) != hasApprovals(record.profiles) {
            throw BotStoreError.invalidProfile
        }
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
        case 2, 3:
            return try (Self(validating: record.profiles, remote: record.remote), false)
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
