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
struct MailSecretsFingerprinter: Sendable {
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

    /// Reads each account's password and database key from the Keychain and builds its FFI config.
    /// An account whose secrets can't be read is left out and named in `unavailableIdentifiers`, so
    /// one broken account never stops the server. The configs hold secrets: build the
    /// `ServerConfig` from them and drop them.
    static func mailLaunchAccounts(
        for accounts: [MailAccount],
        credentials: any MailCredentialStoring
    ) -> MailLaunchAccounts {
        var launch = MailLaunchAccounts(configs: [], unavailableIdentifiers: [])
        for account in accounts {
            guard let password = try? credentials.password(for: account.identifier),
                  let databaseKey = try? credentials.loadOrCreateDatabaseKey(for: account.identifier)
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
