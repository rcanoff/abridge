import SwiftUI

struct GeneralSettingsView: View {
    let settingsStore: SettingsStore
    let presentationStore: AppPresentationStore
    let updater: SparkleUpdaterService

    var body: some View {
        SettingsForm {
            Section {
                Toggle("Launch at login", isOn: Binding(
                    get: { settingsStore.appSettings.launchAtLogin },
                    set: { enabled in Task { await settingsStore.applyLaunchAtLoginChange(enabled) } }
                ))
                LabeledContent("Show ABridge in") {
                    Picker("Show ABridge in", selection: Binding(
                        get: { presentationStore.appSettings.appIconMode },
                        set: { presentationStore.setAppIconMode($0) }
                    )) {
                        ForEach(AppIconMode.allCases) { mode in Text(mode.title).tag(mode) }
                    }
                    .labelsHidden()
                    .fixedSize()
                }
            } header: {
                Text("Startup")
            } footer: {
                if presentationStore.appSettings.appIconMode == .hidden {
                    Text("ABridge keeps running. Open it again from Finder or Spotlight to show Settings.")
                } else {
                    Text("The server starts when ABridge launches if you left it enabled.")
                }
                if let error = settingsStore.launchAtLoginError {
                    Text(error).foregroundStyle(.red).textSelection(.enabled)
                }
            }
            Section("Updates") {
                Toggle("Check for updates automatically", isOn: Binding(
                    get: { updater.automaticChecks },
                    set: { updater.setAutomaticChecks($0) }
                ))
                LabeledContent("ABridge \(version)") {
                    Button(updater.updateTitle) { updater.checkForUpdates() }
                        .disabled(!updater.canCheckForUpdates)
                }
            }
            DeveloperSettingsView(settingsStore: settingsStore)
            Section("About") {
                HStack {
                    BridgeLogo(size: 42)
                    Text("ABridge").font(.headline)
                    Spacer()
                    Button("About ABridge") { NSApp.orderFrontStandardAboutPanel(nil) }
                }
            }
        }
    }

    private var version: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""
    }
}
