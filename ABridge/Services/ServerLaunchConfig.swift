import CryptoKit
import Foundation

/// Host, port or mail changes need a new server. The host can replace agent access in place.
struct ServerLaunchSignature: Equatable {
    let host: String
    let port: UInt16
    var bots: [BotAccess]
    let mailAccounts: [MailAccount]
    /// Keyed digest of the mail passwords and database keys, so a password change restarts the
    /// server without the service keeping the password itself.
    let mailSecretsFingerprint: Data
}

/// HMAC-SHA256 over mail secrets with a key that exists only in this process's memory.
struct MailSecretsFingerprinter {
    private let key = SymmetricKey(size: .bits256)

    func fingerprint(_ configs: [MailAccountConfig]) -> Data {
        var hmac = HMAC<SHA256>(key: key)
        for config in configs {
            for part in [config.identifier, config.password, config.databaseKey] {
                let bytes = Data(part.utf8)
                hmac.update(data: withUnsafeBytes(of: UInt64(bytes.count).littleEndian) { Data($0) })
                hmac.update(data: bytes)
            }
        }
        return Data(hmac.finalize())
    }
}

enum ServerLaunchConfig {
    /// Every provider Rust may route to. Mail is Rust-native; its tools appear only with accounts.
    static let enabledProviders: [ProviderConfig] = [
        ProviderConfig(name: "eventkit", enabled: true),
        ProviderConfig(name: "contacts", enabled: true),
        ProviderConfig(name: "notes", enabled: true),
        ProviderConfig(name: "messages", enabled: true),
        ProviderConfig(name: "mapkit", enabled: true),
        ProviderConfig(name: "corelocation", enabled: true),
        ProviderConfig(name: "vision", enabled: true),
        ProviderConfig(name: "diagnostics", enabled: true),
        ProviderConfig(name: "mail", enabled: true),
    ]

    /// Leave invalid or inaccessible accounts in Settings for repair. Never access their Keychain
    /// items until the saved settings are valid. Drop the configs once Rust has the secrets.
    static func mailLaunchAccounts(
        for accounts: [MailAccount],
        credentials: any MailCredentialStoring
    ) -> MailLaunchAccounts {
        let issues = MailAccountValidation(accounts).issues
        var launch = MailLaunchAccounts(configs: [], unavailableIdentifiers: Set(issues.keys))
        for account in accounts where issues[account.identifier] == nil {
            guard let password = try? credentials.password(for: account.identifier), !password.isEmpty,
                  let databaseKey = try? credentials.loadOrCreateDatabaseKey(for: account.identifier),
                  databaseKey.utf8.count == MailDatabaseKey.byteCount * 2,
                  databaseKey.allSatisfy({ $0.isASCII && $0.isHexDigit })
            else {
                launch.unavailableIdentifiers.insert(account.identifier)
                continue
            }
            launch.configs.append(account.config(password: password, databaseKey: databaseKey))
        }
        return launch
    }

    static func mailGuards(for bots: [BotAccess]) -> (writable: Set<String>, sendable: Set<String>) {
        // Rust checks these account-wide guards in addition to the calling agent's exact grant.
        var writable = Set<String>()
        var sendable = Set<String>()
        for bot in bots {
            for (id, tools) in bot.mailAccountTools {
                for name in tools where bot.toolNames.contains(name) {
                    if BotPolicy.mailWriteTools.contains(name) { writable.insert(id) }
                    if BotPolicy.mailSendTools.contains(name) { sendable.insert(id) }
                }
            }
        }
        return (writable, sendable)
    }

    static func makeServerConfig(
        signature: ServerLaunchSignature,
        appVersion: String,
        mailAccounts: [MailAccountConfig],
        mailDataDir: String
    ) -> ServerConfig {
        let (writable, sendable) = mailGuards(for: signature.bots)
        var accounts = mailAccounts
        for index in accounts.indices {
            let id = accounts[index].identifier
            accounts[index].allowWrite = writable.contains(id)
            accounts[index].allowSend = sendable.contains(id)
        }
        return ServerConfig(
            host: signature.host,
            port: signature.port,
            bots: signature.bots,
            appVersion: appVersion,
            enabledProviders: enabledProviders,
            enabledCapabilities: BotPolicy.capabilities(for: signature.bots),
            mailAccounts: accounts,
            mailDataDir: mailDataDir
        )
    }
}

struct MailLaunchAccounts {
    var configs: [MailAccountConfig]
    var unavailableIdentifiers: Set<String>

    /// A password or key may fail after policy validated the account settings. Recheck each
    /// bot's own scope: a working account outside it must never keep that bot's tools enabled.
    func restrictingMail(in bots: [BotAccess]) -> [BotAccess] {
        Self.restrictingMail(in: bots, available: Set(configs.map(\.identifier)))
    }

    static func restrictingMail(in bots: [BotAccess], available: Set<String>) -> [BotAccess] {
        bots.map { bot in
            guard !bot.mailAccountTools.isEmpty || bot.toolNames.contains(where: { $0.hasPrefix("mail_") }) else {
                return bot
            }
            var updated = bot
            updated.mailAccountTools = bot.mailAccountTools.filter { available.contains($0.key) }
            let remaining = Set(updated.mailAccountTools.values.joined())
            updated.toolNames.removeAll { $0.hasPrefix("mail_") && !remaining.contains($0) }
            if var approvals = updated.approvals {
                approvals.mailAccountTools = approvals.mailAccountTools.filter { available.contains($0.key) }
                updated.approvals = approvals.toolNames.isEmpty && approvals.mailAccountTools.isEmpty ? nil : approvals
            }
            return updated
        }
    }
}
