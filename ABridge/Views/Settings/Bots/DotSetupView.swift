import SwiftUI

enum DotSetupMode { case connect, replace, test }

struct DotSetup: Equatable {
    let botID: String
    let mode: DotSetupMode
}

struct DotSetupView: View {
    let context: BotContext
    let bot: BotProfile
    let mode: DotSetupMode
    @State private var waitingForPaste = false
    @State private var sentPrompt = false
    @State private var openedPlugins = false
    @State private var keyReplaced = false
    @State private var confirmingAccess = false
    @State private var attempt: DotSetupAttempt?
    @Environment(\.colorScheme) private var scheme

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    private var tunnels: OpenAITunnelStore {
        context.settings.tunnels
    }

    private var record: OpenAITunnel? {
        tunnels.record(for: bot.id)
    }

    private var status: TunnelStatus {
        tunnels.status(for: bot.id)
    }

    private var replacing: Bool {
        mode == .replace || status == .rejected
    }

    private var prepared: Bool {
        record?.mode == .prepared && (!replacing || keyReplaced)
    }

    private var running: Bool {
        record?.mode == .active && !status.needsAttention && !replacing
    }

    private var sharedApps: [String] {
        context.visibleApps.filter { bot.grant(for: $0).enabled }.map(\.title)
    }

    private var pluginName: String {
        "ABridge · " + bot.name
    }

    var body: some View {
        // A stable container: the reservation must survive moving between the steps.
        ZStack {
            if let record, status == .online, !replacing {
                if record.discovered || mode == .test { test } else { plugin(record.id) }
            } else {
                credentials
            }
        }
        .onAppear(perform: beginAttempt)
        .onDisappear(perform: endAttempt)
        .onChange(of: record?.verifiedAt) { previous, current in
            if let current, current != previous, !replacing { finish() }
        }
        .onChange(of: status) { _, value in
            guard mode != .replace else { return }
            if value.needsAttention || (value == .online && mode != .test && record?.verifiedAt != nil) {
                finish()
            }
        }
        .alert("Share these permissions with the workspace?", isPresented: $confirmingAccess) {
            Button("Cancel", role: .cancel) {}
            Button("Start tunnel", action: startTunnel)
        } message: {
            Text("Anyone who can use the ChatGPT plugin will get \(bot.name)’s access to "
                + sharedApps.formatted(.list(type: .and)) + ".")
        }
        .onExitCommand(perform: finish)
    }

    private func startTunnel() {
        guard prepared, context.remoteReady else { return }
        tunnels.resume(bot.id)
        guard record?.mode == .active else {
            context.workspace.error = ("Couldn’t start the tunnel", TunnelSetupError.unavailable.localizedDescription)
            return
        }
        context.workspace.tunnelSetup = DotSetup(botID: bot.id, mode: .connect)
    }

    private func beginAttempt() {
        guard attempt == nil else { return }
        do {
            attempt = try tunnels.beginSetup(for: bot)
        } catch {
            context.workspace.error = ("Couldn’t start setup", error.localizedDescription)
            finish()
        }
    }

    private func endAttempt() {
        if let attempt { tunnels.endSetup(attempt) }
        attempt = nil
    }

    private func changeID() {
        perform { try tunnels.disconnect(bot.id) }
        guard record == nil, !tunnels.isRemoving(bot.id) else { return }
        endAttempt()
        waitingForPaste = false
        keyReplaced = false
        beginAttempt()
    }

    private var credentials: some View {
        DotJourney(
            step: .openAI, bot: bot,
            title: replacing ? "Replace the OpenAI key" : "Set up your OpenAI tunnel",
            subtitle: replacing ? "Your tunnel and plugin are still in place. Replace the key to reconnect this Mac."
                : "Create a tunnel for \(bot.name) in OpenAI Platform, then give ABridge permission to use it.",
            seal: replacing ? .warning : .locked
        ) {
            DotCard {
                credentialRow(key: false)
                Divider()
                credentialRow(key: true)
            }
            DotNote(text: """
            The OpenAI key stays in Keychain. Anyone who can use the plugin in this ChatGPT workspace \
            gets this agent’s permissions.
            """, icon: "lock")
            credentialHint
        } footer: {
            later
            if !context.settings.canConfigureAgent {
                Button(context.settings.serverActionTitle + " server") { context.resume() }
                    .buttonStyle(DotButtonStyle()).disabled(context.settings.serverStore.isStarting)
            } else {
                DotNext(title: running ? "Connecting…" : replacing ? "Reconnect" : "Start tunnel",
                        symbol: replacing || running ? nil : "arrow.right")
                {
                    if sharedApps.isEmpty { startTunnel() } else { confirmingAccess = true }
                }
                .disabled(!prepared || !context.remoteReady)
            }
        }
    }

