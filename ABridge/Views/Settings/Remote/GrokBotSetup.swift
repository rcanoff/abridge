import SwiftUI

struct GrokBotSetup: View {
    let bot: BotProfile

    /// Public text only: the prompt can enter chat history.
    static let prompt = """
    Set up ABridge on your Grok Bot Linux computer using the abridge-setup skill at \
    https://raw.githubusercontent.com/rcanoff/abridge/v0.19.0/skills/abridge-setup/SKILL.md. \
    I understand all Grok Bots on my account will share the selected agent’s current and future permissions. \
    First follow “Choose setup, upgrade or recovery” to decide whether pairing is needed and which profile to use. \
    Never open a key file, or reuse or replace a profile or connector without my confirmation. \
    Install the verified release. Only if pairing is needed, ask for ABRIDGE_INVITATION using the masked \
    secure secret card, never a normal message, then run pair --from-env with the chosen unused profile and \
    show me the 16-character fingerprint. After I approve it on my Mac, or confirm an existing pairing, \
    add or update the ABridge Command MCP connector. Verify it only with abridge_get_skill_guide, \
    without reading personal data.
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
            Text("All Grok Bots on the account you pair share \(bot.name)’s current and future permissions. "
                + "For another Grok account, add a separate agent.")
                .font(.callout)
            HStack {
                if let url = Self.promptURL, NSWorkspace.shared.urlForApplication(toOpen: url) != nil {
                    Link("Open Grok Bot", destination: url)
                }
                CopyButton(title: "Copy Setup Prompt") { Self.prompt }
            }
            Text("Check that Grok Bot is signed in to the account you want, then review and send the prompt. "
                + "If it doesn’t appear, paste it into a new message. If Grok opens its secure form, choose "
                + "Pair Device. Approve only the 16-character fingerprint shown by that account’s computer. "
                + "Never paste an invitation into a message.")
                .font(.callout).foregroundStyle(.secondary)
        }
    }
}
