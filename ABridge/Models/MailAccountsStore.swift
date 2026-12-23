import Foundation
import Observation

/// Owned only by the account editor. No credential is retained by the store or persisted
/// until Save, and editing again requires a fresh verification.
@MainActor
final class MailAccountReview {
    let account: MailAccount
    fileprivate let original: MailAccount?
    fileprivate var password: String?
    fileprivate var pending = true

    var changesConnection: Bool {
        original.map { $0.id != account.id } ?? false
    }

    fileprivate init(account: MailAccount, original: MailAccount?, password: String?) {
        self.account = account
        self.original = original
        self.password = password
    }

    func cancel() {
        pending = false
        password = nil
    }
}

/// Mail account settings persist in `AppSettings`; passwords
/// and database keys go straight to the Keychain and are never kept on this store.
@Observable
@MainActor
final class MailAccountsStore {
    private var samples: [String: MailSyncSample] = [:]
    private var sampledGeneration: Int?
    /// Only the refresh holding the latest revision may publish.
    @ObservationIgnored private var revision = 0
    /// Accounts left out at launch due to invalid settings or unavailable credentials.
    private(set) var unavailableAccountIDs: Set<String> = []
    private(set) var isVerifying = false
    private(set) var busyAccountIDs: Set<String> = []
    /// Removal and post-restart cleanup errors appear outside the editor.
    private(set) var lastError: String?

    let appSettings: AppSettings

    private let credentials: any MailCredentialStoring
    private let core: any MailCoreServicing
    private let fetchStatuses: @MainActor () async -> [MailAccountStatus]
    private let fetchUnavailableAccountIDs: @MainActor () async -> Set<String>
    private let removeMailAccess: @MainActor (String) throws -> Void
    private let stopOnRevocationFailure: @MainActor () async -> Void
    private let applyAccountsChange: @MainActor () async -> Void

    init(
        appSettings: AppSettings,
        credentials: any MailCredentialStoring,
        core: any MailCoreServicing,
        fetchStatuses: @escaping @MainActor () async -> [MailAccountStatus],
        fetchUnavailableAccountIDs: @escaping @MainActor () async -> Set<String> = { [] },
        removeMailAccess: @escaping @MainActor (String) throws -> Void,
        stopOnRevocationFailure: @escaping @MainActor () async -> Void,
        applyAccountsChange: @escaping @MainActor () async -> Void
    ) {
        self.appSettings = appSettings
        self.credentials = credentials
        self.core = core
        self.fetchStatuses = fetchStatuses
        self.fetchUnavailableAccountIDs = fetchUnavailableAccountIDs
        self.removeMailAccess = removeMailAccess
        self.stopOnRevocationFailure = stopOnRevocationFailure
        self.applyAccountsChange = applyAccountsChange
    }

    convenience init(
        appSettings: AppSettings,
        settingsStore: SettingsStore,
        serverStore: ServerStore,
        credentials: any MailCredentialStoring = MailKeychainCredentialStore(),
        core: any MailCoreServicing = MailCoreService()
    ) {
        self.init(
            appSettings: appSettings,
            credentials: credentials,
            core: core,
            fetchStatuses: { await serverStore.mailAccountStatuses() },
            fetchUnavailableAccountIDs: { await serverStore.unavailableMailAccountIDs() },
            removeMailAccess: { try settingsStore.bots.removeMailAccess(for: $0) },
            stopOnRevocationFailure: { await settingsStore.applyMCPEnabledChange(false) },
            applyAccountsChange: { await settingsStore.applyMailAccountsChange() }
        )
    }

    var accounts: [MailAccount] {
        appSettings.mailAccounts
    }

    var usableAccounts: [MailAccount] {
        MailAccountValidation.usableAccounts(accounts, unavailableIDs: unavailableAccountIDs)
    }

    func needsPassword(_ account: MailAccount) -> Bool {
        unavailableAccountIDs.contains(account.identifier) && MailAccountValidation(accounts).issues[account.id] == nil
    }

    func identityIssue(address: String, aliases: [String], replacing original: MailAccount?) -> MailAccountInputError? {
        let others = original.map { existing in accounts.filter { $0.id != existing.id } } ?? accounts
        let validation = MailAccountValidation(others)
        let repairing = !validation.issues.isEmpty && original.map {
            MailAccountValidation(accounts).issues[$0.id] != nil
        } == true
        return validation.issue(address: address, aliases: aliases, repairingAmong: repairing ? others : nil)
    }

    func verifyAddition(_ draft: MailAccountDraft,
                        password: String) async throws(MailAccountFailure) -> MailAccountReview
    {
        guard !password.isEmpty else { throw MailAccountFailure(.missingPassword) }
        return try await verify(draft, replacing: nil, password: password)
    }

    func verifyEdit(
        _ draft: MailAccountDraft, for original: MailAccount, password: String
    ) async throws(MailAccountFailure) -> MailAccountReview {
        guard draft.trimmedAddress.utf8.elementsEqual(original.address.utf8) else {
            throw MailAccountFailure(title: "Add a new account to use a different email address.")
        }
        return try await verify(draft, replacing: original, password: password.isEmpty ? nil : password)
    }

