@testable import ABridge
import Foundation
import Testing

@Suite("Mail settings and capability gating")
@MainActor
struct MailSettingsTests {
    private let mailCapabilityIDs = ["mail.read", "mail.search", "mail.draft", "mail.send", "mail.edit", "mail.delete"]

    private func capabilities(_ settings: AppSettings) -> [String] {
        settings.serverEnabledMCPCapabilityIDs(
            remindersAuthorized: false,
            eventsAuthorized: false,
            contactsAuthorized: false,
            locationAuthorized: false
        )
    }

    @Test
    func mailCapabilitiesAreWithheldWithoutAccounts() {
        let (settings, _) = MailTestSupport.isolatedSettings("MailSettingsTests.noAccounts")
        settings.saveCapabilityIDs(Set(CapabilityCatalog.mailCapabilities.map(\.id)))

        #expect(settings.enabledMailCapabilityIDs.sorted() == mailCapabilityIDs.sorted())
        #expect(capabilities(settings) == ["diagnostics.read"])
    }

    @Test
    func mailCapabilitiesAreSentOnceAnAccountExists() {
        let (settings, _) = MailTestSupport.isolatedSettings("MailSettingsTests.withAccount")
        settings.saveCapabilityIDs(["mail-read", "mail-search"])
        settings.mailAccounts = [MailTestSupport.account()]

        #expect(capabilities(settings) == ["diagnostics.read", "mail.read", "mail.search"])
    }

    @Test
    func accountPermissionsAndEnabledToolsMustBothAllowEachAction() {
        let (settings, _) = MailTestSupport.isolatedSettings("MailSettingsTests.accountPermissions")
        var account = MailTestSupport.account()
        account.allowWrite = true
        account.allowSend = true
        settings.saveCapabilityIDs(["mail-read", "mail-draft"])
        var access = MailAccountAccess(account: account, enabled: settings.enabledMailCapabilityIDs)
        #expect(access.canChange)
        #expect(access.canSend == false)

        settings.saveCapabilityIDs(["mail-send"])
        access = MailAccountAccess(account: account, enabled: settings.enabledMailCapabilityIDs)
        #expect(access.canChange == false)
        #expect(access.canSend)
        account.allowSend = false
        access = MailAccountAccess(account: account, enabled: settings.enabledMailCapabilityIDs)
        #expect(access.canSend == false)
    }

    @Test
    func mailAccountsRoundTripThroughUserDefaults() {
        let (settings, defaults) = MailTestSupport.isolatedSettings("MailSettingsTests.roundTrip")
        var account = MailTestSupport.account()
        account.allowWrite = true
        settings.mailAccounts = [account]

        #expect(AppSettings(defaults: defaults).mailAccounts == [account])
    }

    @Test
    func accountSavedWithoutSenderNameDecodesWithItEmpty() throws {
        let (_, defaults) = MailTestSupport.isolatedSettings("MailSettingsTests.noSenderName")
        var account = MailTestSupport.account()
        account.senderName = "Jordan Q Park"
        let encoded = try JSONEncoder().encode([account])
        var objects = try #require(JSONSerialization.jsonObject(with: encoded) as? [[String: Any]])
        objects[0]["senderName"] = nil
        try defaults.set(JSONSerialization.data(withJSONObject: objects), forKey: "mailAccounts")

        let loaded = try #require(AppSettings(defaults: defaults).mailAccounts.first)
        #expect(loaded.senderName.isEmpty)
        #expect(loaded.displayName == "Jordan Park")
        #expect(loaded.address == MailTestSupport.address)
    }

