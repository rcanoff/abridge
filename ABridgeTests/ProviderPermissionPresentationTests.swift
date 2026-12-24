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
        // Unchecking clears an enabled app and keeps a paused one.
        #expect(context.applyingPreset(["mail": mail], to: updated).permissions == ["notes": notes, "mail": mail])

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
        let chats = BotGrant(enabled: true, tools: grant.tools, resources: ["a"])
        let bot = BotProfile(name: "Work", client: "Custom", token: "test", permissions: ["messages": chats])
        if let hint {
            let usable = BotPermissions.usableTools(for: bot, context: context)
            #expect(BotPermissions.blockedSummary(for: .messages, grant: chats, hint: hint, usable: usable)
                == "1 tool available · 1 chat · Needs Messages Automation")
        }
        disk.statuses[.messages] = .notGranted
        app.refreshMessagesStatus()
        #expect(BotAccessHint.text(for: .messages, grant: grant, context: context) == "Messages folder")
        let usable = BotPermissions.usableTools(for: bot, context: context)
        #expect(BotPermissions.blockedSummary(for: .messages, grant: chats, hint: "Messages folder", usable: usable)
            == "No tools available · 1 chat · Needs Messages folder")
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
}

/// Mail account rows: what the owner reads for each server and sync state.
extension ProviderPermissionPresentationTests {
    @Test(arguments: [
        (MailAccountState.connecting, "Connecting"),
        (.syncing, "Syncing"),
        (.idle, "Up to date"),
        (.offline, "Sync interrupted, retrying"),
        (.authFailed, "Login failed"),
        (.error, "Sync error, retrying"),
    ])
    func mailRowNamesEachStateAndWarnsOnlyOnFailures(state: MailAccountState, title: String) {
        let row = mailRow(mailStatus(state, messages: 5, bodies: 5))
        let failed = [.offline, .authFailed, .error].contains(state)
        #expect(row.title == title)
        #expect(row.isProblem == failed)
        #expect((row.guidance != nil) == failed)
    }

