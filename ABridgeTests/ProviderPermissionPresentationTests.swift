@testable import ABridge
import Foundation
import Testing

@Suite("ProviderPermissionPresentation")
struct ProviderPermissionPresentationTests {
    @Test
    @MainActor
    func experimentalVisibilityAndPresetsRespectSavedBotChoices() throws {
        let suite = "ProviderPermissionPresentation.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let settings = AppSettings(defaults: defaults)
        let context = BotContext(settings: TestStores.settingsStore(
            appSettings: settings, serverStore: ServerStore(serverService: MockServerService())
        ), app: TestStores.appStore(), calendars: CalendarSharingStore(defaults: defaults) { _ in [] },
        workspace: BotWorkspace())
        let messages = BotGrant(enabled: true, tools: ["messages_list_chats", "messages_send_message"])
        let notes = BotGrant(enabled: false, tools: ["notes_search_notes"])
        let contacts = BotGrant(enabled: true, tools: ["contacts_get_contact"])
        let mail = BotGrant.mail(["work": ["mail_search_messages"]])
        let bot = BotProfile(name: "Work", client: "Custom", token: "test", permissions: [
            "messages": messages, "notes": notes, "contacts": contacts,
        ])

        #expect(Set(context.visibleApps) == Set(ProviderPermissionKind.allCases).subtracting([.messages, .notes]))
        #expect(context.experimentalGates.isEmpty)
        let updated = context.applyingPreset(["mail": mail], to: bot)
        #expect(updated.permissions == ["messages": messages, "notes": notes, "mail": mail])

        settings.experimentalFeaturesEnabled = true
        #expect(context.visibleApps.contains(.messages))
        #expect(context.visibleApps.contains(.notes))
        #expect(context.experimentalGates == [
            .folder(.messages), .folder(.attachments), .messages, .folder(.notes), .notes,
        ])
        #expect(Set(context.experimentalGates).isDisjoint(with: BotAccessGate.standardPrivacy))
        #expect(context.applyingPreset(["mail": mail], to: updated).permissions == ["mail": mail])

        settings.experimentalFeaturesEnabled = false
        #expect(context.visibleApps.contains(where: \.isExperimental) == false)
        #expect(context.experimentalGates.isEmpty)
    }

    @Test(arguments: [AutomationStatus.denied, .unknown, .notDetermined, .granted])
    @MainActor
    func messagesReportsReadingSeparatelyFromSending(automation: AutomationStatus) throws {
        let suite = "ProviderPermissionPresentation.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let settings = AppSettings(defaults: defaults)
        settings.experimentalFeaturesEnabled = true
        let grant = BotGrant(enabled: true, tools: ["messages_list_chats", "messages_send_message"])
        let sharing = CalendarSharingStore(defaults: defaults) { _ in [] }
        let disk = MockFolderAccessService()
        disk.statuses = [.messages: .granted]
        let messages = MockAutomationService()
        messages.status = automation
        let app = TestStores.appStore(folderAccessService: disk, messagesAutomationService: messages)
        app.refreshMessagesStatus()

        let context = BotContext(settings: TestStores.settingsStore(
            appSettings: settings, serverStore: ServerStore(serverService: MockServerService())
        ), app: app, calendars: sharing, workspace: BotWorkspace())
        let hint = BotAccessHint.text(for: .messages, grant: grant, context: context)
        #expect(hint == (automation == .granted ? nil : "Messages Automation"))
        let read = BotGrant(enabled: true, tools: ["messages_list_chats"])
        #expect(BotAccessHint.text(for: .messages, grant: read, context: context) == nil)
        #expect(OSAccessGrantSnapshot(from: app).messagesAutomationAllowsWrite == (automation == .granted))
        let files = BotGrant(enabled: true, tools: ["messages_get_attachment"])
        #expect(BotAccessHint.text(for: .messages, grant: files, context: context) == "Messages attachments")
        disk.statuses[.messages] = .notGranted
        app.refreshMessagesStatus()
        #expect(BotAccessHint.text(for: .messages, grant: grant, context: context) == "Messages folder")
    }

    @Test
    @MainActor
    func mailTestChecksTheExactToolForTheSelectedAddress() throws {
        let suite = "ProviderPermissionPresentation.\(UUID().uuidString)"
        let (settings, defaults) = MailTestSupport.isolatedSettings(suite)
        defer { defaults.removePersistentDomain(forName: suite) }
        let app = TestStores.appStore()
        let sharing = CalendarSharingStore(defaults: defaults) { _ in [] }
        let context = BotContext(settings: TestStores.settingsStore(
            appSettings: settings, serverStore: ServerStore(serverService: MockServerService())
        ), app: app, calendars: sharing, workspace: BotWorkspace())
        let work = MailTestSupport.account()
        let home = MailTestSupport.account(identifier: "jpark002", address: "home@example.com")
        let other = MailTestSupport.account(identifier: "jpark003", address: "other@example.com")
        settings.mailAccounts = [work, home, other]
        let grant = BotGrant.mail([work.id: ["mail_search_messages"], home.id: ["mail_send_message"]])
        let bot = BotProfile(name: "Assistant", client: "Custom", token: "test", permissions: ["mail": grant])
        let tools = ProviderPermissionKind.mail.botTools
        let send = try #require(tools.first { $0.id == "mail_send_message" })
        let search = try #require(tools.first { $0.id == "mail_search_messages" })
        func issue(_ account: MailAccount, _ tool: BotTool) -> String? {
            BotAccessHint.mailIssue(for: bot, tool: tool, item: BotResource(id: account.id, title: account.address),
                                    context: context)
        }
        #expect(BotAccessHint.text(for: .mail, grant: grant, context: context) == nil)
        #expect(issue(work, search) == nil)
        #expect(issue(home, send) == nil)
        #expect(issue(work, send)?.contains(work.address) == true)
        #expect(issue(home, search)?.contains(home.address) == true)
        #expect(issue(other, search)?.contains(other.address) == true)
        #expect(BotAccessHint.mailIssue(for: bot, tool: send, item: nil, context: context) != nil)
        settings.mailAccounts = [work, other]
        #expect(issue(home, send) != nil)
        #expect(issue(work, search) == nil)
    }

    @Test
    @MainActor
    func invalidOrUnavailableMailAccountsCannotSupplyPermissionToSend() async {
        let suite = "ProviderPermissionPresentation.\(UUID().uuidString)"
        let (settings, defaults) = MailTestSupport.isolatedSettings(suite)
        defer { defaults.removePersistentDomain(forName: suite) }
        let service = MockServerService()
        let server = ServerStore(serverService: service)
        let app = TestStores.appStore()
        let sharing = CalendarSharingStore(defaults: defaults) { _ in [] }
        let context = BotContext(settings: TestStores.settingsStore(appSettings: settings, serverStore: server),
                                 app: app, calendars: sharing, workspace: BotWorkspace())
        let send = BotGrant.mail(["jpark002": ["mail_send_message"]])
        var invalid = MailTestSupport.account(identifier: "jpark002", address: "broken@example.com")
        invalid.aliases = ["not-an-address"]
        let unavailable = MailTestSupport.account(identifier: "jpark003", address: "other@example.com")
        settings.mailAccounts = [invalid, unavailable]
        await service.reportUnavailableAccounts([unavailable.identifier])
        await server.startServer(port: 3020, bots: [], mailAccounts: settings.mailAccounts)
        #expect(BotAccessHint.accounts(in: context).isEmpty)
        #expect(BotAccessHint.text(for: .mail, grant: send, context: context) == "Mail account")
        settings.mailAccounts.append(MailTestSupport.account())
        #expect(BotAccessHint.accounts(in: context).map(\.id) == ["jpark001"])
        #expect(BotAccessHint.text(for: .mail, grant: send, context: context) == "Mail account")
        await service.reportUnavailableAccounts([])
        await server.startServer(port: 3020, bots: [], mailAccounts: settings.mailAccounts, forceRestart: true)
        #expect(Set(BotAccessHint.accounts(in: context).map(\.id)) == ["jpark001", "jpark003"])
        settings.mailAccounts[0].aliases = []
        #expect(Set(BotAccessHint.accounts(in: context).map(\.id)) == ["jpark001", "jpark002", "jpark003"])
        #expect(BotAccessHint.text(for: .mail, grant: send, context: context) == nil)
    }

    @Test
    func notesProviderIsTitledNotesAndNeedsOSAccess() {
        #expect(ProviderPermissionKind.notes.title == "Notes")
        #expect(ProviderPermissionKind.notes.id == "notes")
        #expect(ProviderPermissionKind.notes.needsOSAccess)
        #expect(ProviderPermissionKind.notes.calendarSharingKind == nil)
    }

    @Test
    func messagesProviderNeedsOSAccessAndExplainsBothGrants() {
        #expect(ProviderPermissionKind.messages.title == "Messages")
        #expect(ProviderPermissionKind.messages.id == "messages")
        #expect(ProviderPermissionKind.messages.needsOSAccess)
        #expect(ProviderPermissionKind.messages.calendarSharingKind == nil)
        #expect(BotAccessGate.messages.explanation.contains("Automation"))
    }

    @Test
    func mailProviderNeedsNoOSAccess() {
        #expect(ProviderPermissionKind.mail.title == "Mail")
        #expect(ProviderPermissionKind.mail.id == "mail")
        #expect(!ProviderPermissionKind.mail.needsOSAccess)
        #expect(ProviderPermissionKind.mail.calendarSharingKind == nil)
    }

    @Test
    func mailStatusWordsArePlain() {
        #expect(MailAccountStatusPresentation.stateTitle(.idle) == "Up to date")
        #expect(MailAccountStatusPresentation.stateTitle(.authFailed) == "Password rejected, change it to resume")
        #expect(MailAccountStatusPresentation.isProblem(.offline))
        #expect(!MailAccountStatusPresentation.isProblem(.syncing))
        let status = MailAccountStatus(
            identifier: "jpark001",
            state: .syncing,
            messageCount: 1,
            indexedCount: 0,
            lastSyncUtc: "2026-11-27T12:00:00Z",
            lastError: nil
        )
        #expect(MailAccountStatusPresentation.countsLine(status) == "1 message, 0 indexed for search")
        #expect(MailAccountStatusPresentation.lastSyncDate(status) != nil)
    }
}

private extension MockServerService {
    func reportUnavailableAccounts(_ identifiers: Set<String>) {
        unavailableMailAccountIDsResult = identifiers
    }
}
