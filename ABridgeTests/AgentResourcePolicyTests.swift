@testable import ABridge
import Foundation
import Testing

@MainActor
struct AgentResourcePolicyTests {
    private nonisolated static let scoped: [ProviderPermissionKind] = [.contacts, .messages, .notes]
    private let edit = "contacts_update_contact"
    private let host = RemoteHost(secret: Data(repeating: 3, count: 64), regionId: 7)
    private var grants: OSAccessGrantSnapshot

    init() {
        grants = OSAccessGrantSnapshot(from: TestStores.appStore())
        grants.contacts = true
        grants.contactsWrite = true
        grants.folders = [.messages: .granted, .notes: .granted, .attachments: .granted]
        grants.notesAutomationAllowsWrite = true
        grants.messagesAutomationAllowsWrite = true
    }

    private func bot(_ key: String, _ permissions: [String: BotGrant] = [:]) -> BotProfile {
        BotProfile(
            id: "agent-\(key)", name: "Agent \(key)", client: "custom",
            token: "ab_live_" + String(repeating: key, count: 43),
            issued: Date(timeIntervalSinceReferenceDate: 800_000_000), permissions: permissions
        )
    }

    private func everyTool(_ kind: ProviderPermissionKind, resources: Set<String>?) -> BotGrant {
        BotGrant(enabled: true, tools: Set(kind.botTools.map(\.id)), resources: resources)
    }

    private func remote(_ bot: BotProfile, paused: Bool) -> RemoteAccess {
        var device = RemoteDevice(id: String(repeating: "a", count: 64), name: "Laptop", botID: bot.id)
        device.isPaused = paused
        return RemoteAccess(host: host, devices: [device])
    }

    private func access(_ bot: BotProfile, experimental: Bool = true) throws -> BotAccess {
        try #require(BotPolicy.access(for: bot, grants: grants, experimental: experimental, accounts: []))
    }

    private func scope(_ kind: ProviderPermissionKind, in access: BotAccess) -> [String]? {
        switch kind {
        case .contacts: access.contactIds
        case .messages: access.chatIds
        case .notes: access.noteFolderIds
        default: nil
        }
    }

    private func fields(_ raw: String) throws -> [String: Any] {
        try #require(JSONSerialization.jsonObject(with: Data(raw.utf8)) as? [String: Any])
    }

    private func text(_ json: [String: Any]) throws -> String {
        try #require(String(bytes: JSONSerialization.data(withJSONObject: json), encoding: .utf8))
    }

