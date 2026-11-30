@testable import ABridge
import Foundation

/// Made-up account data shared by the mail tests.
enum MailTestSupport {
    static let address = "jpark@example.com"
    static let password = "abcd-efgh-ijkl-mnop"

    @MainActor
    static func isolatedSettings(_ suiteName: String) -> (AppSettings, UserDefaults) {
        let defaults = UserDefaults(suiteName: suiteName) ?? .standard
        defaults.removePersistentDomain(forName: suiteName)
        return (AppSettings(defaults: defaults), defaults)
    }

    static func account(identifier: String = "jpark001", address: String = address) -> MailAccount {
        MailAccount(
            identifier: identifier,
            address: address,
            displayName: "Jordan Park",
            senderName: "",
            aliases: [],
            imapHost: MailAccountDraft.iCloudIMAPHost,
            imapPort: MailAccountDraft.iCloudIMAPPort,
            smtpHost: MailAccountDraft.iCloudSMTPHost,
            smtpPort: MailAccountDraft.iCloudSMTPPort,
            smtpSecurity: .startTLS,
            username: address,
            allowWrite: false,
            allowSend: false
        )
    }

    static func iCloudDraft(address: String = address) -> MailAccountDraft {
        var draft = MailAccountDraft()
        draft.address = address
        draft.displayName = "Jordan Park"
        return draft
    }
}

/// Thread-safe ordered record of calls across mocks.
final class MailCallLog: @unchecked Sendable {
    private let lock = NSLock()
    private var entries: [String] = []

    func append(_ entry: String) {
        lock.withLock { entries.append(entry) }
    }

    var all: [String] {
        lock.withLock { entries }
    }
}
