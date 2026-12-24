import SwiftUI

enum DotConnectionState {
    case revoked, remoteOff, serverPaused, serverOff, paused, rejected, missing, keychain, failed, starting, offline
    case setup, ready, connected, removing

    @MainActor init(context: BotContext, bot: BotProfile) {
        let settings = context.settings
        let tunnels = settings.tunnels
        let record = tunnels.record(for: bot.id)
        if tunnels.isRemoving(bot.id) {
            self = .removing
        } else if bot.token == nil {
            self = .revoked
        } else if !context.remoteAllowed {
            self = .remoteOff
        } else if settings.isPaused {
            self = .serverPaused
        } else if settings.serverStore.isStarting {
            self = .starting
        } else if !settings.canConfigureAgent {
            self = .serverOff
        } else if record?.mode == .paused {
            self = .paused
        } else {
            self.init(status: tunnels.status(for: bot.id), verified: record?.verifiedAt != nil)
        }
    }

    private init(status: TunnelStatus, verified: Bool) {
        self = switch status {
        case .rejected: .rejected
        case .notFound: .missing
        case .keychain: .keychain
        case .failed: .failed
        case .offline: .offline
        case .starting: .starting
        case .online: verified ? .connected : .ready
        case .stopped: .setup
        }
    }

    var label: String {
        switch self {
        case .removing: "Removal pending"
        case .revoked: "Revoked"
        case .remoteOff: "Remote access off"
        case .serverPaused, .paused: "Paused"
        case .serverOff, .offline: "Offline"
        case .rejected: "Key rejected"
        case .missing: "Tunnel not found"
        case .keychain: "Key unavailable"
        case .failed: "Connection failed"
        case .starting: "Connecting…"
        case .setup: "Setup needed"
        case .ready: "Tunnel ready"
        case .connected: "Connected"
        }
    }

    var seal: DotChain.Seal {
        switch self {
        case .connected: .done
        case .setup, .starting, .ready: .locked
        default: .warning
        }
    }
}

struct DotConnection: View {
    let context: BotContext
    let bot: BotProfile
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

    private var state: DotConnectionState {
        DotConnectionState(context: context, bot: bot)
    }

    private var apps: [String] {
        context.visibleApps.filter { context.isEnabled($0, for: bot) }.map(\.title)
    }

    private var discovered: Bool {
        record?.discovered == true
    }

