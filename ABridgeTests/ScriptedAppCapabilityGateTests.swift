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
        let harness = try await makeGrantLossHarness(app: .messages, label: "isolation", alsoEnableNotes: true)

        await harness.settingsStore.applySavedCapabilities(
            remindersAuthorized: false,
            eventsAuthorized: false,
            contactsAuthorized: false,
            locationAuthorized: false,
            fullDiskAccessGranted: true,
            notesAutomationDenied: false,
            messagesAutomationDenied: true
        )
        let sent = try #require(await harness.mock.lastEnabledCapabilities)

        #expect(Set(sent).isSuperset(of: ScriptedAppCapabilityGate.notes.writeCapabilityIDs))
        #expect(Set(sent).isDisjoint(with: ScriptedAppCapabilityGate.messages.writeCapabilityIDs))
        #expect(Set(sent).isSuperset(of: ScriptedAppCapabilityGate.messages.readCapabilityIDs))
    }

    @Test
    @MainActor
    func approvalAppliesTheLatestSelectionInsteadOfRestoringPausedTools() async throws {
        let harness = try await makeGrantLossHarness(app: .messages, label: "pausedDuringApproval")
        let disk = MockFullDiskAccessService()
        disk.status = .granted
        let messages = MockAutomationService()
        messages.status = .notDetermined
        let app = TestStores.appStore(fullDiskAccessService: disk, messagesAutomationService: messages)
        app.refreshMessagesStatus()
        await harness.permissions.applyLatest(to: harness.settingsStore, appStore: app)
        #expect(try await capabilityIDs(of: .messages, sentBy: harness.mock) == ["messages.read", "messages.search"])
        harness.permissions.setProviderEnabled(false, for: .messages)
        harness.permissions.setProviderEnabled(true, for: .vision)
        await app.requestMessagesAutomationAccess()
        await harness.permissions.applyLatest(to: harness.settingsStore, appStore: app)
        let sent = try #require(await harness.mock.lastEnabledCapabilities)
        #expect(Set(sent) == ["diagnostics.read", "vision.barcodes"])
    }

    @Test
    @MainActor
    func revokingExperimentalAccessDropsBothAppsDespiteMacGrantsAndKeepsOtherTools() async throws {
        let harness = try await makeGrantLossHarness(app: .messages, label: "experimental", alsoEnableNotes: true)
        let permissions = harness.permissions
        permissions.setProviderEnabled(true, for: .vision)
        let grant = accessGrant(fullDiskAccess: .granted, automation: .granted)
        await apply(grant, for: .messages, to: harness.settingsStore)
        #expect(try await capabilityIDs(of: .messages, sentBy: harness.mock).contains("messages.send"))
        #expect(try await capabilityIDs(of: .notes, sentBy: harness.mock).contains("notes.read"))
        permissions.appSettings.experimentalFeaturesEnabled = false
        await apply(grant, for: .messages, to: harness.settingsStore)
        let sent = try #require(await harness.mock.lastEnabledCapabilities)
        #expect(Set(sent) == ["diagnostics.read", "vision.barcodes"])
        #expect(!permissions.requiresAppleNotesAccess)
        #expect(!permissions.requiresAppleMessagesAccess)
        permissions.appSettings.experimentalFeaturesEnabled = true
        await apply(grant, for: .messages, to: harness.settingsStore)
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

    var capabilities: [CapabilityDefinition] {
        switch self {
        case .notes: CapabilityCatalog.notesCapabilities
        case .messages: CapabilityCatalog.messagesCapabilities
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
    let harness = try await makeGrantLossHarness(app: app, label: label)
    let reads = app.gate.readCapabilityIDs
    let writes = app.gate.writeCapabilityIDs
    let allowed = accessGrant(fullDiskAccess: .granted, automation: priorAutomation)

    await apply(allowed, for: app, to: harness.settingsStore)
    let advertised = try await capabilityIDs(of: app, sentBy: harness.mock)
    #expect(advertised == (priorAutomation == .granted ? reads.union(writes) : reads))

    let automationDenied = accessGrant(fullDiskAccess: .granted, automation: .denied)
    #expect(grantShouldReapply(app: app, from: allowed, to: automationDenied, permissions: harness.permissions)
        == (priorAutomation == .granted))
    await apply(automationDenied, for: app, to: harness.settingsStore)
    let afterAutomationLoss = try await capabilityIDs(of: app, sentBy: harness.mock)
    #expect(afterAutomationLoss.isSuperset(of: reads), "\(label) keeps reads")
    #expect(afterAutomationLoss.isDisjoint(with: writes), "\(label) drops writes")

    await apply(allowed, for: app, to: harness.settingsStore)
    let fullDiskLost = accessGrant(fullDiskAccess: .notGranted, automation: priorAutomation)
    try #require(
        grantShouldReapply(app: app, from: allowed, to: fullDiskLost, permissions: harness.permissions),
        "\(label) loses Full Disk Access"
    )
    await apply(fullDiskLost, for: app, to: harness.settingsStore)
    let afterFullDiskLoss = try await capabilityIDs(of: app, sentBy: harness.mock)
    #expect(afterFullDiskLoss.isDisjoint(with: reads.union(writes)), "\(label) drops the app's caps")
}

