import Foundation
import Observation

/// Owned only by the confirmation sheet. No credential is retained by the store or persisted
/// until Save, and editing again requires a fresh verification.
@MainActor
final class MailAccountReview {
    let account: MailAccount
    fileprivate let original: MailAccount?
    fileprivate var password: String?
    fileprivate var pending = true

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

/// Mail accounts for the Mail settings tab. Account settings persist in `AppSettings`; passwords
/// and database keys go straight to the Keychain and are never kept on this store.
@Observable
@MainActor
final class MailAccountsStore {
    private(set) var statuses: [String: MailAccountStatus] = [:]
    /// Accounts left out at launch due to invalid settings or unavailable credentials.
    private(set) var unavailableAccountIDs: Set<String> = []
    private(set) var isVerifying = false
    private(set) var busyAccountIDs: Set<String> = []
    /// Shown in the tab when a switch change or removal fails after it was applied.
    private(set) var lastError: String?

    let appSettings: AppSettings

    private let credentials: any MailCredentialStoring
    private let core: any MailCoreServicing
    private let fetchStatuses: @MainActor () async -> [MailAccountStatus]
    private let fetchUnavailableAccountIDs: @MainActor () async -> Set<String>
    private let applyAccountsChange: @MainActor () async -> Void

    init(
        appSettings: AppSettings,
        credentials: any MailCredentialStoring,
        core: any MailCoreServicing,
        fetchStatuses: @escaping @MainActor () async -> [MailAccountStatus],
        fetchUnavailableAccountIDs: @escaping @MainActor () async -> Set<String> = { [] },
        applyAccountsChange: @escaping @MainActor () async -> Void
    ) {
        self.appSettings = appSettings
        self.credentials = credentials
        self.core = core
        self.fetchStatuses = fetchStatuses
        self.fetchUnavailableAccountIDs = fetchUnavailableAccountIDs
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
            applyAccountsChange: { await settingsStore.applyMailAccountsChange() }
        )
    }

    var accounts: [MailAccount] {
        appSettings.mailAccounts
    }

    var usableAccounts: [MailAccount] {
        MailAccountValidation.usableAccounts(accounts, unavailableIDs: unavailableAccountIDs)
    }

    func status(for account: MailAccount) -> MailAccountStatus? {
        statuses[account.identifier]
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
        let identifier = MailAccountIdentifier.make(excluding: Set(accounts.map(\.identifier)).union(busyAccountIDs))
        let account: MailAccount
        switch draft.account(identifier: identifier) {
        case let .success(built):
            account = built
        case let .failure(error):
            throw MailAccountFailure(error)
        }
        return try await verify(account, replacing: nil, password: password, preset: draft.preset)
    }

    func verifyPassword(_ password: String,
                        for account: MailAccount) async throws(MailAccountFailure) -> MailAccountReview
    {
        guard !password.isEmpty else { throw MailAccountFailure(.missingPassword) }
        return try await verify(account, replacing: account, password: password, preset: .matching(account))
    }

    func verifyIdentity(
        label: String, senderName: String, aliases: [String], for account: MailAccount, password: String = ""
    ) async throws(MailAccountFailure) -> MailAccountReview {
        var proposed = account
        proposed.displayName = label.trimmingCharacters(in: .whitespacesAndNewlines)
        proposed.senderName = senderName.trimmingCharacters(in: .whitespacesAndNewlines)
        proposed.aliases = aliases.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
        return try await verify(
            proposed, replacing: account, password: password.isEmpty ? nil : password, preset: .matching(account)
        )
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
        let isNew = review.original == nil || review.original?.requiresVerification == true
        if let password = review.password {
            do {
                try credentials.savePassword(password, for: account.id)
                if isNew { _ = try credentials.loadOrCreateDatabaseKey(for: account.id) }
            } catch {
                if isNew { try? credentials.deleteCredentials(for: account.id) }
                review.cancel()
                return MailAccountFailure(title: "Couldn't save to the Keychain.", detail: keychainDetail(error))
            }
        } else if account == review.original {
            review.cancel()
            return nil
        }
        review.cancel()
        if let index = accounts.firstIndex(where: { $0.id == account.id }) {
            appSettings.mailAccounts[index] = account
        } else {
            appSettings.mailAccounts.append(account)
        }
        lastError = nil
        unavailableAccountIDs.remove(account.id)
        await applyAccountsChange()
        return nil
    }

    func setAllowWrite(_ allowed: Bool, for account: MailAccount) async {
        await update(account, enabling: allowed) { $0.allowWrite = allowed }
    }

    func setAllowSend(_ allowed: Bool, for account: MailAccount) async {
        await update(account, enabling: allowed) { $0.allowSend = allowed }
    }

