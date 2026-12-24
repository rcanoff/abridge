import SwiftUI

struct BotAccessTest: View {
    let context: BotContext
    @State private var botID: String
    @State private var kind: ProviderPermissionKind
    @State private var toolID: String?
    @State private var resourceID: String?
    @State private var result: Outcome?
    @Environment(\.colorScheme) private var scheme

    init(context: BotContext, bot: BotProfile) {
        self.context = context
        _botID = State(initialValue: bot.id)
        let initial = context.visibleApps.first { bot.grant(for: $0).enabled }
        _kind = State(initialValue: initial ?? .reminders)
    }

    private struct Outcome {
        let allowed: Bool
        let message: String
    }

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    private var bot: BotProfile? {
        context.settings.bots.profiles.first { $0.id == botID }
    }

    private func tool(for item: BotResource?) -> BotTool? {
        let saved = if kind == .mail, let item { bot?.mailTools[item.id] } else { bot?.grant(for: kind).tools }
        return kind.botTools.first { $0.id == toolID }
            ?? kind.botTools.first { saved?.contains($0.id) == true }
            ?? kind.botTools.first
    }

    private func resource(in resources: [BotResource]) -> BotResource? {
        if kind != .mail, tool(for: nil)?.requiresAllResources == true { return nil }
        let saved = bot?.grant(for: kind).resources
        return resources.first { $0.id == resourceID }
            ?? resources.first { saved?.contains($0.id) == true }
            ?? resources.first
    }

    var body: some View {
        BotAccessResources(context: context, kind: kind) { resources in
            let item = resource(in: resources)
            let tool = tool(for: item)
            BotAccessSheet(
                context: context, title: "Test access",
                subtitle: "Simulate a request without reading or changing any data.",
                width: 434, cancel: "Done", action: "Run test",
                enabled: bot != nil && tool != nil && (kind != .mail || item != nil)
            ) {
                if let bot, let tool { run(bot, tool: tool, item: item) }
            } badge: {
                BotSymbol(name: "play.fill")
            } content: {
                VStack(alignment: .leading, spacing: 14) {
                    fields(resources: resources, item: item, tool: tool)
                    outcome
                }
            }
            .onChange(of: item) { result = nil }
        }
        .onChange(of: botID) { reset() }
        .onChange(of: kind) { reset() }
        .onChange(of: toolID) { result = nil }
        .onChange(of: bot) { result = nil }
        .onChange(of: context.grants) { result = nil }
        .onChange(of: context.settings.canConfigureAgent) { result = nil }
        .onChange(of: context.visibleApps) {
            if !context.visibleApps.contains(kind) { kind = .reminders }
            reset()
        }
        .onChange(of: context.accounts) { result = nil }
        .onChange(of: context.settings.serverStore.unavailableMailIDs) { result = nil }
    }

    private func reset() {
        toolID = nil
        resourceID = nil
        result = nil
    }

    @ViewBuilder private func fields(resources: [BotResource], item: BotResource?, tool: BotTool?) -> some View {
        BotPicker(title: "Agent", value: bot?.name ?? "", selection: $botID) {
            ForEach(context.settings.bots.profiles) { profile in Text(profile.name).tag(profile.id) }
        }
        BotPicker(title: "App", value: kind.title, selection: $kind) {
            ForEach(context.visibleApps) { app in Text(app.title).tag(app) }
        }
        if let tool {
            BotPicker(title: "Tool", value: tool.title, selection: Binding(get: { tool.id }, set: { toolID = $0 })) {
                ForEach(kind.botTools) { option in Text(option.title).tag(option.id) }
            }
            if let noun = kind.botResourceNoun, !tool.requiresAllResources {
                if let item {
                    BotPicker(title: noun.capitalized, value: item.title,
                              selection: Binding(get: { item.id }, set: {
                                  if kind == .mail { toolID = tool.id }
                                  resourceID = $0
                              })) {
                        ForEach(resources) { option in Text(option.title).tag(option.id) }
                    }
                } else {
                    Text("No \(noun)s available.").foregroundStyle(style.secondary)
                }
            }
        }
    }

    private var outcome: some View {
        VStack(alignment: .leading, spacing: 4) {
            if let result {
                Label(result.allowed ? "Allowed" : "Blocked", systemImage: result.allowed ? "checkmark" : "nosign")
                    .foregroundStyle(result.allowed ? style.green : style.red)
                    .fontWeight(.semibold)
                Text(result.message)
            } else {
                Text("Run the test to see whether this request is allowed.")
            }
        }
        .accessibilityElement(children: .combine)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 14)
        .padding(.vertical, 13)
        .background(result.map { $0.allowed ? Color.green.opacity(0.12) : Color.red.opacity(0.11) } ?? style.card,
                    in: .rect(cornerRadius: 12))
    }

    private func run(_ bot: BotProfile, tool: BotTool, item: BotResource?) {
        let reason = blockedReason(bot, tool: tool, item: item)
        let place = item.map { " in \($0.title)" } ?? ""
        let success = "\(bot.name) can use “\(tool.title)”\(place). Nothing was changed."
        result = Outcome(allowed: reason == nil, message: reason ?? success)
        context.record(bot, event: reason == nil ? "Test allowed" : "Test blocked",
                       detail: "\(kind.title) · \(tool.title)" + (item.map { " · \($0.title)" } ?? ""))
    }

    private func blockedReason(_ bot: BotProfile, tool: BotTool, item: BotResource?) -> String? {
        guard bot.token != nil else { return "This agent’s token has been revoked." }
        if context.settings.isPaused { return "The server is paused for every agent." }
        guard context.settings.canConfigureAgent else { return "The server is not running on the configured port." }
        let grant = bot.grant(for: kind)
        guard grant.enabled else { return "\(kind.title) is off for \(bot.name)." }
        if kind == .mail {
            return BotAccessHint.mailIssue(for: bot, tool: tool, item: item, context: context)
        }
        guard grant.tools.contains(tool.id)
        else { return "\(bot.name) doesn’t have permission to use “\(tool.title)”." }
        if let reason = resourceIssue(tool, item: item, grant: grant, botName: bot.name) { return reason }
        let access = BotPolicy.access(
            for: bot, grants: context.grants, experimental: context.settings.appSettings.experimentalFeaturesEnabled,
            accounts: []
        )
        return access?.toolNames.contains(tool.id) == true ? nil : "This tool is unavailable to \(bot.name)."
    }

    private func resourceIssue(_ tool: BotTool, item: BotResource?, grant: BotGrant, botName: String) -> String? {
        if let noun = kind.botResourceNoun, let scope = grant.resources {
            if tool.requiresAllResources { return "Creating \(noun)s requires “All \(noun)s”." }
            if let item, !scope.contains(item.id) { return "The \(item.title) \(noun) isn’t shared with \(botName)." }
        }
        if let gate = BotAccessHint.missing(for: kind, tools: [tool], context: context).first {
            return "ABridge needs \(gate.title) on this Mac."
        }
        if let noun = kind.botResourceNoun, !tool.requiresAllResources, item == nil {
            return "No \(noun)s are available to test."
        }
        return nil
    }
}
