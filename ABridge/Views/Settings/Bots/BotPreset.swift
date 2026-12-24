import SwiftUI

struct BotPreset: View {
    let context: BotContext
    let bot: BotProfile
    let readOnly: Bool

    @Environment(\.colorScheme) private var scheme
    @State private var selected: Set<ProviderPermissionKind>
    @State private var selectedAccounts: Set<String>
    @State private var allowSending: Bool

    init(context: BotContext, bot: BotProfile, readOnly: Bool) {
        self.context = context
        self.bot = bot
        self.readOnly = readOnly
        _selected = State(initialValue: Self.preselected(for: bot, context: context))
        _selectedAccounts = State(initialValue: Set(bot.mailTools.keys))
        let messages = bot.grant(for: .messages)
        let messagesOn = context.isEnabled(.messages, for: bot)
        _allowSending = State(initialValue: messagesOn && ProviderPermissionKind.messages.botTools.contains {
            $0.capabilityID == "messages.send" && messages.tools.contains($0.id)
        })
    }

    static func preselected(for bot: BotProfile, context: BotContext) -> Set<ProviderPermissionKind> {
        Set(context.visibleApps.filter { context.isEnabled($0, for: bot) })
    }

    private static func isConfigured(_ kind: ProviderPermissionKind, for bot: BotProfile) -> Bool {
        !kind.hasAgentSelection || BotResourceScope(bot.grant(for: kind)) != .noAccess
    }

    private var unconfigured: [ProviderPermissionKind] {
        context.visibleApps.filter { !Self.isConfigured($0, for: bot) }
    }

    private var name: String {
        readOnly ? "Read-only" : "Full access"
    }

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    private var explanation: String {
        var intro = readOnly ? "Allow only read and search tools in the apps you select."
            : "Enable all selected tools, including deleting and sending mail. Existing Ask choices stay in place."
        if !readOnly, context.visibleApps.contains(.messages) {
            intro += " Sending in Messages is a separate choice."
        }
        return intro + " Unchecked apps are cleared, but paused Contacts, Messages and Notes choices are kept."
    }

    private func selection(accounts: [MailAccount]) -> (permissions: [String: BotGrant], missing: [BotAccessGate]) {
        var permissions: [String: BotGrant] = [:]
        var missing: [BotAccessGate] = []
        for kind in context.visibleApps where selected.contains(kind) {
            if kind == .mail {
                permissions[kind.rawValue] = BotMailChoice.preset(
                    readOnly: readOnly, selected: selectedAccounts, accounts: accounts
                )
                continue
            }
            let scope = bot.grant(for: kind).resources
            let tools = kind.presetTools(readOnly: readOnly, allResources: scope == nil, allowSending: allowSending)
            permissions[kind.rawValue] = BotGrant(enabled: true, tools: Set(tools.map(\.id)), resources: scope)
            let needs = BotAccessHint.missing(for: kind, tools: tools, context: context)
            for gate in needs where !missing.contains(gate) {
                missing.append(gate)
            }
        }
        return (permissions, missing)
    }

    var body: some View {
        let accounts = selected.contains(.mail) ? BotAccessHint.accounts(in: context) : []
        let draft = selection(accounts: accounts)
        let noMail = selected.contains(.mail) && draft.permissions[ProviderPermissionKind.mail.rawValue] == nil
        BotAccessSheet(
            context: context, title: "\(name) for \(bot.name)",
            footnote: noMail ? "Choose a mail account." : footnote(draft.missing),
            action: "Apply", enabled: !selected.isEmpty && !noMail && draft.missing.isEmpty
        ) {
            let updated = context.applyingPreset(draft.permissions, to: bot)
            try await context.save(updated, event: "\(name) preset applied")
            context.dismiss()
        } badge: {
            BotSymbol(name: readOnly ? "checkmark.shield" : "lock.open")
        } content: {
            VStack(alignment: .leading, spacing: 0) {
                Text(explanation).lineSpacing(3)
                appChoices
                if selected.contains(.mail) { mailChoices(accounts) }
                if !readOnly, selected.contains(.messages) {
                    Toggle("Include Send messages", isOn: $allowSending)
                        .toggleStyle(.checkbox)
                        .padding(.horizontal, 9)
                        .padding(.top, 10)
                }
                Text("Only checked mail accounts are shared. Existing list and calendar selections stay restricted. "
                    + "New list and calendar grants include all items. "
                    + "Contacts, Messages and Notes keep the access chosen in their editors.")
                    .foregroundStyle(style.secondary)
                    .font(.system(size: 12.5))
                    .lineSpacing(2)
                    .padding(.horizontal, 9)
                    .padding(.top, 9)
                if !draft.missing.isEmpty {
                    BotAccessRequirements(context: context, missing: draft.missing).padding(.top, 12)
                }
            }
        }
        .onChange(of: selected) {
            if !selected.contains(.messages) { allowSending = false }
        }
    }

    @ViewBuilder private var appChoices: some View {
        HStack(spacing: 12) {
            Text("Apps").fontWeight(.semibold).accessibilityAddTraits(.isHeader)
            Spacer()
            Button("Select all") { selected = Set(context.visibleApps).subtracting(unconfigured) }
            Button("Clear") { selected.removeAll() }
        }
        .buttonStyle(.link)
        .frame(minHeight: 26)
        .padding(.horizontal, 4)
        .padding(.top, 15)
        .padding(.bottom, 7)
        BotAccessChoices {
            ForEach(context.visibleApps) { kind in
                Toggle(isOn: $selected.membership(kind)) {
                    HStack(spacing: 8) {
                        ProviderLogo(kind: kind, size: 21).accessibilityHidden(true)
                        Text(kind.title)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .disabled(!Self.isConfigured(kind, for: bot))
            }
        }
        if !unconfigured.isEmpty {
            Text("To include \(unconfigured.map(\.title).formatted()), first open the app in Permissions "
                + "and choose what to share.")
                .font(.system(size: 12.5)).foregroundStyle(style.secondary)
                .padding(.horizontal, 9).padding(.top, 9)
        }
    }

    @ViewBuilder private func mailChoices(_ accounts: [MailAccount]) -> some View {
        Text("Mail accounts for this agent").fontWeight(.semibold).accessibilityAddTraits(.isHeader)
            .frame(minHeight: 26).padding(.leading, 4).padding(.top, 15).padding(.bottom, 7)
        if accounts.isEmpty {
            Button("Open Mail Accounts…", action: context.openMail).buttonStyle(.link)
        } else {
            ScopeLayout {
                ForEach(accounts) { account in
                    BotScopeChip(title: account.address, isOn: $selectedAccounts.membership(account.id))
                }
            }
        }
    }

    private func footnote(_ missing: [BotAccessGate]) -> String {
        if missing.first == .experimental { return "Enable experimental features first." }
        if !missing.isEmpty { return "Allow macOS access first." }
        if selected.isEmpty { return "Select at least one app." }
        return selected.count == 1 ? "1 app selected" : "\(selected.count) apps selected"
    }
}
