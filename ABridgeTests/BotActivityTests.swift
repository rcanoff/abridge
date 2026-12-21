@testable import ABridge
import Foundation
import Testing

@MainActor
struct BotActivityTests {
    private let bot = BotProfile(id: "g", name: "Grok Bot", client: "grok", token: "g-test")
    private let other = BotProfile(id: "o", name: "Second", client: "grok", token: "o-test")

    @Test func sameAgentCannotVerifyAnotherBot() {
        let handshake = ClientHandshake(clientId: "grok", timestampUtc: "2026-01-19T13:00:00Z", count: 7, botId: "g")
        #expect(bot.hasConnected(as: .grok, in: [handshake], after: 6))
        #expect(other.hasConnected(as: .grok, in: [handshake], after: 6) == false)
        #expect(bot.hasConnected(as: .grok, in: [handshake], after: 7) == false)
    }

    @Test func accessChangesDoNotCountAsRequestsOrAppearUnderOtherBots() throws {
        let activity = BotActivity()
        let request = UsageAuditEntry(timestampUtc: "2026-01-19T13:00:00Z", eventType: "tool_call",
                                      toolName: "mapkit_search_places", success: true, durationMs: 42, botId: bot.id)
        activity.record(bot, event: "Test blocked", detail: "Calendar", at: .now)
        activity.record(other, event: "Access revoked", detail: "", at: .now)
        activity.update([request])
        let items = activity.entries(for: bot.id)
        #expect(items.map(\.title) == ["Test blocked", "Search places"])
        let timestamp = try #require(ActivityTime.date(request.timestampUtc))
        #expect(activity.lastUse(of: bot.id) == timestamp)
        #expect(activity.lastUse(of: other.id) == nil)
        #expect(activity.entries(for: other.id).map(\.title) == ["Access revoked"])
        activity.clear()
        #expect(activity.entries(for: nil).isEmpty)
    }
}
