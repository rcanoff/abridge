import SwiftUI

struct BotAccessTest: View {
    let context: BotContext
    @State private var botID: String
    @State private var kind: ProviderPermissionKind

    init(context: BotContext, bot: BotProfile) {
        self.context = context
        _botID = State(initialValue: bot.id)
        let initial = context.visibleApps.first { context.isEnabled($0, for: bot) }
        _kind = State(initialValue: initial ?? .reminders)
    }

    var body: some View {
        BotAccessResources(context: context, kind: kind) { resources in
            BotAccessTestForm(context: context, resources: resources, botID: $botID, kind: $kind)
        }
    }
}

/// Separate from BotAccessTest because only the content of BotAccessResources can read the catalogue state.
private struct BotAccessTestForm: View {
    let context: BotContext
    let resources: [BotResource]
    @Binding var botID: String
    @Binding var kind: ProviderPermissionKind
    @State private var toolID: String?
    @State private var resourceID: String?
    @State private var destinationID: String?
    @State private var result: Outcome?
    @Environment(\.botCatalog) private var catalog
    @Environment(\.colorScheme) private var scheme

    private struct Outcome {
        let allowed: Bool
        let asks: Bool
        let message: String
    }

    /// Everything a result depends on. A result for an earlier subject is never shown.
    private struct Subject: Equatable {
        let bot: BotProfile?
        let kind: ProviderPermissionKind
        let toolID: String?
        let resourceID: String?
        let destinationID: String?
        let resources: [BotResource]
        let catalogRevision: Int?
        let catalogReady: Bool
        let grants: OSAccessGrantSnapshot
        let experimental: Bool
        let paused: Bool
        let serverReady: Bool
        let accounts: [MailAccount]
        let unavailableMailIDs: Set<String>
    }

