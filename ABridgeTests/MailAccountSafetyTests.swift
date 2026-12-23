@testable import ABridge
import Foundation
import Testing

extension MailAccountsStoreTests {
    @Test(arguments: [
        ("bad", "not-an-address", MailAccountInputError.invalidAlias),
        ("dots", "desk@example..com", .invalidAlias),
        ("primary", " RBROOKS@example.com ", .duplicateAlias),
        ("alias", " Desk@example.com ", .duplicateAlias),
    ])
    func addAndEditRejectInvalidAliasesBeforeVerification(
        name: String, alias: String, expected: MailAccountInputError
    ) async {
        let harness = makeHarness("MailAccountsStoreTests.alias.\(name)")
        var existing = MailTestSupport.account(identifier: "rbrooks1", address: "rbrooks@example.com")
        existing.aliases = ["desk@example.com"]
        harness.settings.mailAccounts = [existing]
        var draft = MailTestSupport.iCloudDraft()
        draft.aliases = [alias]
        await #expect(throws: MailAccountFailure(expected)) {
            try await harness.store.verifyAddition(draft, password: MailTestSupport.password)
        }

        let account = MailTestSupport.account()
        harness.settings.mailAccounts.append(account)
        await #expect(throws: MailAccountFailure(expected)) {
            try await harness.store.verifyEdit(draft, for: account, password: "")
        }
        #expect(harness.core.verifiedAccounts.isEmpty)
        #expect(harness.credentials.recordedEvents.isEmpty)
        #expect(harness.log.all.isEmpty)
        #expect(AppSettings(defaults: harness.defaults).mailAccounts == [existing, account])
    }

    @Test
    func saveRechecksTheEntireListAfterVerification() async throws {
        let harness = makeHarness("MailAccountsStoreTests.staleReview")
        let draft = MailTestSupport.iCloudDraft()
        let review = try await harness.store.verifyAddition(draft, password: MailTestSupport.password)
        var other = MailTestSupport.account(identifier: "rbrooks1", address: "rbrooks@example.com")
        other.aliases = [" JPark@example.com "]
        harness.settings.mailAccounts = [other]

        #expect(await harness.store.save(review) != nil)
        #expect(harness.credentials.recordedEvents.isEmpty)
        #expect(harness.log.all.isEmpty)
        #expect(harness.settings.mailAccounts == [other])
    }

    @Test
    func malformedUnrelatedAccountBlocksAddingButCanBeRepaired() async throws {
        let harness = makeHarness("MailAccountsStoreTests.repair")
        var broken = MailTestSupport.account()
        broken.aliases = ["team"]
        harness.settings.mailAccounts = [broken]
        let draft = MailTestSupport.iCloudDraft(address: "desk@example.com")
        await #expect(throws: MailAccountFailure.self) {
            try await harness.store.verifyAddition(draft, password: MailTestSupport.password)
        }
        #expect(harness.core.verifiedAccounts.isEmpty)
        #expect(harness.credentials.recordedEvents.isEmpty)
        #expect(harness.log.all.isEmpty)
        try harness.credentials.savePassword(MailTestSupport.password, for: broken.identifier)
        var repaired = MailAccountDraft(account: broken)
        repaired.aliases = ["team@example.com"]
        let repair = try await harness.store.verifyEdit(repaired, for: broken, password: "")
        #expect(await harness.store.save(repair) == nil)
        #expect(harness.settings.mailAccounts.first?.aliases == ["team@example.com"])
    }

    @Test(arguments: [false, true])
    func cancelledVerificationCannotCommit(changingPassword: Bool) async throws {
        let harness = makeHarness("MailAccountsStoreTests.cancel.\(changingPassword)")
        let account = MailTestSupport.account()
        if changingPassword {
            harness.settings.mailAccounts = [account]
            try harness.credentials.savePassword("old", for: account.identifier)
        }
        let before = harness.credentials.recordedEvents
        harness.core.beforeVerificationReturns = { withUnsafeCurrentTask { $0?.cancel() } }
        let attempt = Task {
            if changingPassword {
                return try await harness.store.verifyEdit(
                    .init(account: account), for: account, password: "replacement"
                )
            }
            return try await harness.store.verifyAddition(MailTestSupport.iCloudDraft(), password: "new")
        }
        await #expect(throws: MailAccountFailure.self) { try await attempt.value }
        #expect(harness.credentials.recordedEvents == before)
        #expect(harness.settings.mailAccounts == (changingPassword ? [account] : []))
        #expect(harness.log.all.isEmpty)
        #expect(harness.store.isVerifying == false)
    }

    @Test
    func invalidSavedAliasIsNotAPasswordErrorAndDoesNotPreventRemoval() async {
        let harness = makeHarness("MailAccountsStoreTests.revocation", unavailable: ["jpark001"])
        var account = MailTestSupport.account()
        account.aliases = ["not-an-address"]
        harness.settings.mailAccounts = [account]
        await harness.store.refreshStatuses(generation: 1)
        #expect(harness.store.needsPassword(account) == false)
        await harness.store.removeAccount(account)
        #expect(harness.settings.mailAccounts.isEmpty)
        #expect(harness.log.all.first == "revoke:jpark001")
    }

    @Test
    func cancelledReviewCannotBeSaved() async throws {
        let harness = makeHarness("MailAccountsStoreTests.cancelReview")
        let review = try await harness.store.verifyAddition(MailTestSupport.iCloudDraft(), password: "new")
        review.cancel()
        #expect(await harness.store.save(review) != nil)
        #expect(harness.credentials.recordedEvents.isEmpty)
        #expect(harness.settings.mailAccounts.isEmpty)
        #expect(harness.log.all.isEmpty)
    }

    @Test
    func removedAccountCannotAcquireAnOrphanedPasswordFromAnOldReview() async throws {
        let harness = makeHarness("MailAccountsStoreTests.removedPassword")
        let account = MailTestSupport.account()
        harness.settings.mailAccounts = [account]
        let review = try await harness.store.verifyEdit(.init(account: account), for: account, password: "new")
        await harness.store.removeAccount(account)

        #expect(await harness.store.save(review) != nil)
        #expect(harness.credentials.storedPassword(for: account.id) == nil)
        #expect(harness.settings.mailAccounts.isEmpty)
        #expect(harness.log.all == [
            "revoke:jpark001", "restart:[]", "delete-credentials:jpark001", "delete-data:jpark001",
        ])
    }

    @Test
    func removingDuplicateRekeysSurvivorBeforeRestartAndRequiresFreshVerification() async throws {
        let harness = makeHarness("MailAccountsStoreTests.duplicateRemoval")
        let original = MailTestSupport.account()
        var duplicate = MailTestSupport.account(identifier: original.id, address: "desk@example.com")
        duplicate.imapHost = "imap.example.com"
        duplicate.smtpHost = "smtp.example.com"
        duplicate.allowSend = true
        harness.settings.mailAccounts = [original, duplicate]
        try harness.credentials.savePassword("old", for: original.id)
        _ = try harness.credentials.loadOrCreateDatabaseKey(for: original.id)
        harness.credentials.deleteError = KeychainError(message: "locked")

        await harness.store.removeAccount(original)

        let reloaded = AppSettings(defaults: harness.defaults).mailAccounts
        let remaining = try #require(reloaded.first)
        #expect(remaining.id != original.id)
        #expect(remaining.imapHost == "imap.example.com")
        #expect(remaining.allowSend == false)
        #expect(harness.log.all == [
            "revoke:jpark001", "restart:[\(remaining.id)]", "delete-credentials:jpark001", "delete-data:jpark001",
        ])
        #expect(harness.store.usableAccounts.isEmpty)
        let launch = ServerLaunchConfig.mailLaunchAccounts(for: reloaded, credentials: harness.credentials)
        #expect(launch.configs.isEmpty)
        #expect(launch.unavailableIdentifiers == [remaining.id])
        await #expect(throws: MailAccountFailure(.missingPassword)) {
            try await harness.store.verifyEdit(.init(account: remaining), for: remaining, password: "")
        }
        #expect(harness.core.verifiedAccounts.isEmpty)
        let review = try await harness.store.verifyEdit(.init(account: remaining), for: remaining, password: "fresh")
        #expect(harness.store.usableAccounts.isEmpty)
        #expect(await harness.store.save(review) == nil)
        #expect(harness.store.usableAccounts.map(\.address) == ["desk@example.com"])
        #expect(harness.credentials.storedPassword(for: remaining.id) == "fresh")
        #expect(harness.credentials.storedPassword(for: original.id) == "old")
    }

    @Test
    func repairsIndependentAliasesWithoutAllowingNewCollisionsOrEnablingOtherAccounts() async throws {
        let harness = makeHarness("MailAccountsStoreTests.independentRepairs", unavailable: ["rbrooks1"])
        var first = MailTestSupport.account()
        first.aliases = ["invalid"]
        var other = MailTestSupport.account(identifier: "desk0001", address: "desk@example.com")
        other.aliases = ["broken", "billing@example.com"]
        let missing = MailTestSupport.account(identifier: "rbrooks1", address: "rbrooks@example.com")
        harness.settings.mailAccounts = [first, other, missing]
        await harness.store.refreshStatuses(generation: 1)
        #expect(harness.store.usableAccounts.isEmpty)
        try harness.credentials.savePassword("pass", for: first.id)

        var draft = MailAccountDraft(account: first)
        draft.aliases = ["BILLING@example.com"]
        await #expect(throws: MailAccountFailure(.duplicateAlias)) {
            try await harness.store.verifyEdit(draft, for: first, password: "")
        }
        #expect(harness.core.verifiedAccounts.isEmpty)
        draft.aliases = ["work@example.com"]
        let review = try await harness.store.verifyEdit(draft, for: first, password: "")
        #expect(await harness.store.save(review) == nil)
        let saved = AppSettings(defaults: harness.defaults).mailAccounts
        #expect(saved.first?.aliases == ["work@example.com"])
        #expect(Array(saved.dropFirst()) == [other, missing])
        #expect(harness.store.usableAccounts.map(\.id) == [first.id])
        let launch = ServerLaunchConfig.mailLaunchAccounts(for: saved, credentials: harness.credentials)
        #expect(launch.configs.map(\.identifier) == [first.id])
        #expect(launch.unavailableIdentifiers == [other.id, missing.id])
    }
}

