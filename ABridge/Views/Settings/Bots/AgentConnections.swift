import SwiftUI

struct AgentConnections: View {
    let context: BotContext
    let bot: BotProfile
    @State private var pairing: Pairing?
    @Environment(\.colorScheme) private var scheme

    /// The sheet belongs to the selected agent and the chosen instructions, not a later selection.
    private struct Pairing: Identifiable {
        let bot: BotProfile
        let isGrok: Bool
        var id: String { bot.id }
    }

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    private var settings: SettingsStore {
        context.settings
    }

    private var device: RemoteDevice? {
        settings.bots.device(for: bot.id)
    }

    private var hasTunnel: Bool {
        settings.tunnels.record(for: bot.id) != nil || settings.tunnels.isRemoving(bot.id)
    }

    private var guidesRemote: Bool {
        !context.remoteReady && context.canBeginRemoteSetup(bot) && (bot.prefersConnection || hasTunnel)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if !bot.isGrokBot { local }
            heading("Remote connection")
            if settings.appSettings.experimentalFeaturesEnabled {
                remote
            } else {
                let connectsDot = guidesRemote && bot.client == "dot"
                DotCard {
                    DotRow(icon: "checkmark.shield",
                           title: connectsDot ? "Connect a Dot to this Mac" : "Remote connections are hidden",
                           detail: connectsDot
                               ? "First, turn on Experimental features in macOS Access. ABridge will guide you back."
                               : "Turn on experimental features in macOS Access to manage them.",
                           compact: true)
                    {
                        Button("macOS Access") {
                            if guidesRemote { context.beginRemoteSetup(for: bot) } else { context.openMacAccess() }
                        }
                    }
                }
            }
            if bot.isGrokBot { local }
        }
        .buttonStyle(DotButtonStyle(.row))
        .sheet(item: $pairing) { request in
            RemotePairingSheet(settings: settings, bot: request.bot, isGrok: request.isGrok)
        }
        .onDisappear { [request = settings.bots.pairing] in
            // Changing the selected agent can tear down the presenter before its sheet dismisses.
            if let request, request.bot.id == bot.id { settings.cancelRemotePairing(request) }
        }
    }

    @ViewBuilder private var local: some View {
        heading("Local connection")
        DotCard {
            DotRow(icon: "desktopcomputer", title: "Local MCP",
                   detail: bot.isGrokBot
                       ? "Only for clients on this Mac. Never share the access token with Grok Bot."
                       : "Clients on this Mac use the access token. This works independently of remote access.",
                   compact: true)
            {
                Button("Access token") { context.workspace.tab = .token }
            }
        }
    }

    @ViewBuilder private var remote: some View {
        if let notice {
            DotCard {
                DotRow(icon: "exclamationmark.triangle", title: notice.title, detail: notice.detail, compact: true) {
                    Button("MCP Server") {
                        if guidesRemote { context.beginRemoteSetup(for: bot) } else { context.openServer() }
                    }
                }
            }
            .padding(.bottom, 12)
        }
        if let device {
            DotCard {
                RemoteDeviceRow(context: context, bot: bot, device: device)
                    .id(device.id).padding(.vertical, 13)
                if settings.tunnels.isRemoving(bot.id) {
                    Divider()
                    leftoverKey
                }
            }
            occupied
        } else if hasTunnel {
            DotConnection(context: context, bot: bot)
            occupied
        } else if bot.token == nil {
            DotCard {
                DotRow(icon: "nosign", title: "Access revoked",
                       detail: "Issue a new access token before setting up a remote connection.", compact: true)
                {
                    Button("Issue token…") { context.workspace.dialog = .confirm(.issue) }
                }
            }
        } else if context.remoteReady {
            choices
        }
    }

    private var notice: (title: String, detail: String)? {
        if !context.remoteAllowed {
            return ("Remote access is off",
                    "Turn on Allow remote access in MCP Server to use a remote connection. Saved settings are kept.")
        }
        if settings.isPaused {
            return ("Server paused", "Resume the server to use remote connections.")
        }
        if settings.serverStore.isStarting {
            return ("Server starting", "Remote connections will be available when the server is running.")
        }
        if !settings.canConfigureAgent {
            return ("Server stopped", settings.serverStore.lastError ?? "Start the server to use remote connections.")
        }
        return nil
    }

    @ViewBuilder private var choices: some View {
        let pending = settings.bots.pairing
        DotCard(outlined: bot.isGrokBot) {
            RemoteListenerRow(settings: settings, bot: bot) { grok in
                pairing = Pairing(bot: bot, isGrok: grok)
            }
            .id(settings.serverStore.generation)
            .disabled(pending != nil || settings.tunnels.isSettingUp(bot.id))
            .padding(.vertical, 13)
            if !bot.isGrokBot {
                Divider()
                DotRow(icon: "lock", title: "OpenAI Tunnel (Dot)",
                       detail: "Connect a Dot in ChatGPT through your OpenAI account.", compact: true)
                {
                    Button("Set Up Tunnel…") { context.setUpTunnel(.connect, for: bot) }
                        .disabled(!context.canSetUpTunnel(.connect, for: bot))
                }
            }
        }
        if let pending {
            DotNote(text: pending.bot.id == bot.id
                ? "Pairing is in progress for this agent. Finish or cancel it before choosing another connection."
                : "Another agent is pairing. Finish or cancel that request before pairing this agent.",
                icon: "clock")
        } else if !bot.isGrokBot {
            DotNote(text: "Each agent can have one remote connection. Choose the one this agent will use.",
                    icon: "info.circle")
        }
    }

    private var leftoverKey: some View {
        DotRow(icon: "key", title: "OpenAI key removal pending",
               detail: "The previous tunnel is stopped. Unlock Keychain and retry to remove its saved key.",
               compact: true)
        {
            Button("Retry removal…") { context.workspace.dialog = .disconnectTunnel }
        }
    }

    private var occupied: some View {
        VStack(alignment: .leading, spacing: 0) {
            heading("Connect something else")
            DotCard {
                DotRow(icon: "person.badge.plus", title: "One remote connection per agent",
                       detail: "Use another agent for another computer or account. Duplicating copies permissions, "
                           + "not connections.", compact: true)
                {
                    VStack(spacing: 6) {
                        Button("Add Agent", action: context.addBot)
                        Button("Duplicate Agent…") { context.workspace.dialog = .duplicate }
                    }
                }
            }
        }
    }

    private func heading(_ title: String) -> some View {
        Text(title).font(.system(size: 14, weight: .semibold)).foregroundStyle(style.text)
            .accessibilityAddTraits(.isHeader)
            .padding(.horizontal, 9).frame(height: 22).padding(.top, 18).padding(.bottom, 9)
    }
}
