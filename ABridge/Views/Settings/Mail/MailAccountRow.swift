import SwiftUI

struct MailAccountRow: View {
    let account: MailAccount
    let issue: MailAccountInputError?
    let access: MailAccountAccess
    let status: MailAccountStatus?
    let serverRunning: Bool
    let isBusy: Bool
    /// The server started without this account because its password couldn't be read.
    let needsPassword: Bool
    let onAllowWriteChange: (Bool) -> Void
    let onAllowSendChange: (Bool) -> Void
    let onEdit: () -> Void
    let onChangePassword: () -> Void
    let onRemove: () -> Void

    @State private var confirmingSend = false
    @State private var confirmingChanges = false

    var body: some View {
        Group {
            HStack {
                VStack(alignment: .leading, spacing: 4) {
                    Label(account.address, systemImage: "envelope")
                        .font(.headline)
                    if !account.aliases.isEmpty, issue == nil {
                        Text(account.aliases.joined(separator: ", "))
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    statusDetails
                }

                Spacer(minLength: 8)

                Button("Edit…", action: onEdit)
                Menu("More account options", systemImage: "ellipsis.circle") {
                    Button("Change password…", action: onChangePassword)
                    Button("Remove account…", role: .destructive, action: onRemove)
                }
                .labelStyle(.iconOnly)
                .menuStyle(.borderlessButton)
                .fixedSize()
            }

            Toggle(isOn: allowWriteBinding) {
                Text("Allow drafts and changes")
                Text(account.allowWrite && !access.canChange
                    ? "Also enable actions in Mail permissions."
                    : "Create drafts, edit, move and delete messages.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            .accessibilityLabel("Allow drafts and changes for \(account.address)")
            .alert("Allow drafts and changes?", isPresented: $confirmingChanges) {
                Button("Cancel", role: .cancel) {}
                Button("Allow") { onAllowWriteChange(true) }
            } message: {
                Text("Agents can create drafts and change or delete mail for \(account.address) "
                    + "only when the matching tools are also enabled in Permissions.")
            }

            Toggle(isOn: allowSendBinding) {
                Text("Allow sending")
                Text(account.allowSend && !access.canSend
                    ? "Sending remains off in Mail permissions."
                    : "Separate from drafts and changes.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            .accessibilityLabel("Allow sending for \(account.address)")
            .alert("Allow sending?", isPresented: $confirmingSend) {
                Button("Cancel", role: .cancel) {}
                Button("Allow") { onAllowSendChange(true) }
            } message: {
                Text("Agents can send mail from \(account.address) and its aliases only when Send is also "
                    + "enabled in Permissions. Sent mail can’t be recalled.")
            }
        }
        .id(account.id)
        .toggleStyle(.switch)
        .disabled(isBusy)
    }

    private var statusDetails: some View {
        VStack(alignment: .leading, spacing: 2) {
            if let issue {
                MailAccountFailureView(failure: MailAccountFailure(issue))
            } else if needsPassword {
                Label(MailAccountStatusPresentation.passwordMissingTitle, systemImage: "exclamationmark.triangle.fill")
                    .foregroundStyle(.red)
                    .textSelection(.enabled)
            } else if let status {
                Text(MailAccountStatusPresentation.stateTitle(status.state))
                    .foregroundStyle(MailAccountStatusPresentation.isProblem(status.state) ? .orange : .secondary)
                Text(MailAccountStatusPresentation.countsLine(status))
                    .foregroundStyle(.secondary)
                if let lastSync = MailAccountStatusPresentation.lastSyncDate(status) {
                    Text("Last synced \(lastSync, format: .relative(presentation: .named))")
                        .foregroundStyle(.secondary)
                }
                if let lastError = status.lastError, !lastError.isEmpty {
                    Text(lastError)
                        .foregroundStyle(.red)
                        .textSelection(.enabled)
                }
            } else {
                Text(MailAccountStatusPresentation.missingStatusTitle(serverRunning: serverRunning))
                    .foregroundStyle(.secondary)
            }
        }
        .font(.caption)
    }

    private var allowWriteBinding: Binding<Bool> {
        Binding(get: { account.allowWrite }, set: { allowed in
            if allowed { confirmingChanges = true } else { onAllowWriteChange(false) }
        })
    }

    private var allowSendBinding: Binding<Bool> {
        Binding(get: { account.allowSend }, set: { allowed in
            if allowed { confirmingSend = true } else { onAllowSendChange(false) }
        })
    }
}
