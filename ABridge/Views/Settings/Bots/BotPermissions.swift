import SwiftUI

struct BotPermissions: View {
    let context: BotContext
    let bot: BotProfile
    @Environment(\.colorScheme) private var scheme

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    private var server: ServerStore {
        context.settings.serverStore
    }

    var body: some View {
        let apps = context.visibleApps
        let enabled = apps.count { context.isEnabled($0, for: bot) }
        let usable = Self.usableTools(for: bot, context: context)
        VStack(alignment: .leading, spacing: 0) {
            if bot.token == nil || server.runState != .running { notice }
            HStack(spacing: 7) {
                Text("Apps").font(.system(size: 14, weight: .medium)).offset(y: 1)
                Text("· \(enabled) enabled").font(.system(size: 12.6)).foregroundStyle(style.secondary).offset(y: 1)
                    .padding(.leading, -3)
                Spacer()
                preset(readOnly: true)
                preset(readOnly: false)
            }
            .padding(.horizontal, 9).padding(.top, 18).padding(.bottom, 8)
            VStack(spacing: 0) {
                ForEach(apps) { kind in
                    BotPermissionRow(context: context, bot: bot, kind: kind, usable: usable)
                        .overlay(alignment: .top) {
                            if kind != apps.first {
                                Rectangle().fill(style.separator).frame(height: 1).padding(.horizontal, 14)
                            }
                        }
                }
            }
            .background(style.card).clipShape(.rect(cornerRadius: 14, style: .circular))
            Text("Select an app to choose its tools. Turning it off keeps this agent’s choices.")
                .font(.system(size: 12.3)).tracking(-0.06).foregroundStyle(style.secondary)
                .padding(.horizontal, 9).padding(.top, 10)
        }
    }

    /// What macOS lets the agent use now. Empty unless a Messages, Notes or Contacts row needs it.
    static func usableTools(for bot: BotProfile, context: BotContext) -> Set<String> {
        let needed = context.visibleApps.contains { kind in
            kind.hasAgentSelection && context.isEnabled(kind, for: bot)
                && BotAccessHint.text(for: kind, grant: bot.grant(for: kind), context: context) != nil
        }
        guard needed else { return [] }
        let access = BotPolicy.access(
            for: bot, grants: context.grants,
            experimental: context.settings.appSettings.experimentalFeaturesEnabled, accounts: []
        )
        return Set(access?.toolNames ?? [])
    }

    static func blockedSummary(
        for kind: ProviderPermissionKind, grant: BotGrant, hint: String, usable: Set<String>
    ) -> String {
        let count = grant.tools.intersection(usable).count
        let tools = count == 0 ? "No tools" : count == 1 ? "1 tool" : "\(count) tools"
        return "\(tools) available · \(sharedSummary(for: kind, grant: grant)) · Needs \(hint)"
    }

    /// Counts saved selections, which may include items that are no longer available.
    static func sharedSummary(for kind: ProviderPermissionKind, grant: BotGrant) -> String {
        let noun = kind.botResourceNoun ?? "item"
        let count = grant.resources?.count ?? 0
        return switch BotResourceScope(grant) {
        case .noAccess: "No access"
        case .selected: "\(count) \(noun)\(count == 1 ? "" : "s")"
        case .all: "All \(noun)s"
        }
    }

    private func preset(readOnly: Bool) -> some View {
        Button { context.workspace.dialog = .preset(readOnly: readOnly) } label: {
            HStack(spacing: 6) {
                Image(systemName: readOnly ? "checkmark.shield" : "checklist").font(.system(size: 12)).frame(width: 14)
                Text(readOnly ? "Read-only…" : "Full access…").lineLimit(1).fixedSize()
            }
            .fixedSize()
            .frame(width: readOnly ? 90 : 95)
        }
        .buttonStyle(BotButtonStyle(compact: true))
    }

    private var notice: some View {
        HStack(spacing: 10) {
            if bot.token == nil {
                Image(systemName: "nosign")
                Text("Access revoked. Your choices are saved, but this agent can’t connect.")
                Spacer()
                Button("Issue token…") { context.workspace.dialog = .confirm(.issue) }
            } else {
                Image(systemName: "server.rack")
                Text(server.lastError ?? (context.settings.isPaused
                        ? "The server is paused for all agents." : "Start the server to connect your agents."))
                Spacer()
                Button(context.settings.serverActionTitle) { context.resume() }.disabled(server.isStarting)
            }
        }
        .buttonStyle(.link).font(.system(size: 12.7)).foregroundStyle(style.orange)
        .padding(12).background(style.orange.opacity(0.1), in: .rect(cornerRadius: 12)).padding(.top, 16)
    }
}

private struct BotPermissionRow: View {
    let context: BotContext
    let bot: BotProfile
    let kind: ProviderPermissionKind
    let usable: Set<String>
    @Environment(\.colorScheme) private var scheme
    @State private var hovered = false

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    private var grant: BotGrant {
        bot.grant(for: kind)
    }

