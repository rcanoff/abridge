import Foundation

/// An agent harness ABridge can be added to, in the order Settings lists them. Each setup is
/// user-wide: the server reaches every project.
enum AgentHarness: String, CaseIterable, Identifiable {
    case omp
    case claudeCode
    case codex
    case grok
    case pi
    case hermes
    case openClaw
    case antigravity

    /// The MCP server name each setup registers.
    static let serverName = "abridge"

    /// Shown on screen in place of the bearer token.
    static let tokenPlaceholder = "<token>"

    var id: String {
        rawValue
    }

    var label: String {
        switch self {
        case .claudeCode: "Claude Code"
        case .codex: "Codex"
        case .grok: "Grok"
        case .pi: "Pi"
        case .omp: "OMP"
        case .hermes: "Hermes"
        case .openClaw: "OpenClaw"
        case .antigravity: "Antigravity"
        }
    }

    var destination: String {
        self == .omp ? "Paste into OMP, not Terminal" : "Run in Terminal"
    }

    var note: String {
        self == .hermes
            ? "Hermes asks for the key separately. Paste it when prompted."
            : "Adds ABridge to \(label) for all projects."
    }

    func hasConnected(in clients: [ClientHandshake], after count: UInt64) -> Bool {
        clients.contains { $0.clientId == rawValue && $0.count > count }
    }

    /// The command that adds the server at `endpoint` (such as `http://127.0.0.1:3020/mcp`), taking `token`.
    func setup(endpoint: String, token: String) -> String {
        let name = Self.serverName
        return switch self {
        case .claudeCode:
            "claude mcp add --scope user --transport http \(name) \(endpoint) "
                + "--header \"Authorization: Bearer \(token)\""
        // Neither `codex mcp add` nor `agy mcp add` takes a header: the token goes in the address.
        case .codex:
            "codex mcp add \(name) --url \(endpoint)/\(token)"
        case .grok:
            "grok mcp add --scope user --transport http \(name) \(endpoint) "
                + "--header \"Authorization: Bearer \(token)\""
        case .pi:
            "pi mcp add \(name) --url \(endpoint) --header \"Authorization=Bearer \(token)\""
        case .omp:
            "/mcp add \(name) --scope user --url \(endpoint) --transport http --token \(token)"
        case .hermes:
            "hermes mcp add \(name) --url \(endpoint) --auth header"
        case .openClaw:
            "openclaw mcp set \(name) '{\"url\":\"\(endpoint)\",\"transport\":\"streamable-http\","
                + "\"headers\":{\"Authorization\":\"Bearer \(token)\"}}'"
        case .antigravity:
            "agy mcp add \(name) \(endpoint)/\(token)"
        }
    }
}
