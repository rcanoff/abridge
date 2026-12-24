import SwiftUI

struct RemoteDeviceRow: View {
    let context: BotContext
    let bot: BotProfile
    let device: RemoteDevice
    @State private var confirming = false
    /// Captured when renaming starts, so the sheet never follows a later selection or row change.
    @State private var renaming: RemoteDevice?
    @State private var working = false

    private var settings: SettingsStore {
        context.settings
    }

    private var fingerprint: String {
        String(device.id.prefix(16))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 6) {
                        Text(device.name).fontWeight(.medium)
                        Button { renaming = device } label: {
                            Image(systemName: "pencil").font(.system(size: 13))
                                .frame(width: 25, height: 25).contentShape(.rect)
                        }
                        .foregroundStyle(.secondary).buttonStyle(.plain).help("Rename device")
                        .accessibilityLabel("Rename device")
                    }
                    Text("\(bot.name) · \(fingerprint)")
                        .font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
                }
                Spacer()
                if device.isPaused {
                    Button("Resume") { setPaused(false) }.disabled(settings.remoteGeneration == nil)
                } else {
                    Button("Pause") { setPaused(true) }
                }
                Button("Revoke…", role: .destructive) { confirming = true }
                    .confirmationDialog("Revoke access for \(device.name)?", isPresented: $confirming,
                                        titleVisibility: .visible)
                    {
                        Button("Revoke Access", role: .destructive, action: revoke)
                    } message: {
                        Text("The device with fingerprint \(fingerprint) will lose access through \(bot.name) "
                            + "and need to pair again. Other agents keep their connections.")
                    }
            }
            .disabled(working)
            if device.isPaused {
                Label("Paused. This device can’t connect.", systemImage: "pause.circle")
            }
            if let blocker = settings.remoteBlocker {
                Text(blocker).textSelection(.enabled)
            } else if !device.isPaused {
                RemoteGuideStatus(context: context, device: device, isGrok: bot.isGrokBot)
                    .id(settings.serverStore.accessRevision)
            }
            Text("This device gets the agent’s current and future permissions. "
                + "On a Grok Bot computer, every Grok Bot on that account shares them.")
                .font(.callout).foregroundStyle(.secondary)
            if !bot.isGrokBot {
                Text("Use `abridge-connect stdio` for MCP. If you named the profile, append its name.")
                    .font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
            }
            DisclosureGroup(bot.isGrokBot ? "Update Grok Bot" : "Using Grok Bot?") {
                GrokBotSetup(bot: bot).padding(.top, 8)
                Text("Removing a connector in Grok doesn’t revoke access. Choose Revoke here first.")
                    .font(.callout).foregroundStyle(.secondary)
            }
        }
        .sheet(item: $renaming) { RemoteDeviceRenameSheet(context: context, device: $0) }
    }

    private func setPaused(_ paused: Bool) {
        working = true
        Task {
            defer { working = false }
            do {
                try await settings.setRemotePaused(paused, for: device)
                record(paused ? "Device paused" : "Device resumed")
            } catch let error as ServerOperationError {
                // The choice is already saved. Only applying it to the server failed.
                record(paused ? "Device paused" : "Device resumed")
                context.workspace.error = (paused ? "Pause saved, but the server couldn’t apply it"
                    : "Resume saved, but the server couldn’t apply it", error.message)
            } catch {
                context.workspace.error = (paused ? "Couldn’t pause the device" : "Couldn’t resume the device",
                                           error.localizedDescription)
            }
        }
    }

    private func revoke() {
        working = true
        Task {
            defer { working = false }
            do {
                try await settings.removeRemoteDevice(device)
                record("Device access revoked")
            } catch let error as ServerOperationError {
                // The pairing is already gone, and this row with it. Report only the server failure.
                record("Device access revoked")
                context.workspace.error = ("Device revoked, but the server couldn’t apply the change", error.message)
            } catch {
                context.workspace.error = ("Couldn’t revoke the device", error.localizedDescription)
            }
        }
    }

    private func record(_ event: String) {
        context.record(bot, event: event, detail: "Tailcat · This agent only")
    }
}

