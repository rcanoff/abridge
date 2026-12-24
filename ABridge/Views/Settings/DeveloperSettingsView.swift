import SwiftUI

struct DeveloperSettingsView: View {
    @Bindable var settingsStore: SettingsStore

    var body: some View {
        Section {
            Toggle("Use Keychain for agent tokens", isOn: keychainBinding)
                .disabled(settingsStore.serverStore.isStarting)
        } header: {
            Text("Agent Storage")
        } footer: {
            if settingsStore.appSettings.useKeychainForAPIKey {
                Text("Recommended. Agents and their tokens are stored in the macOS Keychain.")
            } else {
                Text(fileStorageDisclaimer)
                    .foregroundStyle(.orange)
            }
            if let error = settingsStore.tokenStorageError {
                Text(error).foregroundStyle(.red)
            }
        }
    }

    private var fileStorageDisclaimer: String {
        "Agents and their tokens are stored in a local file on this Mac. "
            + "This is less secure and intended for development and automation only — not for everyday use."
    }

    private var keychainBinding: Binding<Bool> {
        Binding(
            get: { settingsStore.appSettings.useKeychainForAPIKey },
            set: { newValue in
                Task { await settingsStore.applyKeychainStorageChange(newValue) }
            }
        )
    }
}
