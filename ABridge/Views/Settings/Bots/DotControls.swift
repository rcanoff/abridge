import SwiftUI

struct DotCard<Content: View>: View {
    var outlined = false
    @ViewBuilder let content: Content
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let style = BotStyle(scheme: scheme)
        VStack(spacing: 0) { content }
            .padding(.horizontal, 16).padding(.vertical, outlined ? 1 : 0)
            .background(style.card, in: .rect(cornerRadius: 15))
            .overlay {
                if outlined { RoundedRectangle(cornerRadius: 15).strokeBorder(style.separator) }
            }
    }
}

struct DotRow<Action: View>: View {
    let icon: String
    let title: String
    let detail: String
    var complete = false
    var compact = false
    var monospaced = false
    @ViewBuilder var action: Action
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let style = BotStyle(scheme: scheme)
        HStack(spacing: 13) {
            Image(systemName: complete ? "checkmark" : icon)
                .font(.system(size: 16, weight: complete ? .semibold : .regular))
                .rotationEffect(.degrees(!complete && icon == "key" ? 45 : 0))
                .frame(width: 34, height: 34).foregroundStyle(complete ? style.green : style.link)
                .background(complete ? style.successBackground : style.panel, in: .rect(cornerRadius: 10))
                .shadow(color: .black.opacity(0.04), radius: 1, y: 1).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: compact ? 2 : 3) {
                Text(title).font(.system(size: 13.5, weight: .semibold)).frame(minHeight: 18)
                Text(detail).font(monospaced ? .system(size: 12.2, design: .monospaced) : .system(size: 12.4))
                    .foregroundStyle(style.secondary).lineSpacing(2).frame(minHeight: 18)
                    .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            action.fixedSize()
        }
        .padding(.vertical, compact ? 13 : 16)
        .accessibilityElement(children: .contain)
    }
}

struct DotNote: View {
    let text: LocalizedStringKey
    var icon = "checkmark.shield"
    var highlighted = false
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let style = BotStyle(scheme: scheme)
        HStack(alignment: .top, spacing: highlighted ? 10 : 9) {
            Image(systemName: icon).foregroundStyle(style.link)
                .font(.system(size: 15)).frame(width: 17, height: 19).accessibilityHidden(true)
            Text(text).font(.system(size: highlighted ? 12.8 : 12.7)).lineSpacing(4.5)
                .foregroundStyle(highlighted ? style.text : style.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.horizontal, highlighted ? 15 : 4).padding(.vertical, highlighted ? 13 : 0)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(highlighted ? style.blueNote : .clear, in: .rect(cornerRadius: 12))
        .padding(.top, highlighted ? 16 : 17)
    }
}

struct DotButtonStyle: ButtonStyle {
    enum Kind { case primary, secondary, raised, row }
    let kind: Kind
    @Environment(\.colorScheme) private var scheme
    @Environment(\.isEnabled) private var enabled
    @State private var hovered = false

    init(_ kind: Kind = .primary) {
        self.kind = kind
    }

    func makeBody(configuration: Configuration) -> some View {
        let style = BotStyle(scheme: scheme)
        let primary = kind == .primary
        let fill = primary ? style.accent : kind == .secondary ? style.control : style.panel
        let shape = RoundedRectangle(cornerRadius: 9)
        configuration.label
            .font(.system(size: kind == .raised ? 12.5 : 13, weight: .medium))
            .foregroundStyle(primary ? .white : style.text)
            .padding(.horizontal, primary ? 15 : 12).frame(minHeight: primary || kind == .raised ? 34 : 30)
            .background(fill, in: shape)
            .overlay {
                if kind == .row || kind == .raised { shape.strokeBorder(style.separator) }
                if hovered { shape.fill(style.hover) }
            }
            .shadow(color: kind == .raised ? .black.opacity(0.08) : .clear, radius: 1, y: 1)
            .opacity(enabled ? (configuration.isPressed ? 0.7 : 1) : 0.45)
            .contentShape(.rect).onHover { hovered = $0 }
    }
}

struct DotNext: View {
    let title: String
    var symbol: String? = "arrow.right"
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 7) {
                Text(title).lineLimit(1).truncationMode(.middle)
                if let symbol { Image(systemName: symbol).font(.system(size: 12, weight: .semibold)) }
            }
            .frame(minWidth: 103)
        }
        .buttonStyle(DotButtonStyle()).keyboardShortcut(.defaultAction)
    }
}
