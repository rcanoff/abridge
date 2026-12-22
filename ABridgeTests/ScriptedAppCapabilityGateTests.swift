@testable import ABridge
import Foundation
import Testing

@Suite("ScriptedAppCapabilityGate")
struct ScriptedAppCapabilityGateTests {
    private let notesEnabled = [
        "notes.read",
        "notes.search",
        "notes.create",
        "notes.edit",
        "notes.delete",
    ]

    private let messagesEnabled = [
        "messages.read",
        "messages.search",
        "messages.send",
    ]

    @Test
    func sendsNothingWithoutFolderAccess() {
        let apps: [(gate: ScriptedAppCapabilityGate, enabled: [String])] = [
            (.notes, notesEnabled),
            (.messages, messagesEnabled),
        ]
        for (gate, enabled) in apps {
            #expect(
                gate.serverCapabilityIDs(
                    enabled: enabled,
                    folderGranted: false,
                    automationDenied: false
                ).isEmpty
            )
            #expect(
                gate.serverCapabilityIDs(
                    enabled: enabled,
                    folderGranted: false,
                    automationDenied: true
                ).isEmpty
            )
        }
    }

    @Test
    func sendsReadsAndWritesWhenFolderAccessIsGrantedAndAutomationIsNotDenied() {
        #expect(
            ScriptedAppCapabilityGate.notes.serverCapabilityIDs(
                enabled: notesEnabled,
                folderGranted: true,
                automationDenied: false
            ) == notesEnabled
        )
        #expect(
            ScriptedAppCapabilityGate.messages.serverCapabilityIDs(
                enabled: messagesEnabled,
                folderGranted: true,
                automationDenied: false
            ) == messagesEnabled
        )
    }

    @Test
    func sendsOnlyReadsWhenAutomationIsDenied() {
        #expect(
            ScriptedAppCapabilityGate.notes.serverCapabilityIDs(
                enabled: notesEnabled,
                folderGranted: true,
                automationDenied: true
            ) == ["notes.read", "notes.search"]
        )
        #expect(
            ScriptedAppCapabilityGate.messages.serverCapabilityIDs(
                enabled: messagesEnabled,
                folderGranted: true,
                automationDenied: true
            ) == ["messages.read", "messages.search"]
        )
    }

    @Test
    func preservesEnabledOrderAndDropsOtherAppsIDs() {
        let mixed = ["notes.delete", "messages.send", "notes.read", "messages.read", "other.capability"]
        #expect(
            ScriptedAppCapabilityGate.notes.serverCapabilityIDs(
                enabled: mixed,
                folderGranted: true,
                automationDenied: false
            ) == ["notes.delete", "notes.read"]
        )
        #expect(
            ScriptedAppCapabilityGate.messages.serverCapabilityIDs(
                enabled: mixed,
                folderGranted: true,
                automationDenied: false
            ) == ["messages.send", "messages.read"]
        )
    }

    @Test
    func onlySendIsAMessagesWrite() {
        let gate = ScriptedAppCapabilityGate.messages
        #expect(gate.isWrite("messages.send"))
        #expect(!gate.isWrite("messages.read"))
        #expect(!gate.isWrite("messages.search"))
        #expect(!gate.isWrite("notes.create"))
    }

    @Test
    func checkedAccessBlocksWritesOnlyAfterFolderAccessWhenAutomationIsDenied() {
        for gate in [ScriptedAppCapabilityGate.notes, .messages] {
            let reads = gate.readCapabilityIDs.sorted()
            let writes = gate.writeCapabilityIDs.sorted()
            #expect(
                gate.access(
                    for: reads + writes,
                    folderGranted: false,
                    automationDenied: true
                ) == ScriptedAppCapabilityAccess(sendsAll: false, blocksWrites: false)
            )
            #expect(
                gate.access(
                    for: reads,
                    folderGranted: true,
                    automationDenied: true
                ) == ScriptedAppCapabilityAccess(sendsAll: true, blocksWrites: false)
            )
            #expect(
                gate.access(
                    for: writes,
                    folderGranted: true,
                    automationDenied: true
                ) == ScriptedAppCapabilityAccess(sendsAll: false, blocksWrites: true)
            )
            #expect(
                gate.access(
                    for: writes,
                    folderGranted: true,
                    automationDenied: false
                ) == ScriptedAppCapabilityAccess(sendsAll: true, blocksWrites: false)
            )
        }
    }

    @Test
    func reconciliationReappliesOnFolderAccessChangeAndOnAutomationChangeForWrites() {
        let allowed = ScriptedAppAccessGrant(folderGranted: true, automationAllowsWrite: true)
        let automationDenied = ScriptedAppAccessGrant(folderGranted: true, automationAllowsWrite: false)
        let folderLost = ScriptedAppAccessGrant(folderGranted: false, automationAllowsWrite: true)

        #expect(ScriptedAppAccessGrantReconciliation.shouldReapply(
            previous: allowed, current: folderLost, requiresAccess: true, requiresWriteAccess: false
        ))
        #expect(!ScriptedAppAccessGrantReconciliation.shouldReapply(
            previous: allowed, current: folderLost, requiresAccess: false, requiresWriteAccess: false
        ))
        #expect(ScriptedAppAccessGrantReconciliation.shouldReapply(
            previous: allowed, current: automationDenied, requiresAccess: true, requiresWriteAccess: true
        ))
        #expect(!ScriptedAppAccessGrantReconciliation.shouldReapply(
            previous: allowed, current: automationDenied, requiresAccess: true, requiresWriteAccess: false
        ))
    }

    @Test
    @MainActor
    func losingAutomationAndFolderAccessRemovesNotesCapabilitiesFromServer() async throws {
        try await assertLosingGrantsRemovesCapabilities(app: .notes, priorAutomation: .granted, label: "granted")
        try await assertLosingGrantsRemovesCapabilities(
            app: .notes,
            priorAutomation: .notDetermined,
            label: "notDetermined"
        )
    }

    @Test
    @MainActor
    func losingAutomationAndFolderAccessRemovesMessagesCapabilitiesFromServer() async throws {
        try await assertLosingGrantsRemovesCapabilities(app: .messages, priorAutomation: .granted, label: "granted")
        try await assertLosingGrantsRemovesCapabilities(
            app: .messages,
            priorAutomation: .notDetermined,
            label: "notDetermined"
        )
    }

    @Test
    @MainActor
    func messagesAutomationDenialLeavesNotesWritesOnServer() async throws {
        let harness = try makeGrantLossHarness(app: .messages, label: "isolation", alsoEnableNotes: true)
        harness.messages.status = .denied
        await harness.settingsStore.refreshBotAccess()
        let sent = try #require(await harness.mock.lastEnabledCapabilities)

        #expect(Set(sent).isSuperset(of: ScriptedAppCapabilityGate.notes.writeCapabilityIDs))
        #expect(Set(sent).isDisjoint(with: ScriptedAppCapabilityGate.messages.writeCapabilityIDs))
        #expect(Set(sent).isSuperset(of: ScriptedAppCapabilityGate.messages.readCapabilityIDs))
    }

    @Test
    @MainActor
    func losingOneFolderPausesOnlyItsToolsOnTheRunningServer() async throws {
        let harness = try makeGrantLossHarness(app: .messages, label: "folders", alsoEnableNotes: true)
        let settings = harness.settingsStore
        await settings.refreshBotAccess()
        harness.disk.statuses[.messages] = .notGranted
        await settings.refreshBotAccess()
        let notesOnly = await harness.mock.activeBots.flatMap(\.toolNames)
        #expect(notesOnly.contains("notes_list_notes"))
        #expect(notesOnly.contains { $0.hasPrefix("messages_") } == false)
        harness.disk.statuses = [.messages: .granted]
        await settings.refreshBotAccess()
        let messagesOnly = await harness.mock.activeBots.flatMap(\.toolNames)
        #expect(messagesOnly.contains("messages_list_chats"))
        #expect(messagesOnly.contains("messages_get_attachment") == false)
        #expect(messagesOnly.contains { $0.hasPrefix("notes_") } == false)
    }

    @Test
    @MainActor
    func forgettingAttachmentsKeepsTextOnlySendsOnTheRunningServer() async throws {
        let harness = try makeGrantLossHarness(app: .messages, label: "textOnly")
        let settings = harness.settingsStore
        var bot = try #require(settings.bots.profiles.first)
        bot.permissions["messages"] = BotGrant(enabled: true, tools: ["messages_send_message"])
        try await settings.saveBots([bot])
        let initial = try #require(await harness.mock.activeBots.first)
        #expect(initial.canSendMessageFiles)

        harness.disk.forget(.attachments)
        await settings.refreshBotAccess()
        let restricted = try #require(await harness.mock.activeBots.first)
        #expect(restricted.toolNames == ["messages_send_message"])
        #expect(restricted.canSendMessageFiles == false)
    }

    @Test
    @MainActor
    func approvalAppliesTheLatestSelectionInsteadOfRestoringPausedTools() async throws {
        let harness = try makeGrantLossHarness(app: .messages, label: "pausedDuringApproval")
        harness.messages.status = .notDetermined
        await harness.settingsStore.refreshBotAccess()
        #expect(try await capabilityIDs(of: .messages, sentBy: harness.mock) == ["messages.read", "messages.search"])
        var bot = try #require(harness.settingsStore.bots.profiles.first)
        bot.permissions["messages"]?.enabled = false
        bot.permissions["vision"] = BotGrant(enabled: true, tools: ["vision_detect_barcodes"])
        try await harness.settingsStore.saveBots([bot])
        _ = try await harness.messages.requestAccess()
        await harness.settingsStore.refreshBotAccess()
        let sent = try #require(await harness.mock.lastEnabledCapabilities)
        #expect(Set(sent) == ["vision.barcodes"])
    }

    @Test
    @MainActor
    func revokingExperimentalAccessDropsBothAppsDespiteMacGrantsAndKeepsOtherTools() async throws {
        let harness = try makeGrantLossHarness(app: .messages, label: "experimental", alsoEnableNotes: true)
        let settings = harness.settingsStore
        var bot = try #require(settings.bots.profiles.first)
        bot.permissions["vision"] = BotGrant(enabled: true, tools: ["vision_detect_barcodes"])
        try await settings.saveBots([bot])
        #expect(try await capabilityIDs(of: .messages, sentBy: harness.mock).contains("messages.send"))
        #expect(try await capabilityIDs(of: .notes, sentBy: harness.mock).contains("notes.read"))
        settings.appSettings.experimentalFeaturesEnabled = false
        await settings.refreshBotAccess()
        let sent = try #require(await harness.mock.lastEnabledCapabilities)
        #expect(Set(sent) == ["vision.barcodes"])
        #expect(await harness.mock.activeBots.flatMap(\.toolNames) == ["vision_detect_barcodes"])
        settings.appSettings.experimentalFeaturesEnabled = true
        await settings.refreshBotAccess()
        #expect(try await capabilityIDs(of: .messages, sentBy: harness.mock).contains("messages.send"))
    }
}

