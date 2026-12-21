import Foundation
import Security

struct KeychainError: Error, Equatable {
    let message: String
}

protocol BearerTokenPersisting: Sendable {
    func loadBearerToken() throws -> String?
    func saveBearerToken(_ token: String) throws
    func deleteBearerToken() throws
}

extension BearerTokenPersisting {
    /// Single-key operations must never expose or replace the multi-bot record.
    func loadOrCreateBearerToken() throws -> String {
        if let key = try loadSingleKey() { return key }
        return try issueSingleKey()
    }

    func rotateBearerToken() throws -> String {
        _ = try loadSingleKey()
        return try issueSingleKey()
    }

    private func loadSingleKey() throws -> String? {
        guard let value = try loadBearerToken() else { return nil }
        guard value.wholeMatch(of: #/[a-zA-Z0-9_-]+/#) != nil else { throw BotStoreError.unavailable }
        return value
    }

    private func issueSingleKey() throws -> String {
        let token = try APIKeyFormatting.generateAPIKey()
        try saveBearerToken(token)
        return token
    }
}

enum BearerTokenServiceName {
    /// Release bundle `io.github.rcanoff.ABridge` keeps this exact item name.
    static let release = "io.github.rcanoff.ABridge.mcp-bearer-token"

    static func serviceName(bundleIdentifier: String) -> String {
        "\(bundleIdentifier).mcp-bearer-token"
    }

    static func current(bundle: Bundle = .main) -> String {
        serviceName(bundleIdentifier: bundle.bundleIdentifier ?? "io.github.rcanoff.ABridge")
    }
}

struct KeychainService: BearerTokenPersisting {
    private let service: String
    private let account: String

    init(
        service: String = BearerTokenServiceName.current(),
        account: String = "default"
    ) {
        self.service = service
        self.account = account
    }

    func loadBearerToken() throws -> String? {
        var query = baseQuery()
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne

        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)

        switch status {
        case errSecSuccess:
            guard let data = item as? Data,
                  let token = String(data: data, encoding: .utf8),
                  !token.isEmpty
            else {
                throw KeychainError(message: "invalid token data in keychain")
            }
            return token
        case errSecItemNotFound:
            return nil
        default:
            throw KeychainError(message: "keychain read failed (status \(status))")
        }
    }

    func saveBearerToken(_ token: String) throws {
        guard let data = token.data(using: .utf8) else {
            throw KeychainError(message: "token is not valid UTF-8")
        }

        let updateAttributes = [kSecValueData as String: data]
        let updateStatus = SecItemUpdate(baseQuery() as CFDictionary, updateAttributes as CFDictionary)

        switch updateStatus {
        case errSecSuccess:
            return
        case errSecItemNotFound:
            var attributes = baseQuery()
            attributes[kSecValueData as String] = data
            attributes[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly

            let addStatus = SecItemAdd(attributes as CFDictionary, nil)
            guard addStatus == errSecSuccess else {
                throw KeychainError(message: "keychain write failed (status \(addStatus))")
            }
        default:
            throw KeychainError(message: "keychain update failed (status \(updateStatus))")
        }
    }

    func deleteBearerToken() throws {
        let status = SecItemDelete(baseQuery() as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else {
            throw KeychainError(message: "keychain delete failed (status \(status))")
        }
    }

    private func baseQuery() -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
    }
}
