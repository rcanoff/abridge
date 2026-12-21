import SwiftUI

struct OverviewSettingsView: View {
    let settings: SettingsStore
    let permissions: PermissionsStore
    let app: AppStore
    let calendars: CalendarSharingStore
    @AppStorage("preferredAgent") private var preferredAgent: AgentHarness = .omp
    @State private var addingAgent = false

    private var server: ServerStore {
        settings.serverStore
    }

    var body: some View {
        let access = ProviderPermissionKind.allCases.compactMap { kind -> Access? in
            let summary = permissions.summary(for: kind, appStore: app, calendarSharingStore: calendars)
            return summary.isEnabled ? Access(kind: kind, summary: summary) : nil
        }
        Form {
            Section {
                route(access.filter { $0.summary.availableCount > 0 })
                ServerSummary(settings: settings)
                if let error = server.lastError {
                    HStack {
                        Label(error, systemImage: "exclamationmark.triangle").foregroundStyle(.orange)
                        Spacer()
                        Button("Server settings") { settings.selectedTab = .mcp }
                    }
                }
            }
            agents
            Section {
                if access.isEmpty {
                    Button("Choose apps…") { settings.reviewPermissions() }
                    Text("Nothing is shared. Start with read-only access and adjust individual tools later.")
                        .foregroundStyle(.secondary)
                }
                ForEach(access) { row in
                    Button {
                        if row.kind == .mail {
                            settings.selectedTab = .mail
                        } else {
                            settings.reviewPermissions(for: row.kind)
                        }
                    } label: {
                        AccessRow(access: row)
                    }
                    .buttonStyle(.plain)
                }
            } header: {
                HStack {
                    Text("App access")
                    Spacer()
                    Button("Manage") { settings.reviewPermissions() }.buttonStyle(.link)
                }
            }
        }
        .formStyle(.grouped)
        .toolbar {
            Button("Add agent", systemImage: "plus") { addingAgent = true }
                .labelStyle(.titleAndIcon)
                .disabled(!settings.canConfigureAgent)
                .help(settings.canConfigureAgent ? "Connect an agent" : "Start the server to add an agent")
        }
        .sheet(isPresented: $addingAgent) { AgentSetupSheet(settings: settings) }
        .task(id: settings.canConfigureAgent) {
            guard settings.canConfigureAgent else { return }
            while !Task.isCancelled {
                await server.refreshClients()
                do { try await Task.sleep(for: .seconds(5)) } catch { return }
            }
        }
    }

    private func route(_ available: [Access]) -> some View {
        let last = server.clients.last
        let harness = last.flatMap { AgentHarness(rawValue: $0.clientId) }
        return HStack(alignment: .top, spacing: 0) {
            Button { addingAgent = true } label: {
                VStack(spacing: 7) {
                    AgentLogo(agent: last == nil ? preferredAgent : harness, size: 44)
                    Text(last == nil ? "Add agent" : harness?.label ?? "MCP client")
                        .lineLimit(1)
                }
                .frame(width: 100)
            }
            .disabled(!settings.canConfigureAgent)
            connector(active: last != nil)
            VStack(spacing: 3) {
                BridgeLogo(size: 52).padding(.top, -4)
                Text("ABridge")
            }
            .frame(width: 90)
            connector(active: server.runState == .running && !available.isEmpty)
            Button { settings.reviewPermissions() } label: {
                VStack(spacing: 7) {
                    HStack(spacing: -10) {
                        if available.isEmpty {
                            Image(systemName: "lock.shield").font(.largeTitle).foregroundStyle(.secondary)
                        }
                        ForEach(available.prefix(3)) { item in ProviderLogo(kind: item.kind, size: 38) }
                    }
                    .frame(height: 44)
                    Text(available.isEmpty ? "Choose apps" : available.count == 1 ? "1 app" : "\(available.count) apps")
                }
                .frame(width: 108)
            }
        }
        .font(.callout.weight(.medium))
        .buttonStyle(.plain)
        .padding(.vertical, 12)
        .padding(.horizontal, 12)
    }

    private func connector(active: Bool) -> some View {
        HStack(spacing: 0) {
            GeometryReader { proxy in
                Path { line in
                    line.move(to: CGPoint(x: 0, y: 0.5))
                    line.addLine(to: CGPoint(x: proxy.size.width, y: 0.5))
                }
                .stroke(style: StrokeStyle(lineWidth: 1, dash: [4, 4]))
            }
            .frame(height: 1)
            Image(systemName: "chevron.right").font(.caption.bold())
        }
        .foregroundStyle(active ? Color.accentColor : .secondary.opacity(0.5))
        .frame(height: 44)
        .accessibilityHidden(true)
    }

    private var agents: some View {
        Section {
            if server.clients.isEmpty {
                Text(settings.canConfigureAgent
                    ? "Waiting for an agent to connect to this server."
                    : "Start the server to connect an agent.")
                    .foregroundStyle(.secondary)
            }
            ForEach(server.clients.reversed(), id: \.clientId) { client in
                let agent = AgentHarness(rawValue: client.clientId)
                Button { settings.selectedTab = .activity } label: {
                    HStack(spacing: 12) {
                        AgentLogo(agent: agent, size: 34)
                        VStack(alignment: .leading, spacing: 3) {
                            Text(agent?.label ?? "Other MCP client").font(.headline)
                            if let date = ActivityTime.date(client.timestampUtc) {
                                Text("Last connected \(date, style: .relative) ago")
                                    .foregroundStyle(.secondary)
                            }
                        }
                        Spacer()
                        Label("Authenticated", systemImage: "checkmark.circle.fill").foregroundStyle(.green)
                        Image(systemName: "chevron.right").foregroundStyle(.tertiary)
                    }
                    .contentShape(.rect)
                }
                .buttonStyle(.plain)
                .help("An authenticated handshake on this server, not a persistent connection.")
            }
        } header: {
            HStack {
                Text("Agents")
                Spacer()
                Button("View activity") { settings.selectedTab = .activity }.buttonStyle(.link)
            }
        }
    }
}

private struct Access: Identifiable {
    let kind: ProviderPermissionKind
    let summary: ProviderPermissionSummary
    var id: ProviderPermissionKind {
        kind
    }
}

private struct AccessRow: View {
    let access: Access

    var body: some View {
        let summary = access.summary
        HStack(spacing: 12) {
            ProviderLogo(kind: access.kind)
            VStack(alignment: .leading, spacing: 2) {
                Text(access.kind.title).font(.headline)
                Text(summary.detail).foregroundStyle(.secondary).lineLimit(2)
            }
            Spacer()
            if let issue = summary.issue {
                Label(issue, systemImage: "exclamationmark.triangle.fill").foregroundStyle(.orange)
            } else if let scope = summary.scope {
                Text(scope).foregroundStyle(.secondary)
            }
            Image(systemName: "chevron.right").font(.caption.bold()).foregroundStyle(.tertiary)
        }
        .contentShape(.rect)
    }
}
