@testable import ABridge
import Foundation
import Testing

@MainActor
struct RemoteMigrationTests {
    let isolated: IsolatedDefaults
    let settings: AppSettings
    let storage = MockBearerTokenStore()
    let host = RemoteHost(secret: Data(repeating: 3, count: 64), regionId: 7)
    let edit = "contacts_update_contact"

    init() throws {
        isolated = try IsolatedDefaults()
        settings = AppSettings(defaults: isolated.defaults)
    }

    func open() -> BotStore {
        BotStore(settings: settings, calendars: nil, storage: storage)
    }

    func bot(_ key: String, client: String = "dot") -> BotProfile {
        BotProfile(
            id: "agent-\(key)", name: "Agent \(key)", client: client,
            token: "ab_live_" + String(repeating: key, count: 43),
            issued: Date(timeIntervalSinceReferenceDate: 800_000_000)
        )
    }

    func device(_ key: String, _ bot: BotProfile) -> RemoteDevice {
        RemoteDevice(id: String(repeating: key, count: 64), name: "Laptop", botID: bot.id)
    }

    func fields(_ device: RemoteDevice) -> [String: Any] {
        ["id": device.id, "name": device.name, "botID": device.botID]
    }

    /// Encodes devices exactly as given, without the checks a current record must pass.
    func record(
        _ bots: [BotProfile], devices: [[String: Any]], pending: String? = nil, version: Int? = nil,
        secret: Data = Data(repeating: 3, count: 64)
    ) throws -> String {
        let base = try BotRecord(validating: bots).encoded()
        var json = try #require(JSONSerialization.jsonObject(with: Data(base.utf8)) as? [String: Any])
        var remote: [String: Any] = ["secret": secret.base64EncodedString(), "regionID": 7, "devices": devices]
        remote["pendingPeer"] = pending
        json["remote"] = remote
        if let version { json["version"] = version }
        return try #require(String(bytes: JSONSerialization.data(withJSONObject: json), encoding: .utf8))
    }

    private func savedVersion() throws -> Int? {
        let raw = try #require(try storage.loadBearerToken())
        let json = try JSONSerialization.jsonObject(with: Data(raw.utf8)) as? [String: Any]
        return json?["version"] as? Int
    }

    @Test
    func editingADuplicateNeverChangesTheOriginalOrItsPairing() throws {
        let store = open()
        var original = bot("a")
        original.permissions["contacts"] = BotGrant(enabled: true, tools: [edit], askTools: [edit])
        try store.replace([original])
        try store.addRemoteDevice(device("a", original), host: host)
        var copy = try BotStore.newProfile(name: "Copy", client: "custom", copying: original)
        #expect(copy.permissions == original.permissions)
        let token = try #require(copy.token)
        #expect(token != original.token)
        try store.replace([original, copy])
        copy.permissions["contacts"] = BotGrant(enabled: true, tools: [edit, "contacts_get_contact"])
        try store.replace([original, copy])
        let restarted = open()
        #expect(restarted.profiles == [original, copy])
        #expect(restarted.profiles.first?.grant(for: .contacts).askTools == [edit])
        #expect(restarted.profiles.last?.grant(for: .contacts).askTools == nil)
        #expect(restarted.profiles.last?.token == token)
        #expect(restarted.device(for: original.id) == device("a", original))
        #expect(restarted.device(for: copy.id) == nil)
    }

    @Test
    func twoAgentsKeepSeparateComputersWithTheSameNameAfterRestart() throws {
        let store = open()
        let (one, two) = (bot("a"), bot("b"))
        try store.replace([one, two])
        try store.addRemoteDevice(device("a", one), host: host)
        try store.addRemoteDevice(device("b", two), host: host)
        let restarted = open()
        #expect(restarted.device(for: one.id) == device("a", one))
        #expect(restarted.device(for: two.id) == device("b", two))
    }

