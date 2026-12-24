import SwiftUI

enum DotSetupMode { case connect, replace, test }

struct DotSetup: Equatable {
    let botID: String
    let mode: DotSetupMode
    /// The server generation the form opened in. A stop or restart ends its setup attempt.
    let generation: Int
}

struct DotSetupView: View {
    let context: BotContext
    let bot: BotProfile
    let mode: DotSetupMode
    @State private var sentPrompt = false
    @State private var openedPlugins = false
    @State private var keyReplaced = false
    /// Outlives the rejected status, which saving a replacement clears before the tunnel starts again.
    @State private var keyRejected = false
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

    private var rejected: Bool {
        keyRejected || status == .rejected
    }

    private var replacing: Bool {
        mode == .replace || rejected
    }

    private var prepared: Bool {
        record?.mode == .prepared && (!replacing || keyReplaced)
    }

    private var running: Bool {
        record?.mode == .active && !status.needsAttention && !replacing
    }

    private var sharedApps: [String] {
        context.visibleApps.filter { context.isEnabled($0, for: bot) }.map(\.title)
    }

    var body: some View {
        // A stable container: the reservation must survive moving between the steps.
        ZStack {
            if let record, status == .online, !replacing {
                if record.discovered { test(record.id) } else { plugin(record.id) }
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
            if value == .rejected {
                keyRejected = true
                keyReplaced = false
                openedPlugins = false
                sentPrompt = false
            } else if value.needsAttention, mode != .replace {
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
        // A form retired by a restart must not present itself again in the new generation.
        guard prepared, context.activeSetup != nil else { return }
        tunnels.resume(bot.id)
        guard record?.mode == .active else {
            context.workspace.error = ("Couldn’t start the tunnel", TunnelSetupError.unavailable.localizedDescription)
            return
        }
        keyRejected = false
        keyReplaced = false
        context.workspace.tunnelSetup = DotSetup(
            botID: bot.id, mode: .connect, generation: context.settings.serverStore.generation
        )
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
        keyReplaced = false
        beginAttempt()
    }

    private var credentialText: (title: String, subtitle: String) {
        if replacing, prepared {
            return ("Reconnect with the new key", "The new key is saved. Your tunnel ID hasn’t changed.")
        }
        if rejected {
            return ("OpenAI rejected the key", "It may have expired or lack Tunnels: Read and Use. "
                + "Replace it to reconnect. Your tunnel ID is saved.")
        }
        if replacing {
            return ("Replace the OpenAI key", "Your tunnel ID stays the same. Replace the key to reconnect this Mac.")
        }
        if running {
            return ("Connecting to OpenAI", "Keep this Mac awake and online. Your tunnel ID and key are saved.")
        }
        return ("Set up your OpenAI tunnel", "Use a tunnel linked to the same ChatGPT workspace as \(bot.name). "
            + "That workspace must allow custom MCP plugins.")
    }

    private var credentials: some View {
        DotJourney(
            step: .openAI, bot: bot, title: credentialText.title, subtitle: credentialText.subtitle,
            seal: replacing ? .warning : .locked
        ) {
            DotCard {
                credentialRow(key: false)
                Divider()
                credentialRow(key: true)
            }
            credentialHint
            DotNote(text: """
            The OpenAI key stays in Keychain. Anyone who can use the plugin in this ChatGPT workspace \
            gets this agent’s permissions.
            """, icon: "lock")
        } footer: {
            later
            if prepared || running {
                DotNext(title: running ? "Connecting…" : replacing ? "Reconnect" : "Start tunnel",
                        symbol: replacing || running ? nil : "arrow.right")
                {
                    if sharedApps.isEmpty { startTunnel() } else { confirmingAccess = true }
                }
                .disabled(!prepared)
            } else {
                // Not DotNext: the Return key must never read the clipboard.
                Button { paste(key: record != nil) } label: {
                    Text(record == nil ? "Paste ID" : "Paste key").frame(minWidth: 103)
                }
                .buttonStyle(DotButtonStyle())
            }
        }
    }

    private func credentialRow(key: Bool) -> some View {
        let complete = key ? prepared || running : record != nil
        let title = key ? (replacing ? "New restricted key" : "Restricted API key") : "Tunnel ID"
        let value = key ? "Saved in Keychain" : record?.id ?? ""
        let help = key ? "For this Mac to connect. Give it only Tunnels: Read and Use."
            : "Use an existing tunnel, or create one if your OpenAI account has Tunnels: Read and Manage."
        return DotRow(icon: key ? "key" : "lock", title: title, detail: complete ? value : help,
                      complete: complete, monospaced: complete && !key)
        {
            if complete {
                Text("Ready").foregroundStyle(style.green).font(.system(size: 12.5, weight: .semibold))
            } else {
                Button {
                    open("https://platform.openai.com/settings/organization/" + (key ? "api-keys" : "tunnels"))
                } label: {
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
            if running {
                ProgressView().controlSize(.small)
                Text(status == .offline ? "Waiting for OpenAI. ABridge will reconnect automatically."
                    : "Waiting for OpenAI to accept the connection…")
            } else if prepared {
                Text("Key saved. Nothing connects until you choose \(replacing ? "Reconnect" : "Start tunnel").")
            } else if record == nil {
                Text("Copy the tunnel ID from OpenAI Platform, then choose Paste ID.")
            } else {
                Text("Create a key in the tunnel’s organization, copy it, then choose Paste key. "
                    + "ABridge clears it from the clipboard after saving.")
            }
            Spacer(minLength: 0)
            if record?.mode == .draft {
                Button("Change ID", action: changeID).fixedSize()
            }
        }
        .buttonStyle(.link).tint(style.link).font(.system(size: 12.3)).frame(minHeight: 18)
        .fixedSize(horizontal: false, vertical: true)
        .padding(.horizontal, 5).padding(.top, 9)
    }

    private func plugin(_ id: String) -> some View {
        let unconfirmed = tunnels.unconfirmed.contains(bot.id)
        return DotJourney(
            step: .chatGPT, bot: bot,
            title: unconfirmed ? "Tool discovery not confirmed" : "Connect the ABridge plugin",
            subtitle: unconfirmed
                ? "Check these settings, then refresh the plugin’s tools in ChatGPT to try again."
                : "In your Dot’s workspace, find the plugin for this tunnel ID or choose "
                + "Plugins → + → Add custom MCP server. Install it if needed and refresh its tools.",
            seal: unconfirmed ? .warning : .locked
        ) {
            DotCard(outlined: true) {
                setting("Suggested name", "ABridge · " + bot.name)
                Divider()
                setting("Connection", "Tunnel")
                Divider()
                setting("Tunnel ID", id, code: true)
                Divider()
                setting("Authentication", "No authentication")
            }
            DotNote(text: """
            The tunnel handles authentication. **Anyone who can use this workspace plugin gets this agent’s access.**
            """, icon: "info.circle", highlighted: true)
            if openedPlugins, !unconfirmed {
                DotNote(text: "Tunnel ID copied. Waiting for ChatGPT to discover the tools…", icon: "clock")
            }
        } footer: {
            later
            DotNext(title: "Copy ID & open ChatGPT", symbol: "arrow.up.right") {
                openedPlugins = open("https://chatgpt.com/plugins", copying: id)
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
        .frame(minHeight: 18.5).padding(.vertical, 9)
    }

    private func test(_ id: String) -> some View {
        let count = sharedApps.count
        let unconfirmed = tunnels.unconfirmed.contains(bot.id)
        return DotJourney(
            step: .test, bot: bot, title: unconfirmed ? "Test not confirmed" : "Test with \(bot.name)",
            subtitle: unconfirmed
                ? "Select the plugin with the tunnel ID below in your Dot, then send the guide-only test again."
                : "Select the plugin with the tunnel ID below in your Dot. Install it first if needed, "
                + "then paste and send the copied test. It reads only the setup guide, not your personal data.",
            seal: unconfirmed ? .warning : .locked
        ) {
            DotCard {
                DotRow(icon: "lock", title: "Tunnel running", detail: "This Mac is connected to OpenAI.",
                       complete: true, compact: true) { EmptyView() }
                Divider()
                DotRow(icon: "checkmark", title: "Tools discovered · Tunnel ID", detail: id,
                       complete: true, compact: true, monospaced: true) { EmptyView() }
                Divider()
                let summary = count == 0 ? "All off · Only the setup guide is available."
                    : "\(count) enabled in ABridge"
                DotRow(icon: "checkmark.shield", title: "App permissions", detail: summary, compact: true) {
                    EmptyView()
                }
            }
            if sentPrompt {
                DotNote(text: "Test copied. Paste and send it in ChatGPT.", icon: "doc.on.clipboard")
            } else {
                DotNote(text: "Keep this Mac awake and online. ABridge reconnects after sleep or a network change.",
                        icon: "info.circle")
            }
        } footer: {
            later
            DotNext(title: "Copy test & open Dots", symbol: "arrow.up.right") {
                sentPrompt = open("https://chatgpt.com/dots", copying: "Use the ABridge plugin to call only "
                    + "abridge_get_skill_guide with no arguments. Which app categories are enabled? "
                    + "Don’t access personal data.")
            }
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
    /// True only when the text was copied and the browser accepted the page.
    @discardableResult
    private func open(_ address: String, copying text: String? = nil) -> Bool {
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
        }
    }

    @discardableResult
    private func perform(_ action: () throws -> Void) -> Bool {
        do {
            try action()
            return true
        } catch {
            context.workspace.error = ("Couldn’t complete setup", error.localizedDescription)
            return false
        }
    }
}
