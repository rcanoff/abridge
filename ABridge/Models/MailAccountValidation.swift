import Foundation

/// Validates the non-secret settings before opening the Keychain. Account addresses take priority
/// over aliases regardless of list order. With two claims of the same kind neither is a safe sender.
struct MailAccountValidation {
    private(set) var issues: [String: MailAccountInputError] = [:]
    private var addresses: [Data: String] = [:]
    private var aliases: [Data: String] = [:]

    init(_ accounts: [MailAccount] = []) {
        var identifiers = Set<String>()
        for account in accounts {
            let id = account.identifier
            if !identifiers.insert(id).inserted || !Self.validSettings(account) {
                issues[id] = .invalidSettings
            } else if let key = Self.key(account.address) {
                Self.register(key, for: id, in: &addresses, error: .duplicateAddress, issues: &issues)
                if account.requiresVerification { issues[id] = .requiresVerification }
            } else {
                issues[id] = .invalidAddress
            }
        }
        for account in accounts where issues[account.identifier] == nil {
            var keys: [Data] = []
            for alias in account.aliases {
                guard let key = Self.key(alias) else {
                    issues[account.identifier] = .invalidAlias
                    break
                }
                guard addresses[key] == nil else {
                    issues[account.identifier] = .duplicateAlias
                    break
                }
                keys.append(key)
            }
            // A malformed account must not reserve its remaining aliases.
            if issues[account.identifier] == nil {
                for key in keys {
                    Self.register(key, for: account.identifier, in: &aliases, error: .duplicateAlias, issues: &issues)
                }
            }
        }
    }

    static func usableAccounts(_ accounts: [MailAccount], unavailableIDs: Set<String>) -> [MailAccount] {
        let issues = MailAccountValidation(accounts).issues
        return accounts.filter { issues[$0.id] == nil && !unavailableIDs.contains($0.id) }
    }

    /// Check a proposed identity against the other accounts, excluding the version it replaces.
    func issue(
        address: String, aliases proposed: [String], repairingAmong others: [MailAccount]? = nil
    ) -> MailAccountInputError? {
        guard let primary = Self.key(address) else { return .invalidAddress }
        guard addresses[primary] == nil, aliases[primary] == nil else { return .duplicateAddress }
        var seen = Set([primary])
        for alias in proposed {
            guard let key = Self.key(alias) else { return .invalidAlias }
            guard addresses[key] == nil, aliases[key] == nil, seen.insert(key).inserted else {
                return .duplicateAlias
            }
        }
        guard !issues.isEmpty else { return nil }
        guard let others else { return .invalidSavedAccount }
        /// Quarantined accounts do not reserve aliases at launch, but a repair must not claim one.
        func claimed(_ address: String) -> Bool {
            Self.key(address).map(seen.contains) ?? false
        }
        for account in others where issues[account.id] != nil {
            if claimed(account.address) || account.aliases.contains(where: claimed) {
                return .duplicateAlias
            }
        }
        return nil
    }

    static func validHost(_ host: String) -> Bool {
        !host.isEmpty && !host.unicodeScalars.contains {
            $0.properties.isWhitespace || $0.properties.generalCategory == .control
        }
    }

    static func validSettings(_ account: MailAccount) -> Bool {
        account.identifier.utf8.count == MailAccountIdentifier.length
            && account.identifier.allSatisfy { MailAccountIdentifier.alphabet.contains($0) }
            && validHost(account.imapHost) && validHost(account.smtpHost)
            && account.imapPort > 0 && account.smtpPort > 0
            && account.username.unicodeScalars.contains { !$0.properties.isWhitespace }
    }

    /// Rust compares the trimmed, ASCII-folded UTF-8 bytes, not Unicode canonical equivalents.
    private static func key(_ address: String) -> Data? {
        mailAddressKey(address: address).map { Data($0.utf8) }
    }

    private static func register(
        _ key: Data, for id: String, in owners: inout [Data: String],
        error: MailAccountInputError, issues: inout [String: MailAccountInputError]
    ) {
        if let other = owners[key] {
            issues[other] = error
            issues[id] = error
        } else {
            owners[key] = id
        }
    }
}