    func save(_ review: MailAccountReview) async -> MailAccountFailure? {
        guard review.pending, !Task.isCancelled else {
            review.cancel()
            return MailAccountFailure(title: "Verification cancelled. Verify again to save.")
        }
        let account = review.account
        if let failure = validationFailure(account, replacing: review.original) {
            review.cancel()
            return failure
        }
        if review.password == nil, account == review.original {
            review.cancel()
            return nil
        }
        if let failure = saveCredentials(review) {
            review.cancel()
            return failure
        }
        if review.changesConnection, let original = review.original {
            do {
                try removeMailAccess(original.id)
            } catch {
                review.cancel()
                let failure = rollbackCredentials(account.id, failure: .botAccess)
                await stopOnRevocationFailure()
                return failure
            }
        }
        review.cancel()
        if let original = review.original, let index = accounts.firstIndex(of: original) {
            appSettings.mailAccounts[index] = account
        } else {
            appSettings.mailAccounts.append(account)
        }
        unavailableAccountIDs.remove(account.id)
        await applyChange(retiring: review.changesConnection ? review.original : nil)
        return nil
    }

    /// Stage credentials before touching grants. On success, revocation and publication are synchronous.
    private func saveCredentials(_ review: MailAccountReview) -> MailAccountFailure? {
        guard let password = review.password else { return nil }
        let id = review.account.id
        do {
            try credentials.savePassword(password, for: id)
        } catch {
            return .keychainSave
        }
        guard review.original?.id != id || review.original?.requiresVerification == true else { return nil }

        do {
            _ = try credentials.loadOrCreateDatabaseKey(for: id)
        } catch {
            return rollbackCredentials(id, failure: .keychainSave)
        }
        return nil
    }

    private func rollbackCredentials(_ id: String, failure: MailAccountFailure) -> MailAccountFailure {
        do {
            try credentials.deleteCredentials(for: id)
            return failure
        } catch {
            return MailAccountFailure(
                title: failure.title, detail: "Couldn't remove the new credentials from the Keychain."
            )
        }
    }

    /// Restarts the server without the account, then deletes its Keychain items and its local
    /// cache. Mail on the server is untouched.
    func removeAccount(_ account: MailAccount) async {
        guard !Task.isCancelled, let index = accounts.firstIndex(of: account) else { return }
        do {
            try removeMailAccess(account.id)
        } catch {
            lastError = MailAccountFailure.botAccess.title
            await stopOnRevocationFailure()
            return
        }
        appSettings.mailAccounts = remainingAccounts(removing: index)
        await applyChange(retiring: account)
    }

    private func applyChange(retiring account: MailAccount?) async {
        // A read that started before the change must not restore the old status or password warning.
        revision += 1
        lastError = nil
        guard let account else {
            await applyAccountsChange()
            return
        }
        busyAccountIDs.insert(account.id)
        defer { busyAccountIDs.remove(account.id) }
        samples[account.identifier] = nil
        await applyAccountsChange()
        unavailableAccountIDs.remove(account.id)

        var problems: [String] = []
        do {
            try credentials.deleteCredentials(for: account.identifier)
        } catch {
            problems.append("Couldn't delete the old Keychain items.")
        }
        do {
            try await core.deleteAccountData(identifier: account.identifier)
        } catch {
            problems.append("Couldn't delete the old mail cache.")
        }
        if !problems.isEmpty {
            lastError = "Account updated, but cleanup failed. " + problems.joined(separator: " ")
        }
    }

    /// Replace every ambiguous ID before publishing even one settings change. A restart must never
    /// hand the removed account's Keychain items or cache to another host, even if cleanup fails.
    private func remainingAccounts(removing index: Int) -> [MailAccount] {
        var remaining = accounts
        let removed = remaining.remove(at: index)
        guard remaining.contains(where: { $0.id == removed.id }) else { return remaining }
        var reserved = Set(accounts.map(\.id)).union(busyAccountIDs)
        for index in remaining.indices where remaining[index].id == removed.id {
            let fresh = MailAccountIdentifier.make(excluding: reserved)
            reserved.insert(fresh)
            remaining[index].identifier = fresh
            remaining[index].requiresVerification = true
            remaining[index].allowWrite = false
            remaining[index].allowSend = false
        }
        return remaining
    }

    private func validationFailure(_ account: MailAccount, replacing original: MailAccount?) -> MailAccountFailure? {
        let originalID = original?.id ?? account.id
        let current = accounts.first { $0.id == originalID }
        guard current == original, !busyAccountIDs.contains(account.id),
              accounts.count(where: { $0.id == originalID }) <= 1,
              originalID == account.id || !accounts.contains(where: { $0.id == account.id })
        else {
            return MailAccountFailure(title: "The account changed. Reopen it and verify again.")
        }
        if let current, let original,
           !current.hasSameConnection(as: original) || !current.address.utf8.elementsEqual(original.address.utf8)
        {
            return MailAccountFailure(title: "The account changed. Reopen it and verify again.")
        }
        guard MailAccountValidation.validSettings(account) else { return MailAccountFailure(.invalidSettings) }
        if let issue = identityIssue(address: account.address, aliases: account.aliases, replacing: original) {
            return MailAccountFailure(issue)
        }
        return nil
    }

