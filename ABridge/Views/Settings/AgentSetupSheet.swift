import SwiftUI

struct AgentSetupSheet: View {
    let settings: SettingsStore
    let bot: BotProfile
    @Environment(\.dismiss) private var dismiss
    @State private var verifying = false

    var body: some View {
        AgentConnectionView(settings: settings, bot: bot, verifying: $verifying,
                            back: { dismiss() }, finish: { dismiss() })
            .padding(24)
            .frame(width: 540, height: 420)
    }
}

/// The same setup and verification are available from both the first-run guide and Settings.
struct AgentConnectionView: View {
    let settings: SettingsStore
    let bot: BotProfile
    @Binding var verifying: Bool
    var onboarding = false
    let back: () -> Void
    let finish: () -> Void
    @State private var harness: AgentHarness = .omp
    @State private var baseline: UInt64?

    private struct Attempt: Equatable {
        let harness: AgentHarness
        let generation: Int
        let ready: Bool
    }

    private var server: ServerStore {
        settings.serverStore
    }

    private var verified: Bool {
        guard settings.canConfigureAgent, let baseline else { return false }
        return bot.hasConnected(as: harness, in: server.clients, after: baseline)
    }

    private func currentToken() -> String? {
        guard settings.canConfigureAgent else { return nil }
        return settings.bots.profiles.first { $0.id == bot.id }?.token
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 12) {
                AgentLogo(agent: harness, size: 42)
                Text(verifying ? (verified ? "You’re connected" : "Verify the connection") : "Connect \(bot.name)")
                    .font(.title2.bold())
                Spacer()
            }
            if currentToken() == nil {
                Text("Start the server before configuring an agent.")
                ServerSummary(settings: settings)
                if let error = server.lastError { Text(error).foregroundStyle(.red).textSelection(.enabled) }
            } else if verifying {
                verification
            } else {
                command
            }
            Spacer(minLength: 4)
            Divider()
            HStack {
                Button(verifying ? "Back" : (onboarding ? "Choose apps" : "Cancel")) {
                    if verifying { verifying = false } else { back() }
                }
                .keyboardShortcut(.cancelAction)
                Spacer()
                if verifying, !verified {
                    Button("Check again") { Task { await server.refreshClients() } }
                }
                Button(verifying ? "Done" : "Continue") {
                    if verifying { finish() } else { verifying = true }
                }
                .buttonStyle(.borderedProminent)
                .keyboardShortcut(.defaultAction)
                .disabled(currentToken() == nil || baseline == nil || (verifying && !verified))
            }
        }
        .onAppear { harness = AgentHarness(rawValue: bot.client) ?? .omp }
        .task(id: Attempt(harness: harness, generation: server.generation, ready: settings.canConfigureAgent)) {
            baseline = nil
            guard settings.canConfigureAgent else { return }
            await server.refreshClients()
            guard !Task.isCancelled else { return }
            baseline = server.clients.last?.count ?? 0
            while !Task.isCancelled, !verified {
                do { try await Task.sleep(for: .seconds(2)) } catch { return }
                await server.refreshClients()
            }
        }
    }

    @ViewBuilder
    private var command: some View {
        Picker("Client", selection: $harness) {
            ForEach(AgentHarness.allCases) { agent in
                Label { Text(agent.label) } icon: { AgentLogo(agent: agent, size: 18) }
                    .tag(agent)
            }
        } currentValueLabel: {
            Text(harness.label)
        }
        HStack(alignment: .top) {
            Image(systemName: "terminal").foregroundStyle(.tint)
            VStack(alignment: .leading, spacing: 3) {
                Text(harness.destination).bold()
                Text(harness.note).foregroundStyle(.secondary)
            }
        }
        VStack(alignment: .leading, spacing: 7) {
            HStack {
                Text("Command preview").fontWeight(.medium)
                Spacer()
                Text(harness == .hermes ? "No key in command" : "Key hidden").foregroundStyle(.secondary)
            }
            Text(harness.setup(endpoint: settings.endpointURL, token: AgentHarness.tokenPlaceholder))
                .font(.system(.callout, design: .monospaced))
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(12)
                .background(.quaternary, in: .rect(cornerRadius: 9))
        }
        HStack {
            CopyButton(title: harness == .hermes ? "Copy command" : "Copy with access key") {
                guard let token = currentToken() else { return nil }
                return harness.setup(endpoint: settings.endpointURL, token: token)
            }
            if harness == .hermes {
                CopyButton(title: "Copy access key", value: currentToken)
            }
        }
        .id(harness)
        .disabled(baseline == nil)
        Text(harness == .hermes
            ? "Keep the key private. Copy it only when Hermes asks."
            : "The copied command contains your real access key. Treat it like a password.")
            .font(.callout)
            .foregroundStyle(.secondary)
    }

    private var verification: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(verified
                ? "\(harness.label) completed an authenticated MCP handshake."
                : "Open \(harness.label) or reconnect its MCP server after adding ABridge.")
            LabeledContent("Local server", value: settings.endpointURL)
            Divider()
            LabeledContent(harness.label) {
                if verified {
                    Label("Verified", systemImage: "checkmark.circle.fill").foregroundStyle(.green)
                } else {
                    ProgressView().controlSize(.small)
                    Text("Waiting for a new connection…").foregroundStyle(.secondary)
                }
            }
            if !verified {
                Text("Only a new connection using this agent’s token and identifying itself as \(harness.label) "
                    + "counts. No tools are called during verification.")
                    .font(.callout).foregroundStyle(.secondary)
            }
        }
        .padding(16)
        .background(.quaternary, in: .rect(cornerRadius: 12))
    }
}
