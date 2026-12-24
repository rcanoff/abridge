import SwiftUI

struct RemotePairingSheet: View {
    let settings: SettingsStore
    let bot: BotProfile
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var request: RemoteEnrollment?
    @State private var phase = Phase.starting

    private enum Phase: Equatable {
        case starting, inviting, comparing(String), approving, paired, failed(String)
    }

    private var deviceName: String {
        name.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// The request still owns the reservation, on the same server run and the same agent credential.
    private var current: Bool {
        guard let request else { return false }
        return settings.bots.pairing === request && settings.remoteGeneration == request.generation
            && settings.bots.profiles.contains(request.bot)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Pair a device").font(.title2.bold())
            switch phase {
            case let .failed(message):
                Label(message, systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.red).textSelection(.enabled)
            case .paired:
                Label("\(deviceName) is paired with \(bot.name)", systemImage: "checkmark.circle.fill").font(.headline)
                if settings.remoteGeneration == nil {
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
                    Text("Compare this fingerprint with the one shown on the computer you want to pair.")
                    Text(verbatim: String(key.prefix(16))).font(.title2.monospaced().bold())
                    Text("Approve only if all 16 characters match. Otherwise, reject the request. "
                        + "Each Grok account’s computer has its own fingerprint.")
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
                Text(bot.name).textSelection(.enabled)
            }
        }
        Text("This device gets the agent’s current and future permissions. "
            + "For Grok Bot, all Grok Bots on the paired account share those permissions.")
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
                    .disabled(!current || !RemoteAccess.validName(deviceName))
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
        let generation = settings.serverStore.generation
        guard await settings.serverStore.remoteStatus() == .ready, settings.remoteGeneration == generation,
              !Task.isCancelled
        else {
            phase = .failed("Remote access isn’t ready. Check the server status.")
            return
        }
        do {
            let enrollment = try await settings.beginRemotePairing(for: bot)
            guard !Task.isCancelled else {
                settings.cancelRemotePairing(enrollment)
                return
            }
            request = enrollment
        } catch {
            phase = .failed(error.localizedDescription)
            return
        }
        // Approval takes ownership of the request. Otherwise even a late start must be cancelled on dismissal.
        defer { release() }
        while let request, !Task.isCancelled {
            guard current, let snapshot = request.session?.snapshot(), !snapshot.failed else {
                phase = .failed("Pairing expired or was interrupted. Choose Pair Device again for a new invitation.")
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
        guard current, let snapshot = request?.session?.snapshot(), !snapshot.failed, snapshot.peerKey == nil
        else { return nil }
        return snapshot.invitation
    }

    private func release() {
        guard let request else { return }
        self.request = nil
        settings.cancelRemotePairing(request)
    }

    private func cancel() {
        release()
        dismiss()
    }

    private func approve(_ key: String) {
        guard current, let request, RemoteAccess.validName(deviceName) else { return }
        let name = deviceName
        self.request = nil
        phase = .approving
        Task {
            do {
                try await settings.approveRemotePairing(request, peerKey: key, name: name)
                phase = .paired
            } catch {
                settings.cancelRemotePairing(request)
                phase = .failed(error.localizedDescription)
            }
        }
    }
}
