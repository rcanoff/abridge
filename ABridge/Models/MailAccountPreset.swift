import Foundation

/// Server settings offered by the Add Account sheet, in the order the picker lists them.
enum MailAccountPreset: String, CaseIterable, Identifiable {
    case iCloud
    case gmail
    case custom

    var id: String {
        rawValue
    }

    var title: String {
        switch self {
        case .iCloud: "iCloud"
        case .gmail: "Gmail"
        case .custom: "Other (IMAP)"
        }
    }

    /// Fixed servers; nil for Custom, where the user enters them.
    var servers: MailPresetServers? {
        switch self {
        case .iCloud:
            MailPresetServers(imapHost: "imap.mail.me.com", imapPort: 993, smtpHost: "smtp.mail.me.com", smtpPort: 587)
        case .gmail:
            MailPresetServers(imapHost: "imap.gmail.com", imapPort: 993, smtpHost: "smtp.gmail.com", smtpPort: 587)
        case .custom:
            nil
        }
    }

    var passwordHelp: String {
        switch self {
        case .iCloud:
            "iCloud Mail needs an app-specific password, not your Apple Account password. "
                + "Make one under Sign-In and Security."
        case .gmail:
            "Gmail needs an app password, not your Google Account password. App passwords require "
                + "2-Step Verification. For a Google Workspace account, your admin may have turned them off."
        case .custom:
            "Use an app-specific password if your provider offers one."
        }
    }

    var passwordHelpLink: (title: String, url: URL)? {
        switch self {
        case .iCloud:
            URL(string: "https://account.apple.com").map { ("Open account.apple.com", $0) }
        case .gmail:
            URL(string: "https://myaccount.google.com/apppasswords").map { ("Make a Google app password", $0) }
        case .custom:
            nil
        }
    }

    /// The preset whose servers the account uses, for help text on an existing account. Accounts
    /// store no preset, so an account entered as Custom with Gmail's servers reads as Gmail here.
    static func matching(_ account: MailAccount) -> MailAccountPreset {
        allCases.first { preset in
            preset.servers.map { $0.imapHost == account.imapHost && $0.smtpHost == account.smtpHost } ?? false
        } ?? .custom
    }
}

struct MailPresetServers: Equatable {
    let imapHost: String
    let imapPort: UInt16
    let smtpHost: String
    let smtpPort: UInt16
}

/// What the Add Account sheet collects, without the password.
struct MailAccountDraft: Equatable {
    var preset: MailAccountPreset = .iCloud
    var address = ""
    var displayName = ""
    var senderName = ""
    var aliases: [String] = []
    var imapHost = ""
    var imapPort = "993"
    var smtpHost = ""
    var smtpPort = "587"
    var smtpSecurity: MailSMTPSecurity = .startTLS
    var username = ""

    static let iCloudIMAPHost = MailAccountPreset.iCloud.servers?.imapHost ?? ""
    static let iCloudIMAPPort = MailAccountPreset.iCloud.servers?.imapPort ?? 993
    static let iCloudSMTPHost = MailAccountPreset.iCloud.servers?.smtpHost ?? ""
    static let iCloudSMTPPort = MailAccountPreset.iCloud.servers?.smtpPort ?? 587

    var trimmedAddress: String {
        address.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// Builds the account settings, or says which field to fix. Writes and sending start off.
    func account(identifier: String) -> Result<MailAccount, MailAccountInputError> {
        let address = trimmedAddress
        if let issue = MailAccountValidation().issue(address: address, aliases: aliases) {
            return .failure(issue)
        }
        let name = displayName.trimmingCharacters(in: .whitespacesAndNewlines)
        let senderName = senderName.trimmingCharacters(in: .whitespacesAndNewlines)
        let aliases = aliases.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }

        if let servers = preset.servers {
            // The full address is the user name for iCloud, gmail.com, and Google Workspace alike.
            return .success(MailAccount(
                identifier: identifier,
                address: address,
                displayName: name,
                senderName: senderName,
                aliases: aliases,
                imapHost: servers.imapHost,
                imapPort: servers.imapPort,
                smtpHost: servers.smtpHost,
                smtpPort: servers.smtpPort,
                smtpSecurity: .startTLS,
                username: address,
                allowWrite: false,
                allowSend: false
            ))
        }
        let imapHost = imapHost.trimmingCharacters(in: .whitespacesAndNewlines)
        let smtpHost = smtpHost.trimmingCharacters(in: .whitespacesAndNewlines)
        guard MailAccountValidation.validHost(imapHost) else { return .failure(.missingIMAPHost) }
        guard let imapPort = Self.port(imapPort) else { return .failure(.invalidIMAPPort) }
        guard MailAccountValidation.validHost(smtpHost) else { return .failure(.missingSMTPHost) }
        guard let smtpPort = Self.port(smtpPort) else { return .failure(.invalidSMTPPort) }
        let username = username.trimmingCharacters(in: .whitespacesAndNewlines)
        return .success(MailAccount(
            identifier: identifier,
            address: address,
            displayName: name,
            senderName: senderName,
            aliases: aliases,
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

    private static func port(_ text: String) -> UInt16? {
        guard let port = UInt16(text.trimmingCharacters(in: .whitespacesAndNewlines)), port > 0 else { return nil }
        return port
    }
}

enum MailAccountInputError: Error, Equatable {
    case invalidAddress
    case duplicateAddress
    case invalidAlias
    case duplicateAlias
    case invalidSettings
    case requiresVerification
    case invalidSavedAccount
    case missingPassword
    case missingIMAPHost
    case invalidIMAPPort
    case missingSMTPHost
    case invalidSMTPPort

    var message: String {
        switch self {
        case .invalidAddress: "Enter an email address, like name@example.com."
        case .duplicateAddress: "Another account uses this email address or alias. Choose a different address."
        case .invalidAlias: "Enter a full email address for each alias, like team@example.com."
        case .duplicateAlias: "This alias is already an account address or alias. Choose a different address."
        case .invalidSettings: "These saved server settings are invalid. Remove the account and add it again."
        case .requiresVerification: "This account shared an identifier. Edit it and verify a fresh password."
        case .invalidSavedAccount: "Fix the flagged account in Mail before saving other accounts."
        case .missingPassword: "Enter the app-specific password."
        case .missingIMAPHost: "Enter an IMAP server name without spaces."
        case .invalidIMAPPort: "Enter an IMAP port from 1 to 65535."
        case .missingSMTPHost: "Enter an SMTP server name without spaces."
        case .invalidSMTPPort: "Enter an SMTP port from 1 to 65535."
        }
    }
}
