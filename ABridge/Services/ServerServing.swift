import Foundation

struct ServerLaunchRequest: Equatable {
    let port: UInt16
    let capabilities: [String]
    let accounts: [MailAccount]
    let calendarScope: [CalendarSharingKind: Set<String>]
    var logging: Bool
}

protocol ServerServing: Sendable {
    func refreshStatus() async -> ServerRunState
    func loadBearerToken() async throws -> String
    func activeBearerToken() async -> String?
    func start(host: String, request: ServerLaunchRequest) async throws
    func stop() async throws
    func resetBearerToken() async throws -> String
    func setUsageLoggingEnabled(_ enabled: Bool) async
    func usageLoggingEnabled() async -> Bool
    func usageAuditEntries() async -> [UsageAuditEntry]
    func recentClientHandshakes() async -> [ClientHandshake]
    func clearUsageAuditEntries() async
    func mailAccountStatuses() async -> [MailAccountStatus]
    /// Accounts the last start left out because their password or database key couldn't be read.
    func unavailableMailAccountIDs() async -> Set<String>
    func replaceTokenStore(_ store: any BearerTokenStoring) async
}
