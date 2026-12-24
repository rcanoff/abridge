import SwiftUI

struct BotSidebar: View {
    let context: BotContext
    @Environment(\.colorScheme) private var scheme
    @State private var brandHover = false

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    private var settings: SettingsStore {
        context.settings
    }

    private var server: ServerStore {
        settings.serverStore
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            preferences
                .padding(.top, 56).padding(.bottom, 24)
            navigation("macOS Access", icon: "checkmark.shield", tab: .permissions)
            navigation(SettingsTab.mail.title, icon: "envelope", tab: .mail).padding(.top, 1)
            navigation("All Activity", icon: "waveform.path.ecg", tab: .activity).padding(.top, 1)
            Rectangle().fill(style.separator).frame(height: 1)
                .padding(.horizontal, 6).padding(.top, 15).padding(.bottom, 14)
            Text(SettingsTab.overview.title).foregroundStyle(style.secondary)
                .font(.system(size: 12, weight: .semibold)).padding(.leading, 11)
                .frame(height: 17).padding(.bottom, 8)
            ScrollViewReader { reader in
                ScrollView {
                    VStack(spacing: 1) {
                        ForEach(context.profiles) { bot in
                            sidebarBot(bot).id(bot.id)
                        }
                        let adding = context.workspace.adding && settings.selectedTab == .overview
                        Button(action: context.addBot) {
                            HStack(spacing: 10) {
                                Image(systemName: "plus").font(.system(size: 16)).frame(width: 23)
                                Text("Add Agent")
                            }
                            .foregroundStyle(adding ? .white : style.link)
                            .padding(.leading, 13)
                        }
                        .buttonStyle(SidebarStyle(selected: adding))
                        .accessibilityAddTraits(adding ? .isSelected : [])
                        .padding(.top, 4)
                        .disabled(settings.bots.loadError != nil)
                    }
                }
                .scrollBounceBehavior(.basedOnSize)
                .onChange(of: context.workspace.selectedID) { _, id in
                    if let id { reader.scrollTo(id) }
                }
            }
            serverFooter
        }
        .padding(.horizontal, 12)
        .frame(width: 223)
        .background(style.sidebar)
        .padding(.trailing, 1)
        .background(style.separator)
    }

    private var preferences: some View {
        Menu {
            Button("General…", systemImage: "gearshape") { settings.selectedTab = .general }
                .keyboardShortcut(",")
            Button("MCP Server…", systemImage: "server.rack") { settings.selectedTab = .mcp }
            Button("Diagnostics…", systemImage: "waveform.path.ecg") { context.workspace.showingDiagnostics = true }
        } label: {
            HStack(spacing: 11) {
                BridgeLogo(size: 39).scaleEffect(1.23)
                VStack(alignment: .leading, spacing: 3) {
                    Text("ABridge").font(.system(size: 15, weight: .semibold)).tracking(-0.2)
                    Text("Settings").font(.system(size: 12)).foregroundStyle(style.secondary)
                }
                .offset(y: -2)
                Spacer()
                Image(systemName: "gearshape").opacity(brandHover ? 1 : 0)
            }
            .padding(.horizontal, 9)
            .contentShape(.rect)
            .accessibilityElement(children: .combine)
        }
        .menuIndicator(.hidden).menuStyle(.button).buttonStyle(.plain)
        .fixedSize(horizontal: false, vertical: true)
        .frame(height: 39)
        .onHover { brandHover = $0 }
        .help("General, MCP server and diagnostics")
        .accessibilityLabel("ABridge settings")
    }

    private func navigation(_ title: String, icon: String, tab: SettingsTab) -> some View {
        let active = settings.selectedTab == tab
        return Button { settings.selectedTab = tab } label: {
            HStack(spacing: 10) {
                Image(systemName: icon).font(.system(size: 16)).frame(width: 20)
                    .foregroundStyle(active ? .white : style.link)
                Text(title)
            }
            .padding(.leading, 10)
        }
        .buttonStyle(SidebarStyle(selected: active))
        .accessibilityAddTraits(active ? .isSelected : [])
    }

    private func sidebarBot(_ bot: BotProfile) -> some View {
        let active = settings.selectedTab == .overview && !context.workspace.adding && context.selected?.id == bot.id
        return Button { context.choose(bot) } label: {
            HStack(spacing: 10) {
                BotAvatar(bot: bot, size: 27)
                Text(bot.name).lineLimit(1)
                Spacer(minLength: 0)
                if bot.token == nil {
                    Image(systemName: "nosign").accessibilityLabel("Revoked")
                } else if context.visibleApps.contains(where: { kind in
                    let grant = bot.grant(for: kind)
                    return grant.enabled && BotAccessHint.text(for: kind, grant: grant, context: context) != nil
                }) {
                    Image(systemName: "exclamationmark.triangle").foregroundStyle(active ? .white : style.orange)
                        .help("Needs access")
                }
            }
            .padding(.horizontal, 9)
        }
        .buttonStyle(SidebarStyle(selected: active, height: 43))
        .accessibilityAddTraits(active ? .isSelected : [])
    }

    private var serverFooter: some View {
        let running = server.runState == .running
        return HStack(spacing: 4) {
            Button { settings.selectedTab = .mcp } label: {
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 5) {
                        BotPoint(active: running, revoked: server.lastError != nil)
                        Text(serverTitle).font(.system(size: 12.6, weight: .semibold))
                    }
                    Text("\(server.host):\(String(settings.appSettings.mcpPort))")
                        .font(.system(size: 11.5)).monospacedDigit().foregroundStyle(style.secondary)
                        .padding(.leading, 14)
                }
                .frame(maxWidth: .infinity, alignment: .leading).contentShape(.rect)
            }
            .help("MCP Server settings")
            Button { context.resume() } label: {
                Image(systemName: running ? "pause.fill" : "play.fill").font(.system(size: 11))
                    .frame(width: 32, height: 32).background(style.hover, in: .circle)
            }
            .disabled(server.isStarting)
            .help(settings.serverActionTitle + " server")
            .accessibilityLabel(settings.serverActionTitle + " server")
        }
        .buttonStyle(.plain)
        .padding(.horizontal, 8).padding(.bottom, 3).frame(height: 69)
        .overlay(alignment: .top) { Rectangle().fill(style.separator).frame(height: 1) }
    }

    private var serverTitle: String {
        if settings.isPaused { return "Server paused" }
        return switch server.runState {
        case .running: "Server running"
        case .stopped: "Server stopped"
        case .starting: "Starting server…"
        case .error: "Server error"
        }
    }
}

private struct SidebarStyle: ButtonStyle {
    var selected = false
    var height: CGFloat = 37
    @State private var hovered = false
    @Environment(\.colorScheme) private var scheme

    func makeBody(configuration: Configuration) -> some View {
        let style = BotStyle(scheme: scheme)
        configuration.label
            .font(.system(size: 13.8, weight: selected ? .semibold : .regular))
            .offset(y: -1)
            .frame(maxWidth: .infinity, alignment: .leading).frame(height: height)
            .foregroundStyle(selected ? .white : style.text)
            .background(selected ? style.accent : hovered ? style.hover : .clear, in: .rect(cornerRadius: 10))
            .contentShape(.rect)
            .onHover { hovered = $0 }
            .opacity(configuration.isPressed ? 0.72 : 1)
    }
}
