import SwiftUI

/// Verification never writes settings. Only an explicit Save can consume the verified change.
struct MailVerificationSheet<Fields: View>: View {
    let store: MailAccountsStore
    let title: String
    let canVerify: Bool
    var passwordOnly = false
    let verify: @MainActor () async throws(MailAccountFailure) -> MailAccountReview
    @ViewBuilder let fields: () -> Fields

    @Environment(\.dismiss) private var dismiss
    @State private var verification: Task<Void, Never>?
    @State private var review: MailAccountReview?
    @State private var failure: MailAccountFailure?
    @State private var isSaving = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(review == nil ? title : "Account verified")
                .font(.title2.bold())
                .padding([.top, .horizontal], 20)
                .accessibilityAddTraits(.isHeader)
            if let review {
                summary(review.account)
            } else {
                fields().disabled(verification != nil)
            }
            if let failure {
                MailAccountFailureView(failure: failure)
                    .padding(.horizontal, 20)
            }
            actions
        }
        .frame(width: 490)
        .interactiveDismissDisabled(isSaving)
        .onDisappear(perform: cancelVerification)
    }

    private func summary(_ account: MailAccount) -> some View {
        Form {
            Section {
                Label("Ready to save", systemImage: "checkmark.circle.fill")
                    .foregroundStyle(.green)
                LabeledContent("Account", value: account.address)
                if !passwordOnly {
                    if !account.displayName.isEmpty { LabeledContent("Label", value: account.displayName) }
                    if !account.senderName.isEmpty { LabeledContent("Sender name", value: account.senderName) }
                    if !account.aliases.isEmpty {
                        LabeledContent("Aliases", value: account.aliases.joined(separator: ", "))
                    }
                }
            } footer: {
                Text("IMAP and SMTP sign-in succeeded. Nothing has changed yet. No mail was sent.")
            }
        }
        .formStyle(.grouped)
        .frame(height: passwordOnly ? 180 : 260)
    }

    private var actions: some View {
        HStack(spacing: 8) {
            if verification != nil || isSaving {
                ProgressView().controlSize(.small)
                Text(isSaving ? "Saving…" : "Checking with the server…")
                    .foregroundStyle(.secondary)
            } else if review != nil {
                Button("Back", action: cancelVerification)
            }
            Spacer()
            Button("Cancel", role: .cancel) {
                cancelVerification()
                dismiss()
            }
            .keyboardShortcut(.cancelAction)
            if let review {
                Button(passwordOnly ? "Save password" : "Save account") { save(review) }
                    .keyboardShortcut(.defaultAction)
            } else {
                Button("Verify account", action: startVerification)
                    .keyboardShortcut(.defaultAction)
                    .disabled(!canVerify || verification != nil || store.isVerifying)
            }
        }
        .disabled(isSaving)
        .padding(20)
    }

    private func startVerification() {
        guard verification == nil, canVerify else { return }
        failure = nil
        verification = Task {
            defer { verification = nil }
            do throws(MailAccountFailure) {
                let result = try await verify()
                guard !Task.isCancelled else { return }
                review = result
            } catch {
                if !Task.isCancelled { failure = error }
            }
        }
    }

    private func cancelVerification() {
        verification?.cancel()
        review?.cancel()
        review = nil
    }

    private func save(_ change: MailAccountReview) {
        guard !isSaving else { return }
        isSaving = true
        Task {
            failure = await store.save(change)
            isSaving = false
            if failure == nil { dismiss() } else { review = nil }
        }
    }
}