@MainActor
private func makeGrantLossHarness(
    app: ScriptedApp,
    label: String,
    alsoEnableNotes: Bool = false
) async throws -> GrantLossHarness {
    let suiteName = "ScriptedAppCapabilityGateTests.grantLoss.\(app).\(label)"
    let defaults = try #require(UserDefaults(suiteName: suiteName))
    defaults.removePersistentDomain(forName: suiteName)
    let appSettings = AppSettings(defaults: defaults)
    appSettings.mcpEnabled = true
    appSettings.experimentalFeaturesEnabled = true
    var capabilities = app.capabilities
    if alsoEnableNotes {
        capabilities += CapabilityCatalog.notesCapabilities
    }
    appSettings.saveCapabilityIDs(Set(capabilities.map(\.id)))

    let mock = MockServerService()
    await mock.setRefreshResult(.running)
    let serverStore = ServerStore(serverService: mock)
    await serverStore.startServer(port: 3020, enabledCapabilities: [])
    let settingsStore = TestStores.settingsStore(appSettings: appSettings, serverStore: serverStore)
    return GrantLossHarness(
        settingsStore: settingsStore,
        mock: mock,
        permissions: PermissionsStore(appSettings: appSettings)
    )
}

@MainActor
private struct GrantLossHarness {
    let settingsStore: SettingsStore
    let mock: MockServerService
    let permissions: PermissionsStore
}

@MainActor
private func accessGrant(
    fullDiskAccess: FullDiskAccessStatus,
    automation: AutomationStatus
) -> ScriptedAppAccessGrant {
    ScriptedAppAccessGrant(
        fullDiskAccessGranted: fullDiskAccess.grantsAccess,
        automationAllowsWrite: automation == .granted
    )
}

@MainActor
private func grantShouldReapply(
    app: ScriptedApp,
    from previous: ScriptedAppAccessGrant,
    to current: ScriptedAppAccessGrant,
    permissions: PermissionsStore
) -> Bool {
    let requiresAccess: Bool
    let requiresWriteAccess: Bool
    switch app {
    case .notes:
        requiresAccess = permissions.requiresAppleNotesAccess
        requiresWriteAccess = permissions.requiresAppleNotesWriteAccess
    case .messages:
        requiresAccess = permissions.requiresAppleMessagesAccess
        requiresWriteAccess = permissions.requiresAppleMessagesWriteAccess
    }
    return ScriptedAppAccessGrantReconciliation.shouldReapply(
        previous: previous,
        current: current,
        requiresAccess: requiresAccess,
        requiresWriteAccess: requiresWriteAccess
    )
}

@MainActor
private func apply(_ grant: ScriptedAppAccessGrant, for app: ScriptedApp, to settingsStore: SettingsStore) async {
    await settingsStore.applySavedCapabilities(
        remindersAuthorized: false,
        eventsAuthorized: false,
        contactsAuthorized: false,
        locationAuthorized: false,
        fullDiskAccessGranted: grant.fullDiskAccessGranted,
        notesAutomationDenied: app == .notes && !grant.automationAllowsWrite,
        messagesAutomationDenied: app == .messages && !grant.automationAllowsWrite
    )
}

private func capabilityIDs(of app: ScriptedApp, sentBy mock: MockServerService) async throws -> Set<String> {
    let sent = try #require(await mock.lastEnabledCapabilities)
    return Set(sent.filter { $0.hasPrefix(app.capabilityPrefix) })
}
