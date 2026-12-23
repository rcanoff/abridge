@testable import ABridge
import Foundation
import Testing

@Suite("MailAccountsStore")
@MainActor
struct MailAccountsStoreTests {
    struct Harness {
        let suiteName: String
        let settings: AppSettings
        let defaults: UserDefaults
        let credentials: MockMailCredentialStore
        let core: MockMailCoreService
        let log: MailCallLog
        let feed: MailStatusFeed
        let store: MailAccountsStore

        func clean() {
            defaults.removePersistentDomain(forName: suiteName)
        }
    }

    func makeHarness(
        _ suiteName: String,
        statuses: [MailAccountStatus] = [],
        unavailable: Set<String> = [],
        revokeFails: Bool = false
    ) -> Harness {
        let (settings, defaults) = MailTestSupport.isolatedSettings(suiteName)
        let credentials = MockMailCredentialStore()
        let core = MockMailCoreService()
        let log = MailCallLog()
        credentials.log = log
        core.log = log
        let feed = MailStatusFeed(statuses: statuses, unavailable: unavailable)
        let store = MailAccountsStore(
            appSettings: settings,
            credentials: credentials,
            core: core,
            fetchStatuses: { feed.readStatuses() },
            fetchUnavailableAccountIDs: { await feed.readUnavailable() },
            removeMailAccess: { identifier in
                #expect(settings.mailAccounts.contains { $0.id == identifier })
                log.append("revoke:\(identifier)")
                if revokeFails { throw BotStoreError.saveFailed }
            },
            stopOnRevocationFailure: { log.append("stop") },
            applyAccountsChange: {
                let ids = settings.mailAccounts.map(\.identifier).joined(separator: ",")
                log.append("restart:[\(ids)]")
            }
        )
        return Harness(
            suiteName: suiteName, settings: settings, defaults: defaults, credentials: credentials,
            core: core, log: log, feed: feed, store: store
        )
    }

    @Test
    func addVerifiesThenSavesAccountAndSecrets() async throws {
        let harness = makeHarness("MailAccountsStoreTests.addSuccess")

        let review = try await harness.store.verifyAddition(
            MailTestSupport.iCloudDraft(),
            password: MailTestSupport.password
        )

        #expect(harness.settings.mailAccounts.isEmpty)
        #expect(harness.credentials.recordedEvents.isEmpty)
        #expect(harness.log.all.isEmpty)
        let failure = await harness.store.save(review)

        #expect(failure == nil)
        let account = try #require(harness.settings.mailAccounts.first)
        #expect(harness.settings.mailAccounts.count == 1)
        #expect(account.address == MailTestSupport.address)
        #expect(account.imapHost == "imap.mail.me.com")
        #expect(account.imapPort == 993)
        #expect(account.smtpHost == "smtp.mail.me.com")
        #expect(account.smtpPort == 587)
        #expect(account.smtpSecurity == .startTLS)
        #expect(account.username == MailTestSupport.address)
        #expect(!account.allowWrite)
        #expect(!account.allowSend)
        #expect(account.identifier.count == 8)

        let verified = try #require(harness.core.verifiedAccounts.first)
        #expect(verified.password == MailTestSupport.password)
        #expect(verified.databaseKey.count == 64)
        #expect(harness.credentials.storedPassword(for: account.identifier) == MailTestSupport.password)
        let key = try #require(harness.credentials.storedDatabaseKey(for: account.identifier))
        #expect(key.count == 64)
        #expect(harness.log.all == ["restart:[\(account.identifier)]"])
    }

    @Test(arguments: [
        ("auth_failed", "The server rejected the password."),
        ("network_unreachable", "Can't reach the mail server."),
        ("connect_timeout", "Can't reach the mail server."),
        ("tls_failed", "Can't make a secure connection to the server."),
        ("protocol_error", "Couldn't verify the account."),
    ])
    func addFailureByCodeSavesNothing(code: String, title: String) async {
        let harness = makeHarness("MailAccountsStoreTests.addFailure.\(code)")
        harness.core.verification = MailAccountVerification(ok: false, code: code, message: MailTestSupport.password)

        let failure = await #expect(throws: MailAccountFailure.self) {
            try await harness.store.verifyAddition(MailTestSupport.iCloudDraft(), password: MailTestSupport.password)
        }
        #expect(failure?.detail?.contains(MailTestSupport.password) != true)

