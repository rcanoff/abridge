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
            try await harness.store.verifyIdentity(label: "New", senderName: "", aliases: [alias], for: account)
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
        let repair = try await harness.store.verifyIdentity(
            label: "Work", senderName: "", aliases: ["team@example.com"], for: broken
        )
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
                return try await harness.store.verifyPassword("replacement", for: account)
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
    func invalidSavedAliasIsNotAPasswordErrorAndDoesNotPreventRevocation() async {
        let harness = makeHarness("MailAccountsStoreTests.revocation", unavailable: ["jpark001"])
        var account = MailTestSupport.account()
        account.aliases = ["not-an-address"]
        account.allowSend = true
        harness.settings.mailAccounts = [account]
        await harness.store.refreshStatuses()
        #expect(harness.store.needsPassword(account) == false)
        await harness.store.setAllowWrite(true, for: account)
        #expect(harness.settings.mailAccounts.first?.allowWrite == false)
        #expect(harness.log.all.isEmpty)
        await harness.store.setAllowSend(false, for: account)
        #expect(harness.settings.mailAccounts.first?.allowSend == false)
        #expect(harness.log.all == ["restart:[jpark001]"])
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
        let review = try await harness.store.verifyPassword("new", for: account)
        await harness.store.removeAccount(account)

        #expect(await harness.store.save(review) != nil)
        #expect(harness.credentials.storedPassword(for: account.id) == nil)
        #expect(harness.settings.mailAccounts.isEmpty)
        #expect(harness.log.all == ["restart:[]", "delete-credentials:jpark001", "delete-data:jpark001"])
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
        #expect(harness.log.all == ["restart:[\(remaining.id)]", "delete-credentials:jpark001", "delete-data:jpark001"])
        #expect(harness.store.usableAccounts.isEmpty)
        let launch = ServerLaunchConfig.mailLaunchAccounts(for: reloaded, credentials: harness.credentials)
        #expect(launch.configs.isEmpty)
        #expect(launch.unavailableIdentifiers == [remaining.id])
        await #expect(throws: MailAccountFailure(.missingPassword)) {
            try await harness.store.verifyIdentity(label: "Desk", senderName: "", aliases: [], for: remaining)
        }
        #expect(harness.core.verifiedAccounts.isEmpty)
        let review = try await harness.store.verifyPassword("fresh", for: remaining)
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
        await harness.store.refreshStatuses()
        #expect(harness.store.usableAccounts.isEmpty)
        try harness.credentials.savePassword("pass", for: first.id)

        await #expect(throws: MailAccountFailure(.duplicateAlias)) {
            try await harness.store.verifyIdentity(
                label: "Work", senderName: "", aliases: ["BILLING@example.com"], for: first
            )
        }
        #expect(harness.core.verifiedAccounts.isEmpty)
        let review = try await harness.store.verifyIdentity(
            label: "Work", senderName: "", aliases: ["work@example.com"], for: first
        )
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