    /// Restarts the server without the account, then deletes its Keychain items and its local
    /// cache. Mail on the server is untouched.
    func removeAccount(_ account: MailAccount) async {
        guard !Task.isCancelled, let index = accounts.firstIndex(of: account) else { return }
        lastError = nil
        busyAccountIDs.insert(account.identifier)
        defer { busyAccountIDs.remove(account.identifier) }

        appSettings.mailAccounts = remainingAccounts(removing: index)
        statuses[account.identifier] = nil
        await applyAccountsChange()
        unavailableAccountIDs.remove(account.id)

        var problems: [String] = []
        do {
            try credentials.deleteCredentials(for: account.identifier)
        } catch {
            problems.append("Keychain: \(keychainDetail(error))")
        }
        do {
            try await core.deleteAccountData(identifier: account.identifier)
        } catch let error as ServerOperationError {
            problems.append(error.message)
        } catch {
            problems.append(error.localizedDescription)
        }
        if !problems.isEmpty {
            lastError = "Removed \(account.address), but cleanup failed. " + problems.joined(separator: " ")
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

    func refreshStatuses() async {
        let current = await fetchStatuses()
        statuses = Dictionary(current.map { ($0.identifier, $0) }, uniquingKeysWith: { _, latest in latest })
        unavailableAccountIDs = await fetchUnavailableAccountIDs()
    }

    /// Refreshes sync status until the calling task is cancelled (the Mail tab disappears).
    func monitorStatuses(interval: Duration = .seconds(2)) async {
        while !Task.isCancelled {
            await refreshStatuses()
            try? await Task.sleep(for: interval)
        }
    }

    private func update(_ account: MailAccount, enabling: Bool, change: (inout MailAccount) -> Void) async {
        guard !Task.isCancelled, let index = accounts.firstIndex(where: { $0.id == account.id }) else {
            return
        }
        lastError = nil
        // Never block a revocation, even if a different account needs repair.
        if enabling, let issue = MailAccountValidation(accounts).issues.values.first {
            lastError = issue.message
            return
        }
        var updated = appSettings.mailAccounts[index]
        change(&updated)
        guard updated != appSettings.mailAccounts[index] else { return }
        appSettings.mailAccounts[index] = updated
        await applyAccountsChange()
    }

    private func validationFailure(_ account: MailAccount, replacing original: MailAccount?) -> MailAccountFailure? {
        let current = accounts.first { $0.id == account.id }
        guard current == original, !busyAccountIDs.contains(account.id),
              accounts.count(where: { $0.id == account.id }) <= 1
        else {
            return MailAccountFailure(title: "The account changed. Reopen it and verify again.")
        }
        guard MailAccountValidation.validSettings(account) else { return MailAccountFailure(.invalidSettings) }
        if let issue = identityIssue(address: account.address, aliases: account.aliases, replacing: original) {
            return MailAccountFailure(issue)
        }
        return nil
    }

    private func verify(
        _ account: MailAccount, replacing original: MailAccount?, password: String?, preset: MailAccountPreset
    ) async throws(MailAccountFailure) -> MailAccountReview {
        guard !isVerifying, !Task.isCancelled else {
            throw MailAccountFailure(title: "Verification unavailable. Try again.")
        }
        if let failure = validationFailure(account, replacing: original) { throw failure }
        var account = account
        if account.requiresVerification {
            guard password != nil else { throw MailAccountFailure(.missingPassword) }
            account.requiresVerification = false
        }
        isVerifying = true
        defer { isVerifying = false }
        let databaseKey: String
        let loginPassword: String
        do {
            guard let supplied = try password ?? credentials.password(for: account.id) else {
                throw MailAccountFailure(.missingPassword)
            }
            loginPassword = supplied
            // Verification opens no cache; a throwaway key keeps the Keychain untouched until it succeeds.
            databaseKey = try MailDatabaseKey.generate()
        } catch let failure as MailAccountFailure {
            throw failure
        } catch {
            throw MailAccountFailure(title: "Couldn't verify the account.", detail: keychainDetail(error))
        }
        let result = await core.verify(account.config(password: loginPassword, databaseKey: databaseKey))
        guard !Task.isCancelled else { throw MailAccountFailure(title: "Verification cancelled.") }
        guard result.ok else { throw MailAccountFailure(verificationCode: result.code, preset: preset) }
        if let failure = validationFailure(account, replacing: original) { throw failure }
        return MailAccountReview(account: account, original: original, password: password)
    }

    private func keychainDetail(_ error: any Error) -> String {
        (error as? KeychainError)?.message ?? "Check that your login Keychain is unlocked."
    }
}
