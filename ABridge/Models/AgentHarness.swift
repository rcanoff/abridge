import Foundation

/// An agent harness ABridge can be added to, in the order Settings lists them. Each setup is
/// user-wide: the server reaches every project.
enum AgentHarness: String, CaseIterable, Identifiable {
    case claudeCode
    case codex
    case grok
    case pi
    case omp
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
        case .omp: "omp"
        case .hermes: "Hermes"
        case .openClaw: "OpenClaw"
        case .antigravity: "Antigravity"
        }
    }

    /// What to do with the setup.
    var note: String {
        switch self {
        case .claudeCode, .codex, .grok, .pi, .openClaw, .antigravity:
            "Run it in a terminal. It adds the server for every project."
        case .hermes:
            "Run it in a terminal. Hermes then asks for the token: paste it from Copy under Authentication."
        case .omp:
            "Type it in omp. It adds the server for every project."
        }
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