    private func credentialRow(key: Bool) -> some View {
        let complete = key ? prepared || running : record != nil
        let canPaste = waitingForPaste && key == (record != nil)
        let title = key ? (replacing ? "New restricted key" : "Restricted API key") : "Tunnel ID"
        let value = key ? "Saved in Keychain" : record?.id ?? ""
        let help = key ? "Give this Mac only Tunnels: Read and Use." : "Link your own ChatGPT workspace."
        return DotRow(icon: key ? "key" : "lock", title: title, detail: complete ? value : help,
                      complete: complete, monospaced: complete && !key)
        {
            if complete {
                Text("Ready").foregroundStyle(style.green).font(.system(size: 12.5, weight: .semibold))
            } else if canPaste {
                Button(key ? "Paste key" : "Paste ID") { paste(key: key) }.buttonStyle(DotButtonStyle())
            } else {
                Button { openPlatform(key: key) } label: {
                    HStack(spacing: 7) {
                        Text(key ? "API keys" : "Tunnels")
                        Image(systemName: "arrow.up.right").font(.system(size: 12, weight: .semibold))
                    }
                }
                .buttonStyle(DotButtonStyle(.raised)).disabled(key && record == nil)
            }
        }
    }

    private var credentialHint: some View {
        HStack(spacing: 6) {
            if status == .offline {
                Text("Waiting for OpenAI. ABridge will reconnect automatically.")
            } else if running {
                ProgressView().controlSize(.small)
                Text("Waiting for OpenAI to accept the connection…")
            } else if waitingForPaste {
                Text(record == nil ? "Choose your ChatGPT workspace and copy the tunnel ID."
                    : "Set only Tunnels to Use. Pasting clears the key from the clipboard.")
                Button("Open again") { openPlatform(key: record != nil) }
            } else if !prepared {
                Button(record == nil ? "Paste an existing tunnel ID" : "Paste an existing restricted key") {
                    paste(key: record != nil)
                }
                if record != nil, !replacing {
                    Text("·")
                    Button("Change ID", action: changeID)
                }
            }
            Spacer(minLength: 0)
        }
        .buttonStyle(.link).tint(style.link).font(.system(size: 12.3)).frame(minHeight: 18)
        .padding(.horizontal, 5).padding(.top, 9)
    }

    private func plugin(_ id: String) -> some View {
        DotJourney(
            step: .chatGPT, bot: bot, title: "Add ABridge to ChatGPT",
            subtitle: "Under Plugins, choose Add custom MCP server. Use these settings to connect through your tunnel."
        ) {
            DotCard(outlined: true) {
                setting("Name", pluginName)
                Divider()
                setting("Connection", "Tunnel")
                Divider()
                setting("Tunnel ID", id, code: true)
                Divider()
                setting("Authentication", "No authentication")
            }
            DotNote(text: """
            This skips extra OAuth in ChatGPT. The tunnel client still authenticates to ABridge on this Mac.
            """)
            DotNote(text: """
            The plugin belongs to your ChatGPT workspace, not just one Dot. Anyone allowed to use it gets \
            this agent’s permissions.
            """, icon: "info.circle", highlighted: true)
        } footer: {
            later
            if tunnels.unconfirmed.contains(bot.id) {
                Text("Refresh tools in ChatGPT to retry.").font(.callout)
            } else if openedPlugins {
                Text("Waiting for tool discovery…").font(.callout).foregroundStyle(style.secondary)
            }
            DotNext(title: "Copy ID & open ChatGPT", symbol: "arrow.up.right") {
                open("https://chatgpt.com/plugins", copying: id)
                openedPlugins = true
            }
        }
    }

