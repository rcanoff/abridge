@testable import ABridge
import Foundation
import Testing

@Suite("Server launch config for mail")
struct ServerLaunchConfigTests {
    private func signature(
        accounts: [MailAccount],
        configs: [MailAccountConfig],
        fingerprinter: MailSecretsFingerprinter,
        bots: [BotAccess] = [BotAccess(
            botId: "test", bearerToken: "token", toolNames: ["mail_list_accounts"],
            reminderListIds: nil, calendarIds: nil, mailAccountTools: ["jpark001": ["mail_list_accounts"]]
        )]
    ) -> ServerLaunchSignature {
        ServerLaunchSignature(
            host: "127.0.0.1",
            port: 3020,
            bots: bots,
            mailAccounts: accounts,
            mailSecretsFingerprint: fingerprinter.fingerprint(configs)
        )
    }

    @Test
    func mailAccountConfigsReadSecretsFromTheCredentialStore() throws {
        let credentials = MockMailCredentialStore()
        try credentials.savePassword(MailTestSupport.password, for: "jpark001")
        let account = MailTestSupport.account()

        let launch = ServerLaunchConfig.mailLaunchAccounts(for: [account], credentials: credentials)
        let configs = launch.configs
        #expect(launch.unavailableIdentifiers.isEmpty)

        let config = try #require(configs.first)
        #expect(config.identifier == "jpark001")
        #expect(config.address == MailTestSupport.address)
        #expect(config.password == MailTestSupport.password)
        #expect(config.databaseKey == credentials.storedDatabaseKey(for: "jpark001"))
        #expect(config.databaseKey.count == 64)
        #expect(config.smtpSecurity == .startTls)
    }

    @Test
    func accountWithMissingPasswordIsLeftOutAndOthersKeepWorking() throws {
        let credentials = MockMailCredentialStore()
        try credentials.savePassword(MailTestSupport.password, for: "rbrooks1")
        let broken = MailTestSupport.account()
        let working = MailTestSupport.account(identifier: "rbrooks1", address: "rbrooks@example.com")

        let launch = ServerLaunchConfig.mailLaunchAccounts(for: [broken, working], credentials: credentials)

        #expect(launch.configs.map(\.identifier) == ["rbrooks1"])
        #expect(launch.unavailableIdentifiers == ["jpark001"])
    }

    @Test
    func invalidSavedAccountsCannotBlockOrClaimAnotherMailbox() throws {
        let credentials = MockMailCredentialStore()
        let working = MailTestSupport.account()
        var collision = MailTestSupport.account(identifier: "rbrooks1", address: "rbrooks@example.com")
        collision.aliases = [" JPARK@EXAMPLE.COM "]
        var broken = MailTestSupport.account(identifier: "broken01", address: "broken@example.com")
        broken.aliases = ["team", "desk@example.com"]
        var badHost = MailTestSupport.account(identifier: "broken02", address: "badhost@example.com")
        badHost.smtpHost = "mail .example.com"
        var desk = MailTestSupport.account(identifier: "desk0001", address: "desk@example.com")
        desk.aliases = ["Desk+Billing@example.com"]
        let saved = [collision, broken, badHost, working, desk]
        for account in saved {
            try credentials.savePassword(MailTestSupport.password, for: account.identifier)
        }

        let launch = ServerLaunchConfig.mailLaunchAccounts(for: saved, credentials: credentials)

        #expect(launch.configs.map(\.identifier) == ["jpark001", "desk0001"])
        #expect(launch.configs.last?.aliases == ["Desk+Billing@example.com"])
        #expect(launch.unavailableIdentifiers == ["rbrooks1", "broken01", "broken02"])
        #expect(credentials.storedDatabaseKey(for: "rbrooks1") == nil)
        #expect(credentials.storedDatabaseKey(for: "broken01") == nil)
    }

    @Test
    func ambiguousAliasesNeverSelectAnArbitrarySender() throws {
        let credentials = MockMailCredentialStore()
        var first = MailTestSupport.account()
        first.aliases = ["billing@example.com"]
        var second = MailTestSupport.account(identifier: "rbrooks1", address: "rbrooks@example.com")
        second.aliases = ["BILLING@example.com"]
        for account in [first, second] {
            try credentials.savePassword(MailTestSupport.password, for: account.identifier)
        }

        let launch = ServerLaunchConfig.mailLaunchAccounts(for: [first, second], credentials: credentials)

        #expect(launch.configs.isEmpty)
        #expect(launch.unavailableIdentifiers == ["jpark001", "rbrooks1"])
    }

