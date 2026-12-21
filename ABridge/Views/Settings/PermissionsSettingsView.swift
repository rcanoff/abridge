import SwiftUI

struct PermissionsSettingsView: View {
    enum Page {
        case permissions, experimental, setup
    }

    let permissionsStore: PermissionsStore
    let settingsStore: SettingsStore
    let appStore: AppStore
    let calendarSharingStore: CalendarSharingStore
    let page: Page
    var focusedProvider: ProviderPermissionKind?
    var openMail: (() -> Void)?

    @State private var editor: ProviderPermissionDraft?
    @State private var preset: PermissionPreset?
    @State private var fullAccessForNewApps = false

    private var experimentalEnabled: Bool {
        permissionsStore.appSettings.experimentalFeaturesEnabled
    }

    private var providers: [ProviderPermissionKind] {
        switch page {
        case .permissions: ProviderPermissionKind.standardApps
        case .experimental: experimentalEnabled ? ProviderPermissionKind.experimentalApps : []
        case .setup:
            ProviderPermissionKind.allCases.filter { $0 != .mail && (!$0.isExperimental || experimentalEnabled) }
        }
    }

    private var enabledCount: Int {
        providers.count { permissionsStore.checkedShippedCount(for: $0) > 0 }
    }

    var body: some View {
        SettingsForm {
            if page != .permissions {
                Section {
                    if page == .setup { accessPicker }
                    experimentalToggle
                }
            }
            if !providers.isEmpty {
                Section {
                    ForEach(providers) { kind in
                        PermissionAppRow(
                            kind: kind,
                            summary: permissionsStore.summary(
                                for: kind, appStore: appStore, calendarSharingStore: calendarSharingStore
                            ),
                            onboarding: page == .setup,
                            edit: { editor = draft(for: kind, enabling: page == .setup) },
                            toggle: { toggle($0, for: kind) }
                        )
                    }
                } header: {
                    HStack {
                        Text("Apps · \(enabledCount) enabled")
                        Spacer()
                        if page != .setup { presetButtons }
                    }
                } footer: {
                    if page == .setup {
                        Text("Add Mail accounts in Settings after setup.")
                    } else {
                        Text("New apps start read-only. Turning off an app saves its tools for next time.")
                    }
                }
            }
        }
        .onChange(of: focusedProvider, initial: true) { _, kind in
            if let kind, providers.contains(kind) { editor = draft(for: kind) }
        }
        .sheet(item: $editor) { draft in
            PermissionEditor(
                draft: draft,
                permissionsStore: permissionsStore,
                appStore: appStore,
                calendarSharingStore: calendarSharingStore,
                openMail: openMail,
                applyLatest: applyLatest
            )
        }
        .sheet(item: $preset) { preset in
            PermissionPresetSheet(preset: preset, providers: providers, permissionsStore: permissionsStore,
                                  applyLatest: applyLatest)
        }
    }

    private var accessPicker: some View {
        HStack {
            VStack(alignment: .leading, spacing: 3) {
                Text("Access for new apps").font(.headline)
                Text("Full access includes all tools, even deleting or sending where supported.")
                    .font(.callout).foregroundStyle(.secondary)
            }
            Spacer()
            Picker("Access for new apps", selection: $fullAccessForNewApps) {
                Text("Read-only").tag(false)
                Text("Full access").tag(true)
            }
            .labelsHidden()
            .pickerStyle(.segmented)
            .fixedSize()
        }
    }

    private var experimentalToggle: some View {
        HStack {
            VStack(alignment: .leading, spacing: 3) {
                Label("Allow experimental features", systemImage: "flask").font(.headline)
                Text("Messages and Notes require Full Disk Access. Changes and sending also need Automation.")
                    .font(.callout).foregroundStyle(.secondary)
                if !experimentalEnabled {
                    ForEach(ProviderPermissionKind.experimentalApps) { kind in
                        let tools = kind.shippedCapabilities.filter {
                            permissionsStore.savedCapabilityIDs.contains($0.id)
                        }
                        if !tools.isEmpty {
                            Text("Will resume \(kind.title): \(tools.map(\.label).formatted())")
                                .font(.callout).foregroundStyle(.orange)
                        }
                    }
                }
            }
            Spacer()
            Toggle("Allow experimental features", isOn: Binding(get: { experimentalEnabled }, set: { enabled in
                permissionsStore.appSettings.experimentalFeaturesEnabled = enabled
                appStore.refreshStatus()
                applyLatest()
            }))
            .toggleStyle(.switch)
            .labelsHidden()
        }
    }

