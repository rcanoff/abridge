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
        let issues = MailAccountValidation(mailAccountsStore.accounts).issues
        let enabled = permissionsStore.appSettings.enabledMailCapabilityIDs
        SettingsForm {
            Section {
                permissionsLine
            } footer: {
                Text("Mail is encrypted on this Mac. Passwords stay in your Keychain.")
            }

            if mailAccountsStore.accounts.isEmpty {
                Section {
                    ContentUnavailableView(
                        "No accounts yet", systemImage: "envelope",
                        description: Text("Add an iCloud, Gmail or IMAP account. New accounts start read-only.")
                    )
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }

            ForEach(mailAccountsStore.accounts.enumerated(), id: \.offset) { _, account in
                let issue = issues[account.id]
                let access = MailAccountAccess(account: account, enabled: enabled)
                Section {
                    accountRow(for: account, issue: issue, access: access)
                } header: {
                    HStack {
                        Text(account.displayName.isEmpty ? account.address : account.displayName)
                        Spacer()
                        Text(issue != nil || mailAccountsStore.unavailableAccountIDs.contains(account.id)
                            ? "Needs attention" : access.title)
                            .foregroundStyle(.secondary)
                    }
                }
            }
        }
        .navigationTitle("Mail")
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button("Add account", systemImage: "plus") {
                    isAddingAccount = true
                }
                .buttonStyle(.borderedProminent)
            }
        }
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
        } message: { account in
            if mailAccountsStore.accounts.count(where: { $0.id == account.id }) > 1 {
                Text("These accounts share a local cache and password. ABridge removes both. "
                    + "Verify the remaining accounts again before use. They will start read-only.")
            } else {
                Text("ABridge erases this account's local cache and saved password. Mail on the server is untouched.")
            }
        }
        .safeAreaInset(edge: .bottom) {
            if let lastError = mailAccountsStore.lastError {
                Text(lastError)
                    .font(.caption)
                    .foregroundStyle(.red)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding()
            }
        }
    }

    private var permissionsLine: some View {
        HStack {
            Label {
                VStack(alignment: .leading) {
                    Text("Mail permissions")
                    Text(mailToolsSummary)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            } icon: {
                Image(systemName: "checkmark.shield")
            }
            Spacer()
            Button("Open Permissions") {
                settingsStore.selectedTab = .permissions
            }
        }
    }

    private var mailToolsSummary: String {
        if permissionsStore.enableState(for: .mail) == .off {
            "Off · Mail tools are unavailable"
        } else {
            "Account limits also apply"
        }
    }

    private func accountRow(
        for account: MailAccount, issue: MailAccountInputError?, access: MailAccountAccess
    ) -> MailAccountRow {
        MailAccountRow(
            account: account,
            issue: issue,
            access: access,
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
