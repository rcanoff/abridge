import Foundation

/// The window is a view of one opaque Rust ticket, never a grant indexed by bot or request ID.
@MainActor
final class ActionApprovalCenter {
    typealias Decision = @MainActor (Bool) -> Void
    typealias Dismiss = @MainActor () -> Void
    typealias Present = @MainActor (ActionApprovalPrompt, @escaping Decision) -> Dismiss

    private struct Entry {
        let ticket: ActionApproval
        let prompt: ActionApprovalPrompt
    }

    var resolveBot: ((String, String) -> String?)?
    private let present: Present
    private var queue: [Entry] = []
    private var approved: [ActionApproval] = []
    private var dismiss: Dismiss?
    private var monitor: Task<Void, Never>?

    init(present: @escaping Present = ActionApprovalWindow.show) {
        self.present = present
    }

    func submit(_ ticket: ActionApproval, previewJSON: String) {
        guard ticket.isPending() else { return }
        guard previewJSON.utf8.count <= 256 * 1024 else { return ticket.tooLarge() }
        let bot = ticket.botId()
        let tool = ticket.toolName()
        guard let name = resolveBot?(bot, tool),
              let prompt = ActionApprovalPrompt(bot: name, id: bot, tool: tool, previewJSON: previewJSON)
        else {
            return ticket.targetChanged()
        }
        queue.append(Entry(ticket: ticket, prompt: prompt))
        refresh()
    }

    func authorize(_ ticket: ActionApproval) -> Bool {
        guard ticket.isLive(), resolveBot?(ticket.botId(), ticket.toolName()) != nil else {
            ticket.targetChanged()
            return false
        }
        return ticket.isLive()
    }

    /// Invalidate before any async teardown. A Rust worker may still be waiting for its mail session.
    func cancelAll() {
        for entry in queue { entry.ticket.cancel() }
        for ticket in approved { ticket.cancel() }
        queue.removeAll()
        approved.removeAll()
        hideWindow()
        monitor?.cancel()
        monitor = nil
    }

    func refresh() {
        let previous = queue.first?.ticket
        if let visible = queue.first, visible.ticket.isPending(), !matches(visible) {
            visible.ticket.targetChanged()
        }
        recheckApproved()
        queue.removeAll { !$0.ticket.isPending() }
        if previous !== queue.first?.ticket { hideWindow() }
        if queue.isEmpty, approved.isEmpty {
            monitor?.cancel()
            monitor = nil
            return
        }
        startMonitorIfNeeded()
        guard dismiss == nil, let entry = queue.first else { return }
        let ticket = entry.ticket
        guard matches(entry) else {
            ticket.targetChanged()
            return refresh()
        }
        dismiss = present(entry.prompt) { [weak self, weak ticket] allow in
            guard let self, let ticket, queue.first?.ticket === ticket, ticket.isPending() else { return }
            if allow, !matches(entry) {
                ticket.targetChanged()
            } else {
                if allow { approved.append(ticket) }
                ticket.decide(allow: allow)
            }
            refresh()
        }
    }

    private func recheckApproved() {
        for ticket in approved where ticket.isLive() {
            // Read readiness first. A worker becoming ready during a check gets a fresh check next pass.
            let ready = ticket.isReadyForExecution()
            if authorize(ticket), ready { _ = ticket.beginExecution() }
        }
        approved.removeAll { !$0.isLive() }
    }

    private func startMonitorIfNeeded() {
        guard monitor == nil else { return }
        monitor = Task { [weak self] in
            while !Task.isCancelled, self != nil {
                do { try await Task.sleep(for: .milliseconds(200)) } catch { return }
                self?.refresh()
            }
        }
    }

    private func matches(_ entry: Entry) -> Bool {
        let ticket = entry.ticket
        guard let name = resolveBot?(ticket.botId(), ticket.toolName()) else { return false }
        return ticket.isPending() && ActionApprovalPrompt.literal(name) == entry.prompt.botName
    }

    private func hideWindow() {
        let close = dismiss
        dismiss = nil
        close?()
    }
}

struct ActionApprovalPrompt {
    let botName: String
    let botID: String
    let title: String
    let symbol: String
    let details: String

    init?(bot: String, id: String, tool: String, previewJSON: String) {
        guard let kind = ProviderPermissionKind.botOrder.first(where: { $0.botTools.contains { $0.id == tool } }),
              let action = kind.botTools.first(where: { $0.id == tool && !$0.isReadOnly }),
              let fields = try? JSONSerialization.jsonObject(with: Data(previewJSON.utf8)) as? [String: Any],
              let data = try? JSONSerialization.data(withJSONObject: fields,
                                                     options: [.sortedKeys, .prettyPrinted, .withoutEscapingSlashes]),
              let text = String(bytes: data, encoding: .utf8)
        else { return nil }
        botName = Self.literal(bot)
        botID = Self.literal(id)
        title = "\(kind.title) · \(action.title)"
        symbol = kind.systemImage
        details = Self.literal(text, preservingLayout: true)
    }

    /// Do not let controls, line separators or bidirectional overrides impersonate trusted UI.
    static func literal(_ text: String, preservingLayout: Bool = false) -> String {
        var result = ""
        result.reserveCapacity(text.utf8.count)
        for scalar in text.unicodeScalars {
            switch scalar.properties.generalCategory {
            case .control where preservingLayout && scalar == "\n": result.append("\n")
            case .control, .format, .lineSeparator, .paragraphSeparator:
                result += "\\u{\(String(scalar.value, radix: 16))}"
            default: result.unicodeScalars.append(scalar)
            }
        }
        return result
    }
}