    private func verify(
        _ draft: MailAccountDraft, replacing original: MailAccount?, password: String?
    ) async throws(MailAccountFailure) -> MailAccountReview {
        guard !isVerifying, !Task.isCancelled else {
            throw MailAccountFailure(title: "Verification unavailable. Try again.")
        }
        var account = try draft.account(identifier: original?.id ?? freshIdentifier())
            .mapError { MailAccountFailure($0) }.get()
        if let original, !account.hasSameConnection(as: original) {
            account.identifier = freshIdentifier()
        }
        if let failure = validationFailure(account, replacing: original) { throw failure }
        isVerifying = true
        defer { isVerifying = false }
        let config = try verificationConfig(account, replacing: original, password: password)
        let result = await core.verify(config)
        guard !Task.isCancelled else { throw MailAccountFailure(title: "Verification cancelled.") }
        guard result.ok else { throw MailAccountFailure(verificationCode: result.code, preset: draft.preset) }
        if let failure = validationFailure(account, replacing: original) { throw failure }
        if let original, original.id == account.id {
            account.allowWrite = original.allowWrite
            account.allowSend = original.allowSend
        }
        return MailAccountReview(account: account, original: original, password: password)
    }

    private func verificationConfig(
        _ account: MailAccount, replacing original: MailAccount?, password: String?
    ) throws(MailAccountFailure) -> MailAccountConfig {
        do {
            let loginPassword: String
            if let password {
                loginPassword = password
            } else {
                guard let original, original.id == account.id, !original.requiresVerification,
                      let saved = try credentials.password(for: original.id)
                else { throw MailAccountFailure(.missingPassword) }
                loginPassword = saved
            }
            // Verification opens no cache; leave the Keychain untouched until Save.
            return try account.config(password: loginPassword, databaseKey: MailDatabaseKey.generate())
        } catch let failure as MailAccountFailure {
            throw failure
        } catch {
            throw MailAccountFailure(title: "Couldn't verify the account.", detail: "Check your login Keychain.")
        }
    }

    private func freshIdentifier() -> String {
        MailAccountIdentifier.make(excluding: Set(accounts.map(\.id)).union(busyAccountIDs))
    }
}

/// Sync observations for the open Mail pane.
extension MailAccountsStore {
    /// Nil until this server generation has been observed.
    func sample(for account: MailAccount, generation: Int) -> MailSyncSample? {
        sampledGeneration == generation ? samples[account.identifier] : nil
    }

    /// Publishes both reads together, or neither after a newer refresh, an account change, or
    /// cancellation. A starting server has nothing to read, so its accounts are observed as missing.
    func refreshStatuses(generation: Int, starting: Bool = false, now: SuspendingClock.Instant? = nil) async {
        revision += 1
        let current = revision
        var statuses: [MailAccountStatus] = []
        var unavailable = unavailableAccountIDs
        if !starting {
            statuses = await fetchStatuses()
            unavailable = await fetchUnavailableAccountIDs()
        }
        guard current == revision, !Task.isCancelled else { return }

        let now = now ?? .now
        let latest = Dictionary(statuses.lazy.map { ($0.identifier, $0) }, uniquingKeysWith: { _, latest in latest })
        let previous = sampledGeneration == generation ? samples : [:]
        var updated = [String: MailSyncSample](minimumCapacity: accounts.count)
        for account in accounts {
            updated[account.id] = MailSyncSample(status: latest[account.id], previous: previous[account.id], now: now)
        }
        if samples != updated { samples = updated }
        if sampledGeneration != generation { sampledGeneration = generation }
        if unavailableAccountIDs != unavailable { unavailableAccountIDs = unavailable }
    }

    /// The earliest moment an observed account of this generation becomes delayed.
    func nextDelay(generation: Int) -> SuspendingClock.Instant? {
        guard sampledGeneration == generation else { return nil }
        return samples.values.lazy.compactMap(\.pendingDeadline).min()
    }

    /// Marks only the accounts now due. A read in progress stays valid.
    func updateDelays(generation: Int, now: SuspendingClock.Instant = .now) {
        guard !Task.isCancelled, sampledGeneration == generation else { return }
        for account in accounts {
            guard let sample = samples[account.id], let due = sample.pendingDeadline, due <= now else { continue }
            samples[account.id] = MailSyncSample(status: sample.status, previous: sample, now: now)
        }
    }

    /// Observes one server generation from scratch until cancelled. Accounts start as missing, so
    /// the delay runs even if the first read hangs. A starting server has nothing more to read.
    func monitorStatuses(generation: Int, starting: Bool, interval: Duration = .seconds(2)) async {
        guard !Task.isCancelled else { return }
        if !samples.isEmpty { samples = [:] }
        await refreshStatuses(generation: generation, starting: true)
        if starting { return }
        while !Task.isCancelled {
            await refreshStatuses(generation: generation)
            try? await Task.sleep(for: interval, clock: .suspending)
        }
    }
}
