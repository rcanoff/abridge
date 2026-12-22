@testable import ABridge
import Foundation
import Testing

@MainActor
struct BotPolicyTests {
    private var grants = OSAccessGrantSnapshot(from: TestStores.appStore(
        permissionService: MockRemindersPermissionService(),
        eventsPermissionService: MockEventsPermissionService(),
        contactsPermissionService: MockContactsPermissionService(),
        locationPermissionService: MockLocationPermissionService()
    ))
    private var bot = BotProfile(name: "Assistant", client: "custom", token: "test-token")

    private func access(experimental: Bool = false, accounts: [MailAccount] = []) throws -> BotAccess {
        try #require(BotPolicy.access(for: bot, grants: grants, experimental: experimental, accounts: accounts))
    }

    @Test
    func catalogCoversShippedToolsWithoutGrantingDiagnosticsOrUnshippedInvitations() {
        let tools = ProviderPermissionKind.botOrder.flatMap(\.botTools)
        let names = Set(tools.map(\.id))
        let shipped = Set(listSettingsCapabilities().filter(\.shipped).map(\.capabilityId))
        #expect(names == Set(listBotTools().filter { shipped.contains($0.capabilityId) }.map(\.name)))
        #expect(names.count == tools.count)
        #expect(Set(tools.map(\.capabilityID)) == shipped)
        #expect(names.isDisjoint(with: [
            "diagnostics_get_usage_log", "abridge_get_skill_guide", "abridge_search_items",
            "eventkit_events_accept_invitation", "eventkit_events_decline_invitation",
            "eventkit_events_tentative_invitation",
        ]))
        let reads = Set(tools.filter(\.isReadOnly).map(\.id))
        #expect(reads.isSuperset(of: ["contacts_list_containers", "mail_get_message", "vision_detect_face_landmarks"]))
        #expect(reads.isDisjoint(with: ["mail_export_messages", "messages_send_message", "mapkit_open_navigation"]))
    }

    @Test
    mutating func activeTokenWithNoToolsCannotInheritOtherGrants() throws {
        grants.contacts = true
        #expect(try access().toolNames.isEmpty)
        bot.permissions["contacts"] = BotGrant(tools: ["contacts_get_contact"])
        bot.permissions["mapkit"] = BotGrant(enabled: true, tools: [
            "contacts_get_contact", "diagnostics_get_usage_log", "abridge_search_items", "unknown",
        ])
        #expect(try access().toolNames.isEmpty)
        bot.permissions["contacts"]?.enabled = true
        #expect(try access().toolNames == ["contacts_get_contact"])
        bot.token = nil
        #expect(BotPolicy.access(for: bot, grants: grants, experimental: true, accounts: []) == nil)
    }

    @Test
    mutating func limitedContactsAuthorizationNeverAdvertisesWriteTools() throws {
        let service = MockContactsPermissionService()
        service.status = .limited
        let app = TestStores.appStore(contactsPermissionService: service)
        app.refreshStatus()
        grants = OSAccessGrantSnapshot(from: app)
        bot.permissions["contacts"] = BotGrant(
            enabled: true,
            tools: ["contacts_get_contact", "contacts_create_contact"]
        )
        #expect(try access().toolNames == ["contacts_get_contact"])
        service.status = .authorized
        app.refreshStatus()
        grants = OSAccessGrantSnapshot(from: app)
        #expect(try access().toolNames == ["contacts_get_contact", "contacts_create_contact"])
    }

    @Test
    mutating func exactToolsStaySeparateEvenWhenTheirCapabilitiesOverlap() throws {
        grants.reminders = true
        bot.permissions["reminders"] = BotGrant(enabled: true, tools: ["eventkit_reminders_create_reminder"])
        let first = try access()
        bot.permissions["reminders"] = BotGrant(enabled: true, tools: [
            "eventkit_reminders_create_list", "eventkit_reminders_set_reminder_alarms",
            "eventkit_reminders_set_reminder_recurrence",
        ])
        let second = try access()
        #expect(first.toolNames == ["eventkit_reminders_create_reminder"])
        #expect(second.toolNames.contains("eventkit_reminders_create_reminder") == false)
        #expect(BotPolicy.capabilities(for: [first]) == ["eventkit.reminders.create"])
        #expect(BotPolicy.capabilities(for: [second, first]) == [
            "eventkit.reminders.create", "eventkit.reminders.alarms", "eventkit.reminders.recurrence",
        ])
    }

    @Test
    mutating func scopedEventKitNeverCreatesContainersOrTreatsEmptyAsAll() throws {
        bot.permissions["reminders"] = BotGrant(
            enabled: true, tools: ["eventkit_reminders_create_list", "eventkit_reminders_create_reminder"],
            resources: ["work", "home"]
        )
        bot.permissions["calendarsAndEvents"] = BotGrant(
            enabled: true, tools: ["eventkit_calendars_create_calendar", "eventkit_events_get_event"],
            resources: ["personal"]
        )
        #expect(try access().toolNames.isEmpty)
        grants.reminders = true
        grants.events = true
        let scoped = try access()
        #expect(scoped.reminderListIds == ["home", "work"])
        #expect(scoped.calendarIds == ["personal"])
        #expect(Set(scoped.toolNames) == ["eventkit_reminders_create_reminder", "eventkit_events_get_event"])
        bot.permissions["reminders"]?.resources = []
        bot.permissions["calendarsAndEvents"]?.resources = nil
        let changed = try access()
        #expect(changed.reminderListIds == [])
        #expect(changed.calendarIds == nil)
        #expect(Set(changed.toolNames) == ["eventkit_calendars_create_calendar", "eventkit_events_get_event"])
    }

    @Test
    mutating func experimentalAppsRequireConsentAndIndependentAutomationGrants() throws {
        bot.permissions["messages"] = BotGrant(enabled: true, tools: ["messages_list_chats", "messages_send_message"])
        bot.permissions["notes"] = BotGrant(enabled: true, tools: ["notes_search_notes", "notes_move_note"])
        grants.messagesAutomationAllowsWrite = true
        #expect(try access(experimental: true).toolNames.isEmpty)
        grants.folders[.messages] = .granted
        #expect(try Set(access(experimental: true).toolNames) == ["messages_list_chats", "messages_send_message"])
        grants.folders[.notes] = .granted
        #expect(try access().toolNames.isEmpty)
        #expect(try Set(access(experimental: true).toolNames) == [
            "messages_list_chats", "messages_send_message", "notes_search_notes",
        ])
        grants.messagesAutomationAllowsWrite = false
        grants.notesAutomationAllowsWrite = true
        #expect(try Set(access(experimental: true).toolNames) == [
            "messages_list_chats", "notes_search_notes", "notes_move_note",
        ])
    }

    @Test
    mutating func attachmentsRequireBothFoldersButTextDoesNot() throws {
        bot.permissions["messages"] = BotGrant(enabled: true, tools: [
            "messages_list_chats", "messages_get_attachment", "messages_send_message",
        ])
        grants.folders[.attachments] = .granted
        #expect(try access(experimental: true).toolNames.isEmpty)
        grants.folders[.messages] = .granted
        #expect(try Set(access(experimental: true).toolNames) == ["messages_list_chats", "messages_get_attachment"])
        grants.folders[.attachments] = .notGranted
        grants.messagesAutomationAllowsWrite = true
        #expect(try Set(access(experimental: true).toolNames) == ["messages_list_chats", "messages_send_message"])
    }

    @Test
    mutating func mailToolsStayOnTheirOwnUsableAccountRegardlessOfLegacySwitches() throws {
        var writer = MailTestSupport.account()
        let sender = MailTestSupport.account(identifier: "sender01", address: "other@example.com")
        bot.permissions["mail"] = .mail([
            writer.id: ["mail_get_message", "mail_create_draft", "mail_delete_messages"],
            sender.id: ["mail_send_draft", "mail_get_message"],
            "missing1": ["mail_search_messages"],
            "ignored1": [],
        ])
        let grant = bot.grant(for: .mail)
        #expect(grant.resources == [writer.id, sender.id, "missing1"])
        #expect(grant.tools == [
            "mail_get_message", "mail_create_draft", "mail_delete_messages", "mail_send_draft", "mail_search_messages",
        ])
        let scoped = try access(accounts: [writer, sender])
        #expect(scoped.mailAccountTools == [
            writer.id: ["mail_get_message", "mail_create_draft", "mail_delete_messages"],
            sender.id: ["mail_get_message", "mail_send_draft"],
        ])
        #expect(scoped.toolNames == [
            "mail_get_message", "mail_create_draft", "mail_send_draft", "mail_delete_messages",
        ])
        writer.requiresVerification = true
        let remaining = try access(accounts: [writer, sender])
        #expect(remaining.mailAccountTools == [sender.id: ["mail_get_message", "mail_send_draft"]])
        #expect(remaining.toolNames == ["mail_get_message", "mail_send_draft"])
        #expect(try access(accounts: [sender, sender]).toolNames.isEmpty)
        bot.permissions["mail"]?.enabled = false
        #expect(try access(accounts: [sender]).mailAccountTools.isEmpty)
    }

    @Test
    mutating func flatEmptyOrUnrecognizedMailSelectionsNeverGrantAccess() throws {
        let account = MailTestSupport.account()
        #expect(BotGrant.mail([account.id: []]).enabled == false)
        for grant in [
            BotGrant(enabled: true, tools: ["mail_get_message"]),
            BotGrant(enabled: true, tools: ["mail_get_message"], resources: [account.id]),
            .mail([account.id: ["unknown", "contacts_get_contact"]]),
            .mail(["missing1": ["mail_send_message"]]),
        ] {
            bot.permissions["mail"] = grant
            let result = try access(accounts: [account])
            #expect(result.mailAccountTools.isEmpty)
            #expect(result.toolNames.isEmpty)
        }
    }

    @Test
    func migrationPreservesPausedAndHiddenChoicesAndNeverExpandsScopes() throws {
        let suite = "BotPolicyTests.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set(["create", "messages-search", "events-invitations", "mail-read"], forKey: "savedCapabilityIDs")
        let settings = AppSettings(defaults: defaults)
        settings.pausedCapabilityIDs = ["calendarsAndEvents": ["events-read", "contacts-delete"], "notes": []]
        settings.mailAccounts = [MailTestSupport.account()]
        let calendars = CalendarSharingStore(defaults: defaults) { _ in [] }
        calendars.setSharedIdentifiers(["list"], for: .reminderLists)
        calendars.setSharedIdentifiers([], for: .eventCalendars)
        let migrated = BotPolicy.migratedGrants(settings: settings, calendars: calendars)
        #expect(migrated["reminders"] == BotGrant(
            enabled: true, tools: ["eventkit_reminders_create_reminder"], resources: ["list"]
        ))
        #expect(migrated["calendarsAndEvents"] == BotGrant(
            tools: ["eventkit_events_list_events", "eventkit_events_get_event"], resources: []
        ))
        #expect(migrated["messages"] == BotGrant(enabled: true, tools: ["messages_search_messages"]))
        #expect(migrated["notes"] == BotGrant())
        #expect(migrated["contacts"] == nil)
        #expect(migrated["mail"]?.resources == ["jpark001"])
    }

    @Test
    func resourcesUseStableIdentifiersNotTitlesOrLegacySharingFilters() throws {
        let suite = "BotPolicyTests.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let store = MockEventKitStore()
        let calendars = CalendarSharingStore(defaults: defaults) { kind in
            switch kind {
            case .reminderLists: [store.makeTestCalendar(calendarIdentifier: "list", title: "Home")]
            case .eventCalendars: [store.makeTestEventCalendar(calendarIdentifier: "calendar", title: "Home")]
            }
        }
        calendars.setSharedIdentifiers([], for: .reminderLists)
        #expect(BotPolicy.resources(for: .reminders, calendars: calendars, accounts: []) == [
            BotResource(id: "list", title: "Home"),
        ])
        #expect(BotPolicy.resources(for: .calendarsAndEvents, calendars: calendars, accounts: []) == [
            BotResource(id: "calendar", title: "Home"),
        ])
        let account = MailTestSupport.account()
        #expect(BotPolicy.resources(for: .mail, calendars: calendars, accounts: [account]) == [
            BotResource(id: account.id, title: account.displayName),
        ])
    }

    @Test
    mutating func mapSearchIsIndependentOfLocationAndCannotIgnoreUnsupportedRestrictions() throws {
        bot.permissions["mapkit"] = BotGrant(enabled: true, tools: ["mapkit_search_places"])
        bot.permissions["corelocation"] = BotGrant(enabled: true, tools: ["corelocation_get_current_location"])
        #expect(try access().toolNames == ["mapkit_search_places"])
        grants.location = true
        bot.permissions["mapkit"]?.resources = ["unsupported"]
        #expect(try access().toolNames == ["corelocation_get_current_location"])
    }

    @Test
    func missingLegacyScopeStoreCannotBecomeUnrestrictedAccess() throws {
        let suite = "BotPolicyTests.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set(["read", "events-read"], forKey: "savedCapabilityIDs")
        let migrated = BotPolicy.migratedGrants(settings: AppSettings(defaults: defaults), calendars: nil)
        #expect(migrated["reminders"]?.resources == [])
        #expect(migrated["calendarsAndEvents"]?.resources == [])
    }
}
