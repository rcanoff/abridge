import Foundation

/// Rust mail calls that run outside the server: account verification and cache removal.
protocol MailCoreServicing: Sendable {
    /// Logs in to IMAP and SMTP without sending mail. Runs off the main actor.
    func verify(_ account: MailAccountConfig) async -> MailAccountVerification
    /// Removes the account's encrypted cache. Call only after the server runs without the account.
    func deleteAccountData(identifier: String) async throws
}

enum MailDataDirectory {
    /// `~/Library/Application Support/<bundle identifier>/Mail`, so Debug and Release keep separate caches.
    static func url(bundleIdentifier: String = MailKeychainServiceName.currentBundleIdentifier()) -> URL {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSHomeDirectory()).appending(path: "Library/Application Support")
        return support
            .appending(path: bundleIdentifier, directoryHint: .isDirectory)
            .appending(path: "Mail", directoryHint: .isDirectory)
    }

    static var path: String {
        url().path(percentEncoded: false)
    }
}

struct MailCoreService: MailCoreServicing {
    let mailDataDir: String

    init(mailDataDir: String = MailDataDirectory.path) {
        self.mailDataDir = mailDataDir
    }

    func verify(_ account: MailAccountConfig) async -> MailAccountVerification {
        await Task.detached(priority: .userInitiated) {
            verifyMailAccount(account: account)
        }.value
    }

    func deleteAccountData(identifier: String) async throws {
        let directory = mailDataDir
        do {
            try await Task.detached(priority: .utility) {
                try deleteMailAccountData(mailDataDir: directory, identifier: identifier)
            }.value
        } catch let error as CoreError {
            throw ServerOperationError(message: ServerService.userMessage(for: error))
        }
    }
}
