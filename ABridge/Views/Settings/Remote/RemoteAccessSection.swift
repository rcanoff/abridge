import SwiftUI

struct RemoteAccessSection: View {
    let settings: SettingsStore

    var body: some View {
        Section {
            Toggle(isOn: Binding(
                get: { settings.appSettings.remoteAccessEnabled },
                set: { enabled in Task { await settings.applyRemoteAccessChange(enabled) } }
            )) {
                Text("Allow remote access")
                Text("Turning this off stops every remote connection. Each agent’s connection settings are kept, "
                    + "and local access keeps working.")
                    .font(.callout).foregroundStyle(.secondary)
            }
            .disabled(settings.serverStore.isStarting)
        } header: {
            Text("Remote Access")
        } footer: {
            Text("Set up, pause or remove a connection in each agent’s Connections tab.")
        }
    }
}
