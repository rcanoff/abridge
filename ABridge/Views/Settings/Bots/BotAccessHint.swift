import Foundation

@MainActor
enum BotAccessHint {
    static func accounts(in context: BotContext) -> [MailAccount] {
        MailAccountValidation.usableAccounts(
            context.accounts, unavailableIDs: context.settings.serverStore.unavailableMailIDs
        )
    }

    static func mailIssue(for bot: BotProfile, tool: BotTool, item: BotResource?, context: BotContext) -> String? {
        guard let item else { return "No mail account is available." }
        let access = BotPolicy.access(
            for: bot, grants: context.grants, experimental: context.settings.appSettings.experimentalFeaturesEnabled,
            accounts: accounts(in: context)
        )
        guard let tools = access?.mailAccountTools[item.id] else {
            return "\(item.title) isn’t shared with \(bot.name)."
        }
        return tools.contains(tool.id) ? nil : "\(bot.name) can’t use “\(tool.title)” for \(item.title)."
    }

    static func text(for kind: ProviderPermissionKind, grant: BotGrant, context: BotContext) -> String? {
        if kind == .mail {
            guard !grant.tools.isEmpty else { return nil }
            let available = accounts(in: context).contains { grant.mailAccountTools?[$0.id]?.isEmpty == false }
            return available ? nil : "Mail account"
        }
        if grant.resources?.isEmpty == true, let noun = kind.botResourceNoun { return "\(noun.capitalized) selection" }
        let tools = kind.botTools.filter { grant.tools.isEmpty ? $0.isReadOnly : grant.tools.contains($0.id) }
        return missing(for: kind, tools: tools, context: context).first?.title
    }

    static func missing(
        for kind: ProviderPermissionKind, tools: [BotTool], context: BotContext
    ) -> [BotAccessGate] {
        if kind == .contacts, !context.grants.contactsWrite, tools.contains(where: { !$0.isReadOnly }) {
            return [.contacts]
        }
        if kind.isExperimental, !context.settings.appSettings.experimentalFeaturesEnabled { return [.experimental] }
        return gates(for: kind, tools: tools).filter { !$0.allowed(in: context) }
    }

    static func gates(for kind: ProviderPermissionKind, tools: [BotTool]) -> [BotAccessGate] {
        switch kind {
        case .calendarsAndEvents: [.calendars]
        case .reminders: [.reminders]
        case .contacts: [.contacts]
        case .corelocation: [.location]
        case .messages, .notes:
            tools.contains(where: { !$0.isReadOnly })
                ? [.experimental, .disk, kind == .notes ? .notes : .messages] : [.experimental, .disk]
        case .vision, .mapkit, .mail: []
        }
    }
}

enum BotAccessGate: Hashable {
    case calendars, reminders, contacts, location, disk, messages, notes
    case experimental

    static let privacy: [Self] = [.calendars, .reminders, .contacts, .location, .disk, .messages, .notes]

    var provider: ProviderPermissionKind? {
        switch self {
        case .calendars: .calendarsAndEvents
        case .reminders: .reminders
        case .contacts: .contacts
        case .location: .corelocation
        case .messages: .messages
        case .notes: .notes
        case .disk, .experimental: nil
        }
    }

    var title: String {
        switch self {
        case .calendars: "Calendars"
        case .reminders: "Reminders"
        case .contacts: "Contacts"
        case .location: "Location Services"
        case .disk: "Full Disk Access"
        case .messages: "Messages Automation"
        case .notes: "Notes Automation"
        case .experimental: "Experimental features"
        }
    }

    var explanation: String {
        switch self {
        case .calendars:
            "To read or change events, ABridge needs Full Access to Calendars. "
                + "You choose the calendars each bot can use."
        case .reminders:
            "To read or create reminders, ABridge needs Full Access to Reminders. "
                + "You choose the lists each bot can use."
        case .contacts:
            "To look up people and groups, ABridge needs access to Contacts. Changes require full Contacts access."
        case .location:
            "To get your current location, ABridge needs Location Services. "
                + "Searching a place by name doesn’t require it."
        case .disk:
            "To read Notes or Messages, ABridge needs Full Disk Access in Privacy & Security. "
                + "This is a broad macOS permission. It does not give a bot general file access."
        case .messages:
            "To send a message, ABridge also needs permission to control Messages. "
                + "Reading messages doesn’t need Automation."
        case .notes:
            "To create, edit or delete notes, ABridge also needs permission to control Notes. "
                + "Reading notes doesn’t need Automation."
        case .experimental:
            "Messages and Notes are experimental. Reading needs Full Disk Access. "
                + "Sending and making changes also need Automation."
        }
    }

    @MainActor
    func allowed(in context: BotContext) -> Bool {
        let grants = context.grants
        switch self {
        case .calendars: return grants.events
        case .reminders: return grants.reminders
        case .contacts: return grants.contacts
        case .location: return grants.location
        case .disk: return grants.fullDiskAccess
        case .messages: return grants.messagesAutomationAllowsWrite
        case .notes: return grants.notesAutomationAllowsWrite
        case .experimental: return context.settings.appSettings.experimentalFeaturesEnabled
        }
    }
}
