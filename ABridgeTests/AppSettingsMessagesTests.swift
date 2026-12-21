@testable import ABridge
import Foundation
import Testing

@Suite("AppSettingsMessages")
struct AppSettingsMessagesTests {
    @Test
    @MainActor
    func serverEnabledMCPCapabilityIDsFollowsMessagesGate() throws {
        let appSettings = try isolatedSettings("AppSettingsMessagesTests.messagesServerGating")
        appSettings.experimentalFeaturesEnabled = true
        appSettings.saveCapabilityIDs(Set(CapabilityCatalog.messagesCapabilities.map(\.id)))

        let enabled = appSettings.enabledMessagesCapabilityIDs
        #expect(enabled == CapabilityCatalog.messagesCapabilities.filter(\.shipped).map(\.capabilityID))
        #expect(Set(enabled) == ["messages.read", "messages.search", "messages.send"])

        #expect(messagesSent(by: appSettings, fullDiskAccessGranted: false, automationDenied: false).isEmpty)
        #expect(messagesSent(by: appSettings, fullDiskAccessGranted: false, automationDenied: true).isEmpty)
        #expect(
            Set(messagesSent(by: appSettings, fullDiskAccessGranted: true, automationDenied: true))
                == ["messages.read", "messages.search"]
        )
        #expect(
            messagesSent(by: appSettings, fullDiskAccessGranted: true, automationDenied: false)
                == ScriptedAppCapabilityGate.messages.serverCapabilityIDs(
                    enabled: enabled,
                    fullDiskAccessGranted: true,
                    automationDenied: false
                )
        )
    }

    @Test
    @MainActor
    func notesAndMessagesAutomationGateEachAppSeparately() throws {
        let appSettings = try isolatedSettings("AppSettingsMessagesTests.separateAutomation")
        appSettings.experimentalFeaturesEnabled = true
        appSettings.saveCapabilityIDs(
            Set((CapabilityCatalog.notesCapabilities + CapabilityCatalog.messagesCapabilities).map(\.id))
        )

        let sent = Set(
            appSettings.serverEnabledMCPCapabilityIDs(
                remindersAuthorized: false,
                eventsAuthorized: false,
                contactsAuthorized: false,
                locationAuthorized: false,
                fullDiskAccessGranted: true,
                notesAutomationDenied: true,
                messagesAutomationDenied: false
            )
        )

        #expect(sent.contains("messages.send"))
        #expect(sent.isDisjoint(with: ScriptedAppCapabilityGate.notes.writeCapabilityIDs))
        #expect(sent.isSuperset(of: ScriptedAppCapabilityGate.notes.readCapabilityIDs))
    }

    @MainActor
    private func isolatedSettings(_ suiteName: String) throws -> AppSettings {
        let defaults = try #require(UserDefaults(suiteName: suiteName))
        defaults.removePersistentDomain(forName: suiteName)
        return AppSettings(defaults: defaults)
    }

    @MainActor
    private func messagesSent(
        by appSettings: AppSettings,
        fullDiskAccessGranted: Bool,
        automationDenied: Bool
    ) -> [String] {
        appSettings.serverEnabledMCPCapabilityIDs(
            remindersAuthorized: false,
            eventsAuthorized: false,
            contactsAuthorized: false,
            locationAuthorized: false,
            fullDiskAccessGranted: fullDiskAccessGranted,
            messagesAutomationDenied: automationDenied
        ).filter { $0.hasPrefix("messages.") }
    }
}
