@testable import ABridge
import Testing

@MainActor
struct BotActionChoiceTests {
    @Test(arguments: BotActionChoice.allCases, BotActionChoice.allCases)
    func everyTransitionChangesOnlyTheChosenAction(from: BotActionChoice, to: BotActionChoice) {
        var tools: Set = ["allowed", "asked"]
        var asking: Set = ["asked"]
        from.apply("chosen", tools: &tools, asking: &asking)
        to.apply("chosen", tools: &tools, asking: &asking)

        #expect(BotActionChoice.choice(for: "chosen", tools: tools, asking: asking) == to)
        #expect(tools == (to == .deny ? ["allowed", "asked"] : ["allowed", "asked", "chosen"]))
        #expect(asking == (to == .ask ? ["asked", "chosen"] : ["asked"]))
    }

    @Test
    func staleAskingAloneNeverGrantsAccess() {
        var tools = Set<String>()
        var asking: Set = ["stale"]
        #expect(BotActionChoice.choice(for: "stale", tools: tools, asking: asking) == .deny)

        BotActionChoice.allow.apply("other", tools: &tools, asking: &asking)
        #expect(tools == ["other"])
        #expect(BotActionChoice.choice(for: "stale", tools: tools, asking: asking) == .deny)
    }
}
