@testable import ABridge
import Foundation

/// In-memory `MailCredentialStoring` for unit tests. Never touches the Keychain.
final class MockMailCredentialStore: MailCredentialStoring, @unchecked Sendable {
    private let lock = NSLock()
    private var passwords: [String: String] = [:]
    private var databaseKeys: [String: String] = [:]
    private var events: [String] = []
    var saveError: KeychainError?
    var deleteError: KeychainError?
    var log: MailCallLog?
    /// Thrown by `password(for:)` to simulate an unreadable Keychain item.
    var readError: KeychainError?

    /// Calls in order, such as `save-password:<id>` and `delete:<id>`, for ordering assertions.
    var recordedEvents: [String] {
        lock.withLock { events }
    }

    func storedPassword(for identifier: String) -> String? {
        lock.withLock { passwords[identifier] }
    }

    func storedDatabaseKey(for identifier: String) -> String? {
        lock.withLock { databaseKeys[identifier] }
    }

    func password(for identifier: String) throws -> String? {
        try lock.withLock {
            if let readError {
                throw readError
            }
            return passwords[identifier]
        }
    }

    func savePassword(_ password: String, for identifier: String) throws {
        try lock.withLock {
            events.append("save-password:\(identifier)")
            if let saveError {
                throw saveError
            }
            passwords[identifier] = password
        }
    }

    func loadOrCreateDatabaseKey(for identifier: String) throws -> String {
        try lock.withLock {
            if let existing = databaseKeys[identifier] {
                return existing
            }
            let key = try MailDatabaseKey.generate()
            databaseKeys[identifier] = key
            events.append("create-key:\(identifier)")
            return key
        }
    }

    func deleteCredentials(for identifier: String) throws {
        try lock.withLock {
            events.append("delete:\(identifier)")
            log?.append("delete-credentials:\(identifier)")
            if let deleteError {
                throw deleteError
            }
            passwords[identifier] = nil
            databaseKeys[identifier] = nil
        }
    }
}

/// Scripted `MailCoreServicing`: no network, no Rust calls.
final class MockMailCoreService: MailCoreServicing, @unchecked Sendable {
    private let lock = NSLock()
    private var verifiedConfigs: [MailAccountConfig] = []
    private var deletedIdentifiers: [String] = []
    var verification = MailAccountVerification(ok: true, code: nil, message: nil)
    var beforeVerificationReturns: (@Sendable () -> Void)?
    var log: MailCallLog?

    var verifiedAccounts: [MailAccountConfig] {
        lock.withLock { verifiedConfigs }
    }

    var deletedAccountIdentifiers: [String] {
        lock.withLock { deletedIdentifiers }
    }

    func verify(_ account: MailAccountConfig) async -> MailAccountVerification {
        beforeVerificationReturns?()
        return lock.withLock {
            verifiedConfigs.append(account)
            return verification
        }
    }

    func deleteAccountData(identifier: String) async throws {
        lock.withLock { deletedIdentifiers.append(identifier) }
        log?.append("delete-data:\(identifier)")
    }
}
