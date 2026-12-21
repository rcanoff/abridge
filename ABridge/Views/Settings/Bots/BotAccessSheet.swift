import SwiftUI

struct BotAccessSheet<Badge: View, Content: View>: View {
    let context: BotContext
    let title: String
    var subtitle: String?
    var width: CGFloat = 534
    var footnote = ""
    var cancel = "Cancel"
    let action: String
    let enabled: Bool
    let apply: @MainActor () async throws -> Void
    @ViewBuilder let badge: Badge
    @ViewBuilder let content: Content

    @Environment(\.colorScheme) private var scheme
    @State private var height: CGFloat?
    @State private var busy = false
    @State private var failure: String?

    var body: some View {
        let style = BotStyle(scheme: scheme)
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                badge.accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).font(.system(size: 17, weight: .semibold)).accessibilityAddTraits(.isHeader)
                    if let subtitle {
                        Text(subtitle).font(.system(size: 12)).foregroundStyle(style.secondary)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.horizontal, 22)
            .padding(.top, 20)
            .padding(.bottom, 16)
            .fixedSize(horizontal: false, vertical: true)
            ScrollView {
                content
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 22)
                    .padding(.bottom, 20)
                    .onGeometryChange(for: CGFloat.self) { $0.size.height.rounded(.up) } action: { height = $0 }
            }
            .scrollBounceBehavior(.basedOnSize)
            .frame(maxHeight: height.map { min($0, 624) })
            Divider()
            HStack(spacing: 7) {
                Text(failure ?? footnote)
                    .foregroundStyle(failure == nil ? style.secondary : style.red)
                    .font(.system(size: 12))
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Button(role: .cancel, action: context.dismiss) { Text(cancel).frame(minWidth: 52) }
                    .buttonStyle(BotButtonStyle())
                    .keyboardShortcut(.cancelAction)
                Button(action: submit) { Text(action).frame(minWidth: 52) }
                    .buttonStyle(BotButtonStyle(primary: true))
                    .keyboardShortcut(.defaultAction)
                    .disabled(!enabled || context.app.isRequestingAnyOSAccess)
            }
            .padding(.horizontal, 21)
            .padding(.top, 13)
            .padding(.bottom, 16)
            .fixedSize(horizontal: false, vertical: true)
        }
        .disabled(busy)
        .frame(width: width)
        .font(.system(size: 13))
        .foregroundStyle(style.text)
    }

    private func submit() {
        guard !busy, enabled else { return }
        busy = true
        failure = nil
        Task {
            defer { busy = false }
            do {
                try await apply()
            } catch {
                failure = error.localizedDescription
            }
        }
    }
}

struct BotPicker<Selection: Hashable, Options: View>: View {
    let title: String
    let value: String
    @Binding var selection: Selection
    @ViewBuilder let options: Options
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title).font(.system(size: 12.7, weight: .semibold))
            Menu {
                Picker(title, selection: $selection) { options }.pickerStyle(.inline)
            } label: {
                HStack {
                    Text(value).lineLimit(1)
                    Spacer()
                    Image(systemName: "chevron.down").font(.system(size: 10, weight: .semibold))
                }
                .font(.system(size: 14))
                .padding(.horizontal, 12).frame(height: 37)
                .overlay { RoundedRectangle(cornerRadius: 8).strokeBorder(BotStyle(scheme: scheme).border) }
                .contentShape(.rect)
                .accessibilityElement(children: .combine)
            }
            .menuStyle(.button).menuIndicator(.hidden).buttonStyle(.plain)
            .accessibilityLabel(title).accessibilityValue(value)
        }
    }
}

struct BotAccessChoices<Content: View>: View {
    @ViewBuilder let content: Content
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        LazyVGrid(columns: [GridItem(.flexible(), spacing: 1), GridItem(.flexible())], spacing: 1) {
            content
        }
        .toggleStyle(BotChoiceStyle())
        .padding(3)
        .background(BotStyle(scheme: scheme).card, in: .rect(cornerRadius: 11))
    }
}

struct BotChoiceStyle: ToggleStyle {
    var chip = false
    @Environment(\.colorScheme) private var scheme
    @Environment(\.isEnabled) private var enabled
    @State private var hovered = false

    func makeBody(configuration: Configuration) -> some View {
        let style = BotStyle(scheme: scheme)
        let selected = configuration.isOn
        Button { configuration.isOn.toggle() } label: {
            HStack(spacing: 8) {
                RoundedRectangle(cornerRadius: 2)
                    .fill(selected ? style.accent : style.panel)
                    .overlay {
                        if selected {
                            Image(systemName: "checkmark")
                                .font(.system(size: 12, weight: .bold)).foregroundStyle(.white)
                        } else {
                            RoundedRectangle(cornerRadius: 2).strokeBorder(style.secondary.opacity(0.75))
                        }
                    }
                    .frame(width: 15, height: 15)
                configuration.label
            }
            .padding(.horizontal, chip ? 10 : 11)
            .frame(minHeight: chip ? 32 : 36)
            .background(hovered && enabled ? style.hover : .clear, in: .rect(cornerRadius: 8))
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .opacity(enabled ? 1 : 0.46)
        .onHover { hovered = $0 }
        .accessibilityRepresentation {
            Toggle(isOn: configuration.$isOn) { configuration.label }.toggleStyle(.checkbox)
        }
    }
}

extension Binding {
    func membership<Element: Hashable & Sendable>(_ element: Element) -> Binding<Bool> where Value == Set<Element> {
        Binding<Bool>(get: { wrappedValue.contains(element) }, set: { checked in
            if checked {
                wrappedValue.insert(element)
            } else {
                wrappedValue.remove(element)
            }
        })
    }
}
