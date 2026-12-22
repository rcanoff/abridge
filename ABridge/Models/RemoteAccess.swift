import Foundation

/// Stored only inside the protected bot record. An empty launch creates a new host; the first
/// confirmed pairing pins its region and credentials. Removing the last device forgets that host.
struct RemoteAccess: Codable, Equatable {
    private let secret: Data?
    private let regionID: Int64?
    var devices: [RemoteDevice]
    var pendingPeer: String?

    init(host: RemoteHost? = nil, devices: [RemoteDevice] = []) {
        secret = host?.secret
        regionID = host?.regionId
        self.devices = devices
    }

    var host: RemoteHost? {
        guard let secret, let regionID else { return nil }
        return RemoteHost(secret: secret, regionId: regionID)
    }

    /// A crash or failed confirmation must not authorize the pending key on the next launch.
    var confirmed: Self? {
        guard let pendingPeer else { return self }
        var active = self
        active.pendingPeer = nil
        active.devices.removeAll { $0.id == pendingPeer }
        return active.devices.isEmpty ? nil : active
    }

    var peers: [RemotePeer] {
        devices.map { RemotePeer(peerKey: $0.id, botId: $0.botID) }
    }

    func validate(profiles: [BotProfile]) throws {
        guard let host, host.secret.count == 64, host.regionId > 0, !devices.isEmpty,
              host.secret.prefix(32).contains(where: { $0 != 0 }), host.secret.suffix(32).contains(where: { $0 != 0 })
        else { throw BotStoreError.invalidProfile }
        var keys = Set<String>()
        for device in devices {
            guard device.id.wholeMatch(of: #/[a-f0-9]{64}/#) != nil, device.id.contains(where: { $0 != "0" }),
                  keys.insert(device.id).inserted, Self.validName(device.name),
                  profiles.contains(where: { $0.id == device.botID && $0.token != nil })
            else { throw BotStoreError.invalidProfile }
        }
        if let pendingPeer, !keys.contains(pendingPeer) { throw BotStoreError.invalidProfile }
    }

    static func validName(_ name: String) -> Bool {
        (1 ... 48).contains(name.count) && name == name.trimmingCharacters(in: .whitespacesAndNewlines)
            && name.rangeOfCharacter(from: .controlCharacters) == nil
    }

    /// Permissions and names can change in place. A new credential requires fresh approval.
    func retainingDevices(from old: [BotProfile], in updated: [BotProfile]) -> Self? {
        var kept = self
        kept.devices.removeAll { device in
            guard let token = old.first(where: { $0.id == device.botID })?.token else { return true }
            return !updated.contains { $0.id == device.botID && $0.token == token }
        }
        return kept.devices.isEmpty ? nil : kept
    }
}
