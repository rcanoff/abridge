import SwiftUI

struct BotEditorScope: View {
    let noun: String
    let botName: String
    let resources: [BotResource]
    @Binding var all: Bool
    @Binding var selected: Set<String>
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let style = BotStyle(scheme: scheme)
        Text("Shared \(noun)s")
            .fontWeight(.semibold)
            .accessibilityAddTraits(.isHeader)
            .padding(.leading, 4)
            .padding(.top, 19)
            .padding(.bottom, 11)
        ScopeLayout {
            BotScopeChip(title: "All \(noun)s", isOn: $all)
            ForEach(resources) { resource in
                BotScopeChip(title: resource.title, isOn: $selected.membership(resource.id))
                    .disabled(all)
            }
        }
        let unavailable = selected.subtracting(resources.map(\.id)).count
        VStack(alignment: .leading, spacing: 3) {
            Text(all ? "All \(noun)s, including new ones, will be shared."
                : "Only selected \(noun)s are visible to \(botName).")
            if !all, unavailable > 0 {
                Text("Unavailable selections (\(unavailable)) will be removed on save.")
                    .foregroundStyle(style.orange)
            }
        }
        .font(.system(size: 12))
        .foregroundStyle(style.secondary)
        .padding(.top, 4)
    }
}

struct BotScopeChip: View {
    let title: String
    @Binding var isOn: Bool
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let style = BotStyle(scheme: scheme)
        let shape = RoundedRectangle(cornerRadius: 10)
        Toggle(title, isOn: $isOn)
            .toggleStyle(BotChoiceStyle(chip: true))
            .font(.system(size: 13))
            .lineLimit(2)
            .help(title)
            .background(isOn ? style.accent.opacity(0.11) : style.card, in: shape)
            .overlay(shape.strokeBorder(isOn ? style.accent.opacity(0.3) : style.border))
    }
}

/// Wrap only at chip boundaries.
struct ScopeLayout: Layout {
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache _: inout ()) -> CGSize {
        layout(subviews, width: proposal.width ?? .infinity, origin: nil)
    }

    func placeSubviews(in bounds: CGRect, proposal _: ProposedViewSize, subviews: Subviews, cache _: inout ()) {
        _ = layout(subviews, width: bounds.width, origin: bounds.origin)
    }

    private func layout(_ subviews: Subviews, width: CGFloat, origin: CGPoint?) -> CGSize {
        let proposal = ProposedViewSize(width: width.isFinite ? width : nil, height: nil)
        var rowWidth: CGFloat = 0
        var rowHeight: CGFloat = 0
        var usedWidth: CGFloat = 0
        var offset: CGFloat = 0
        for view in subviews {
            let size = view.sizeThatFits(proposal)
            if rowWidth > 0, rowWidth + size.width > width {
                offset += rowHeight + 7
                rowHeight = 0
                rowWidth = 0
            }
            if let origin {
                view.place(at: CGPoint(x: origin.x + rowWidth, y: origin.y + offset), proposal: proposal)
            }
            rowHeight = max(rowHeight, size.height)
            usedWidth = max(usedWidth, rowWidth + size.width)
            rowWidth += size.width + 7
        }
        return CGSize(width: usedWidth, height: offset + rowHeight)
    }
}
