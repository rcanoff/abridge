import EventKit
import Foundation

enum BotPolicy {
    @MainActor
    static func migratedGrants(settings: AppSettings, calendars: CalendarSharingStore?) -> [String: BotGrant] {
        var result: [String: BotGrant] = [:]
        for kind in ProviderPermissionKind.botOrder {
            let shipped = kind.shippedCapabilities
            let saved = shipped.filter { settings.savedCapabilityIDs.contains($0.id) }
            let paused = settings.pausedCapabilityIDs[kind.rawValue]
            var resources = kind.calendarSharingKind.flatMap { calendars?.sharedIdentifiers(for: $0) }
            guard !saved.isEmpty || paused != nil || resources != nil else { continue }

            if kind.calendarSharingKind != nil, calendars == nil {
                // Only an actual store can distinguish “all” from an unavailable legacy selection.
                resources = []
            }
            let selected = saved.isEmpty ? shipped.filter { paused?.contains($0.id) == true } : saved
            let capabilities = Set(selected.map(\.capabilityID))
            let tools = kind.botTools.filter {
                capabilities.contains($0.capabilityID) && (resources == nil || !$0.requiresAllResources)
            }
            let grant = BotGrant(
                enabled: !saved.isEmpty && !tools.isEmpty, tools: Set(tools.map(\.id)), resources: resources
            )
            result[kind.rawValue] = kind == .mail ? migratedMailGrant(grant, accounts: settings.mailAccounts) : grant
        }
        return result
    }

    @MainActor
    static func resources(
        for kind: ProviderPermissionKind, calendars: CalendarSharingStore, accounts: [MailAccount]
    ) -> [BotResource] {
        if let scope = kind.calendarSharingKind {
            return calendars.availableCalendars(for: scope).map {
                BotResource(id: $0.calendarIdentifier, title: $0.title)
            }
        }
        guard kind == .mail else { return [] }
        return usableAccounts(accounts).map {
            BotResource(id: $0.id, title: $0.displayName.isEmpty ? $0.address : $0.displayName)
        }
    }

    @MainActor
    static func access(
        for bot: BotProfile, grants: OSAccessGrantSnapshot, experimental: Bool, accounts: [MailAccount]
    ) -> BotAccess? {
        guard let token = bot.token, !token.isEmpty else { return nil }
        var names: [String] = []
        var asking: [String] = []
        var mailAsk: [String: [String]] = [:]
        var active = Set<ProviderPermissionKind>()
        var mail: [String: [String]] = [:]
        for kind in ProviderPermissionKind.botOrder {
            let grant = bot.grant(for: kind)
            guard grant.enabled, !grant.tools.isEmpty, grant.resources?.isEmpty != true,
                  experimental || !kind.isExperimental,
                  grant.resources == nil || kind.calendarSharingKind != nil || kind == .mail
                  || kind.hasAgentSelection else { continue }
            if kind == .mail { (mail, mailAsk) = effectiveMail(grant, accounts: accounts) }
            let selected = kind == .mail ? Set(mail.values.joined()) : grant.tools
            let previousCount = names.count
            for tool in kind.botTools where selected.contains(tool.id)
                && (!tool.requiresAllResources || grant.resources == nil)
                && allows(tool, in: kind, grants: grants)
            {
                names.append(tool.id)
                if grant.askTools?.contains(tool.id) == true { asking.append(tool.id) }
            }
            if names.count > previousCount { active.insert(kind) }
        }
        // Nil means all, so an app without usable tools gets an empty scope instead.
        func scope(_ kind: ProviderPermissionKind) -> [String]? {
            active.contains(kind) ? bot.grant(for: kind).resources?.sorted() : []
        }
        // A live credential with no grants can still connect, but cannot use any provider.
        return BotAccess(
            botId: bot.id, bearerToken: token, toolNames: names,
            reminderListIds: scope(.reminders), calendarIds: scope(.calendarsAndEvents), mailAccountTools: mail,
            canSendMessageFiles: grants.hasAccess(to: .attachments) && names.contains("messages_send_message"),
            approvals: asking.isEmpty && mailAsk.isEmpty ? nil : BotApprovals(
                toolNames: asking, mailAccountTools: mailAsk
            ),
            chatIds: scope(.messages), noteFolderIds: scope(.notes), contactIds: scope(.contacts)
        )
    }

