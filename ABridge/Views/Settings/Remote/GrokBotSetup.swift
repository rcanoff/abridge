import SwiftUI

struct GrokBotSetup: View {
    /// Public text only: the prompt can enter chat history.
    static let prompt = """
    Set up ABridge on your Grok Bot Linux computer using the abridge-setup skill at \
    https://raw.githubusercontent.com/rcanoff/abridge/v0.18.1/skills/abridge-setup/SKILL.md. \
    I understand all Grok Bots on my account will share the selected agent’s current and future permissions. \
    Install the verified release, then ask for ABRIDGE_INVITATION using the masked secure secret card, \
    never a normal message. Run pair --from-env grok and show me the 16-character fingerprint. \
    After I compare it and approve on my Mac, add the ABridge Command MCP connector. Verify it only \
    with abridge_get_skill_guide, without reading personal data.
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
            Text("All Grok Bots on your account can use the selected agent’s current and future permissions.")
                .font(.callout)
            HStack {
                if let url = Self.promptURL, NSWorkspace.shared.urlForApplication(toOpen: url) != nil {
                    Link("Open Grok Bot", destination: url)
                }
                CopyButton(title: "Copy Setup Prompt") { Self.prompt }
            }
            Text("Review and send the prompt. If it doesn’t appear, paste it into a new message. "
                + "When Grok opens its secure form, choose Pair Device. Never paste an invitation into a message.")
                .font(.callout).foregroundStyle(.secondary)
        }
    }
}
