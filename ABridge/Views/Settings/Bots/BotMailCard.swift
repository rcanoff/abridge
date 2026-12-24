import SwiftUI

struct BotMailCard: View {
    let account: MailAccount
    @Binding var choice: BotMailChoice
    @Environment(\.colorScheme) private var scheme
    @State private var hovered = false

    private var style: BotStyle {
        BotStyle(scheme: scheme)
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                Button { choice.expanded.toggle() } label: {
                    HStack(spacing: 10) {
                        Image(systemName: choice.expanded ? "chevron.down" : "chevron.right")
                            .font(.system(size: 10, weight: .medium))
                            .foregroundStyle(style.chevron).frame(width: 13)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(account.displayName.isEmpty ? account.address : account.displayName)
                                .fontWeight(.semibold)
                            if !account.displayName.isEmpty {
                                Text(account.address).font(.system(size: 12)).foregroundStyle(style.secondary)
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .fixedSize(horizontal: false, vertical: true)
                    }
                    .padding(12)
                    .frame(minHeight: 60)
                    .background(hovered ? style.hover : .clear, in: .rect(cornerRadius: 12))
                    .contentShape(.rect)
                }
                .buttonStyle(.plain).onHover { hovered = $0 }
                .accessibilityLabel("Tools for \(account.address)")
                .accessibilityValue(choice.expanded ? "Expanded" : "Collapsed")
                menu
            }
            .padding(.trailing, 12)
            if choice.expanded {
                Rectangle().fill(style.separator).frame(height: 1)
                VStack(alignment: .leading, spacing: 10) {
                    group("Read & search") { reads }
                    group("Actions") { actions }
                }
                .padding(.horizontal, 9).padding(.vertical, 10)
            }
        }
        .background(style.card, in: .rect(cornerRadius: 12))
    }

    private var menu: some View {
        let title = choice.level == .custom && !choice.tools.isEmpty
            ? "Custom · \(choice.tools.count)" : choice.level.rawValue
        return Menu {
            Picker("Access for \(account.address)", selection: $choice.level) {
                ForEach(BotMailChoice.Level.allCases, id: \.self) { level in
                    Text(level.rawValue).tag(level)
                }
            }
            .pickerStyle(.inline)
        } label: {
            HStack(spacing: 6) {
                Text(title)
                Spacer(minLength: 0)
                Image(systemName: "chevron.down").font(.system(size: 10, weight: .medium))
            }
            .font(.system(size: 12.7))
            .padding(.horizontal, 8).frame(minWidth: 96, minHeight: 29)
            .background(style.panel, in: .rect(cornerRadius: 8))
            .overlay { RoundedRectangle(cornerRadius: 8).strokeBorder(style.border) }
            .contentShape(.rect).accessibilityElement(children: .combine)
        }
        .menuStyle(.button).menuIndicator(.hidden).buttonStyle(.plain).fixedSize()
        .accessibilityLabel("Access for \(account.address)").accessibilityValue(title)
    }

    private var reads: some View {
        LazyVGrid(columns: [GridItem(.flexible(), spacing: 1), GridItem(.flexible())], spacing: 1) {
            ForEach(BotMailChoice.reads) { tool in
                Toggle(isOn: $choice.tools.membership(tool.id)) {
                    Text(tool.title).frame(maxWidth: .infinity, alignment: .leading)
                }
                .help(tool.id)
                .frame(minHeight: 34)
            }
        }
        .toggleStyle(BotChoiceStyle(chip: true))
    }

    private var actions: some View {
        VStack(spacing: 1) {
            ForEach(BotMailChoice.actions) { tool in
                BotActionRow(tool: tool, tools: $choice.tools, asking: $choice.asking)
                    .help(tool.id)
                    .padding(.horizontal, 10)
                    .frame(minHeight: 34)
            }
        }
    }

    private func group(_ title: String, @ViewBuilder content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title).font(.system(size: 12.7, weight: .semibold))
                .frame(minHeight: 17.5)
                .accessibilityAddTraits(.isHeader).padding(.leading, 3)
            content()
                .padding(3)
                .background(style.panel, in: .rect(cornerRadius: 11))
        }
    }
}
