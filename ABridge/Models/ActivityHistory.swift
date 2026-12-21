import Foundation

/// The core's audit buffer belongs to a single handle. Keep the last 100 events across
/// handle replacement in this process only, without re-appending repeated snapshots.
struct ActivityHistory {
    private static let limit = 100
    private var previous: [UsageAuditEntry] = []

    mutating func archive(_ entries: [UsageAuditEntry]) {
        previous = including(entries)
    }

    func including(_ entries: [UsageAuditEntry]) -> [UsageAuditEntry] {
        if entries.count >= Self.limit { return Array(entries.suffix(Self.limit)) }
        if entries.isEmpty { return previous }
        if previous.isEmpty { return entries }
        return Array(previous.suffix(Self.limit - entries.count)) + entries
    }

    mutating func clear() {
        previous.removeAll()
    }
}

enum ActivityFilter: String, CaseIterable {
    case all = "All"
    case failures = "Failures"
    case succeeded = "Succeeded"

    func entries(in source: [UsageAuditEntry]) -> [UsageAuditEntry] {
        switch self {
        case .all: source
        case .failures: source.filter { !$0.success }
        case .succeeded: source.filter(\.success)
        }
    }
}

extension UsageAuditEntry {
    var provider: ProviderPermissionKind? {
        guard let toolName else { return nil }
        if toolName.hasPrefix("eventkit_reminders_") { return .reminders }
        if toolName.hasPrefix("eventkit_") { return .calendarsAndEvents }
        return toolName.split(separator: "_").first.flatMap { ProviderPermissionKind(rawValue: String($0)) }
    }

    var activityTitle: String {
        guard let toolName else {
            return switch eventType {
            case "server_start": "Start server"
            case "server_stop": "Stop server"
            case "api_key_rotation": "Reset access key"
            default: eventType.replacingOccurrences(of: "_", with: " ").capitalized
            }
        }
        let prefix = toolName.hasPrefix("eventkit_") ? 2 : 1
        let words = toolName.split(separator: "_").dropFirst(prefix).joined(separator: " ")
        guard let first = words.first else { return "Unknown tool" }
        return first.uppercased() + words.dropFirst()
    }
}

enum ActivityTime {
    static func date(_ timestamp: String) -> Date? {
        (try? Date(timestamp, strategy: .iso8601.time(includingFractionalSeconds: true)))
            ?? (try? Date(timestamp, strategy: .iso8601))
    }
}
