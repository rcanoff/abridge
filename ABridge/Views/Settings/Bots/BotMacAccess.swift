import SwiftUI

struct BotMacAccess: View {
    let context: BotContext
    @Environment(\.colorScheme) private var scheme

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    private var experimental: Bool {
        context.settings.appSettings.experimentalFeaturesEnabled
    }

    var body: some View {
        let allowed = BotAccessGate.privacy.count { $0.allowed(in: context) }
        VStack(alignment: .leading, spacing: 0) {
            heading
            HStack(alignment: .top, spacing: 10) {
                Image(systemName: "info.circle").font(.system(size: 17)).accessibilityHidden(true)
                Text("macOS grants access to ABridge, not individual bots. "
                    + "Allowing a permission here doesn’t add tools to any bot.")
                    .font(.system(size: 12.7))
                    .lineSpacing(2)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 13)
            .background(style.accent.opacity(scheme == .dark ? 0.19 : 0.09), in: .rect(cornerRadius: 12))
            HStack(spacing: 5) {
                Text("Privacy & Security").font(.system(size: 14, weight: .semibold))
                Text("· \(allowed) of \(BotAccessGate.privacy.count) allowed")
                    .font(.system(size: 12.6))
                    .foregroundStyle(style.secondary)
            }
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isHeader)
            .frame(minHeight: 26)
            .padding(.horizontal, 9)
            .padding(.top, 18)
            .padding(.bottom, 8)
            VStack(spacing: 0) {
                ForEach(BotAccessGate.privacy, id: \.self) { gate in
                    if gate != .calendars { Divider().padding(.horizontal, 14) }
                    row(gate)
                }
            }
            .background(style.card, in: .rect(cornerRadius: 14))
            if let error = context.app.lastError {
                Text(error).foregroundStyle(style.red).textSelection(.enabled).padding(.top, 9)
            }
            HStack(spacing: 4) {
                Text("Connect email addresses in")
                Button("Mail Accounts", action: context.openMail).buttonStyle(.link).fixedSize()
                Text(". Maps and Vision don’t need a macOS permission.").padding(.leading, -4)
            }
            .foregroundStyle(style.secondary)
            .font(.system(size: 12.3))
            .padding(.horizontal, 9)
            .padding(.top, 9)
            row(.experimental)
                .background(style.card, in: .rect(cornerRadius: 14))
                .padding(.top, 18)
        }
        .font(.system(size: 13.5))
        .foregroundStyle(style.text)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var heading: some View {
        HStack(spacing: 14) {
            BotSymbol(name: "checkmark.shield", size: 46)
            VStack(alignment: .leading, spacing: 4) {
                Text("macOS Access")
                    .font(.system(size: 23, weight: .bold))
                    .tracking(-0.7)
                    .accessibilityAddTraits(.isHeader)
                Text("Give ABridge access on this Mac. Choose tools separately for each bot.")
                    .font(.system(size: 12.5))
                    .foregroundStyle(style.secondary)
            }
        }
        .padding(.bottom, 19)
    }

    private func row(_ gate: BotAccessGate) -> some View {
        let locked = !experimental && (gate == .notes || gate == .messages || gate == .disk)
        return HStack(spacing: 13) {
            if let provider = gate.provider {
                ProviderLogo(kind: provider, size: 30).accessibilityHidden(true)
            } else {
                BotSymbol(name: gate == .experimental ? "flask" : "checkmark.shield", size: 30)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(gate.title).fontWeight(.semibold)
                Text(gate.explanation)
                    .font(.system(size: 12.6))
                    .foregroundStyle(style.secondary)
                    .lineSpacing(2)
                    .frame(maxWidth: 405, alignment: .leading)
            }
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            BotAccessRequest(context: context, gate: locked ? .experimental : gate)
                .fixedSize()
                .help(locked ? "Enable experimental features first" : gate.title)
        }
        .padding(.vertical, 13)
        .padding(.horizontal, 14)
        .frame(minHeight: 80)
    }
}
