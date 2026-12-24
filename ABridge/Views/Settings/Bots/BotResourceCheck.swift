/// Decides whether an agent could use a tool on exact chats, folders or contacts.
@MainActor
struct BotResourceCheck {
    enum Outcome: Equatable {
        case allowed, asks, unavailable, needsTarget, catalogFailed, unsupportedService
        case stale(destination: Bool)
        case notShared(destination: Bool)
    }

    let bot: BotProfile
    let kind: ProviderPermissionKind
    let tool: BotTool
    /// The source, then the destination of a move. Nil is a target not chosen yet.
    let targets: [String?]
    /// The current list on screen. Nil while it loads or after it failed.
    let visible: [BotResource]?
    let grants: OSAccessGrantSnapshot
    let experimental: Bool

    /// Nil when `isCurrent` turned false during the check, so its answer is about an earlier request.
    func outcome(
        using catalog: BotResourceCatalog = .live, while isCurrent: @MainActor () -> Bool = { true }
    ) async -> Outcome? {
        let access = BotPolicy.access(for: bot, grants: grants, experimental: experimental, accounts: [])
        guard access?.toolNames.contains(tool.id) == true else { return .unavailable }
        let grant = bot.grant(for: kind)
        if !tool.requiresAllResources {
            let chosen = targets.compactMap(\.self)
            guard !chosen.isEmpty, chosen.count == targets.count else { return .needsTarget }
            guard let visible else { return .catalogFailed }
            if let index = chosen.firstIndex(where: { id in !visible.contains { $0.id == id } }) {
                return .stale(destination: index == 1)
            }
            let latest = try? await catalog.resources(for: kind)
            guard isCurrent() else { return nil }
            guard let current = latest else { return .catalogFailed }
            if let denied = denial(for: chosen, among: current, grant: grant) { return denied }
        }
        return grant.askTools?.contains(tool.id) == true ? .asks : .allowed
    }

    private func denial(for chosen: [String], among current: [BotResource], grant: BotGrant) -> Outcome? {
        for (index, target) in chosen.enumerated() {
            guard let resource = current.first(where: { $0.id == target }) else {
                return .stale(destination: index == 1)
            }
            guard grant.resources?.contains(target) != false else { return .notShared(destination: index == 1) }
            if tool.id == "messages_send_message", grant.resources != nil, !resource.supportsSelectedSend {
                return .unsupportedService
            }
        }
        return nil
    }

    /// Nil when the agent can make the request, including one that needs approval.
    func issue(_ outcome: Outcome) -> String? {
        let noun = kind.botResourceNoun ?? "item"
        func name(_ destination: Bool) -> String {
            destination ? "destination \(noun)" : "selected \(noun)"
        }
        return switch outcome {
        case .allowed, .asks: nil
        case .unavailable: "This tool is unavailable to \(bot.name)."
        case .needsTarget: targets.count > 1 ? "Choose both \(noun)s to test." : "Choose a \(noun) to test."
        case .catalogFailed: "ABridge couldn’t check the current \(noun)s. Try again."
        case let .stale(destination): "The \(name(destination)) is no longer available. Choose another."
        case let .notShared(destination): "The \(name(destination)) isn’t shared with \(bot.name)."
        case .unsupportedService: "ABridge can’t send to this chat’s service."
        }
    }
}
