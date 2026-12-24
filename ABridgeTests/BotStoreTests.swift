@testable import ABridge
import Foundation
import Testing

@Suite("Bot identity and credentials")
@MainActor
struct BotStoreTests {
    private let settings: AppSettings
    private let storage = MockBearerTokenStore()

    init() throws {
        let defaults = try #require(UserDefaults(suiteName: "BotStoreTests.\(UUID().uuidString)"))
        settings = AppSettings(defaults: defaults)
    }

    private func open() -> BotStore {
        BotStore(settings: settings, calendars: nil, storage: storage)
    }

    @Test
    func missingCredentialNeverCreatesAccessEvenWithOldSettings() throws {
        #expect(open().profiles.isEmpty)
        let suite = "BotStoreTests.missing.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set(true, forKey: "mcpEnabled")
        defaults.set(["contacts-read"], forKey: "savedCapabilityIDs")
        let store = BotStore(settings: AppSettings(defaults: defaults), calendars: nil, storage: storage)
        #expect(store.profiles.isEmpty)
        #expect(try storage.loadBearerToken() == nil)
    }

    @Test(arguments: ["A1B2C3D4E5F6789012345678901234AB", "ab_live_" + String(repeating: "A", count: 43)])
    func previousClientsKeepTheirTokenAndScopeOnlyOnce(token: String) throws {
        let suite = "BotStoreTests.legacy.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set(["contacts-read"], forKey: "savedCapabilityIDs")
        let calendars = CalendarSharingStore(defaults: defaults) { _ in [] }
        calendars.setSharedIdentifiers(["work"], for: .reminderLists)
        try storage.saveBearerToken(token)
        let store = BotStore(settings: AppSettings(defaults: defaults), calendars: calendars, storage: storage)
        let bot = try #require(store.profiles.first)
        #expect(bot.name == "Default")
        #expect(bot.token == token)
        #expect(bot.grant(for: .contacts).tools.contains("contacts_list_contacts"))
        #expect(bot.grant(for: .reminders).resources == ["work"])
        #expect(open().profiles == [bot])

        var revoked = bot
        revoked.token = nil
        try store.replace([revoked])
        #expect(open().profiles == [revoked])
        #expect(try storage.loadBearerToken()?.contains(token) == false)
        try store.replace([])
        #expect(open().profiles.isEmpty)
        #expect(try storage.loadBearerToken() != nil)
    }

    @Test
    func duplicateAndRenewKeepIndependentGrantsAndSecretsAcrossRestarts() throws {
        let store = open()
        var first = try BotStore.newProfile(name: "  Work\n", client: "codex")
        #expect(first.name == "Work")
        #expect(first.grant(for: .mail) == BotGrant())
        first.permissions["mail"] = .mail(["work0001": ["mail_list_threads"]])
        var copy = try BotStore.newProfile(name: "Personal", client: "custom", copying: first)
        #expect(first.id != copy.id)
        #expect(first.token != copy.token)
        #expect(copy.permissions == first.permissions)
        copy.permissions["mail"] = nil
        try store.replace([first, copy])
        let renewed = try BotStore.renew(first)
        #expect(renewed.id == first.id)
        #expect(renewed.permissions == first.permissions)
        #expect(renewed.mailTools == ["work0001": ["mail_list_threads"]])
        #expect(renewed.token != first.token)
        #expect(renewed.token?.hasPrefix("ab_live_") == true)
        try store.replace([renewed, copy])
        #expect(open().profiles == [renewed, copy])
        let oldToken = try #require(first.token)
        #expect(try storage.loadBearerToken()?.contains(oldToken) == false)
    }

