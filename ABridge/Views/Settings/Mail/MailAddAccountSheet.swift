import SwiftUI

struct MailAddAccountSheet: View {
    let mailAccountsStore: MailAccountsStore

    @State private var draft = MailAccountDraft()
    @State private var password = ""
    @State private var newAlias = ""

    private var proposed: MailAccountDraft {
        var proposed = draft
        if !newAlias.isEmpty { proposed.aliases.append(newAlias) }
        return proposed
    }

    var body: some View {
        let issue = mailAccountsStore.identityIssue(
            address: draft.trimmedAddress, aliases: proposed.aliases, replacing: nil
        )
        MailVerificationSheet(
            store: mailAccountsStore, title: "Add account",
            canVerify: issue == nil && !password.isEmpty, verify: verify
        ) {
            Form {
                Section {
                    Picker("Account", selection: $draft.preset) {
                        ForEach(MailAccountPreset.allCases) { preset in
                            Text(preset.title).tag(preset)
                        }
                    }
                    TextField("Email address", text: $draft.address, prompt: Text("name@example.com"))
                        .textContentType(.emailAddress)
                    if let issue, !draft.trimmedAddress.isEmpty,
                       issue == .invalidAddress || issue == .duplicateAddress
                    {
                        MailAccountFailureView(failure: MailAccountFailure(issue))
                    }
                    MailAccountNameFields(label: $draft.displayName, senderName: $draft.senderName)
                    SecureField("App-specific password", text: $password)
                        .textContentType(.password)
                } footer: {
                    MailAppSpecificPasswordHelp(preset: draft.preset)
                }

                MailAccountAliasesSection(aliases: $draft.aliases, newAlias: $newAlias, issue: issue)

                if draft.preset == .custom {
                    MailCustomServerFields(draft: $draft)
                }
            }
            .formStyle(.grouped)
            .frame(height: draft.preset == .custom ? 480 : 390)
        }
        .onDisappear { password = "" }
    }

    private func verify() async throws(MailAccountFailure) -> MailAccountReview {
        try await mailAccountsStore.verifyAddition(proposed, password: password)
    }
}

/// The account's label and the name recipients see, both optional.
struct MailAccountNameFields: View {
    @Binding var label: String
    @Binding var senderName: String

    var body: some View {
        TextField("Label", text: $label, prompt: Text("Optional"))
            .help("Shown only here and to MCP clients. Never sent with mail.")
        TextField("Sender name", text: $senderName, prompt: Text("Optional"))
            .help("The name recipients see. Leave empty to use the name on your sent mail.")
    }
}

/// An address in the text field participates in validation even before Add is pressed.
struct MailAccountAliasesSection: View {
    @Binding var aliases: [String]
    /// The address typed but not yet added; the sheet adds it on save too.
    @Binding var newAlias: String
    let issue: MailAccountInputError?

    var body: some View {
        Section {
            ForEach(aliases.enumerated(), id: \.offset) { index, alias in
                LabeledContent(alias.isEmpty ? "Empty alias" : alias) {
                    Button("Remove \(alias)", systemImage: "minus.circle") {
                        aliases.remove(at: index)
                    }
                    .labelStyle(.iconOnly)
                    .buttonStyle(.borderless)
                }
            }
            HStack {
                TextField("Alias", text: $newAlias, prompt: Text("alias@example.com"))
                    .textContentType(.emailAddress)
                    .onSubmit(add)
                Button("Add", action: add)
                    .disabled(newAlias.isEmpty || issue != nil)
            }
            if let issue, issue != .invalidAddress, issue != .duplicateAddress {
                MailAccountFailureView(failure: MailAccountFailure(issue))
            }
        } header: {
            Text("Aliases")
        } footer: {
            Text("Enter each email address this mailbox also uses. Each address can belong to only one account.")
                .foregroundStyle(.secondary)
        }
    }

    private func add() {
        guard !newAlias.isEmpty, issue == nil else { return }
        aliases.append(newAlias.trimmingCharacters(in: .whitespacesAndNewlines))
        newAlias = ""
    }
}

struct MailCustomServerFields: View {
    @Binding var draft: MailAccountDraft

    var body: some View {
        Section("Incoming mail (IMAP, SSL/TLS)") {
            TextField("Server", text: $draft.imapHost, prompt: Text("imap.example.com"))
            TextField("Port", text: $draft.imapPort)
        }
        Section("Outgoing mail (SMTP)") {
            TextField("Server", text: $draft.smtpHost, prompt: Text("smtp.example.com"))
            TextField("Port", text: $draft.smtpPort)
            Picker("Security", selection: $draft.smtpSecurity) {
                ForEach(MailSMTPSecurity.allCases) { security in
                    Text(security.title).tag(security)
                }
            }
        }
        Section {
            TextField("User name", text: $draft.username, prompt: Text("Same as the email address"))
        }
    }
}

struct MailAppSpecificPasswordHelp: View {
    let preset: MailAccountPreset

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(preset.passwordHelp)
            if let link = preset.passwordHelpLink {
                Link(link.title, destination: link.url)
            }
        }
        .font(.caption)
        .foregroundStyle(.secondary)
    }
}

struct MailAccountFailureView: View {
    let failure: MailAccountFailure

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Label(failure.title, systemImage: "exclamationmark.triangle.fill")
                .foregroundStyle(.red)
                .textSelection(.enabled)
            if let detail = failure.detail {
                Text(detail)
                    .foregroundStyle(.secondary)
                    .textSelection(.enabled)
            }
        }
        .font(.callout)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