    private var unconfirmed: Bool {
        tunnels.unconfirmed.contains(bot.id)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            VStack(spacing: 0) {
                DotChain(bot: bot, seal: state.seal).padding(.bottom, 13)
                Text(message.title).font(.system(size: 21, weight: .semibold)).tracking(-0.74)
                    .frame(minHeight: 29).accessibilityAddTraits(.isHeader)
                Text(message.subtitle).font(.system(size: 13)).lineSpacing(2).foregroundStyle(style.secondary)
                    .frame(maxWidth: 424, minHeight: 19).padding(.top, 5)
                HStack(spacing: 8) { actions }.buttonStyle(DotButtonStyle()).padding(.top, 17)
            }
            .multilineTextAlignment(.center).frame(maxWidth: .infinity).padding(.top, 24).padding(.bottom, 30)
            Text("OpenAI connection").font(.system(size: 14, weight: .semibold))
                .padding(.horizontal, 9).frame(height: 22).padding(.bottom, 9)
            DotCard {
                DotRow(icon: "lock", title: "Secure MCP Tunnel", detail: record?.id ?? "Not configured",
                       compact: true, monospaced: record != nil) { toggle }
                Divider()
                DotRow(icon: "key", title: "Restricted API key", detail: keySummary, compact: true) {
                    if state == .rejected { Text("Rejected").foregroundStyle(style.orange) }
                }
                if let date = record?.verifiedAt {
                    Divider()
                    TimelineView(.periodic(from: .now, by: 60)) { timeline in
                        DotRow(icon: "waveform.path.ecg", title: "Last connection test",
                               detail: "Get skill guide · " + BotTime.ago(date, now: timeline.date).lowercased(),
                               compact: true)
                        {
                            Button("Test again") { context.setUpTunnel(.test, for: bot) }
                                .disabled(state != .connected || !context.canSetUpTunnel(.test, for: bot))
                        }
                    }
                }
                Divider()
                DotRow(icon: "checkmark.shield", title: "App permissions",
                       detail: apps.isEmpty ? "All off" : "\(apps.count) enabled", compact: true)
                {
                    Button("Review", action: permissions)
                }
                if record != nil {
                    Divider()
                    DotRow(icon: "link.badge.minus", title: "Disconnect tunnel",
                           detail: "Remove this tunnel and its saved key from this Mac.", compact: true)
                    {
                        Button("Disconnect…") { context.workspace.dialog = .disconnectTunnel }
                    }
                }
            }
            .buttonStyle(DotButtonStyle(.row))
            DotNote(text: """
            OpenAI can see tool requests and results. The ABridge token stays on this Mac. \
            Pausing the tunnel stops new requests.
            """, icon: "info.circle")
        }
    }

    private var message: (title: String, subtitle: String) {
        switch state {
        case .removing:
            ("Tunnel stopped", "Unlock Keychain and retry to remove the saved OpenAI key from this Mac.")
        case .revoked: ("Access revoked", "This agent can’t connect until you issue a new access token.")
        case .remoteOff:
            ("Remote access off", "This tunnel is saved. Turn on Allow remote access in MCP Server to use it.")
        case .serverPaused:
            ("Server paused", "Resuming the server may reconnect other agents too.")
        case .serverOff:
            ("Server stopped", (context.settings.serverStore.lastError ?? "Start the MCP server to connect.")
                + "\nStarting the server may reconnect other agents.")
        case .paused: ("Tunnel paused", "\(bot.name) can’t reach this Mac. Other agents are unaffected.")
        case .rejected:
            ("OpenAI key rejected", "The key may have expired or lack Tunnels: Read and Use. "
                + "Your tunnel ID and permissions are saved.")
        case .missing: ("Tunnel not found", "Check the ID and make sure the key belongs to the same organization.")
        case .keychain: ("OpenAI key unavailable", "Unlock Keychain and try again, or replace the saved key.")
        case .failed: ("Couldn’t start the tunnel", "Check that ABridge can run the bundled OpenAI client.")
        case .starting: ("Connecting to OpenAI…", "Waiting for the secure tunnel to come online.")
        case .offline: ("Reconnecting…", "Keep this Mac awake and online. The tunnel will retry automatically.")
        case .setup: ("Finish connecting", "Your setup progress is saved for this agent.")
        case .ready: readyMessage
        case .connected: ("Connection verified", apps.isEmpty ? "\(bot.name) can reach ABridge. No apps are shared."
                : "\(bot.name) has access to \(apps.formatted(.list(type: .and))).")
        }
    }

    private var readyMessage: (title: String, subtitle: String) {
        switch (discovered, unconfirmed) {
        case (true, true): ("Test not confirmed", "The tunnel is online, but delivery of the last test is unclear.")
        case (true, false): ("Test your connection", "ChatGPT discovered the tools. Send the setup test to finish.")
        case (false, true): ("Plugin not confirmed", "Refresh the plugin’s tools in ChatGPT, then continue setup.")
        case (false, false): ("Add the ChatGPT plugin", "The tunnel is online. Create and install the plugin next.")
        }
    }

    @ViewBuilder private var actions: some View {
        switch state {
        case .removing: Button("Retry removal…") { context.workspace.dialog = .disconnectTunnel }
        case .revoked: Button("Issue token…") { context.workspace.dialog = .confirm(.issue) }
        case .remoteOff: EmptyView()
        case .serverPaused, .serverOff: Button(context.settings.serverActionTitle + " server") { context.resume() }
        case .paused: Button("Resume tunnel", action: resume)
        case .rejected, .keychain, .missing:
            Button("Replace key…") { context.setUpTunnel(.replace, for: bot) }
            Button("Try again", action: resume).buttonStyle(DotButtonStyle(.secondary))
            if state == .missing {
                Button("Change tunnel…") { context.workspace.dialog = .disconnectTunnel }
                    .buttonStyle(DotButtonStyle(.secondary))
            }
        case .failed: Button("Try again", action: resume)
        case .starting, .offline: ProgressView().controlSize(.small)
        case .ready where discovered && unconfirmed:
            Button("Test again") { context.setUpTunnel(.test, for: bot) }
        case .setup, .ready: Button("Continue setup") { context.setUpTunnel(.connect, for: bot) }
        case .connected:
            Button("Choose permissions", action: permissions)
            Button("View activity") { context.workspace.tab = .activity }.buttonStyle(DotButtonStyle(.secondary))
        }
    }

    @ViewBuilder private var toggle: some View {
        if record?.mode == .paused {
            Button("Resume", action: resume).disabled(!context.remoteReady)
        } else if record?.mode == .active {
            Button("Pause") {
                tunnels.pause(bot.id)
                context.record(bot, event: "Tunnel paused", detail: "OpenAI · This agent only")
            }
        }
    }

    private var keySummary: String {
        if state == .removing { return "Waiting for Keychain to remove the saved key" }
        if state == .rejected { return "Expired or missing Tunnels: Read and Use" }
        if state == .keychain { return "Keychain unavailable" }
        return record == nil || record?.mode == .draft ? "Not configured" : "Keychain · Requires Tunnels: Read and Use"
    }

    private func permissions() {
        context.workspace.tab = .permissions
    }

    private func resume() {
        guard context.remoteReady else { return }
        tunnels.resume(bot.id)
        guard record?.mode == .active else {
            context.workspace.error = ("Couldn’t resume the tunnel", TunnelSetupError.unavailable.localizedDescription)
            return
        }
        context.record(bot, event: "Tunnel requested", detail: "OpenAI · This agent only")
    }
}