    static func capabilities(for access: [BotAccess]) -> [String] {
        let names = Set(access.lazy.flatMap(\.toolNames))
        var selected = Set<String>()
        for kind in ProviderPermissionKind.botOrder {
            for tool in kind.botTools where names.contains(tool.id) {
                selected.insert(tool.capabilityID)
            }
        }
        return ProviderPermissionKind.botOrder.flatMap(\.shippedCapabilities).compactMap {
            selected.remove($0.capabilityID)
        }
    }

    private static func effectiveMail(
        _ grant: BotGrant, accounts: [MailAccount]
    ) -> (tools: [String: [String]], asking: [String: [String]]) {
        guard let ids = grant.resources, let choices = grant.mailAccountTools else { return ([:], [:]) }
        let names = ProviderPermissionKind.mail.botTools.map(\.id).filter(grant.tools.contains)
        var result: [String: [String]] = [:]
        var asking: [String: [String]] = [:]
        for account in usableAccounts(accounts, within: ids) {
            guard let tools = choices[account.id] else { continue }
            let selected = names.filter(tools.contains)
            guard !selected.isEmpty else { continue }
            result[account.id] = selected
            if let required = grant.mailAccountAsk?[account.id] {
                let kept = selected.filter(required.contains)
                if !kept.isEmpty { asking[account.id] = kept }
            }
        }
        return (result, asking)
    }

    static let mailWriteTools = mailTools(for: ["mail.draft", "mail.edit", "mail.delete"])
    static let mailSendTools = mailTools(for: ["mail.send"])
    private static let mailReadTools = mailTools(for: ["mail.read", "mail.search"])

    private static func mailTools(for capabilities: Set<String>) -> Set<String> {
        Set(ProviderPermissionKind.mail.botTools.lazy.filter { capabilities.contains($0.capabilityID) }.map(\.id))
    }

    /// Only legacy records used nil for “all”. Freeze that scope now, even for paused or revoked bots.
    static func migratedMailGrant(_ grant: BotGrant, accounts: [MailAccount]) -> BotGrant {
        var choices: [String: Set<String>] = [:]
        for account in usableAccounts(accounts, within: grant.resources) {
            var allowed = mailReadTools
            if account.allowWrite { allowed.formUnion(mailWriteTools) }
            if account.allowSend { allowed.formUnion(mailSendTools) }
            choices[account.id] = grant.tools.intersection(allowed)
        }
        return .mail(choices, enabled: grant.enabled)
    }

    private static func usableAccounts(_ accounts: [MailAccount], within ids: Set<String>? = nil) -> [MailAccount] {
        // Validate before narrowing: a duplicate identity outside this scope still makes it unsafe.
        let usable = MailAccountValidation.usableAccounts(accounts, unavailableIDs: [])
        guard let ids else { return usable }
        return usable.filter { ids.contains($0.id) }
    }

    @MainActor
    private static func allows(
        _ tool: BotTool, in kind: ProviderPermissionKind, grants: OSAccessGrantSnapshot
    ) -> Bool {
        switch kind {
        case .reminders: return grants.reminders
        case .calendarsAndEvents: return grants.events
        case .contacts: return tool.isReadOnly ? grants.contacts : grants.contactsWrite
        case .corelocation: return grants.location
        case .mapkit, .vision: return true
        case .notes, .messages:
            if tool.needsMessageAttachments, !grants.hasAccess(to: .attachments) { return false }
            let gate: ScriptedAppCapabilityGate = kind == .notes ? .notes : .messages
            let access = kind == .notes ? grants.notesGrant : grants.messagesGrant
            return gate.shouldSend(
                capabilityID: tool.capabilityID, folderGranted: access.folderGranted,
                automationDenied: !access.automationAllowsWrite
            )
        case .mail: return true
        }
    }
}