    @Test
    func pausePersistsWithoutForgettingTheHostOrOtherComputers() throws {
        let store = open()
        let (one, two) = (bot("a"), bot("b"))
        try store.replace([one, two])
        try store.addRemoteDevice(device("a", one), host: host)
        try store.addRemoteDevice(device("b", two), host: host)
        #expect(try savedVersion() == 2)
        try store.setPaused(true, for: device("a", one))
        #expect(try savedVersion() == 4)
        var restarted = open()
        #expect(restarted.remote?.devices.map(\.id) == [device("a", one).id, device("b", two).id])
        #expect(restarted.device(for: one.id)?.isPaused == true)
        #expect(restarted.remote?.peers.map(\.botId) == [two.id])
        try restarted.setPaused(true, for: device("b", two))
        restarted = open()
        #expect(restarted.remote?.peers.isEmpty == true)
        #expect(restarted.remote?.host == host)
        // The callers' snapshots predate the pause. They still name the same pairing.
        try restarted.setPaused(false, for: device("a", one))
        try restarted.removeRemoteDevice(device("b", two))
        #expect(open().remote?.devices == [device("a", one)])
        #expect(try savedVersion() == 2)
    }

    @Test
    func pausedAskRecordsKeepBothRestrictions() throws {
        let one = try savePausedAsk()
        #expect(try savedVersion() == 5)
        #expect(open().profiles == [one])
        #expect(open().device(for: one.id)?.isPaused == true)
        try open().setPaused(false, for: device("a", one))
        #expect(try savedVersion() == 3)
        #expect(open().profiles == [one])
    }

    @Test
    func aPausedRecordCannotLoseItsLastAskOrPause() throws {
        _ = try savePausedAsk()
        let raw = try #require(try storage.loadBearerToken())
        let saved = try #require(JSONSerialization.jsonObject(with: Data(raw.utf8)) as? [String: Any])

        var withoutAsk = saved
        var profiles = try #require(saved["profiles"] as? [[String: Any]])
        var grants = try #require(profiles[0]["permissions"] as? [String: [String: Any]])
        let droppedAsk = grants["contacts"]?.removeValue(forKey: "askTools")
        try #require(droppedAsk != nil)
        profiles[0]["permissions"] = grants
        withoutAsk["profiles"] = profiles

        var resumed = saved
        var remote = try #require(saved["remote"] as? [String: Any])
        var devices = try #require(remote["devices"] as? [[String: Any]])
        devices[0]["isPaused"] = false
        remote["devices"] = devices
        resumed["remote"] = remote

        var downgraded = saved
        downgraded["version"] = 4

        for json in [withoutAsk, resumed, downgraded] {
            let data = try JSONSerialization.data(withJSONObject: json)
            let damaged = try #require(String(bytes: data, encoding: .utf8))
            try storage.saveBearerToken(damaged)
            let store = open()
            #expect(store.loadError != nil)
            #expect(store.profiles.isEmpty)
            #expect(store.remote == nil)
            #expect(try storage.loadBearerToken() == damaged)
        }
    }

    private func savePausedAsk() throws -> BotProfile {
        let store = open()
        var one = bot("a")
        one.permissions["contacts"] = BotGrant(enabled: true, tools: [edit], askTools: [edit])
        try store.replace([one])
        try store.addRemoteDevice(device("a", one), host: host)
        try store.setPaused(true, for: device("a", one))
        return one
    }

