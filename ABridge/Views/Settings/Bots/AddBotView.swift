import SwiftUI

struct AddBotView: View {
    let context: BotContext
    @State private var name: String
    @State private var client = "dot"
    @State private var saving = false
    @FocusState private var focused: Bool
    @Environment(\.colorScheme) private var scheme

    init(context: BotContext) {
        self.context = context
        let names = Set(context.profiles.map { $0.name.lowercased() })
        var suggestion = "Chief"
        var suffix = 2
        while names.contains(suggestion.lowercased()) {
            suggestion = "Chief \(suffix)"
            suffix += 1
        }
        _name = State(initialValue: suggestion)
    }

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    private var isDot: Bool {
        client == "dot"
    }

    private var guided: Bool {
        isDot && context.remoteReady
    }

    private var subtitle: String {
        if guided { return "Set up a private connection through OpenAI. Your Mac stays off the public internet." }
        guard isDot else { return "Create a separate profile with its own access token and permissions." }
        return (context.remoteAllowed ? "The MCP server isn’t running." : "Remote access is off.")
            + " Create the agent now, then set up its tunnel in Connections."
    }

    private var trimmed: String {
        name.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var duplicate: Bool {
        context.profiles.contains { $0.name.caseInsensitiveCompare(trimmed) == .orderedSame }
    }

    var body: some View {
        DotJourney(
            step: guided ? .bot : nil,
            bot: BotProfile(id: "", name: trimmed, client: client, token: nil),
            title: guided ? "Connect a Dot to this Mac" : "Add Agent",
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
        } footer: {
            Label(isDot ? "You’ll need your OpenAI account." : "Local connection with an access token.",
                  systemImage: "lock")
                .font(.system(size: 12.3)).foregroundStyle(style.secondary)
            Spacer()
            DotNext(title: "Create Agent", symbol: guided ? "arrow.right" : nil, action: create)
                .disabled(trimmed.isEmpty || duplicate || saving || context.settings.serverStore.isStarting)
        }
        .disabled(saving)
        .onExitCommand { if !saving { context.workspace.adding = false } }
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
        let label = isDot ? "Dot (OpenAI)" : AgentHarness(rawValue: client)?.label ?? client.capitalized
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
            do {
                let bot = try await context.create(name: trimmed, client: client, copying: nil)
                if bot.client == "dot" { context.setUpTunnel(.connect, for: bot) }
            } catch {
                context.workspace.error = ("Couldn’t create agent", error.localizedDescription)
            }
        }
    }
}

struct BotClientChoices: View {
    var body: some View {
        Text("Custom").tag("custom")
        ForEach([AgentHarness.grok, .omp]) { Text($0.label).tag($0.rawValue) }
        Text("Dot (OpenAI)").tag("dot")
        ForEach(AgentHarness.allCases.filter { $0 != .grok && $0 != .omp }) { agent in
            Text(agent.label).tag(agent.rawValue)
        }
    }
}