    @Test(arguments: [
        (UInt64(0), UInt64(0), "Up to date", "messages", "bodies"),
        (1, 0, "Body search incomplete", "message", "bodies"),
        (1, 1, "Up to date", "message", "body"),
        (44250, 2948, "Body search incomplete", "messages", "bodies"),
    ])
    func mailRowSeparatesIndexedMessagesFromCachedBodies(
        messages: UInt64, bodies: UInt64, title: String, messageNoun: String, bodyNoun: String
    ) {
        let row = mailRow(mailStatus(.idle, messages: messages, bodies: bodies))
        #expect(row.title == title)
        #expect(row.isProblem == false)
        #expect(row.counts == "\(messages.formatted()) \(messageNoun) indexed · "
            + "\(bodies.formatted()) \(bodyNoun) cached")
    }

    @Test
    func populatedMailCacheStillWaitsForTheFirstSyncOfTheSession() {
        let row = mailRow(mailStatus(.syncing, messages: 44250, bodies: 44250, lastSync: nil))
        #expect(row.title == "Syncing")
        #expect(row.lastSync == nil)
        #expect(row.timing == "Waiting for first sync this session")
    }

    @Test(arguments: [("2026-11-27T12:00:00Z", 0.0), ("2026-11-27T12:00:00.250Z", 0.25)])
    func mailRowReadsWholeAndFractionalSyncTimes(value: String, fraction: Double) throws {
        let row = mailRow(mailStatus(.idle, lastSync: value))
        let date = try #require(row.lastSync)
        let expected = try Date("2026-11-27T12:00:00Z", strategy: .iso8601).addingTimeInterval(fraction)
        #expect(abs(date.timeIntervalSince(expected)) < 0.001)
        #expect(row.timing == nil)
    }

    @Test(arguments: [(MailAccountState.idle, String?.none), (.idle, "yesterday"), (.syncing, "")])
    func mailRowAdmitsAnUnavailableSyncTime(state: MailAccountState, value: String?) {
        let row = mailRow(mailStatus(state, lastSync: value))
        #expect(row.lastSync == nil)
        #expect(row.timing == "Last sync unavailable")
    }

    @Test
    func missingMailStatusIsStartingWithoutCounts() {
        let unobserved = mailRow(sample: nil)
        #expect(unobserved.title == "Starting")
        #expect(unobserved.timing == nil)
        let missing = mailRow(nil)
        #expect(missing.title == "Starting")
        #expect(missing.isProblem == false)
        #expect(missing.counts == nil)
        #expect(missing.timing == "Waiting for first sync this session")
    }

    @Test(arguments: [MailAccountState.offline, .authFailed, .error])
    func mailFailureShowsItsReasonOrAFallback(state: MailAccountState) {
        let reason = "The mail server timed out. Check your connection."
        #expect(mailRow(mailStatus(state, lastError: reason)).guidance == reason)
        let fallback = mailRow(mailStatus(state)).guidance
        #expect(fallback?.isEmpty == false)
        #expect(mailRow(mailStatus(state, lastError: "")).guidance == fallback)
    }

    @Test
    func throttledMailAccountIsNotCalledOffline() {
        let reason = "The provider is limiting requests. ABridge will retry automatically."
        let row = mailRow(mailStatus(.offline, lastError: reason))
        #expect(row.title == "Sync interrupted, retrying")
        #expect(row.guidance == reason)
        #expect(row.isProblem)
    }

    @Test(arguments: [MailAccountState.connecting, .syncing, .idle])
    func recoveredMailAccountHidesItsPreviousError(state: MailAccountState) {
        let row = mailRow(mailStatus(state, lastError: "The mail server timed out. Check your connection."))
        #expect(row.guidance == nil)
        #expect(row.isProblem == false)
    }

    @Test(arguments: [nil, MailAccountState.connecting, .syncing])
    func delayedMailProgressGetsAHintWithoutClaimingFailure(state: MailAccountState?) {
        let status = state.map { mailStatus($0, lastError: "Old failure") }
        let row = mailRow(sample: delayedMailSample(status))
        #expect(row.title == mailRow(status).title)
        #expect(row.isProblem)
        #expect(row.guidance == "No visible progress for 5 minutes. Check your connection.")
    }

    @Test(arguments: [
        (ServerRunState.starting, false, "Starting"),
        (.starting, true, "Pausing"),
        (.running, true, "Pausing"),
        (.stopped, false, "Server stopped"),
        (.stopped, true, "Paused"),
        (.error("private detail"), false, "Server error"),
        (.error("private detail"), true, "Server error"),
    ])
    func inactiveServerHidesStaleMailProgress(server: ServerRunState, paused: Bool, title: String) {
        let stale = MailSyncSample(status: mailStatus(.idle, lastError: "Old failure"), previous: nil, now: .now)
        let row = MailAccountStatusPresentation(
            sample: stale, server: server, paused: paused, issue: nil, needsPassword: true
        )
        #expect(row.title == title)
        #expect(row.isProblem == (title == "Server error"))
        #expect(row.counts == nil)
        #expect(row.lastSync == nil)
        #expect(row.timing == nil)
        #expect(row.guidance?.contains("private detail") != true)
        #expect(row.guidance?.contains("Old failure") != true)
    }

    @Test
    func stoppedOrFailedServerExplainsTheNextStep() {
        func guidance(_ server: ServerRunState, paused: Bool) -> String? {
            MailAccountStatusPresentation(
                sample: nil, server: server, paused: paused, issue: nil, needsPassword: false
            ).guidance
        }
        #expect(guidance(.stopped, paused: false)?.contains("Start") == true)
        #expect(guidance(.stopped, paused: true)?.contains("Resume") == true)
        #expect(guidance(.error("private detail"), paused: false)?.contains("Retry") == true)
        #expect(guidance(.error("private detail"), paused: true)
            == "Couldn't confirm the server stopped. Check MCP Server settings.")
    }

    @Test(arguments: [(false, "Starting"), (true, "Pausing")])
    func stalledServerTransitionPointsToServerSettings(paused: Bool, title: String) {
        let row = MailAccountStatusPresentation(
            sample: delayedMailSample(nil), server: .starting, paused: paused, issue: nil, needsPassword: false
        )
        #expect(row.title == title)
        #expect(row.isProblem)
        #expect(row.guidance
            == "No visible progress for 5 minutes. Check MCP Server settings. Restart ABridge if this continues.")
    }

    @Test(arguments: [
        (MailAccountInputError.invalidAddress,
         "This email address is invalid. Remove the account and add it again with the correct address."),
        (.duplicateAddress, "More than one account uses this address. Remove the duplicate account."),
        (.invalidAlias, MailAccountInputError.invalidAlias.message),
        (.duplicateAlias, MailAccountInputError.duplicateAlias.message),
        (.invalidSettings, MailAccountInputError.invalidSettings.message),
        (.requiresVerification, MailAccountInputError.requiresVerification.message),
    ])
    func savedAccountIssueOffersARepairThatWorks(issue: MailAccountInputError, guidance: String) {
        let row = MailAccountStatusPresentation(
            sample: nil, server: .running, paused: false, issue: issue, needsPassword: false
        )
        #expect(row.title == "Check account settings")
        #expect(row.isProblem)
        #expect(row.guidance == guidance)
    }

    @Test
    func mailRepairsTakePriorityOverStaleProgress() {
        let sample = MailSyncSample(status: mailStatus(.idle), previous: nil, now: .now)
        let invalid = MailAccountStatusPresentation(
            sample: sample, server: .error("private detail"), paused: true, issue: .invalidSettings, needsPassword: true
        )
        #expect(invalid.guidance == MailAccountInputError.invalidSettings.message)
        #expect(invalid.isProblem)
        #expect(invalid.counts == nil)
        let locked = MailAccountStatusPresentation(
            sample: sample, server: .running, paused: false, issue: nil, needsPassword: true
        )
        #expect(locked.title == "Password unavailable")
        #expect(locked.guidance?.contains("Keychain") == true)
        #expect(locked.isProblem)
        #expect(locked.counts == nil)
        #expect(locked.lastSync == nil)
    }

    private func mailStatus(
        _ state: MailAccountState, messages: UInt64 = 0, bodies: UInt64 = 0,
        lastSync: String? = "2026-11-27T12:00:00Z", lastError: String? = nil
    ) -> MailAccountStatus {
        MailAccountStatus(identifier: "jpark001", state: state, messageCount: messages, indexedCount: bodies,
                          lastSyncUtc: lastSync, lastError: lastError)
    }

    private func mailRow(_ status: MailAccountStatus?) -> MailAccountStatusPresentation {
        mailRow(sample: MailSyncSample(status: status, previous: nil, now: .now))
    }

    private func mailRow(sample: MailSyncSample?) -> MailAccountStatusPresentation {
        MailAccountStatusPresentation(sample: sample, server: .running, paused: false, issue: nil, needsPassword: false)
    }

    private func delayedMailSample(_ status: MailAccountStatus?) -> MailSyncSample {
        let start = SuspendingClock.now
        let first = MailSyncSample(status: status, previous: nil, now: start)
        return MailSyncSample(status: status, previous: first, now: start.advanced(by: .seconds(300)))
    }
}

private extension MockServerService {
    func reportUnavailableAccounts(_ identifiers: Set<String>) {
        unavailableMailAccountIDsResult = identifiers
    }
}
