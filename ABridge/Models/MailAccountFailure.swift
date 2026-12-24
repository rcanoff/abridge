import Foundation

/// An account error safe to display in settings.
struct MailAccountFailure: Error, Equatable {
    let title: String
    let detail: String?

    static let keychainSave = MailAccountFailure(
        title: "Couldn't save to the Keychain.", detail: "Check that your login Keychain is unlocked."
    )
    static let botAccess = MailAccountFailure(
        title: "Couldn't clear agent access. The account is unchanged and the MCP server is off."
    )

    init(title: String, detail: String? = nil) {
        self.title = title
        self.detail = detail
    }

    init(_ input: MailAccountInputError) {
        self.init(title: input.message)
    }

    /// Never display a server response or an unknown failure code alongside credential fields.
    init(verificationCode code: String?, preset: MailAccountPreset = .custom) {
        switch code {
        case "auth_failed":
            self.init(title: "The server rejected the password.", detail: Self.rejectedPasswordDetail(preset))
        case "auth_unsupported":
            self.init(title: "The server doesn't offer a sign-in method ABridge supports.")
        case "network_unreachable", "connect_timeout", "connection_closed", "command_timeout":
            self.init(
                title: "Can't reach the mail server.",
                detail: "Check your internet connection and the server names and ports."
            )
        case "tls_failed", "starttls_unavailable":
            self.init(
                title: "Can't make a secure connection to the server.",
                detail: "Check the server names, ports, and SMTP security."
            )
        case "invalid_config":
            self.init(title: "Check your email address, aliases, and server settings.")
        default:
            self.init(title: "Couldn't verify the account.", detail: "Check your mail settings and try again.")
        }
    }

    static func rejectedPasswordDetail(_ preset: MailAccountPreset) -> String {
        switch preset {
        case .iCloud:
            "Check the address and use an app-specific password, not your Apple Account password."
        case .gmail:
            "Check the address and use a Google app password, not your Google Account password. "
                + "App passwords need 2-Step Verification."
        case .custom:
            "Check the address and use an app-specific password, not your account password."
        }
    }
}