    @Test
    func accountWhoseKeychainReadFailsIsLeftOut() throws {
        let credentials = MockMailCredentialStore()
        try credentials.savePassword(MailTestSupport.password, for: "jpark001")
        credentials.readError = KeychainError(message: "keychain read failed (status -25293)")

        let launch = ServerLaunchConfig.mailLaunchAccounts(for: [MailTestSupport.account()], credentials: credentials)

        #expect(launch.configs.isEmpty)
        #expect(launch.unavailableIdentifiers == ["jpark001"])
    }

    @Test
    func unavailableMailNeverProvidesToolsToABotOrTheCapabilityUnion() throws {
        let credentials = MockMailCredentialStore()
        try credentials.savePassword(MailTestSupport.password, for: "jpark001")
        let unavailable = MailTestSupport.account(identifier: "missing1", address: "missing@example.com")
        let accounts = [MailTestSupport.account(), unavailable]
        let launch = ServerLaunchConfig.mailLaunchAccounts(for: accounts, credentials: credentials)
        let tools = ["mapkit_search_places", "mail_list_accounts", "mail_create_draft", "mail_send_message"]
        let scoped = BotAccess(
            botId: "first", bearerToken: "first", toolNames: tools, reminderListIds: nil, calendarIds: nil,
            mailAccountTools: ["missing1": ["mail_list_accounts", "mail_create_draft", "mail_send_message"]]
        )
        var all = scoped
        all.botId = "second"
        all.bearerToken = "second"
        all.mailAccountTools["jpark001"] = ["mail_list_accounts"]

        let bots = launch.restrictingMail(in: [scoped, all])
        #expect(bots.first?.toolNames == ["mapkit_search_places"])
        #expect(bots.first?.mailAccountTools == [:])
        #expect(bots.last?.mailAccountTools == ["jpark001": ["mail_list_accounts"]])
        #expect(bots.last?.toolNames == ["mapkit_search_places", "mail_list_accounts"])
        #expect(BotPolicy.capabilities(for: bots).sorted() == ["mail.read", "mapkit.search"])

        let empty = ServerLaunchConfig.mailLaunchAccounts(for: [unavailable], credentials: credentials)
        #expect(empty.restrictingMail(in: [all]).first?.toolNames == ["mapkit_search_places"])
    }

    @Test
    func serverConfigCarriesMailProviderAccountsAndDataDirectory() throws {
        let credentials = MockMailCredentialStore()
        try credentials.savePassword(MailTestSupport.password, for: "jpark001")
        let accounts = [MailTestSupport.account()]
        let configs = ServerLaunchConfig.mailLaunchAccounts(for: accounts, credentials: credentials).configs

        let config = ServerLaunchConfig.makeServerConfig(
            signature: signature(accounts: accounts, configs: configs, fingerprinter: MailSecretsFingerprinter()),
            appVersion: "1.0",
            mailAccounts: configs,
            mailDataDir: "/tmp/ABridgeTests/Mail"
        )

        #expect(config.enabledProviders.contains(ProviderConfig(name: "mail", enabled: true)))
        #expect(config.enabledCapabilities == ["mail.read"])
        let bot = try #require(config.bots.first)
        #expect(bot.botId == "test")
        #expect(bot.bearerToken == "token")
        #expect(bot.toolNames == ["mail_list_accounts"])
        #expect(bot.mailAccountTools == ["jpark001": ["mail_list_accounts"]])
        #expect(config.mailAccounts == configs)
        #expect(config.mailDataDir == "/tmp/ABridgeTests/Mail")
    }

    @Test
    func scopedOperationsDetermineRuntimeGuardsAndRestartEvenWithIdenticalToolNames() throws {
        let credentials = MockMailCredentialStore()
        let writer = MailTestSupport.account()
        let sender = MailTestSupport.account(identifier: "sender01", address: "sender@example.com")
        var reader = MailTestSupport.account(identifier: "reader01", address: "reader@example.com")
        reader.allowWrite = true
        reader.allowSend = true
        let accounts = [writer, sender, reader]
        for account in accounts {
            try credentials.savePassword(MailTestSupport.password, for: account.id)
        }
        let launch = ServerLaunchConfig.mailLaunchAccounts(for: accounts, credentials: credentials)
        let fingerprint = MailSecretsFingerprinter()
        var bot = BotAccess(
            botId: "first", bearerToken: "first", toolNames: ["mail_create_draft", "mail_send_draft"],
            reminderListIds: nil, calendarIds: nil,
            mailAccountTools: [writer.id: ["mail_create_draft"], sender.id: ["mail_send_draft"]]
        )
        let other = BotAccess(
            botId: "second", bearerToken: "second", toolNames: ["mail_get_message"],
            reminderListIds: nil, calendarIds: nil, mailAccountTools: [reader.id: ["mail_get_message"]]
        )
        let first = signature(
            accounts: accounts, configs: launch.configs, fingerprinter: fingerprint, bots: [bot, other]
        )
        let config = ServerLaunchConfig.makeServerConfig(
            signature: first, appVersion: "1.0", mailAccounts: launch.configs, mailDataDir: "/tmp/ABridgeTests/Mail"
        )
        #expect(config.mailAccounts.map(\.allowWrite) == [true, false, false])
        #expect(config.mailAccounts.map(\.allowSend) == [false, true, false])
        bot.mailAccountTools = [sender.id: ["mail_create_draft"], writer.id: ["mail_send_draft"]]
        let next = signature(
            accounts: accounts, configs: launch.configs, fingerprinter: fingerprint, bots: [bot, other]
        )
        #expect(first != next)
    }