private struct RemoteGuideStatus: View {
    let context: BotContext
    let device: RemoteDevice
    let isGrok: Bool
    @State private var status: RemoteStatus = .starting

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            switch status {
            case .starting:
                Text("Starting remote access…")
            case .ready:
                Label("Listening for this device", systemImage: "lock.shield")
                if isGrok {
                    Text("Once the connector is registered, send this test in a new message. "
                        + "No app permissions are needed.")
                }
            case .guideSent:
                Label("Guide sent", systemImage: "paperplane")
                Text(isGrok
                    ? "Check that Grok Bot received the guide before choosing permissions."
                    : "Check the reply on the other computer before choosing permissions.")
                    .font(.callout).foregroundStyle(.secondary)
                Button("Choose Permissions") { context.workspace.tab = .permissions }
                    .buttonStyle(DotButtonStyle())
            case .unavailable:
                RemoteUnavailableLabel()
            }
            if isGrok, status == .ready || status == .guideSent {
                CopyButton(title: "Copy Test Prompt") {
                    "Using only the ABridge connector you just set up, call abridge_get_skill_guide with {}. "
                        + "Report success or failure. Don’t call any other tool or read any personal data."
                }
            }
        }
        .task(id: context.settings.remoteGeneration) {
            await context.settings.watchRemoteStatus($status, for: device)
        }
    }
}

private struct RemoteDeviceRenameSheet: View {
    let context: BotContext
    let device: RemoteDevice
    @State private var name: String
    @State private var error: String?
    @FocusState private var enteringName: Bool
    @Environment(\.dismiss) private var dismiss

    init(context: BotContext, device: RemoteDevice) {
        self.context = context
        self.device = device
        _name = State(initialValue: device.name)
    }

    /// Looked up from the captured device, never from the current selection.
    private var bot: BotProfile? {
        context.profiles.first { $0.id == device.botID }
    }

    private var trimmedName: String {
        name.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Rename device").font(.title2.bold()).accessibilityAddTraits(.isHeader)
            Grid(alignment: .leading, verticalSpacing: 10) {
                GridRow {
                    Text("Device name")
                    TextField("Device name", text: $name).labelsHidden().focused($enteringName)
                }
                if let bot {
                    GridRow {
                        Text("Agent")
                        Text(bot.name).textSelection(.enabled)
                    }
                }
                GridRow {
                    Text("Fingerprint")
                    Text(verbatim: String(device.id.prefix(16))).monospaced().textSelection(.enabled)
                }
            }
            if !trimmedName.isEmpty, !RemoteAccess.validName(trimmedName) {
                Text("Use up to 48 characters on one line.").font(.callout).foregroundStyle(.red)
            }
            if let error {
                Label(error, systemImage: "exclamationmark.triangle")
                    .font(.callout).foregroundStyle(.red).textSelection(.enabled)
            }
            Divider()
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }.buttonStyle(.bordered).keyboardShortcut(.cancelAction)
                Button("Save") { Task { await save() } }
                    .buttonStyle(.borderedProminent).keyboardShortcut(.defaultAction)
                    .disabled(!RemoteAccess.validName(trimmedName) || trimmedName == device.name)
            }
        }
        .padding(24)
        .frame(width: 434)
        .onAppear { enteringName = true }
    }

    private func save() async {
        guard let bot, context.settings.bots.device(for: device.botID)?.id == device.id else {
            error = "This device is no longer paired with this agent."
            return
        }
        do {
            try await context.settings.renameRemoteDevice(device, to: trimmedName)
            context.record(bot, event: "Device renamed", detail: "Tailcat · This agent only")
            dismiss()
        } catch {
            self.error = error.localizedDescription
        }
    }
}
