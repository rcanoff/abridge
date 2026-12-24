import SwiftUI

struct MailAccountSummary: View {
    let review: MailAccountReview
    let preset: MailAccountPreset
    let editing: Bool
    @Environment(\.colorScheme) private var scheme

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    var body: some View {
        let account = review.account
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top, spacing: 10) {
                Image(systemName: "info.circle").font(.system(size: 16)).accessibilityHidden(true)
                Text("IMAP and SMTP sign-in succeeded. Nothing has changed yet. No mail was sent.")
                    .font(.system(size: 12.5)).lineSpacing(3)
            }
            .padding(.horizontal, 14).padding(.vertical, 12)
            .frame(maxWidth: .infinity, minHeight: 58, alignment: .leading)
            .background(style.blueNote, in: .rect(cornerRadius: 12))
            heading("Account")
            VStack(spacing: 0) {
                MailSummaryRow(title: "Provider", value: preset.title, first: true)
                MailSummaryRow(title: "Email address", value: account.address)
                MailSummaryRow(title: "Label", value: account.displayName)
                MailSummaryRow(title: "Sender name", value: account.senderName)
                MailSummaryRow(title: "Aliases", value: account.aliases.joined(separator: ", "))
                MailSummaryRow(title: "User name", value: account.username)
            }
            .background(style.card, in: .rect(cornerRadius: 14))
            heading("Server settings")
            MailServerSummary(
                servers: MailPresetServers(imapHost: account.imapHost, imapPort: account.imapPort,
                                           smtpHost: account.smtpHost, smtpPort: account.smtpPort),
                security: account.smtpSecurity
            )
            Text(access)
                .font(.system(size: 12.5)).lineSpacing(3)
                .foregroundStyle(review.changesConnection ? style.orange : style.secondary)
                .frame(minHeight: 18).padding(.top, 12)
        }
    }

    private var access: String {
        if review.changesConnection {
            return "Changing server or sign-in settings removes this account from every agent. "
                + "Grant access again in each agent’s Permissions → Mail."
        }
        if editing { return "These changes keep this account’s existing agent permissions." }
        return "No agent will have access until you choose this address in its Mail permissions."
    }

    private func heading(_ title: String) -> some View {
        Text(title).fontWeight(.semibold).accessibilityAddTraits(.isHeader)
            .frame(minHeight: 26).padding(.horizontal, 4).padding(.top, 16).padding(.bottom, 7)
    }
}

struct MailServerSummary: View {
    let servers: MailPresetServers
    let security: MailSMTPSecurity
    var rowHeight: CGFloat = 38
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        VStack(spacing: 0) {
            MailSummaryRow(title: "Incoming · IMAP", value: "\(servers.imapHost):\(servers.imapPort) · SSL/TLS",
                           first: true, height: rowHeight)
            MailSummaryRow(title: "Outgoing · SMTP",
                           value: "\(servers.smtpHost):\(servers.smtpPort) · \(security.title)", height: rowHeight)
        }
        .background(BotStyle(scheme: scheme).card, in: .rect(cornerRadius: 14))
    }
}

private struct MailSummaryRow: View {
    let title: String
    let value: String
    var first = false
    var height: CGFloat = 38
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        if !value.isEmpty {
            let style = BotStyle(scheme: scheme)
            HStack(spacing: 18) {
                Text(title).foregroundStyle(style.secondary).fixedSize()
                Text(value).multilineTextAlignment(.trailing).textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .trailing)
            }
            .font(.system(size: 12.8))
            .padding(.vertical, 8).padding(.horizontal, 12)
            .frame(minHeight: height)
            .overlay(alignment: .top) {
                if !first { style.separator.frame(height: 1).padding(.horizontal, 14) }
            }
            .accessibilityElement(children: .combine)
        }
    }
}