        #expect(failure?.title == title)
        #expect(harness.settings.mailAccounts.isEmpty)
        #expect(harness.credentials.recordedEvents.isEmpty)
        #expect(harness.log.all.isEmpty)
        #expect(!harness.store.isVerifying)
    }

    @Test
    func addRejectsInvalidInputWithoutVerifying() async {
        let harness = makeHarness("MailAccountsStoreTests.addInvalid")

        await #expect(throws: MailAccountFailure(.missingPassword)) {
            try await harness.store.verifyAddition(MailTestSupport.iCloudDraft(), password: "")
        }
        await #expect(throws: MailAccountFailure(.invalidAddress)) {
            try await harness.store.verifyAddition(MailTestSupport.iCloudDraft(address: "jpark"), password: "pass")
        }
        var custom = MailTestSupport.iCloudDraft()
        custom.preset = .custom
        await #expect(throws: MailAccountFailure(.missingIMAPHost)) {
            try await harness.store.verifyAddition(custom, password: MailTestSupport.password)
        }
        #expect(harness.core.verifiedAccounts.isEmpty)
    }

    @Test
    func addRejectsDuplicateAddress() async {
        let harness = makeHarness("MailAccountsStoreTests.duplicate")
        harness.settings.mailAccounts = [MailTestSupport.account()]

        await #expect(throws: MailAccountFailure(.duplicateAddress)) {
            try await harness.store.verifyAddition(
                MailTestSupport.iCloudDraft(address: "JPark@Example.com"),
                password: MailTestSupport.password
            )
        }
        #expect(harness.settings.mailAccounts.count == 1)
    }

    @Test
    func addCustomAccountUsesEnteredServers() async throws {
        let harness = makeHarness("MailAccountsStoreTests.custom")
        var draft = MailTestSupport.iCloudDraft()
        draft.preset = .custom
        draft.imapHost = "imap.example.com"
        draft.imapPort = "993"
        draft.smtpHost = "smtp.example.com"
        draft.smtpPort = "465"
        draft.smtpSecurity = .implicitTLS
        draft.username = "jpark"

        let review = try await harness.store.verifyAddition(draft, password: MailTestSupport.password)
        let failure = await harness.store.save(review)

        #expect(failure == nil)
        let account = try #require(harness.settings.mailAccounts.first)
        #expect(account.imapHost == "imap.example.com")
        #expect(account.smtpPort == 465)
        #expect(account.smtpSecurity == .implicitTLS)
        #expect(account.username == "jpark")
        #expect(harness.core.verifiedAccounts.first?.smtpSecurity == .implicitTls)
    }

    @Test
    func persistedSettingsHoldNoSecrets() async throws {
        let harness = makeHarness("MailAccountsStoreTests.noSecrets")

        let review = try await harness.store.verifyAddition(
            MailTestSupport.iCloudDraft(),
            password: MailTestSupport.password
        )
        _ = await harness.store.save(review)
        let account = try #require(harness.settings.mailAccounts.first)
        let key = try #require(harness.credentials.storedDatabaseKey(for: account.identifier))

        let stored = try #require(harness.defaults.persistentDomain(forName: "MailAccountsStoreTests.noSecrets"))
        let dump = String(describing: stored)
            + stored.values.compactMap { ($0 as? Data).flatMap { String(data: $0, encoding: .utf8) } }.joined()
        #expect(dump.contains(MailTestSupport.address))
        #expect(!dump.contains(MailTestSupport.password))
        #expect(!dump.contains(key))

        let reloaded = AppSettings(defaults: harness.defaults)
        #expect(reloaded.mailAccounts == harness.settings.mailAccounts)
    }

    @Test
    func removeRestartsWithoutAccountBeforeDeletingSecretsAndData() async {
        let harness = makeHarness("MailAccountsStoreTests.remove")
        let kept = MailTestSupport.account(identifier: "rbrooks1", address: "rbrooks@example.com")
        let removed = MailTestSupport.account()
        harness.settings.mailAccounts = [kept, removed]

        await harness.store.removeAccount(removed)

        #expect(harness.settings.mailAccounts == [kept])
        #expect(harness.log.all == [
            "revoke:jpark001",
            "restart:[rbrooks1]",
            "delete-credentials:jpark001",
            "delete-data:jpark001",
        ])
        #expect(harness.store.lastError == nil)
    }

    @Test
    func removeReportsCleanupFailure() async {
        let harness = makeHarness("MailAccountsStoreTests.removeFailure")
        harness.settings.mailAccounts = [MailTestSupport.account()]
        harness.credentials.deleteError = KeychainError(message: "keychain delete failed (status -25300)")

        await harness.store.removeAccount(MailTestSupport.account())

        #expect(harness.settings.mailAccounts.isEmpty)
        #expect(harness.core.deletedAccountIdentifiers == ["jpark001"])
        #expect(harness.store.lastError?.contains("cleanup failed") == true)
    }
}

