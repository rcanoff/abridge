import SwiftUI

struct RemotePairingSheet: View {
    let settings: SettingsStore
    let bot: BotProfile
    let isGrok: Bool
    @Environment(\.dismiss) private var dismiss
    @State private var name: String
    @State private var fingerprint = ""
    @State private var clearedLongEntry = false
    @State private var request: RemoteEnrollment?
    @State private var phase = Phase.starting

    init(settings: SettingsStore, bot: BotProfile, isGrok: Bool) {
        self.settings = settings
        self.bot = bot
        self.isGrok = isGrok
        _name = State(initialValue: isGrok ? "Grok Bot" : "")
    }

    private enum Phase: Equatable {
        case starting, inviting, comparing(String), approving, paired, failed(String)
    }

    private var deviceName: String {
        name.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var enteredFingerprint: String {
        fingerprint.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// The connector prints the first 16 characters of its public key in lowercase hex.
    static func fingerprintMatches(_ entry: String, peerKey: String) -> Bool {
        let entry = entry.trimmingCharacters(in: .whitespacesAndNewlines)
        return entry.count == 16 && entry.allSatisfy { $0.isASCII && $0.isHexDigit }
            && entry.lowercased() == peerKey.prefix(16)
    }

    /// The request still owns the reservation, on the same server run and the same agent credential.
    private var current: Bool {
        guard let request else { return false }
        return settings.bots.pairing === request && settings.remoteGeneration == request.generation
            && settings.bots.profiles.contains(request.bot)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(isGrok ? "Pair Grok Bot" : "Pair a device").font(.title2.bold())
            switch phase {
            case let .failed(message):
                Label(message, systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.red).textSelection(.enabled)
                if isGrok, settings.bots.device(for: bot.id) == nil {
                    Text("Before pairing again, request a new masked field with a different name in Grok Bot. "
                        + "Never reuse an invitation or retry a fingerprint mismatch.")
                        .font(.callout).foregroundStyle(.secondary)
                }
            case .paired:
                Label("\(deviceName) is paired with \(bot.name)", systemImage: "checkmark.circle.fill").font(.headline)
                if settings.remoteGeneration == nil {
                    Text("Resume the server and enable Remote Access to connect. No new invitation is needed.")
                        .font(.callout).foregroundStyle(.secondary)
                }
                if isGrok {
                    Text("Choose Done and finish setup in Grok Bot. Then check Connections on this Mac "
                        + "to see whether Grok Bot has requested the guide.")
                } else {
                    Text("Set your client’s MCP server command to:")
                    Text("abridge-connect stdio").monospaced().textSelection(.enabled)
                    Text("If you named the profile, append its name after `stdio`.")
                        .font(.callout).foregroundStyle(.secondary)
                }
            case .approving:
                ProgressView("Finishing pairing…")
            case .starting, .inviting, .comparing:
                deviceFields
                Divider()
                if case let .comparing(key) = phase {
                    comparison(key)
                } else if isGrok {
                    grokInvitation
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
                TextField("Device name", text: $name, prompt: Text(isGrok ? "Grok Bot" : "Work laptop"))
                    .labelsHidden()
            }
            GridRow {
                Text("Agent")
                Text(bot.name).textSelection(.enabled)
            }
        }
        Text(isGrok
            ? "All Grok Bots on the account you pair share this agent’s current and future permissions."
            : "This device gets the agent’s current and future permissions. "
            + "For Grok Bot, all Grok Bots on the paired account share those permissions.")
            .font(.callout).foregroundStyle(.secondary)
        if !deviceName.isEmpty, !RemoteAccess.validName(deviceName) {
            Text("Use up to 48 characters on one line.").font(.callout).foregroundStyle(.red)
        }
    }

    private func comparison(_ key: String) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(isGrok
                ? "Enter or paste the 16-character fingerprint Grok Bot shows you."
                : "Enter or paste the 16-character fingerprint shown on the computer you want to pair.")
            // Masked, so an invitation pasted here by mistake is never shown.
            SecureField("Fingerprint", text: $fingerprint, prompt: Text("16 characters"))
                .labelsHidden()
                .onChange(of: fingerprint) {
                    if enteredFingerprint.count > 16 {
                        fingerprint = ""
                        clearedLongEntry = true
                    } else if !fingerprint.isEmpty {
                        clearedLongEntry = false
                    }
                }
            if clearedLongEntry {
                Label("That was longer than 16 characters, so it was cleared. Enter only the fingerprint.",
                      systemImage: "exclamationmark.triangle")
                    .font(.callout).foregroundStyle(.red)
            } else if Self.fingerprintMatches(fingerprint, peerKey: key) {
                Label("Fingerprint matches", systemImage: "checkmark.circle.fill")
                    .font(.callout).foregroundStyle(.green)
            } else if enteredFingerprint.count == 16 {
                Label("Fingerprint doesn’t match. If you entered it correctly, reject this request.",
                      systemImage: "xmark.octagon.fill")
                    .font(.callout).foregroundStyle(.red)
            }
            Text("You can approve only if all 16 characters match. Otherwise, reject the request. "
                + "Each Grok account’s computer has its own fingerprint.")
                .font(.callout).foregroundStyle(.secondary)
        }
    }

    private var copyInvitation: some View {
        CopyButton(title: "Copy Invitation", sensitive: true, value: currentInvitation)
            .disabled(phase != .inviting || !current)
    }

    private var grokInvitation: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Paste only in the new, empty masked field starting with ABRIDGE_INVITATION_ in Grok Bot.")
            copyInvitation
            Text("Never paste it into a chat message. It works once and expires within five minutes.")
                .font(.callout).foregroundStyle(.secondary)
        }
    }

    private var invitation: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("For Grok Bot, paste only into a new masked field starting with ABRIDGE_INVITATION_. "
                + "For another client, run this command and use its private prompt:")
            HStack {
                Text("abridge-connect pair").monospaced().textSelection(.enabled)
                Spacer()
                copyInvitation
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
                Button("Reject", action: reject).keyboardShortcut(.cancelAction)
                Button("Approve") { approve(key) }
                    .buttonStyle(.borderedProminent)
                    .disabled(!current || !RemoteAccess.validName(deviceName)
                        || !Self.fingerprintMatches(fingerprint, peerKey: key))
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
        guard !Task.isCancelled else { return }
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
                if phase != .comparing(key) {
                    fingerprint = ""
                    clearedLongEntry = false
                    phase = .comparing(key)
                }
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

    private func reject() {
        guard isGrok else { return cancel() }
        release()
        phase = .failed("You rejected this request. Nothing was paired.")
    }

    private func approve(_ key: String) {
        guard current, let request, RemoteAccess.validName(deviceName),
              Self.fingerprintMatches(fingerprint, peerKey: key)
        else { return }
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
