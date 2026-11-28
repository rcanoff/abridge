import AppKit
import SwiftUI

/// Picks an agent harness, says what to do with its setup, and copies the setup with the real token.
/// The token never shows on screen: the setup displays `<token>` in its place.
struct AgentSetupSheet: View {
    let endpoint: String
    let serverStore: ServerStore

    @Environment(\.dismiss) private var dismiss
    @State private var harness: AgentHarness = .claudeCode
    @State private var isCopied = false
    /// Bumped on every copy so the "Copied" reset restarts.
    @State private var copyCount = 0

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Form {
                Section {
                    Picker("Agent", selection: $harness) {
                        ForEach(AgentHarness.allCases) { harness in
                            Text(harness.label)
                                .tag(harness)
                        }
                    }

                    Text(harness.note)
                        .font(.callout)
                        .foregroundStyle(.secondary)

                    Text(harness.setup(endpoint: endpoint, token: AgentHarness.tokenPlaceholder))
                        .font(.system(.callout, design: .monospaced))
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(10)
                        .background(.quaternary, in: .rect(cornerRadius: 8))
                } header: {
                    Text("Add to an agent")
                }
            }
            .formStyle(.grouped)

            HStack(spacing: 8) {
                Spacer()
                Button("Close", role: .cancel) {
                    dismiss()
                }
                .keyboardShortcut(.cancelAction)

                Button(isCopied ? "Copied" : "Copy", action: copy)
                    .keyboardShortcut(.defaultAction)
                    .disabled(serverStore.bearerToken == nil)
                    .accessibilityHint("Copies the setup with your token to the clipboard")
            }
            .padding(20)
        }
        .frame(width: 560)
        .onChange(of: harness) {
            isCopied = false
        }
        .task(id: copyCount) {
            guard isCopied else { return }
            try? await Task.sleep(for: .seconds(1.5))
            guard !Task.isCancelled else { return }
            isCopied = false
        }
    }

    private func copy() {
        guard let token = serverStore.bearerToken else { return }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(harness.setup(endpoint: endpoint, token: token), forType: .string)
        isCopied = true
        copyCount += 1
    }
}
