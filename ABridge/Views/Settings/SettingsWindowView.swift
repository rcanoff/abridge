import AppKit
import SwiftUI

struct SettingsWindowView: View {
    @Bindable var settingsStore: SettingsStore
    @Bindable var workspace: BotWorkspace
    @Bindable var serverStore: ServerStore
    @Bindable var appStore: AppStore
    let calendarSharingStore: CalendarSharingStore
    let mailAccountsStore: MailAccountsStore
    let presentationStore: AppPresentationStore
    let updaterService: SparkleUpdaterService
    @Binding var setup: SetupProgress?

    @Environment(\.colorScheme) private var scheme

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    private var context: BotContext {
        BotContext(settings: settingsStore, app: appStore, calendars: calendarSharingStore, workspace: workspace)
    }

    var body: some View {
        ZStack {
            Group {
                if let setup, !workspace.adding, workspace.tunnelSetup == nil, workspace.remoteReturn == nil {
                    SetupGuide(context: context, step: setup, move: moveSetup)
                } else {
                    HStack(spacing: 0) {
                        BotSidebar(context: context)
                        VStack(spacing: 0) {
                            detail.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                            if let bot = context.returningAgent,
                               settingsStore.selectedTab == .permissions || settingsStore.selectedTab == .mcp
                            {
                                returnFooter(bot)
                            }
                        }
                        .onChange(of: context.returningAgent?.id) { _, id in
                            if id == nil { workspace.remoteReturn = nil }
                        }
                    }
                }
            }
            .background(style.panel)
            .disabled(workspace.dialog != nil)
            .accessibilityHidden(workspace.dialog != nil)
            .blur(radius: workspace.dialog == nil ? 0 : 2.5)
            if let dialog = workspace.dialog {
                GeometryReader { window in
                    Color(red: 0.08, green: 0.125, blue: 0.19).opacity(0.24)
                        .overlay {
                            let shape = RoundedRectangle(cornerRadius: 21, style: .circular)
                            modal(dialog)
                                .background(style.panel)
                                .clipShape(shape)
                                .overlay { shape.strokeBorder(.white.opacity(0.2)).allowsHitTesting(false) }
                                .shadow(color: .black.opacity(0.267), radius: 50, y: 25)
                                .padding(.vertical, 11)
                                .alignmentGuide(VerticalAlignment.center) { size in
                                    // Center below the title bar, reclaiming that space for tall editors.
                                    let slack = max(0, window.size.height - size.height)
                                    return (size.height - min(50, slack)) / 2
                                }
                                .accessibilityAddTraits(.isModal)
                        }
                }
            }
        }
        .foregroundStyle(style.text)
        .font(.system(size: 13.5)).tint(style.accent)
        .ignoresSafeArea(.container, edges: .top)
        .frame(minWidth: 760, minHeight: 560)
        .background(SettingsWindowKeyFocus())
        .sheet(isPresented: $workspace.connecting) {
            if let bot = context.selected { AgentSetupSheet(settings: settingsStore, bot: bot) }
        }
        .sheet(isPresented: $workspace.showingDiagnostics) {
            NavigationStack {
                DiagnosticsSettingsView(context: context)
                    .navigationTitle("Diagnostics")
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) {
                            Button("Done") { workspace.showingDiagnostics = false }
                        }
                    }
            }
            .frame(width: 680, height: 530)
        }
        .alert(workspace.error?.title ?? "", isPresented: Binding(
            get: { workspace.error != nil }, set: { if !$0 { workspace.error = nil } }
        )) { Button("OK") {} } message: { Text(workspace.error?.message ?? "") }
        .onChange(of: settingsStore.usageAuditEntries, initial: true) { _, entries in
            workspace.activity.update(entries)
        }
        .task(id: serverStore.runState) {
            repeat {
                await settingsStore.refreshUsageAuditEntries()
                guard serverStore.runState == .running else { return }
                await serverStore.refreshClients()
                do { try await Task.sleep(for: .seconds(5)) } catch { return }
            } while !Task.isCancelled
        }
        .onChange(of: settingsStore.selectedTab) { _, tab in
            if setup != nil, tab == .mail { moveSetup(nil) }
            if tab != .overview {
                workspace.adding = false
                workspace.tunnelSetup = nil
            }
            if tab != .permissions, tab != .mcp { workspace.remoteReturn = nil }
        }
        .onChange(of: workspace.tunnelSetup) { _, step in
            if setup != nil, step != nil { moveSetup(nil) }
        }
        .onChange(of: workspace.remoteReturn != nil) { _, returning in
            if returning { moveSetup(nil) }
        }
        .onChange(of: context.activeSetup == nil) { _, ended in
            if ended { workspace.tunnelSetup = nil }
        }
        .onChange(of: settingsStore.tunnels.removalFailed, initial: true) { _, failed in
            if failed {
                workspace.error = ("Tunnel stopped",
                                   "Unlock Keychain and reopen ABridge to remove the saved OpenAI key.")
            }
        }
        .onAppear {
            presentationStore.settingsWindowDidOpen()
            if workspace.selectedID == nil, context.selected?.prefersConnection == true { workspace.tab = .connection }
            refreshAccess()
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            refreshAccess()
        }
        .onDisappear {
            context.dismiss()
            workspace.adding = false
            workspace.tunnelSetup = nil
            workspace.remoteReturn = nil
            workspace.tab = context.selected?.prefersConnection == true ? .connection : .permissions
            presentationStore.settingsWindowDidClose()
        }
    }

    @ViewBuilder private func modal(_ dialog: BotDialog) -> some View {
        if case let .deleteBot(bot) = dialog {
            SettingsConfirmation(
                context: context, title: "Delete agent “\(bot.name)”?",
                message: "This permanently deletes the agent and its permissions. "
                    + "Any client using its token will lose access immediately.",
                button: "Delete agent"
            ) {
                try await context.delete(bot)
            }
        } else if case let .mailAccount(account) = dialog {
            MailAccountEditor(context: context, store: mailAccountsStore, account: account)
        } else if case let .removeMailAccount(account) = dialog {
            MailRemovalConfirmation(context: context, store: mailAccountsStore, account: account)
        } else if let bot = context.selected {
            botModal(dialog, for: bot)
        }
    }

    @ViewBuilder private func botModal(_ dialog: BotDialog, for bot: BotProfile) -> some View {
        switch dialog {
        case .deleteBot, .mailAccount, .removeMailAccount: EmptyView()
        case .disconnectTunnel:
            SettingsConfirmation(context: context, title: "Disconnect this tunnel?",
                                 message: "This stops the tunnel and removes its key from this Mac. "
                                     + "It doesn’t delete the OpenAI tunnel or plugin.",
                                 button: "Disconnect tunnel")
            {
                try settingsStore.tunnels.disconnect(bot.id)
                context.record(bot, event: "Tunnel disconnected", detail: "OpenAI · This agent only")
            }
        case .rename: BotIdentityForm(context: context, source: bot, rename: true)
        case .duplicate: BotIdentityForm(context: context, source: bot)
        case let .confirm(action): BotConfirmation(context: context, bot: bot, action: action)
        case .editor(.mail): BotMailEditor(context: context, bot: bot)
        case let .editor(kind): BotEditor(context: context, bot: bot, kind: kind)
        case let .preset(readOnly): BotPreset(context: context, bot: bot, readOnly: readOnly)
        case .test: BotAccessTest(context: context, bot: bot)
        }
    }

    private func refreshAccess() {
        appStore.refreshStatus()
        guard serverStore.runState == .running || serverStore.isStarting else { return }
        Task { await settingsStore.refreshBotAccess() }
    }

    private func moveSetup(_ next: SetupProgress?) {
        guard setup != nil else { return }
        if next == nil { SetupProgress.finish() }
        setup = next
    }

    /// What still blocks remote setup, and the button that leads there when it isn’t on this tab.
    private var returnStep: (text: String, button: String?) {
        let onServerTab = settingsStore.selectedTab == .mcp
        if context.remoteReady { return ("Everything is ready.", "Continue setup") }
        if !settingsStore.appSettings.experimentalFeaturesEnabled {
            return ("Turn on Experimental features. This applies to ABridge on this Mac, not just this agent.",
                    onServerTab ? "macOS Access" : nil)
        }
        guard onServerTab else { return ("Next, finish in MCP Server.", "MCP Server") }
        // The switches are disabled while the server starts, so don't ask for one yet.
        if serverStore.isStarting || serverStore.runState == .starting { return ("The server is starting…", nil) }
        let reconnects = " Other agents may reconnect."
        if !context.remoteAllowed { return ("Turn on Allow remote access." + reconnects, nil) }
        if settingsStore.isPaused { return ("Resume the server." + reconnects, nil) }
        return switch serverStore.runState {
        case .error: ("Choose Retry to start the server." + reconnects, nil)
        case .stopped: ("Start the server." + reconnects, nil)
        case .starting, .running: ("Waiting for the server…", nil)
        }
    }

    private func returnFooter(_ bot: BotProfile) -> some View {
        let step = returnStep
        return VStack(spacing: 0) {
            Rectangle().fill(style.separator).frame(height: 1)
            HStack(spacing: 14) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Connecting \(bot.name)").fontWeight(.semibold)
                        .lineLimit(1).truncationMode(.middle).help(bot.name)
                    Text(step.text).font(.system(size: 12.4)).foregroundStyle(style.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                Button("Back to agent") { context.choose(bot, tab: .connection) }
                    .buttonStyle(.link).foregroundStyle(style.link).fixedSize()
                if let button = step.button {
                    Button(button, action: context.continueRemoteSetup).buttonStyle(DotButtonStyle()).fixedSize()
                }
            }
            .padding(.horizontal, 28).padding(.vertical, 14)
        }
        .accessibilityElement(children: .contain).accessibilityLabel("Remote setup")
    }

    @ViewBuilder private var detail: some View {
        switch settingsStore.selectedTab {
        case .overview:
            if let message = settingsStore.bots.loadError {
                ContentUnavailableView("Couldn’t open agents", systemImage: "lock.trianglebadge.exclamationmark",
                                       description: Text(message))
            } else if workspace.adding {
                AddBotView(context: context)
            } else if let bot = context.selected, let setup = context.activeSetup {
                DotSetupView(context: context, bot: bot, mode: setup.mode).id(bot.id)
            } else if let bot = context.selected {
                BotDetail(context: context, bot: bot).id(bot.id)
            } else {
                ContentUnavailableView {
                    Label("Add your first agent", systemImage: "person.badge.key")
                } description: {
                    Text("Each agent gets its own token. Nothing is shared until you choose its tools.")
                } actions: {
                    Button("Add Agent", action: context.addBot).buttonStyle(BotButtonStyle(primary: true))
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        case .permissions:
            BotMacAccess(context: context)
        case .activity:
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    HStack(spacing: 14) {
                        BotSymbol(name: "waveform.path.ecg", size: 46)
                        VStack(alignment: .leading, spacing: 4) {
                            Text("All Activity").font(.system(size: 23, weight: .bold))
                            Text("Requests and access changes across all agents.")
                                .font(.system(size: 12.5)).foregroundStyle(style.secondary)
                        }
                    }
                    .padding(.bottom, 19)
                    BotActivityView(context: context, bot: nil)
                }
                .padding(.horizontal, 28).padding(.vertical, 25)
            }
            .scrollBounceBehavior(.basedOnSize)
        case .mail:
            MailSettingsView(context: context, store: mailAccountsStore)
        case .mcp, .general:
            VStack(alignment: .leading, spacing: 0) {
                Text(settingsStore.selectedTab.title).font(.system(size: 23, weight: .bold))
                    .padding(.horizontal, 28).padding(.top, 25)
                if settingsStore.selectedTab == .mcp {
                    MCPSettingsView(settingsStore: settingsStore, serverStore: serverStore,
                                    forRemoteSetup: context.returningAgent != nil)
                } else {
                    GeneralSettingsView(settingsStore: settingsStore, presentationStore: presentationStore,
                                        updater: updaterService)
                }
            }
        }
    }
}

/// Ensures the Settings window becomes key when opened from the menu bar extra.
/// Without this, controls render with inactive gray accents until the user refocuses the window.
private struct SettingsWindowKeyFocus: NSViewRepresentable {
    func makeNSView(context _: Context) -> NSView {
        SettingsWindowKeyFocusView(frame: .zero)
    }

    func updateNSView(_: NSView, context _: Context) {}
}

private final class SettingsWindowKeyFocusView: NSView {
    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        guard let window else { return }
        window.isMovableByWindowBackground = true
        NSApp.activate(ignoringOtherApps: true)
        window.makeKeyAndOrderFront(nil)
    }
}
