import AppKit
import SwiftUI

struct AgentLogo: View {
    let agent: AgentHarness?
    var size: CGFloat = 36

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: size * 0.25, style: .circular)
        ZStack {
            Color(red: 0.11, green: 0.114, blue: 0.13)
            if let agent {
                Image("Agent" + agent.label.replacingOccurrences(of: " ", with: ""))
                    .resizable()
                    .scaledToFit()
                    .padding([.omp, .codex, .pi].contains(agent) ? 0 : size * 0.12)
            } else {
                Image(systemName: "terminal")
                    .foregroundStyle(.white)
                    .font(.system(size: size * 0.5))
            }
        }
        .frame(width: size, height: size)
        .clipShape(shape)
        .shadow(color: .black.opacity(0.12), radius: 2, y: 1)
        .accessibilityHidden(true)
    }
}

struct BridgeLogo: View {
    var size: CGFloat

    var body: some View {
        Image(nsImage: NSApp.applicationIconImage)
            .resizable()
            .scaledToFit()
            .frame(width: size, height: size)
            .accessibilityHidden(true)
    }
}

struct ProviderLogo: View {
    let kind: ProviderPermissionKind
    var size: CGFloat = 32

    private static let icons: [ProviderPermissionKind: NSImage] = {
        let identifiers: [ProviderPermissionKind: String] = [
            .reminders: "com.apple.reminders", .messages: "com.apple.MobileSMS", .mapkit: "com.apple.Maps",
            .notes: "com.apple.Notes", .contacts: "com.apple.AddressBook",
        ]
        return identifiers.compactMapValues { bundleID in
            guard let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundleID) else { return nil }
            return NSWorkspace.shared.icon(forFile: url.path)
        }
    }()

    var body: some View {
        Group {
            if kind == .calendarsAndEvents {
                let date = Date.now
                VStack(spacing: 0) {
                    Text(date, format: .dateTime.weekday(.abbreviated))
                        .textCase(.uppercase).font(.system(size: size * 0.21, weight: .bold)).foregroundStyle(.red)
                    Text(date, format: .dateTime.day())
                        .font(.system(size: size * 0.56, weight: .light)).foregroundStyle(.black)
                }
                .frame(width: size, height: size)
                .background(.white)
            } else if kind == .mail {
                Image(systemName: "envelope.fill")
                    .font(.system(size: size * 0.61, weight: .light)).foregroundStyle(.white)
                    .frame(width: size, height: size)
                    .background(LinearGradient(
                        colors: [Color(red: 0.02, green: 0.42, blue: 1), Color(red: 0.35, green: 0.86, blue: 1)],
                        startPoint: .top, endPoint: .bottom
                    ))
            } else if let icon = Self.icons[kind] {
                Image(nsImage: icon).resizable().scaledToFit().scaleEffect(1.24)
            } else {
                Image(systemName: kind.systemImage)
                    .font(.system(size: size * 0.55, weight: .medium))
                    .foregroundStyle(.white)
                    .frame(width: size, height: size)
                    .background(.blue.gradient, in: .rect(cornerRadius: size * 0.25))
            }
        }
        .frame(width: size, height: size)
        .clipShape(.rect(cornerRadius: size * 0.25, style: .circular))
        .shadow(color: .black.opacity(0.13), radius: 1.5, y: 1)
        .accessibilityHidden(true)
    }
}

struct CopyButton: View {
    let title: String
    var sensitive = false
    let value: () -> String?
    @State private var copied = false
    @State private var revision = 0
    @State private var privateCopy: Int?

    var body: some View {
        Button(copied ? "Copied" : title, systemImage: copied ? "checkmark" : "doc.on.doc") {
            guard let text = value() else { return }
            let pasteboard = NSPasteboard.general
            pasteboard.clearContents()
            if sensitive {
                let item = NSPasteboardItem()
                item.setData(Data(), forType: .init("org.nspasteboard.ConcealedType"))
                item.setString(text, forType: .string)
                copied = pasteboard.writeObjects([item])
                privateCopy = copied ? pasteboard.changeCount : nil
            } else {
                copied = pasteboard.setString(text, forType: .string)
            }
            revision += 1
        }
        .task(id: revision) {
            guard copied else { return }
            do { try await Task.sleep(for: .seconds(1.6)) } catch { return }
            copied = false
        }
        .onDisappear {
            if let privateCopy, NSPasteboard.general.changeCount == privateCopy {
                NSPasteboard.general.clearContents()
            }
        }
    }
}

struct ServerActionButton: View {
    let settings: SettingsStore

    var body: some View {
        Button(settings.serverActionTitle) {
            Task { await settings.toggleServer() }
        }
        .disabled(settings.serverStore.isStarting)
    }
}

struct ServerSummary: View {
    let settings: SettingsStore

    var body: some View {
        let server = settings.serverStore
        HStack(spacing: 10) {
            if settings.isPaused {
                Label("Paused", systemImage: "pause.circle.fill").foregroundStyle(.orange)
            } else {
                ServerStatusIndicator(state: server.runState)
            }
            if let port = server.activePort {
                Text("\(server.host):\(String(port))")
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
                CopyButton(title: "Copy MCP endpoint") {
                    settings.canConfigureAgent ? settings.endpointURL : nil
                }
                .labelStyle(.iconOnly)
                .buttonStyle(.borderless)
                .disabled(!settings.canConfigureAgent)
                .help("Copy MCP endpoint")
            }
            Spacer()
            ServerActionButton(settings: settings)
        }
    }
}
