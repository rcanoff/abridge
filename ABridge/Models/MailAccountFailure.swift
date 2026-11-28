import Foundation

/// A failed add, password change, or removal, worded for the Mail settings tab.
struct MailAccountFailure: Error, Equatable {
    let title: String
    let detail: String?

    init(title: String, detail: String? = nil) {
        self.title = title
        self.detail = detail
    }

    init(_ input: MailAccountInputError) {
        self.init(title: input.message)
    }

    /// Maps a `verifyMailAccount` failure code to plain words. The message comes from Rust, which
    /// never puts credentials in it. `preset` picks which kind of password a rejection points to.
    init(verificationCode code: String?, message: String?, preset: MailAccountPreset = .custom) {
        switch code {
        case "auth_failed":
            self.init(title: "The server rejected the password.", detail: Self.rejectedPasswordDetail(preset))
        case "auth_unsupported":
            self.init(title: "The server doesn't offer a sign-in method ABridge supports.", detail: message)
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
            self.init(title: "These account settings aren't valid.", detail: message)
        default:
            self.init(title: "Couldn't verify the account.", detail: message ?? code)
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