    @Test(arguments: [false, true])
    func anOccupiedAgentRejectsASecondComputer(paused: Bool) throws {
        let store = open()
        let (one, two) = (bot("a"), bot("b"))
        try store.replace([one, two])
        try store.addRemoteDevice(device("a", one), host: host)
        try store.setPaused(paused, for: device("a", one))
        let raw = try storage.loadBearerToken()
        for rejected in [device("b", one), device("a", two)] {
            for pending in [false, true] {
                #expect(throws: BotStoreError.invalidProfile) {
                    try store.addRemoteDevice(rejected, host: host, pending: pending)
                }
            }
        }
        #expect(try storage.loadBearerToken() == raw)
        #expect(store.remote?.devices.count == 1)
    }

    @Test
    func damagedRecordsGrantNothingAndAreNotOverwritten() throws {
        let (one, two) = (bot("a"), bot("b"))
        let first = fields(device("a", one))
        let paused = first.merging(["isPaused": true]) { $1 }
        let null = first.merging(["isPaused": NSNull()]) { $1 }
        let unowned = fields(device("c", bot("c")))
        let damaged = try [
            record([one, two], devices: [paused], version: 2),
            record([one, two], devices: [first], version: 4),
            record([one, two], devices: [null]),
            record([one, two], devices: [paused, fields(device("b", two))], version: 4),
            record([one, two], devices: [paused, fields(device("b", one)).merging(["isPaused": false]) { $1 }],
                   version: 4),
            record([one, two], devices: [first, fields(device("a", two))]),
            // Extra devices are checked before they are dropped.
            record([one, two], devices: [first, fields(device("0", one))]),
            record([one, two], devices: [first, unowned]),
            record([one, two], devices: [first], pending: device("d", one).id),
            record([one, two], devices: [first, fields(device("b", one))], secret: Data(count: 64)),
        ]
        for (index, raw) in damaged.enumerated() {
            try storage.saveBearerToken(raw)
            let store = open()
            #expect(store.loadError != nil, "record \(index)")
            #expect(store.profiles.isEmpty, "record \(index)")
            #expect(store.remote == nil, "record \(index)")
            #expect(try storage.loadBearerToken() == raw, "record \(index)")
        }
    }

    @Test
    func extraComputersAreDroppedAfterUnconfirmedOnes() throws {
        var (one, two) = (bot("a"), bot("b", client: "custom"))
        one.permissions["contacts"] = BotGrant(enabled: true, tools: [edit], askTools: [edit])
        two.permissions["contacts"] = BotGrant(enabled: false, tools: [edit])
        let revoked = BotProfile(
            id: "revoked", name: "Revoked", client: "dot", token: nil, issued: one.issued
        )
        let saved = [device("d", one), device("a", one), device("b", two), device("c", one), device("e", two)]
        try storage.saveBearerToken(record(
            [one, two, revoked], devices: saved.map(fields), pending: device("d", one).id
        ))
        let store = open()
        #expect(store.loadError == nil)
        #expect(store.profiles == [one, two, revoked])
        #expect(store.remote?.devices == [device("a", one), device("b", two)])
        #expect(store.remote?.host == host)
        let normalized = try #require(try storage.loadBearerToken())
        for dropped in [device("c", one), device("d", one), device("e", two)] {
            #expect(normalized.contains(dropped.id) == false)
        }
        #expect(open().remote == store.remote)
        #expect(try storage.loadBearerToken() == normalized)
    }

    @Test
    func validRecordsAreNotRewritten() throws {
        let (one, two) = (bot("a"), bot("b"))
        let devices = [device("a", one), device("b", two)]
        for pending in [nil, device("b", two).id] {
            let raw = try record([one, two], devices: devices.map(fields), pending: pending)
            try storage.saveBearerToken(raw)
            #expect(open().remote?.devices == (pending == nil ? devices : [device("a", one)]))
            #expect(try storage.loadBearerToken() == raw)
        }
    }
}

/// Failed and stale writes, and renames.
extension RemoteMigrationTests {
    @Test
    func aMigrationThatCannotBeSavedPublishesNothing() throws {
        let one = bot("a")
        let raw = try record([one], devices: [device("a", one), device("b", one)].map(fields))
        let newer = try BotRecord(validating: []).encoded()
        try storage.saveBearerToken(raw)
        let tunnel = OpenAITunnel(id: "tunnel_" + String(repeating: "a", count: 32), issued: one.issued, mode: .active)
        let tunnels = [one.id: tunnel, "other": tunnel]
        settings.openAITunnels = tunnels
        let stores: [any BearerTokenPersisting] = [
            UnwritableStorage(raw: raw), RacingStorage(base: storage, newer: newer),
        ]
        for unsafe in stores {
            let store = BotStore(settings: settings, calendars: nil, storage: unsafe)
            #expect(store.loadError != nil)
            #expect(store.profiles.isEmpty)
            #expect(store.remote == nil)
        }
        #expect(settings.openAITunnels == tunnels)
        #expect(try storage.loadBearerToken() == newer)
    }

