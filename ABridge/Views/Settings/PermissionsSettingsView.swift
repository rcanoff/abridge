import SwiftUI

struct PermissionsSettingsView: View {
    let permissionsStore: PermissionsStore
    let settingsStore: SettingsStore
    let appStore: AppStore
    let calendarSharingStore: CalendarSharingStore
    let focusedProvider: ProviderPermissionKind?
    let readOnlySetup: Bool
    let openMail: (() -> Void)?

    @State private var editor: ProviderPermissionDraft?
    @State private var showingPreset = false

    init(
        permissionsStore: PermissionsStore,
        settingsStore: SettingsStore,
        appStore: AppStore,
        calendarSharingStore: CalendarSharingStore,
        focusedProvider: ProviderPermissionKind? = nil,
        readOnlySetup: Bool = false,
        openMail: (() -> Void)? = nil
    ) {
        self.permissionsStore = permissionsStore
        self.settingsStore = settingsStore
        self.appStore = appStore
        self.calendarSharingStore = calendarSharingStore
        self.focusedProvider = focusedProvider
        self.readOnlySetup = readOnlySetup
        self.openMail = openMail
    }

    private var providers: [ProviderPermissionKind] {
        readOnlySetup ? ProviderPermissionKind.allCases.filter { $0 != .mail } : ProviderPermissionKind.allCases
    }

    private var enabledCount: Int {
        providers.count { permissionsStore.checkedShippedCount(for: $0) > 0 }
    }

    var body: some View {
        Form {
            if !readOnlySetup {
                HStack {
                    Text("Choose what agents can use. Turning off an app keeps its settings for next time.")
                        .foregroundStyle(.secondary)
                    Spacer()
                    Button("Use read-only", systemImage: "lock.shield") { showingPreset = true }
                }
            }
            Section {
                ForEach(providers) { kind in
                    PermissionAppRow(
                        kind: kind,
                        summary: permissionsStore.summary(
                            for: kind, appStore: appStore, calendarSharingStore: calendarSharingStore
                        ),
                        readOnlySetup: readOnlySetup,
                        edit: { editor = draft(for: kind) },
                        toggle: { toggle($0, for: kind) }
                    )
                }
            } header: {
                Text("Apps · \(enabledCount) enabled")
            } footer: {
                if readOnlySetup {
                    Text("Only read-only tools are available during setup. Add Mail accounts in Settings later.")
                } else {
                    Text("New apps start with read-only tools. Open an app to change its tools or review macOS access.")
                }
            }
        }
        .formStyle(.grouped)
        .onChange(of: focusedProvider, initial: true) { _, kind in
            if let kind, providers.contains(kind) { editor = draft(for: kind) }
        }
        .sheet(item: $editor) { draft in
            PermissionEditor(
                draft: draft,
                permissionsStore: permissionsStore,
                appStore: appStore,
                calendarSharingStore: calendarSharingStore,
                readOnlySetup: readOnlySetup,
                openMail: openMail,
                applyLatest: applyLatest
            )
        }
        .sheet(isPresented: $showingPreset) {
            ReadOnlyPresetSheet(permissionsStore: permissionsStore, applyLatest: applyLatest)
        }
    }

    private func draft(for kind: ProviderPermissionKind, enabling: Bool = false) -> ProviderPermissionDraft {
        permissionsStore.draft(
            for: kind,
            calendarSharingStore: calendarSharingStore,
            enabling: enabling,
            readOnlySetup: readOnlySetup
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

private struct ReadOnlyPresetSheet: View {
    @Environment(\.dismiss) private var dismiss
    let permissionsStore: PermissionsStore
    let applyLatest: () -> Void

    private var affected: [ProviderPermissionKind] {
        ProviderPermissionKind.allCases.filter { !permissionsStore.optionalTools(for: $0).isEmpty }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Label("Use read-only access?", systemImage: "lock.shield")
                .font(.title2.bold())
            if affected.isEmpty {
                Text("Already read-only. Optional tools are off for every app.")
            } else {
                Text(
                    "Remove actions from enabled and paused apps. No new tools will be granted. "
                        + "Your calendar and list selections stay the same."
                )
                .fixedSize(horizontal: false, vertical: true)
                Form {
                    Section("Actions to remove") {
                        ForEach(affected) { kind in
                            LabeledContent(kind.title) {
                                let tools = permissionsStore.optionalTools(for: kind)
                                Text(tools.map { $0.toolTitle(in: kind) }.formatted())
                                    .multilineTextAlignment(.trailing)
                            }
                        }
                    }
                }
                .formStyle(.grouped)
                .frame(height: 270)
            }
            HStack {
                Spacer()
                if affected.isEmpty {
                    Button("Done") { dismiss() }.keyboardShortcut(.defaultAction)
                } else {
                    Button("Cancel", role: .cancel) { dismiss() }.keyboardShortcut(.cancelAction)
                    Button("Apply read-only") {
                        permissionsStore.applyReadOnlyPreset()
                        applyLatest()
                        dismiss()
                    }
                    .keyboardShortcut(.defaultAction)
                }
            }
        }
        .padding(20)
        .frame(width: 490)
    }
}
