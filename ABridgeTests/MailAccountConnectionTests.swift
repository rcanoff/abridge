@testable import ABridge
import Foundation
import Testing

extension MailAccountsStoreTests {
    enum ConnectionChange: CaseIterable {
        case preset, imapHost, imapPort, smtpHost, smtpPort, security, username

        func draft(for account: MailAccount) -> MailAccountDraft {
            var draft = MailAccountDraft(account: account)
            draft.preset = .custom
            switch self {
            case .preset: draft.preset = .gmail
            case .imapHost: draft.imapHost = "imap.example.com"
            case .imapPort: draft.imapPort = "9993"
            case .smtpHost: draft.smtpHost = "smtp.example.com"
            case .smtpPort: draft.smtpPort = "2587"
            case .security: draft.smtpSecurity = .implicitTLS
            case .username: draft.username = "other"
            }
            return draft
        }
    }

    @Test(arguments: ConnectionChange.allCases)
    func changedConnectionNeverUsesStoredPassword(_ change: ConnectionChange) async throws {
        let harness = makeHarness("MailAccountsStoreTests.fresh.\(change)")
        let original = MailTestSupport.account()
        harness.settings.mailAccounts = [original]
        try harness.credentials.savePassword("old", for: original.id)
        harness.credentials.readError = KeychainError(message: "Unexpected Keychain read")
        let draft = change.draft(for: original)
        #expect(draft.changesConnection(from: original))
        await #expect(throws: MailAccountFailure(.missingPassword)) {
            try await harness.store.verifyEdit(draft, for: original, password: "")
        }
        #expect(harness.core.verifiedAccounts.isEmpty)
        let review = try await harness.store.verifyEdit(draft, for: original, password: "fresh")
        #expect(review.changesConnection)
        #expect(review.account.id != original.id)
        #expect(harness.core.verifiedAccounts.first?.password == "fresh")
        review.cancel()
        #expect(await harness.store.save(review) != nil)
        #expect(harness.settings.mailAccounts == [original])
        #expect(harness.credentials.storedPassword(for: original.id) == "old")
        #expect(harness.credentials.storedPassword(for: review.account.id) == nil)
        #expect(harness.log.all.isEmpty)
    }

    @Test
    func changedConnectionReplacesInPlaceAndRetiresOnlyTheOldIdentityAfterRestart() async throws {
        let harness = makeHarness("MailAccountsStoreTests.replace")
        var original = MailTestSupport.account()
        original.allowSend = true
        original.allowWrite = true
        let other = MailTestSupport.account(identifier: "desk0001", address: "desk@example.com")
        harness.settings.mailAccounts = [original, other]
        try harness.credentials.savePassword("old", for: original.id)
        let oldKey = try harness.credentials.loadOrCreateDatabaseKey(for: original.id)
        let draft = ConnectionChange.smtpHost.draft(for: original)
        let review = try await harness.store.verifyEdit(draft, for: original, password: "fresh")
        let replacement = review.account
        #expect(harness.core.verifiedAccounts.first?.smtpHost == "smtp.example.com")
        #expect(harness.core.verifiedAccounts.first?.identifier == replacement.id)
        #expect(harness.log.all.isEmpty)
        #expect(await harness.store.save(review) == nil)
        #expect(AppSettings(defaults: harness.defaults).mailAccounts == [replacement, other])
        #expect(replacement.allowWrite == false)
        #expect(replacement.allowSend == false)
        #expect(harness.credentials.storedPassword(for: replacement.id) == "fresh")
        let newKey = try #require(harness.credentials.storedDatabaseKey(for: replacement.id))
        #expect(newKey != oldKey)
        #expect(harness.credentials.storedPassword(for: original.id) == nil)
        #expect(harness.credentials.storedDatabaseKey(for: original.id) == nil)
        #expect(harness.log.all == [
            "revoke:jpark001", "restart:[\(replacement.id),desk0001]",
            "delete-credentials:jpark001", "delete-data:jpark001",
        ])
    }

    @Test(arguments: [false, true])
    func failedRevocationPreservesOriginalAccountAndCache(removing: Bool) async throws {
        let harness = makeHarness("MailAccountsStoreTests.failedRevocation.\(removing)", revokeFails: true)
        let original = MailTestSupport.account()
        harness.settings.mailAccounts = [original]
        try harness.credentials.savePassword("old", for: original.id)
        let oldKey = try harness.credentials.loadOrCreateDatabaseKey(for: original.id)
        if removing {
            await harness.store.removeAccount(original)
            #expect(harness.store.lastError != nil)
            #expect(harness.log.all == ["revoke:jpark001", "stop"])
        } else {
            let draft = ConnectionChange.username.draft(for: original)
            let review = try await harness.store.verifyEdit(draft, for: original, password: "fresh")
            #expect(await harness.store.save(review) != nil)
            #expect(harness.credentials.storedPassword(for: review.account.id) == nil)
            #expect(harness.credentials.storedDatabaseKey(for: review.account.id) == nil)
            #expect(harness.log.all == ["revoke:jpark001", "delete-credentials:\(review.account.id)", "stop"])
        }
        #expect(AppSettings(defaults: harness.defaults).mailAccounts == [original])
        #expect(harness.credentials.storedPassword(for: original.id) == "old")
        #expect(harness.credentials.storedDatabaseKey(for: original.id) == oldKey)
        #expect(harness.store.busyAccountIDs.isEmpty)
    }

    @Test
    func credentialFailureDoesNotRevokeOrExposeSecrets() async throws {
        let harness = makeHarness("MailAccountsStoreTests.failedStage")
        let original = MailTestSupport.account()
        harness.settings.mailAccounts = [original]
        try harness.credentials.savePassword("old", for: original.id)
        let draft = ConnectionChange.imapHost.draft(for: original)
        let review = try await harness.store.verifyEdit(draft, for: original, password: "secret")
        harness.credentials.saveError = KeychainError(message: "secret")
        let failure = try #require(await harness.store.save(review))
        #expect(failure.title.contains("secret") == false)
        #expect(failure.detail?.contains("secret") != true)
        #expect(harness.settings.mailAccounts == [original])
        #expect(harness.credentials.storedPassword(for: original.id) == "old")
        #expect(harness.log.all.isEmpty)
    }

    @Test
    func changedAddressCannotBeVerifiedEvenWithNewCredentials() async {
        let harness = makeHarness("MailAccountsStoreTests.immutableAddress")
        let original = MailTestSupport.account()
        harness.settings.mailAccounts = [original]
        var draft = MailAccountDraft(account: original)
        draft.address = "different@example.com"
        await #expect(throws: MailAccountFailure.self) {
            try await harness.store.verifyEdit(draft, for: original, password: "fresh")
        }
        #expect(harness.core.verifiedAccounts.isEmpty)
        #expect(harness.log.all.isEmpty)
    }

    @Test
    func replacementReviewCannotOverwriteAConcurrentEdit() async throws {
        let harness = makeHarness("MailAccountsStoreTests.staleConnection")
        let original = MailTestSupport.account()
        harness.settings.mailAccounts = [original]
        let draft = ConnectionChange.preset.draft(for: original)
        let review = try await harness.store.verifyEdit(draft, for: original, password: "new")
        var updated = original
        updated.displayName = "New label"
        harness.settings.mailAccounts = [updated]
        #expect(await harness.store.save(review) != nil)
        #expect(harness.settings.mailAccounts == [updated])
        #expect(harness.credentials.recordedEvents.isEmpty)
        #expect(harness.log.all.isEmpty)
    }
}
