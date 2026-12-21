import SwiftUI

struct MailAccountRow: View {
    let context: BotContext
    let store: MailAccountsStore
    let account: MailAccount
    let issue: MailAccountInputError?
    @Environment(\.colorScheme) private var scheme
    @State private var showingStatus = false

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    private var warning: String? {
        if let issue { return issue.message }
        if store.needsPassword(account) { return MailAccountStatusPresentation.passwordMissingTitle }
        if let status = store.status(for: account), MailAccountStatusPresentation.isProblem(status.state) {
            return MailAccountStatusPresentation.stateTitle(status.state)
        }
        return nil
    }

    var body: some View {
        let sharing = BotMailSummary.sharing(account: account, bots: context.profiles)
        let warning = warning
        HStack(spacing: 12) {
            Button { showingStatus.toggle() } label: {
                Image(systemName: warning == nil ? "envelope" : "exclamationmark.triangle")
                    .font(.system(size: 14)).foregroundStyle(warning == nil ? style.link : style.orange)
                    .frame(width: 30, height: 30)
                    .background(warning == nil ? style.blueNote : style.orange.opacity(0.12), in: .circle)
            }
            .buttonStyle(.plain).help("Show sync status")
            .accessibilityLabel("Sync status for \(account.address)")
            .popover(isPresented: $showingStatus) { syncDetails }
            VStack(alignment: .leading, spacing: 3) {
                HStack(alignment: .firstTextBaseline, spacing: 7) {
                    Text(account.displayName.isEmpty ? account.address : account.displayName).fontWeight(.semibold)
                    Text(MailAccountPreset.matching(account).title)
                        .font(.system(size: 11.5)).foregroundStyle(style.secondary).fixedSize()
                }
                if !account.displayName.isEmpty {
                    Text(account.address).font(.system(size: 12)).foregroundStyle(style.secondary)
                }
                if let warning {
                    Text(warning).font(.system(size: 12)).foregroundStyle(style.orange).textSelection(.enabled)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Text(sharing).font(.system(size: 12)).foregroundStyle(style.secondary)
                .multilineTextAlignment(.trailing).lineLimit(3).help(sharing)
            Button("Edit…") { context.workspace.dialog = .mailAccount(account) }
                .buttonStyle(BotButtonStyle()).fixedSize().accessibilityLabel("Edit \(account.address)")
            Button { context.workspace.dialog = .removeMailAccount(account) } label: {
                Image(systemName: "trash").font(.system(size: 13)).foregroundStyle(style.chevron)
                    .frame(width: 30, height: 30).contentShape(.rect)
            }
            .buttonStyle(.plain).help("Remove account").accessibilityLabel("Remove \(account.address)")
        }
        .padding(.horizontal, 14).padding(.vertical, 10).frame(minHeight: 70)
        .disabled(store.busyAccountIDs.contains(account.id))
    }

    private var syncDetails: some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(account.address).font(.headline)
            if !account.aliases.isEmpty { Text(account.aliases.joined(separator: ", ")).foregroundStyle(.secondary) }
            if let warning { Text(warning).foregroundStyle(style.orange) }
            if let status = store.status(for: account) {
                if warning == nil { Text(MailAccountStatusPresentation.stateTitle(status.state)) }
                Text(MailAccountStatusPresentation.countsLine(status))
                if let lastSync = MailAccountStatusPresentation.lastSyncDate(status) {
                    Text("Last synced \(lastSync, format: .relative(presentation: .named))")
                }
                if let error = status.lastError, !error.isEmpty { Text(error).foregroundStyle(style.red) }
            } else if warning == nil {
                Text(MailAccountStatusPresentation.missingStatusTitle(
                    serverRunning: context.settings.serverStore.runState == .running
                ))
            }
        }
        .textSelection(.enabled).frame(idealWidth: 270, maxWidth: 340, alignment: .leading).padding()
    }
}

struct MailRemovalConfirmation: View {
    let context: BotContext
    let store: MailAccountsStore
    let account: MailAccount

    private var message: String {
        let affected = context.profiles.compactMap { $0.mailTools[account.id] == nil ? nil : $0.name }
        let access = affected.isEmpty ? "" : "This clears saved access for \(affected.joined(separator: ", ")). "
        let duplicate = store.accounts.count(where: { $0.id == account.id }) > 1
        let cleanup = duplicate
            ? "ABridge removes the shared cache and password. Verify the remaining accounts again."
            : "ABridge deletes the local cache and password. Adding it again won’t restore permissions."
        return access + cleanup + " Mail at your provider is untouched."
    }

    var body: some View {
        SettingsConfirmation(context: context, title: "Remove \(account.address)?", message: message,
                             button: "Remove account")
        {
            await store.removeAccount(account)
        }
    }
}
