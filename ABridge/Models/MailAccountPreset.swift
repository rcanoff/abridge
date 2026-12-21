import Foundation

/// Server settings offered by the account editor, in picker order.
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
            URL(string: "https://account.apple.com").map { ("Apple Account", $0) }
        case .gmail:
            URL(string: "https://myaccount.google.com/apppasswords").map { ("Google app password", $0) }
        case .custom:
            nil
        }
    }

    /// Only select a fixed preset when it can reproduce the entire saved connection.
    static func matching(_ account: MailAccount) -> MailAccountPreset {
        allCases.first { preset in
            preset.servers?.matches(account, username: account.address) == true
        } ?? .custom
    }
}

struct MailPresetServers: Equatable {
    let imapHost: String
    let imapPort: UInt16
    let smtpHost: String
    let smtpPort: UInt16
    var smtpSecurity: MailSMTPSecurity = .startTLS

    func matches(_ account: MailAccount, username: String) -> Bool {
        // The server receives UTF-8 bytes, not Swift's canonically equivalent strings.
        imapHost.utf8.elementsEqual(account.imapHost.utf8) && imapPort == account.imapPort
            && smtpHost.utf8.elementsEqual(account.smtpHost.utf8) && smtpPort == account.smtpPort
            && smtpSecurity == account.smtpSecurity && username.utf8.elementsEqual(account.username.utf8)
    }
}

extension MailAccount {
    func hasSameConnection(as other: MailAccount) -> Bool {
        MailPresetServers(
            imapHost: imapHost, imapPort: imapPort, smtpHost: smtpHost, smtpPort: smtpPort, smtpSecurity: smtpSecurity
        ).matches(other, username: username)
    }
}

/// What the account editor collects, without the password.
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

    init() {}

    init(account: MailAccount) {
        preset = .matching(account)
        address = account.address
        displayName = account.displayName
        senderName = account.senderName
        aliases = account.aliases
        imapHost = account.imapHost
        imapPort = String(account.imapPort)
        smtpHost = account.smtpHost
        smtpPort = String(account.smtpPort)
        smtpSecurity = account.smtpSecurity
        username = account.username.utf8.elementsEqual(account.address.utf8) ? "" : account.username
    }

    var trimmedAddress: String {
        address.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    func changesConnection(from account: MailAccount) -> Bool {
        guard let connection = try? connection() else { return true }
        return !connection.servers.matches(account, username: connection.username)
    }

    /// Builds the account settings, or says which field to fix. Writes and sending start off.
    func account(identifier: String) -> Result<MailAccount, MailAccountInputError> {
        let address = trimmedAddress
        if let issue = MailAccountValidation().issue(address: address, aliases: aliases) {
            return .failure(issue)
        }
        do {
            let (servers, username) = try connection()
            return .success(MailAccount(
                identifier: identifier,
                address: address,
                displayName: displayName.trimmingCharacters(in: .whitespacesAndNewlines),
                senderName: senderName.trimmingCharacters(in: .whitespacesAndNewlines),
                aliases: aliases.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) },
                imapHost: servers.imapHost,
                imapPort: servers.imapPort,
                smtpHost: servers.smtpHost,
                smtpPort: servers.smtpPort,
                smtpSecurity: servers.smtpSecurity,
                username: username,
                allowWrite: false,
                allowSend: false
            ))
        } catch {
            return .failure(error)
        }
    }

    private func connection() throws(MailAccountInputError) -> (servers: MailPresetServers, username: String) {
        if let servers = preset.servers { return (servers, trimmedAddress) }
        let imapHost = imapHost.trimmingCharacters(in: .whitespacesAndNewlines)
        let smtpHost = smtpHost.trimmingCharacters(in: .whitespacesAndNewlines)
        guard MailAccountValidation.validHost(imapHost) else { throw .missingIMAPHost }
        guard let imapPort = Self.port(imapPort) else { throw .invalidIMAPPort }
        guard MailAccountValidation.validHost(smtpHost) else { throw .missingSMTPHost }
        guard let smtpPort = Self.port(smtpPort) else { throw .invalidSMTPPort }
        let username = username.trimmingCharacters(in: .whitespacesAndNewlines)
        let servers = MailPresetServers(
            imapHost: imapHost, imapPort: imapPort, smtpHost: smtpHost, smtpPort: smtpPort, smtpSecurity: smtpSecurity
        )
        return (servers, username.isEmpty ? trimmedAddress : username)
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
