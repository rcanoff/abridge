import SwiftUI

struct BotMailEditor: View {
    let context: BotContext
    let bot: BotProfile
    @State private var choices: [String: BotMailChoice]
    @Environment(\.colorScheme) private var scheme

    init(context: BotContext, bot: BotProfile) {
        self.context = context
        self.bot = bot
        let asking = bot.grant(for: .mail).mailAccountAsk ?? [:]
        _choices = State(initialValue: bot.mailTools.reduce(into: [:]) { result, entry in
            result[entry.key] = BotMailChoice(tools: entry.value, asking: asking[entry.key] ?? [])
        })
    }

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    var body: some View {
        let accounts = BotAccessHint.accounts(in: context)
        if accounts.isEmpty {
            emptyState
        } else {
            editor(accounts)
        }
    }

    private var emptyState: some View {
        let empty = context.accounts.isEmpty
        return BotAccessSheet(
            context: context, title: "Mail", subtitle: "Permissions for \(bot.name)", width: 434,
            action: "Open Mail Accounts", enabled: true
        ) {
            context.openMail()
        } badge: {
            ProviderLogo(kind: .mail, size: 40)
        } content: {
            VStack(spacing: 5) {
                Text(empty ? "No mail accounts yet" : "No mail accounts available").fontWeight(.semibold)
                Text(empty
                    ? "First add an address in Mail Accounts. Then come back here to choose what this agent can do."
                    : "Check your accounts in Mail Accounts, then come back here to choose what this agent can do.")
                    .foregroundStyle(style.secondary)
                    .font(.system(size: 12.5))
                    .lineSpacing(3)
                    .padding(.bottom, 12)
            }
            .multilineTextAlignment(.center)
            .frame(maxWidth: .infinity)
            .padding(.vertical, 28)
            .padding(.horizontal, 16)
        }
    }

    private func editor(_ accounts: [MailAccount]) -> some View {
        let selection = accounts.reduce(into: [String: Set<String>]()) { result, account in
            if let tools = choices[account.id]?.tools, !tools.isEmpty { result[account.id] = tools }
        }
        let needsTool = accounts.contains { choices[$0.id]?.needsTool == true }
        let off = selection.isEmpty && !bot.mailTools.isEmpty
        let count = selection.isEmpty
            ? "No accounts selected." : "\(selection.count) of \(accounts.count) accounts selected"
        return BotAccessSheet(
            context: context, title: "Mail", subtitle: "Permissions for \(bot.name)",
            footnote: needsTool ? "Choose a tool or select No access." : count,
            action: off ? "Turn off" : "Save", enabled: !needsTool && (!selection.isEmpty || off)
        ) {
            var updated = bot
            updated.permissions[ProviderPermissionKind.mail.rawValue] = off
                ? nil : .mail(selection, asking: choices.mapValues(\.asking))
            try await context.save(updated, event: "Mail permissions updated")
            context.dismiss()
        } badge: {
            ProviderLogo(kind: .mail, size: 40)
        } content: {
            VStack(alignment: .leading, spacing: 0) {
                Text("Choose tools per address. If any account requires Ask, approve the whole request on this Mac.")
                    .font(.system(size: 12.5)).foregroundStyle(style.secondary)
                    .frame(minHeight: 20).padding(.top, 3)
                HStack {
                    Text("Accounts").fontWeight(.semibold).accessibilityAddTraits(.isHeader)
                    Spacer()
                    Button("Manage accounts…", action: context.openMail)
                        .buttonStyle(.plain).foregroundStyle(style.link).fontWeight(.medium)
                        .padding(.horizontal, 6)
                }
                .frame(minHeight: 26)
                .padding(.horizontal, 4).padding(.top, 15).padding(.bottom, 7)
                VStack(spacing: 8) {
                    ForEach(accounts) { account in
                        BotMailCard(account: account, choice: Binding(
                            get: { choices[account.id] ?? BotMailChoice() }, set: { choices[account.id] = $0 }
                        ))
                    }
                }
                hint(accounts: accounts)
            }
        }
    }

    private func hint(accounts: [MailAccount]) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text("New accounts start with no access.")
            if !Set(bot.mailTools.keys).isSubset(of: accounts.map(\.id)) {
                Text("Unavailable accounts will be removed from this agent’s permissions on save.")
                    .foregroundStyle(style.orange)
            }
        }
        .font(.system(size: 12.3)).foregroundStyle(style.secondary)
        .frame(minHeight: 19)
        .padding(.horizontal, 9).padding(.top, 9)
    }
}
