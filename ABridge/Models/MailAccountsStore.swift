import Foundation
import Observation

/// Mail accounts for the Mail settings tab. Account settings persist in `AppSettings`; passwords
/// and database keys go straight to the Keychain and are never kept on this store.
@Observable
@MainActor
final class MailAccountsStore {
    private(set) var statuses: [String: MailAccountStatus] = [:]
    /// Accounts the server started without because their Keychain items couldn't be read.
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

    func status(for account: MailAccount) -> MailAccountStatus? {
        statuses[account.identifier]
    }

    /// True when the server left the account out because its password or key couldn't be read.
    func needsPassword(_ account: MailAccount) -> Bool {
        unavailableAccountIDs.contains(account.identifier)
    }

    /// Verifies the account with the server, then saves it. Returns the failure to show, or nil.
    func addAccount(_ draft: MailAccountDraft, password: String) async -> MailAccountFailure? {
        guard !isVerifying else { return nil }
        guard !password.isEmpty else { return MailAccountFailure(.missingPassword) }
        let identifier = MailAccountIdentifier.make(excluding: Set(accounts.map(\.identifier)))
        let account: MailAccount
        switch draft.account(identifier: identifier) {
        case let .success(built):
            account = built
        case let .failure(error):
            return MailAccountFailure(error)
        }
        guard !accounts.contains(where: { $0.address.caseInsensitiveCompare(account.address) == .orderedSame }) else {
            return MailAccountFailure(.duplicateAddress)
        }

        if let failure = await verify(account, password: password, preset: draft.preset) {
            return failure
        }

        do {
            try credentials.savePassword(password, for: identifier)
            _ = try credentials.loadOrCreateDatabaseKey(for: identifier)
        } catch {
            try? credentials.deleteCredentials(for: identifier)
            return MailAccountFailure(
                title: "Couldn't save the account to the Keychain.",
                detail: keychainDetail(error)
            )
        }

        appSettings.mailAccounts.append(account)
        await applyAccountsChange()
        return nil
    }

    /// Verifies the new password with the server, then replaces the saved one.
    func changePassword(_ password: String, for account: MailAccount) async -> MailAccountFailure? {
        guard !isVerifying else { return nil }
        guard !password.isEmpty else { return MailAccountFailure(.missingPassword) }
        if let failure = await verify(account, password: password, preset: .matching(account)) {
            return failure
        }
        do {
            try credentials.savePassword(password, for: account.identifier)
            unavailableAccountIDs.remove(account.identifier)
        } catch {
            return MailAccountFailure(
                title: "Couldn't save the password to the Keychain.",
                detail: keychainDetail(error)
            )
        }
        await applyAccountsChange()
        return nil
    }

    func setAllowWrite(_ allowed: Bool, for account: MailAccount) async {
        await update(account) { $0.allowWrite = allowed }
    }

    func setAllowSend(_ allowed: Bool, for account: MailAccount) async {
        await update(account) { $0.allowSend = allowed }
    }

    /// Saves the account's label, sender name, and aliases, trimmed; an empty sender name inherits
    /// the name on sent mail. Aliases drop empty entries, repeats, and the account's own address.
    func setIdentity(label: String, senderName: String, aliases: [String], for account: MailAccount) async {
        await update(account) {
            $0.displayName = label.trimmingCharacters(in: .whitespacesAndNewlines)
            $0.senderName = senderName.trimmingCharacters(in: .whitespacesAndNewlines)
            $0.aliases = MailAccount.normalizedAliases(aliases, address: $0.address)
        }
    }

    /// Restarts the server without the account, then deletes its Keychain items and its local
    /// cache. Mail on the server is untouched.
    func removeAccount(_ account: MailAccount) async {
        lastError = nil
        busyAccountIDs.insert(account.identifier)
        defer { busyAccountIDs.remove(account.identifier) }

        appSettings.mailAccounts.removeAll { $0.identifier == account.identifier }
        statuses[account.identifier] = nil
        await applyAccountsChange()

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

    private func update(_ account: MailAccount, change: (inout MailAccount) -> Void) async {
        guard let index = appSettings.mailAccounts.firstIndex(where: { $0.identifier == account.identifier }) else {
            return
        }
        lastError = nil
        var updated = appSettings.mailAccounts[index]
        change(&updated)
        guard updated != appSettings.mailAccounts[index] else { return }
        appSettings.mailAccounts[index] = updated
        await applyAccountsChange()
    }

    private func verify(
        _ account: MailAccount,
        password: String,
        preset: MailAccountPreset
    ) async -> MailAccountFailure? {
        isVerifying = true
        defer { isVerifying = false }
        let databaseKey: String
        do {
            // Verification opens no cache; a throwaway key keeps the Keychain untouched until it succeeds.
            databaseKey = try MailDatabaseKey.generate()
        } catch {
            return MailAccountFailure(title: "Couldn't verify the account.", detail: keychainDetail(error))
        }
        let result = await core.verify(account.config(password: password, databaseKey: databaseKey))
        guard !result.ok else { return nil }
        return MailAccountFailure(verificationCode: result.code, message: result.message, preset: preset)
    }

    private func keychainDetail(_ error: any Error) -> String {
        (error as? KeychainError)?.message ?? error.localizedDescription
    }
}
