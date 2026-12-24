import SwiftUI

/// The tool choices being edited. Trying another scope never discards an agent selection's choices.
struct BotToolDraft {
    var sharing: BotResourceScope {
        didSet {
            if !kind.hasAgentSelection, sharing == .selected { saved.subtract(allOnly) }
        }
    }

    var asking: Set<String>
    private var saved: Set<String>
    private var cleared = false
    private let allOnly: Set<String>
    private let kind: ProviderPermissionKind

    init(kind: ProviderPermissionKind, prior: BotGrant?) {
        let initial: BotResourceScope = if kind.hasAgentSelection {
            BotResourceScope(prior ?? BotGrant())
        } else {
            kind.botResourceNoun == nil || (prior != nil && prior?.resources == nil) ? .all : .selected
        }
        let restricted = Set(kind.botTools.filter(\.requiresAllResources).map(\.id))
        let known = Set(kind.botTools.map(\.id)).intersection(prior?.tools ?? [])
        sharing = initial
        asking = prior?.askTools ?? []
        saved = initial == .all ? known : known.subtracting(restricted)
        allOnly = restricted
        self.kind = kind
    }

    /// The tools that work in the current scope. Changing them keeps the hidden ones.
    var tools: Set<String> {
        get { sharing == .all ? saved : saved.subtracting(allOnly) }
        set {
            saved = sharing == .all ? newValue : newValue.union(saved.intersection(allOnly))
            if !saved.isEmpty { cleared = false }
        }
    }

    mutating func clear() {
        saved.removeAll()
        cleared = true
    }

    /// Read-only also removes hidden actions, so returning to All can't bring them back.
    mutating func select(readOnly: Bool) {
        let preset = kind.presetTools(
            readOnly: readOnly, allResources: sharing == .all, allowSending: tools.contains("messages_send_message")
        )
        tools = Set(preset.map(\.id))
        if readOnly { saved.subtract(kind.botTools.filter { !$0.isReadOnly }.map(\.id)) }
    }

    /// An agent selection is removed only by None or Clear, not by unchecking or narrowing away its last tool.
    func turnsOff(enabled: Bool) -> Bool {
        sharing == .noAccess || (enabled && saved.isEmpty && (cleared || !kind.hasAgentSelection))
    }

    func action(prior: BotGrant, enabled: Bool) -> String {
        if turnsOff(enabled: enabled) { return enabled ? "Turn off" : "Save" }
        let configured = !prior.tools.isEmpty && (!kind.hasAgentSelection || BotResourceScope(prior) != .noAccess)
        return !prior.enabled && configured && !tools.isEmpty ? "Save and enable" : "Save"
    }

    func grant(resources: Set<String>?) -> BotGrant {
        let ask = asking.intersection(tools)
        return BotGrant(enabled: true, tools: tools, resources: resources, askTools: ask.isEmpty ? nil : ask)
    }
}

struct BotEditor: View {
    let context: BotContext
    let bot: BotProfile
    let kind: ProviderPermissionKind

    @Environment(\.colorScheme) private var scheme
    @State private var draft: BotToolDraft
    @State private var selected: Set<String>

    init(context: BotContext, bot: BotProfile, kind: ProviderPermissionKind) {
        self.context = context
        self.bot = bot
        self.kind = kind
        let prior = bot.permissions[kind.rawValue]
        _draft = State(initialValue: BotToolDraft(kind: kind, prior: prior))
        _selected = State(initialValue: prior?.resources ?? [])
    }

    private var tools: Set<String> {
        draft.tools
    }

    private var sharing: BotResourceScope {
        draft.sharing
    }

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    private var all: Bool {
        sharing == .all
    }

    private var off: Bool {
        draft.turnsOff(enabled: context.isEnabled(kind, for: bot))
    }

    var body: some View {
        BotAccessResources(context: context, kind: kind, needsCatalog: sharing == .selected) { resources in
            // Agent selections keep unavailable IDs until the user removes them.
            let scope = all ? nil : kind.hasAgentSelection ? selected : selected.intersection(resources.map(\.id))
            let missing = requirements()
            let error = validation(scope: scope, missing: missing)
            let count = "\(tools.count) of \(kind.botTools.count) tools selected"
            BotAccessSheet(
                context: context, title: kind.title, subtitle: "Permissions for \(bot.name)",
                footnote: error ?? (sharing == .noAccess ? "No access." : off ? "No tools selected." : count),
                action: draft.action(prior: bot.grant(for: kind), enabled: context.isEnabled(kind, for: bot)),
                enabled: error == nil
            ) {
                try await save(scope: scope)
            } badge: {
                ProviderLogo(kind: kind, size: 40)
            } content: {
                VStack(alignment: .leading, spacing: 0) {
                    if !off {
                        if missing.isEmpty {
                            explanation
                        } else {
                            BotAccessRequirements(context: context, missing: missing)
                        }
                    }
                    if let noun = kind.botResourceNoun {
                        if kind.hasAgentSelection {
                            BotResourceSelection(kind: kind, noun: noun, botName: bot.name, resources: resources,
                                                 scope: $draft.sharing, selected: $selected)
                        } else {
                            BotEditorScope(noun: noun, botName: bot.name, resources: resources,
                                           all: $draft.sharing.isAll, selected: $selected)
                        }
                    }
                    Group {
                        shortcuts
                        toolGroup("Read & search", tools: kind.botTools.filter(\.isReadOnly))
                        actionGroup(kind.botTools.filter { !$0.isReadOnly })
                    }
                    .disabled(sharing == .noAccess)
                    warning
                }
            }
        }
    }

