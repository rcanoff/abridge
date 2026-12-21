@testable import ABridge
import Testing

@MainActor
struct BotMailChoiceTests {
    @Test
    func customSelectionKeepsCheckedToolsAndResyncsPreset() {
        var choice = BotMailChoice()
        choice.level = .custom
        #expect(choice.expanded)
        #expect(choice.needsTool)
        choice.tools.insert("mail_search_messages")
        #expect(choice.needsTool == false)
        #expect(choice.level == .custom)
        choice.level = .read
        #expect(choice.tools.contains("mail_get_message"))
        #expect(choice.tools.contains("mail_export_messages") == false)
        choice.level = .custom
        #expect(choice.tools.contains("mail_search_messages"))
        choice.tools.insert("mail_send_message")
        #expect(choice.level == .custom)
        choice.tools.remove("mail_send_message")
        #expect(choice.level == .read)
        choice.level = .full
        #expect(choice.tools.contains("mail_send_draft"))
        choice.level = .off
        #expect(choice.tools.isEmpty)
        #expect(choice.needsTool == false)
    }

    @Test(arguments: [true, false])
    func presetRequiresExplicitCurrentAccounts(readOnly: Bool) throws {
        let work = MailTestSupport.account()
        let other = MailTestSupport.account(identifier: "jpark002", address: "other@example.com")
        let accounts = [work, other]
        #expect(BotMailChoice.preset(readOnly: readOnly, selected: [], accounts: accounts) == nil)
        #expect(BotMailChoice.preset(readOnly: readOnly, selected: ["oldid001"], accounts: accounts) == nil)
        let grant = try #require(BotMailChoice.preset(
            readOnly: readOnly, selected: [work.id, "oldid001"], accounts: accounts
        ))
        #expect(grant.resources == [work.id])
        let tools = try #require(grant.mailAccountTools?[work.id])
        #expect(tools.contains("mail_search_messages"))
        #expect(tools.contains("mail_send_message") == (readOnly == false))
        #expect(tools.contains("mail_delete_messages") == (readOnly == false))
        #expect(grant.mailAccountTools?[other.id] == nil)
    }
}
