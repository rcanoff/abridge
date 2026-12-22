import SwiftUI

struct GrokBotSetup: View {
    /// Public text only: the prompt can enter chat history.
    static let prompt = """
    Set up ABridge on your Linux Bot computer using the abridge-setup skill. If the skill isn’t installed, \
    read https://raw.githubusercontent.com/rcanoff/abridge/v0.15.0/skills/abridge-setup/SKILL.md. \
    Explain account-wide access first. Use only the verified release installer. Let me enter the \
    invitation privately in the connector’s hidden terminal prompt, never in chat. After I compare \
    the fingerprint and approve pairing on my Mac, add the ABridge Command MCP connector. Verify it \
    with abridge_get_skill_guide only. Don’t access personal data during setup.
    """

    static var promptURL: URL? {
        var components = URLComponents()
        components.scheme = "grokbot"
        components.host = "app"
        components.path = "/v1/prompt"
        components.queryItems = [URLQueryItem(name: "text", value: prompt)]
        return components.url
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Grok Bot").font(.headline)
            Text("All Grok Bots on your account can use the selected bot’s current and future permissions.")
                .font(.callout)
            HStack {
                if let url = Self.promptURL, NSWorkspace.shared.urlForApplication(toOpen: url) != nil {
                    Link("Open Grok Bot", destination: url)
                }
                CopyButton(title: "Copy Setup Prompt") { Self.prompt }
            }
            Text("Review and send the prompt. If it doesn’t appear, paste it into a new message. "
                + "Wait for Grok’s terminal before choosing Pair Device. Never paste an invitation into chat.")
                .font(.callout).foregroundStyle(.secondary)
        }
    }
}
