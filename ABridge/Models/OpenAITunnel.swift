import Foundation

/// Settings only. The OpenAI key is stored separately even when local bot keys use file storage.
struct OpenAITunnel: Codable, Equatable {
    enum Mode: String, Codable {
        case draft, prepared, active, paused, removing
    }

    let id: String
    let issued: Date
    var mode: Mode = .draft
    var discovered = false
    var verifiedAt: Date?

    static func validID(_ value: String) -> Bool {
        value.wholeMatch(of: #/tunnel_(?:[a-z0-9]{4}_)?[a-z0-9]{32}/#) != nil
    }

    static func validKey(_ value: String) -> Bool {
        !value.hasPrefix("sk-admin") && value.wholeMatch(of: #/sk-[A-Za-z0-9_-]{20,512}/#) != nil
    }
}

enum TunnelSetupError: LocalizedError {
    case unavailable, remoteOff, occupied, expired, invalidID, invalidKey, duplicate, keychain, browser, clipboard

    var errorDescription: String? {
        switch self {
        case .unavailable: "This agent can’t connect right now. Check its access token and the MCP server."
        case .remoteOff: "Remote access is off. Turn it on in MCP Server settings, then try again."
        case .occupied:
            "This agent already has a remote connection or a setup in progress. Finish or disconnect it first."
        case .expired: "This setup was interrupted. Close it and start again."
        case .invalidID: "Copy the tunnel ID starting with tunnel_ from OpenAI Platform, then paste it here."
        case .invalidKey: "Paste a restricted OpenAI key starting with sk-. Don’t use an admin key."
        case .duplicate: "That tunnel belongs to another agent. Create a separate tunnel for this agent."
        case .keychain: "Couldn’t access the OpenAI key in Keychain. Unlock your login keychain and try again."
        case .browser: "Couldn’t open the page. Check your default browser and try again."
        case .clipboard: "Couldn’t copy to the clipboard. Try again."
        }
    }
}
