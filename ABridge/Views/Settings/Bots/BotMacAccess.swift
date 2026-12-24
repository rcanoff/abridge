import SwiftUI

struct BotMacAccess: View {
    let context: BotContext
    @Environment(\.colorScheme) private var scheme

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            heading
                .padding(.horizontal, 29)
                .padding(.top, 25)
            ScrollViewReader { reader in
                ScrollView {
                    permissions.padding(.horizontal, 29)
                }
                .scrollBounceBehavior(.basedOnSize)
                .onAppear {
                    if context.returningAgent != nil { reader.scrollTo(BotAccessGate.experimental, anchor: .bottom) }
                }
                .onChange(of: context.settings.appSettings.experimentalFeaturesEnabled) { _, enabled in
                    if enabled { reader.scrollTo(BotAccessGate.experimental, anchor: .bottom) }
                }
            }
        }
        .font(.system(size: 13.5))
        .foregroundStyle(style.text)
    }

    private var permissions: some View {
        let gates = BotAccessGate.standardPrivacy
        let allowed = gates.count { $0.allowed(in: context) }
        return VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top, spacing: 10) {
                Image(systemName: "info.circle").font(.system(size: 17)).accessibilityHidden(true)
                Text("macOS grants access to ABridge, not individual agents. "
                    + "Allowing a permission here doesn’t add tools to any agent.")
                    .font(.system(size: 12.7))
                    .lineSpacing(2)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 13)
            .background(style.accent.opacity(scheme == .dark ? 0.19 : 0.09), in: .rect(cornerRadius: 12))
            HStack(spacing: 5) {
                Text("Privacy & Security").font(.system(size: 14, weight: .semibold))
                Text("· \(allowed) of \(gates.count) allowed")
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
                ForEach(gates, id: \.self) { gate in
                    if gate != gates.first { Divider().padding(.horizontal, 14) }
                    row(gate)
                }
            }
            .background(style.card, in: .rect(cornerRadius: 14))
            HStack(spacing: 4) {
                Text("Connect email addresses in")
                Button("Mail Accounts", action: context.openMail)
                    .buttonStyle(.link)
                    .foregroundStyle(style.link)
                    .fixedSize()
                Text(". Maps and Vision don’t need a macOS permission.").padding(.leading, -4)
            }
            .foregroundStyle(style.secondary)
            .font(.system(size: 12.3))
            .padding(.horizontal, 9)
            .padding(.top, 9)
            VStack(spacing: 0) {
                row(.experimental)
                ForEach(context.experimentalGates, id: \.self) { gate in
                    row(gate)
                        .overlay(alignment: .top) {
                            style.separator.frame(height: 1).padding(.horizontal, 14)
                        }
                        .padding(.leading, 22)
                }
            }
            .background(style.card, in: .rect(cornerRadius: 14))
            .padding(.top, 16)
            .padding(.bottom, 24)
            .id(BotAccessGate.experimental)
            if let error = context.app.lastError {
                Text(error).foregroundStyle(style.red).textSelection(.enabled).padding(.bottom, 12)
            }
        }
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
                Text("Give ABridge access on this Mac. Choose tools separately for each agent.")
                    .font(.system(size: 12.5))
                    .foregroundStyle(style.secondary)
            }
        }
        .padding(.bottom, 24)
    }

    private func row(_ gate: BotAccessGate) -> some View {
        HStack(spacing: 13) {
            if let provider = gate.provider {
                ProviderLogo(kind: provider, size: 30).accessibilityHidden(true)
            } else {
                BotSymbol(name: "checkmark.shield", size: 30)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(gate.title).fontWeight(.semibold)
                Text(gate == .experimental && !context.settings.appSettings.experimentalFeaturesEnabled
                    ? "Show additional app permissions and Remote Access settings." : gate.explanation)
                    .font(.system(size: 12.6))
                    .foregroundStyle(style.secondary)
                    .lineSpacing(2)
                    .frame(maxWidth: 405, alignment: .leading)
            }
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            BotAccessRequest(context: context, gate: gate)
                .fixedSize()
                .help(gate.title)
        }
        .tracking(-0.16)
        .padding(.vertical, 15.5)
        .padding(.horizontal, 14)
    }
}
