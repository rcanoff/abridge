import AppKit
import SwiftUI

@MainActor
final class ActionApprovalWindow: NSPanel, NSWindowDelegate {
    private var decision: ActionApprovalCenter.Decision?

    static func show(
        _ prompt: ActionApprovalPrompt, decision: @escaping ActionApprovalCenter.Decision
    ) -> ActionApprovalCenter.Dismiss {
        let size = NSSize(width: 540, height: 500)
        let panel = ActionApprovalWindow(
            contentRect: NSRect(origin: .zero, size: size),
            styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: false
        )
        panel.title = "ABridge — Review Request"
        panel.isRestorable = false
        panel.isReleasedWhenClosed = false
        panel.sharingType = .none
        panel.hidesOnDeactivate = false
        panel.level = .floating
        panel.decision = decision
        panel.delegate = panel
        // The text view's initial document height must not push the actions off screen.
        let host = NSHostingView(rootView: ActionApprovalView(prompt: prompt, decide: decision))
        host.sizingOptions = []
        panel.contentView = host
        panel.setContentSize(size)
        panel.contentMinSize = NSSize(width: 440, height: 380)
        panel.center()
        panel.makeKeyAndOrderFront(nil)
        NSApp.activate()
        return {
            panel.decision = nil
            panel.delegate = nil
            panel.close()
            panel.contentView = nil
        }
    }

    func windowShouldClose(_: NSWindow) -> Bool {
        decision?(false)
        return false
    }

    override func cancelOperation(_: Any?) {
        decision?(false)
    }
}

private struct ActionApprovalView: View {
    let prompt: ActionApprovalPrompt
    let decide: ActionApprovalCenter.Decision
    @State private var ready = false

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 14) {
                Image(systemName: prompt.symbol)
                    .font(.system(size: 28, weight: .medium))
                    .frame(width: 48, height: 48)
                    .foregroundStyle(Color.accentColor)
                    .background(Color.accentColor.opacity(0.12), in: .rect(cornerRadius: 12))
                VStack(alignment: .leading, spacing: 3) {
                    Text(verbatim: prompt.title).font(.title2.bold())
                    HStack(spacing: 4) {
                        Text("Requested by").foregroundStyle(.secondary)
                        Text(verbatim: prompt.botName).fontWeight(.semibold)
                    }
                    Text(verbatim: prompt.botID).font(.caption.monospaced()).foregroundStyle(.secondary)
                }
            }
            VStack(alignment: .leading, spacing: 7) {
                Text("Request details").font(.headline)
                LiteralApprovalText(text: prompt.details)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .clipShape(.rect(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(.separator))
            }
            Text("Approval applies only to this request. Requests expire one minute after submission.")
                .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            HStack {
                Spacer()
                Button("Deny", role: .cancel) { decide(false) }
                    .keyboardShortcut(.cancelAction)
                Button("Approve Once") { decide(true) }
                    .buttonStyle(.borderedProminent)
                    .disabled(!ready)
            }
            .controlSize(.large)
        }
        .padding(22)
        .task {
            // A second queued request can open under the pointer from the previous click.
            do { try await Task.sleep(for: .milliseconds(700)) } catch { return }
            ready = true
        }
    }
}

/// Scroll long messages without interpreting links, markup or remote images.
private struct LiteralApprovalText: NSViewRepresentable {
    let text: String

    func sizeThatFits(_ proposal: ProposedViewSize, nsView _: NSScrollView, context _: Context) -> CGSize? {
        proposal.replacingUnspecifiedDimensions(by: CGSize(width: 480, height: 240))
    }

    func makeNSView(context _: Context) -> NSScrollView {
        let scroll = NSTextView.scrollableTextView()
        if let view = scroll.documentView as? NSTextView {
            view.isEditable = false
            view.isRichText = false
            view.isAutomaticLinkDetectionEnabled = false
            view.isAutomaticDataDetectionEnabled = false
            view.isAutomaticTextReplacementEnabled = false
            view.textContainerInset = NSSize(width: 8, height: 10)
            view.font = .monospacedSystemFont(ofSize: 12, weight: .regular)
            view.string = text
        }
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context _: Context) {
        guard let view = scroll.documentView as? NSTextView, view.string != text else { return }
        view.string = text
    }
}
