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
        if !kind.hasAgentSelection, grant.resources?.isEmpty == true, let noun = kind.botResourceNoun {
            return "\(noun.capitalized) selection"
        }
        let tools = kind.botTools.filter { grant.tools.isEmpty ? $0.isReadOnly : grant.tools.contains($0.id) }
        if let gate = missing(for: kind, tools: tools, context: context).first { return gate.title }
        guard kind.hasAgentSelection, BotResourceScope(grant) == .noAccess else { return nil }
        return "\((kind.botResourceNoun ?? kind.title).capitalized) selection"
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
        case .notes:
            tools.contains(where: { !$0.isReadOnly })
                ? [.experimental, .folder(.notes), .notes] : [.experimental, .folder(.notes)]
        case .messages:
            messageGates(for: tools)
        case .vision, .mapkit, .mail: []
        }
    }

    private static func messageGates(for tools: [BotTool]) -> [BotAccessGate] {
        var gates: [BotAccessGate] = [.experimental, .folder(.messages)]
        if tools.contains(where: \.needsMessageAttachments) { gates.append(.folder(.attachments)) }
        if tools.contains(where: { !$0.isReadOnly }) { gates.append(.messages) }
        return gates
    }
}

enum BotAccessGate: Hashable {
    case calendars, reminders, contacts, location, messages, notes
    case folder(AppFolder)
    case experimental

    static let standardPrivacy: [Self] = [.calendars, .reminders, .contacts, .location]

    var provider: ProviderPermissionKind? {
        switch self {
        case .calendars: .calendarsAndEvents
        case .reminders: .reminders
        case .contacts: .contacts
        case .location: .corelocation
        case .messages: .messages
        case .notes: .notes
        case .folder(.notes): .notes
        case .folder(.messages), .folder(.attachments): .messages
        case .experimental: nil
        }
    }

    var title: String {
        switch self {
        case .calendars: "Calendars"
        case .reminders: "Reminders"
        case .contacts: "Contacts"
        case .location: "Location Services"
        case let .folder(folder): folder.title
        case .messages: "Messages Automation"
        case .notes: "Notes Automation"
        case .experimental: "Experimental features"
        }
    }

    var explanation: String {
        switch self {
        case .calendars:
            "To read or change events, ABridge needs Full Access to Calendars. "
                + "You choose the calendars each agent can use."
        case .reminders:
            "To read or create reminders, ABridge needs Full Access to Reminders. "
                + "You choose the lists each agent can use."
        case .contacts:
            "To look up people and groups, ABridge needs access to Contacts. Changes require full Contacts access."
        case .location:
            "To get your current location, ABridge needs Location Services. "
                + "Searching a place by name doesn’t require it."
        case .folder(.messages):
            "Read and search conversations in the Messages folder. Attachments have a separate access check."
        case .folder(.attachments):
            "Optional for text. Open shared photos and files, or let Messages send copies of files."
        case .folder(.notes):
            "Read and search notes and their attachments in the Notes data folder."
        case .messages:
            "To send a message, ABridge also needs permission to control Messages. "
                + "Reading messages doesn’t need Automation."
        case .notes:
            "To create, edit or delete notes, ABridge also needs permission to control Notes. "
                + "Reading notes doesn’t need Automation."
        case .experimental:
            "Show Notes and Messages permissions and the Remote Access option in MCP Server. "
                + "Remote Access stays off until you enable it separately."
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
        case let .folder(folder): return grants.hasAccess(to: folder)
        case .messages: return grants.messagesAutomationAllowsWrite
        case .notes: return grants.notesAutomationAllowsWrite
        case .experimental: return context.settings.appSettings.experimentalFeaturesEnabled
        }
    }
}
