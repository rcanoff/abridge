@testable import ABridge
import Foundation
import Synchronization
import Testing

private final class OwnerTicket: ActionApproval, @unchecked Sendable {
    enum Status { case waiting, approved, ready, executing, changed, cancelled, denied, tooLarge }
    let status = Mutex(Status.waiting)
    var result: Status { status.withLock { $0 } }
    private let identifier = Mutex("")

    convenience init(_ identifier: String) {
        self.init(noHandle: .init())
        self.identifier.withLock { $0 = identifier }
    }

    override func botId() -> String { identifier.withLock { $0 } }
    override func toolName() -> String { "contacts_delete_contact" }
    override func isPending() -> Bool { result == .waiting }
    override func isLive() -> Bool { [.waiting, .approved, .ready].contains(result) }
    override func isReadyForExecution() -> Bool { result == .ready }
    override func beginExecution() -> Bool {
        status.withLock {
            guard $0 == .ready else { return false }
            $0 = .executing
            return true
        }
    }

    override func cancel() { status.withLock { $0 = .cancelled } }
    override func targetChanged() { if isLive() { status.withLock { $0 = .changed } } }
    override func tooLarge() { status.withLock { $0 = .tooLarge } }
    override func decide(allow: Bool) { status.withLock { $0 = allow ? .approved : .denied } }
}

@MainActor
struct ActionApprovalCenterTests {
    @MainActor
    private final class Windows {
        var prompts: [ActionApprovalPrompt] = []
        var actions: [ActionApprovalCenter.Decision] = []
        var closed = 0

        func show(_ prompt: ActionApprovalPrompt,
                  decision: @escaping ActionApprovalCenter.Decision) -> ActionApprovalCenter.Dismiss
        {
            prompts.append(prompt)
            actions.append(decision)
            return { self.closed += 1 }
        }
    }

    @Test func staleWindowsCannotDecideTheNextRequestAndRestartWithdrawsUnclaimedApproval() {
        let windows = Windows()
        let center = ActionApprovalCenter(present: windows.show)
        center.resolveBot = { id, _ in id }
        let first = OwnerTicket("a")
        let second = OwnerTicket("b")
        center.submit(first, previewJSON: #"{"name":"Alice"}"#)
        center.submit(second, previewJSON: #"{"name":"Bob"}"#)
        #expect(windows.prompts.map(\.botID) == ["a"])
        center.resolveBot = { id, _ in
            if id == "a" { first.cancel() }
            return id
        }
        center.refresh()
        #expect(windows.prompts.map(\.botID) == ["a", "b"])
        #expect(!windows.prompts[1].details.contains("Alice"))
        windows.actions[0](true)
        #expect(first.result == .cancelled)
        #expect(second.result == .waiting)
        windows.actions[1](true)
        #expect(second.result == .approved)
        center.cancelAll()
        #expect(second.result == .cancelled)
        #expect(windows.closed == 2)
    }

    @Test(arguments: [true, false])
    func rustActionsRecheckAtTheFirstEffect(access: Bool) {
        let windows = Windows()
        let center = ActionApprovalCenter(present: windows.show)
        center.resolveBot = { id, _ in id }
        let ticket = OwnerTicket("a")
        center.submit(ticket, previewJSON: #"{"name":"Alice"}"#)
        windows.actions[0](true)
        #expect(ticket.result == .approved)
        ticket.status.withLock { $0 = .ready }
        center.resolveBot = { id, _ in access ? id : nil }
        center.refresh()
        #expect(ticket.result == (access ? .executing : .changed))
        center.cancelAll()
        #expect(ticket.result == (access ? .executing : .changed))
    }

    @Test func unavailableAccessOrChangedIdentityCannotApprove() {
        let windows = Windows()
        let center = ActionApprovalCenter(present: windows.show)
        let missing = OwnerTicket("missing")
        center.submit(missing, previewJSON: "{}")
        #expect(missing.result == .changed)
        #expect(windows.actions.isEmpty)
        center.resolveBot = { _, _ in "Helper" }
        let revoked = OwnerTicket("a")
        center.submit(revoked, previewJSON: "{}")
        center.resolveBot = { _, _ in nil }
        center.refresh()
        #expect(windows.closed == 1)
        windows.actions[0](true)
        #expect(revoked.result == .changed)
        #expect(windows.closed == 1)
    }

    @Test func displayKeepsUntrustedTextLiteralAndRejectsOversizeRatherThanTruncating() {
        let windows = Windows()
        let center = ActionApprovalCenter(present: windows.show)
        center.resolveBot = { _, _ in "Bot\nApprove\u{202e}" }
        let ticket = OwnerTicket("name")
        center.submit(ticket, previewJSON: #"{"name":"[link](https://example.test/)\nDeny\u202e"}"#)
        let prompt = windows.prompts[0]
        #expect(!prompt.botName.contains("\n"))
        #expect(!prompt.botName.contains("\u{202e}"))
        #expect(!prompt.details.contains("\u{202e}"))
        #expect(prompt.details.contains("[link](https://example.test/)"))
        windows.actions[0](false)
        #expect(ticket.result == .denied)
        let tooLong = OwnerTicket("b")
        center.submit(tooLong, previewJSON: String(repeating: "x", count: 262_145))
        #expect(tooLong.result == .tooLarge)
        #expect(windows.prompts.count == 1)
    }
}
