import CryptoKit
import Foundation

/// What a running server was built from. Any difference means stop and rebuild, because Rust
/// takes its whole configuration at `createServer`.
struct ServerLaunchSignature: Equatable {
    let host: String
    let port: UInt16
    let bearerToken: String
    let capabilities: [String]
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

    /// Mail tools exist only for usable accounts; without one, mail capabilities are not sent.
    static func capabilities(_ capabilities: [String], usableMailAccounts: Int) -> [String] {
        guard usableMailAccounts == 0 else { return capabilities }
        let mail = Set(CapabilityCatalog.mailCapabilities.map(\.capabilityID))
        return capabilities.filter { !mail.contains($0) }
    }

    static func makeServerConfig(
        signature: ServerLaunchSignature,
        appVersion: String,
        mailAccounts: [MailAccountConfig],
        mailDataDir: String
    ) -> ServerConfig {
        ServerConfig(
            host: signature.host,
            port: signature.port,
            bearerToken: signature.bearerToken,
            appVersion: appVersion,
            enabledProviders: enabledProviders,
            enabledCapabilities: signature.capabilities,
            mailAccounts: mailAccounts,
            mailDataDir: mailDataDir
        )
    }
}

struct MailLaunchAccounts {
    var configs: [MailAccountConfig]
    var unavailableIdentifiers: Set<String>
}
