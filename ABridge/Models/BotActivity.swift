import Foundation
import Observation

extension BotProfile {
    func hasConnected(as agent: AgentHarness, in clients: [ClientHandshake], after count: UInt64) -> Bool {
        token != nil && clients.contains { $0.botId == id && $0.clientId == agent.rawValue && $0.count > count }
    }
}

/// The UI's access changes and simulations never go to an MCP client or to disk.
@MainActor @Observable
final class BotActivity {
    struct Item {
        let botID: String?
        let date: Date
        let title: String
        let detail: String
        let failed: Bool
    }

    private var changes: [Item] = []
    private var requests: [Item] = []

    func update(_ entries: [UsageAuditEntry]) {
        requests = entries.compactMap { entry in
            guard let date = ActivityTime.date(entry.timestampUtc) else { return nil }
            let description = entry.eventType == "mcp_initialize" ? "Connected" : entry.activityTitle
            return Item(botID: entry.botId, date: date, title: description,
                        detail: entry.provider?.title ?? "MCP Server", failed: !entry.success)
        }
    }

    func record(_ bot: BotProfile, event: String, detail: String, at date: Date = .now) {
        changes.insert(Item(botID: bot.id, date: date, title: event, detail: detail,
                            failed: event == "Test blocked" || event == "Access revoked"), at: 0)
        if changes.count > 100 { changes.removeLast() }
    }

    func entries(for id: String?) -> [Item] {
        (changes + requests).filter { id == nil || $0.botID == id }.sorted { $0.date > $1.date }
    }

    func lastUse(of id: String) -> Date? {
        requests.first { $0.botID == id }?.date
    }

    func clear() {
        changes.removeAll()
        requests.removeAll()
    }
}
