struct BotGrant: Codable, Equatable {
    var enabled = false
    var tools = Set<String>()
    /// Nil means all current and future resources, and empty means none. Mail never treats nil as all.
    var resources: Set<String>?
    var mailAccountTools: [String: Set<String>]?
    /// Ask only narrows an existing grant. Mail choices belong to an individual account.
    var askTools: Set<String>?
    var mailAccountAsk: [String: Set<String>]?

    var requiresApproval: Bool {
        askTools != nil || mailAccountAsk != nil
    }

    static func mail(
        _ accounts: [String: Set<String>], enabled: Bool = true, asking: [String: Set<String>] = [:]
    ) -> BotGrant {
        let selected = accounts.filter { !$0.key.isEmpty && !$0.value.isEmpty }
        var required: [String: Set<String>] = [:]
        for (id, names) in asking {
            if let kept = selected[id]?.intersection(names), !kept.isEmpty { required[id] = kept }
        }
        return BotGrant(
            enabled: enabled && !selected.isEmpty, tools: Set(selected.values.joined()),
            resources: Set(selected.keys), mailAccountTools: selected,
            mailAccountAsk: required.isEmpty ? nil : required
        )
    }

    func preservingAsk(from prior: BotGrant) -> BotGrant {
        if let mailAccountTools {
            return .mail(mailAccountTools, enabled: enabled, asking: prior.mailAccountAsk ?? [:])
        }
        var updated = self
        if let kept = prior.askTools?.intersection(tools), !kept.isEmpty { updated.askTools = kept }
        return updated
    }

    func validateApproval(for key: String) throws {
        guard requiresApproval else { return }
        guard let kind = ProviderPermissionKind(rawValue: key) else { throw BotStoreError.invalidProfile }
        let actions = Set(kind.botTools.lazy.filter(\.supportsAsk).map(\.id))
        if kind == .mail {
            guard askTools == nil, let mailAccountAsk,
                  mailAccountAsk.values.allSatisfy({ $0.isSubset(of: actions) })
            else { throw BotStoreError.invalidProfile }
        } else {
            guard mailAccountAsk == nil, let askTools, !askTools.isEmpty,
                  askTools.isSubset(of: tools), askTools.isSubset(of: actions)
            else { throw BotStoreError.invalidProfile }
        }
    }
}

extension BotGrant {
    init(from decoder: Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        enabled = try values.decode(Bool.self, forKey: .enabled)
        tools = try values.decode(Set<String>.self, forKey: .tools)
        resources = try values.decodeIfPresent(Set<String>.self, forKey: .resources)
        mailAccountTools = try values.decodeIfPresent([String: Set<String>].self, forKey: .mailAccountTools)
        // Only a missing restriction means Allow. Do not silently downgrade an explicitly null choice.
        for key in [CodingKeys.askTools, .mailAccountAsk] where values.contains(key) {
            if try values.decodeNil(forKey: key) { throw BotStoreError.invalidProfile }
        }
        askTools = try values.decodeIfPresent(Set<String>.self, forKey: .askTools)
        mailAccountAsk = try values.decodeIfPresent([String: Set<String>].self, forKey: .mailAccountAsk)
    }
}
