import Foundation

struct BotProfile: Codable, Equatable, Identifiable {
    let id: String
    var name: String
    var client: String
    var token: String?
    var issued: Date
    var permissions: [String: BotGrant]

    init(
        id: String = UUID().uuidString,
        name: String,
        client: String,
        token: String?,
        issued: Date = .now,
        permissions: [String: BotGrant] = [:]
    ) {
        self.id = id
        self.name = name
        self.client = client
        self.token = token
        self.issued = issued
        self.permissions = permissions
    }

    var isGrokBot: Bool {
        client == "grok-bot"
    }

    var prefersConnection: Bool {
        client == "dot" || isGrokBot
    }

    var mailTools: [String: Set<String>] {
        grant(for: .mail).mailAccountTools ?? [:]
    }

    func grant(for kind: ProviderPermissionKind) -> BotGrant {
        permissions[kind.rawValue] ?? BotGrant()
    }
}