    var body: some View {
        let enabled = context.isEnabled(kind, for: bot)
        let hint = BotAccessHint.text(for: kind, grant: grant, context: context)
        let blocked = enabled && hint != nil
        let subtitle = subtitleText(enabled: enabled, hint: hint)
        HStack(spacing: 2) {
            Button { context.workspace.dialog = .editor(kind) } label: {
                HStack(spacing: 13) {
                    ProviderLogo(kind: kind, size: 29)
                    VStack(alignment: .leading, spacing: 3) {
                        Text(kind.title).font(.system(size: 13.7, weight: .medium)).lineLimit(1).offset(y: -1)
                        Text(subtitle).font(.system(size: 12.6)).tracking(-0.1)
                            .foregroundStyle(blocked ? style.orange : style.secondary)
                            .lineLimit(blocked && kind.hasAgentSelection ? nil : 1)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    if let hint, !enabled {
                        HStack(spacing: 5) {
                            Image(systemName: "lock").font(.system(size: 10))
                            Text(hint).font(.system(size: 11.6))
                        }
                        .lineLimit(1).foregroundStyle(style.secondary)
                    }
                    Image(systemName: "chevron.right").font(.system(size: 10, weight: .medium))
                        .foregroundStyle(style.chevron).frame(width: 14)
                }
                .padding(.leading, 14).padding(.trailing, 10).padding(.vertical, 8).frame(minHeight: 56)
                .contentShape(.rect)
            }
            .buttonStyle(.plain).onHover { hovered = $0 }
            .accessibilityLabel("Edit \(kind.title) permissions").accessibilityValue(subtitle)
            Toggle(kind.title, isOn: Binding(get: { enabled }, set: { _ in context.toggle(kind, for: bot) }))
                .labelsHidden().toggleStyle(BotSwitchStyle()).disabled(context.settings.serverStore.isStarting)
        }
        .padding(.trailing, 13).background(hovered ? style.hover : .clear)
    }

    private func subtitleText(enabled: Bool, hint: String?) -> String {
        guard enabled, let hint else { return summary(enabled: enabled) }
        guard kind.hasAgentSelection else { return "Needs " + hint }
        return BotPermissions.blockedSummary(for: kind, grant: grant, hint: hint, usable: usable)
    }

    private var rights: String {
        let all = kind.botTools
        let selected = all.filter { grant.tools.contains($0.id) }
        return if let asking = grant.askTools {
            selected.count == 1 ? "\(selected[0].title) (Ask)" : "\(selected.count) tools · \(asking.count) ask"
        } else if selected.count == 1, let tool = selected.first {
            tool.title
        } else if selected.count == all.count, all.contains(where: { !$0.isReadOnly }) {
            "Full access"
        } else if selected == all.filter(\.isReadOnly) {
            "Read-only"
        } else {
            "\(selected.count) tools"
        }
    }

    private func summary(enabled: Bool) -> String {
        if kind.hasAgentSelection {
            let shared = BotPermissions.sharedSummary(for: kind, grant: grant)
            if BotResourceScope(grant) == .noAccess { return shared }
            return "\(enabled ? rights : "Off") · \(shared)"
        }
        guard enabled else { return "Off" }
        if kind == .mail { return BotMailSummary.text(for: bot, accounts: context.accounts) }
        let noun: String
        switch kind {
        case .reminders: noun = "list"
        case .calendarsAndEvents: noun = "calendar"
        default: return rights
        }
        guard let ids = grant.resources else { return "\(rights) · All \(noun)s" }
        if ids.count == 1, let id = ids.first {
            let resources = BotPolicy.resources(for: kind, calendars: context.calendars, accounts: context.accounts)
            guard let item = resources.first(where: { $0.id == id })
            else { return "\(rights) · \(noun.capitalized) unavailable" }
            return "\(rights) · \(item.title) \(noun)"
        }
        return "\(rights) · \(ids.count) \(noun)s"
    }
}

private struct BotSwitchStyle: ToggleStyle {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeBody(configuration: Configuration) -> some View {
        let colors = BotStyle(scheme: scheme)
        Button { configuration.isOn.toggle() } label: {
            Capsule().fill(.white).frame(width: 25, height: 18)
                .shadow(color: .black.opacity(0.14), radius: 2, y: 1)
                .frame(width: 38, alignment: configuration.isOn ? .trailing : .leading)
                .padding(2).background(configuration.isOn ? colors.accent : colors.off, in: .capsule)
                .animation(reduceMotion ? nil : .easeInOut(duration: 0.16), value: configuration.isOn)
                .padding(.leading, 4).padding(.trailing, 1).frame(height: 56).contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityRepresentation { Toggle(isOn: configuration.$isOn) { configuration.label }.toggleStyle(.switch) }
    }
}