    private func requirements() -> [BotAccessGate] {
        if off { return [] }
        let chosen = kind.botTools.filter { tool in
            tools.isEmpty ? tool.isReadOnly && !tool.needsMessageAttachments : tools.contains(tool.id)
        }
        return BotAccessHint.missing(for: kind, tools: chosen, context: context)
    }

    private func validation(scope: Set<String>?, missing: [BotAccessGate]) -> String? {
        if off { return nil }
        if tools.isEmpty { return "Choose at least one tool." }
        if let noun = kind.botResourceNoun, scope?.isEmpty == true {
            return "Select a \(noun)."
        }
        if missing.contains(.experimental) { return "Enable experimental features first." }
        return missing.isEmpty ? nil : "Allow macOS access to save."
    }

    private var explanation: some View {
        HStack(alignment: .firstTextBaseline, spacing: 4) {
            if kind.needsOSAccess {
                Image(systemName: "checkmark").foregroundStyle(style.green).accessibilityHidden(true)
            }
            Text(explanationText)
                .foregroundStyle(style.secondary)
                .lineSpacing(2)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .font(.system(size: 12.5))
    }

    private var explanationText: String {
        if let gate = BotAccessHint.gates(for: kind, tools: []).first(where: { $0 != .experimental }) {
            return "macOS access allowed. \(gate.explanation)"
        }
        return "No macOS permission is required for these tools."
    }

    private var shortcuts: some View {
        HStack(spacing: 7) {
            Text("Tools").fontWeight(.semibold).accessibilityAddTraits(.isHeader)
            Spacer()
            Button("Clear") { draft.clear() }.buttonStyle(.link)
            Button("Read-only") { draft.select(readOnly: true) }.buttonStyle(BotButtonStyle(compact: true))
            Button("Full access") { draft.select(readOnly: false) }.buttonStyle(BotButtonStyle(compact: true))
        }
        .padding(.horizontal, 4)
        .padding(.top, 15)
    }

    @ViewBuilder private func toolGroup(_ title: String, tools group: [BotTool]) -> some View {
        if !group.isEmpty {
            Text(title).fontWeight(.semibold).accessibilityAddTraits(.isHeader)
                .padding(.leading, 3).padding(.top, 13).padding(.bottom, 6)
            BotAccessChoices {
                ForEach(group) { tool in
                    Toggle(isOn: $draft.tools.membership(tool.id)) {
                        Text(tool.title).frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .disabled(!all && tool.requiresAllResources)
                    .help(tool.id)
                }
            }
        }
    }

    @ViewBuilder private func actionGroup(_ group: [BotTool]) -> some View {
        if !group.isEmpty {
            Text("Actions").fontWeight(.semibold).accessibilityAddTraits(.isHeader)
                .padding(.leading, 3).padding(.top, 13).padding(.bottom, 2)
            Text("Ask requires approval on this Mac each time. Allow runs without a prompt.")
                .font(.system(size: 12)).foregroundStyle(style.secondary)
                .padding(.leading, 3).padding(.bottom, 6)
            VStack(spacing: 1) {
                ForEach(group) { tool in
                    BotActionRow(tool: tool, tools: $draft.tools, asking: $draft.asking)
                        .disabled(!all && tool.requiresAllResources)
                        .help(tool.id)
                }
            }
            .padding(3)
            .background(style.card, in: .rect(cornerRadius: 11))
            if group.contains(where: { !$0.supportsAsk }) {
                Text("Ask reviews one occurrence. It can’t change future occurrences or delete a whole calendar.")
                    .font(.system(size: 12)).foregroundStyle(style.secondary).padding(.top, 5)
            }
        }
    }

    @ViewBuilder private var warning: some View {
        if sharing == .selected, let restriction { hint(restriction) }
        if sharing != .noAccess, kind == .messages {
            hint("Choose Ask or Allow separately for Send messages.")
        } else if kind == .contacts, context.app.contactsPermissionStatus == .limited {
            hint("Only selected contacts are available. Changes need full Contacts access.")
        }
    }

    private var restriction: String? {
        guard let noun = kind.botResourceNoun, kind.botTools.contains(where: \.requiresAllResources) else { return nil }
        return switch kind {
        case .notes: "Creating or deleting folders and deleting notes require “All”."
        case .contacts: "Creating or linking contacts, and listing accounts or using groups, require “All”."
        default: "Creating \(noun)s requires “All \(noun)s”."
        }
    }

    private func hint(_ text: String) -> some View {
        Text(text).font(.system(size: 12)).foregroundStyle(style.orange).padding(.top, 4)
    }

    private func save(scope: Set<String>?) async throws {
        var updated = bot
        if off {
            updated.permissions.removeValue(forKey: kind.rawValue)
        } else {
            updated.permissions[kind.rawValue] = draft.grant(resources: scope)
        }
        try await context.save(updated, event: kind.title + (off ? " turned off" : " permissions updated"))
        context.dismiss()
    }
}
