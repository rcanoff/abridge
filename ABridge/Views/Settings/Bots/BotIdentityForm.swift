import SwiftUI

struct BotIdentityForm: View {
    let context: BotContext
    let source: BotProfile?
    let rename: Bool
    @State private var name: String
    @State private var client: String
    @FocusState private var enteringName: Bool
    @Environment(\.colorScheme) private var scheme

    init(context: BotContext, source: BotProfile? = nil, rename: Bool = false) {
        self.context = context
        self.source = source
        self.rename = rename
        _name = State(initialValue: source.map { rename ? $0.name : String($0.name.prefix(43)) + " copy" } ?? "")
        _client = State(initialValue: source?.client ?? "custom")
    }

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    private var trimmed: String {
        name.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var duplicate: Bool {
        context.profiles.contains { bot in
            !(rename && bot.id == source?.id) && bot.name.caseInsensitiveCompare(trimmed) == .orderedSame
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 10) {
                if let source { BotAvatar(bot: source, size: 41) } else { BotSymbol(name: "plus") }
                VStack(alignment: .leading, spacing: 3) {
                    Text(rename ? "Rename bot" : source == nil ? "Add bot" : "Duplicate bot")
                        .font(.system(size: 17, weight: .semibold))
                    Text(rename ? "Changing the name keeps the same token." : source == nil
                        ? "Each bot gets its own access token." : "Copy choices, not credentials.")
                        .font(.system(size: 12.5)).foregroundStyle(style.secondary)
                }
            }
            .padding(.horizontal, 23).padding(.top, 21).padding(.bottom, 17)
            VStack(alignment: .leading, spacing: 14) {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Bot name").font(.system(size: 12.7, weight: .semibold))
                    TextField("e.g. Work assistant", text: $name)
                        .textFieldStyle(.plain).focused($enteringName).font(.system(size: 14))
                        .accessibilityLabel("Bot name")
                        .padding(.horizontal, 12).frame(height: 37)
                        .overlay { RoundedRectangle(cornerRadius: 8).strokeBorder(style.border) }
                        .overlay {
                            if enteringName {
                                RoundedRectangle(cornerRadius: 11).stroke(style.accent.opacity(0.52), lineWidth: 3)
                                    .padding(-3)
                            }
                        }
                        .onChange(of: name) { _, value in if value.count > 48 { name = String(value.prefix(48)) } }
                }
                if !rename { clientPicker }
                if duplicate { Text("There’s already a bot with that name.").foregroundStyle(style.red) }
                if !rename {
                    HStack(alignment: .top, spacing: 10) {
                        Image(systemName: "info.circle").font(.system(size: 15))
                        Text(source == nil
                            ? "New bots start without access to any apps. Choose what this bot can do after setup."
                            : "The copy gets the same permissions and its own token. Later changes won’t be shared.")
                            .font(.system(size: 12.5)).lineSpacing(2).fixedSize(horizontal: false, vertical: true)
                    }
                    .foregroundStyle(style.secondary).padding(.horizontal, 14).padding(.vertical, 12)
                    .frame(maxWidth: .infinity, minHeight: 58, alignment: .leading)
                    .background(style.card, in: .rect(cornerRadius: 12))
                }
            }
            .padding(.horizontal, 23).padding(.bottom, 20)
            BotFormButtons(context: context, title: rename ? "Save" : source == nil ? "Create bot" : "Duplicate",
                           disabled: trimmed.isEmpty || duplicate || (rename && trimmed == source?.name), save: save)
        }
        .frame(width: 434)
        .onAppear { enteringName = true }
    }

    private var clientPicker: some View {
        let label = AgentHarness(rawValue: client)?.label ?? client.capitalized
        return BotPicker(title: "Client", value: label, selection: $client) {
            Text("Custom").tag("custom")
            ForEach([AgentHarness.grok, .omp]) { Text($0.label).tag($0.rawValue) }
            Text("Dot").tag("dot")
            ForEach(AgentHarness.allCases.filter { $0 != .grok && $0 != .omp }) { agent in
                Text(agent.label).tag(agent.rawValue)
            }
        }
    }

    private func save() async throws {
        if rename, var bot = source {
            bot.name = trimmed
            try await context.save(bot, event: "Bot renamed")
        } else {
            try await context.create(name: trimmed, client: client, copying: source)
        }
    }
}

