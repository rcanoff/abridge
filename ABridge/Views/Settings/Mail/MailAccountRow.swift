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

    private var presentation: MailAccountStatusPresentation {
        let server = context.settings.serverStore
        return MailAccountStatusPresentation(
            sample: store.sample(for: account, generation: server.generation),
            server: server.runState,
            paused: context.settings.isPaused,
            issue: issue,
            needsPassword: server.unavailableMailIDs.contains(account.id)
        )
    }

    var body: some View {
        let sharing = BotMailSummary.sharing(account: account, bots: context.profiles)
        let presentation = presentation
        let warns = presentation.isProblem
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 12) {
                Button { showingStatus.toggle() } label: {
                    Image(systemName: warns ? "exclamationmark.triangle" : "envelope")
                        .font(.system(size: 14)).foregroundStyle(warns ? style.orange : style.link)
                        .frame(width: 30, height: 30)
                        .background(warns ? style.orange.opacity(0.12) : style.blueNote, in: .circle)
                }
                .buttonStyle(.plain).help("Show sync status")
                .accessibilityLabel("Sync status for \(account.address)")
                .popover(isPresented: $showingStatus) { syncDetails(presentation) }
                VStack(alignment: .leading, spacing: 3) {
                    HStack(alignment: .firstTextBaseline, spacing: 7) {
                        Text(account.displayName.isEmpty ? account.address : account.displayName).fontWeight(.semibold)
                        Text(MailAccountPreset.matching(account).title)
                            .font(.system(size: 11.5)).foregroundStyle(style.secondary).fixedSize()
                    }
                    if !account.displayName.isEmpty {
                        Text(account.address).font(.system(size: 12)).foregroundStyle(style.secondary)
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
            // Aligned with the account name: the 30-point icon plus 12-point spacing.
            MailSyncProgress(presentation: presentation).padding(.leading, 42)
        }
        .padding(.horizontal, 14).padding(.vertical, 10).frame(minHeight: 70)
        .disabled(store.busyAccountIDs.contains(account.id))
    }

    private func syncDetails(_ presentation: MailAccountStatusPresentation) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(account.address).font(.headline)
            if !account.aliases.isEmpty { Text(account.aliases.joined(separator: ", ")).foregroundStyle(.secondary) }
            MailSyncProgress(presentation: presentation)
        }
        .textSelection(.enabled).frame(idealWidth: 270, maxWidth: 340, alignment: .leading).padding()
    }
}

private struct MailSyncProgress: View {
    let presentation: MailAccountStatusPresentation
    @Environment(\.colorScheme) private var scheme

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            if let lastSync = presentation.lastSync {
                // An idle account publishes nothing new, so the relative time needs its own clock.
                TimelineView(.everyMinute) { _ in
                    statusLine("Last sync \(lastSync.formatted(.relative(presentation: .named)))")
                }
            } else {
                statusLine(presentation.timing)
            }
            if let counts = presentation.counts {
                Text(counts).monospacedDigit()
            }
            if let guidance = presentation.guidance {
                Text(guidance).foregroundStyle(presentation.isProblem ? style.orange : style.secondary)
                    .textSelection(.enabled)
            }
        }
        .font(.callout).foregroundStyle(style.secondary)
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }

    private func statusLine(_ timing: String?) -> Text {
        let title = Text(presentation.title).fontWeight(.medium)
            .foregroundStyle(presentation.isProblem ? style.orange : style.text)
        guard let timing else { return title }
        return Text("\(title) · \(timing)")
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
