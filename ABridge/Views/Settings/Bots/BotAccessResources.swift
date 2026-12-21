@preconcurrency import EventKit
import SwiftUI

extension ProviderPermissionKind {
    var botResourceNoun: String? {
        switch self {
        case .calendarsAndEvents: "calendar"
        case .reminders: "list"
        case .mail: "account"
        default: nil
        }
    }
}

/// Only enumerate EventKit collections after Full Access. Tool edits don't requery EventKit.
struct BotAccessResources<Content: View>: View {
    let context: BotContext
    let kind: ProviderPermissionKind
    @ViewBuilder let content: ([BotResource]) -> Content
    @State private var cached: [BotResource] = []
    @State private var loaded: ProviderPermissionKind?

    private var authorized: ProviderPermissionKind? {
        switch kind {
        case .reminders where context.grants.reminders: .reminders
        case .calendarsAndEvents where context.grants.events: .calendarsAndEvents
        default: nil
        }
    }

    private var resources: [BotResource] {
        if kind == .mail {
            return BotAccessHint.accounts(in: context).map { BotResource(id: $0.id, title: $0.address) }
        }
        return loaded == kind && authorized == kind ? cached : []
    }

    var body: some View {
        content(resources)
            .onChange(of: authorized, initial: true) { refresh() }
            .onReceive(NotificationCenter.default.publisher(for: .EKEventStoreChanged)) { _ in refresh() }
    }

    private func refresh() {
        loaded = authorized
        cached = loaded.map { BotPolicy.resources(for: $0, calendars: context.calendars, accounts: []) } ?? []
    }
}