struct BotConfirmation: View {
    let context: BotContext
    let bot: BotProfile
    let action: BotAction

    private struct Labels {
        let title: String
        let message: String
        let button: String
        let event: String
    }

    private var labels: Labels {
        switch action {
        case .clear:
            Labels(
                title: "Clear permissions for",
                message: "This removes every app, tool and data selection from this bot. Its token stays active.",
                button: "Clear permissions",
                event: "All permissions cleared"
            )
        case .regenerate:
            Labels(
                title: "Regenerate token for",
                message: "The old token will stop working immediately. Update the bot with its new token. "
                    + "Other bots won’t be affected.",
                button: "Regenerate",
                event: "Token regenerated"
            )
        case .revoke:
            Labels(
                title: "Revoke access for",
                message: "This token will stop working immediately. Permissions and history will be saved. "
                    + "Other bots won’t be affected.",
                button: "Revoke access",
                event: "Access revoked"
            )
        case .issue:
            Labels(
                title: "Restore access for",
                message: "A new token will restore this bot’s saved permissions. The old token will stay invalid. "
                    + "Other bots won’t be affected.",
                button: "Issue token",
                event: "New token issued"
            )
        }
    }

    private var confirmationMessage: String {
        guard action == .regenerate || action == .revoke,
              context.settings.remoteDevices.contains(where: { $0.botID == bot.id })
        else { return labels.message }
        return labels.message + " Remote devices paired to this bot will need to pair again."
    }

    var body: some View {
        SettingsConfirmation(context: context, title: "\(labels.title) \(bot.name)?", message: confirmationMessage,
                             button: labels.button, destructive: action != .issue)
        {
            var updated = bot
            switch action {
            case .clear: updated.permissions.removeAll()
            case .regenerate, .issue: updated = try BotStore.renew(bot)
            case .revoke: updated.token = nil
            }
            try await context.save(updated, event: labels.event)
            if action != .clear { context.choose(updated, tab: .token) }
        }
    }
}

struct SettingsConfirmation: View {
    let context: BotContext
    let title: String
    let message: String
    let button: String
    var destructive = true
    let save: @MainActor () async throws -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 10) {
                BotSymbol(name: destructive ? "exclamationmark.triangle" : "key")
                Text(title).font(.system(size: 17, weight: .semibold)).accessibilityAddTraits(.isHeader)
            }
            .padding(.horizontal, 23).padding(.top, 21).padding(.bottom, 17)
            Text(message).lineSpacing(2).fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, 23).padding(.bottom, 20)
            BotFormButtons(context: context, title: button, destructive: destructive, save: save)
        }
        .frame(width: 434)
    }
}

private struct BotFormButtons: View {
    let context: BotContext
    let title: String
    var disabled = false
    var destructive = false
    let save: @MainActor () async throws -> Void
    @State private var saving = false
    @State private var error: String?

    var body: some View {
        Divider()
        HStack(spacing: 7) {
            if let error { Text(error).font(.callout).foregroundStyle(.red).textSelection(.enabled) }
            Spacer()
            Button { context.dismiss() } label: { Text("Cancel").frame(minWidth: 50) }
                .buttonStyle(BotButtonStyle()).keyboardShortcut(.cancelAction)
            Button {
                saving = true
                Task {
                    defer { saving = false }
                    do {
                        try await save()
                        context.dismiss()
                    } catch {
                        self.error = error.localizedDescription
                    }
                }
            } label: {
                Text(title).frame(minWidth: 50)
            }
            .buttonStyle(BotButtonStyle(primary: !destructive, destructive: destructive))
            .keyboardShortcut(destructive ? nil : .defaultAction)
            .disabled(disabled || context.settings.serverStore.isStarting)
        }
        .disabled(saving).padding(.horizontal, 22).padding(.top, 13).padding(.bottom, 17)
    }
}
