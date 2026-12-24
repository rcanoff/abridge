import SwiftUI

struct RemotePairingSheet: View {
    let settings: SettingsStore
    @Environment(\.dismiss) private var dismiss
    @State private var botID: String?
    @State private var name = ""
    @State private var generation = 0
    @State private var pairing: RemotePairing?
    @State private var phase = Phase.starting

    private enum Phase: Equatable {
        case starting, inviting, comparing(String), approving, paired, failed(String)
    }

    private var bot: BotProfile? {
        settings.bots.profiles.first { $0.id == botID && $0.token != nil }
    }

    private var deviceName: String {
        name.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var currentAccessEnabled: Bool {
        settings.appSettings.experimentalFeaturesEnabled && settings.appSettings.remoteAccessEnabled
            && settings.canConfigureAgent
    }

    private var current: Bool {
        currentAccessEnabled && settings.serverStore.generation == generation
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Pair a device").font(.title2.bold())
            switch phase {
            case let .failed(message):
                Label(message, systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.red).textSelection(.enabled)
            case .paired:
                Label("\(deviceName) is paired", systemImage: "checkmark.circle.fill").font(.headline)
                if !currentAccessEnabled {
                    Text("Resume the server and enable Remote Access to connect. No new invitation is needed.")
                        .font(.callout).foregroundStyle(.secondary)
                }
                Text("Grok Bot can now finish setup. For another client, set its MCP server command to:")
                Text("abridge-connect stdio").monospaced().textSelection(.enabled)
                Text("If you named the profile, append its name after `stdio`.")
                    .font(.callout).foregroundStyle(.secondary)
            case .approving:
                ProgressView("Finishing pairing…")
            case .starting, .inviting, .comparing:
                deviceFields
                Divider()
                if case let .comparing(key) = phase {
                    Text("Compare this fingerprint with the one shown by Grok Bot or your connector.")
                    Text(verbatim: String(key.prefix(16))).font(.title2.monospaced().bold())
                    Text("Approve only if all 16 characters match. Otherwise, reject the request.")
                        .font(.callout).foregroundStyle(.secondary)
                } else {
                    invitation
                }
            }
            Spacer(minLength: 0)
            Divider()
            actions
        }
        .padding(24)
        .frame(width: 510)
        .frame(minHeight: 330)
        .interactiveDismissDisabled(phase == .approving)
        .task { await pair() }
    }

    @ViewBuilder
    private var deviceFields: some View {
        Grid(alignment: .leading, verticalSpacing: 10) {
            GridRow {
                Text("Device name")
                TextField("Device name", text: $name, prompt: Text("Work laptop")).labelsHidden()
            }
            GridRow {
                Text("Agent")
                Picker("Agent", selection: $botID) {
                    Text("Choose an agent").tag(nil as String?)
                    ForEach(settings.bots.profiles) { profile in
                        if profile.token != nil { Text(profile.name).tag(profile.id) }
                    }
                }
                .labelsHidden()
            }
        }
        Text("This device gets the agent’s current and future permissions. "
            + "For Grok Bot, all Grok Bots on your account share those permissions.")
            .font(.callout).foregroundStyle(.secondary)
        if !deviceName.isEmpty, !RemoteAccess.validName(deviceName) {
            Text("Use up to 48 characters on one line.").font(.callout).foregroundStyle(.red)
        }
    }

    private var invitation: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("For Grok Bot, paste the invitation into the masked ABRIDGE_INVITATION field. "
                + "For another client, run this command and use its private prompt:")
            HStack {
                Text("abridge-connect pair").monospaced().textSelection(.enabled)
                Spacer()
                CopyButton(title: "Copy Invitation", sensitive: true, value: currentInvitation)
                    .disabled(phase != .inviting || !current)
            }
            Text("Never paste an invitation into a message. It expires in five minutes.")
                .font(.callout).foregroundStyle(.secondary)
        }
    }

    private var actions: some View {
        HStack {
            switch phase {
            case .paired, .failed:
                Spacer()
                Button("Done") { dismiss() }.keyboardShortcut(.defaultAction)
            case .approving:
                EmptyView()
            case let .comparing(key):
                Spacer()
                Button("Reject", action: cancel).keyboardShortcut(.cancelAction)
                Button("Approve") { approve(key) }
                    .buttonStyle(.borderedProminent)
                    .disabled(!current || bot == nil || !RemoteAccess.validName(deviceName))
            case .starting, .inviting:
                ProgressView().controlSize(.small)
                Text(phase == .starting ? "Preparing invitation…" : "Waiting for device…")
                    .foregroundStyle(.secondary)
                Spacer()
                Button("Cancel", action: cancel).keyboardShortcut(.cancelAction)
            }
        }
    }

    private func pair() async {
        generation = settings.serverStore.generation
        guard await settings.serverStore.remoteStatus() == .ready, current, !Task.isCancelled else {
            phase = .failed("Remote access isn’t ready. Check the server status.")
            return
        }
        do {
            let session = try await settings.beginRemotePairing()
            guard !Task.isCancelled else {
                session.cancel()
                return
            }
            pairing = session
        } catch {
            phase = .failed(error.localizedDescription)
            return
        }
        // Approval takes ownership of the handle. Otherwise even a late start must be cancelled on dismissal.
        defer { pairing?.cancel() }
        while let pairing, !Task.isCancelled {
            let snapshot = pairing.snapshot()
            guard current, !snapshot.failed else {
                phase = .failed("Pairing expired or was interrupted.")
                return
            }
            if let key = snapshot.peerKey {
                if phase != .comparing(key) { phase = .comparing(key) }
            } else if snapshot.invitation != nil, phase == .starting {
                phase = .inviting
            }
            do { try await Task.sleep(for: .milliseconds(500)) } catch { return }
        }
    }

    private func currentInvitation() -> String? {
        guard current, let snapshot = pairing?.snapshot(), !snapshot.failed, snapshot.peerKey == nil else { return nil }
        return snapshot.invitation
    }

    private func cancel() {
        pairing?.cancel()
        pairing = nil
        dismiss()
    }

    private func approve(_ key: String) {
        guard current, let pairing, let bot, !deviceName.isEmpty else { return }
        let name = deviceName
        self.pairing = nil
        phase = .approving
        Task {
            do {
                try await settings.approveRemotePairing(pairing, peerKey: key, bot: bot, name: name)
                phase = .paired
            } catch {
                pairing.cancel()
                phase = .failed(error.localizedDescription)
            }
        }
    }
}
