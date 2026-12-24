@testable import ABridge
import Foundation
import Testing

@MainActor
struct BotApprovalPolicyTests {
    private let send = "mail_send_message"
    private let edit = "contacts_update_contact"

    @Test
    func savedRestrictionsFollowTheBotButNotOtherAccounts() throws {
        let work = MailTestSupport.account()
        let other = MailTestSupport.account(identifier: "jpark002", address: "other@example.com")
        var bot = try BotStore.newProfile(name: "Test", client: "custom")
        bot.permissions["contacts"] = BotGrant(enabled: true, tools: [edit], askTools: [edit])
        bot.permissions["mail"] = .mail([work.id: [send], other.id: [send]], asking: [work.id: [send]])
        let copy = try BotStore.newProfile(name: "Copy", client: "custom", copying: bot)
        let record = try BotRecord(validating: [bot, copy]).encoded()
        let json = try #require(JSONSerialization.jsonObject(with: Data(record.utf8)) as? [String: Any])
        #expect(json["version"] as? Int == 3)
        let loaded = try BotRecord.decode(record, accounts: [work, other]).record
        #expect(loaded.profiles.map(\.permissions) == [bot.permissions, bot.permissions])
        let store = BotStore(profiles: loaded.profiles)
        try store.removeMailAccess(for: other.id)
        for profile in store.profiles {
            #expect(profile.grant(for: .mail).mailAccountAsk == [work.id: [send]])
            #expect(profile.grant(for: .contacts).askTools == [edit])
        }
        try store.removeMailAccess(for: work.id)
        #expect(store.profiles.allSatisfy { $0.permissions["mail"] == nil })
    }

    @Test(arguments: [1, 2])
    func oldVersionsCannotEraseAnApprovalWhileMigrating(version: Int) throws {
        let account = MailTestSupport.account()
        var bot = try BotStore.newProfile(name: "Bot", client: "custom")
        bot.permissions["contacts"] = BotGrant(enabled: true, tools: [edit])
        bot.permissions["mail"] = .mail([account.id: [send]])
        let record = try BotRecord(validating: [bot]).encoded()
        var json = try #require(JSONSerialization.jsonObject(with: Data(record.utf8)) as? [String: Any])
        json["version"] = version
        let profiles = try #require(json["profiles"] as? [[String: Any]])
        var profile = try #require(profiles.first)
        var grants = try #require(profile["permissions"] as? [String: [String: Any]])
        if version == 1 { grants["mail"]?["mailAccountTools"] = nil }
        func decode(_ permissions: [String: [String: Any]]) throws {
            profile["permissions"] = permissions
            json["profiles"] = [profile]
            let raw = try JSONSerialization.data(withJSONObject: json)
            let text = try #require(String(bytes: raw, encoding: .utf8))
            _ = try BotRecord.decode(text, accounts: [account])
        }
        try decode(grants)
        let fields: [String: (String, Any)] = [
            "contacts": ("askTools", [edit]), "mail": ("mailAccountAsk", [account.id: [send]]),
        ]
        for (provider, (key, required)) in fields {
            for value in [required, NSNull()] {
                var invalid = grants
                invalid[provider]?[key] = value
                #expect(throws: BotStoreError.invalidProfile) { try decode(invalid) }
            }
        }
    }

    @Test
    func versionThreeCannotLoseTheLastApproval() throws {
        let bot = try BotStore.newProfile(name: "Bot", client: "custom")
        let record = try BotRecord(validating: [bot]).encoded()
        var json = try #require(JSONSerialization.jsonObject(with: Data(record.utf8)) as? [String: Any])
        json["version"] = 3
        let raw = try JSONSerialization.data(withJSONObject: json)
        let text = try #require(String(bytes: raw, encoding: .utf8))
        #expect(throws: BotStoreError.invalidProfile) {
            try BotRecord.decode(text, accounts: [])
        }
    }

    @Test
    func invalidRestrictionsCannotTurnIntoDirectGrants() throws {
        var bot = try BotStore.newProfile(name: "Bot", client: "custom")
        bot.permissions["contacts"] = BotGrant(enabled: true, tools: [edit], askTools: ["contacts_delete_contact"])
        #expect(throws: BotStoreError.invalidProfile) { try BotRecord(validating: [bot]) }
        bot.permissions = ["mail": .mail(["work0001": [send]])]
        bot.permissions["mail"]?.mailAccountAsk = ["work0002": [send]]
        #expect(throws: BotStoreError.invalidProfile) { try BotRecord(validating: [bot]) }
        let calendar = "eventkit_calendars_delete_calendar"
        bot.permissions = [ProviderPermissionKind.calendarsAndEvents.rawValue: BotGrant(
            enabled: true, tools: [calendar], askTools: [calendar]
        )]
        #expect(throws: BotStoreError.invalidProfile) { try BotRecord(validating: [bot]) }
    }

    @Test
    func effectiveAskNeverEnablesAccessAndPresetsKeepSurvivingDecisions() throws {
        let account = MailTestSupport.account()
        let other = MailTestSupport.account(identifier: "jpark002", address: "other@example.com")
        var bot = try BotStore.newProfile(name: "Bot", client: "custom")
        bot.permissions["contacts"] = BotGrant(enabled: true, tools: [edit], askTools: [edit])
        let save = "mail_create_draft"
        bot.permissions["mail"] = .mail([account.id: [send, save], other.id: [send]], asking: [account.id: [send]])
        var grants = OSAccessGrantSnapshot(from: TestStores.appStore())
        grants.contactsWrite = false
        let inactive = try #require(BotPolicy.access(for: bot, grants: grants, experimental: true, accounts: [other]))
        #expect(inactive.toolNames == [send])
        #expect(inactive.approvals == nil)
        grants.contactsWrite = true
        let active = try #require(BotPolicy.access(
            for: bot, grants: grants, experimental: true, accounts: [account, other]
        ))
        #expect(active.approvals?.toolNames == [edit])
        #expect(active.approvals?.mailAccountTools == [account.id: [send]])
        for (working, failed) in [(account, other), (other, account)] {
            let partial = MailLaunchAccounts(
                configs: [working.config(password: "fixture", databaseKey: "fixture")],
                unavailableIdentifiers: [failed.id]
            ).restrictingMail(in: [active])
            let survivor = try #require(partial.first)
            #expect(survivor.toolNames.contains(send))
            #expect(survivor.toolNames.contains(save) == (working.id == account.id))
            #expect(Set(survivor.mailAccountTools.keys) == [working.id])
            #expect(Set(survivor.mailAccountTools[working.id] ?? []) ==
                (working.id == account.id ? [send, save] : [send]))
            let expected = working.id == account.id ? [working.id: [send]] : [:]
            #expect(survivor.approvals?.mailAccountTools == expected)
        }
        let reduced = MailLaunchAccounts(configs: [], unavailableIdentifiers: [account.id, other.id])
            .restrictingMail(in: [active])
        #expect(reduced.first?.approvals?.mailAccountTools.isEmpty == true)
        #expect(reduced.first?.toolNames == [edit])
        let full = BotGrant(enabled: true, tools: [edit, "contacts_delete_contact"])
        #expect(full.preservingAsk(from: bot.grant(for: .contacts)).askTools == [edit])
        let preset = BotGrant.mail([account.id: [send], other.id: [send]])
        #expect(preset.preservingAsk(from: bot.grant(for: .mail)).mailAccountAsk == [account.id: [send]])
        let read = BotGrant.mail([account.id: ["mail_get_message"]])
        #expect(read.preservingAsk(from: bot.grant(for: .mail)).mailAccountAsk == nil)
    }
}