/// Which scripted app a grant-loss scenario exercises.
private enum ScriptedApp {
    case notes
    case messages

    var gate: ScriptedAppCapabilityGate {
        switch self {
        case .notes: .notes
        case .messages: .messages
        }
    }

    var kind: ProviderPermissionKind {
        switch self {
        case .notes: .notes
        case .messages: .messages
        }
    }

    var capabilityPrefix: String {
        switch self {
        case .notes: "notes."
        case .messages: "messages."
        }
    }
}

@MainActor
private func assertLosingGrantsRemovesCapabilities(
    app: ScriptedApp,
    priorAutomation: AutomationStatus,
    label: String
) async throws {
    let harness = try makeGrantLossHarness(app: app, label: label)
    let reads = app.gate.readCapabilityIDs
    let writes = app.gate.writeCapabilityIDs
    let automation = app == .notes ? harness.notes : harness.messages
    automation.status = priorAutomation
    await harness.settingsStore.refreshBotAccess()
    let advertised = try await capabilityIDs(of: app, sentBy: harness.mock)
    #expect(advertised == (priorAutomation == .granted ? reads.union(writes) : reads))

    automation.status = .denied
    await harness.settingsStore.refreshBotAccess()
    #expect(await harness.mock.startCallCount == (priorAutomation == .granted ? 2 : 1))
    let afterAutomationLoss = try await capabilityIDs(of: app, sentBy: harness.mock)
    #expect(afterAutomationLoss.isSuperset(of: reads), "\(label) keeps reads")
    #expect(afterAutomationLoss.isDisjoint(with: writes), "\(label) drops writes")

    automation.status = priorAutomation
    await harness.settingsStore.refreshBotAccess()
    harness.disk.statuses[app == .notes ? .notes : .messages] = .notGranted
    await harness.settingsStore.refreshBotAccess()
    let afterFolderLoss = try await capabilityIDs(of: app, sentBy: harness.mock)
    #expect(afterFolderLoss.isDisjoint(with: reads.union(writes)), "\(label) drops the app's caps")
}

