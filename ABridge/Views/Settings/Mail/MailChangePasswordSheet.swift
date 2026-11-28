import SwiftUI

struct MailChangePasswordSheet: View {
    let account: MailAccount
    let mailAccountsStore: MailAccountsStore

    @Environment(\.dismiss) private var dismiss
    @State private var password = ""
    @State private var failure: MailAccountFailure?

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Form {
                Section {
                    LabeledContent("Account", value: account.address)
                    SecureField("New app-specific password", text: $password)
                        .textContentType(.password)
                } footer: {
                    MailAppSpecificPasswordHelp(preset: account.imapHost == MailAccountDraft.iCloudIMAPHost
                        ? .iCloud : .custom)
                }
            }
            .formStyle(.grouped)
            .disabled(mailAccountsStore.isVerifying)

            if let failure {
                MailAccountFailureView(failure: failure)
                    .padding(.horizontal, 20)
            }

            MailSheetActions(
                isVerifying: mailAccountsStore.isVerifying,
                confirmTitle: "Verify and Save",
                onCancel: { dismiss() },
                onConfirm: save
            )
        }
        .frame(width: 440)
        .onDisappear { password = "" }
    }

    private func save() {
        failure = nil
        Task {
            let result = await mailAccountsStore.changePassword(password, for: account)
            if let result {
                failure = result
            } else {
                password = ""
                dismiss()
            }
        }
    }
}
