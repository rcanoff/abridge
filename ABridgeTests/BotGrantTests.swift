@testable import ABridge
import Foundation
import Testing

@MainActor
struct BotGrantTests {
    @Test(arguments: [ProviderPermissionKind.contacts, .reminders, .calendarsAndEvents, .corelocation])
    func everyToolLosesAccessWithItsOwnMacPermission(kind: ProviderPermissionKind) throws {
        let names = Set(kind.botTools.map(\.id))
        let bot = TestStores.bot(kind, names)
        var grants = OSAccessGrantSnapshot(from: TestStores.appStore())
        grants.contacts = true
        grants.contactsWrite = true
        grants.events = true
        grants.reminders = true
        grants.location = true
        func tools() throws -> Set<String> {
            let access = BotPolicy.access(for: bot, grants: grants, experimental: true, accounts: [])
            return try Set(#require(access).toolNames)
        }
        #expect(try tools() == names)
        switch kind {
        case .contacts:
            grants.contacts = false
            grants.contactsWrite = false
        case .reminders: grants.reminders = false
        case .calendarsAndEvents: grants.events = false
        case .corelocation: grants.location = false
        default: Issue.record("Expected an app with its own macOS authorization")
        }
        #expect(try tools().isEmpty)
    }

    @Test(arguments: [ProviderPermissionKind.mapkit, .vision])
    func localToolsNeedNoUnrelatedOSGrant(kind: ProviderPermissionKind) throws {
        let bot = TestStores.bot(kind, Set(kind.botTools.map(\.id)))
        let access = BotPolicy.access(
            for: bot, grants: OSAccessGrantSnapshot(from: TestStores.appStore()), experimental: false, accounts: []
        )
        let tools = try #require(access?.toolNames)
        if kind == .vision {
            #expect(tools.contains("vision_recognize_documents"))
            #expect(!tools.contains("corelocation_get_current_location"))
        } else {
            #expect(tools.contains("mapkit_search_places"))
            #expect(!tools.contains("vision_recognize_documents"))
        }
    }

    @Test(arguments: ProviderPermissionKind.allCases)
    func presetsExcludeWritesAndNeverImplySendingOrCreationOutsideScope(kind: ProviderPermissionKind) {
        let read = kind.presetTools(readOnly: true, allResources: true, allowSending: true)
        #expect(!read.isEmpty)
        #expect(!read.contains { !$0.isReadOnly })
        let selected = kind.presetTools(readOnly: false, allResources: false, allowSending: false)
        #expect(selected.filter(\.requiresAllResources).isEmpty)
        #expect(!selected.contains { $0.id == "messages_send_message" })
        switch kind {
        case .messages:
            let explicit = kind.presetTools(readOnly: false, allResources: true, allowSending: true)
            #expect(explicit.contains { $0.id == "messages_send_message" })
        case .reminders: #expect(selected.contains { $0.id == "eventkit_reminders_create_reminder" })
        case .calendarsAndEvents: #expect(selected.contains { $0.id == "eventkit_events_create_event" })
        case .vision: #expect(read.contains { $0.id == "vision_detect_face_landmarks" })
        case .mail: #expect(!read.contains { $0.id == "mail_export_messages" })
        default: break
        }
    }

    @Test
    func migrationKeepsExperimentalChoicesDormantUntilExplicitConsentAcrossRestarts() throws {
        let suite = UUID().uuidString
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set(["messages-send", "notes-edit", "contacts-read"], forKey: "savedCapabilityIDs")
        let storage = try MockBearerTokenStore(storedToken: APIKeyFormatting.generateAPIKey())
        var grants = OSAccessGrantSnapshot(from: TestStores.appStore())
        grants.folders = [.messages: .granted, .notes: .granted]
        grants.notesAutomationAllowsWrite = true
        grants.messagesAutomationAllowsWrite = true
        func enabled() throws -> Set<String> {
            let settings = AppSettings(defaults: defaults)
            let store = BotStore(settings: settings, calendars: nil, storage: storage)
            let bot = try #require(store.profiles.first)
            let access = BotPolicy.access(
                for: bot, grants: grants, experimental: settings.experimentalFeaturesEnabled, accounts: []
            )
            return try Set(#require(access).toolNames)
        }
        #expect(try enabled().isEmpty)
        AppSettings(defaults: defaults).experimentalFeaturesEnabled = true
        #expect(try enabled() == ["messages_send_message", "notes_update_note", "notes_move_note"])
        AppSettings(defaults: defaults).experimentalFeaturesEnabled = false
        #expect(try enabled().isEmpty)
    }
}
