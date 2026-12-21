@testable import ABridge
import Foundation
import Testing

@Suite("Server launch config for mail")
struct ServerLaunchConfigTests {
    private func signature(
        accounts: [MailAccount],
        configs: [MailAccountConfig],
        fingerprinter: MailSecretsFingerprinter
    ) -> ServerLaunchSignature {
        ServerLaunchSignature(
            host: "127.0.0.1",
            port: 3020,
            bearerToken: "token",
            capabilities: ["diagnostics.read", "mail.read"],
            mailAccounts: accounts,
            mailSecretsFingerprint: fingerprinter.fingerprint(configs)
        )
    }

    @Test
    func mailAccountConfigsReadSecretsFromTheCredentialStore() throws {
        let credentials = MockMailCredentialStore()
        try credentials.savePassword(MailTestSupport.password, for: "jpark001")
        var account = MailTestSupport.account()
        account.allowSend = true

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
        #expect(config.allowSend)
        #expect(!config.allowWrite)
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
    func mailCapabilitiesAreDroppedOnlyWhenNoAccountIsUsable() {
        let requested = ["diagnostics.read", "eventkit.reminders.read", "mail.read", "mail.send"]

        #expect(ServerLaunchConfig.capabilities(requested, usableMailAccounts: 1) == requested)
        #expect(
            ServerLaunchConfig.capabilities(requested, usableMailAccounts: 0)
                == ["diagnostics.read", "eventkit.reminders.read"]
        )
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
        #expect(config.enabledCapabilities == ["diagnostics.read", "mail.read"])
        #expect(config.mailAccounts == configs)
        #expect(config.mailDataDir == "/tmp/ABridgeTests/Mail")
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
        toggled.allowWrite = true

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
