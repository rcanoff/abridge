import SwiftUI

struct DiagnosticsSettingsView: View {
    let context: BotContext
    private var settingsStore: SettingsStore {
        context.settings
    }

    @State private var filter = ActivityFilter.all
    @State private var selected: UsageAuditEntry?
    @State private var confirmingClear = false

    var body: some View {
        let entries = filter.entries(in: settingsStore.usageAuditEntries)
        SettingsForm {
            Section {
                Toggle("Record activity", isOn: Binding(
                    get: { settingsStore.appSettings.usageLoggingEnabled },
                    set: { value in Task { await settingsStore.applyUsageLoggingChange(value) } }
                ))
            } footer: {
                if settingsStore.appSettings.usageLoggingEnabled {
                    Text("Records status, timing and tool names, never request content or access keys.")
                } else {
                    Text("Recording is off. Existing activity remains until you clear it or quit ABridge.")
                }
            }
            Section {
                if entries.isEmpty {
                    ContentUnavailableView("No matching activity", systemImage: "waveform.path.ecg",
                                           description: Text("Try another filter or connect an agent."))
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
                ForEach(entries.enumerated(), id: \.offset) { _, entry in
                    Button { selected = entry } label: {
                        ActivityRow(entry: entry, issue: issue(for: entry))
                    }
                    .buttonStyle(.plain)
                }
            } header: {
                HStack {
                    Picker("Show", selection: $filter) {
                        ForEach(ActivityFilter.allCases, id: \.self) { value in Text(value.rawValue).tag(value) }
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    .frame(maxWidth: 280)
                    Spacer()
                    Text(entries.count == 1 ? "1 event" : "\(entries.count) events").foregroundStyle(.secondary)
                }
            } footer: {
                HStack {
                    Text("Up to 100 events stay in memory across server restarts.")
                    Spacer()
                    Button("Clear history…") { confirmingClear = true }
                        .disabled(settingsStore.usageAuditEntries.isEmpty && context.workspace.activity
                            .entries(for: nil).isEmpty)
                }
            }
        }
        .toolbar {
            Button("Refresh", systemImage: "arrow.clockwise") {
                Task { await settingsStore.refreshUsageAuditEntries() }
            }
            CopyButton(title: "Copy log") { settingsStore.usageAuditExportJSON(filter: filter) }
                .labelStyle(.titleAndIcon)
                .disabled(entries.isEmpty)
        }
        .confirmationDialog("Clear all activity?", isPresented: $confirmingClear, titleVisibility: .visible) {
            Button("Clear history", role: .destructive) {
                context.workspace.activity.clear()
                Task { await settingsStore.clearActivity() }
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("This also clears events hidden by the current filter and the MCP diagnostics log.")
        }
        .sheet(isPresented: Binding(get: { selected != nil }, set: { if !$0 { selected = nil } })) {
            if let entry = selected { details(entry) }
        }
    }

    private func issue(for entry: UsageAuditEntry) -> String? {
        guard !entry.success else { return nil }
        if let provider = entry.provider {
            if let bot = context.profiles.first(where: { $0.id == entry.botId }) {
                let grant = bot.grant(for: provider)
                if !grant.enabled { return "\(provider.title) is off for \(bot.name)." }
                if let hint = BotAccessHint.text(for: provider, grant: grant, context: context) {
                    return "Needs \(hint)"
                }
            }
            return "Check \(provider.title) access and the request in your agent."
        }
        return "Check the server status and your agent’s connection."
    }

    private func details(_ entry: UsageAuditEntry) -> some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(entry.activityTitle).font(.title2.bold())
            if let issue = issue(for: entry) {
                Label("Request failed", systemImage: "exclamationmark.triangle.fill").foregroundStyle(.orange)
                Text(issue)
                Text("Reviewing settings won’t repeat the request.").foregroundStyle(.secondary)
            } else {
                Label("Succeeded", systemImage: "checkmark.circle.fill").foregroundStyle(.green)
            }
            Divider()
            if let bot = context.profiles.first(where: { $0.id == entry.botId }) {
                LabeledContent("Agent", value: bot.name)
            }
            LabeledContent("Service", value: entry.provider?.title ?? "MCP Server")
            if let tool = entry.toolName { LabeledContent("Tool", value: tool).textSelection(.enabled) }
            LabeledContent("Time", value: ActivityTime.date(entry.timestampUtc)?.formatted() ?? entry.timestampUtc)
            if let duration = entry.durationMs { LabeledContent("Duration", value: "\(duration) ms") }
            HStack {
                Spacer()
                Button("Done") { selected = nil }.keyboardShortcut(.cancelAction)
                if !entry.success {
                    Button(entry.provider == nil ? "Server settings" : entry.provider == .mail
                        ? "Review Mail" : "Review permissions")
                    {
                        selected = nil
                        context.workspace.showingDiagnostics = false
                        if let provider = entry.provider,
                           let bot = context.profiles.first(where: { $0.id == entry.botId })
                        {
                            context.choose(bot, tab: .permissions)
                            context.workspace.dialog = .editor(provider)
                        } else {
                            settingsStore.selectedTab = entry.provider == .mail ? .mail : .mcp
                        }
                    }
                    .keyboardShortcut(.defaultAction)
                }
            }
        }
        .padding(24)
        .frame(width: 472)
    }
}

private struct ActivityRow: View {
    let entry: UsageAuditEntry
    let issue: String?

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: entry.success ? "checkmark.circle.fill" : "exclamationmark.triangle.fill")
                .foregroundStyle(entry.success ? .green : .orange)
                .accessibilityLabel(entry.success ? "Succeeded" : "Failed")
            VStack(alignment: .leading, spacing: 3) {
                Text(entry.activityTitle).font(.headline)
                if let issue {
                    Text(issue).font(.callout).foregroundStyle(.orange)
                } else {
                    HStack {
                        Text(entry.provider?.title ?? "MCP Server")
                        if let duration = entry.durationMs { Text("· \(duration) ms") }
                    }
                    .font(.callout).foregroundStyle(.secondary)
                }
            }
            Spacer()
            if let date = ActivityTime.date(entry.timestampUtc) {
                Text("\(date, style: .relative) ago").foregroundStyle(.secondary)
            }
            Image(systemName: "chevron.right").font(.caption.bold()).foregroundStyle(.tertiary)
        }
        .contentShape(.rect)
        .padding(.vertical, 2)
    }
}
