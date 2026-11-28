import Foundation

/// Server settings offered by the Add Account sheet.
enum MailAccountPreset: String, CaseIterable, Identifiable {
    case iCloud
    case custom

    var id: String {
        rawValue
    }

    var title: String {
        switch self {
        case .iCloud: "iCloud"
        case .custom: "Other (IMAP)"
        }
    }
}

/// What the Add Account sheet collects, without the password.
struct MailAccountDraft: Equatable {
    var preset: MailAccountPreset = .iCloud
    var address = ""
    var displayName = ""
    var imapHost = ""
    var imapPort = "993"
    var smtpHost = ""
    var smtpPort = "587"
    var smtpSecurity: MailSMTPSecurity = .startTLS
    var username = ""

    static let iCloudIMAPHost = "imap.mail.me.com"
    static let iCloudIMAPPort: UInt16 = 993
    static let iCloudSMTPHost = "smtp.mail.me.com"
    static let iCloudSMTPPort: UInt16 = 587

    var trimmedAddress: String {
        address.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// Builds the account settings, or says which field to fix. Writes and sending start off.
    func account(identifier: String) -> Result<MailAccount, MailAccountInputError> {
        let address = trimmedAddress
        guard Self.looksLikeAddress(address) else { return .failure(.invalidAddress) }
        let name = displayName.trimmingCharacters(in: .whitespacesAndNewlines)

        switch preset {
        case .iCloud:
            return .success(MailAccount(
                identifier: identifier,
                address: address,
                displayName: name,
                imapHost: Self.iCloudIMAPHost,
                imapPort: Self.iCloudIMAPPort,
                smtpHost: Self.iCloudSMTPHost,
                smtpPort: Self.iCloudSMTPPort,
                smtpSecurity: .startTLS,
                username: address,
                allowWrite: false,
                allowSend: false
            ))
        case .custom:
            let imapHost = imapHost.trimmingCharacters(in: .whitespacesAndNewlines)
            let smtpHost = smtpHost.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !imapHost.isEmpty else { return .failure(.missingIMAPHost) }
            guard let imapPort = Self.port(imapPort) else { return .failure(.invalidIMAPPort) }
            guard !smtpHost.isEmpty else { return .failure(.missingSMTPHost) }
            guard let smtpPort = Self.port(smtpPort) else { return .failure(.invalidSMTPPort) }
            let username = username.trimmingCharacters(in: .whitespacesAndNewlines)
            return .success(MailAccount(
                identifier: identifier,
                address: address,
                displayName: name,
                imapHost: imapHost,
                imapPort: imapPort,
                smtpHost: smtpHost,
                smtpPort: smtpPort,
                smtpSecurity: smtpSecurity,
                username: username.isEmpty ? address : username,
                allowWrite: false,
                allowSend: false
            ))
        }
    }

    private static func port(_ text: String) -> UInt16? {
        guard let port = UInt16(text.trimmingCharacters(in: .whitespacesAndNewlines)), port > 0 else { return nil }
        return port
    }

    private static func looksLikeAddress(_ address: String) -> Bool {
        let parts = address.split(separator: "@", omittingEmptySubsequences: false)
        guard parts.count == 2, !parts[0].isEmpty, parts[1].contains(".") else { return false }
        return !address.contains(where: \.isWhitespace)
    }
}

enum MailAccountInputError: Error, Equatable {
    case invalidAddress
    case duplicateAddress
    case missingPassword
    case missingIMAPHost
    case invalidIMAPPort
    case missingSMTPHost
    case invalidSMTPPort

    var message: String {
        switch self {
        case .invalidAddress: "Enter an email address, like name@example.com."
        case .duplicateAddress: "This address is already added."
        case .missingPassword: "Enter the app-specific password."
        case .missingIMAPHost: "Enter the IMAP server."
        case .invalidIMAPPort: "Enter an IMAP port from 1 to 65535."
        case .missingSMTPHost: "Enter the SMTP server."
        case .invalidSMTPPort: "Enter an SMTP port from 1 to 65535."
        }
    }
}
