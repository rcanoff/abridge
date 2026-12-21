import SwiftUI

/// Verification creates a one-use review. Only the separate Save action publishes it.
struct MailAccountEditor: View {
    let context: BotContext
    let store: MailAccountsStore
    let account: MailAccount?

    @Environment(\.colorScheme) private var scheme
    @State private var draft: MailAccountDraft
    @State private var aliases: String
    @State private var password = ""
    @State private var review: MailAccountReview?
    @State private var operation: Task<Void, Never>?
    @State private var failure: MailAccountFailure?
    @State private var height: CGFloat?

    init(context: BotContext, store: MailAccountsStore, account: MailAccount?) {
        self.context = context
        self.store = store
        self.account = account
        _draft = State(initialValue: account.map { MailAccountDraft(account: $0) } ?? MailAccountDraft())
        _aliases = State(initialValue: account?.aliases.joined(separator: ", ") ?? "")
    }

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    private var proposal: MailAccountDraft {
        var result = draft
        let text = aliases.trimmingCharacters(in: .whitespacesAndNewlines)
        // Preserve empty entries so validation catches missing addresses between commas.
        result.aliases = text.isEmpty ? [] : text.components(separatedBy: ",").map {
            $0.trimmingCharacters(in: .whitespacesAndNewlines)
        }
        return result
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            if let review {
                scroll {
                    MailAccountSummary(review: review, preset: draft.preset, editing: account != nil)
                }
                Divider()
                footer(issue: nil)
            } else {
                let changed = account.map { draft.changesConnection(from: $0) } ?? false
                let needsPassword = account.map {
                    changed || $0.requiresVerification || store.needsPassword($0)
                } ?? true
                let issue = problem(with: proposal, needsPassword: needsPassword)
                scroll {
                    MailAccountForm(
                        draft: $draft, aliases: $aliases, password: $password, editing: account != nil,
                        needsPassword: needsPassword, changesConnection: changed, invalid: issue?.field
                    )
                    .disabled(operation != nil)
                    .onChange(of: password) { failure = nil }
                }
                Divider()
                footer(issue: issue)
            }
        }
        .frame(width: 534)
        .font(.system(size: 13))
        .foregroundStyle(style.text)
        .onChange(of: draft) { failure = nil }
        .onChange(of: aliases) { failure = nil }
        .onDisappear(perform: discard)
    }

    private var header: some View {
        HStack(spacing: 10) {
            ProviderLogo(kind: .mail, size: 40).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(review != nil ? "Review account" : account == nil ? "Add account" : "Edit account")
                    .font(.system(size: 17, weight: .semibold)).accessibilityAddTraits(.isHeader)
                Text(review == nil ? "Mail Accounts" : "Account verified")
                    .font(.system(size: 12)).foregroundStyle(style.secondary)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, 23).padding(.top, 21).padding(.bottom, 18)
        .fixedSize(horizontal: false, vertical: true)
    }

    private func scroll(@ViewBuilder content: () -> some View) -> some View {
        ScrollView {
            content()
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 23).padding(.bottom, 20)
                .onGeometryChange(for: CGFloat.self) { $0.size.height.rounded(.up) } action: { height = $0 }
        }
        .scrollBounceBehavior(.basedOnSize)
        .frame(maxHeight: height.map { min($0, 624) })
    }

    private func footer(issue: Issue?) -> some View {
        HStack(spacing: 7) {
            Group {
                if operation != nil {
                    HStack(spacing: 6) {
                        ProgressView().controlSize(.small)
                        Text(review == nil ? "Checking IMAP and SMTP…" : "Saving…")
                    }
                } else if let failure {
                    MailAccountFailureView(failure: failure)
                } else if review != nil {
                    Button("Back", action: back).buttonStyle(.plain).foregroundStyle(style.link)
                        .font(.system(size: 13, weight: .medium)).padding(.horizontal, 6)
                } else {
                    Text(issue?.message ?? "Checks both servers without sending mail.")
                        .foregroundStyle(issue?.field == nil ? style.secondary : style.red)
                        .textSelection(.enabled)
                }
            }
            .font(.system(size: 12)).foregroundStyle(style.secondary)
            .frame(maxWidth: .infinity, alignment: .leading)
            Button(role: .cancel, action: cancel) { Text("Cancel").frame(minWidth: 50) }
                .buttonStyle(BotButtonStyle()).keyboardShortcut(.cancelAction)
                .disabled(operation != nil && review != nil)
            if let review {
                Button("Save account") { save(review) }
                    .buttonStyle(BotButtonStyle(primary: true)).disabled(operation != nil)
            } else {
                Button("Verify account", action: verify)
                    .buttonStyle(BotButtonStyle(primary: true))
                    .disabled(issue != nil || operation != nil || store.isVerifying)
            }
        }
        .padding(.horizontal, 22).padding(.top, 13).padding(.bottom, 17)
        .fixedSize(horizontal: false, vertical: true)
    }

    private typealias Issue = (field: MailAccountForm.Field?, message: String)

    private func identityProblem(_ input: MailAccountDraft) -> Issue? {
        let address = input.trimmedAddress
        if address.isEmpty { return (nil, "Enter an email address.") }
        if address.count > 254 { return (.address, "Use at most 254 characters for the email address.") }
        if let issue = store.identityIssue(address: address, aliases: input.aliases, replacing: account) {
            switch issue {
            case .invalidAddress, .duplicateAddress:
                return (.address, account == nil ? issue.message : MailAccountInputError.invalidSettings.message)
            default:
                return (.aliases, issue.message)
            }
        }
        if input.displayName.count > 40 { return (.label, "Use at most 40 characters for the label.") }
        if input.senderName.count > 100 { return (.sender, "Use at most 100 characters for the sender name.") }
        return nil
    }

    private func problem(with input: MailAccountDraft, needsPassword: Bool) -> Issue? {
        if let issue = identityProblem(input) { return issue }
        if input.preset == .custom {
            if let issue = serverProblem(input.imapHost, input.imapPort, incoming: true) { return issue }
            if let issue = serverProblem(input.smtpHost, input.smtpPort, incoming: false) { return issue }
        }
        if needsPassword, password.isEmpty { return (nil, MailAccountInputError.missingPassword.message) }
        return nil
    }

    private func serverProblem(_ host: String, _ port: String, incoming: Bool) -> Issue? {
        let host = host.trimmingCharacters(in: .whitespacesAndNewlines)
        let port = port.trimmingCharacters(in: .whitespacesAndNewlines)
        let name = incoming ? "IMAP" : "SMTP"
        if host.isEmpty { return (nil, "Enter the \(name) server name.") }
        if !MailAccountValidation.validHost(host) || host.contains(where: { "/:@".contains($0) }) {
            return (incoming ? .imapHost : .smtpHost, "Enter the \(name) host name only.")
        }
        if port.isEmpty { return (nil, "Enter the \(name) port.") }
        if port.utf8.count > 5 || !port.utf8.allSatisfy({ (48 ... 57).contains($0) }) || (UInt16(port) ?? 0) == 0 {
            return (incoming ? .imapPort : .smtpPort, "Use an \(name) port from 1 to 65535.")
        }
        return nil
    }

    private func verify() {
        guard operation == nil, review == nil, !store.isVerifying else { return }
        let input = proposal
        failure = nil
        operation = Task {
            defer { operation = nil }
            do throws(MailAccountFailure) {
                let result = if let account {
                    try await store.verifyEdit(input, for: account, password: password)
                } else {
                    try await store.verifyAddition(input, password: password)
                }
                guard !Task.isCancelled else {
                    result.cancel()
                    return
                }
                review = result
            } catch {
                if !Task.isCancelled { failure = error }
            }
        }
    }

    private func back() {
        review?.cancel()
        review = nil
    }

    private func discard() {
        operation?.cancel()
        back()
        password = ""
    }

    private func cancel() {
        discard()
        context.dismiss()
    }

    private func save(_ change: MailAccountReview) {
        guard operation == nil, review === change else { return }
        password = ""
        operation = Task {
            defer { operation = nil }
            let error = await store.save(change)
            guard !Task.isCancelled else { return }
            if let error {
                back()
                failure = error
            } else {
                context.dismiss()
            }
        }
    }
}

struct MailAccountFailureView: View {
    let failure: MailAccountFailure
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(failure.title).foregroundStyle(BotStyle(scheme: scheme).red)
            if let detail = failure.detail { Text(detail).foregroundStyle(BotStyle(scheme: scheme).secondary) }
        }
        .textSelection(.enabled)
    }
}
