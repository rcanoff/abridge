import SwiftUI

struct RemoteListenerRow: View {
    let settings: SettingsStore
    let bot: BotProfile
    let pair: (Bool) -> Void
    @State private var status: RemoteStatus = .starting

    var body: some View {
        let available = settings.remoteGeneration != nil
        let canPair = available && status == .ready && bot.token != nil && settings.bots.pairing == nil
        VStack(alignment: .leading, spacing: 12) {
            if bot.isGrokBot {
                if !canPair { listenerStatus }
                grok.disabled(!canPair)
            } else {
                HStack {
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Tailcat (Grok Bot or another computer)").font(.headline)
                        Text("Pair one computer with \(bot.name).").font(.callout).foregroundStyle(.secondary)
                        listenerStatus
                    }
                    Spacer()
                    Button("Pair Device…") { pair(false) }.disabled(!canPair)
                }
                Divider()
                DisclosureGroup("Set up Grok Bot") { grok.disabled(!canPair).padding(.top, 8) }
                DisclosureGroup("Set up another client") {
                    VStack(alignment: .leading, spacing: 8) {
                        Text("On the Mac or Linux machine running your client, install Rust, then run this "
                            + "from the ABridge source directory:")
                        Text("cargo install --locked --path rust/abridge_remote")
                            .monospaced().textSelection(.enabled)
                        Text("Choose Pair Device and run `abridge-connect pair` on that machine.")
                        Text("""
                        Use a separate profile name for each simultaneous connection: \
                        `abridge-connect pair work`, then `abridge-connect stdio work`.
                        """)
                        .textSelection(.enabled)
                    }
                    .font(.callout)
                }
            }
        }
        .task(id: settings.remoteGeneration) { await settings.watchRemoteStatus($status) }
    }

    private var grok: some View {
        GrokBotSetup(bot: bot, pair: { pair(true) })
    }

    @ViewBuilder private var listenerStatus: some View {
        if let blocker = settings.remoteBlocker {
            Text(blocker).textSelection(.enabled)
        } else {
            switch status {
            case .starting:
                Text("Starting remote access…")
            case .ready, .guideSent:
                Label("Listening for paired devices", systemImage: "lock.shield")
            case .unavailable:
                RemoteUnavailableLabel()
            }
        }
    }
}

struct RemoteUnavailableLabel: View {
    var body: some View {
        Label("Remote access unavailable. Restart the server in MCP Server to retry.",
              systemImage: "exclamationmark.triangle")
            .foregroundStyle(.red).textSelection(.enabled)
    }
}

extension SettingsStore {
    /// The server generation that can serve remote devices. Nil while a switch or the server is off.
    var remoteGeneration: Int? {
        guard appSettings.experimentalFeaturesEnabled, appSettings.remoteAccessEnabled, canConfigureAgent
        else { return nil }
        return serverStore.generation
    }

    /// Why no remote device can connect, whatever its own state.
    var remoteBlocker: String? {
        if !appSettings.experimentalFeaturesEnabled || !appSettings.remoteAccessEnabled {
            return "Remote access is off. Turn it on in MCP Server."
        }
        if isPaused { return "The server is paused. Resume it in MCP Server." }
        if serverStore.isStarting { return "Starting the server…" }
        if !canConfigureAgent { return serverStore.lastError ?? "The server is stopped. Start it in MCP Server." }
        return nil
    }

    /// Run from `.task(id: remoteGeneration)`, so a restart or a switch starts a fresh watch.
    func watchRemoteStatus(_ status: Binding<RemoteStatus>, for device: RemoteDevice? = nil) async {
        status.wrappedValue = .starting
        while remoteGeneration != nil, !Task.isCancelled {
            let latest = await serverStore.remoteStatus(for: device) ?? .unavailable
            guard !Task.isCancelled else { return }
            if status.wrappedValue != latest { status.wrappedValue = latest }
            let waiting = latest == .starting || (device != nil && latest == .ready)
            do { try await Task.sleep(for: .seconds(waiting ? 1 : 5)) } catch { return }
        }
    }
}
