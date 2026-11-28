import Foundation
import Security

/// Per-account mail secrets: the app-specific password and the encrypted cache's database key.
/// Secrets live only in the Keychain; callers hold them just long enough to hand them to Rust.
protocol MailCredentialStoring: Sendable {
    func password(for identifier: String) throws -> String?
    func savePassword(_ password: String, for identifier: String) throws
    /// Returns the account's database key, creating and saving a new one on first use.
    func loadOrCreateDatabaseKey(for identifier: String) throws -> String
    /// Deletes the password and the database key. Missing items are not an error.
    func deleteCredentials(for identifier: String) throws
}

enum MailKeychainServiceName {
    static func password(bundleIdentifier: String) -> String {
        "\(bundleIdentifier).mail-password"
    }

    static func databaseKey(bundleIdentifier: String) -> String {
        "\(bundleIdentifier).mail-database-key"
    }

    static func currentBundleIdentifier(bundle: Bundle = .main) -> String {
        bundle.bundleIdentifier ?? "io.github.rcanoff.ABridge"
    }
}

enum MailDatabaseKey {
    static let byteCount = 32

    /// 32 random bytes from `SecRandomCopyBytes`, hex-encoded (64 characters).
    static func generate() throws -> String {
        var bytes = [UInt8](repeating: 0, count: byteCount)
        let status = SecRandomCopyBytes(kSecRandomDefault, byteCount, &bytes)
        defer { _ = bytes.withUnsafeMutableBytes { memset_s($0.baseAddress, $0.count, 0, $0.count) } }
        guard status == errSecSuccess else {
            throw KeychainError(message: "could not generate a mail database key (status \(status))")
        }
        return bytes.map { String(format: "%02x", $0) }.joined()
    }
}

struct MailKeychainCredentialStore: MailCredentialStoring {
    private let passwordService: String
    private let databaseKeyService: String

    init(bundleIdentifier: String = MailKeychainServiceName.currentBundleIdentifier()) {
        passwordService = MailKeychainServiceName.password(bundleIdentifier: bundleIdentifier)
        databaseKeyService = MailKeychainServiceName.databaseKey(bundleIdentifier: bundleIdentifier)
    }

    func password(for identifier: String) throws -> String? {
        try load(service: passwordService, account: identifier)
    }

    func savePassword(_ password: String, for identifier: String) throws {
        try save(password, service: passwordService, account: identifier)
    }

    func loadOrCreateDatabaseKey(for identifier: String) throws -> String {
        if let existing = try load(service: databaseKeyService, account: identifier) {
            return existing
        }
        let key = try MailDatabaseKey.generate()
        try save(key, service: databaseKeyService, account: identifier)
        return key
    }

    func deleteCredentials(for identifier: String) throws {
        try delete(service: passwordService, account: identifier)
        try delete(service: databaseKeyService, account: identifier)
    }

    private func load(service: String, account: String) throws -> String? {
        var query = baseQuery(service: service, account: account)
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne

        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        switch status {
        case errSecSuccess:
            guard let data = item as? Data, let value = String(data: data, encoding: .utf8), !value.isEmpty else {
                throw KeychainError(message: "invalid mail credential data in keychain")
            }
            return value
        case errSecItemNotFound:
            return nil
        default:
            throw KeychainError(message: "keychain read failed (status \(status))")
        }
    }

    private func save(_ value: String, service: String, account: String) throws {
        let data = Data(value.utf8)
        let updateStatus = SecItemUpdate(
            baseQuery(service: service, account: account) as CFDictionary,
            [kSecValueData as String: data] as CFDictionary
        )
        switch updateStatus {
        case errSecSuccess:
            return
        case errSecItemNotFound:
            var attributes = baseQuery(service: service, account: account)
            attributes[kSecValueData as String] = data
            attributes[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
            let addStatus = SecItemAdd(attributes as CFDictionary, nil)
            guard addStatus == errSecSuccess else {
                throw KeychainError(message: "keychain write failed (status \(addStatus))")
            }
        default:
            throw KeychainError(message: "keychain update failed (status \(updateStatus))")
        }
    }

    private func delete(service: String, account: String) throws {
        let status = SecItemDelete(baseQuery(service: service, account: account) as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else {
            throw KeychainError(message: "keychain delete failed (status \(status))")
        }
    }

    private func baseQuery(service: String, account: String) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecAttrSynchronizable as String: false,
        ]
    }
}
