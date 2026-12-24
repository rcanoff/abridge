import SwiftUI

struct MailAccountForm: View {
    enum Field {
        case address, label, sender, aliases, password, username
        case imapHost, imapPort, imapSecurity, smtpHost, smtpPort, smtpSecurity

        var isServerSetting: Bool {
            switch self {
            case .imapHost, .imapPort, .imapSecurity, .smtpHost, .smtpPort, .smtpSecurity: true
            default: false
            }
        }
    }

    @Binding var draft: MailAccountDraft
    @Binding var aliases: String
    @Binding var password: String
    let editing: Bool
    let needsPassword: Bool
    let changesConnection: Bool
    let invalid: Field?

    @Environment(\.colorScheme) private var scheme
    @FocusState private var focus: Field?

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            providers
            if editing {
                field("Email address", .address, readOnly: true) {
                    Text(draft.address).lineLimit(1).textSelection(.enabled).help(draft.address)
                }
            } else {
                field("Email address", .address) {
                    TextField("Email address", text: $draft.address, prompt: Text(verbatim: "name@example.com"))
                        .textContentType(.emailAddress)
                }
            }
            HStack(spacing: 12) {
                field("Label", .label, hint: "Optional") {
                    TextField("Label", text: $draft.displayName, prompt: Text("e.g. Work"))
                        .help("Shown in ABridge and to MCP clients. Never sent with mail.")
                }
                field("Sender name", .sender, hint: "Optional") {
                    TextField("Sender name", text: $draft.senderName, prompt: Text("Name recipients see"))
                        .help("Leave empty to use the name on your sent mail.")
                }
            }
            field("Aliases", .aliases, hint: "Separate addresses with commas") {
                TextField("Aliases", text: $aliases, prompt: Text(verbatim: "team@example.com, info@example.com"))
                    .accessibilityHint("Separate addresses with commas")
            }
            credentials
            servers
        }
        .textFieldStyle(.plain)
        .autocorrectionDisabled()
        .defaultFocus($focus, editing ? .label : .address)
    }

    private var providers: some View {
        HStack(spacing: 2) {
            ForEach(MailAccountPreset.allCases) { preset in
                let selected = draft.preset == preset
                Button { draft.preset = preset } label: {
                    Text(preset.title).font(.system(size: 12.8, weight: selected ? .semibold : .medium))
                        .tracking(-0.1).offset(y: -1)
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
        .padding(3).background(style.segment, in: .rect(cornerRadius: 10))
        .accessibilityElement(children: .contain).accessibilityLabel("Mail provider")
    }

    private var credentials: some View {
        VStack(alignment: .leading, spacing: 3) {
            field("App-specific password", .password) {
                HStack(spacing: 7) {
                    Image(systemName: "lock").foregroundStyle(style.secondary).accessibilityHidden(true)
                    SecureField("App-specific password", text: $password,
                                prompt: Text(needsPassword ? "Required" : "Leave blank to keep the saved password"))
                        .textContentType(.password)
                }
            }
            Text(passwordHelp)
                .font(.system(size: 12)).foregroundStyle(style.secondary).lineSpacing(2).tint(style.link)
                .frame(minHeight: 17).help(draft.preset.passwordHelp).accessibilityHint(draft.preset.passwordHelp)
            if changesConnection {
                Text("Enter a fresh password. Saving these connection changes removes this account from every agent.")
                    .font(.system(size: 12)).foregroundStyle(style.orange)
            }
        }
    }

    private var servers: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text("Server settings").fontWeight(.semibold).accessibilityAddTraits(.isHeader)
                Spacer()
                if draft.preset != .custom {
                    Text("Automatic · \(draft.preset.title)").font(.system(size: 12.6)).foregroundStyle(style.secondary)
                }
            }
            .frame(minHeight: 20).padding(.horizontal, 1).padding(.top, 3)
            if let preset = draft.preset.servers {
                MailServerSummary(servers: preset, security: .startTLS, rowHeight: 34)
                Text("Your full email address is the user name.")
                    .font(.system(size: 12)).foregroundStyle(style.secondary).frame(minHeight: 17).padding(.top, 2)
            } else {
                serverRow(incoming: true)
                serverRow(incoming: false)
                field("User name", .username) {
                    TextField("User name", text: $draft.username, prompt: Text("Same as email address"))
                        .textContentType(.username)
                }
            }
        }
    }

    private func serverRow(incoming: Bool) -> some View {
        let title = incoming ? "Incoming server (IMAP)" : "Outgoing server (SMTP)"
        let name = incoming ? "IMAP" : "SMTP"
        return HStack(alignment: .bottom, spacing: 9) {
            field(title, incoming ? .imapHost : .smtpHost) {
                TextField(title, text: incoming ? $draft.imapHost : $draft.smtpHost,
                          prompt: Text(incoming ? "imap.example.com" : "smtp.example.com"))
            }
            field("Port", incoming ? .imapPort : .smtpPort) {
                TextField("\(name) port", text: incoming ? $draft.imapPort : $draft.smtpPort,
                          prompt: Text(incoming ? "993" : "587"))
            }
            .frame(width: 77)
            field("Security", incoming ? .imapSecurity : .smtpSecurity, readOnly: incoming) {
                if incoming {
                    Text("SSL/TLS").accessibilityLabel("IMAP security: SSL/TLS")
                } else {
                    smtpSecurity
                }
            }
            .frame(width: 112)
        }
        .font(.system(size: 12))
    }

    private var passwordHelp: AttributedString {
        guard let link = draft.preset.passwordHelpLink else { return AttributedString(draft.preset.passwordHelp) }
        var action = AttributedString(link.title)
        action.link = link.url
        let gmail = draft.preset == .gmail
        var text = AttributedString(gmail ? "Gmail uses a " : "iCloud uses an app-specific password from ")
        text.append(action)
        text.append(AttributedString(gmail ? ". Turn on 2-Step Verification first." : " → Sign-In and Security."))
        return text
    }

    private var smtpSecurity: some View {
        Menu {
            Picker("SMTP security", selection: $draft.smtpSecurity) {
                ForEach(MailSMTPSecurity.allCases) { security in
                    Text(security.title).tag(security)
                }
            }
            .pickerStyle(.inline)
        } label: {
            HStack(spacing: 2) {
                Text(draft.smtpSecurity.title)
                Spacer(minLength: 0)
                Image(systemName: "chevron.down").font(.system(size: 10, weight: .semibold))
            }
            .frame(height: 33).contentShape(.rect)
        }
        .menuStyle(.button).menuIndicator(.hidden).buttonStyle(.plain)
        .accessibilityLabel("SMTP security").accessibilityValue(draft.smtpSecurity.title)
    }

    private func field(
        _ title: String, _ key: Field, hint: String? = nil, readOnly: Bool = false,
        @ViewBuilder input: () -> some View
    ) -> some View {
        let focused = focus == key
        let border = invalid == key ? style.red : focused ? style.accent : style.border
        let background = readOnly || key == .password ? style.card : style.panel
        return VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline, spacing: 4) {
                Text(title).font(.system(size: key.isServerSetting ? 12 : 12.7, weight: .semibold))
                if let hint {
                    Text("· \(hint)").font(.system(size: 12)).foregroundStyle(style.secondary)
                }
            }
            .frame(minHeight: key.isServerSetting ? 16 : 17)
            .accessibilityHidden(!readOnly)
            input()
                .focused($focus, equals: key)
                .font(.system(size: 13))
                .foregroundStyle(readOnly ? style.secondary : style.text)
                .padding(.horizontal, 10)
                .frame(maxWidth: .infinity, minHeight: 34, alignment: .leading)
                .background(background, in: .rect(cornerRadius: 8))
                .overlay {
                    RoundedRectangle(cornerRadius: 8)
                        .strokeBorder(border, lineWidth: focused ? 2 : 1)
                        .allowsHitTesting(false)
                }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