    @Test
    func failedOrStalePauseNeverReportsSuccess() throws {
        let (one, two) = (bot("a"), bot("b"))
        let raw = try record([one, two], devices: [fields(device("a", one))])
        let unwritable = BotStore(settings: settings, calendars: nil, storage: UnwritableStorage(raw: raw))
        #expect(throws: BotStoreError.saveFailed) { try unwritable.setPaused(true, for: device("a", one)) }
        #expect(unwritable.device(for: one.id)?.isPaused == false)

        try storage.saveBearerToken(raw)
        let store = open()
        for other in [device("a", two), device("b", one)] {
            #expect(throws: BotStoreError.invalidProfile) { try store.setPaused(true, for: other) }
        }
        let stale = open()
        try store.setPaused(true, for: device("a", one))
        #expect(throws: BotStoreError.unavailable) { try stale.setPaused(false, for: device("a", one)) }
        #expect(stale.remote == nil)
        #expect(open().device(for: one.id)?.isPaused == true)
    }

    @Test
    func renamingAPausedComputerChangesOnlyItsName() throws {
        let store = open()
        var one = bot("a")
        one.permissions["contacts"] = BotGrant(enabled: true, tools: [edit], askTools: [edit])
        let two = bot("b")
        try store.replace([one, two])
        let beforePause = device("a", one)
        try store.addRemoteDevice(beforePause, host: host)
        try store.addRemoteDevice(device("b", two), host: host)
        try store.setPaused(true, for: beforePause)
        try store.renameDevice(beforePause, to: "Desk")
        let renamed = RemoteDevice(id: beforePause.id, name: "Desk", botID: one.id, isPaused: true)
        for current in [store, open()] {
            #expect(current.loadError == nil)
            #expect(current.profiles == [one, two])
            #expect(current.remote == RemoteAccess(host: host, devices: [renamed, device("b", two)]))
        }
        try store.renameDevice(device("b", two), to: "Desk")
        #expect(open().remote?.devices.map(\.name) == ["Desk", "Desk"])
    }

    @Test
    func aRejectedOrFailedRenameChangesNothing() throws {
        let (one, two) = (bot("a"), bot("b"))
        let raw = try record([one, two], devices: [fields(device("a", one))])
        try storage.saveBearerToken(raw)
        let store = open()
        for other in [device("a", two), device("b", one)] {
            #expect(throws: BotStoreError.invalidProfile) { try store.renameDevice(other, to: "Desk") }
        }
        for name in ["", " Desk", "De\nsk", String(repeating: "a", count: 49)] {
            #expect(throws: BotStoreError.invalidProfile) { try store.renameDevice(device("a", one), to: name) }
        }
        #expect(store.remote?.devices == [device("a", one)])
        #expect(try storage.loadBearerToken() == raw)

        let unwritable = BotStore(settings: settings, calendars: nil, storage: UnwritableStorage(raw: raw))
        #expect(throws: BotStoreError.saveFailed) { try unwritable.renameDevice(device("a", one), to: "Desk") }
        #expect(unwritable.device(for: one.id) == device("a", one))
    }

    @Test
    func renamingNeitherConfirmsNorBlocksAPendingComputer() throws {
        let store = open()
        let (one, two) = (bot("a"), bot("b"))
        try store.replace([one, two])
        try store.addRemoteDevice(device("a", one), host: host)
        try store.addRemoteDevice(device("b", two), host: host, pending: true)
        #expect(throws: BotStoreError.invalidProfile) { try store.renameDevice(device("b", two), to: "Desk") }
        try store.renameDevice(device("a", one), to: "Desk")
        #expect(open().remote?.devices.map(\.name) == ["Desk"])
        try store.addRemoteDevice(device("b", two), host: host)
        #expect(open().remote?.devices.map(\.name) == ["Desk", "Laptop"])
    }
}

private struct UnwritableStorage: BearerTokenPersisting {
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

/// Another writer replaces the record right after the first read.
private struct RacingStorage: BearerTokenPersisting {
    let base: MockBearerTokenStore
    let newer: String

    func loadBearerToken() throws -> String? {
        let raw = try base.loadBearerToken()
        try base.saveBearerToken(newer)
        return raw
    }

    func saveBearerToken(_ token: String) throws {
        try base.saveBearerToken(token)
    }

    func deleteBearerToken() throws {
        try base.deleteBearerToken()
    }
}
