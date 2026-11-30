import SwiftUI

struct MailEditAccountSheet: View {
    let account: MailAccount
    let mailAccountsStore: MailAccountsStore

    @Environment(\.dismiss) private var dismiss
    @State private var label: String
    @State private var senderName: String
    @State private var aliases: [String]
    @State private var newAlias = ""
    @State private var isSaving = false

    init(account: MailAccount, mailAccountsStore: MailAccountsStore) {
        self.account = account
        self.mailAccountsStore = mailAccountsStore
        _label = State(initialValue: account.displayName)
        _senderName = State(initialValue: account.senderName)
        _aliases = State(initialValue: account.aliases)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Form {
                Section {
                    LabeledContent("Account", value: account.address)
                    MailAccountNameFields(label: $label, senderName: $senderName)
                }

                MailAccountAliasesSection(aliases: $aliases, newAlias: $newAlias, address: account.address)
            }
            .formStyle(.grouped)
            // A grouped Form in a sheet takes only its minimum height; leave room for the aliases.
            .frame(minHeight: 320 + MailAccountAliasesSection.listHeight(for: aliases.count))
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
            await mailAccountsStore.setIdentity(
                label: label,
                senderName: senderName,
                aliases: aliases + [newAlias],
                for: account
            )
            dismiss()
        }
    }
}
