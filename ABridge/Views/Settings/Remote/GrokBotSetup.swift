import SwiftUI

struct GrokBotSetup: View {
    let bot: BotProfile
    var pair: (() -> Void)?

    /// Public text only: the prompt can enter chat history.
    static let prompt = """
    Set up ABridge on your Grok Bot Linux computer using the abridge-setup skill at \
    https://raw.githubusercontent.com/rcanoff/abridge/v0.22.0/skills/abridge-setup/SKILL.md. \
    I understand all Grok Bots on my account will share the selected agent’s current and future permissions. \
    Follow “Choose setup, upgrade or recovery” first. Never open a key file or replace a connection. \
    Confirm the intended profile and install the verified GitHub release. Keep upgrade arguments unchanged. \
    Only if pairing is needed, request a new masked secure card with a confirmed unused field name \
    starting with ABRIDGE_INVITATION_. Never reuse a Vault entry or ask for secrets in chat. \
    Use the skill’s named-field pairing command with a new profile and show the 16-character fingerprint. \
    After approval on my Mac or confirmation of an existing pairing, register or update the Command connector. \
    Verify only with abridge_get_skill_guide and {}, without reading personal data.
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
        VStack(alignment: .leading, spacing: 10) {
            Text(pair == nil ? "Update the Grok Bot connector" : "1. Open Grok Bot").font(.headline)
            Text("All Bots on this Grok account share \(bot.name)’s current and future permissions. "
                + "Use a separate agent and pairing for each account.")
                .font(.callout)
            Text(pair == nil
                ? "Confirm the computer and profile. Grok updates the connector without pairing again."
                : "Check the account, then review and send the prompt. Grok installs a verified connector from GitHub.")
                .fixedSize(horizontal: false, vertical: true)
            ViewThatFits(in: .horizontal) {
                HStack { actions }
                VStack(alignment: .leading) { actions }
            }
            Text("If the prompt doesn’t appear, copy it into a new Grok Bot message.")
                .font(.callout).foregroundStyle(.secondary)
            if let pair {
                Divider()
                Text("2. Pair this account").font(.headline)
                Text("Wait for a new, empty masked field whose name starts with ABRIDGE_INVITATION_. "
                    + "Never paste an invitation into chat or replace a saved field.")
                Button("Pair Device…", action: pair).buttonStyle(DotButtonStyle())
                Text("Your plan and workspace must allow a Bot computer, secure forms and custom Command connectors.")
                    .font(.callout).foregroundStyle(.secondary)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    @ViewBuilder private var actions: some View {
        if let url = Self.promptURL, NSWorkspace.shared.urlForApplication(toOpen: url) != nil {
            Link("Open Grok Bot", destination: url)
                .buttonStyle(DotButtonStyle(pair == nil ? .row : .primary))
        }
        CopyButton(title: "Copy Setup Prompt") { Self.prompt }
    }
}
