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
    func sendsNothingWithoutFullDiskAccess() {
        let apps: [(gate: ScriptedAppCapabilityGate, enabled: [String])] = [
            (.notes, notesEnabled),
            (.messages, messagesEnabled),
        ]
        for (gate, enabled) in apps {
            #expect(
                gate.serverCapabilityIDs(
                    enabled: enabled,
                    fullDiskAccessGranted: false,
                    automationDenied: false
                ).isEmpty
            )
            #expect(
                gate.serverCapabilityIDs(
                    enabled: enabled,
                    fullDiskAccessGranted: false,
                    automationDenied: true
                ).isEmpty
            )
        }
    }

    @Test
    func sendsReadsAndWritesWhenFullDiskAccessIsGrantedAndAutomationIsNotDenied() {
        #expect(
            ScriptedAppCapabilityGate.notes.serverCapabilityIDs(
                enabled: notesEnabled,
                fullDiskAccessGranted: true,
                automationDenied: false
            ) == notesEnabled
        )
        #expect(
            ScriptedAppCapabilityGate.messages.serverCapabilityIDs(
                enabled: messagesEnabled,
                fullDiskAccessGranted: true,
                automationDenied: false
            ) == messagesEnabled
        )
    }

    @Test
    func sendsOnlyReadsWhenAutomationIsDenied() {
        #expect(
            ScriptedAppCapabilityGate.notes.serverCapabilityIDs(
                enabled: notesEnabled,
                fullDiskAccessGranted: true,
                automationDenied: true
            ) == ["notes.read", "notes.search"]
        )
        #expect(
            ScriptedAppCapabilityGate.messages.serverCapabilityIDs(
                enabled: messagesEnabled,
                fullDiskAccessGranted: true,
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
                fullDiskAccessGranted: true,
                automationDenied: false
            ) == ["notes.delete", "notes.read"]
        )
        #expect(
            ScriptedAppCapabilityGate.messages.serverCapabilityIDs(
                enabled: mixed,
                fullDiskAccessGranted: true,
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
    func checkedAccessBlocksWritesOnlyAfterFullDiskAccessWhenAutomationIsDenied() {
        for gate in [ScriptedAppCapabilityGate.notes, .messages] {
            let reads = gate.readCapabilityIDs.sorted()
            let writes = gate.writeCapabilityIDs.sorted()
            #expect(
                gate.access(
                    for: reads + writes,
                    fullDiskAccessGranted: false,
                    automationDenied: true
                ) == ScriptedAppCapabilityAccess(sendsAll: false, blocksWrites: false)
            )
            #expect(
                gate.access(
                    for: reads,
                    fullDiskAccessGranted: true,
                    automationDenied: true
                ) == ScriptedAppCapabilityAccess(sendsAll: true, blocksWrites: false)
            )
            #expect(
                gate.access(
                    for: writes,
                    fullDiskAccessGranted: true,
                    automationDenied: true
                ) == ScriptedAppCapabilityAccess(sendsAll: false, blocksWrites: true)
            )
            #expect(
                gate.access(
                    for: writes,
                    fullDiskAccessGranted: true,
                    automationDenied: false
                ) == ScriptedAppCapabilityAccess(sendsAll: true, blocksWrites: false)
            )
        }
    }

    @Test
    func reconciliationReappliesOnFullDiskAccessChangeAndOnAutomationChangeForWrites() {
        let allowed = ScriptedAppAccessGrant(fullDiskAccessGranted: true, automationAllowsWrite: true)
        let automationDenied = ScriptedAppAccessGrant(fullDiskAccessGranted: true, automationAllowsWrite: false)
        let fullDiskLost = ScriptedAppAccessGrant(fullDiskAccessGranted: false, automationAllowsWrite: true)

        #expect(ScriptedAppAccessGrantReconciliation.shouldReapply(
            previous: allowed, current: fullDiskLost, requiresAccess: true, requiresWriteAccess: false
        ))
        #expect(!ScriptedAppAccessGrantReconciliation.shouldReapply(
            previous: allowed, current: fullDiskLost, requiresAccess: false, requiresWriteAccess: false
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
    func losingAutomationAndFullDiskAccessRemovesNotesCapabilitiesFromServer() async throws {
        try await assertLosingGrantsRemovesCapabilities(app: .notes, priorAutomation: .granted, label: "granted")
        try await assertLosingGrantsRemovesCapabilities(
            app: .notes,
            priorAutomation: .notDetermined,
            label: "notDetermined"
        )
    }

    @Test
    @MainActor
    func losingAutomationAndFullDiskAccessRemovesMessagesCapabilitiesFromServer() async throws {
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
    harness.disk.status = .notGranted
    await harness.settingsStore.refreshBotAccess()
    let afterFullDiskLoss = try await capabilityIDs(of: app, sentBy: harness.mock)
    #expect(afterFullDiskLoss.isDisjoint(with: reads.union(writes)), "\(label) drops the app's caps")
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
    let disk = MockFullDiskAccessService()
    disk.status = .granted
    let notes = MockAutomationService()
    notes.status = .granted
    let messages = MockAutomationService()
    messages.status = .granted

    let mock = MockServerService()
    let settings = TestStores.settingsStore(
        appSettings: appSettings, serverStore: ServerStore(serverService: mock), bots: BotStore(profiles: [bot]),
        fullDiskAccessService: disk, notesAutomationService: notes, messagesAutomationService: messages
    )
    return GrantLossHarness(
        settingsStore: settings, mock: mock, disk: disk, notes: notes, messages: messages
    )
}

@MainActor
private struct GrantLossHarness {
    let settingsStore: SettingsStore
    let mock: MockServerService
    let disk: MockFullDiskAccessService
    let notes: MockAutomationService
    let messages: MockAutomationService
}

private func capabilityIDs(of app: ScriptedApp, sentBy mock: MockServerService) async throws -> Set<String> {
    let sent = try #require(await mock.lastEnabledCapabilities)
    return Set(sent.filter { $0.hasPrefix(app.capabilityPrefix) })
}
