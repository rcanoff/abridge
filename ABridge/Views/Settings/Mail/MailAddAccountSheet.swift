import SwiftUI

struct MailAddAccountSheet: View {
    let mailAccountsStore: MailAccountsStore

    @Environment(\.dismiss) private var dismiss
    @State private var draft = MailAccountDraft()
    @State private var password = ""
    @State private var failure: MailAccountFailure?

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Form {
                Section {
                    Picker("Account", selection: $draft.preset) {
                        ForEach(MailAccountPreset.allCases) { preset in
                            Text(preset.title).tag(preset)
                        }
                    }
                    TextField("Email address", text: $draft.address, prompt: Text("name@example.com"))
                        .textContentType(.emailAddress)
                    MailAccountNameFields(label: $draft.displayName, senderName: $draft.senderName)
                    SecureField("App-specific password", text: $password)
                        .textContentType(.password)
                } footer: {
                    MailAppSpecificPasswordHelp(preset: draft.preset)
                }

                if draft.preset == .custom {
                    MailCustomServerFields(draft: $draft)
                }
            }
            .formStyle(.grouped)
            // A grouped Form in a sheet takes only its minimum height and clips the Custom fields;
            // 580 shows them on small screens and leaves room for the buttons (the Form scrolls).
            .frame(minHeight: draft.preset == .custom ? 580 : 340)
            .disabled(mailAccountsStore.isVerifying)
            .onChange(of: draft) { failure = nil }

            if let failure {
                MailAccountFailureView(failure: failure)
                    .padding(.horizontal, 20)
            }

            MailSheetActions(
                isVerifying: mailAccountsStore.isVerifying,
                confirmTitle: "Verify and Add",
                onCancel: { dismiss() },
                onConfirm: add
            )
        }
        .frame(width: 480)
        .onDisappear { password = "" }
    }

    private func add() {
        failure = nil
        Task {
            let result = await mailAccountsStore.addAccount(draft, password: password)
            if let result {
                failure = result
            } else {
                password = ""
                dismiss()
            }
        }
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

struct MailSheetActions: View {
    let isVerifying: Bool
    let confirmTitle: String
    let onCancel: () -> Void
    let onConfirm: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            if isVerifying {
                ProgressView()
                    .controlSize(.small)
                Text("Checking with the server…")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
            Spacer()
            Button("Cancel", role: .cancel, action: onCancel)
                .keyboardShortcut(.cancelAction)
            Button(confirmTitle, action: onConfirm)
                .keyboardShortcut(.defaultAction)
                .disabled(isVerifying)
        }
        .padding(20)
    }
}
