import SwiftUI

struct MailEditAccountSheet: View {
    let account: MailAccount
    let mailAccountsStore: MailAccountsStore

    @Environment(\.dismiss) private var dismiss
    @State private var label: String
    @State private var senderName: String
    @State private var isSaving = false

    init(account: MailAccount, mailAccountsStore: MailAccountsStore) {
        self.account = account
        self.mailAccountsStore = mailAccountsStore
        _label = State(initialValue: account.displayName)
        _senderName = State(initialValue: account.senderName)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Form {
                Section {
                    LabeledContent("Account", value: account.address)
                    MailAccountNameFields(label: $label, senderName: $senderName)
                }
            }
            .formStyle(.grouped)
            .disabled(isSaving)

            MailSheetActions(
                isVerifying: false,
                confirmTitle: "Save",
                onCancel: { dismiss() },
                onConfirm: save
            )
            .disabled(isSaving)
        }
        .frame(width: 440)
    }

    private func save() {
        isSaving = true
        Task {
            await mailAccountsStore.setNames(label: label, senderName: senderName, for: account)
            dismiss()
        }
    }
}