    @ViewBuilder private var presetButtons: some View {
        let additions = providers.flatMap { permissionsStore.toolsToAdd(for: $0) }
        Button("Use read-only", systemImage: "lock.shield") { preset = .readOnly }
            .disabled(providers.allSatisfy { permissionsStore.optionalTools(for: $0).isEmpty })
        let action = PermissionPreset.additions(for: additions)
        Button(action.title, systemImage: action.symbol) { preset = action }
            .disabled(additions.isEmpty)
    }

    private func draft(for kind: ProviderPermissionKind, enabling: Bool = false) -> ProviderPermissionDraft {
        permissionsStore.draft(
            for: kind,
            calendarSharingStore: calendarSharingStore,
            enabling: enabling,
            fullAccessForNewApps: fullAccessForNewApps
        )
    }

    private func toggle(_ enabled: Bool, for kind: ProviderPermissionKind) {
        if enabled {
            let selection = draft(for: kind, enabling: true)
            let access = ProviderToolAccess(kind: kind, appStore: appStore, permissions: permissionsStore)
            let needsAccess = kind.shippedCapabilities.contains { tool in
                selection.selectedIDs.contains(tool.id) && access.requirement(for: tool) != nil
            }
            if !selection.canSave || needsAccess {
                editor = selection
                return
            }
            permissionsStore.save(selection, calendarSharingStore: calendarSharingStore)
        } else {
            permissionsStore.setProviderEnabled(false, for: kind)
        }
        applyLatest()
    }

    private func applyLatest() {
        Task { await permissionsStore.applyLatest(to: settingsStore, appStore: appStore) }
    }
}

private enum PermissionPreset: Identifiable {
    case readOnly, fullAccess, allTools

    static func additions(for tools: [CapabilityDefinition]) -> Self {
        let changesData = tools.contains {
            !$0.isReadOnly && $0.capabilityID != "mapkit.navigation" && $0.capabilityID != "messages.send"
        }
        return changesData ? .fullAccess : .allTools
    }

    var title: String {
        switch self {
        case .readOnly: "Use read-only"
        case .fullAccess: "Allow full access"
        case .allTools: "Enable all tools"
        }
    }

    var symbol: String {
        switch self {
        case .readOnly: "lock.shield"
        case .fullAccess: "lock.open"
        case .allTools: "checklist"
        }
    }

    var id: Self {
        self
    }
}

private struct PermissionPresetSheet: View {
    @Environment(\.dismiss) private var dismiss
    let preset: PermissionPreset
    let providers: [ProviderPermissionKind]
    let permissionsStore: PermissionsStore
    let applyLatest: () -> Void

    private var changes: [(kind: ProviderPermissionKind, tools: [CapabilityDefinition])] {
        providers.compactMap { kind in
            let tools = switch preset {
            case .readOnly: permissionsStore.optionalTools(for: kind)
            case .fullAccess, .allTools: permissionsStore.toolsToAdd(for: kind)
            }
            return tools.isEmpty ? nil : (kind, tools)
        }
    }

    private var explanation: String {
        switch preset {
        case .readOnly:
            "Remove actions from enabled and paused apps. No new tools will be granted. "
                + "Your calendar and list selections stay the same."
        case .fullAccess, .allTools:
            "Agents will be able to use all tools in the apps below. Paused apps and shared calendars and lists "
                + "won’t change. macOS and Mail account permissions still apply."
        }
    }

    var body: some View {
        let adding = preset != .readOnly
        VStack(alignment: .leading, spacing: 16) {
            Label("\(preset.title)?", systemImage: preset.symbol)
                .font(.title2.bold())
            Text(explanation)
                .fixedSize(horizontal: false, vertical: true)
            Form {
                Section(adding ? "Tools to allow" : "Actions to remove") {
                    ForEach(changes, id: \.kind) { change in
                        LabeledContent(change.kind.title) {
                            Text(change.tools.map { $0.toolTitle(in: change.kind) }.formatted())
                                .multilineTextAlignment(.trailing)
                        }
                    }
                }
            }
            .formStyle(.grouped)
            .frame(height: 270)
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { dismiss() }.keyboardShortcut(.cancelAction)
                Button(adding ? preset.title : "Apply read-only") {
                    switch preset {
                    case .readOnly: permissionsStore.applyReadOnlyPreset(for: providers)
                    case .fullAccess, .allTools: permissionsStore.applyFullAccessPreset(for: providers)
                    }
                    applyLatest()
                    dismiss()
                }
                .keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 490)
    }
}
