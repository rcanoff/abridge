import SwiftUI

struct BotTokenView: View {
    let context: BotContext
    let bot: BotProfile
    @Environment(\.colorScheme) private var scheme
    @State private var reveal = false

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text("Access token").font(.system(size: 14, weight: .semibold))
                Spacer()
                if bot.token != nil {
                    Button("Connect agent…") { context.workspace.connecting = true }
                        .buttonStyle(BotButtonStyle(compact: true))
                }
            }
            .frame(height: 26).padding(.horizontal, 9).padding(.top, 18).padding(.bottom, 8)
            VStack(alignment: .leading, spacing: 0) {
                if let token = bot.token {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(bot.name).fontWeight(.semibold)
                        Text("Issued \(BotTime.ago(bot.issued).lowercased()) · Only this bot can use this token.")
                            .font(.system(size: 12.6)).foregroundStyle(style.secondary)
                        tokenLine(token).padding(.top, 11).padding(.bottom, 5)
                        Text("Treat this token like a password. It grants the permissions you selected for this bot.")
                            .font(.system(size: 12.5)).foregroundStyle(style.secondary)
                    }
                    .padding(17)
                    row("Regenerate token", "The old token stops working immediately.", "Regenerate…", .regenerate)
                    row("Revoke access", "Disconnect this bot without affecting other bots.", "Revoke…", .revoke)
                } else {
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Access revoked").fontWeight(.semibold).foregroundStyle(style.red)
                        Text("The previous token is invalid. The bot’s permissions are saved.")
                            .font(.system(size: 12.5)).foregroundStyle(style.secondary)
                    }
                    .padding(17)
                    row("Restore access", "Reconnect using a new token.", "Issue new token…", .issue)
                }
            }
            .background(style.card, in: .rect(cornerRadius: 14))
        }
        .onChange(of: bot.issued) { reveal = false }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didResignActiveNotification)) { _ in
            reveal = false
        }
    }

    private func tokenLine(_ token: String) -> some View {
        HStack(spacing: 10) {
            Text(reveal ? token : APIKeyFormatting.maskAPIKey(token))
                .font(.system(size: 13, design: .monospaced)).textSelection(.enabled)
                .lineLimit(reveal ? nil : 1).truncationMode(.middle).privacySensitive()
                .frame(maxWidth: .infinity, alignment: .leading)
            Button(reveal ? "Hide token" : "Reveal token", systemImage: reveal ? "eye.slash" : "eye") {
                reveal.toggle()
            }
            .buttonStyle(.plain).labelStyle(.iconOnly).foregroundStyle(style.secondary)
            CopyButton(title: "Copy") {
                context.profiles.first { $0.id == bot.id }?.token
            }
            .buttonStyle(BotButtonStyle())
        }
        .padding(.vertical, 7).padding(.leading, 12).padding(.trailing, 9)
        .background(style.panel, in: .rect(cornerRadius: 9))
        .overlay { RoundedRectangle(cornerRadius: 9).strokeBorder(style.separator) }
    }

    private func row(_ title: String, _ detail: String, _ button: String, _ action: BotAction) -> some View {
        VStack(spacing: 0) {
            Divider()
            HStack {
                VStack(alignment: .leading, spacing: 3) {
                    Text(title).fontWeight(.semibold)
                    Text(detail).font(.system(size: 12.6)).foregroundStyle(style.secondary)
                }
                Spacer()
                Button { context.workspace.dialog = .confirm(action) } label: {
                    Text(button).foregroundStyle(action == .revoke ? style.red : action == .issue ? .white : style.text)
                }
                .buttonStyle(BotButtonStyle(primary: action == .issue))
            }
            .frame(minHeight: 54)
        }
        .padding(.horizontal, 14)
    }
}
