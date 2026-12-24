import SwiftUI

struct BotDetail: View {
    let context: BotContext
    let bot: BotProfile
    @Environment(\.colorScheme) private var scheme

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    private var workspace: BotWorkspace {
        context.workspace
    }

    private var running: Bool {
        context.settings.serverStore.runState == .running
    }

    /// Only a real tunnel record has a tunnel status. A paired computer takes precedence over a pending key removal.
    private var connection: DotConnectionState? {
        let settings = context.settings
        guard settings.appSettings.experimentalFeaturesEnabled, settings.bots.device(for: bot.id) == nil,
              settings.tunnels.record(for: bot.id) != nil || settings.tunnels.isRemoving(bot.id) else { return nil }
        return DotConnectionState(context: context, bot: bot)
    }

    var body: some View {
        VStack(spacing: 0) {
            header.padding(.horizontal, 28).padding(.top, 25).padding(.bottom, 19)
            tabs.padding(.bottom, 3)
            ScrollView {
                Group {
                    switch workspace.tab {
                    case .connection: AgentConnections(context: context, bot: bot)
                    case .permissions: BotPermissions(context: context, bot: bot)
                    case .token: BotTokenView(context: context, bot: bot)
                    case .activity: BotActivityView(context: context, bot: bot)
                    }
                }
                .padding(.horizontal, 28).padding(.bottom, 23)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .scrollBounceBehavior(.basedOnSize)
            .id(workspace.tab)
        }
    }

    private var header: some View {
        HStack(spacing: 14) {
            BotAvatar(bot: bot, size: 49)
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text(bot.name).font(.system(size: 23, weight: .bold)).tracking(-0.75)
                        .lineLimit(1).help(bot.name)
                    Button { workspace.dialog = .rename } label: {
                        Image(systemName: "pencil").font(.system(size: 13))
                            .frame(width: 25, height: 25).contentShape(.rect)
                    }
                    .foregroundStyle(style.secondary).buttonStyle(.plain).help("Rename agent")
                    .accessibilityLabel("Rename agent")
                }
                .frame(height: 28)
                HStack(spacing: 6) {
                    BotPoint(active: connection.map { $0 == .connected } ?? running, revoked: bot.token == nil)
                    Text(status)
                    Text("·")
                    TimelineView(.periodic(from: .now, by: 60)) { timeline in
                        Text(lastUse(relativeTo: timeline.date))
                    }
                }
                .font(.system(size: 12.5)).tracking(-0.1).foregroundStyle(style.secondary).lineLimit(1)
                .frame(height: 18)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 10) {
                Button { workspace.dialog = .test } label: {
                    HStack(spacing: 7) {
                        Image(systemName: "play").font(.system(size: 11))
                        Text("Test access").font(.system(size: 13, weight: .semibold))
                    }
                    .frame(width: 117, height: 32).contentShape(.capsule)
                }
                .buttonStyle(.plain).background(style.raised, in: .capsule)
                .shadow(color: .black.opacity(0.13), radius: 1.5, y: 1)
                actions
            }
            .fixedSize()
        }
    }

    private var actions: some View {
        Menu {
            Button("Rename…", systemImage: "pencil") { workspace.dialog = .rename }
            Button("Duplicate…", systemImage: "doc.on.doc") { workspace.dialog = .duplicate }
            if context.settings.appSettings.experimentalFeaturesEnabled,
               let record = context.settings.tunnels.record(for: bot.id)
            {
                Divider()
                if record.mode != .draft {
                    Button("Replace OpenAI key…", systemImage: "key") { context.setUpTunnel(.replace, for: bot) }
                        .disabled(!context.canSetUpTunnel(.replace, for: bot))
                }
                Button("Disconnect tunnel…", systemImage: "link.badge.minus") {
                    workspace.dialog = .disconnectTunnel
                }
            }
            Divider()
            Button("Clear permissions…", systemImage: "shield") { workspace.dialog = .confirm(.clear) }
            if bot.token == nil {
                Button("Issue new token…", systemImage: "key") { workspace.dialog = .confirm(.issue) }
            } else {
                Button("Revoke access…", systemImage: "nosign", role: .destructive) {
                    workspace.dialog = .confirm(.revoke)
                }
            }
            Divider()
            Button("Delete agent…", systemImage: "trash", role: .destructive) {
                workspace.dialog = .deleteBot(bot)
            }
        } label: {
            Image(systemName: "ellipsis").font(.system(size: 14, weight: .semibold))
                .frame(width: 32, height: 32).contentShape(.circle)
        }
        .menuStyle(.button).menuIndicator(.hidden).buttonStyle(.plain)
        .frame(width: 32, height: 32).background(style.raised, in: .circle)
        .shadow(color: .black.opacity(0.13), radius: 1.5, y: 1)
        .accessibilityLabel("Agent actions").help("Agent actions")
    }

    private var status: String {
        if let connection { return connection.label }
        if bot.token == nil { return "Revoked" }
        if context.settings.isPaused { return "Paused" }
        return running ? "Active" : "Offline"
    }

    private func lastUse(relativeTo now: Date) -> String {
        let handshake = context.settings.serverStore.clients.last { $0.botId == bot.id }
        let connected = handshake.flatMap { ActivityTime.date($0.timestampUtc) }
        let last = workspace.activity.lastUse(of: bot.id)
        guard let date = [last, connected].compactMap(\.self).max() else { return "Never used" }
        return "Last used " + BotTime.ago(date, now: now).lowercased()
    }

    private var tabs: some View {
        HStack(spacing: 2) {
            ForEach(BotTab.allCases, id: \.self) { tab in
                let selected = workspace.tab == tab
                Button { workspace.tab = tab } label: {
                    Text(tab.rawValue).font(.system(size: 12.8, weight: selected ? .semibold : .regular)).tracking(-0.1)
                        .offset(y: -1)
                        .frame(maxWidth: .infinity).frame(height: 27)
                        .background {
                            if selected {
                                RoundedRectangle(cornerRadius: 7).fill(style.raised)
                                    .shadow(color: .black.opacity(0.17), radius: 1.5, y: 1)
                            }
                        }
                        .contentShape(.rect)
                }
                .buttonStyle(.plain).accessibilityAddTraits(selected ? .isSelected : [])
            }
        }
        .padding(3).frame(width: 476)
        .background(style.segment, in: .rect(cornerRadius: 10))
        .accessibilityElement(children: .contain).accessibilityLabel("Agent settings")
    }
}

enum BotTime {
    static func ago(_ date: Date, now: Date = .now) -> String {
        let minutes = Int(now.timeIntervalSince(date) / 60)
        return switch minutes {
        case ...0: "Just now"
        case 1 ..< 60: "\(minutes) min ago"
        case 60 ..< 1440: "\(minutes / 60) hr ago"
        case 1440 ..< 2880: "Yesterday"
        default: "\(minutes / 1440) days ago"
        }
    }
}
