struct RemoteDevice: Codable, Equatable, Identifiable {
    /// Full Tailcat public key. The short fingerprint is only for human comparison.
    let id: String
    let name: String
    let botID: String
}
