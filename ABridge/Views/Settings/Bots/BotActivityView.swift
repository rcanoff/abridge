import SwiftUI

struct BotActivityView: View {
    let context: BotContext
    let bot: BotProfile?
    @Environment(\.colorScheme) private var scheme

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    var body: some View {
        let entries = context.workspace.activity.entries(for: bot?.id)
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text("Recent activity").font(.system(size: 14, weight: .semibold))
                Spacer()
                if bot == nil {
                    Button("Diagnostics…") { context.workspace.showingDiagnostics = true }
                        .buttonStyle(BotButtonStyle(compact: true))
                }
            }
            .frame(height: 26).padding(.horizontal, 9).padding(.top, 18).padding(.bottom, 8)
            if !context.settings.appSettings.usageLoggingEnabled {
                Text("Recording is off. You can turn it on in Diagnostics.")
                    .foregroundStyle(style.secondary).padding(.bottom, 10)
            }
            LazyVStack(spacing: 0) {
                if entries.isEmpty {
                    Text("No activity yet.").foregroundStyle(style.secondary).frame(height: 74)
                }
                ForEach(entries.enumerated(), id: \.offset) { index, item in
                    if index != 0 { Divider().padding(.horizontal, 14) }
                    row(item)
                }
            }
            .background(style.card, in: .rect(cornerRadius: 14))
        }
    }

    private func row(_ item: BotActivity.Item) -> some View {
        let owner = context.profiles.first { $0.id == item.botID }
        return HStack(spacing: 12) {
            if bot == nil, let owner {
                BotAvatar(bot: owner, size: 30)
            } else {
                Image(systemName: item.failed ? "nosign" : item.botID == nil ? "server.rack" : "checkmark.shield")
                    .foregroundStyle(item.failed ? style.red : style.link)
                    .frame(width: 30, height: 30).background(style.panel, in: .circle)
            }
            VStack(alignment: .leading, spacing: 3) {
                Text(item.title).fontWeight(.semibold).foregroundStyle(item.failed ? style.red : style.text)
                let detail = [bot == nil ? owner?.name : nil, item.detail.isEmpty ? nil : item.detail]
                    .compactMap(\.self).joined(separator: " · ")
                if !detail.isEmpty { Text(detail).font(.system(size: 12.6)).foregroundStyle(style.secondary) }
            }
            Spacer()
            TimelineView(.periodic(from: .now, by: 60)) { timeline in
                Text(BotTime.ago(item.date, now: timeline.date)).help(item.date.formatted())
                    .font(.system(size: 12.2)).foregroundStyle(style.secondary)
            }
        }
        .padding(.horizontal, 15).padding(.vertical, 8).frame(minHeight: 55)
    }
}
