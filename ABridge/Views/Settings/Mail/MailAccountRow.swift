import SwiftUI

struct MailAccountRow: View {
    let account: MailAccount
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

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: 4) {
                    Label(account.address, systemImage: "envelope")
                        .font(.headline)
                    if !account.displayName.isEmpty {
                        Text(account.displayName)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    statusDetails
                }

                Spacer(minLength: 8)

                HStack(spacing: 8) {
                    Button("Edit…", action: onEdit)
                    Button("Change Password…", action: onChangePassword)
                    Button("Remove…", role: .destructive, action: onRemove)
                }
                .disabled(isBusy)
            }

            Toggle("Allow drafts and changes", isOn: allowWriteBinding)
                .help("Lets MCP clients save drafts, mark, move, and delete mail in this account.")
            Toggle("Allow sending", isOn: allowSendBinding)
                .help("Lets MCP clients send mail from this account.")
        }
        .disabled(isBusy)
        .accessibilityElement(children: .contain)
    }

    private var statusDetails: some View {
        VStack(alignment: .leading, spacing: 2) {
            if needsPassword {
                Label(MailAccountStatusPresentation.passwordMissingTitle, systemImage: "exclamationmark.triangle.fill")
                    .foregroundStyle(.red)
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
        Binding(get: { account.allowWrite }, set: { onAllowWriteChange($0) })
    }

    private var allowSendBinding: Binding<Bool> {
        Binding(get: { account.allowSend }, set: { onAllowSendChange($0) })
    }
}