/// Observations for the open Mail pane, with a driven clock and held reads instead of waiting.
extension MailAccountsStoreTests {
    private var account: MailAccount {
        MailTestSupport.account()
    }

    private func observedHarness(
        _ name: String, state: MailAccountState? = nil, unavailable: Set<String> = []
    ) -> Harness {
        let statuses = state.map { [MailStatusFeed.status($0)] } ?? []
        let harness = makeHarness("MailAccountsStoreTests.\(name)", statuses: statuses, unavailable: unavailable)
        harness.settings.mailAccounts = [account]
        return harness
    }

    /// A refresh suspended after the server answered but before the store hears it.
    private func heldRefresh(_ harness: Harness) throws -> Task<Void, Never> {
        harness.feed.holdsNextRead = true
        let refresh = Task.immediate { await harness.store.refreshStatuses(generation: 1) }
        try #require(harness.feed.isHeld)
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

    @Test(arguments: [
        MailStatusFeed.status(.syncing, messages: 44251),
        MailStatusFeed.status(.syncing, bodies: 2949),
        MailStatusFeed.status(.connecting),
    ])
    func anyChangeRestartsTheDelay(status: MailAccountStatus) {
        let start = SuspendingClock.now
        let first = MailSyncSample(status: MailStatusFeed.status(.syncing), previous: nil, now: start)
        let changed = MailSyncSample(status: status, previous: first, now: start + .seconds(300))
        let waiting = MailSyncSample(status: status, previous: changed, now: start + .seconds(599))
        let stalled = MailSyncSample(status: status, previous: waiting, now: start + .seconds(600))
        let recovered = MailSyncSample(status: first.status, previous: stalled, now: start + .seconds(601))
        #expect([changed, waiting, stalled, recovered].map(\.isDelayed) == [false, false, true, false])
    }

    @Test
    func accountsAreObservedIndependentlyAsTheyComeAndGo() async throws {
        let harness = observedHarness("comeAndGo", state: .syncing)
        defer { harness.clean() }
        let store = harness.store
        let added = MailTestSupport.account(identifier: "rbrooks1", address: "rbrooks@example.com")
        let start = SuspendingClock.now
        await store.refreshStatuses(generation: 1, now: start)
        harness.settings.mailAccounts = [account, added]
        await store.refreshStatuses(generation: 1, now: start + .seconds(299))
        let missing = try #require(store.sample(for: added, generation: 1))
        #expect(missing.status == nil)

        await store.refreshStatuses(generation: 1, now: start + .seconds(300))
        #expect(store.sample(for: account, generation: 1)?.isDelayed == true)
        #expect(store.sample(for: added, generation: 1)?.isDelayed == false)

        harness.settings.mailAccounts = [added]
        await store.refreshStatuses(generation: 1, now: start + .seconds(599))
        #expect(store.sample(for: account, generation: 1) == nil)
        #expect(store.sample(for: added, generation: 1)?.isDelayed == true)
    }

    @Test
    func restartHidesEarlierResultsAndTheirDelay() async {
        let harness = observedHarness("restart", state: .syncing)
        defer { harness.clean() }
        let start = SuspendingClock.now
        await harness.store.refreshStatuses(generation: 1, now: start)
        #expect(harness.store.sample(for: account, generation: 1)?.status?.state == .syncing)
        #expect(harness.store.sample(for: account, generation: 2) == nil)
        await harness.store.refreshStatuses(generation: 2, now: start + .seconds(300))
        #expect(harness.store.sample(for: account, generation: 1) == nil)
        #expect(harness.store.sample(for: account, generation: 2)?.isDelayed == false)
    }

    @Test
    func startingServerIsObservedWithoutReadingIt() async throws {
        let harness = observedHarness("starting", state: .syncing, unavailable: ["jpark001"])
        defer { harness.clean() }
        let store = harness.store
        let start = SuspendingClock.now
        await store.refreshStatuses(generation: 1, now: start)
        harness.feed.unavailable = []
        await store.refreshStatuses(generation: 2, starting: true, now: start)
        await store.refreshStatuses(generation: 2, starting: true, now: start + .seconds(299))
        let waiting = try #require(store.sample(for: account, generation: 2))
        #expect(waiting.status == nil)
        #expect(waiting.isDelayed == false)

        await store.refreshStatuses(generation: 2, starting: true, now: start + .seconds(300))
        #expect(store.sample(for: account, generation: 2)?.isDelayed == true)
        #expect(harness.feed.readCount == 1)
        #expect(store.needsPassword(account))

        await store.refreshStatuses(generation: 2, now: start + .seconds(301))
        #expect(store.sample(for: account, generation: 2)?.status?.state == .syncing)
        #expect(store.sample(for: account, generation: 2)?.isDelayed == false)
        #expect(store.needsPassword(account) == false)
    }

    @Test
    func cancelledRefreshPublishesNothing() async throws {
        let harness = observedHarness("cancelRefresh", state: .idle, unavailable: ["jpark001"])
        defer { harness.clean() }
        let refresh = try heldRefresh(harness)
        refresh.cancel()
        harness.feed.releaseRead()
        await refresh.value
        #expect(harness.store.sample(for: account, generation: 1) == nil)
        #expect(harness.store.needsPassword(account) == false)
    }

    @Test
    func observationStartsWhenTheReadReturns() async throws {
        let harness = observedHarness("readTime")
        defer { harness.clean() }
        let refresh = try heldRefresh(harness)
        let returned = SuspendingClock.now
        harness.feed.releaseRead()
        await refresh.value
        await harness.store.refreshStatuses(generation: 1, now: returned + .seconds(300))
        #expect(harness.store.sample(for: account, generation: 1)?.isDelayed == false)
    }

    @Test
    func refreshStartedBeforeAPasswordRepairCannotUndoIt() async throws {
        let harness = observedHarness("repairRace", state: .syncing, unavailable: ["jpark001"])
        defer { harness.clean() }
        let store = harness.store
        await store.refreshStatuses(generation: 1)
        harness.feed.statuses = [MailStatusFeed.status(.authFailed)]
        let refresh = try heldRefresh(harness)
        let review = try await store.verifyEdit(.init(account: account), for: account, password: "new")
        #expect(await store.save(review) == nil)
        harness.feed.releaseRead()
        await refresh.value
        #expect(store.needsPassword(account) == false)
        #expect(store.sample(for: account, generation: 1)?.status?.state == .syncing)
    }

    @Test(.timeLimit(.minutes(1)))
    func refreshStartedBeforeANewMonitorCannotOverwriteIt() async throws {
        let harness = observedHarness("monitorRace", state: .syncing, unavailable: ["jpark001"])
        defer { harness.clean() }
        let refresh = try heldRefresh(harness)
        harness.feed.statuses = [MailStatusFeed.status(.idle)]
        harness.feed.unavailable = []
        let monitor = Task.immediate { await harness.store.monitorStatuses(generation: 1, starting: false) }
        harness.feed.releaseRead()
        await refresh.value
        #expect(harness.store.sample(for: account, generation: 1)?.status?.state == .idle)
        #expect(harness.store.needsPassword(account) == false)
        monitor.cancel()
        await monitor.value
    }

    @Test(.timeLimit(.minutes(1)), arguments: [true, false])
    func newMonitorReadsAtOnceAndAllowsAFullFiveMinutes(starting: Bool) async {
        let harness = observedHarness("newMonitor.\(starting)")
        defer { harness.clean() }
        let store = harness.store
        await store.refreshStatuses(generation: 1, starting: true, now: SuspendingClock.now - .seconds(300))
        let before = SuspendingClock.now
        let monitor = Task.immediate { await store.monitorStatuses(generation: 1, starting: starting) }
        let after = SuspendingClock.now
        #expect(harness.feed.readCount == (starting ? 0 : 1))
        monitor.cancel()
        await monitor.value
        await store.refreshStatuses(generation: 1, starting: starting, now: before + .seconds(299))
        #expect(store.sample(for: account, generation: 1)?.isDelayed == false)
        await store.refreshStatuses(generation: 1, starting: starting, now: after + .seconds(300))
        #expect(store.sample(for: account, generation: 1)?.isDelayed == true)
    }
}
