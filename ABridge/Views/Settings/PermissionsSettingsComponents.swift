import SwiftUI

struct PermissionAppRow: View {
    let kind: ProviderPermissionKind
    let summary: ProviderPermissionSummary
    let onboarding: Bool
    let edit: () -> Void
    let toggle: @MainActor (Bool) -> Void

    var body: some View {
        ZStack(alignment: .trailing) {
            Button(action: edit) {
                HStack(spacing: 12) {
                    ProviderLogo(kind: kind, size: 32)
                    VStack(alignment: .leading, spacing: 3) {
                        Text(kind.title).font(.headline)
                        Text(subtitle)
                            .font(.callout)
                            .foregroundStyle(summary.issue == nil ? AnyShapeStyle(.secondary) : AnyShapeStyle(.orange))
                    }
                    Spacer()
                    Image(systemName: "chevron.right")
                        .font(.caption.bold())
                        .foregroundStyle(.secondary)
                        .accessibilityHidden(true)
                }
                .padding(.trailing, 68) // Leave room for the switch and its gap.
                .padding(.vertical, 3)
                .padding(SettingsDesign.rowInset)
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityHint("Review tools and access for \(kind.title)")
            Toggle("Share \(kind.title)", isOn: Binding(get: { summary.isEnabled }, set: { toggle($0) }))
                .toggleStyle(.switch)
                .labelsHidden()
                .accessibilityLabel("Share \(kind.title)")
                .padding(.trailing, SettingsDesign.rowInset)
        }
        .padding(-SettingsDesign.rowInset)
        .accessibilityElement(children: .contain)
    }

    private var subtitle: String {
        if let issue = summary.issue {
            return summary.availableCount == 0 ? issue : "\(summary.detail) · \(issue)"
        }
        if onboarding, !summary.isEnabled {
            switch kind {
            case .vision: return "Image and document analysis"
            case .notes, .messages: return "Full Disk Access"
            case .reminders: return "Choose lists"
            case .calendarsAndEvents: return "Choose calendars"
            case .mapkit, .mail: return "No prompt"
            case .contacts: return "Contacts access"
            case .corelocation: return "Location Services"
            }
        }
        return summary.scope ?? summary.detail
    }
}

struct PermissionEditor: View {
    @Environment(\.dismiss) private var dismiss
    @State private var draft: ProviderPermissionDraft
    let permissionsStore: PermissionsStore
    let appStore: AppStore
    let calendarSharingStore: CalendarSharingStore
    let openMail: (() -> Void)?
    let applyLatest: () -> Void

    init(
        draft: ProviderPermissionDraft,
        permissionsStore: PermissionsStore,
        appStore: AppStore,
        calendarSharingStore: CalendarSharingStore,
        openMail: (() -> Void)?,
        applyLatest: @escaping () -> Void
    ) {
        _draft = State(initialValue: draft)
        self.permissionsStore = permissionsStore
        self.appStore = appStore
        self.calendarSharingStore = calendarSharingStore
        self.openMail = openMail
        self.applyLatest = applyLatest
    }

    private var kind: ProviderPermissionKind {
        draft.kind
    }

    private var tools: [CapabilityDefinition] {
        kind.shippedCapabilities
    }

    private func availability(_ access: ProviderToolAccess) -> String {
        guard draft.enabled else { return "Off · Your choices will be saved" }
        guard !draft.selectedIDs.isEmpty else { return "Choose a tool or turn off Use with MCP." }
        let count = tools.count {
            draft.selectedIDs.contains($0.id) && access.requirement(for: $0) == nil
        }
        return "\(count) of \(draft.selectedIDs.count) selected tools available"
    }

