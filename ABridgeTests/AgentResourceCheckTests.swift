@testable import ABridge
import Foundation
import SwiftUI
import Synchronization
import Testing

@MainActor
struct AgentResourceCheckTests {
    private struct LoadFailure: Error {}

    private final class Refreshes: Sendable {
        let count = Mutex(0)
    }

    private let work = BotResource(id: "a", title: "Work")
    private let home = BotResource(id: "b", title: "Home")
    /// The same chat as `work`, on a service that selected sends support.
    private let chat = BotResource(id: "a", title: "Work", supportsSelectedSend: true)

    private func grants() -> OSAccessGrantSnapshot {
        var grants = OSAccessGrantSnapshot(from: TestStores.appStore())
        grants.contacts = true
        grants.contactsWrite = true
        grants.folders = [.notes: .granted, .messages: .granted, .attachments: .granted]
        grants.notesAutomationAllowsWrite = true
        grants.messagesAutomationAllowsWrite = true
        return grants
    }

    private func check(
        _ toolID: String, in kind: ProviderPermissionKind = .notes, scope: Set<String>? = ["a"],
        granted: Bool = true, asking: Bool = false, targets: [String?] = ["a"],
        visible: [BotResource]? = [BotResource(id: "a", title: "Work"), BotResource(id: "b", title: "Home")],
        grants: OSAccessGrantSnapshot? = nil, experimental: Bool = true
    ) throws -> BotResourceCheck {
        let tool = try #require(kind.botTools.first { $0.id == toolID })
        let grant = BotGrant(enabled: true, tools: granted ? [toolID] : ["other"], resources: scope,
                             askTools: asking ? [toolID] : nil)
        let bot = BotProfile(name: "Test", client: "custom", token: "test-token", permissions: [kind.rawValue: grant])
        return BotResourceCheck(bot: bot, kind: kind, tool: tool, targets: targets, visible: visible,
                                grants: grants ?? self.grants(), experimental: experimental)
    }

    private func catalog(_ items: [BotResource]) -> BotResourceCatalog {
        BotResourceCatalog { _ in items }
    }

    private var untouched: BotResourceCatalog {
        BotResourceCatalog { _ in
            Issue.record("The catalogue must not be read")
            return []
        }
    }

    // MARK: Access decision

