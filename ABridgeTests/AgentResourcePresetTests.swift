@testable import ABridge
import Foundation
import Testing

@MainActor
final class AgentResourcePresetTests {
    private let suite: String
    private let settings: AppSettings
    private let context: BotContext
    private let contacts: MockContactsPermissionService
    private let edit = "contacts_update_contact"

    init() throws {
        let suite = "AgentResourcePreset.\(UUID().uuidString)"
        self.suite = suite
        let defaults = try #require(UserDefaults(suiteName: suite))
        settings = AppSettings(defaults: defaults)
        settings.experimentalFeaturesEnabled = true
        contacts = MockContactsPermissionService()
        contacts.status = .authorized
        context = BotContext(
            settings: TestStores.settingsStore(
                appSettings: settings, serverStore: ServerStore(serverService: MockServerService())
            ),
            app: TestStores.appStore(contactsPermissionService: contacts),
            calendars: CalendarSharingStore(defaults: defaults) { _ in [] }, workspace: BotWorkspace()
        )
    }

    deinit {
        UserDefaults.standard.removePersistentDomain(forName: suite)
    }

    private func bot(_ permissions: [String: BotGrant] = [:]) -> BotProfile {
        BotProfile(name: "Work", client: "Custom", token: "test", permissions: permissions)
    }

    private func full(_ kind: ProviderPermissionKind) -> BotGrant {
        BotGrant(enabled: true, tools: Set(kind.botTools.map(\.id)))
    }

    @Test(arguments: [ProviderPermissionKind.contacts, .messages, .notes])
    func presetNeverConfiguresAnApp(kind: ProviderPermissionKind) throws {
        let firstRead = kind.botTools.first(where: \.isReadOnly)
        let read = try #require(firstRead).id
        let draft = [kind.rawValue: full(kind)]
        #expect(context.applyingPreset(draft, to: bot()).permissions.isEmpty)
        for prior in [BotGrant(), BotGrant(tools: [read], resources: []), BotGrant(resources: [])] {
            let before = bot([kind.rawValue: prior])
            #expect(context.applyingPreset(draft, to: before) == before)
        }
    }