    @Test
    func grokBotAgentsPersistWithoutAccessAndWithSeparateCredentials() throws {
        let first = try BotStore.newProfile(name: "Grok Bot", client: "grok-bot")
        let second = try BotStore.newProfile(name: "Grok Bot 2", client: "grok-bot")
        let local = try BotStore.newProfile(name: "Terminal", client: "grok")
        try open().replace([first, second, local])
        let restored = open().profiles
        #expect(restored == [first, second, local])
        #expect(restored.map(\.client) == ["grok-bot", "grok-bot", "grok"])
        for profile in restored {
            #expect(profile.permissions.isEmpty)
            #expect(profile.mailTools.isEmpty)
        }
        #expect(Set(restored.map(\.id)).count == 3)
        #expect(Set(restored.compactMap(\.token)).count == 3)
    }

    @Test(arguments: ["", "grokbot", "Grok Bot", "GROK-BOT", "grok-bot "])
    func unknownClientsAreNeverSaved(client: String) throws {
        #expect(throws: BotStoreError.invalidProfile) { try BotStore.newProfile(name: "Work", client: client) }
        let store = open()
        let bot = BotProfile(name: "Work", client: client, token: nil)
        #expect(throws: BotStoreError.invalidProfile) { try store.replace([bot]) }
        #expect(try storage.loadBearerToken() == nil)
    }

    @Test
    func suggestedNamesSkipExistingAgentsWhateverTheirCase() {
        let names = ["chief", "GROK BOT", "Grok Bot 2"]
        #expect(AddBotView.suggestedName(for: "grok-bot", avoiding: names) == "Grok Bot 3")
        #expect(AddBotView.suggestedName(for: "dot", avoiding: names) == "Chief 2")
        #expect(AddBotView.suggestedName(for: "grok-bot", avoiding: ["Chief"]) == "Grok Bot")
    }

    @Test(arguments: [" \n", String(repeating: "x", count: 49)])
    func creationAndEditsEnforceNameLength(name: String) throws {
        #expect(throws: BotStoreError.invalidName) { try BotStore.newProfile(name: name, client: "dot") }
        let store = open()
        var bot = try BotStore.newProfile(name: String(repeating: "x", count: 48), client: "dot")
        try store.replace([bot])
        bot.name = name
        #expect(throws: BotStoreError.invalidName) { try store.replace([bot]) }
        #expect(open().profiles.first?.name.count == 48)
    }

    @Test
    func invalidUpdatesDoNotChangeThePublishedOrStoredRecord() throws {
        let store = open()
        let first = try BotStore.newProfile(name: "Team", client: "dot")
        try store.replace([first])
        var other = try BotStore.newProfile(name: "Elsewhere", client: "pi")
        other.name = "  tEAM "
        #expect(throws: BotStoreError.duplicateName) { try store.replace([first, other]) }
        other.name = "Other"
        other.token = first.token
        #expect(throws: BotStoreError.invalidCredential) { try store.replace([first, other]) }
        #expect(throws: BotStoreError.invalidCredential) { try store.replace([other]) }
        other.token = ""
        #expect(throws: BotStoreError.invalidCredential) { try store.replace([first, other]) }
        let reusedID = BotProfile(id: first.id, name: "Other", client: "dot", token: nil)
        #expect(throws: BotStoreError.invalidProfile) { try store.replace([first, reusedID]) }
        #expect(store.profiles == [first])
        #expect(open().profiles == [first])
    }