@MainActor
private func makeGrantLossHarness(
    app: ScriptedApp,
    label: String,
    alsoEnableNotes: Bool = false
) throws -> GrantLossHarness {
    let suiteName = "ScriptedAppCapabilityGateTests.grantLoss.\(app).\(label)"
    let defaults = try #require(UserDefaults(suiteName: suiteName))
    defaults.removePersistentDomain(forName: suiteName)
    let appSettings = AppSettings(defaults: defaults)
    appSettings.mcpEnabled = true
    appSettings.experimentalFeaturesEnabled = true
    var bot = TestStores.bot(app.kind, Set(app.kind.botTools.map(\.id)))
    if alsoEnableNotes {
        bot.permissions["notes"] = BotGrant(enabled: true, tools: Set(ProviderPermissionKind.notes.botTools.map(\.id)))
    }
    let disk = MockFolderAccessService()
    disk.statuses = [.messages: .granted, .notes: .granted, .attachments: .granted]
    let notes = MockAutomationService()
    notes.status = .granted
    let messages = MockAutomationService()
    messages.status = .granted

    let mock = MockServerService()
    let settings = TestStores.settingsStore(
        appSettings: appSettings, serverStore: ServerStore(serverService: mock), bots: BotStore(profiles: [bot]),
        folderAccessService: disk, notesAutomationService: notes, messagesAutomationService: messages
    )
    return GrantLossHarness(
        settingsStore: settings, mock: mock, disk: disk, notes: notes, messages: messages
    )
}

@MainActor
private struct GrantLossHarness {
    let settingsStore: SettingsStore
    let mock: MockServerService
    let disk: MockFolderAccessService
    let notes: MockAutomationService
    let messages: MockAutomationService
}

private func capabilityIDs(of app: ScriptedApp, sentBy mock: MockServerService) async throws -> Set<String> {
    let sent = try #require(await mock.lastEnabledCapabilities)
    return Set(sent.filter { $0.hasPrefix(app.capabilityPrefix) })
}
