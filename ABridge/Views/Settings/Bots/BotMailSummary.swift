@MainActor
enum BotMailSummary {
    static func sharing(account: MailAccount, bots: [BotProfile]) -> String {
        let names = bots.compactMap { bot -> String? in
            guard bot.token != nil, bot.grant(for: .mail).enabled,
                  bot.mailTools[account.id]?.isEmpty == false else { return nil }
            return bot.name
        }
        return names.isEmpty ? "Not shared" : "Shared with \(names.joined(separator: ", "))"
    }

    static func access(for bot: BotProfile, accounts: [MailAccount]) -> String {
        guard bot.token != nil else { return "Access revoked" }
        guard !bot.mailTools.isEmpty else { return "No mail access" }
        guard bot.grant(for: .mail).enabled else { return "Mail off · Choices saved" }
        return text(for: bot, accounts: accounts)
    }

    static func text(for bot: BotProfile, accounts: [MailAccount]) -> String {
        guard bot.grant(for: .mail).enabled else { return "Off" }
        let selections = bot.mailTools
        let asking = bot.grant(for: .mail).mailAccountAsk ?? [:]
        let catalog = ProviderPermissionKind.mail.botTools
        let descriptions = accounts.compactMap { account -> String? in
            guard let names = selections[account.id], !names.isEmpty else { return nil }
            let choice = BotMailChoice(tools: names, asking: asking[account.id] ?? [])
            let rights: String
            switch choice.level {
            case .off: return nil
            case .read, .full: rights = choice.level.rawValue
            case .custom:
                if choice.tools.count == 1, let tool = catalog.first(where: { choice.tools.contains($0.id) }) {
                    rights = tool.title + (choice.asking.isEmpty ? "" : " (Ask)")
                } else {
                    let asks = choice.asking.isEmpty ? "" : " · \(choice.asking.count) ask"
                    rights = "\(choice.tools.count) tools\(asks)"
                }
            }
            let label = account.displayName.isEmpty ? account.address : account.displayName
            return "\(label): \(rights)"
        }
        return descriptions.isEmpty ? "Off" : descriptions.joined(separator: " · ")
    }
}
