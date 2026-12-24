@testable import ABridge
import Testing

@MainActor
struct BotMailAskChoiceTests {
    @Test
    func initKeepsAskOnlyForSelectedActions() {
        let choice = BotMailChoice(
            tools: ["mail_search_messages", "mail_send_message"],
            asking: ["mail_search_messages", "mail_send_message", "mail_delete_messages"]
        )
        #expect(choice.asking == ["mail_send_message"])
        #expect(choice.tools == ["mail_search_messages", "mail_send_message"])
    }

    @Test
    func shortcutsRetainAskAndNeverReportItAsFullAccess() {
        var choice = BotMailChoice(tools: ["mail_send_message"], asking: ["mail_send_message"])
        choice.level = .full
        #expect(choice.tools.contains("mail_delete_messages"))
        #expect(choice.asking == ["mail_send_message"])
        #expect(choice.level == .custom)
        choice.level = .read
        #expect(choice.tools == Set(BotMailChoice.reads.map(\.id)))
        #expect(choice.level == .read)
        choice.level = .full
        #expect(choice.asking == ["mail_send_message"])
        #expect(choice.level == .custom)
        choice.asking.removeAll()
        #expect(choice.level == .full)
    }

    @Test
    func savedAskStaysOnItsOwnAccountAndDropsUnselectedActions() {
        var work = BotMailChoice(tools: ["mail_send_message"], asking: ["mail_send_message"])
        let home = BotMailChoice(tools: ["mail_send_message"])
        var choices = ["work": work, "home": home]
        var grant = BotGrant.mail(choices.mapValues(\.tools), asking: choices.mapValues(\.asking))
        #expect(grant.mailAccountAsk?["work"] == ["mail_send_message"])
        #expect((grant.mailAccountAsk?["home"] ?? []).isEmpty)

        work.level = .read
        choices["work"] = work
        grant = .mail(choices.mapValues(\.tools), asking: choices.mapValues(\.asking))
        #expect(grant.mailAccountTools?["work"] == Set(BotMailChoice.reads.map(\.id)))
        #expect((grant.mailAccountAsk?["work"] ?? []).isEmpty)
        #expect((grant.mailAccountAsk?["home"] ?? []).isEmpty)
    }

    @Test
    func summaryMarksAskOnlyOnTheAccountThatRequiresIt() throws {
        var bot = try BotStore.newProfile(name: "Helper", client: "omp")
        var work = MailTestSupport.account()
        work.displayName = "Work"
        var home = MailTestSupport.account(identifier: "personal", address: "alex@example.com")
        home.displayName = "Home"
        let accounts = [work, home]
        let key = ProviderPermissionKind.mail.rawValue
        let send: Set = ["mail_send_message"]
        bot.permissions[key] = .mail([work.id: send, home.id: send], asking: [work.id: send])
        #expect(BotMailSummary.text(for: bot, accounts: accounts) == "Work: Send messages (Ask) · Home: Send messages")

        let several: Set = ["mail_search_messages", "mail_send_message", "mail_delete_messages"]
        bot.permissions[key] = .mail([work.id: several, home.id: several], asking: [home.id: send])
        #expect(BotMailSummary.text(for: bot, accounts: accounts) == "Work: 3 tools · Home: 3 tools · 1 ask")

        let full = Set(ProviderPermissionKind.mail.botTools.map(\.id))
        bot.permissions[key] = .mail([work.id: full, home.id: full], asking: [work.id: send])
        #expect(BotMailSummary.text(for: bot, accounts: accounts)
            == "Work: \(full.count) tools · 1 ask · Home: Full access")
    }
}
