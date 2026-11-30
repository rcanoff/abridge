import SwiftUI

struct MailSettingsView: View {
    let mailAccountsStore: MailAccountsStore
    @Bindable var settingsStore: SettingsStore
    @Bindable var permissionsStore: PermissionsStore
    @Bindable var serverStore: ServerStore

    @State private var isAddingAccount = false
    @State private var editedAccount: MailAccount?
    @State private var passwordChangeAccount: MailAccount?
    @State private var removalCandidate: MailAccount?
    @State private var isConfirmingRemoval = false

    var body: some View {
        Form {
            Section {
                Text(
                    "ABridge keeps an encrypted copy of your mail on this Mac so MCP clients can read and "
                        + "search it. Passwords stay in your Keychain."
                )
                .font(.callout)
                .foregroundStyle(.secondary)

                permissionsLine
            }

            if mailAccountsStore.accounts.isEmpty {
                Section {
                    Text("No accounts yet.")
                        .foregroundStyle(.secondary)
                }
            }

            ForEach(mailAccountsStore.accounts) { account in
                Section {
                    accountRow(for: account)
                }
            }

            Section {
                Button("Add Account…", systemImage: "plus") {
                    isAddingAccount = true
                }
            }
        }
        .formStyle(.grouped)
        .navigationTitle("Mail")
        .task {
            await mailAccountsStore.monitorStatuses()
        }
        .sheet(isPresented: $isAddingAccount) {
            MailAddAccountSheet(mailAccountsStore: mailAccountsStore)
        }
        .sheet(item: $passwordChangeAccount) { account in
            MailChangePasswordSheet(account: account, mailAccountsStore: mailAccountsStore)
        }
        .sheet(item: $editedAccount) { account in
            MailEditAccountSheet(account: account, mailAccountsStore: mailAccountsStore)
        }
        .confirmationDialog(
            "Remove \(removalCandidate?.address ?? "this account")?",
            isPresented: $isConfirmingRemoval,
            titleVisibility: .visible,
            presenting: removalCandidate
        ) { account in
            Button("Remove Account", role: .destructive) {
                Task { await mailAccountsStore.removeAccount(account) }
            }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("ABridge erases this account's local cache and saved password. Mail on the server is untouched.")
        }
        .safeAreaInset(edge: .bottom) {
            if let lastError = mailAccountsStore.lastError {
                Text(lastError)
                    .font(.caption)
                    .foregroundStyle(.red)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding()
            }
        }
    }

    private var permissionsLine: some View {
        HStack {
            Text(mailToolsSummary)
                .font(.callout)
            Spacer()
            Button("Open Permissions") {
                settingsStore.selectedTab = .permissions
            }
        }
    }

    private var mailToolsSummary: String {
        if permissionsStore.enableState(for: .mail) == .off {
            "Mail tools are off. Turn them on in Permissions."
        } else {
            "Mail tools are on in Permissions."
        }
    }

    private func accountRow(for account: MailAccount) -> MailAccountRow {
        MailAccountRow(
            account: account,
            status: mailAccountsStore.status(for: account),
            serverRunning: serverStore.runState == .running,
            isBusy: mailAccountsStore.busyAccountIDs.contains(account.identifier),
            needsPassword: mailAccountsStore.needsPassword(account),
            onAllowWriteChange: { allowed in
                Task { await mailAccountsStore.setAllowWrite(allowed, for: account) }
            },
            onAllowSendChange: { allowed in
                Task { await mailAccountsStore.setAllowSend(allowed, for: account) }
            },
            onEdit: { editedAccount = account },
            onChangePassword: { passwordChangeAccount = account },
            onRemove: {
                removalCandidate = account
                isConfirmingRemoval = true
            }
        )
    }
}
