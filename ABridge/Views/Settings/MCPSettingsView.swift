import SwiftUI

struct MCPSettingsView: View {
    let settingsStore: SettingsStore
    let serverStore: ServerStore
    var forRemoteSetup = false
    @State private var portText = ""

    private var port: UInt16? {
        guard let port = UInt16(portText), port > 0 else { return nil }
        return port
    }

    private var changed: Bool {
        port != settingsStore.appSettings.mcpPort
    }

    private var setupAvailable: Bool {
        settingsStore.canConfigureAgent && !changed
    }

    var body: some View {
        SettingsForm {
            if forRemoteSetup { remoteAccess }
            Section {
                Toggle("Enable server", isOn: Binding(
                    get: { settingsStore.appSettings.mcpEnabled },
                    set: { value in Task { await settingsStore.applyMCPEnabledChange(value) } }
                ))
                ServerSummary(settings: settingsStore)
                LabeledContent("Port") {
                    TextField("Port", text: $portText, prompt: Text("3020"))
                        .labelsHidden()
                        .frame(width: 84)
                        .multilineTextAlignment(.trailing)
                        .onSubmit(applyPort)
                    Button("Apply", action: applyPort)
                        .disabled(!changed || port == nil || serverStore.isStarting)
                }
                if port == nil {
                    Text("Enter a port from 1 to 65535.").foregroundStyle(.red)
                } else if changed {
                    Text("Apply the port before copying setup. Existing agents will need the new address.")
                        .foregroundStyle(.secondary)
                }
                if let error = serverStore.lastError {
                    Label(error, systemImage: "exclamationmark.triangle.fill")
                        .foregroundStyle(.red).textSelection(.enabled)
                    Text("If the port is busy, stop the other server and retry, or apply a different port.")
                        .foregroundStyle(.secondary)
                }
                if settingsStore.canConfigureAgent {
                    LabeledContent("Active endpoint") {
                        Text(settingsStore.endpointURL).monospaced().textSelection(.enabled)
                    }
                }
            } header: {
                Text("Server")
            } footer: {
                Text("The HTTP endpoint is local to this Mac. Pausing lasts until you resume or relaunch ABridge.")
            }
            Section {
                LabeledContent("Restart the server") {
                    Button("Restart") { Task { await settingsStore.restartServer() } }
                        .disabled(!setupAvailable)
                }
            } footer: {
                Text("Set up local connections in each agent’s Access token tab. "
                    + "Restarting keeps agent access and activity.")
            }
            if !forRemoteSetup { remoteAccess }
        }
        .onChange(of: settingsStore.appSettings.mcpPort, initial: true) { _, value in portText = String(value) }
    }

    @ViewBuilder private var remoteAccess: some View {
        if settingsStore.appSettings.experimentalFeaturesEnabled {
            RemoteAccessSection(settings: settingsStore)
        }
    }

    private func applyPort() {
        guard let port, changed, !serverStore.isStarting else { return }
        Task { await settingsStore.applyPortChange(port) }
    }
}
