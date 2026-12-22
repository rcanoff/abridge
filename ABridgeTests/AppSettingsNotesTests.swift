@testable import ABridge
import Foundation
import Testing

@Suite("AppSettingsNotes")
struct AppSettingsNotesTests {
    @Test
    @MainActor
    func serverEnabledMCPCapabilityIDsFollowsNotesGate() throws {
        let suiteName = "AppSettingsNotesTests.notesServerGating"
        let defaults = try #require(UserDefaults(suiteName: suiteName))
        defaults.removePersistentDomain(forName: suiteName)

        let appSettings = AppSettings(defaults: defaults)
        appSettings.experimentalFeaturesEnabled = true
        let notesIDs = Set(CapabilityCatalog.notesCapabilities.map(\.id))
        appSettings.saveCapabilityIDs(notesIDs)

        let enabled = appSettings.enabledNotesCapabilityIDs
        #expect(enabled == CapabilityCatalog.notesCapabilities.filter(\.shipped).map(\.capabilityID))

        #expect(notesSent(by: appSettings, folderGranted: false, automationDenied: false).isEmpty)
        #expect(
            notesSent(by: appSettings, folderGranted: true, automationDenied: true)
                == ScriptedAppCapabilityGate.notes.serverCapabilityIDs(
                    enabled: enabled,
                    folderGranted: true,
                    automationDenied: true
                )
        )
        #expect(
            notesSent(by: appSettings, folderGranted: true, automationDenied: false)
                == ScriptedAppCapabilityGate.notes.serverCapabilityIDs(
                    enabled: enabled,
                    folderGranted: true,
                    automationDenied: false
                )
        )
    }

    @MainActor
    private func notesSent(
        by appSettings: AppSettings,
        folderGranted: Bool,
        automationDenied: Bool
    ) -> [String] {
        appSettings.serverEnabledMCPCapabilityIDs(
            remindersAuthorized: false,
            eventsAuthorized: false,
            contactsAuthorized: false,
            locationAuthorized: false,
            notesFolderGranted: folderGranted,
            notesAutomationDenied: automationDenied
        ).filter { $0.hasPrefix("notes.") }
    }
}
