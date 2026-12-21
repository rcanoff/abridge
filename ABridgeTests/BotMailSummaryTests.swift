@testable import ABridge
import Testing

@MainActor
struct BotMailSummaryTests {
    @Test
    func accessDescribesOnlyTheSelectedToolsOnEachAddress() throws {
        var bot = try BotStore.newProfile(name: "Helper", client: "omp")
        var work = MailTestSupport.account()
        work.displayName = "Work"
        var home = MailTestSupport.account(identifier: "personal", address: "alex@example.com")
        home.displayName = ""
        let accounts = [work, home]
        let key = ProviderPermissionKind.mail.rawValue
        bot.permissions[key] = .mail([
            work.id: Set(ProviderPermissionKind.mail.botTools.filter(\.isReadOnly).map(\.id)),
            home.id: ["mail_search_messages"],
        ])
        let summary = BotMailSummary.access(for: bot, accounts: accounts)
        #expect(summary == "Work: Read-only · alex@example.com: Search messages")
        #expect(BotMailSummary.sharing(account: home, bots: [bot]) == "Shared with Helper")
        bot.permissions[key]?.enabled = false
        #expect(BotMailSummary.access(for: bot, accounts: accounts) == "Mail off · Choices saved")
        #expect(BotMailSummary.sharing(account: home, bots: [bot]) == "Not shared")
        bot.permissions[key]?.enabled = true
        bot.token = nil
        #expect(BotMailSummary.access(for: bot, accounts: accounts) == "Access revoked")
        #expect(BotMailSummary.sharing(account: work, bots: [bot]) == "Not shared")
    }
}