    var body: some View {
        let access = ProviderToolAccess(kind: kind, appStore: appStore, permissions: permissionsStore)
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                ProviderLogo(kind: kind, size: 26)
                Text(kind.title).font(.title2.bold())
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding([.horizontal, .top], 20)
            Form {
                Toggle(isOn: $draft.enabled) {
                    Text("Use with MCP")
                    Text(availability(access))
                }
                .toggleStyle(.switch)
                .accessibilityLabel("Use \(kind.title) with MCP")
                .accessibilityHint(availability(access))

                if kind.needsOSAccess {
                    ProviderAccessSection(kind: kind, selectedIDs: draft.selectedIDs, appStore: appStore,
                                          applyLatest: applyLatest)
                } else if kind == .mail {
                    MailPermissionInfo(issue: access.accountIssue, openMail: openMail)
                }
                if let scope = kind.calendarSharingKind {
                    CalendarSharingPicker(
                        kind: scope,
                        calendarSharingStore: calendarSharingStore,
                        authorized: scope == .eventCalendars ? appStore.calendarPermissionStatus.grantsReadAccess
                            : appStore.permissionStatus.grantsReadAccess,
                        sharesAll: $draft.sharesAll,
                        selected: $draft.calendarIDs
                    )
                }
                Section {
                    ForEach(tools) { tool in
                        Toggle(isOn: selection(for: tool)) {
                            Text(tool.toolTitle(in: kind))
                            if let hint = hint(for: tool, access: access) { Text(hint) }
                        }
                        .toggleStyle(.switch)
                        .accessibilityLabel(tool.toolTitle(in: kind))
                        .accessibilityHint(hint(for: tool, access: access) ?? "")
                    }
                } header: {
                    HStack {
                        Text("Tools")
                        Spacer()
                        toolShortcuts
                    }
                }
            }
            .formStyle(.grouped)
            if let error = appStore.lastError {
                Text(error)
                    .foregroundStyle(.red)
                    .textSelection(.enabled)
                    .padding(.horizontal)
            }
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button("Save changes", action: save)
                    .keyboardShortcut(.defaultAction)
                    .disabled(!draft.canSave)
            }
            .padding()
        }
        .frame(width: 490, height: 540)
    }

    @ViewBuilder private var toolShortcuts: some View {
        if tools.allSatisfy(\.isReadOnly) {
            Text("Read-only").foregroundStyle(.secondary)
            if tools.count > 1 {
                Button("Select all") { draft.allowFullAccess() }
                    .buttonStyle(.link)
                    .disabled(draft.selectedIDs.count == tools.count)
            }
        } else {
            let allowsActions = tools.contains { !$0.isReadOnly && draft.selectedIDs.contains($0.id) }
            Button("Use read-only") { draft.restrictToReadOnly() }
                .buttonStyle(.link)
                .disabled(!allowsActions)
            if kind == .messages || kind == .mapkit {
                Button(kind == .messages ? "Allow sending" : "Allow navigation") { draft.allowActions() }
                    .buttonStyle(.link)
                    .disabled(allowsActions)
            } else {
                Button("Allow full access") { draft.allowFullAccess() }
                    .buttonStyle(.link)
                    .disabled(draft.selectedIDs.count == tools.count)
            }
        }
    }

    private func selection(for tool: CapabilityDefinition) -> Binding<Bool> {
        Binding(get: { draft.selectedIDs.contains(tool.id) }, set: { checked in
            if checked {
                draft.selectedIDs.insert(tool.id)
            } else {
                draft.selectedIDs.remove(tool.id)
            }
        })
    }

    private func hint(for tool: CapabilityDefinition, access: ProviderToolAccess) -> String? {
        if draft.selectedIDs.contains(tool.id), let missing = access.requirement(for: tool) {
            return missing
        }
        switch tool.capabilityID {
        case "messages.send": return "Sending is separate from reading messages. Sends are real and immediate."
        case "mapkit.navigation": return "Opens directions in Maps on this Mac."
        case "vision.text": return "Also required for text in message attachments."
        case "mail.send": return "Also requires sending permission on a Mail account."
        case "mail.draft", "mail.edit", "mail.delete": return "Also requires changes enabled on a Mail account."
        default: return nil
        }
    }

    private func save() {
        permissionsStore.save(draft, calendarSharingStore: calendarSharingStore)
        applyLatest()
        dismiss()
    }
}
