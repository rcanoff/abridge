import SwiftUI

enum BotActionChoice: String, CaseIterable {
    case deny = "Deny", ask = "Ask", allow = "Allow"

    /// Asking only narrows a granted action. It never grants one.
    static func choice(for id: String, tools: Set<String>, asking: Set<String>) -> Self {
        guard tools.contains(id) else { return .deny }
        return asking.contains(id) ? .ask : .allow
    }

    func apply(_ id: String, tools: inout Set<String>, asking: inout Set<String>) {
        switch self {
        case .deny:
            tools.remove(id)
            asking.remove(id)
        case .ask:
            tools.insert(id)
            asking.insert(id)
        case .allow:
            tools.insert(id)
            asking.remove(id)
        }
    }
}

struct BotActionRow: View {
    let tool: BotTool
    @Binding var tools: Set<String>
    @Binding var asking: Set<String>
    @Environment(\.isEnabled) private var enabled
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let style = BotStyle(scheme: scheme)
        let current = BotActionChoice.choice(for: tool.id, tools: tools, asking: asking)
        HStack(spacing: 8) {
            Text(tool.title)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityHidden(true)
                .opacity(enabled ? 1 : 0.46)
            HStack(spacing: 2) {
                ForEach(BotActionChoice.allCases, id: \.self) { value in
                    if value != .ask || tool.supportsAsk {
                        let selected = value == current
                        Button { select(value) } label: {
                            Text(value.rawValue)
                                .font(.system(size: 12, weight: selected ? .semibold : .regular))
                                .frame(width: 62, height: 23)
                                .background {
                                    if selected {
                                        RoundedRectangle(cornerRadius: 6).fill(style.raised)
                                            .shadow(color: .black.opacity(0.17), radius: 1.5, y: 1)
                                    }
                                }
                                .contentShape(.rect)
                        }
                        .buttonStyle(.plain).accessibilityAddTraits(selected ? .isSelected : [])
                    }
                }
            }
            .padding(3).background(style.segment, in: .rect(cornerRadius: 9))
            .accessibilityElement(children: .contain)
            .accessibilityLabel(tool.title)
            .accessibilityValue(current.rawValue)
        }
        .padding(.horizontal, 11)
        .frame(minHeight: 36)
    }

    private func select(_ value: BotActionChoice) {
        var newTools = tools
        var newAsking = asking
        value.apply(tool.id, tools: &newTools, asking: &newAsking)
        tools = newTools
        asking = newAsking
    }
}
