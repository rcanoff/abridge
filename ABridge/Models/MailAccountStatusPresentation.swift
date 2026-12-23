import Foundation

/// Plain-word sync state for one account, shared by its row and its popover.
struct MailAccountStatusPresentation {
    let title: String
    let isProblem: Bool
    let counts: String?
    let lastSync: Date?
    /// Stands in for `lastSync` when there is no date to show.
    let timing: String?
    let guidance: String?

    /// Only a running server has live progress. Every other state hides the last observed counts and dates.
    init(
        sample: MailSyncSample?,
        server: ServerRunState,
        paused: Bool,
        issue: MailAccountInputError?,
        needsPassword: Bool
    ) {
        if let issue {
            self.init(title: "Check account settings", isProblem: true, guidance: Self.repair(issue))
            return
        }
        switch server {
        case .error:
            let guidance = paused
                ? "Couldn't confirm the server stopped. Check MCP Server settings."
                : "Choose Retry in MCP Server settings."
            self.init(title: "Server error", isProblem: true, guidance: guidance)
        case .starting:
            let isDelayed = sample?.isDelayed == true
            let guidance = isDelayed
                ? "No visible progress for 5 minutes. Check MCP Server settings. Restart ABridge if this continues."
                : nil
            self.init(title: paused ? "Pausing" : "Starting", isProblem: isDelayed, guidance: guidance)
        case .stopped:
            let action = paused ? "Resume" : "Start"
            self.init(title: paused ? "Paused" : "Server stopped",
                      guidance: "Choose \(action) in MCP Server settings to sync mail.")
        case .running where paused:
            self.init(title: "Pausing")
        case .running where needsPassword:
            self.init(title: "Password unavailable", isProblem: true,
                      guidance: "Choose Edit to enter the password again, or check your Keychain.")
        case .running:
            self.init(live: sample)
        }
    }

    private init(live sample: MailSyncSample?) {
        let isDelayed = sample?.isDelayed == true
        let delay = isDelayed ? "No visible progress for 5 minutes. Check your connection." : nil
        guard let status = sample?.status else {
            self.init(title: "Starting", isProblem: isDelayed,
                      timing: sample == nil ? nil : Self.firstSyncPending, guidance: delay)
            return
        }
        // Only failures have a fallback. Other states never show `lastError`.
        let (title, fallback): (String, String?) = switch status.state {
        case .connecting: ("Connecting", nil)
        case .syncing: ("Syncing", nil)
        case .idle: (status.indexedCount < status.messageCount ? "Body search incomplete" : "Up to date", nil)
        // Also covers throttling and protocol errors, so it never claims the Mac is offline.
        case .offline: ("Sync interrupted, retrying", "Check your internet connection.")
        case .authFailed: ("Login failed", "Edit the account and check the username and password.")
        case .error: ("Sync error, retrying", "Check the account settings.")
        }
        let lastSync = status.lastSyncUtc.flatMap(Self.date)
        let isWaiting = status.lastSyncUtc == nil && status.state != .idle
        let reason = status.lastError.flatMap { $0.isEmpty ? nil : $0 }
        self.init(
            title: title,
            isProblem: isDelayed || fallback != nil,
            counts: Self.counts(status),
            lastSync: lastSync,
            timing: lastSync != nil ? nil : isWaiting ? Self.firstSyncPending : "Last sync unavailable",
            guidance: fallback.map { reason ?? $0 } ?? delay
        )
    }

    private init(
        title: String,
        isProblem: Bool = false,
        counts: String? = nil,
        lastSync: Date? = nil,
        timing: String? = nil,
        guidance: String? = nil
    ) {
        self.title = title
        self.isProblem = isProblem
        self.counts = counts
        self.lastSync = lastSync
        self.timing = timing
        self.guidance = guidance
    }

    private static let firstSyncPending = "Waiting for first sync this session"

    /// `message` is written for the editor, which can't change a saved account's address.
    private static func repair(_ issue: MailAccountInputError) -> String {
        switch issue {
        case .invalidAddress:
            "This email address is invalid. Remove the account and add it again with the correct address."
        case .duplicateAddress:
            "More than one account uses this address. Remove the duplicate account."
        default: issue.message
        }
    }

    private static func counts(_ status: MailAccountStatus) -> String {
        let messages = status.messageCount == 1 ? "message" : "messages"
        let bodies = status.indexedCount == 1 ? "body" : "bodies"
        return "\(status.messageCount.formatted()) \(messages) indexed · "
            + "\(status.indexedCount.formatted()) \(bodies) cached"
    }

    private static func date(_ value: String) -> Date? {
        if let date = try? Date(value, strategy: .iso8601) {
            return date
        }
        return try? Date(value, strategy: Date.ISO8601FormatStyle(includingFractionalSeconds: true))
    }
}
