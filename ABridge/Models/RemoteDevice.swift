struct RemoteDevice: Codable, Equatable, Identifiable {
    /// Full Tailcat public key. The short fingerprint is only for human comparison.
    let id: String
    let name: String
    let botID: String
    /// A paused computer keeps its pairing and its agent's only remote slot.
    var isPaused = false
}

extension RemoteDevice {
    init(from decoder: Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        id = try values.decode(String.self, forKey: .id)
        name = try values.decode(String.self, forKey: .name)
        botID = try values.decode(String.self, forKey: .botID)
        // Only a missing key means active. An explicit null is damage, not permission.
        isPaused = try values.contains(.isPaused) && values.decode(Bool.self, forKey: .isPaused)
    }
}
