import CryptoKit
import Foundation

/// One load of one app's list. Any change makes earlier results stale.
struct BotResourceRequest: Equatable {
    let kind: ProviderPermissionKind
    let eligible: Bool
    let revision: Int
}

struct BotResourceLoad: Equatable {
    let request: BotResourceRequest
    /// Nil means the load failed. An empty list is a successful load.
    let resources: [BotResource]?
}

/// The chats, folders or contacts on this Mac that an agent can be limited to.
struct BotResourceCatalog {
    let read: @Sendable (ProviderPermissionKind) throws -> [BotResource]

    static let live = BotResourceCatalog { kind in
        switch kind {
        case .messages:
            try listMessageChatsForSettings().map {
                BotResource(id: $0.id, title: $0.title, supportsSelectedSend: $0.supportsSelectedSend)
            }
        case .notes: try listNoteFoldersForSettings().map { BotResource(id: $0.id, title: $0.title) }
        case .contacts: try LiveContactsStore.settingsContacts()
        default: []
        }
    }

    @MainActor
    static func isEligible(
        _ kind: ProviderPermissionKind, grants: OSAccessGrantSnapshot, experimental: Bool
    ) -> Bool {
        switch kind {
        case .contacts: grants.contacts
        case .messages: experimental && grants.hasAccess(to: .messages)
        case .notes: experimental && grants.hasAccess(to: .notes)
        default: false
        }
    }

    /// Nil when nothing may be read or the caller has moved on.
    func load(_ request: BotResourceRequest) async -> BotResourceLoad? {
        guard request.eligible, !Task.isCancelled else { return nil }
        let resources = try? await resources(for: request.kind)
        return Task.isCancelled ? nil : BotResourceLoad(request: request, resources: resources)
    }

    @concurrent
    func resources(for kind: ProviderPermissionKind) async throws -> [BotResource] {
        // An identifier that names two items can’t identify either.
        let unique = try Dictionary(grouping: read(kind), by: \.id).values.compactMap { $0.count == 1 ? $0[0] : nil }
        let titles = Dictionary(grouping: unique, by: \.title)
        return unique.map { item in
            guard titles[item.title, default: []].count > 1 else { return item }
            return BotResource(
                id: item.id, title: "\(item.title) · \(Self.discriminator(item.id))",
                supportsSelectedSend: item.supportsSelectedSend
            )
        }
        .sorted {
            let order = $0.title.localizedStandardCompare($1.title)
            return order == .orderedSame ? $0.id < $1.id : order == .orderedAscending
        }
    }

    /// Stays the same when other items come and go, and doesn’t show the identifier.
    private static func discriminator(_ id: String) -> String {
        SHA256.hash(data: Data(id.utf8)).prefix(3).map { String(format: "%02X", $0) }.joined()
    }
}
