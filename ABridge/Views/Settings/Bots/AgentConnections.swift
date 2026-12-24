import SwiftUI

struct AgentConnections: View {
    let context: BotContext
    let bot: BotProfile
    /// Captured when pairing starts, so the sheet never follows a later selection or row change.
    @State private var pairingBot: BotProfile?
    @Environment(\.colorScheme) private var scheme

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

    /// A blocked Dot or saved tunnel gets a way back from Settings. Other agents keep the plain links.
    private var guidesDot: Bool {
        !context.remoteReady && context.canOwnTunnel(bot)
            && (bot.client == "dot" || settings.tunnels.record(for: bot.id) != nil)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            heading("Local connection")
            DotCard {
                DotRow(icon: "desktopcomputer", title: "Local MCP",
                       detail: "Clients on this Mac use the access token. This works independently of remote access.",
                       compact: true)
                {
                    Button("Access token") { context.workspace.tab = .token }
                }
            }
            heading("Remote connection")
            if settings.appSettings.experimentalFeaturesEnabled {
                remote
            } else {
                let connectsDot = guidesDot && bot.client == "dot"
                DotCard {
                    DotRow(icon: "checkmark.shield",
                           title: connectsDot ? "Connect a Dot to this Mac" : "Remote connections are hidden",
                           detail: connectsDot
                               ? "First, turn on Experimental features in macOS Access. ABridge will guide you back."
                               : "Turn on experimental features in macOS Access to manage them.",
                           compact: true)
                    {
                        Button("macOS Access") {
                            if guidesDot { context.beginDotSetup(for: bot) } else { context.openMacAccess() }
                        }
                    }
                }
            }
        }
        .buttonStyle(DotButtonStyle(.row))
        .sheet(item: $pairingBot) { bot in
            RemotePairingSheet(settings: settings, bot: bot)
        }
        .onDisappear { [request = settings.bots.pairing] in
            // Changing the selected agent can tear down the presenter before its sheet dismisses.
            if let request, request.bot.id == bot.id { settings.cancelRemotePairing(request) }
        }
    }

    @ViewBuilder private var remote: some View {
        if let notice {
            DotCard {
                DotRow(icon: "exclamationmark.triangle", title: notice.title, detail: notice.detail, compact: true) {
                    Button("MCP Server") {
                        if guidesDot { context.beginDotSetup(for: bot) } else { context.openServer() }
                    }
                }
            }
            .padding(.bottom, 12)
        }
        if let device {
            DotCard {
                RemoteDeviceRow(context: context, bot: bot, device: device).padding(.vertical, 13)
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
        let pairing = settings.bots.pairing
        DotCard {
            RemoteListenerRow(settings: settings, bot: bot, pair: { pairingBot = bot })
                .id(settings.serverStore.generation)
                .disabled(pairing != nil || settings.tunnels.isSettingUp(bot.id))
                .padding(.vertical, 13)
            Divider()
            DotRow(icon: "lock", title: "OpenAI Tunnel (Dot)",
                   detail: "Connect a Dot in ChatGPT through your OpenAI account.", compact: true)
            {
                Button("Set Up Tunnel…") { context.setUpTunnel(.connect, for: bot) }
                    .disabled(!context.canSetUpTunnel(.connect, for: bot))
            }
        }
        if let pairing {
            DotNote(text: pairing.bot.id == bot.id
                ? "Pairing is in progress for this agent. Finish or cancel it before choosing another connection."
                : "Another agent is pairing. Finish or cancel that request before pairing this agent.",
                icon: "clock")
        }
        DotNote(text: "Each agent can have one remote connection. Choose the one this agent will use.",
                icon: "info.circle")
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