extension MailAccountsStoreTests {
    @Test
    func setIdentitySavesTrimmedLabelSenderNameAndAliasesAndRestarts() async throws {
        let harness = makeHarness("MailAccountsStoreTests.names")
        let account = MailTestSupport.account()
        harness.settings.mailAccounts = [account]
        try harness.credentials.savePassword(MailTestSupport.password, for: account.identifier)

        var draft = MailAccountDraft(account: account)
        draft.displayName = "  Work "
        draft.senderName = " Jordan Q Park\n"
        draft.aliases = [" jordan@park.example "]
        let review = try await harness.store.verifyEdit(draft, for: account, password: "")
        #expect(review.changesConnection == false)
        #expect(harness.core.verifiedAccounts.first?.password == MailTestSupport.password)
        #expect(harness.settings.mailAccounts == [account])
        #expect(harness.core.verifiedAccounts.first?.aliases == ["jordan@park.example"])
        #expect(await harness.store.save(review) == nil)
        let renamed = harness.settings.mailAccounts.first
        #expect(renamed?.displayName == "Work")
        #expect(renamed?.senderName == "Jordan Q Park")
        #expect(renamed?.aliases == ["jordan@park.example"])
        #expect(harness.log.all == ["restart:[jpark001]"])

        let updated = try #require(renamed)
        let unchanged = try await harness.store.verifyEdit(.init(account: updated), for: updated, password: "")
        #expect(await harness.store.save(unchanged) == nil)
        #expect(harness.log.all.count == 1)
        let saved = AppSettings(defaults: harness.defaults).mailAccounts.first
        #expect(saved?.senderName == "Jordan Q Park")
        #expect(saved?.aliases == ["jordan@park.example"])
    }

    @Test
    func changePasswordVerifiesBeforeSaving() async throws {
        let harness = makeHarness("MailAccountsStoreTests.changePassword")
        let account = MailTestSupport.account()
        harness.settings.mailAccounts = [account]
        try harness.credentials.savePassword("old-password", for: account.identifier)
        let key = try harness.credentials.loadOrCreateDatabaseKey(for: account.id)
        let draft = MailAccountDraft(account: account)

        harness.core.verification = MailAccountVerification(ok: false, code: "auth_failed", message: nil)
        let rejected = await #expect(throws: MailAccountFailure.self) {
            try await harness.store.verifyEdit(draft, for: account, password: "wrong-password")
        }
        #expect(rejected?.title == "The server rejected the password.")
        #expect(harness.credentials.storedPassword(for: account.identifier) == "old-password")
        #expect(harness.log.all.isEmpty)

