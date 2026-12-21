import SwiftUI

struct SetupGuide: View {
    let context: BotContext
    let step: SetupProgress
    let move: (SetupProgress?) -> Void

    private var settings: SettingsStore {
        context.settings
    }

    private var canConnect: Bool {
        guard let bot = context.selected, settings.canConfigureAgent else { return false }
        let access = BotPolicy.access(for: bot, grants: context.grants,
                                      experimental: settings.appSettings.experimentalFeaturesEnabled,
                                      accounts: BotAccessHint.accounts(in: context))
        return access?.toolNames.isEmpty == false
    }

    var body: some View {
        VStack(spacing: 20) {
            HStack(spacing: 18) {
                ForEach(SetupProgress.allCases, id: \.self) { item in
                    Label(item.rawValue, systemImage: symbol(for: item))
                        .foregroundStyle(item == step ? Color.accentColor : .secondary)
                        .font(.headline)
                }
                Spacer()
                Button("Skip setup") { move(nil) }.buttonStyle(.link)
            }
            Divider()
            switch step {
            case .start:
                welcome
            case .apps:
                if let bot = context.selected {
                    ScrollView {
                        BotPermissions(context: context, bot: bot).padding(.horizontal, 12)
                    }
                    .scrollBounceBehavior(.basedOnSize)
                } else {
                    ContentUnavailableView {
                        Label("Add your first bot", systemImage: "person.badge.key")
                    } description: {
                        Text(settings.bots.loadError ?? "Choose a name, then select the apps this bot can use.")
                    } actions: {
                        Button("Add bot") { context.workspace.dialog = .add }
                            .buttonStyle(BotButtonStyle(primary: true)).disabled(settings.bots.loadError != nil)
                    }
                }
                HStack {
                    Button("Back") { move(.start) }
                    if context.selected != nil, !canConnect {
                        Text("Grant access to at least one tool or skip setup.").foregroundStyle(.secondary)
                    }
                    Spacer()
                    Button("Continue") { move(.connect) }
                        .keyboardShortcut(.defaultAction)
                        .disabled(!canConnect)
                }
                if let error = settings.serverStore.lastError {
                    Text(error).foregroundStyle(.red)
                    ServerActionButton(settings: settings)
                }
            case .connect, .verify:
                if let bot = context.selected, bot.token != nil {
                    AgentConnectionView(
                        settings: settings, bot: bot,
                        verifying: Binding(get: { step == .verify }, set: { move($0 ? .verify : .connect) }),
                        onboarding: true, back: { move(.apps) }, finish: { move(nil) }
                    )
                    .frame(maxWidth: 540)
                    .padding(.vertical, 16)
                } else {
                    Button("Choose apps") { move(.apps) }
                }
            }
        }
        .padding(28)
        .padding(.top, 20)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(.background)
        .onChange(of: step, initial: true) { _, step in step.save() }
    }

    private func symbol(for item: SetupProgress) -> String {
        let steps = SetupProgress.allCases
        let position = steps.firstIndex(of: item) ?? 0
        if position < (steps.firstIndex(of: step) ?? 0) { return "checkmark.circle.fill" }
        return "\(position + 1).circle" + (item == step ? ".fill" : "")
    }

    private var welcome: some View {
        VStack(spacing: 16) {
            Spacer()
            BridgeLogo(size: 92)
            Text("Welcome to ABridge").font(.largeTitle.bold())
            Text("Connect an agent to the apps on this Mac. You decide what it can read and what it can change.")
                .multilineTextAlignment(.center)
                .foregroundStyle(.secondary)
            VStack(alignment: .leading, spacing: 12) {
                Label(
                    "Local MCP server · 127.0.0.1:\(String(settings.appSettings.mcpPort))",
                    systemImage: "server.rack"
                )
                Divider()
                Label(
                    context.selected == nil ? "No apps are shared yet." : "Review your bot’s access next.",
                    systemImage: "lock.shield"
                )
            }
            .padding(18)
            .background(.quaternary, in: .rect(cornerRadius: 12))
            if let error = settings.serverStore.lastError {
                Text(error).foregroundStyle(.red).textSelection(.enabled)
                Button("Open server settings…") {
                    move(nil)
                    settings.selectedTab = .mcp
                }
            }
            Spacer()
            Button(settings.canConfigureAgent ? "Choose apps" : "Start server") {
                Task {
                    if !settings.canConfigureAgent { await settings.applyMCPEnabledChange(true) }
                    if !Task.isCancelled, settings.canConfigureAgent { move(.apps) }
                }
            }
            .keyboardShortcut(.defaultAction)
            .controlSize(.large)
            .disabled(settings.serverStore.isStarting)
        }
        .frame(maxWidth: 460)
    }
}
