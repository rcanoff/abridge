struct BotGrant: Codable, Equatable {
    var enabled = false
    var tools = Set<String>()
    /// Only EventKit treats a missing scope as all current and future resources.
    var resources: Set<String>?
    var mailAccountTools: [String: Set<String>]?

    static func mail(_ accounts: [String: Set<String>], enabled: Bool = true) -> BotGrant {
        let selected = accounts.filter { !$0.key.isEmpty && !$0.value.isEmpty }
        return BotGrant(
            enabled: enabled && !selected.isEmpty, tools: Set(selected.values.joined()),
            resources: Set(selected.keys), mailAccountTools: selected
        )
    }
}