        harness.core.verification = MailAccountVerification(ok: true, code: nil, message: nil)
        let review = try await harness.store.verifyEdit(draft, for: account, password: "new-password")
        #expect(review.changesConnection == false)
        #expect(harness.credentials.storedPassword(for: account.identifier) == "old-password")
        let accepted = await harness.store.save(review)
        #expect(accepted == nil)
        #expect(harness.credentials.storedPassword(for: account.identifier) == "new-password")
        #expect(harness.credentials.storedDatabaseKey(for: account.id) == key)
        #expect(harness.log.all == ["restart:[jpark001]"])
    }

    @Test
    func refreshObservesEachAccountWithoutAnyBotAccess() async {
        let syncing = MailStatusFeed.status(.syncing)
        let idle = MailStatusFeed.status(.idle, id: "rbrooks1", messages: 1, bodies: 1)
        let harness = makeHarness(
            "MailAccountsStoreTests.statuses", statuses: [MailStatusFeed.status(.connecting), idle, syncing]
        )
        defer { harness.clean() }
        let first = MailTestSupport.account()
        let second = MailTestSupport.account(identifier: "rbrooks1", address: "rbrooks@example.com")
        harness.settings.mailAccounts = [first, second]

        await harness.store.refreshStatuses(generation: 1)

        #expect(harness.store.sample(for: first, generation: 1)?.status == syncing)
        #expect(harness.store.sample(for: second, generation: 1)?.status == idle)
    }

    @Test
    func accountLeftOutByTheServerNeedsPasswordUntilItIsEnteredAgain() async throws {
        let harness = makeHarness("MailAccountsStoreTests.needsPassword", unavailable: ["jpark001"])
        let broken = MailTestSupport.account()
        let working = MailTestSupport.account(identifier: "rbrooks1", address: "rbrooks@example.com")
        harness.settings.mailAccounts = [broken, working]

        await harness.store.refreshStatuses(generation: 1)

        #expect(harness.store.needsPassword(broken))
        #expect(!harness.store.needsPassword(working))

        let review = try await harness.store.verifyEdit(
            .init(account: broken), for: broken, password: MailTestSupport.password
        )
        let failure = await harness.store.save(review)

        #expect(failure == nil)
        #expect(!harness.store.needsPassword(broken))
        #expect(harness.credentials.storedPassword(for: "jpark001") == MailTestSupport.password)
    }

    /// A refresh suspended after the server answered but before the store hears it.
    func heldRefresh(_ harness: Harness) throws -> Task<Void, Never> {
        harness.feed.holdsNextRead = true
        let refresh = Task.immediate { await harness.store.refreshStatuses(generation: 1) }
        try #require(harness.feed.held != nil)
        return refresh
    }

    @Test(arguments: [nil, .connecting, .syncing] as [MailAccountState?], [299, 300, 301])
    func unchangedProgressIsDelayedFromFiveAwakeMinutes(state: MailAccountState?, seconds: Int) {
        let start = SuspendingClock.now
        let first = MailSyncSample(status: state.map { MailStatusFeed.status($0) }, previous: nil, now: start)
        let later = MailSyncSample(status: first.status, previous: first, now: start + .seconds(seconds))
        #expect(first.isDelayed == false)
        #expect(later.isDelayed == (seconds >= 300))
    }

    @Test(arguments: [MailAccountState.idle, .offline, .authFailed, .error])
    func settledAccountIsNeverDelayed(state: MailAccountState) {
        let start = SuspendingClock.now
        let first = MailSyncSample(status: MailStatusFeed.status(state), previous: nil, now: start)
        let later = MailSyncSample(status: first.status, previous: first, now: start + .seconds(301))
        #expect(later.isDelayed == false)
    }
}

/// What the running server reports. Tests change it between refreshes and can suspend a read.
@MainActor
final class MailStatusFeed {
    var statuses: [MailAccountStatus]
    var unavailable: Set<String>
    var holdsNextRead = false
    private(set) var readCount = 0
    private(set) var held: CheckedContinuation<Void, Never>?

    init(statuses: [MailAccountStatus], unavailable: Set<String>) {
        self.statuses = statuses
        self.unavailable = unavailable
    }

    nonisolated static func status(
        _ state: MailAccountState, id: String = "jpark001", messages: UInt64 = 44250, bodies: UInt64 = 2948
    ) -> MailAccountStatus {
        MailAccountStatus(
            identifier: id, state: state, messageCount: messages, indexedCount: bodies, lastSyncUtc: nil, lastError: nil
        )
    }

    func readStatuses() -> [MailAccountStatus] {
        readCount += 1
        return statuses
    }

    /// A held read returns what the server reported when the read started.
    func readUnavailable() async -> Set<String> {
        let reported = unavailable
        if holdsNextRead {
            holdsNextRead = false
            await withCheckedContinuation { held = $0 }
        }
        return reported
    }

    func releaseRead() {
        held?.resume()
        held = nil
    }
}