    @Test
    func accountSavedWithoutAliasesDecodesWithThemEmpty() throws {
        let (_, defaults) = MailTestSupport.isolatedSettings("MailSettingsTests.noAliases")
        var account = MailTestSupport.account()
        account.aliases = ["jordan@park.example"]
        let encoded = try JSONEncoder().encode([account])
        var objects = try #require(JSONSerialization.jsonObject(with: encoded) as? [[String: Any]])
        objects[0]["aliases"] = nil
        try defaults.set(JSONSerialization.data(withJSONObject: objects), forKey: "mailAccounts")

        let loaded = try #require(AppSettings(defaults: defaults).mailAccounts.first)
        #expect(loaded.aliases.isEmpty)
        #expect(loaded.address == MailTestSupport.address)
    }

    @Test
    func aliasesRoundTripThroughUserDefaults() {
        let (settings, defaults) = MailTestSupport.isolatedSettings("MailSettingsTests.aliases")
        var account = MailTestSupport.account()
        account.aliases = ["jordan@park.example"]
        settings.mailAccounts = [account]

        #expect(AppSettings(defaults: defaults).mailAccounts.first?.aliases == ["jordan@park.example"])
    }

    @Test
    func applyMailAccountsChangeRestartsWithAccounts() async {
        let (settings, _) = MailTestSupport.isolatedSettings("MailSettingsTests.restart")
        settings.mcpEnabled = true
        settings.saveCapabilityIDs(["mail-read"])
        settings.mailAccounts = [MailTestSupport.account()]
        let mock = MockServerService()
        let serverStore = ServerStore(serverService: mock)
        let settingsStore = TestStores.settingsStore(appSettings: settings, serverStore: serverStore)

        await settingsStore.applyMailAccountsChange()

        #expect(await mock.startCallCount == 1)
        #expect(await mock.lastMailAccounts == [MailTestSupport.account()])
        #expect(await mock.lastEnabledCapabilities?.contains("mail.read") == true)
    }

    @Test
    func applyMailAccountsChangeDoesNothingWhileMCPIsOff() async {
        let (settings, _) = MailTestSupport.isolatedSettings("MailSettingsTests.off")
        settings.mailAccounts = [MailTestSupport.account()]
        let mock = MockServerService()
        let settingsStore = TestStores.settingsStore(
            appSettings: settings,
            serverStore: ServerStore(serverService: mock)
        )

        await settingsStore.applyMailAccountsChange()

        #expect(await mock.startCallCount == 0)
    }

    @Test
    func mailToggleAppliesWithoutOSAccess() {
        let (settings, _) = MailTestSupport.isolatedSettings("MailSettingsTests.toggle")
        let permissions = PermissionsStore(appSettings: settings)
        let denied = ApplePermissionAuthorization(
            remindersAuthorized: false,
            eventsAuthorized: false,
            contactsAuthorized: false,
            locationAuthorized: false
        )

        #expect(permissions.shouldApplySavedCapabilitiesAfterToggle(
            enabling: true,
            capabilityID: "mail-send",
            authorization: denied
        ))
        #expect(permissions.shippedCapabilityIDs(for: .mail).count == 6)
    }

    @Test
    func identifiersAreEightLowercaseAlphanumericsAndUnique() {
        var generator = SeededGenerator(seed: 7)
        let first = MailAccountIdentifier.make(excluding: [], using: &generator)
        var repeatGenerator = SeededGenerator(seed: 7)
        let second = MailAccountIdentifier.make(excluding: [first], using: &repeatGenerator)

        let allowed = Set("abcdefghijklmnopqrstuvwxyz0123456789")
        #expect(first.count == 8)
        #expect(first.allSatisfy { allowed.contains($0) })
        #expect(second != first)
        #expect(second.count == 8)
    }
}

/// Deterministic generator (SplitMix64) so identifier collisions can be forced.
struct SeededGenerator: RandomNumberGenerator {
    private var state: UInt64

    init(seed: UInt64) {
        state = seed
    }

    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var value = state
        value = (value ^ (value >> 30)) &* 0xBF58_476D_1CE4_E5B9
        value = (value ^ (value >> 27)) &* 0x94D0_49BB_1331_11EB
        return value ^ (value >> 31)
    }
}
