import Foundation

/// How the SMTP connection is secured. Mirrors the FFI `MailSmtpSecurity` for persistence.
enum MailSMTPSecurity: String, Codable, CaseIterable, Identifiable {
    case startTLS
    case implicitTLS

    var id: String {
        rawValue
    }

    var title: String {
        switch self {
        case .startTLS: "STARTTLS"
        case .implicitTLS: "SSL/TLS"
        }
    }

    var ffiValue: MailSmtpSecurity {
        switch self {
        case .startTLS: .startTls
        case .implicitTLS: .implicitTls
        }
    }
}

/// Non-secret mail account settings, persisted in UserDefaults. The password and the database key
/// live only in the Keychain (`MailCredentialStoring`).
struct MailAccount: Codable, Equatable, Identifiable {
    var identifier: String
    var address: String
    /// The account's label in ABridge and for MCP clients; never put on outgoing mail.
    var displayName: String
    /// The name recipients see. Empty: the core uses the name on the account's own sent mail.
    var senderName: String
    /// Other addresses this mailbox sends and receives as, trimmed, non-empty, and unique.
    var aliases: [String]
    var imapHost: String
    var imapPort: UInt16
    var smtpHost: String
    var smtpPort: UInt16
    var smtpSecurity: MailSMTPSecurity
    var username: String
    var allowWrite: Bool
    var allowSend: Bool
    /// An account recovered from a duplicate ID has no trusted password or cache.
    var requiresVerification = false

    var id: String {
        identifier
    }

    func config(password: String, databaseKey: String) -> MailAccountConfig {
        MailAccountConfig(
            identifier: identifier,
            address: address,
            displayName: displayName,
            senderName: senderName,
            aliases: aliases,
            imapHost: imapHost,
            imapPort: imapPort,
            smtpHost: smtpHost,
            smtpPort: smtpPort,
            smtpSecurity: smtpSecurity.ffiValue,
            username: username,
            password: password,
            databaseKey: databaseKey,
            allowWrite: allowWrite,
            allowSend: allowSend
        )
    }
}

extension MailAccount {
    /// Accounts saved before the sender name or aliases existed decode with them empty.
    init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        identifier = try container.decode(String.self, forKey: .identifier)
        address = try container.decode(String.self, forKey: .address)
        displayName = try container.decode(String.self, forKey: .displayName)
        senderName = try container.decodeIfPresent(String.self, forKey: .senderName) ?? ""
        aliases = try container.decodeIfPresent([String].self, forKey: .aliases) ?? []
        imapHost = try container.decode(String.self, forKey: .imapHost)
        imapPort = try container.decode(UInt16.self, forKey: .imapPort)
        smtpHost = try container.decode(String.self, forKey: .smtpHost)
        smtpPort = try container.decode(UInt16.self, forKey: .smtpPort)
        smtpSecurity = try container.decode(MailSMTPSecurity.self, forKey: .smtpSecurity)
        username = try container.decode(String.self, forKey: .username)
        allowWrite = try container.decode(Bool.self, forKey: .allowWrite)
        allowSend = try container.decode(Bool.self, forKey: .allowSend)
        requiresVerification = try container.decodeIfPresent(Bool.self, forKey: .requiresVerification) ?? false
    }
}

enum MailAccountIdentifier {
    static let length = 8
    static let alphabet = Array("abcdefghijklmnopqrstuvwxyz0123456789")

    /// 8 random characters of `[a-z0-9]`, unique among `existing`.
    static func make(excluding existing: Set<String>) -> String {
        var generator = SystemRandomNumberGenerator()
        return make(excluding: existing, using: &generator)
    }

    static func make(excluding existing: Set<String>, using generator: inout some RandomNumberGenerator) -> String {
        while true {
            let candidate = String((0 ..< length).map { _ in alphabet.randomElement(using: &generator) ?? "a" })
            if !existing.contains(candidate) {
                return candidate
            }
        }
    }
}

/// One account's sync status as the open Mail pane last saw it. Never persisted.
struct MailSyncSample: Equatable {
    /// Awake time without a visible change before a sync counts as delayed.
    static let delay: Duration = .seconds(300)

    /// Nil when the server has no status for the account yet.
    let status: MailAccountStatus?
    let isDelayed: Bool
    /// When a pending sync counts as delayed, kept while its status is unchanged. Nil once settled.
    private let deadline: SuspendingClock.Instant?

    /// Nil once the delay is already showing or cannot happen.
    var pendingDeadline: SuspendingClock.Instant? {
        isDelayed ? nil : deadline
    }

    init(status: MailAccountStatus?, previous: Self?, now: SuspendingClock.Instant) {
        self.status = status
        deadline = switch status?.state {
        case nil, .connecting, .syncing:
            if let previous, previous.status == status { previous.deadline } else { now + Self.delay }
        case .idle, .offline, .authFailed, .error: nil
        }
        isDelayed = deadline.map { $0 <= now } ?? false
    }
}
