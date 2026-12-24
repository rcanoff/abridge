struct BotMailChoice {
    enum Level: String, CaseIterable {
        case off = "No access"
        case read = "Read-only"
        case full = "Full access"
        case custom = "Custom…"
    }

    static let reads = ProviderPermissionKind.mail.botTools.filter(\.isReadOnly)
    static let actions = ProviderPermissionKind.mail.botTools.filter { !$0.isReadOnly }
    private static let readIDs = Set(reads.map(\.id))
    private static let fullIDs = Set(ProviderPermissionKind.mail.botTools.map(\.id))

    var expanded = false
    var tools: Set<String> {
        didSet { choosingCustom = false }
    }

    /// Survives the access shortcuts, so it can name unselected actions until the grant is saved.
    var asking: Set<String>

    /// Choosing Custom opens the panel without changing a single checkbox.
    private var choosingCustom = false

    init(tools: Set<String> = [], asking: Set<String> = []) {
        self.tools = tools.intersection(Self.fullIDs)
        self.asking = asking.intersection(tools).intersection(Self.actions.map(\.id))
    }

    var needsTool: Bool {
        choosingCustom && tools.isEmpty
    }

    var level: Level {
        get {
            if choosingCustom { return .custom }
            if tools.isEmpty { return .off }
            if tools == Self.fullIDs { return asking.isEmpty ? .full : .custom }
            return tools == Self.readIDs ? .read : .custom
        }
        set {
            switch newValue {
            case .off: tools.removeAll()
            case .read: tools = Self.readIDs
            case .full: tools = Self.fullIDs
            case .custom:
                choosingCustom = true
                expanded = true
            }
        }
    }

    static func preset(readOnly: Bool, selected: Set<String>, accounts: [MailAccount]) -> BotGrant? {
        let ids = selected.intersection(accounts.map(\.id))
        guard !ids.isEmpty else { return nil }
        let tools = readOnly ? readIDs : fullIDs
        return .mail(Dictionary(uniqueKeysWithValues: ids.map { ($0, tools) }))
    }
}
