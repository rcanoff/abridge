import SwiftUI

struct MailChangePasswordSheet: View {
    let account: MailAccount
    let mailAccountsStore: MailAccountsStore

    @State private var password = ""

    var body: some View {
        MailVerificationSheet(
            store: mailAccountsStore, title: "Change password",
            canVerify: !password.isEmpty, passwordOnly: true, verify: verify
        ) {
            Form {
                Section {
                    LabeledContent("Account", value: account.address)
                    SecureField("New app-specific password", text: $password)
                        .textContentType(.password)
                } footer: {
                    if account.requiresVerification {
                        Text("Check the servers before verifying: \(account.imapHost) and \(account.smtpHost).")
                    }
                    MailAppSpecificPasswordHelp(preset: .matching(account))
                }
            }
            .formStyle(.grouped)
            .frame(height: 230)
        }
        .onDisappear { password = "" }
    }

    private func verify() async throws(MailAccountFailure) -> MailAccountReview {
        try await mailAccountsStore.verifyPassword(password, for: account)
    }
}
