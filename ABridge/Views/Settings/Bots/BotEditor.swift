import SwiftUI

struct BotEditor: View {
    let context: BotContext
    let bot: BotProfile
    let kind: ProviderPermissionKind

    @Environment(\.colorScheme) private var scheme
    @State private var tools: Set<String>
    @State private var asking: Set<String>
    @State private var all: Bool
    @State private var selected: Set<String>

    init(context: BotContext, bot: BotProfile, kind: ProviderPermissionKind) {
        self.context = context
        self.bot = bot
        self.kind = kind
        let prior = bot.permissions[kind.rawValue]
        let sharesAll = kind.botResourceNoun == nil || (prior != nil && prior?.resources == nil)
        _all = State(initialValue: sharesAll)
        _selected = State(initialValue: prior?.resources ?? [])
        _tools = State(initialValue: Set(kind.botTools.compactMap { tool in
            guard sharesAll || !tool.requiresAllResources else { return nil }
            return prior?.tools.contains(tool.id) == true ? tool.id : nil
        }))
        _asking = State(initialValue: prior?.askTools ?? [])
    }

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    private var off: Bool {
        tools.isEmpty && bot.grant(for: kind).enabled
    }

    var body: some View {
        BotAccessResources(context: context, kind: kind) { resources in
            let scope = all ? nil : selected.intersection(resources.map(\.id))
            let missing = requirements()
            let error = validation(scope: scope, missing: missing)
            let count = "\(tools.count) of \(kind.botTools.count) tools selected"
            BotAccessSheet(
                context: context, title: kind.title, subtitle: "Permissions for \(bot.name)",
                footnote: error ?? (off ? "No tools selected." : count),
                action: off ? "Turn off" : "Save", enabled: error == nil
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
                        BotEditorScope(noun: noun, botName: bot.name, resources: resources,
                                       all: $all, selected: $selected)
                    }
                    shortcuts
                    toolGroup("Read & search", tools: kind.botTools.filter(\.isReadOnly))
                    actionGroup(kind.botTools.filter { !$0.isReadOnly })
                    warning
                }
            }
        }
        .onChange(of: all) {
            if !all { tools.subtract(kind.botTools.filter(\.requiresAllResources).map(\.id)) }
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
            Button("Clear") { tools.removeAll() }.buttonStyle(.link)
            Button("Read-only") { select(readOnly: true) }.buttonStyle(BotButtonStyle(compact: true))
            Button("Full access") { select(readOnly: false) }.buttonStyle(BotButtonStyle(compact: true))
        }
        .padding(.horizontal, 4)
        .padding(.top, 15)
    }

    private func select(readOnly: Bool) {
        let selected = kind.presetTools(
            readOnly: readOnly, allResources: all, allowSending: tools.contains("messages_send_message")
        )
        tools = Set(selected.map(\.id))
    }

    @ViewBuilder private func toolGroup(_ title: String, tools group: [BotTool]) -> some View {
        if !group.isEmpty {
            Text(title).fontWeight(.semibold).accessibilityAddTraits(.isHeader)
                .padding(.leading, 3).padding(.top, 13).padding(.bottom, 6)
            BotAccessChoices {
                ForEach(group) { tool in
                    Toggle(isOn: $tools.membership(tool.id)) {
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
                    BotActionRow(tool: tool, tools: $tools, asking: $asking)
                        .disabled(!all && tool.requiresAllResources)
                        .help(tool.id)
                }
            }
            .padding(3)
            .background(style.card, in: .rect(cornerRadius: 11))
            if group.contains(where: { !$0.supportsAsk }) {
                Text("Ask is unavailable for deleting a whole calendar. macOS can’t verify every event it contains.")
                    .font(.system(size: 12)).foregroundStyle(style.secondary).padding(.top, 5)
            }
        }
    }

    @ViewBuilder private var warning: some View {
        if !all, let noun = kind.botResourceNoun, kind.botTools.contains(where: \.requiresAllResources) {
            hint("Creating \(noun)s requires “All \(noun)s”.")
        } else if kind == .messages {
            hint("Choose Ask or Allow separately for Send messages.")
        } else if kind == .contacts, context.app.contactsPermissionStatus == .limited {
            hint("Only selected contacts are available. Changes need full Contacts access.")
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
            let ask = asking.intersection(tools)
            updated.permissions[kind.rawValue] = BotGrant(
                enabled: true, tools: tools, resources: scope, askTools: ask.isEmpty ? nil : ask
            )
        }
        try await context.save(updated, event: kind.title + (off ? " turned off" : " permissions updated"))
        context.dismiss()
    }
}