    /// Rewrites one saved grant, or removes it when `change` returns nil.
    private func changing(
        _ kind: ProviderPermissionKind, ofProfile index: Int, in json: [String: Any],
        _ change: ([String: Any]) -> [String: Any]?
    ) throws -> [String: Any] {
        var json = json
        var profiles = try #require(json["profiles"] as? [[String: Any]])
        var permissions = try #require(profiles[index]["permissions"] as? [String: [String: Any]])
        permissions[kind.rawValue] = try change(#require(permissions[kind.rawValue]))
        profiles[index]["permissions"] = permissions
        json["profiles"] = profiles
        return json
    }

    @Test
    func onlyChatsFoldersAndCardsHaveAnAgentSelection() {
        #expect(Set(ProviderPermissionKind.allCases.filter(\.hasAgentSelection)) == Set(Self.scoped))
    }

    @Test
    func selectedAccessLeavesOutEveryActionThatReachesBeyondIt() {
        func allowed(_ kind: ProviderPermissionKind) -> Set<String> {
            Set(kind.botTools.filter { !$0.requiresAllResources }.map(\.id))
        }
        #expect(allowed(.contacts) == [
            "contacts_list_contacts", "contacts_search_contacts", "contacts_get_contact", edit,
            "contacts_delete_contact",
        ])
        #expect(allowed(.messages) == Set(ProviderPermissionKind.messages.botTools.map(\.id)))
        #expect(Set(ProviderPermissionKind.notes.botTools.map(\.id)).subtracting(allowed(.notes)) == [
            "notes_create_folder", "notes_delete_folder", "notes_delete_note",
        ])
    }

    @Test(arguments: scoped)
    func eachAgentGetsOnlyItsOwnSortedSelection(kind: ProviderPermissionKind) throws {
        let first = try access(bot("a", [kind.rawValue: everyTool(kind, resources: ["two", "one"])]))
        let second = try access(bot("b", [kind.rawValue: everyTool(kind, resources: ["three"])]))
        #expect(scope(kind, in: first) == ["one", "two"])
        #expect(scope(kind, in: second) == ["three"])
        #expect(first.toolNames == kind.botTools.filter { !$0.requiresAllResources }.map(\.id))
        for other in Self.scoped where other != kind {
            #expect(scope(other, in: first) == [], "An app without a grant must not read as All")
        }
    }

    @Test(arguments: scoped)
    func onlyAnEnabledUnscopedGrantMeansAll(kind: ProviderPermissionKind) throws {
        var profile = bot("a", [kind.rawValue: everyTool(kind, resources: nil)])
        let all = try access(profile)
        #expect(scope(kind, in: all) == nil)
        #expect(all.toolNames == kind.botTools.map(\.id))
        profile.permissions[kind.rawValue]?.enabled = false
        #expect(try scope(kind, in: access(profile)) == [])
        #expect(try access(profile).toolNames.isEmpty)
        profile.permissions[kind.rawValue] = everyTool(kind, resources: [])
        #expect(try scope(kind, in: access(profile)) == [])
        #expect(try access(profile).toolNames.isEmpty)
        profile.permissions[kind.rawValue] = nil
        #expect(try scope(kind, in: access(profile)) == [])
    }

    @Test
    func aSelectionWithOnlyUnavailableActionsGrantsNothing() throws {
        let result = try access(bot("a", [
            "contacts": BotGrant(enabled: true, tools: ["contacts_create_contact"], resources: ["card"]),
        ]))
        #expect(result.toolNames.isEmpty)
        #expect(result.contactIds == [])
    }

    @Test(arguments: scoped)
    mutating func aSelectionNeverBypassesTheMacPermission(kind: ProviderPermissionKind) throws {
        grants = OSAccessGrantSnapshot(from: TestStores.appStore())
        grants.contacts = false
        grants.contactsWrite = false
        grants.folders = [:]
        let result = try access(bot("a", [kind.rawValue: everyTool(kind, resources: ["one"])]))
        #expect(result.toolNames.isEmpty)
        #expect(scope(kind, in: result) == [])
    }

    @Test(arguments: [ProviderPermissionKind.messages, .notes])
    func aSelectionNeverBypassesTheExperiment(kind: ProviderPermissionKind) throws {
        let profile = bot("a", [kind.rawValue: everyTool(kind, resources: ["one"])])
        let result = try access(profile, experimental: false)
        #expect(result.toolNames.isEmpty)
        #expect(scope(kind, in: result) == [])
    }

    @Test
    func aRevokedAgentKeepsItsSelectionWithoutAccess() throws {
        var profile = bot("a", ["notes": everyTool(.notes, resources: ["folder"])])
        profile.token = nil
        #expect(BotPolicy.access(for: profile, grants: grants, experimental: true, accounts: []) == nil)
        let saved = try BotRecord(validating: [profile]).encoded()
        #expect(try BotRecord.decode(saved, accounts: []).record.profiles == [profile])
    }

    @Test
    func duplicatingCopiesTheSelectionAndAskThenKeepsThemSeparate() throws {
        let original = bot("a", [
            "contacts": BotGrant(enabled: true, tools: [edit], resources: ["card"], askTools: [edit]),
        ])
        var copy = try BotStore.newProfile(name: "Copy", client: "custom", copying: original)
        #expect(copy.permissions == original.permissions)
        copy.permissions["contacts"]?.resources = ["other"]
        let saved = try BotRecord(validating: [original, copy]).encoded()
        let loaded = try BotRecord.decode(saved, accounts: []).record.profiles
        let results = try loaded.map { try access($0) }
        #expect(results.map(\.contactIds) == [["card"], ["other"]])
        #expect(results.map { $0.approvals?.toolNames } == [[edit], [edit]])
    }

    @Test(arguments: [false, true], [false, true])
    func selectionsUseVersionsOlderAppsRefuse(asks: Bool, paused: Bool) throws {
        var profile = bot("a", ["contacts": BotGrant(enabled: true, tools: [edit], askTools: asks ? [edit] : nil)])
        let access = remote(profile, paused: paused)
        let plain = (asks ? 3 : 2) + (paused ? 2 : 0)
        let all = try fields(BotRecord(validating: [profile], remote: access).encoded())
        #expect(all["version"] as? Int == plain)
        #expect(all["resourceScopes"] == nil)
        for resources in [Set<String>(), ["card"]] {
            profile.permissions["contacts"]?.resources = resources
            let raw = try BotRecord(validating: [profile], remote: access).encoded()
            let json = try fields(raw)
            #expect(json["version"] as? Int == plain + 4)
            #expect(json["resourceScopes"] as? [String: [String]] == [profile.id: ["contacts"]])
            let (record, migrated) = try BotRecord.decode(raw, accounts: [])
            #expect(record.profiles == [profile])
            #expect(record.remote == access)
            #expect(migrated == false)
        }
    }

    @Test
    func otherAppsWithSelectionsKeepTheirVersion() throws {
        let profile = bot("a", [
            "reminders": BotGrant(enabled: true, tools: ["eventkit_reminders_get_reminder"], resources: ["work"]),
            "mail": .mail(["work0001": ["mail_get_message"]]),
        ])
        let json = try fields(BotRecord(validating: [profile]).encoded())
        #expect(json["version"] as? Int == 2)
        #expect(json["resourceScopes"] == nil)
    }

    @Test
    func aDamagedSelectionNeverBecomesAll() throws {
        let read = "contacts_get_contact"
        let raw = try BotRecord(validating: [
            bot("a", ["contacts": BotGrant(enabled: true, tools: [read], resources: ["card"])]),
            bot("b", [
                "contacts": BotGrant(enabled: true, tools: [read], resources: []),
                "notes": everyTool(.notes, resources: nil),
            ]),
        ]).encoded()
        #expect(try BotRecord.decode(raw, accounts: []).migrated == false)
        let json = try fields(raw)
        // The other agent keeps its selection, so the version alone cannot reveal the loss.
        var damaged = try [
            changing(.contacts, ofProfile: 0, in: json) { $0.filter { $0.key != "resources" } },
            changing(.contacts, ofProfile: 1, in: json) { $0.merging(["resources": NSNull()]) { $1 } },
            changing(.contacts, ofProfile: 1, in: json) { _ in nil },
            changing(.notes, ofProfile: 1, in: json) { $0.merging(["resources": ["folder"]]) { $1 } },
        ]
        let manifests: [Any?] = [
            nil, NSNull(), [String: [String]](), ["agent-a": ["contacts"]],
            ["agent-a": ["contacts"], "agent-b": ["contacts", "notes"]],
        ]
        for manifest in manifests {
            var changed = json
            changed["resourceScopes"] = manifest
            damaged.append(changed)
        }
        for version in [2, 7, 8] {
            var changed = json
            changed["version"] = version
            damaged.append(changed)
        }
        for value in damaged {
            let saved = try text(value)
            #expect(throws: BotStoreError.invalidProfile) { try BotRecord.decode(saved, accounts: []) }
        }
    }

    @Test
    func pausedSelectionRecordsMustStateEveryPause() throws {
        let profile = bot("a", ["notes": everyTool(.notes, resources: ["folder"])])
        var json = try fields(BotRecord(validating: [profile], remote: remote(profile, paused: true)).encoded())
        var saved = try #require(json["remote"] as? [String: Any])
        var devices = try #require(saved["devices"] as? [[String: Any]])
        var second = try #require(devices.first)
        second["id"] = String(repeating: "b", count: 64)
        second["isPaused"] = nil
        devices.append(second)
        saved["devices"] = devices
        json["remote"] = saved
        let raw = try text(json)
        #expect(throws: DecodingError.self) { try BotRecord.decode(raw, accounts: []) }
    }

    @Test(arguments: [false, true])
    func selectionRecordsNeverEnterTheOldPairingMigration(paused: Bool) throws {
        let profile = bot("a", ["notes": everyTool(.notes, resources: ["folder"])])
        let access = remote(profile, paused: paused)
        let raw = try BotRecord(validating: [profile], remote: access).encoded()
        let tunnel = OpenAITunnel(
            id: "tunnel_" + String(repeating: "a", count: 32), issued: profile.issued, mode: .active
        )
        #expect(throws: BotStoreError.invalidProfile) {
            try BotRecord.decode(raw, accounts: [], tunnels: [profile.id: tunnel])
        }
        var json = try fields(raw)
        var saved = try #require(json["remote"] as? [String: Any])
        var devices = try #require(saved["devices"] as? [[String: Any]])
        var second = try #require(devices.first)
        second["id"] = String(repeating: "b", count: 64)
        devices.append(second)
        saved["devices"] = devices
        json["remote"] = saved
        let repeated = try text(json)
        #expect(throws: BotStoreError.invalidProfile) { try BotRecord.decode(repeated, accounts: []) }
    }

    @Test(arguments: 1 ... 5)
    func oldSelectionsThatGrantedNothingStayOff(version: Int) throws {
        let asks = version == 3 || version == 5
        let paused = version > 3
        var profile = bot("a", [
            "contacts": BotGrant(enabled: true, tools: [edit], resources: ["card"], askTools: asks ? [edit] : nil),
            "messages": everyTool(.messages, resources: []),
            "notes": everyTool(.notes, resources: nil),
            "reminders": BotGrant(enabled: true, tools: ["eventkit_reminders_get_reminder"], resources: ["work"]),
        ])
        let access = version == 1 ? nil : remote(profile, paused: paused)
        var json = try fields(BotRecord(validating: [profile], remote: access).encoded())
        json["version"] = version
        json["resourceScopes"] = nil
        let isolated = try IsolatedDefaults()
        let settings = AppSettings(defaults: isolated.defaults)
        let storage = MockBearerTokenStore()
        try storage.saveBearerToken(text(json))
        for key in ["contacts", "messages"] {
            profile.permissions[key]?.enabled = false
            profile.permissions[key]?.resources = []
        }
        // The second launch reads the upgraded record.
        for _ in 1 ... 2 {
            let store = BotStore(settings: settings, calendars: nil, storage: storage)
            #expect(store.loadError == nil)
            #expect(store.profiles == [profile])
            #expect(store.remote == access)
        }
        let saved = try fields(#require(try storage.loadBearerToken()))
        #expect(saved["version"] as? Int == max(version, 2) + 4)
        #expect(try self.access(profile).noteFolderIds == nil)
    }

    @Test
    func disablingAnOldSelectionStillLimitsRepeatedPairings() throws {
        let profile = bot("a", ["contacts": BotGrant(enabled: true, tools: [edit], resources: ["card"])])
        var json = try fields(BotRecord(validating: [profile], remote: remote(profile, paused: false)).encoded())
        json["version"] = 2
        json["resourceScopes"] = nil
        var saved = try #require(json["remote"] as? [String: Any])
        saved["devices"] = ["a", "b"].map {
            ["id": String(repeating: $0, count: 64), "name": "Laptop", "botID": profile.id]
        }
        json["remote"] = saved
        let (record, migrated) = try BotRecord.decode(text(json), accounts: [])
        #expect(migrated)
        #expect(record.remote == remote(profile, paused: false))
        #expect(record.profiles.first?.grant(for: .contacts) == BotGrant(tools: [edit], resources: []))
    }
}
