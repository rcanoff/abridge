@preconcurrency import EventKit
import SwiftUI

/// Edits only the sheet's draft. Approval lets the user see calendars, not the agent.
struct CalendarSharingPicker: View {
    let kind: CalendarSharingKind
    let calendarSharingStore: CalendarSharingStore
    let authorized: Bool
    @Binding var sharesAll: Bool
    @Binding var selected: Set<String>
    @State private var groups: [(source: String, calendars: [EKCalendar])] = []

    var body: some View {
        Section {
            CalendarSharingButton(kind: kind, sharesAll: $sharesAll)
            if !sharesAll {
                if !authorized {
                    Text("Allow access above to choose which \(kind.pluralNoun) to share.")
                        .foregroundStyle(.secondary)
                } else if groups.isEmpty {
                    Text("No \(kind.pluralNoun) found.").foregroundStyle(.secondary)
                } else {
                    ForEach(groups, id: \.source) { group in
                        VStack(alignment: .leading, spacing: 8) {
                            if !group.source.isEmpty {
                                Text(group.source).font(.headline)
                            }
                            ForEach(group.calendars, id: \.calendarIdentifier) { calendar in
                                Toggle(isOn: selection(for: calendar.calendarIdentifier)) {
                                    Label {
                                        Text(calendar.title)
                                    } icon: {
                                        Circle()
                                            .fill(calendar.cgColor.map { Color(cgColor: $0) } ?? .secondary)
                                            .frame(width: 8, height: 8)
                                    }
                                }
                                .toggleStyle(.checkbox)
                            }
                        }
                    }
                }
            }
        } header: {
            Text(kind.sharingTitle)
        } footer: {
            if sharesAll {
                Text("New \(kind.pluralNoun) will be shared automatically.")
            } else if selected.isEmpty {
                Text(kind == .eventCalendars ? "Select at least one calendar." : "Select at least one list.")
                    .foregroundStyle(.orange)
            } else {
                Text("Only selected \(kind.pluralNoun) are shared. New ones stay private, even if created by an agent.")
            }
        }
        .onChange(of: authorized && !sharesAll, initial: true) { _, visible in
            if visible { loadCalendars() }
        }
        .onReceive(NotificationCenter.default.publisher(for: .EKEventStoreChanged)) { _ in
            if authorized, !sharesAll { loadCalendars() }
        }
    }

    private func selection(for identifier: String) -> Binding<Bool> {
        Binding(get: { selected.contains(identifier) }, set: { checked in
            if checked {
                selected.insert(identifier)
            } else {
                selected.remove(identifier)
            }
        })
    }

    private func loadCalendars() {
        let calendars = calendarSharingStore.availableCalendars(for: kind).sorted {
            $0.title.localizedStandardCompare($1.title) == .orderedAscending
        }
        let bySource = Dictionary(grouping: calendars) { $0.source?.title ?? "" }
        let sources = bySource.keys.sorted { $0.localizedStandardCompare($1) == .orderedAscending }
        groups = sources.map { (source: $0, calendars: bySource[$0] ?? []) }
    }
}
