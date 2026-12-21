@testable import ABridge
import Foundation
import Testing

@Suite("ProviderPermissionPresentation")
struct ProviderPermissionPresentationTests {
    @Test(arguments: [AutomationStatus.denied, .unknown, .notDetermined, .granted])
    @MainActor
    func messagesReportsReadingSeparatelyFromSending(automation: AutomationStatus) throws {
        let suite = "ProviderPermissionPresentation.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let settings = AppSettings(defaults: defaults)
        settings.experimentalFeaturesEnabled = true
        settings.saveCapabilityIDs(["messages-read", "messages-send"])
        let permissions = PermissionsStore(appSettings: settings)
        let sharing = CalendarSharingStore(defaults: defaults) { _ in [] }
        let disk = MockFullDiskAccessService()
        disk.status = .granted
        let messages = MockAutomationService()
        messages.status = automation
        let app = TestStores.appStore(fullDiskAccessService: disk, messagesAutomationService: messages)
        app.refreshMessagesStatus()

        let summary = permissions.summary(for: .messages, appStore: app, calendarSharingStore: sharing)
        #expect(summary.availableCount == (automation == .granted ? 2 : 1))
        #expect((summary.issue == nil) == (automation == .granted))
        #expect(OSAccessGrantSnapshot(from: app).messagesAutomationAllowsWrite == (automation == .granted))
        disk.status = .notGranted
        app.refreshMessagesStatus()
        let blocked = permissions.summary(for: .messages, appStore: app, calendarSharingStore: sharing)
        #expect(blocked.availableCount == 0)
        #expect(blocked.issue != nil)
    }

    @Test
    @MainActor
    func mailAvailabilityRequiresBothAccountAndSelectedTool() {
        let (settings, defaults) = MailTestSupport.isolatedSettings("ProviderPermissionPresentation.mail")
        let permissions = PermissionsStore(appSettings: settings)
        let app = TestStores.appStore()
        let sharing = CalendarSharingStore(defaults: defaults) { _ in [] }
        permissions.setChecked(true, for: "mail-send")
        permissions.setChecked(true, for: "mail-read")
        func summary() -> ProviderPermissionSummary {
            permissions.summary(for: .mail, appStore: app, calendarSharingStore: sharing)
        }
        #expect(summary().availableCount == 0)
        settings.mailAccounts = [MailTestSupport.account()]
        settings.mailAccounts[0].allowWrite = true
        #expect(summary().availableCount == 1)
        settings.mailAccounts[0].allowSend = true
        #expect(summary().availableCount == 2)
    }

    @Test
    @MainActor
    func invalidOrUnavailableMailAccountsCannotSupplyPermissionToSend() async {
        let (settings, defaults) = MailTestSupport.isolatedSettings("ProviderPermissionPresentation.excludedMail")
        let service = MockServerService()
        let server = ServerStore(serverService: service)
        let permissions = PermissionsStore(appSettings: settings, serverStore: server)
        let app = TestStores.appStore()
        let sharing = CalendarSharingStore(defaults: defaults) { _ in [] }
        func summary() -> ProviderPermissionSummary {
            permissions.summary(for: .mail, appStore: app, calendarSharingStore: sharing)
        }
        settings.saveCapabilityIDs(["mail-read", "mail-send", "mail-draft"])
        var invalid = MailTestSupport.account(identifier: "jpark002", address: "broken@example.com")
        invalid.aliases = ["not-an-address"]
        invalid.allowSend = true
        var unavailable = MailTestSupport.account(identifier: "jpark003", address: "other@example.com")
        unavailable.allowWrite = true
        settings.mailAccounts = [invalid, unavailable]
        await service.reportUnavailableAccounts([unavailable.identifier])
        await server.startServer(port: 3020, enabledCapabilities: [], mailAccounts: settings.mailAccounts)
        #expect(summary().availableCount == 0)
        #expect(summary().issue?.contains("Repair") == true)
        #expect(summary().scope == nil)
        settings.mailAccounts.append(MailTestSupport.account())
        #expect(summary().availableCount == 1)
        #expect(summary().scope == "1 account")
        await service.reportUnavailableAccounts([])
        await server.restartServer(port: 3020, enabledCapabilities: [], mailAccounts: settings.mailAccounts)
        #expect(summary().availableCount == 2)
        settings.mailAccounts[0].aliases = []
        #expect(summary().availableCount == 3)
        #expect(summary().issue == nil)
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
        #expect(ProviderPermissionKind.messages.accessSummary?.contains("Automation") == true)
        #expect(ProviderPermissionKind.mail.accessSummary == nil)
    }

    @Test
    func mailProviderNeedsNoOSAccess() {
        #expect(ProviderPermissionKind.mail.title == "Mail")
        #expect(ProviderPermissionKind.mail.id == "mail")
        #expect(!ProviderPermissionKind.mail.needsOSAccess)
        #expect(ProviderPermissionKind.mail.calendarSharingKind == nil)
        #expect(SettingsTab.mail.title == "Mail")
        #expect(SettingsDesign.symbol(for: .mail) == "envelope")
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

    @Test
    func enableStateOffOnMixed() {
        #expect(ProviderEnableState.compute(checked: 0, checkedDefaultOn: 0, totalDefaultOn: 5) == .off)
        #expect(ProviderEnableState.compute(checked: 5, checkedDefaultOn: 5, totalDefaultOn: 5) == .on)
        #expect(ProviderEnableState.compute(checked: 2, checkedDefaultOn: 2, totalDefaultOn: 5) == .mixed)
    }

    @Test
    func enableStateIgnoresUncheckedOptInCapabilities() {
        // Read and Search checked, Send (opt-in) not: the switch still reads on.
        #expect(ProviderEnableState.compute(checked: 2, checkedDefaultOn: 2, totalDefaultOn: 2) == .on)
        // Only the opt-in capability checked: some tools are on, but not what the switch turns on.
        #expect(ProviderEnableState.compute(checked: 1, checkedDefaultOn: 0, totalDefaultOn: 2) == .mixed)
        #expect(ProviderEnableState.compute(checked: 0, checkedDefaultOn: 0, totalDefaultOn: 0) == .off)
    }
}

private extension MockServerService {
    func reportUnavailableAccounts(_ identifiers: Set<String>) {
        unavailableMailAccountIDsResult = identifiers
    }
}
