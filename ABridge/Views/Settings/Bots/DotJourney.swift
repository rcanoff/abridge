import SwiftUI

enum DotStep: String, CaseIterable {
    case bot = "Agent"
    case openAI = "OpenAI"
    case chatGPT = "ChatGPT"
    case test = "Test"
}

struct DotJourney<Content: View, Footer: View>: View {
    let step: DotStep?
    let bot: BotProfile
    let title: String
    let subtitle: String
    var seal: DotChain.Seal = .locked
    @ViewBuilder let content: Content
    @ViewBuilder let footer: Footer
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let style = BotStyle(scheme: scheme)
        GeometryReader { proxy in
            let compact = proxy.size.height < 700
            VStack(spacing: 0) {
                if let step {
                    DotRail(step: step).padding(.horizontal, 28).padding(.vertical, compact ? 17 : 22)
                    Rectangle().fill(style.separator).frame(height: 1)
                }
                ScrollView {
                    VStack(spacing: 0) {
                        DotChain(bot: bot, seal: seal, compact: step != .bot && step != nil)
                            .padding(.bottom, compact || step != .bot ? 17 : 21)
                        Text(title).font(.system(size: compact ? 24 : 26, weight: .bold)).tracking(-1.12)
                            .multilineTextAlignment(.center).accessibilityAddTraits(.isHeader)
                        Text(subtitle).font(.system(size: 14)).foregroundStyle(style.secondary)
                            .lineSpacing(5).multilineTextAlignment(.center).frame(maxWidth: 410, minHeight: 41)
                            .fixedSize(horizontal: false, vertical: true).padding(.top, 9)
                            .padding(.bottom, compact ? 20 : 25)
                        content
                    }
                    .frame(maxWidth: 520).padding(.horizontal, 28).padding(.vertical, compact ? 18 : 28)
                    .frame(maxWidth: .infinity)
                }
                .scrollBounceBehavior(.basedOnSize)
                .defaultScrollAnchor(.center, for: .alignment)
                .id(step)
                .transition(.opacity.combined(with: .offset(y: 4)))
                Rectangle().fill(style.separator).frame(height: 1)
                HStack(spacing: 10) { footer }
                    .padding(.horizontal, 28).padding(.vertical, compact ? 14 : 17)
            }
            .animation(reduceMotion ? nil : .easeOut(duration: 0.24), value: step)
        }
    }
}

private struct DotRail: View {
    let step: DotStep
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let style = BotStyle(scheme: scheme)
        let index = DotStep.allCases.firstIndex(of: step) ?? 0
        HStack(spacing: 11) {
            ForEach(Array(DotStep.allCases.enumerated()), id: \.element) { number, item in
                let active = item == step
                let done = number < index
                if number > 0 {
                    Rectangle().fill(number <= index ? style.thread : style.border).frame(minWidth: 7, maxHeight: 1)
                }
                HStack(spacing: 7) {
                    Group {
                        if done {
                            Image(systemName: "checkmark").font(.system(size: 11, weight: .bold))
                        } else {
                            Text("\(number + 1)").font(.system(size: 11.5, weight: .semibold)).monospacedDigit()
                        }
                    }
                    .frame(width: 23, height: 23)
                    .foregroundStyle(done ? style.green : active ? .white : style.secondary)
                    .background(done ? style.successBackground : active ? style.accent : style.control, in: .circle)
                    .shadow(color: active ? style.accent.opacity(0.16) : .clear, radius: 2, y: 2)
                    Text(item.rawValue).font(.system(size: 12.5, weight: active ? .semibold : .medium))
                        .foregroundStyle(active ? style.link : style.secondary)
                }
                .fixedSize().accessibilityElement(children: .ignore)
                .accessibilityLabel("Step \(number + 1) of 4, \(item.rawValue)")
                .accessibilityValue(done ? "Completed" : active ? "Current" : "Upcoming")
            }
        }
        .frame(maxWidth: 525).frame(height: 23)
        .accessibilityElement(children: .contain).accessibilityLabel("Setup progress")
    }
}

struct DotChain: View {
    enum Seal { case locked, done, warning }
    let bot: BotProfile
    let seal: Seal
    var compact = true
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let style = BotStyle(scheme: scheme)
        let size: CGFloat = compact ? 51 : 66
        let tint = seal == .warning ? style.orange : seal == .done ? style.green : style.link
        let fill = seal == .warning ? style.warningBackground : seal == .done ? style.successBackground : style.panel
        HStack(spacing: compact ? 4 : 3) {
            BridgeLogo(size: size).scaleEffect(1.23)
                .shadow(color: .black.opacity(0.12), radius: 8, y: 5)
            thread
            Image(systemName: seal == .done ? "checkmark" : seal == .warning ? "exclamationmark.triangle" : "lock")
                .font(.system(size: 14, weight: .medium)).foregroundStyle(tint)
                .frame(width: 32, height: 32).background(fill, in: .circle)
                .overlay { Circle().strokeBorder(style.separator) }
                .shadow(color: .black.opacity(0.07), radius: 3, y: 2)
            thread
            BotAvatar(bot: bot, size: size)
                .shadow(color: Color(red: 0.32, green: 0.16, blue: 0.74).opacity(0.2), radius: 9, y: 8)
        }
        .frame(height: compact ? 56 : 78)
        .background {
            HStack(spacing: -72) {
                Ellipse().fill(style.accent.opacity(0.12))
                Ellipse().fill(Color.purple.opacity(0.1))
            }
            .frame(width: compact ? 260 : 288, height: 42).blur(radius: 22)
        }
        .accessibilityHidden(true)
    }

    private var thread: some View {
        HStack(spacing: 4.5) {
            ForEach(0 ..< 3, id: \.self) { _ in Circle().frame(width: 3.5, height: 3.5) }
        }
        .frame(width: 27).foregroundStyle(Color(red: 0.47, green: 0.65, blue: 0.87))
    }
}
