import SwiftUI

struct RemoteListenerRow: View {
    let settings: SettingsStore
    let pair: () -> Void
    @State private var status: RemoteStatus = .starting

    var body: some View {
        let hasBot = settings.bots.profiles.contains { $0.token != nil }
        HStack {
            VStack(alignment: .leading, spacing: 4) {
                if settings.serverStore.isStarting {
                    Text("Starting the server…")
                } else if !settings.canConfigureAgent {
                    Text("Start or resume the server to allow connections.")
                } else {
                    switch status {
                    case .starting:
                        Text("Starting remote access…")
                    case .ready:
                        Label("Listening for paired devices", systemImage: "lock.shield")
                    case .unavailable:
                        Label("Remote access unavailable. Click Restart above to retry.",
                              systemImage: "exclamationmark.triangle")
                            .foregroundStyle(.red).textSelection(.enabled)
                    }
                }
                if !hasBot {
                    Text("Add an agent or restore an agent’s access before pairing.")
                        .font(.callout).foregroundStyle(.secondary)
                }
            }
            Spacer()
            Button("Pair Device…", action: pair)
                .disabled(!settings.canConfigureAgent || status != .ready || !hasBot)
        }
        .task(id: settings.canConfigureAgent) {
            status = .starting
            while settings.canConfigureAgent, !Task.isCancelled {
                let latest = await settings.serverStore.remoteStatus() ?? .unavailable
                guard !Task.isCancelled else { return }
                if status != latest { status = latest }
                do { try await Task.sleep(for: .seconds(status == .starting ? 1 : 5)) } catch { return }
            }
        }
    }
}
