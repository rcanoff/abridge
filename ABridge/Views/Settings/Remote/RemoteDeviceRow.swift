import SwiftUI

struct RemoteDeviceRow: View {
    let context: BotContext
    let bot: BotProfile
    let device: RemoteDevice
    @State private var status: RemoteStatus = .starting
    @State private var confirming = false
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
                    Text(device.name).fontWeight(.medium)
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
                switch status {
                case .starting:
                    Text("Starting remote access…")
                case .ready:
                    Label("Listening for this device", systemImage: "lock.shield")
                case .unavailable:
                    RemoteUnavailableLabel()
                }
            }
            Text("This device gets the agent’s current and future permissions. "
                + "On a Grok Bot computer, every Grok Bot on that account shares them.")
                .font(.callout).foregroundStyle(.secondary)
            Text("Use `abridge-connect stdio` for MCP. If you named the profile, append its name.")
                .font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
        }
        .task(id: settings.remoteGeneration) { await settings.watchRemoteStatus($status) }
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
