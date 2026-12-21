import SwiftUI

struct CalendarSharingButton: View {
    let kind: CalendarSharingKind
    @Binding var sharesAll: Bool

    var body: some View {
        Toggle(isOn: $sharesAll) {
            Text("All \(kind.pluralNoun)")
            Text("Include future \(kind.pluralNoun)")
        }
        .toggleStyle(.switch)
    }
}

extension CalendarSharingKind {
    var sharingTitle: String {
        switch self {
        case .reminderLists: "Shared lists"
        case .eventCalendars: "Shared calendars"
        }
    }

    var pluralNoun: String {
        switch self {
        case .reminderLists: "lists"
        case .eventCalendars: "calendars"
        }
    }
}
