import SwiftUI

struct AddBotView: View {
    let context: BotContext
    @State private var name: String
    /// The last name this form filled in. Any other text in the field belongs to the user.
    @State private var suggestion: String
    @State private var client = "dot"
    @State private var saving = false
    @FocusState private var focused: Bool
    @Environment(\.colorScheme) private var scheme

    init(context: BotContext) {
        self.context = context
        let suggestion = Self.suggestedName(for: "dot", avoiding: context.profiles.map(\.name))
        _name = State(initialValue: suggestion)
        _suggestion = State(initialValue: suggestion)
    }

    static func suggestedName(for client: String, avoiding existing: [String]) -> String {
        let names = Set(existing.map { $0.lowercased() })
        let base = client == "grok-bot" ? "Grok Bot" : "Chief"
        var suggestion = base
        var suffix = 2
        while names.contains(suggestion.lowercased()) {
            suggestion = "\(base) \(suffix)"
            suffix += 1
        }
        return suggestion
    }

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    private var isDot: Bool {
        client == "dot"
    }

    private var isGrokBot: Bool {
        client == "grok-bot"
    }

    /// Leaving or cancelling this form must not let a late save redirect the window.
    private var active: Bool {
        saving && context.workspace.adding && context.settings.selectedTab == .overview
    }

    private var subtitle: String {
        guard isDot || isGrokBot else {
            return "Create a separate profile with its own access token and permissions."
        }
        if context.remoteReady {
            return isDot
                ? "Set up a private connection through OpenAI. Your Mac stays off the public internet."
                : "Grok Bot installs a verified connector from GitHub. You approve its computer on this Mac."
        }
        if !context.settings.appSettings.experimentalFeaturesEnabled {
            return "Next, turn on Experimental features in macOS Access, then Allow remote access in MCP Server."
        }
        return context.remoteAllowed
            ? "Next, ABridge opens MCP Server so you can get the server running."
            : "Next, ABridge opens MCP Server so you can turn on Allow remote access."
    }

    private var trimmed: String {
        name.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var duplicate: Bool {
        context.profiles.contains { $0.name.caseInsensitiveCompare(trimmed) == .orderedSame }
    }

    private var title: String {
        if isDot { return "Connect a Dot to this Mac" }
        return isGrokBot ? "Connect Grok Bot to this Mac" : "Add Agent"
    }

    private var connectionLabel: String {
        if isDot { return "Private connection through OpenAI." }
        return isGrokBot ? "Encrypted connection to Grok Bot’s computer." : "Local connection with an access token."
    }

    var body: some View {
        DotJourney(
            step: isDot ? .bot : nil,
            bot: BotProfile(id: "", name: trimmed, client: client, token: nil),
            title: title,
            subtitle: subtitle
        ) {
            DotCard(outlined: true) {
                row("Agent name") {
                    TextField("Agent name", text: $name).textFieldStyle(.plain).focused($focused)
                        .onChange(of: name) { _, value in if value.count > 48 { name = String(value.prefix(48)) } }
                        .accessibilityLabel("Agent name").padding(.horizontal, 11).frame(height: 36)
                        .overlay {
                            if focused {
                                RoundedRectangle(cornerRadius: 9).stroke(style.accent.opacity(0.42), lineWidth: 3)
                            }
                        }
                }
                Divider()
                row("Client") { picker }
            }
            if duplicate {
                Text("There’s already an agent with that name.").foregroundStyle(style.red).padding(.top, 9)
            }
            DotNote(text: """
            **All app permissions start off.** You can test the connection before sharing any reminders, \
            calendars or mail.
            """)
            if isDot {
                DotNote(text: """
                **You’ll need** access to OpenAI Platform and a ChatGPT workspace that allows custom MCP plugins.
                """, icon: "info.circle")
            }
            if isGrokBot {
                DotNote(text: """
                **All Grok Bots on the account you pair share one computer** and this agent’s current and future \
                permissions. For another Grok account, create a separate agent and pair it separately.
                """, icon: "info.circle")
            }
        } footer: {
            Label(connectionLabel, systemImage: "lock")
                .font(.system(size: 12.3)).foregroundStyle(style.secondary)
            Spacer()
            DotNext(title: "Create Agent", symbol: isDot || isGrokBot ? "arrow.right" : nil, action: create)
                .disabled(trimmed.isEmpty || duplicate || saving || context.settings.serverStore.isStarting)
        }
        .disabled(saving)
        .onChange(of: client) { _, client in
            guard name == suggestion else { return }
            suggestion = Self.suggestedName(for: client, avoiding: context.profiles.map(\.name))
            name = suggestion
        }
        .onExitCommand { if !saving { context.workspace.adding = false } }
        .onDisappear { saving = false }
    }

    private func row(_ title: String, @ViewBuilder control: () -> some View) -> some View {
        HStack(spacing: 16) {
            Text(title).fontWeight(.medium)
            Spacer(minLength: 0)
            control().frame(maxWidth: 292).frame(height: 36)
                .font(.system(size: 13.5))
                .background(style.panel, in: .rect(cornerRadius: 8))
                .overlay { RoundedRectangle(cornerRadius: 8).strokeBorder(style.border).allowsHitTesting(false) }
        }
        .frame(minHeight: 63)
    }

    private var picker: some View {
        let label = BotClientChoices.label(for: client)
        return Menu {
            Picker("Client", selection: $client) { BotClientChoices() }.pickerStyle(.inline)
        } label: {
            HStack {
                Text(label)
                Spacer()
                Image(systemName: "arrowtriangle.down.fill").font(.system(size: 8)).foregroundStyle(style.secondary)
                    .accessibilityHidden(true)
            }
            .padding(.horizontal, 11).frame(height: 36).contentShape(.rect)
        }
        .menuIndicator(.hidden).menuStyle(.button).buttonStyle(.plain)
        .accessibilityLabel("Client").accessibilityValue(label)
    }

    private func create() {
        saving = true
        Task {
            defer { saving = false }
            guard active else { return }
            do {
                let bot = try await context.create(name: trimmed, client: client, copying: nil)
                guard active else { return }
                context.choose(bot)
                if bot.prefersConnection { context.beginRemoteSetup(for: bot) }
            } catch {
                guard active else { return }
                context.workspace.error = ("Couldn’t create agent", error.localizedDescription)
            }
        }
    }
}

struct BotClientChoices: View {
    /// Grok Bot is a remote client; the `grok` harness is the local CLI.
    static func label(for client: String) -> String {
        switch client {
        case "dot": "Dot (OpenAI)"
        case "grok-bot": "Grok Bot"
        case "grok": "Grok CLI"
        default: AgentHarness(rawValue: client)?.label ?? client.capitalized
        }
    }

    var body: some View {
        ForEach(["custom", "grok", "omp", "dot", "grok-bot"], id: \.self) { Text(Self.label(for: $0)).tag($0) }
        ForEach(AgentHarness.allCases.filter { $0 != .grok && $0 != .omp }) { agent in
            Text(agent.label).tag(agent.rawValue)
        }
    }
}