    private func setting(_ label: String, _ value: String, code: Bool = false) -> some View {
        HStack(spacing: 16) {
            Text(label).foregroundStyle(style.secondary).fixedSize()
            Spacer(minLength: 0)
            Text(value).font(code ? .system(size: 12.2, design: .monospaced) : .system(size: 13.5, weight: .medium))
                .multilineTextAlignment(.trailing).textSelection(.enabled)
        }
        .frame(minHeight: 18.5).padding(.vertical, 12)
    }

    private var test: some View {
        let count = sharedApps.count
        return DotJourney(
            step: .test, bot: bot, title: "Test with \(bot.name)",
            subtitle: "Ask \(bot.name) to check which tools are available. This test doesn’t read your personal data.",
            seal: .done
        ) {
            DotCard {
                DotRow(icon: "lock", title: "Tunnel running", detail: "This Mac is connected to OpenAI.",
                       complete: true) { EmptyView() }
                Divider()
                DotRow(icon: "checkmark", title: "Plugin connected", detail: pluginName, complete: true) {
                    EmptyView()
                }
                Divider()
                let summary = count == 0 ? "All off · Only the setup guide is available."
                    : "\(count) enabled in ABridge"
                DotRow(icon: "checkmark.shield", title: "App permissions", detail: summary) { EmptyView() }
            }
            DotNote(text: """
            This Mac must be awake and online. ABridge reconnects automatically after sleep or a network change.
            """, icon: "info.circle")
        } footer: {
            later
            if tunnels.unconfirmed.contains(bot.id) {
                Text("Delivery unclear. Send the test again.").font(.callout)
            } else if sentPrompt {
                Text("Paste the copied test in ChatGPT and send it.")
                    .font(.system(size: 12.3)).foregroundStyle(style.secondary)
            }
            DotNext(title: "Open \(bot.name)", symbol: "arrow.up.right") {
                open("https://chatgpt.com/dots", copying: "Use the ABridge plugin to call only abridge_get_skill_guide "
                    + "with no arguments. Which app categories are enabled? Don’t access personal data.")
                sentPrompt = true
            }
            .help("Copy a setup-only test to paste and send in ChatGPT.")
        }
    }

    @ViewBuilder private var later: some View {
        Button("Finish later", action: finish).buttonStyle(.plain).foregroundStyle(style.link)
            .padding(.horizontal, 6).fixedSize()
        Spacer()
    }

    private func finish() {
        guard context.workspace.tunnelSetup?.botID == bot.id else { return }
        context.workspace.tunnelSetup = nil
    }
}

extension DotSetupView {
    private func openPlatform(key: Bool) {
        waitingForPaste = true
        open("https://platform.openai.com/settings/organization/" + (key ? "api-keys" : "tunnels"))
    }

    private func open(_ address: String, copying text: String? = nil) {
        perform {
            guard let url = URL(string: address) else { throw TunnelSetupError.browser }
            if let text {
                let board = NSPasteboard.general
                board.clearContents()
                guard board.setString(text, forType: .string) else { throw TunnelSetupError.clipboard }
            }
            guard NSWorkspace.shared.open(url) else { throw TunnelSetupError.browser }
        }
    }

    private func paste(key: Bool) {
        guard let attempt, tunnels.isSettingUp(bot.id) else {
            context.workspace.error = ("Setup was interrupted", "Choose Continue setup in Connections to try again.")
            finish()
            return
        }
        perform {
            let board = NSPasteboard.general
            let revision = board.changeCount
            let value = board.string(forType: .string)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            if key {
                try tunnels.saveKey(value, attempt: attempt)
                keyReplaced = true
                if board.changeCount == revision { board.clearContents() }
            } else {
                try tunnels.saveID(value, attempt: attempt)
            }
            waitingForPaste = false
        }
    }

    private func perform(_ action: () throws -> Void) {
        do { try action() } catch { context.workspace.error = ("Couldn’t complete setup", error.localizedDescription) }
    }
}