    private var subject: Subject {
        Subject(
            bot: bot, kind: kind, toolID: toolID, resourceID: resourceID, destinationID: destinationID,
            resources: resources, catalogRevision: catalog?.revision, catalogReady: catalog?.resources != nil,
            grants: context.grants, experimental: experimental,
            paused: context.settings.isPaused, serverReady: context.settings.canConfigureAgent,
            accounts: context.accounts, unavailableMailIDs: context.settings.serverStore.unavailableMailIDs
        )
    }

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    private var experimental: Bool {
        context.settings.appSettings.experimentalFeaturesEnabled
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

    private var item: BotResource? {
        // Chats, folders and contacts are chosen explicitly, so a missing one is never replaced by another.
        if kind.hasAgentSelection { return nil }
        if kind != .mail, tool(for: nil)?.requiresAllResources == true { return nil }
        let saved = bot?.grant(for: kind).resources
        return resources.first { $0.id == resourceID }
            ?? resources.first { saved?.contains($0.id) == true }
            ?? resources.first
    }

    private func needsDestination(_ tool: BotTool) -> Bool {
        tool.id == "notes_move_note"
    }

    var body: some View {
        let item = item
        let tool = tool(for: item)
        BotAccessSheet(
            context: context, title: "Test access",
            subtitle: "Simulate a request without opening or changing any items.",
            width: 434, cancel: "Done", action: "Run test",
            enabled: bot != nil && tool != nil && (kind != .mail || item != nil)
        ) {
            if let bot, let tool { await run(bot, tool: tool, item: item) }
        } badge: {
            BotSymbol(name: "play.fill")
        } content: {
            VStack(alignment: .leading, spacing: 14) {
                fields(item: item, tool: tool)
                outcome
            }
        }
        .onChange(of: botID) { reset() }
        .onChange(of: kind) { reset() }
        .onChange(of: subject) { result = nil }
        .onChange(of: context.visibleApps) {
            if !context.visibleApps.contains(kind) { kind = .reminders }
            reset()
        }
    }

    private func reset() {
        toolID = nil
        resourceID = nil
        destinationID = nil
        result = nil
    }

    @ViewBuilder private func fields(item: BotResource?, tool: BotTool?) -> some View {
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
                if kind.hasAgentSelection {
                    let moves = needsDestination(tool)
                    BotTargetPicker(title: moves ? "From \(noun)" : noun.capitalized, noun: noun,
                                    resources: resources, selection: $resourceID)
                    if moves {
                        BotTargetPicker(title: "To \(noun)", noun: noun,
                                        resources: resources, selection: $destinationID)
                    }
                    BotCatalogStatus()
                } else if let item {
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
                Label(result.asks ? "Needs approval" : result.allowed ? "Allowed" : "Blocked",
                      systemImage: result.asks ? "hand.raised" : result.allowed ? "checkmark" : "nosign")
                    .foregroundStyle(result.asks ? style.orange : result.allowed ? style.green : style.red)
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
        .background(result.map {
            $0.asks ? style.warningBackground : $0.allowed ? Color.green.opacity(0.12) : Color.red.opacity(0.11)
        } ?? style.card, in: .rect(cornerRadius: 12))
    }

    private func run(_ bot: BotProfile, tool: BotTool, item: BotResource?) async {
        let started = subject
        result = nil
        let grant = bot.grant(for: kind)
        var reason = blockedReason(bot, tool: tool, item: item)
        let required = if kind == .mail, let item { grant.mailAccountAsk?[item.id] } else { grant.askTools }
        var asks = required?.contains(tool.id) == true
        if reason == nil, kind.hasAgentSelection {
            var targets: [String?] = []
            if !tool.requiresAllResources { targets.append(resourceID) }
            if needsDestination(tool) { targets.append(destinationID) }
            let check = BotResourceCheck(bot: bot, kind: kind, tool: tool, targets: targets,
                                         visible: catalog?.resources, grants: context.grants,
                                         experimental: experimental)
            guard let checked = await check.outcome(while: { subject == started }) else { return }
            reason = check.issue(checked)
            asks = checked == .asks
        }
        let place = item.map { " in \($0.title)" } ?? ""
        let success = asks
            ? "\(bot.name) can request “\(tool.title)”\(place), but you must approve it on this Mac each time."
            : "\(bot.name) can use “\(tool.title)”\(place)."
        result = Outcome(allowed: reason == nil, asks: reason == nil && asks,
                         message: reason ?? success + " Nothing was changed.")
        // Activity never names the chat, folder, contact or other item.
        context.record(bot, event: reason != nil ? "Test blocked" : asks ? "Test needs approval" : "Test allowed",
                       detail: "\(kind.title) · \(tool.title)")
    }

    private func blockedReason(_ bot: BotProfile, tool: BotTool, item: BotResource?) -> String? {
        guard bot.token != nil else { return "This agent’s token has been revoked." }
        if context.settings.isPaused { return "The server is paused for every agent." }
        guard context.settings.canConfigureAgent else { return "The server is not running on the configured port." }
        let grant = bot.grant(for: kind)
        guard context.isEnabled(kind, for: bot) else { return "\(kind.title) is off for \(bot.name)." }
        if kind == .mail {
            return BotAccessHint.mailIssue(for: bot, tool: tool, item: item, context: context)
        }
        // Selected access never keeps these tools, so the generic denial would hide the real reason.
        if let noun = kind.botResourceNoun, tool.requiresAllResources, grant.resources != nil {
            return "“\(tool.title)” requires “All \(noun)s”."
        }
        guard grant.tools.contains(tool.id)
        else { return "\(bot.name) doesn’t have permission to use “\(tool.title)”." }
        if let reason = resourceIssue(tool, item: item, grant: grant, botName: bot.name) { return reason }
        // BotResourceCheck makes the final decision for exact chats, folders and contacts.
        if kind.hasAgentSelection { return nil }
        let access = BotPolicy.access(for: bot, grants: context.grants, experimental: experimental, accounts: [])
        return access?.toolNames.contains(tool.id) == true ? nil : "This tool is unavailable to \(bot.name)."
    }

    private func resourceIssue(_ tool: BotTool, item: BotResource?, grant: BotGrant, botName: String) -> String? {
        if let noun = kind.botResourceNoun, let scope = grant.resources {
            if scope.isEmpty { return "No \(noun)s are shared with \(botName)." }
            if let item, !scope.contains(item.id) { return "The \(item.title) \(noun) isn’t shared with \(botName)." }
        }
        if let gate = BotAccessHint.missing(for: kind, tools: [tool], context: context).first {
            return "ABridge needs \(gate.title) on this Mac."
        }
        if let noun = kind.botResourceNoun, !kind.hasAgentSelection, !tool.requiresAllResources, item == nil {
            return "No \(noun)s are available to test."
        }
        return nil
    }
}

/// A searchable choice of one exact item. Contacts and chats can run to thousands.
private struct BotTargetPicker: View {
    let title: String
    let noun: String
    let resources: [BotResource]
    @Binding var selection: String?
    @State private var choosing = false
    @State private var query = ""
    @Environment(\.agentCatalogReady) private var ready
    @Environment(\.colorScheme) private var scheme

    private var value: String {
        guard ready else { return "\(noun.capitalized)s aren’t loaded" }
        if let selection {
            return resources.first { $0.id == selection }?.title ?? "Unavailable \(noun)"
        }
        return resources.isEmpty ? "No \(noun)s available" : "Choose a \(noun)"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title).font(.system(size: 12.7, weight: .semibold)).accessibilityHidden(true)
            Button(action: open) {
                HStack {
                    Text(value).lineLimit(1)
                    Spacer()
                    Image(systemName: "chevron.down").font(.system(size: 10, weight: .semibold))
                }
                .font(.system(size: 14))
                .padding(.horizontal, 12).frame(height: 37)
                .overlay { RoundedRectangle(cornerRadius: 8).strokeBorder(BotStyle(scheme: scheme).border) }
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .disabled(!ready || resources.isEmpty)
            .help(value)
            .accessibilityLabel(title).accessibilityValue(value)
            .popover(isPresented: $choosing, arrowEdge: .bottom) { choices }
        }
    }

    private var choices: some View {
        let matches = query.isEmpty ? resources : resources.filter { $0.title.localizedStandardContains(query) }
        return VStack(alignment: .leading, spacing: 8) {
            TextField("Search \(noun)s", text: $query).textFieldStyle(.roundedBorder)
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if matches.isEmpty {
                        Text("No matches.").foregroundStyle(BotStyle(scheme: scheme).secondary).padding(6)
                    }
                    ForEach(matches) { option in
                        Button { choose(option) } label: {
                            HStack {
                                Text(option.title).lineLimit(2)
                                Spacer()
                                if option.id == selection {
                                    Image(systemName: "checkmark").accessibilityHidden(true)
                                }
                            }
                            .padding(6)
                            .contentShape(.rect)
                        }
                        .buttonStyle(.plain)
                        .help(option.title)
                        .accessibilityAddTraits(option.id == selection ? .isSelected : [])
                    }
                }
            }
        }
        .font(.system(size: 13))
        .padding(12)
        .frame(width: 360, height: 300)
    }

    private func open() {
        query = ""
        choosing = true
    }

    private func choose(_ option: BotResource) {
        selection = option.id
        choosing = false
    }
}
