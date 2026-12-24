import SwiftUI

struct RemoteAccessSection: View {
    let settings: SettingsStore
    @State private var showingPairing = false
    @State private var removing = false
    @State private var removalError: String?

    var body: some View {
        let devices = settings.remoteDevices
        Section {
            Toggle(isOn: Binding(
                get: { settings.appSettings.remoteAccessEnabled },
                set: { enabled in Task { await settings.applyRemoteAccessChange(enabled) } }
            )) {
                Text("Allow remote access")
                Text("Each paired device gets one agent’s permissions over an encrypted relay or direct connection.")
                    .font(.callout).foregroundStyle(.secondary)
            }
            .disabled(settings.serverStore.isStarting || removing)
            .sheet(isPresented: $showingPairing) {
                RemotePairingSheet(settings: settings)
            }
            if settings.appSettings.remoteAccessEnabled {
                RemoteListenerRow(settings: settings) { showingPairing = true }
                    .id(settings.serverStore.generation)
                    .disabled(removing)
                GrokBotSetup()
                    .disabled(removing || settings.serverStore.isStarting)
                DisclosureGroup("Set up another client") {
                    VStack(alignment: .leading, spacing: 8) {
                        Text("On the Mac or Linux machine running your client, install Rust, then run this "
                            + "from the ABridge source directory:")
                        Text("cargo install --locked --path rust/abridge_remote")
                            .monospaced().textSelection(.enabled)
                        Text("Choose Pair Device and run `abridge-connect pair` on that machine.")
                        Text("Use a separate profile name for each simultaneous connection.")
                    }
                    .font(.callout)
                }
            }
            ForEach(devices) { device in
                RemoteDeviceRow(device: device, bot: settings.bots.profiles.first { $0.id == device.botID }?.name) {
                    revoke(device)
                }
                .disabled(removing || settings.serverStore.isStarting)
            }
            if let removalError {
                Text(removalError).foregroundStyle(.red).textSelection(.enabled)
            }
        } header: {
            Text("Remote Access")
        } footer: {
            if !devices.isEmpty {
                if settings.appSettings.remoteAccessEnabled {
                    Text("Use `abridge-connect stdio` for MCP. If you named the profile, append its name.")
                        .textSelection(.enabled)
                } else {
                    Text("Devices stay paired but can’t connect while remote access is off.")
                }
            }
        }
    }

    private func revoke(_ device: RemoteDevice) {
        removalError = nil
        removing = true
        Task {
            defer { removing = false }
            do {
                try await settings.removeRemoteDevice(device)
            } catch {
                removalError = error.localizedDescription
            }
        }
    }
}
