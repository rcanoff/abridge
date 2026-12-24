import SwiftUI

struct BotStyle {
    let scheme: ColorScheme

    private func color(_ light: Int, _ dark: Int) -> Color {
        let rgb = scheme == .dark ? dark : light
        return Color(.sRGB, red: Double(rgb >> 16) / 255, green: Double((rgb >> 8) & 255) / 255,
                     blue: Double(rgb & 255) / 255)
    }

    var text: Color {
        color(0x202024, 0xF4F4F6)
    }

    var secondary: Color {
        color(0x65666E, 0xB7B7BF)
    }

    var chevron: Color {
        color(0x787982, 0xA4A4AB)
    }

    var panel: Color {
        color(0xFFFFFF, 0x242426)
    }

    var card: Color {
        color(0xF5F5F6, 0x323235)
    }

    var control: Color {
        color(0xF0F0F1, 0x3C3C40)
    }

    var segment: Color {
        color(0xEAEAED, 0x19191C)
    }

    var raised: Color {
        color(0xFFFFFF, 0x47474B)
    }

    var border: Color {
        color(0x3C3C43, 0xFFFFFF).opacity(0.17)
    }

    var separator: Color {
        color(0x3C3C43, 0xFFFFFF).opacity(0.12)
    }

    var accent: Color {
        color(0x0878F8, 0x087AFA)
    }

    var link: Color {
        color(0x0067DE, 0x64ADFF)
    }

    var blueNote: Color {
        color(0xE9F2FF, 0x183652)
    }

    var green: Color {
        color(0x148548, 0x60D893)
    }

    var orange: Color {
        color(0x9B5700, 0xFFBD61)
    }

    var red: Color {
        color(0xCB2F29, 0xFF7168)
    }

    var hover: Color {
        scheme == .dark ? Color.white.opacity(0.067) : Color.black.opacity(0.04)
    }

    var thread: Color {
        color(0xAAC8EE, 0x416394)
    }

    var successBackground: Color {
        color(0xE7F7ED, 0x1A3E30)
    }

    var warningBackground: Color {
        color(0xFFF4DC, 0x45351F)
    }

    var off: Color {
        color(0xD7D7DC, 0x55555B)
    }

    var sidebar: LinearGradient {
        LinearGradient(stops: [
            .init(color: color(0xE6F3FC, 0x293340), location: 0),
            .init(color: color(0xF0F7FA, 0x30353F), location: 0.32),
            .init(color: color(0xF5F6F6, 0x34343A), location: 0.5),
            .init(color: color(0xF9F0EA, 0x343134), location: 0.72),
            .init(color: color(0xF3E6E5, 0x312A33), location: 0.82),
            .init(color: color(0xD6E6EF, 0x202B37), location: 1),
        ], startPoint: .top, endPoint: .bottom)
    }
}

struct BotButtonStyle: ButtonStyle {
    var primary = false
    var destructive = false
    var compact = false
    @Environment(\.colorScheme) private var scheme
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        let style = BotStyle(scheme: scheme)
        let fill = destructive ? style.red : primary ? style.accent : style.control
        configuration.label
            .font(.system(size: compact ? 12.4 : 13, weight: primary ? .semibold : .regular))
            .foregroundStyle(primary || destructive ? Color.white : style.text)
            .padding(.horizontal, compact ? 10 : 13)
            .frame(minHeight: compact ? 26 : 29)
            .background(fill, in: .rect(cornerRadius: 8))
            .contentShape(.rect)
            .opacity(enabled ? (configuration.isPressed ? 0.66 : 1) : 0.43)
    }
}

struct BotAvatar: View {
    let bot: BotProfile
    let size: CGFloat

    var body: some View {
        if let agent = bot.isGrokBot ? AgentHarness.grok : AgentHarness(rawValue: bot.client) {
            AgentLogo(agent: agent, size: size)
        } else {
            ZStack {
                if bot.client == "dot" {
                    LinearGradient(
                        stops: [
                            .init(color: Color(red: 0.67, green: 0.60, blue: 1), location: 0.02),
                            .init(color: Color(red: 0.46, green: 0.33, blue: 0.99), location: 0.55),
                            .init(color: Color(red: 0.30, green: 0.19, blue: 0.81), location: 1),
                        ],
                        startPoint: UnitPoint(x: 0.23, y: 0),
                        endPoint: UnitPoint(x: 0.77, y: 1)
                    )
                    Circle().fill(.white).frame(width: size * 0.42)
                        .shadow(color: .black.opacity(0.16), radius: 2, y: 1)
                } else {
                    Color(red: 0.11, green: 0.114, blue: 0.13)
                    Text(bot.name.prefix(1).uppercased()).font(.system(size: size * 0.46, weight: .semibold))
                        .foregroundStyle(.white)
                }
            }
            .frame(width: size, height: size)
            .clipShape(.rect(cornerRadius: size * 0.25, style: .circular))
            .shadow(color: .black.opacity(0.13), radius: 1.5, y: 1)
            .accessibilityHidden(true)
        }
    }
}

struct BotSymbol: View {
    let name: String
    var size: CGFloat = 40

    var body: some View {
        Image(systemName: name)
            .font(.system(size: size * 0.49, weight: .medium))
            .foregroundStyle(.white)
            .frame(width: size, height: size)
            .background(LinearGradient(colors: [Color(red: 0.25, green: 0.62, blue: 1),
                                                Color(red: 0.03, green: 0.41, blue: 0.93)],
                                       startPoint: .top, endPoint: .bottom), in: .rect(cornerRadius: size / 4))
            .accessibilityHidden(true)
    }
}

struct BotPoint: View {
    var active: Bool
    var revoked = false
    var body: some View {
        Circle()
            .fill(revoked ? Color.red : active ? Color(red: 0.196, green: 0.769, blue: 0.38) : Color.orange)
            .frame(width: 8, height: 8).accessibilityHidden(true)
    }
}
