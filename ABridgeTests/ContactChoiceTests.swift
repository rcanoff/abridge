@testable import ABridge
import Testing

@MainActor
struct ContactChoiceTests {
    /// Every key of `handles` is a card named Riley Park, next to one card with a name of its own.
    private func labels(
        _ handles: [String: [String]], accounts: [String: String] = [:]
    ) throws -> (titles: [String: String], accountLookups: Set<String>) {
        let cards = handles.keys.sorted().map { BotResource(id: $0, title: "Riley Park") }
            + [BotResource(id: "unique", title: "Avery")]
        var lookups: Set<String> = []
        let choices = try LiveContactsStore.settingsChoices(cards, handles: { ids in
            #expect(ids.sorted() == handles.keys.sorted())
            return handles
        }, account: { id in
            lookups.insert(id)
            return accounts[id]
        })
        var titles = Dictionary(uniqueKeysWithValues: choices.map { ($0.id, $0.title) })
        let unique = titles.removeValue(forKey: "unique")
        #expect(unique == "Avery")
        return (titles, lookups)
    }

    private nonisolated static let sameNameCases: [(handles: [String: [String]], titles: [String: String])] = [
        (["1": ["a@x.example", "555-0101"], "2": ["a@x.example", "555-0102"]],
         ["1": "Riley Park – a@x.example, 555-0101", "2": "Riley Park – a@x.example, 555-0102"]),
        (["1": ["a@x.example", "b@x.example", "555-0101"], "2": ["a@x.example", "c@x.example", "555-0101"]],
         ["1": "Riley Park – a@x.example, b@x.example", "2": "Riley Park – a@x.example, c@x.example"]),
        (["1": ["555-0100", "555-0101"], "2": ["555-0100", "555-0102"]],
         ["1": "Riley Park – 555-0100, 555-0101", "2": "Riley Park – 555-0100, 555-0102"]),
        (["1": ["a@x.example", "555-0101"], "2": ["b@x.example", "555-0101"]],
         ["1": "Riley Park – a@x.example", "2": "Riley Park – b@x.example"]),
        // An extension is part of the number, even when the digits are the same.
        (["1": ["202-555-0100"], "2": ["202-5550 ext. 100"]],
         ["1": "Riley Park – 202-555-0100", "2": "Riley Park – 202-5550 ext. 100"]),
        (["1": ["a@x.example", "555-0100,,1#"], "2": ["a@x.example", "555-0100;1"],
          "3": ["a@x.example", "+555-01001"]],
         ["1": "Riley Park – a@x.example, 555-0100,,1#", "2": "Riley Park – a@x.example, 555-0100;1",
          "3": "Riley Park – a@x.example, +555-01001"]),
        // No handle belongs to one card alone, so the whole lists tell them apart.
        (["1": ["a@x.example", "555-0101"], "2": ["a@x.example", "555-0102"], "3": ["555-0101", "555-0102"]],
         ["1": "Riley Park – a@x.example, 555-0101", "2": "Riley Park – a@x.example, 555-0102",
          "3": "Riley Park – 555-0101"]),
    ]

    @Test(arguments: sameNameCases)
    func handlesTellSameNameCardsApart(handles: [String: [String]], expected: [String: String]) throws {
        let result = try labels(handles)
        #expect(result.titles == expected)
        #expect(result.accountLookups.isEmpty)
    }

    @Test func onlyCardsWithTheSameHandlesNeedTheirAccount() throws {
        let result = try labels([
            "1": ["a@x.example", "(555) 010-0101"], "2": ["A@X.example", "555-010-0101"],
            "3": ["a@x.example", "555-010-0102"],
        ], accounts: ["1": "iCloud", "2": "Google", "3": "Unused"])
        #expect(result.accountLookups == ["1", "2"])
        #expect(result.titles == [
            "1": "Riley Park – iCloud, a@x.example, (555) 010-0101",
            "2": "Riley Park – Google, A@X.example, 555-010-0101",
            "3": "Riley Park – a@x.example, 555-010-0102",
        ])
    }

    /// An identifier that names two cards can’t identify either, so neither is offered or looked up.
    @Test func repeatedAndBlankIdentifiersAreNotOffered() throws {
        let cards = [
            BotResource(id: "1", title: "Riley Park"), BotResource(id: "1", title: "Riley Park"),
            BotResource(id: "2", title: "Avery"), BotResource(id: "2", title: "Morgan"),
            BotResource(id: "", title: "Riley Park"), BotResource(id: " ", title: "Riley Park"),
            BotResource(id: "3", title: "Riley Park"),
        ]
        let choices = try LiveContactsStore.settingsChoices(cards, handles: { ids in
            Issue.record("No two usable cards share a name, but \(ids) were read")
            return [:]
        }, account: { _ in nil })
        #expect(choices == [BotResource(id: "3", title: "Riley Park")])
    }
}