    @Test(arguments: [
        (ProviderPermissionKind.messages, "messages_list_messages"),
        (.notes, "notes_list_notes"),
        (.contacts, "contacts_get_contact"),
    ])
    func selectedScopeAllowsOnlyItsOwnTargets(kind: ProviderPermissionKind, tool: String) async throws {
        let current = catalog([work, home])
        #expect(try await check(tool, in: kind).outcome(using: current) == .allowed)
        #expect(try await check(tool, in: kind, targets: ["b"]).outcome(using: current)
            == .notShared(destination: false))
        #expect(try await check(tool, in: kind, scope: nil, targets: ["b"]).outcome(using: current) == .allowed)
    }

    @Test
    func missingTargetsNeverFallBackToAnotherItem() async throws {
        #expect(try await check("notes_list_notes").outcome(using: catalog([home])) == .stale(destination: false))
        #expect(try await check("notes_list_notes", scope: nil).outcome(using: catalog([home]))
            == .stale(destination: false))
        #expect(try await check("notes_list_notes", targets: [nil]).outcome(using: untouched) == .needsTarget)
        #expect(try await check("notes_list_notes").outcome(using: catalog([work, work]))
            == .stale(destination: false))
        let failing = BotResourceCatalog { _ in throw LoadFailure() }
        #expect(try await check("notes_list_notes").outcome(using: failing) == .catalogFailed)
    }

    @Test
    func movesCheckBothFolders() async throws {
        let current = catalog([work, home])
        func move(_ scope: Set<String>?, _ targets: [String?]) async throws -> BotResourceCheck.Outcome? {
            try await check("notes_move_note", scope: scope, targets: targets).outcome(using: current)
        }
        #expect(try await move(["a", "b"], ["a", "b"]) == .allowed)
        #expect(try await move(["a"], ["a", "b"]) == .notShared(destination: true))
        #expect(try await move(["b"], ["a", "b"]) == .notShared(destination: false))
        #expect(try await move(nil, ["a", "gone"]) == .stale(destination: true))
        #expect(try await move(nil, ["a", nil]) == .needsTarget)
    }

    @Test(arguments: [
        (ProviderPermissionKind.notes, "notes_delete_note"),
        (.contacts, "contacts_create_contact"),
    ])
    func allOnlyToolsNeedTheWholeScopeButNoTarget(kind: ProviderPermissionKind, tool: String) async throws {
        #expect(try await check(tool, in: kind, targets: []).outcome(using: untouched) == .unavailable)
        #expect(try await check(tool, in: kind, scope: nil, targets: []).outcome(using: untouched) == .allowed)
    }

    @Test
    func deniedPolicyStopsBeforeReadingTheCatalogue() async throws {
        #expect(try await check("notes_list_notes", granted: false).outcome(using: untouched) == .unavailable)
        #expect(try await check("notes_list_notes", scope: []).outcome(using: untouched) == .unavailable)
        #expect(try await check("notes_list_notes", experimental: false).outcome(using: untouched) == .unavailable)
        var closed = grants()
        closed.folders = [:]
        closed.contacts = false
        #expect(try await check("notes_list_notes", grants: closed).outcome(using: untouched) == .unavailable)
        #expect(try await check("contacts_get_contact", in: .contacts, grants: closed).outcome(using: untouched)
            == .unavailable)
    }

    @Test
    func askIsNotReportedAsUnconditionalAccess() async throws {
        let send = "messages_send_message"
        #expect(try await check(send, in: .messages, asking: true).outcome(using: catalog([chat])) == .asks)
        #expect(try await check(send, in: .messages, asking: true, targets: ["b"])
            .outcome(using: catalog([work, home])) == .notShared(destination: false))
    }

    @Test(arguments: [false, true])
    func selectedSendsNeedASupportedService(asking: Bool) async throws {
        let send = "messages_send_message"
        // The list on screen may be older, so only the current chat decides.
        let blocked = try check(send, in: .messages, asking: asking, visible: [chat])
        let outcome = try #require(await blocked.outcome(using: catalog([work])))
        #expect(outcome == .unsupportedService)
        #expect(blocked.issue(outcome) == "ABridge can’t send to this chat’s service.")
        #expect(try await check(send, in: .messages, asking: asking, visible: [work]).outcome(using: catalog([chat]))
            == (asking ? .asks : .allowed))
    }

    @Test(arguments: [false, true])
    func unsupportedServiceBlocksOnlySelectedSends(asking: Bool) async throws {
        let expected: BotResourceCheck.Outcome = asking ? .asks : .allowed
        let current = catalog([work])
        #expect(try await check("messages_send_message", in: .messages, scope: nil, asking: asking)
            .outcome(using: current) == expected)
        #expect(try await check("messages_list_messages", in: .messages, asking: asking)
            .outcome(using: current) == expected)
    }

    // MARK: Freshness

    @Test
    func aSelectedTargetIsTestedOnlyWhileItIsInTheCurrentList() async throws {
        let request = BotResourceRequest(kind: .notes, eligible: true, revision: 0)
        func outcome(_ load: BotResourceLoad?, refreshed: Bool = false) async throws -> BotResourceCheck.Outcome? {
            let state = BotCatalogState(request: request, load: load, revision: .constant(refreshed ? 1 : 0))
            // The store still has the folder, so only the list on screen can stop the test.
            return try await check("notes_list_notes", visible: state.resources).outcome(using: catalog([work, home]))
        }
        let visible = BotResourceLoad(request: request, resources: [work, home])
        #expect(try await outcome(visible) == .allowed)
        #expect(try await outcome(visible, refreshed: true) == .catalogFailed)
        #expect(try await outcome(nil) == .catalogFailed)
        #expect(try await outcome(BotResourceLoad(request: request, resources: nil)) == .catalogFailed)
        #expect(try await outcome(BotResourceLoad(request: request, resources: [])) == .stale(destination: false))
        #expect(try await outcome(BotResourceLoad(request: request, resources: [home])) == .stale(destination: false))
    }

    @Test
    func changingTheDestinationChecksTheNewFolder() async throws {
        func move(to destination: String?) async throws -> BotResourceCheck.Outcome? {
            try await check("notes_move_note", scope: nil, targets: ["a", destination], visible: [work, home])
                .outcome(using: catalog([work, home, BotResource(id: "c", title: "Archive")]))
        }
        #expect(try await move(to: "b") == .allowed)
        #expect(try await move(to: "c") == .stale(destination: true))
        #expect(try await move(to: nil) == .needsTarget)
    }

    @Test
    func askNeedsAVisibleTargetToo() async throws {
        let send = "messages_send_message"
        let current = catalog([chat])
        #expect(try await check(send, in: .messages, asking: true, visible: [work]).outcome(using: current) == .asks)
        #expect(try await check(send, in: .messages, asking: true, visible: []).outcome(using: current)
            == .stale(destination: false))
        #expect(try await check(send, in: .messages, asking: true, visible: nil).outcome(using: current)
            == .catalogFailed)
    }

    @Test(arguments: [false, true])
    func aRefreshDuringTheCheckDiscardsItsOutcome(failing: Bool) async throws {
        let refreshes = Refreshes()
        let refreshing = BotResourceCatalog { [work] _ in
            refreshes.count.withLock { $0 += 1 }
            if failing { throw LoadFailure() }
            return [work]
        }
        let outcome = try await check("notes_list_notes")
            .outcome(using: refreshing, while: { refreshes.count.withLock { $0 } == 0 })
        #expect(outcome == nil)
    }

    // MARK: Catalogue

    @Test
    func eligibilityFollowsMacAccessAndExperiments() {
        let open = grants()
        var closed = open
        closed.contacts = false
        closed.folders = [.attachments: .granted]
        for kind in [ProviderPermissionKind.messages, .notes, .contacts] {
            #expect(BotResourceCatalog.isEligible(kind, grants: open, experimental: true))
            #expect(!BotResourceCatalog.isEligible(kind, grants: closed, experimental: true))
            #expect(BotResourceCatalog.isEligible(kind, grants: open, experimental: false) == (kind == .contacts))
        }
        #expect(!BotResourceCatalog.isEligible(.mail, grants: open, experimental: true))
    }

    @Test
    func loadsOnlyTheEligibleKindAndSeparatesFailureFromEmpty() async {
        let request = BotResourceRequest(kind: .contacts, eligible: true, revision: 0)
        let blocked = BotResourceRequest(kind: .contacts, eligible: false, revision: 0)
        #expect(await untouched.load(blocked) == nil)
        let selective = BotResourceCatalog { kind in
            #expect(kind == .contacts)
            return []
        }
        #expect(await selective.load(request) == BotResourceLoad(request: request, resources: []))
        let failing = BotResourceCatalog { _ in throw LoadFailure() }
        #expect(await failing.load(request) == BotResourceLoad(request: request, resources: nil))
    }

    @Test
    func cancelledLoadPublishesNothing() async {
        let catalog = untouched
        let task = Task { await catalog.load(BotResourceRequest(kind: .notes, eligible: true, revision: 0)) }
        task.cancel()
        #expect(await task.value == nil)
    }

    @Test
    func duplicateNamesGetStableLabelsAndAmbiguousIDsAreDropped() async throws {
        let twin = BotResource(id: "private-id", title: "Work")
        let first = try await catalog([work, twin, home]).resources(for: .notes)
        let reordered = try await catalog([home, twin, work]).resources(for: .notes)
        #expect(first == reordered)
        #expect(first.first == home)
        #expect(Set(first.map(\.title)).count == 3)
        #expect(first.allSatisfy { !$0.title.contains("private-id") })
        let ambiguous = try await catalog([work, BotResource(id: "a", title: "Other"), home]).resources(for: .notes)
        #expect(ambiguous == [home])
    }

    @Test
    func duplicateNamesKeepTheirSendCapability() async throws {
        let twin = BotResource(id: "c", title: "Work")
        let resources = try await catalog([chat, twin]).resources(for: .messages)
        #expect(resources.count == 2)
        #expect(resources.allSatisfy { $0.title != "Work" })
        #expect(resources.filter(\.supportsSelectedSend).map(\.id) == ["a"])
    }
}
