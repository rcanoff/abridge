import AppKit
import Contacts
@preconcurrency import EventKit
import SwiftUI

extension ProviderPermissionKind {
    var botResourceNoun: String? {
        switch self {
        case .calendarsAndEvents: "calendar"
        case .reminders: "list"
        case .mail: "account"
        case .messages: "chat"
        case .notes: "folder"
        case .contacts: "contact"
        default: nil
        }
    }
}

extension EnvironmentValues {
    /// True only while the content holds a current, successful list of chats, folders or contacts.
    @Entry var agentCatalogReady: Bool = false
    /// Set by BotAccessResources for its content.
    @Entry var botCatalog: BotCatalogState?
}

struct BotCatalogState {
    let request: BotResourceRequest
    /// Nil while loading.
    let load: BotResourceLoad?
    /// A binding, so a running test sees a refresh before the view updates.
    @Binding var revision: Int

    /// Nil unless the latest load succeeded.
    var resources: [BotResource]? {
        load?.request.revision == revision ? load?.resources : nil
    }

    func refresh() {
        revision += 1
    }
}

/// Only enumerate a store after macOS access. Tool edits don't requery it.
struct BotAccessResources<Content: View>: View {
    let context: BotContext
    let kind: ProviderPermissionKind
    var needsCatalog = true
    @ViewBuilder let content: ([BotResource]) -> Content
    @State private var cached: [BotResource] = []
    @State private var loaded: ProviderPermissionKind?
    @State private var catalog: BotResourceLoad?
    @State private var revision = 0

    private var authorized: ProviderPermissionKind? {
        switch kind {
        case .reminders where context.grants.reminders: .reminders
        case .calendarsAndEvents where context.grants.events: .calendarsAndEvents
        default: nil
        }
    }

    private var request: BotResourceRequest {
        BotResourceRequest(
            kind: kind,
            eligible: needsCatalog && BotResourceCatalog.isEligible(
                kind, grants: context.grants,
                experimental: context.settings.appSettings.experimentalFeaturesEnabled
            ),
            revision: revision
        )
    }

    /// A result for an earlier app, permission state or refresh never reaches the content.
    private var current: BotResourceLoad? {
        catalog?.request == request ? catalog : nil
    }

    private var resources: [BotResource] {
        if kind.hasAgentSelection { return current?.resources ?? [] }
        if kind == .mail {
            return BotAccessHint.accounts(in: context).map { BotResource(id: $0.id, title: $0.address) }
        }
        return loaded == kind && authorized == kind ? cached : []
    }

    var body: some View {
        content(resources)
            .environment(\.agentCatalogReady, current?.resources != nil)
            .environment(\.botCatalog, BotCatalogState(request: request, load: current, revision: $revision))
            .onChange(of: authorized, initial: true) { refresh() }
            .onReceive(NotificationCenter.default.publisher(for: .EKEventStoreChanged)) { _ in refresh() }
            .task(id: request) { await loadCatalog(request) }
            .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
                reload()
            }
            // Contacts can post this from a background thread.
            .onReceive(NotificationCenter.default.publisher(for: .CNContactStoreDidChange)
                .receive(on: DispatchQueue.main))
            { _ in
                if kind == .contacts { reload() }
            }
    }

    private func refresh() {
        loaded = authorized
        cached = loaded.map { BotPolicy.resources(for: $0, calendars: context.calendars, accounts: []) } ?? []
    }

    private func reload() {
        guard request.eligible else { return }
        revision += 1
    }

    private func loadCatalog(_ request: BotResourceRequest) async {
        catalog = nil
        let result = await BotResourceCatalog.live.load(request)
        if !Task.isCancelled { catalog = result }
    }
}

/// The loading, failure or count line for the list BotAccessResources provides. Empty when that list can’t be read.
struct BotCatalogStatus: View {
    @Environment(\.botCatalog) private var catalog
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        if let catalog, catalog.request.eligible, let noun = catalog.request.kind.botResourceNoun {
            let style = BotStyle(scheme: scheme)
            let load = catalog.load
            let failed = load != nil && load?.resources == nil
            HStack(spacing: 7) {
                if load == nil { ProgressView().controlSize(.small).accessibilityHidden(true) }
                Text(message(load, noun: noun)).foregroundStyle(failed ? style.red : style.secondary)
                Button(failed ? "Try again" : "Refresh", action: catalog.refresh)
                    .buttonStyle(.link)
                    .disabled(load == nil)
            }
            .font(.system(size: 12))
            .frame(minHeight: 20)
        }
    }

    private func message(_ load: BotResourceLoad?, noun: String) -> String {
        guard let load else { return "Loading \(noun)s…" }
        guard let count = load.resources?.count else { return "Couldn’t load \(noun)s." }
        if count == 0 { return "No \(noun)s found." }
        return "\(count.formatted()) \(noun)\(count == 1 ? "" : "s") available."
    }
}
