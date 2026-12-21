import Foundation

/// Plain-word sync state for an account row.
enum MailAccountStatusPresentation {
    /// The server left the account out because its Keychain password or key couldn't be read.
    static let passwordMissingTitle = "Check your Keychain or enter the password again."

    static func stateTitle(_ state: MailAccountState) -> String {
        switch state {
        case .connecting: "Connecting"
        case .syncing: "Syncing"
        case .idle: "Up to date"
        case .offline: "Offline, retrying"
        case .authFailed: "Password rejected, change it to resume"
        case .error: "Sync error, retrying"
        }
    }

    /// When the server has no status for the account yet.
    static func missingStatusTitle(serverRunning: Bool) -> String {
        serverRunning ? "Starting" : "Not syncing: the MCP server is off"
    }

    static func countsLine(_ status: MailAccountStatus) -> String {
        let messages = status.messageCount.formatted()
        let indexed = status.indexedCount.formatted()
        let unit = status.messageCount == 1 ? "message" : "messages"
        return "\(messages) \(unit), \(indexed) indexed for search"
    }

    static func lastSyncDate(_ status: MailAccountStatus) -> Date? {
        guard let value = status.lastSyncUtc else { return nil }
        if let date = try? Date(value, strategy: .iso8601) {
            return date
        }
        return try? Date(value, strategy: Date.ISO8601FormatStyle(includingFractionalSeconds: true))
    }

    static func isProblem(_ state: MailAccountState) -> Bool {
        switch state {
        case .authFailed, .error, .offline: true
        case .connecting, .syncing, .idle: false
        }
    }
}

struct MailAccountAccess {
    let canChange: Bool
    let canSend: Bool
    let title: String

    init(account: MailAccount, enabled: [String]) {
        canChange = account.allowWrite && enabled.contains { ["mail.draft", "mail.edit", "mail.delete"].contains($0) }
        canSend = account.allowSend && enabled.contains("mail.send")
        if canSend {
            title = "Sending enabled"
        } else if canChange {
            title = "Changes enabled"
        } else if enabled.contains("mail.read") || enabled.contains("mail.search") {
            title = "Read-only"
        } else {
            title = "Paused"
        }
    }
}
