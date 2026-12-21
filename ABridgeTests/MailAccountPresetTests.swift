@testable import ABridge
import Foundation
import Testing

@Suite("Mail account presets")
@MainActor
struct MailAccountPresetTests {
    @Test
    func presetsAreListedICloudGmailCustom() {
        #expect(MailAccountPreset.allCases == [.iCloud, .gmail, .custom])
        #expect(MailAccountPreset.allCases.map(\.title) == ["iCloud", "Gmail", "Other (IMAP)"])
    }

    @Test(arguments: ["jpark@gmail.com", "jpark@example.com"])
    func gmailDraftUsesGoogleServersAndTheAddressAsUserName(address: String) throws {
        var draft = MailTestSupport.iCloudDraft(address: address)
        draft.preset = .gmail

        let account = try draft.account(identifier: "jpark001").get()

        #expect(account.imapHost == "imap.gmail.com")
        #expect(account.imapPort == 993)
        #expect(account.smtpHost == "smtp.gmail.com")
        #expect(account.smtpPort == 587)
        #expect(account.smtpSecurity == .startTLS)
        #expect(account.username == address)
        #expect(!account.allowWrite)
        #expect(!account.allowSend)
    }

    @Test(arguments: [MailAccountPreset.iCloud, .custom])
    func draftCarriesTrimmedLabelAndSenderName(preset: MailAccountPreset) throws {
        var draft = MailTestSupport.iCloudDraft()
        draft.preset = preset
        draft.imapHost = "imap.example.com"
        draft.smtpHost = "smtp.example.com"
        draft.displayName = "  Work "
        draft.senderName = " Jordan Q Park\n"

        let account = try draft.account(identifier: "jpark001").get()

        #expect(account.displayName == "Work")
        #expect(account.senderName == "Jordan Q Park")
        #expect(account.config(password: "x", databaseKey: "y").senderName == "Jordan Q Park")
    }

    @Test(arguments: [MailAccountPreset.iCloud, .custom])
    func draftCarriesNormalizedAliases(preset: MailAccountPreset) throws {
        var draft = MailTestSupport.iCloudDraft()
        draft.preset = preset
        draft.imapHost = "imap.example.com"
        draft.smtpHost = "smtp.example.com"
        draft.aliases = [" jordan@park.example\n"]

        let account = try draft.account(identifier: "jpark001").get()

        #expect(account.aliases == ["jordan@park.example"])
        #expect(account.config(password: "x", databaseKey: "y").aliases == ["jordan@park.example"])
    }

    @Test(arguments: [
        ["team"], ["  "], ["JPARK@example.com"], ["team@example.com", " TEAM@example.com "],
    ])
    func draftRejectsBadAliasesInsteadOfSilentlyDroppingThem(aliases: [String]) {
        var draft = MailTestSupport.iCloudDraft()
        draft.aliases = aliases
        #expect(throws: MailAccountInputError.self) { try draft.account(identifier: "jpark001").get() }
    }

    @Test
    func gmailExplanationMentionsAppPasswordsTwoStepAndWorkspace() throws {
        let help = MailAccountPreset.gmail.passwordHelp
        #expect(help.contains("app password"))
        #expect(help.contains("2-Step Verification"))
        #expect(help.contains("Workspace"))
        let link = try #require(MailAccountPreset.gmail.passwordHelpLink)
        #expect(link.url.absoluteString == "https://myaccount.google.com/apppasswords")
        #expect(MailAccountPreset.iCloud.passwordHelpLink?.url.absoluteString == "https://account.apple.com")
        #expect(MailAccountPreset.custom.passwordHelpLink == nil)
    }

    @Test
    func rejectedPasswordOnGmailPointsToTheAppPassword() {
        let failure = MailAccountFailure(verificationCode: "auth_failed", preset: .gmail)

        #expect(failure.title == "The server rejected the password.")
        #expect(failure.detail?.contains("Google app password") == true)
        #expect(failure.detail?.contains("not your Google Account password") == true)
    }

    private var failureForGmail: MailAccountFailure {
        MailAccountFailure(verificationCode: "auth_failed", preset: .gmail)
    }

    @Test
    func addingAGmailAccountReportsGmailWording() async {
        let (settings, _) = MailTestSupport.isolatedSettings("MailAccountPresetTests.gmailFailure")
        let core = MockMailCoreService()
        core.verification = MailAccountVerification(ok: false, code: "auth_failed", message: nil)
        let server = ServerStore(serverService: MockServerService())
        let store = MailAccountsStore(
            appSettings: settings,
            settingsStore: TestStores.settingsStore(appSettings: settings, serverStore: server),
            serverStore: server,
            credentials: MockMailCredentialStore(),
            core: core
        )
        var draft = MailTestSupport.iCloudDraft(address: "jpark@gmail.com")
        draft.preset = .gmail

        await #expect(throws: failureForGmail) {
            try await store.verifyAddition(draft, password: MailTestSupport.password)
        }
        #expect(core.verifiedAccounts.first?.imapHost == "imap.gmail.com")
        #expect(settings.mailAccounts.isEmpty)
    }

    @Test
    func customLoginOnPresetServersRoundTripsWithoutChangingTheConnection() throws {
        var custom = MailTestSupport.account()
        custom.imapHost = "imap.gmail.com"
        custom.smtpHost = "smtp.gmail.com"
        custom.username = "jpark"

        let draft = MailAccountDraft(account: custom)
        #expect(draft.preset == .custom)
        #expect(draft.changesConnection(from: custom) == false)
        #expect(try draft.account(identifier: custom.id).get() == custom)
        #expect(MailAccountPreset.matching(MailTestSupport.account()) == .iCloud)
    }

    @Test
    func customPortsAndSecurityAreNotReplacedByPresetDefaults() throws {
        var custom = MailTestSupport.account()
        custom.smtpPort = 465
        custom.smtpSecurity = .implicitTLS
        let draft = MailAccountDraft(account: custom)
        #expect(draft.preset == .custom)
        #expect(draft.username.isEmpty)
        #expect(draft.changesConnection(from: custom) == false)
        #expect(try draft.account(identifier: custom.id).get() == custom)
    }

    @Test
    func equivalentCustomSettingsDoNotRequireNewAccess() {
        let original = MailTestSupport.account()
        var draft = MailAccountDraft(account: original)
        draft.preset = .custom
        draft.username = " \(original.address) "
        draft.smtpPort = " 587 "
        draft.imapHost = " \(original.imapHost) "
        draft.aliases = ["unresolved"]
        #expect(draft.changesConnection(from: original) == false)
    }
}