    @Test(arguments: ["", "broken", "ab_live_short", "{\"profiles\":[", "[]", #"{"version":99,"profiles":[]}"#])
    func corruptOrUnknownRecordsAreNeverTreatedAsKeysOrOverwritten(raw: String) throws {
        try storage.saveBearerToken(raw)
        let store = open()
        #expect(store.profiles.isEmpty)
        #expect(store.loadError != nil)
        #expect(throws: BotStoreError.unavailable) { try store.replace([]) }
        #expect(try storage.loadBearerToken() == raw)
    }

    @Test
    func storedDuplicateCredentialsFailClosedWithoutDiscardingTheOriginal() throws {
        let token = try APIKeyFormatting.generateAPIKey()
        let raw = """
        {"version":1,"profiles":[
        {"id":"a","name":"First","client":"dot","token":"\(token)","issued":0,"permissions":{}},
        {"id":"b","name":"Second","client":"dot","token":"\(token)","issued":0,"permissions":{}}
        ]}
        """
        try storage.saveBearerToken(raw)
        let store = open()
        #expect(store.loadError != nil)
        #expect(store.profiles.isEmpty)
        #expect(try storage.loadBearerToken() == raw)
    }

    @Test
    func legacyKeyFreezesOnlyPermittedOperationsOnExistingAccounts() throws {
        var sender = MailTestSupport.account()
        sender.allowSend = true
        let reader = MailTestSupport.account(identifier: "reader01", address: "reader@example.com")
        settings.mailAccounts = [sender, reader]
        settings.saveCapabilityIDs(["mail-search", "mail-draft", "mail-send"])
        try storage.saveBearerToken(APIKeyFormatting.generateAPIKey())
        let bot = try #require(open().profiles.first)
        #expect(bot.mailTools == [
            sender.id: ["mail_search_messages", "mail_send_message", "mail_send_draft"],
            reader.id: ["mail_search_messages"],
        ])
        settings.mailAccounts.append(MailTestSupport.account(identifier: "new00001", address: "new@example.com"))
        #expect(open().profiles == [bot])
    }

