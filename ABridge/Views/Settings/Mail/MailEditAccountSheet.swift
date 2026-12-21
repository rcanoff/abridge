import SwiftUI

struct MailEditAccountSheet: View {
    let account: MailAccount
    let mailAccountsStore: MailAccountsStore

    @State private var label: String
    @State private var senderName: String
    @State private var aliases: [String]
    @State private var newAlias = ""
    @State private var password = ""

    init(account: MailAccount, mailAccountsStore: MailAccountsStore) {
        self.account = account
        self.mailAccountsStore = mailAccountsStore
        _label = State(initialValue: account.displayName)
        _senderName = State(initialValue: account.senderName)
        _aliases = State(initialValue: account.aliases)
    }

    private var proposedAliases: [String] {
        newAlias.isEmpty ? aliases : aliases + [newAlias]
    }

    var body: some View {
        let issue = mailAccountsStore.identityIssue(
            address: account.address, aliases: proposedAliases, replacing: account
        )
        MailVerificationSheet(
            store: mailAccountsStore, title: "Edit account",
            canVerify: issue == nil && (!account.requiresVerification || !password.isEmpty), verify: verify
        ) {
            Form {
                Section {
                    LabeledContent("Account", value: account.address)
                    if issue == .invalidAddress || issue == .duplicateAddress {
                        MailAccountFailureView(failure: MailAccountFailure(.invalidSettings))
                    }
                    MailAccountNameFields(label: $label, senderName: $senderName)
                }

                MailAccountAliasesSection(aliases: $aliases, newAlias: $newAlias, issue: issue)
                Section {
                    SecureField(
                        "App-specific password", text: $password,
                        prompt: Text(account.requiresVerification ? "Required" : "Use saved password")
                    )
                    .textContentType(.password)
                } footer: {
                    if account.requiresVerification {
                        Text("Check the servers before verifying: \(account.imapHost) and \(account.smtpHost).")
                    } else {
                        Text("Leave blank to use the saved password. A new password replaces it only when you save.")
                    }
                }
            }
            .formStyle(.grouped)
            .frame(height: 390)
        }
        .onDisappear { password = "" }
    }

    private func verify() async throws(MailAccountFailure) -> MailAccountReview {
        try await mailAccountsStore.verifyIdentity(
            label: label, senderName: senderName, aliases: proposedAliases, for: account, password: password
        )
    }
}