    @Test
    func passwordChangeChangesTheSignatureButSameSecretsDoNot() throws {
        let credentials = MockMailCredentialStore()
        let fingerprinter = MailSecretsFingerprinter()
        let accounts = [MailTestSupport.account()]
        try credentials.savePassword("first-password", for: "jpark001")
        let first = ServerLaunchConfig.mailLaunchAccounts(for: accounts, credentials: credentials).configs
        let again = ServerLaunchConfig.mailLaunchAccounts(for: accounts, credentials: credentials).configs
        try credentials.savePassword("second-password", for: "jpark001")
        let changed = ServerLaunchConfig.mailLaunchAccounts(for: accounts, credentials: credentials).configs

        let base = signature(accounts: accounts, configs: first, fingerprinter: fingerprinter)
        #expect(base == signature(accounts: accounts, configs: again, fingerprinter: fingerprinter))
        #expect(base != signature(accounts: accounts, configs: changed, fingerprinter: fingerprinter))
        #expect(!base.mailSecretsFingerprint.isEmpty)
        let fingerprintText = String(describing: base)
        #expect(!fingerprintText.contains("first-password"))
    }

    @Test
    func accountSettingChangeChangesTheSignature() {
        let fingerprinter = MailSecretsFingerprinter()
        var toggled = MailTestSupport.account()
        toggled.displayName = "Work"

        #expect(
            signature(accounts: [MailTestSupport.account()], configs: [], fingerprinter: fingerprinter)
                != signature(accounts: [toggled], configs: [], fingerprinter: fingerprinter)
        )
    }

    @Test
    func storageFailedHasAUserMessage() {
        #expect(ServerService.userMessage(for: .StorageFailed(message: "disk full")) == "Mail storage error: disk full")
    }

    @Test
    func mailDataDirectoryIsScopedByBundleIdentifier() {
        let release = MailDataDirectory.url(bundleIdentifier: "io.github.rcanoff.ABridge")
        let debug = MailDataDirectory.url(bundleIdentifier: "io.github.rcanoff.ABridge.debug")

        #expect(release.path(percentEncoded: false).hasSuffix("Application Support/io.github.rcanoff.ABridge/Mail/"))
        #expect(release != debug)
        #expect(release.path(percentEncoded: false).hasPrefix("/"))
    }

    @Test
    func messagesProviderIsRegistered() {
        #expect(ServerLaunchConfig.enabledProviders.contains(ProviderConfig(name: "messages", enabled: true)))
    }
}

@Suite("Mail credential store")
struct MailCredentialStoreTests {
    @Test
    func databaseKeyIsCreatedOnceAs64HexCharacters() throws {
        let store = MockMailCredentialStore()

        let key = try store.loadOrCreateDatabaseKey(for: "jpark001")
        let again = try store.loadOrCreateDatabaseKey(for: "jpark001")
        let other = try store.loadOrCreateDatabaseKey(for: "rbrooks1")

        #expect(key.count == 64)
        #expect(key.allSatisfy { $0.isHexDigit })
        #expect(key == again)
        #expect(key != other)
    }

    @Test
    func deleteRemovesPasswordAndKey() throws {
        let store = MockMailCredentialStore()
        try store.savePassword(MailTestSupport.password, for: "jpark001")
        _ = try store.loadOrCreateDatabaseKey(for: "jpark001")

        try store.deleteCredentials(for: "jpark001")

        #expect(try store.password(for: "jpark001") == nil)
        #expect(store.storedDatabaseKey(for: "jpark001") == nil)
    }

    @Test
    func generatedKeysAreRandom() throws {
        let keys = try Set((0 ..< 8).map { _ in try MailDatabaseKey.generate() })
        #expect(keys.count == 8)
    }

    @Test
    func keychainServiceNamesAreScopedByBundleIdentifier() {
        #expect(
            MailKeychainServiceName.password(bundleIdentifier: "io.github.rcanoff.ABridge")
                == "io.github.rcanoff.ABridge.mail-password"
        )
        #expect(
            MailKeychainServiceName.databaseKey(bundleIdentifier: "io.github.rcanoff.ABridge.debug")
                == "io.github.rcanoff.ABridge.debug.mail-database-key"
        )
    }
}
