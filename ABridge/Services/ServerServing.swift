import Foundation

struct ServerLaunchRequest: Equatable {
    let port: UInt16
    let bots: [BotAccess]
    let accounts: [MailAccount]
    var logging: Bool
    var remote: RemoteAccess?
}

protocol ServerServing: Sendable {
    func refreshStatus() async -> ServerRunState
    func start(host: String, request: ServerLaunchRequest) async throws
    func updateAccess(_ request: ServerLaunchRequest) async throws
    func stop() async throws
    func openTunnel(for botID: String) async throws -> TunnelSession
    func remoteStatus(peer: RemotePeer?) async -> RemoteStatus?
    func beginRemotePairing() async throws -> any RemotePairingProtocol
    func setUsageLoggingEnabled(_ enabled: Bool) async
    func usageLoggingEnabled() async -> Bool
    func usageAuditEntries() async -> [UsageAuditEntry]
    func recentClientHandshakes() async -> [ClientHandshake]
    func clearUsageAuditEntries() async
    func mailAccountStatuses() async -> [MailAccountStatus]
    /// Accounts the last start left out because their password or database key couldn't be read.
    func unavailableMailAccountIDs() async -> Set<String>
}
