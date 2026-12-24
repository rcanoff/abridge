import SwiftUI

struct MailSettingsView: View {
    let context: BotContext
    let store: MailAccountsStore
    @Environment(\.colorScheme) private var scheme

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    /// Nil while the server is stopped or failed: there is nothing to observe.
    private var monitorKey: MailMonitorKey? {
        let server = context.settings.serverStore
        return switch server.runState {
        case .starting: MailMonitorKey(generation: server.generation, starting: true)
        case .running: MailMonitorKey(generation: server.generation, starting: false)
        case .stopped, .error: nil
        }
    }

    var body: some View {
        let monitorKey = monitorKey
        let deadline = monitorKey.flatMap { store.nextDelay(generation: $0.generation) }
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 14) {
                ProviderLogo(kind: .mail, size: 46)
                VStack(alignment: .leading, spacing: 4) {
                    Text(SettingsTab.mail.title).font(.system(size: 23, weight: .bold)).tracking(-0.75)
                        .accessibilityAddTraits(.isHeader)
                    Text("Add an account once, then choose its permissions separately for each agent.")
                        .font(.system(size: 12.5)).foregroundStyle(style.secondary)
                }
            }
            .frame(minHeight: 49)
            .padding(.top, 25).padding(.bottom, 19).padding(.horizontal, 28)
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    HStack(spacing: 10) {
                        Image(systemName: "lock").font(.system(size: 13)).frame(width: 17).accessibilityHidden(true)
                        Text("New accounts are private. Adding an address doesn’t give any agent access.")
                            .font(.system(size: 12.7))
                    }
                    .padding(.horizontal, 14).padding(.vertical, 12)
                    .frame(maxWidth: .infinity, minHeight: 42, alignment: .leading)
                    .background(style.blueNote, in: .rect(cornerRadius: 12))
                    accounts
                    if let error = store.lastError {
                        Text(error).font(.callout).foregroundStyle(style.red).textSelection(.enabled).padding(9)
                    }
                    accessByBot
                }
                .padding(.horizontal, 28).padding(.bottom, 25)
            }
            .scrollBounceBehavior(.basedOnSize)
        }
        .task(id: monitorKey) {
            guard let monitorKey else { return }
            await store.monitorStatuses(generation: monitorKey.generation, starting: monitorKey.starting)
        }
        // Separate from the monitor, so a read that never returns cannot hold back the warning.
        .task(id: deadline) {
            guard let monitorKey, let deadline else { return }
            try? await Task.sleep(until: deadline, clock: .suspending)
            guard !Task.isCancelled else { return }
            store.updateDelays(generation: monitorKey.generation)
        }
    }

    private var accounts: some View {
        let issues = MailAccountValidation(store.accounts).issues
        return VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 4) {
                Text("Accounts").font(.system(size: 14, weight: .semibold)).accessibilityAddTraits(.isHeader)
                Text("· \(store.accounts.count)").font(.system(size: 12.6)).foregroundStyle(style.secondary)
                Spacer()
                Button { context.workspace.dialog = .mailAccount(nil) } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "plus").font(.system(size: 12)).frame(width: 15)
                        Text("Add account…")
                    }
                }
                .buttonStyle(BotButtonStyle(primary: true, compact: true))
            }
            .padding(.horizontal, 9).padding(.top, 18).padding(.bottom, 8)
            VStack(spacing: 0) {
                if store.accounts.isEmpty {
                    empty("No accounts yet. Add an email address to get started.")
                }
                // An invalid settings file can contain duplicate account IDs. Keep both rows repairable.
                ForEach(store.accounts.enumerated(), id: \.offset) { index, account in
                    MailAccountRow(context: context, store: store, account: account, issue: issues[account.id])
                        .overlay(alignment: .top) { if index > 0 { separator } }
                }
            }
            .background(style.card, in: .rect(cornerRadius: 14))
            hint("Mail is encrypted on this Mac. Passwords stay in your Keychain.")
        }
    }

    private var accessByBot: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("Access by agent").font(.system(size: 14, weight: .semibold)).accessibilityAddTraits(.isHeader)
                .frame(minHeight: 26).padding(.horizontal, 9).padding(.top, 18).padding(.bottom, 8)
            VStack(spacing: 0) {
                if let error = context.settings.bots.loadError {
                    empty(error)
                } else if context.profiles.isEmpty {
                    empty("Add an agent to choose which accounts it can use.")
                }
                ForEach(context.profiles) { bot in
                    MailBotRow(context: context, bot: bot)
                        .overlay(alignment: .top) { if bot.id != context.profiles.first?.id { separator } }
                }
            }
            .background(style.card).clipShape(.rect(cornerRadius: 14))
            if !context.profiles.isEmpty {
                hint("Select an agent to open Permissions → Mail. Only that agent’s access will change.")
            }
        }
    }

    private var separator: some View {
        Rectangle().fill(style.separator).frame(height: 1).padding(.horizontal, 14)
    }

    private func hint(_ text: String) -> some View {
        Text(text).font(.system(size: 12.3)).foregroundStyle(style.secondary)
            .frame(minHeight: 18).padding(.horizontal, 9).padding(.top, 9)
    }

    private func empty(_ text: String) -> some View {
        Text(text).foregroundStyle(style.secondary).padding(20).frame(maxWidth: .infinity)
    }
}

private struct MailMonitorKey: Equatable {
    let generation: Int
    let starting: Bool
}

private struct MailBotRow: View {
    let context: BotContext
    let bot: BotProfile
    @Environment(\.colorScheme) private var scheme
    @State private var hovered = false

    var body: some View {
        let style = BotStyle(scheme: scheme)
        let summary = BotMailSummary.access(for: bot, accounts: context.accounts)
        Button {
            context.choose(bot, tab: .permissions)
            context.workspace.dialog = .editor(.mail)
        } label: {
            HStack(spacing: 12) {
                BotAvatar(bot: bot, size: 30)
                VStack(alignment: .leading, spacing: 3) {
                    Text(bot.name).fontWeight(.semibold)
                    Text(summary).font(.system(size: 12)).foregroundStyle(style.secondary)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                Image(systemName: "chevron.right").font(.system(size: 10, weight: .medium))
                    .foregroundStyle(style.chevron).frame(width: 14)
            }
            .padding(.horizontal, 14).padding(.vertical, 10).frame(minHeight: 60)
            .background(hovered ? style.hover : .clear).contentShape(.rect)
        }
        .buttonStyle(.plain).onHover { hovered = $0 }
        .accessibilityLabel("Review Mail for \(bot.name)").accessibilityValue(summary)
    }
}