    @Test(arguments: [true, false])
    func presetKeepsExactSelectionAndAsk(enabled: Bool) throws {
        let prior = BotGrant(enabled: enabled, tools: [edit], resources: ["a", "stale"], askTools: [edit])
        let updated = context.applyingPreset(["contacts": full(.contacts)], to: bot(["contacts": prior]))
        let grant = try #require(updated.permissions["contacts"])
        #expect(grant.enabled)
        #expect(grant.resources == ["a", "stale"])
        #expect(grant.askTools == [edit])
        #expect(grant.tools == Set(ProviderPermissionKind.contacts.botTools
                .filter { !$0.requiresAllResources }.map(\.id)))
    }

    @Test
    func presetKeepsExplicitAll() {
        let prior = BotGrant(enabled: true, tools: [edit], askTools: [edit])
        var expected = full(.contacts)
        expected.askTools = [edit]
        var draft = full(.contacts)
        draft.resources = ["other"]
        #expect(context.applyingPreset(["contacts": draft], to: bot(["contacts": prior]))
            .permissions == ["contacts": expected])
    }

    @Test
    func uncheckedAppsClearOnlyWhenEnabled() {
        let paused = BotGrant(tools: [edit], resources: ["a"], askTools: [edit])
        let active = BotGrant(enabled: true, tools: ["notes_get_note"], resources: ["b"])
        let before = bot(["contacts": paused, "notes": active])
        #expect(context.applyingPreset([:], to: before).permissions == ["contacts": paused])
    }

    @Test
    func presetTreatsAnEmptyEnabledGrantAsOff() {
        let empty = BotGrant(enabled: true, resources: ["a"])
        let active = BotGrant(enabled: true, tools: ["notes_get_note"], resources: ["b"])
        let before = bot(["contacts": empty, "notes": active])
        #expect(BotPreset.preselected(for: before, context: context) == [.notes])
        #expect(context.applyingPreset([:], to: before).permissions == ["contacts": empty])
    }

    @Test
    func hiddenAppsAreUntouched() {
        settings.experimentalFeaturesEnabled = false
        let before = bot(["messages": BotGrant(enabled: true, tools: ["messages_list_chats"], resources: ["a"])])
        #expect(context.applyingPreset(["messages": full(.messages)], to: before) == before)
    }

    @Test
    func duplicateKeepsSelectionThroughAPreset() throws {
        let paused = BotGrant(tools: [edit], resources: ["a"], askTools: [edit])
        let copy = try BotStore.newProfile(name: "Copy", client: "custom", copying: bot(["contacts": paused]))
        #expect(context.applyingPreset([:], to: copy).permissions == ["contacts": paused])
    }

    @Test(arguments: [
        nil,
        BotGrant(tools: ["contacts_get_contact"], resources: []),
        BotGrant(enabled: true, tools: ["contacts_get_contact"], resources: []),
        BotGrant(enabled: true),
    ])
    func quickToggleOpensTheEditorWithoutASelection(prior: BotGrant?) {
        let agent = bot(prior.map { ["contacts": $0] } ?? [:])
        #expect(!context.isEnabled(.contacts, for: agent))
        context.toggle(.contacts, for: agent)
        guard case .editor(.contacts) = context.workspace.dialog else {
            Issue.record("Expected the Contacts editor.")
            return
        }
    }

    @Test(arguments: [nil, Set(["a"])])
    func configuredGrantCountsAsEnabled(resources: Set<String>?) {
        var grant = BotGrant(enabled: true, tools: [edit], resources: resources)
        #expect(context.isEnabled(.contacts, for: bot(["contacts": grant])))
        grant.enabled = false
        #expect(!context.isEnabled(.contacts, for: bot(["contacts": grant])))
    }

    @Test
    func exploringScopesKeepsToolsAndAsk() {
        let create = "contacts_create_contact"
        let prior = BotGrant(enabled: true, tools: [edit, create], askTools: [edit, create])
        var draft = BotToolDraft(kind: .contacts, prior: prior)

        draft.sharing = .selected
        #expect(draft.tools == [edit])
        #expect(draft.grant(resources: ["a"])
            == BotGrant(enabled: true, tools: [edit], resources: ["a"], askTools: [edit]))
        draft.tools.insert("contacts_get_contact")
        draft.sharing = .noAccess
        #expect(draft.turnsOff(enabled: true))
        draft.sharing = .all
        #expect(draft.grant(resources: nil) == BotGrant(
            enabled: true, tools: [edit, create, "contacts_get_contact"], askTools: [edit, create]
        ))
    }

    @Test
    func narrowingAwayTheLastToolIsNotTurningOff() {
        let prior = BotGrant(enabled: true, tools: ["notes_delete_note"], askTools: ["notes_delete_note"])
        var draft = BotToolDraft(kind: .notes, prior: prior)
        draft.sharing = .selected
        #expect(draft.tools.isEmpty)
        #expect(!draft.turnsOff(enabled: true))
        draft.clear()
        #expect(draft.turnsOff(enabled: true))
        draft.sharing = .all
        #expect(draft.tools.isEmpty)
    }

    @Test
    func uncheckingTheLastToolIsNotTurningOff() {
        let list = "contacts_list_contacts"
        var draft = BotToolDraft(kind: .contacts, prior: BotGrant(enabled: true, tools: [list], resources: ["a"]))
        draft.tools.remove(list)
        #expect(draft.tools.isEmpty)
        #expect(!draft.turnsOff(enabled: true))
        draft.clear()
        #expect(draft.turnsOff(enabled: true))
        draft.tools.insert(list)
        draft.tools.remove(list)
        #expect(!draft.turnsOff(enabled: true))

        var places = BotToolDraft(kind: .mapkit, prior: BotGrant(enabled: true, tools: ["mapkit_get_place"]))
        places.tools.removeAll()
        #expect(places.turnsOff(enabled: true))
    }

    @Test
    func readOnlyShortcutRemovesHiddenWriteTools() {
        let create = "contacts_create_contact"
        let groups = "contacts_list_groups"
        var draft = BotToolDraft(kind: .contacts, prior: BotGrant(enabled: true, tools: [edit, create, groups]))
        draft.sharing = .selected
        draft.select(readOnly: true)
        draft.sharing = .all
        #expect(draft.tools == [
            "contacts_list_contacts", "contacts_search_contacts", "contacts_get_contact", groups,
        ])
    }

    @Test
    func savingAPausedGrantSaysItEnablesTheApp() {
        func action(_ prior: BotGrant, edit change: (inout BotToolDraft) -> Void = { _ in }) -> String {
            var draft = BotToolDraft(kind: .contacts, prior: prior)
            change(&draft)
            return draft.action(prior: prior, enabled: context.isEnabled(.contacts, for: bot(["contacts": prior])))
        }
        let paused = BotGrant(tools: [edit], resources: ["a"])
        let active = BotGrant(enabled: true, tools: [edit], resources: ["a"])
        #expect(action(paused) == "Save and enable")
        #expect(action(paused) { $0.sharing = .noAccess } == "Save")
        #expect(action(active) == "Save")
        #expect(action(active) { $0.sharing = .noAccess } == "Turn off")
        #expect(action(BotGrant()) == "Save")
    }

    @Test
    func calendarNarrowingStillDropsAllOnlyTools() {
        let create = "eventkit_calendars_create_calendar"
        let list = "eventkit_events_list_events"
        var draft = BotToolDraft(kind: .calendarsAndEvents, prior: BotGrant(enabled: true, tools: [create, list]))
        draft.sharing = .selected
        draft.sharing = .all
        #expect(draft.tools == [list])
    }

    @Test(arguments: [
        (ContactsPermissionStatus.limited, "1 tool available · 2 contacts · Needs Contacts"),
        (.denied, "No tools available · 2 contacts · Needs Contacts"),
    ])
    func blockedContactsSummaryCountsUsableTools(status: ContactsPermissionStatus, summary: String) throws {
        contacts.status = status
        context.app.refreshContactsStatus()
        let grant = BotGrant(enabled: true, tools: [edit, "contacts_get_contact"], resources: ["a", "b"])
        let hint = try #require(BotAccessHint.text(for: .contacts, grant: grant, context: context))
        let usable = BotPermissions.usableTools(for: bot(["contacts": grant]), context: context)
        #expect(BotPermissions.blockedSummary(for: .contacts, grant: grant, hint: hint, usable: usable) == summary)
    }
}
