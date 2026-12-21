import SwiftUI

struct MCPSettingsView: View {
    let settingsStore: SettingsStore
    let serverStore: ServerStore
    @State private var portText = ""
    @State private var showResetConfirmation = false
    @State private var isAddingToAgent = false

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
        Form {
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
                Text("Only available on this Mac. Pausing lasts until you resume or next launch ABridge.")
            }
            Section {
                HStack {
                    Text("Access key")
                    Spacer()
                    if let token = serverStore.bearerToken {
                        Text(APIKeyFormatting.maskAPIKey(token))
                            .monospaced()
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .foregroundStyle(.secondary)
                            .accessibilityLabel("Access key hidden")
                    }
                    CopyButton(title: "Copy", value: settingsStore.copyBearerToken)
                        .disabled(!setupAvailable)
                        .accessibilityLabel("Copy access key")
                    Button("Reset…", role: .destructive) { showResetConfirmation = true }
                        .disabled(serverStore.isStarting)
                }
                if let notice = settingsStore.tokenResetNotice {
                    Text(notice).foregroundStyle(.orange)
                }
            } header: {
                Text("Authentication")
            } footer: {
                Text("Never share the access key or a copied setup command outside this Mac.")
            }
            Section {
                LabeledContent("Agent setup") {
                    Button("Add agent…") { isAddingToAgent = true }.disabled(!setupAvailable)
                }
                LabeledContent("Restart the server") {
                    Button("Restart") { Task { await settingsStore.restartServer() } }
                        .disabled(!setupAvailable)
                }
            } footer: {
                Text("Restarting keeps your app choices and recent activity. Agents may need to reconnect.")
            }
        }
        .formStyle(.grouped)
        .onChange(of: settingsStore.appSettings.mcpPort, initial: true) { _, value in portText = String(value) }
        .sheet(isPresented: $isAddingToAgent) { AgentSetupSheet(settings: settingsStore) }
        .confirmationDialog("Reset access key?", isPresented: $showResetConfirmation, titleVisibility: .visible) {
            Button("Reset access key", role: .destructive) { Task { await settingsStore.resetBearerToken() } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("The old key will stop working. Update every agent with the new key.")
        }
    }

    private func applyPort() {
        guard let port, changed, !serverStore.isStarting else { return }
        Task { await settingsStore.applyPortChange(port) }
    }
}