    @Test
    func flatMailMigrationFreezesAllOrSelectedUsableAccountsEvenWhenPaused() throws {
        var writer = MailTestSupport.account()
        writer.allowWrite = true
        var sender = MailTestSupport.account(identifier: "sender01", address: "sender@example.com")
        sender.allowSend = true
        var broken = MailTestSupport.account(identifier: "broken01", address: "broken@example.com")
        broken.requiresVerification = true
        settings.mailAccounts = [writer, sender, broken]
        let raw = """
        {"version":1,"profiles":[
        {"id":"a","name":"All","client":"dot","issued":0,"permissions":{"mail":{"enabled":true,
        "tools":["mail_get_message","mail_create_draft","mail_send_message","unknown"]}}},
        {"id":"b","name":"Some","client":"dot","issued":0,"permissions":{"mail":{"enabled":false,
        "tools":["mail_send_message","mail_delete_messages","mail_update_messages"],
        "resources":["jpark001","missing1"]}}}
        ]}
        """
        try storage.saveBearerToken(raw)
        let migrated = open().profiles
        let all = try #require(migrated.first)
        let some = try #require(migrated.last)
        #expect(all.mailTools == [
            writer.id: ["mail_get_message", "mail_create_draft"],
            sender.id: ["mail_get_message", "mail_send_message"],
        ])
        #expect(some.mailTools == [writer.id: ["mail_delete_messages", "mail_update_messages"]])
        #expect(some.grant(for: .mail).enabled == false)
        writer.allowSend = true
        broken.requiresVerification = false
        let added = MailTestSupport.account(identifier: "missing1", address: "new@example.com")
        settings.mailAccounts = [writer, sender, broken, added]
        #expect(open().profiles == migrated)
    }

    @Test
    func removalStripsOnlyOneAccountAcrossActivePausedAndRevokedBots() throws {
        let store = open()
        var active = try BotStore.newProfile(name: "Active", client: "dot")
        active.permissions["mail"] = .mail(["account1": ["mail_send_message"], "account2": ["mail_get_message"]])
        active.permissions["contacts"] = BotGrant(enabled: true, tools: ["contacts_get_contact"])
        var paused = try BotStore.newProfile(name: "Paused", client: "dot", copying: active)
        paused.permissions["mail"]?.enabled = false
        var revoked = BotProfile(name: "Revoked", client: "dot", token: nil)
        revoked.permissions["mail"] = .mail(["account1": ["mail_send_message"]])
        try store.replace([active, paused, revoked])
        try store.removeMailAccess(for: "account1")
        active.permissions["mail"] = .mail(["account2": ["mail_get_message"]])
        paused.permissions["mail"] = .mail(["account2": ["mail_get_message"]], enabled: false)
        revoked.permissions["mail"] = nil
        #expect(store.profiles == [active, paused, revoked])
        #expect(open().profiles == store.profiles)
    }

    @Test
    func failedMailRemovalPublishesNothingAndAbsentAccountNeedsNoWrite() throws {
        var profile = try BotStore.newProfile(name: "Active", client: "dot")
        profile.permissions["mail"] = .mail(["account1": ["mail_get_message"]])
        let storage = try ReadOnlyBotStorage(raw: BotRecord(validating: [profile]).encoded())
        let store = BotStore(settings: settings, calendars: nil, storage: storage)
        try store.removeMailAccess(for: "account2")
        #expect(throws: BotStoreError.saveFailed) { try store.removeMailAccess(for: "account1") }
        #expect(store.profiles == [profile])
    }

    @Test
    func inconsistentMailScopeCannotBeExpandedByRemovingAnotherAccount() throws {
        let store = open()
        var profile = try BotStore.newProfile(name: "Active", client: "dot")
        profile.permissions["mail"] = .mail(["account1": ["mail_get_message"], "account2": ["mail_send_message"]])
        profile.permissions["mail"]?.resources = ["account1"]
        #expect(throws: BotStoreError.invalidProfile) { try store.replace([profile]) }
        #expect(open().profiles.isEmpty)
    }

    @Test
    func failedFlatMigrationCannotPublishCredentialsOrClaimRemovalSucceeded() {
        let raw = """
        {"version":1,"profiles":[{"id":"a","name":"First","client":"dot","issued":0,
        "token":"11111111111111111111111111111111","permissions":{"mail":{"enabled":true,
        "tools":["mail_get_message"]}}}]}
        """
        settings.mailAccounts = [MailTestSupport.account()]
        let store = BotStore(settings: settings, calendars: nil, storage: ReadOnlyBotStorage(raw: raw))
        #expect(store.loadError != nil)
        #expect(store.profiles.isEmpty)
        #expect(throws: BotStoreError.unavailable) { try store.removeMailAccess(for: "jpark001") }
    }

    @Test
    func staleWriterCannotReinstateRevokedAccessOrRecreateMissingRecord() throws {
        let first = open()
        let bot = try BotStore.newProfile(name: "Work", client: "dot")
        try first.replace([bot])
        let stale = open()
        try first.replace([])
        #expect(throws: BotStoreError.unavailable) { try stale.replace([bot]) }
        #expect(stale.profiles.isEmpty)
        #expect(stale.loadError != nil)
        #expect(open().profiles.isEmpty)
        try storage.deleteBearerToken()
        #expect(throws: BotStoreError.unavailable) { try first.replace([bot]) }
        #expect(try storage.loadBearerToken() == nil)
    }

    @Test
    func storageSwitchMovesTheWholeRecordAndRefusesToClobberAnother() throws {
        let store = open()
        let active = try BotStore.newProfile(name: "Active", client: "dot")
        let revoked = BotProfile(name: "Revoked", client: "dot", token: nil)
        try store.replace([active, revoked])
        let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let file = FileBearerTokenStore(fileURL: directory.appending(path: "api-key"))
        try BearerTokenMigrator.migrate(from: storage, to: file)
        store.useStorage(file)
        #expect(try storage.loadBearerToken() == nil)
        #expect(BotStore(settings: settings, calendars: nil, storage: file).profiles == [active, revoked])
        try store.replace([revoked])
        try storage.saveBearerToken("another-record")
        #expect(throws: BotStoreError.unavailable) { try BearerTokenMigrator.migrate(from: file, to: storage) }
        #expect(try storage.loadBearerToken() == "another-record")
        #expect(BotStore(settings: settings, calendars: nil, storage: file).profiles == [revoked])
    }
}

private struct ReadOnlyBotStorage: BearerTokenPersisting {
    let raw: String

    func loadBearerToken() throws -> String? {
        raw
    }

    func saveBearerToken(_: String) throws {
        throw BotStoreError.saveFailed
    }

    func deleteBearerToken() throws {
        throw BotStoreError.saveFailed
    }
}
